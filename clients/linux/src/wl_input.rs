//! Drive-mode input on Hyprland ("wl-virtual"): a wlr virtual pointer and a
//! virtual keyboard over the Wayland socket (pure-Rust `wayland-client`).
//!
//! - Pointer: `zwlr_virtual_pointer_v1.motion_absolute` over the layout's
//!   bounding box (all enabled monitors), so a point in layout coordinates
//!   lands where `cursorpos` reports it; buttons; wheel scroll with
//!   `axis_discrete`.
//! - Keyboard: `zwp_virtual_keyboard_v1` with the user's own layout
//!   (`xkbcli compile-keymap` with the main keyboard's layout from
//!   `j/devices`), so Hyprland's binds see the keys the app sees; see
//!   [`keymap`]. Uploaded through a memfd, and again when text needs a
//!   character the layout does not have. Second-level characters are typed
//!   with Shift. Modifier state goes out with every modifier change.
//! - Every pointer move is recorded in the [`AgentPointer`] before it is
//!   posted, so the takeover watcher can tell it from the user's.
//! - Keys and buttons the agent holds are tracked (`plan::Held`, and the
//!   evdev keys and buttons sent down) and let go of in `release_all` and
//!   `let_go`, and before a failed post returns. Letting go sends an up for
//!   every key and button still down even when an earlier step failed, and
//!   asks Hyprland nothing (the layout box is read before each post).
//!
//! In Private mode a pointer event must land on a shown window of the
//! target that nothing may cover; a button or wheel with no move before it
//! in the batch is checked where the pointer is now (`j/cursorpos`). Keys go
//! out only while the target's window is the active one (`j/activewindow`)
//! and no layer surface can take the keyboard (a launcher, a menu, or
//! Freefall's own overlay with keyboard interactivity).

use std::io::Write;
use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use freefall_client_core::backend::Input;
use freefall_client_core::plan::{Held, PlannedEvent};
use freefall_client_core::privacy::TargetBinding;
use freefall_client_core::protocol::Mode;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_pointer, wl_registry, wl_seat};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1, zwp_virtual_keyboard_v1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1, zwlr_virtual_pointer_v1};

use crate::capture::{decorated, intersect, provably_below};
use crate::hypr;
use crate::input::{self, BACKGROUND_REFUSAL, Op};
use crate::keymap::{self, Keymap};
use crate::keysyms;
use crate::takeover::AgentPointer;

pub const NAME: &str = "wl-virtual";
const VIA: &str = "hid-events";
/// XKB_KEYMAP_FORMAT_TEXT_V1.
const KEYMAP_FORMAT: u32 = 1;
/// One wheel click, in wl_pointer axis units (what libinput sends).
const WHEEL_STEP: f64 = 15.0;

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore wl_seat::WlSeat);
delegate_noop!(State: zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1);
delegate_noop!(State: zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1);
delegate_noop!(State: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1);

/// Where the virtual pointer and keyboard records go: the Wayland objects,
/// or a recorder in tests.
pub trait Sink {
    fn motion(&mut self, time: u32, x: u32, y: u32, w: u32, h: u32);
    fn button(&mut self, time: u32, code: u32, press: bool);
    fn wheel(&mut self, time: u32, axis: wl_pointer::Axis, value: f64, discrete: i32);
    fn key(&mut self, time: u32, code: u32, press: bool);
    fn modifiers(&mut self, depressed: u32);
    /// Upload a keymap (text, no NUL) and wait until the compositor has it.
    fn keymap(&mut self, text: &str) -> Result<(), String>;
    /// Send what is queued and wait until the compositor handled it.
    fn sync(&mut self) -> Result<(), String>;
}

/// The real sink: wlr virtual pointer and virtual keyboard.
pub struct Wayland {
    conn: Connection,
    queue: EventQueue<State>,
    pointer: zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    keyboard: zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    pointer_version: u32,
}

impl Sink for Wayland {
    fn motion(&mut self, time: u32, x: u32, y: u32, w: u32, h: u32) {
        self.pointer.motion_absolute(time, x, y, w, h);
        self.pointer.frame();
    }
    fn button(&mut self, time: u32, code: u32, press: bool) {
        let state = if press {
            wl_pointer::ButtonState::Pressed
        } else {
            wl_pointer::ButtonState::Released
        };
        self.pointer.button(time, code, state);
        self.pointer.frame();
    }
    fn wheel(&mut self, time: u32, axis: wl_pointer::Axis, value: f64, discrete: i32) {
        self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
        if self.pointer_version >= 2 {
            self.pointer.axis_discrete(time, axis, value, discrete);
        } else {
            self.pointer.axis(time, axis, value);
        }
        self.pointer.frame();
    }
    fn key(&mut self, time: u32, code: u32, press: bool) {
        self.keyboard.key(time, code, u32::from(press));
    }
    fn modifiers(&mut self, depressed: u32) {
        self.keyboard.modifiers(depressed, 0, 0, 0);
    }
    fn keymap(&mut self, text: &str) -> Result<(), String> {
        let mut bytes = text.as_bytes().to_vec();
        bytes.push(0);
        let fd = rustix::fs::memfd_create("freefall-keymap", rustix::fs::MemfdFlags::CLOEXEC)
            .map_err(|err| format!("memfd: {err}"))?;
        let mut file = std::fs::File::from(fd);
        file.write_all(&bytes).map_err(|err| format!("keymap: {err}"))?;
        self.keyboard.keymap(KEYMAP_FORMAT, file.as_fd(), bytes.len() as u32);
        self.sync()
    }
    fn sync(&mut self) -> Result<(), String> {
        self.conn.flush().map_err(e("flush"))?;
        self.queue.roundtrip(&mut State).map(|_| ()).map_err(e("roundtrip"))
    }
}

/// What the Private-mode checks read from Hyprland.
pub trait Desk {
    fn clients(&self) -> Result<Vec<hypr::Client>, String>;
    fn monitors(&self) -> Result<Vec<hypr::Monitor>, String>;
    fn cursor(&self) -> Result<hypr::CursorPos, String>;
    fn active_window(&self) -> Result<Option<hypr::Client>, String>;
    fn layer_focus(&self) -> Result<Vec<hypr::LayerFocus>, String>;
    /// True while the screen is locked: the lock screen has the keyboard and
    /// the pointer, whatever `active_window` says.
    fn locked(&self) -> Result<bool, String>;
}

/// Omarchy locks the screen with hyprlock (ext-session-lock). Hyprland's IPC
/// does not report the lock, so look for the process.
pub fn hyprlock_running() -> Result<bool, String> {
    let dir = std::fs::read_dir("/proc").map_err(|err| format!("/proc: {err}"))?;
    Ok(dir.flatten().any(|e| {
        e.file_name()
            .to_str()
            .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
            && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim_end() == "hyprlock")
    }))
}

/// The live desktop through the IPC socket.
pub struct LiveDesk;

impl Desk for LiveDesk {
    fn clients(&self) -> Result<Vec<hypr::Client>, String> {
        hypr::clients()
    }
    fn monitors(&self) -> Result<Vec<hypr::Monitor>, String> {
        hypr::monitors()
    }
    fn cursor(&self) -> Result<hypr::CursorPos, String> {
        hypr::cursor_pos()
    }
    fn active_window(&self) -> Result<Option<hypr::Client>, String> {
        hypr::active_window()
    }
    fn layer_focus(&self) -> Result<Vec<hypr::LayerFocus>, String> {
        hypr::layer_focus()
    }
    fn locked(&self) -> Result<bool, String> {
        hyprlock_running()
    }
}

pub struct WlInput<S: Sink = Wayland, D: Desk = LiveDesk> {
    sink: S,
    desk: D,
    keymap: Keymap,
    /// Keysyms down now (for the modifier mask and a fresh keymap).
    down: Vec<u32>,
    /// Keysyms down now that pressed Shift for their level.
    auto_shift: Vec<u32>,
    /// evdev button codes sent down and not yet up.
    buttons: Vec<u32>,
    held: Held,
    agent: AgentPointer,
    epoch: Instant,
    /// The layout's bounding box, read before each post: letting go must
    /// not depend on the IPC.
    layout: [f64; 4],
}

fn e<E: std::fmt::Display>(what: &'static str) -> impl Fn(E) -> String {
    move |err| format!("wayland {what}: {err}")
}

impl WlInput {
    pub fn connect(agent: AgentPointer) -> Result<WlInput, String> {
        let conn = Connection::connect_to_env().map_err(e("connect"))?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn).map_err(e("registry"))?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ()).map_err(e("wl_seat"))?;
        let pm: zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1 = globals
            .bind(&qh, 1..=2, ())
            .map_err(e("zwlr_virtual_pointer_manager_v1"))?;
        let km: zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 = globals
            .bind(&qh, 1..=1, ())
            .map_err(e("zwp_virtual_keyboard_manager_v1"))?;
        let pointer = pm.create_virtual_pointer(Some(&seat), &qh, ());
        let keyboard = km.create_virtual_keyboard(&seat, &qh, ());
        let pointer_version = pointer.version();
        queue.roundtrip(&mut State).map_err(e("roundtrip"))?;
        let sink = Wayland {
            conn,
            queue,
            pointer,
            keyboard,
            pointer_version,
        };
        let layout = hypr::layout_box(&hypr::monitors()?).ok_or("no monitor")?;
        WlInput::new(sink, LiveDesk, Keymap::new(compile_layout()?), agent, layout)
    }
}

impl<S: Sink, D: Desk> WlInput<S, D> {
    /// Uploads the keymap first.
    pub fn new(sink: S, desk: D, keymap: Keymap, agent: AgentPointer, layout: [f64; 4]) -> Result<Self, String> {
        let mut me = WlInput {
            sink,
            desk,
            keymap,
            down: Vec::new(),
            auto_shift: Vec::new(),
            buttons: Vec::new(),
            held: Held::default(),
            agent,
            epoch: Instant::now(),
            layout,
        };
        me.upload_keymap()?;
        Ok(me)
    }

    fn time(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }

    fn upload_keymap(&mut self) -> Result<(), String> {
        let text = self.keymap.text();
        self.sink.keymap(&text)
    }

    fn modifiers(&self) -> u32 {
        let auto = if self.auto_shift.is_empty() { 0 } else { keymap::SHIFT };
        self.down.iter().fold(auto, |m, k| m | keymap::modifier_bit(*k))
    }

    fn shift_held(&self) -> bool {
        !self.auto_shift.is_empty() || self.down.iter().any(|k| keymap::modifier_bit(*k) == keymap::SHIFT)
    }

    fn shift_code(&self) -> Result<u32, String> {
        Ok(self.keymap.stroke(keymap::SHIFT_L).ok_or("keymap: no Shift")?.code)
    }

    fn send(&mut self, op: &Op) -> Result<(), String> {
        let t = self.time();
        match op {
            Op::Motion { x, y } => {
                let layout = self.layout;
                let (w, h) = (layout[2].round().max(1.0) as u32, layout[3].round().max(1.0) as u32);
                let px = ((x - layout[0]).floor().max(0.0) as u32).min(w - 1);
                let py = ((y - layout[1]).floor().max(0.0) as u32).min(h - 1);
                self.agent.record(*x, *y);
                self.sink.motion(t, px, py, w, h);
            }
            Op::Button { button, press } => {
                let code = keysyms::evdev_button(*button) as u32;
                // Tracked before it goes out: an up is always sent later.
                if *press {
                    if !self.buttons.contains(&code) {
                        self.buttons.push(code);
                    }
                } else {
                    self.buttons.retain(|b| *b != code);
                }
                self.sink.button(t, code, *press);
            }
            Op::Scroll { x_button, count } => {
                let (axis, sign) = match x_button {
                    4 => (wl_pointer::Axis::VerticalScroll, -1),
                    5 => (wl_pointer::Axis::VerticalScroll, 1),
                    6 => (wl_pointer::Axis::HorizontalScroll, -1),
                    _ => (wl_pointer::Axis::HorizontalScroll, 1),
                };
                for _ in 0..*count {
                    self.sink.wheel(t, axis, WHEEL_STEP * sign as f64, sign);
                }
            }
            Op::Key { keysym, press } => {
                if self.keymap.stroke(*keysym).is_none() && self.keymap.ensure(&[*keysym], &self.down.clone()) {
                    self.upload_keymap()?;
                }
                let stroke = self.keymap.stroke(*keysym).ok_or("keymap: key missing")?;
                if *press {
                    if *keysym == keysyms::ESCAPE {
                        self.agent.record_escape();
                    }
                    if stroke.shift && !self.shift_held() {
                        let shift = self.shift_code()?;
                        self.auto_shift.push(*keysym);
                        self.sink.key(t, shift, true);
                        self.sink.modifiers(self.modifiers());
                    }
                    if !self.down.contains(keysym) {
                        self.down.push(*keysym);
                    }
                    self.sink.key(t, stroke.code, true);
                    if keymap::modifier_bit(*keysym) != 0 {
                        self.sink.modifiers(self.modifiers());
                    }
                } else {
                    self.down.retain(|k| k != keysym);
                    self.sink.key(t, stroke.code, false);
                    let had_auto = !self.auto_shift.is_empty();
                    self.auto_shift.retain(|k| k != keysym);
                    if had_auto && !self.shift_held() {
                        self.sink.key(t, self.shift_code()?, false);
                    }
                    if keymap::modifier_bit(*keysym) != 0 || had_auto {
                        self.sink.modifiers(self.modifiers());
                    }
                }
            }
            Op::Sleep { ms } => {
                self.sink.sync()?;
                std::thread::sleep(Duration::from_millis((*ms).min(10_000)));
            }
        }
        Ok(())
    }

    /// Post events with no mode or target check (letting go).
    fn post_raw(&mut self, events: &[PlannedEvent]) -> Result<(), String> {
        let ops = input::ops(events)?;
        self.ensure_keys(&ops)?;
        for (event, ops) in events.iter().map(|e| (e, input::ops(std::slice::from_ref(e)))) {
            for op in ops? {
                self.send(&op)?;
            }
            self.held.apply(event);
        }
        self.sink.sync()
    }

    fn ensure_keys(&mut self, ops: &[Op]) -> Result<(), String> {
        let needed: Vec<u32> = ops
            .iter()
            .filter_map(|o| match o {
                Op::Key { keysym, .. } => Some(*keysym),
                _ => None,
            })
            .collect();
        if self.keymap.ensure(&needed, &self.down.clone()) {
            self.upload_keymap()?;
        }
        Ok(())
    }

    /// Post `events` (the planned let-go), then, whatever failed, send an up
    /// for every button and key still down. No IPC here.
    fn release(&mut self, events: Vec<PlannedEvent>) -> Result<Vec<String>, String> {
        let names = self.held.names();
        let result = self.post_raw(&events);
        self.held.clear();
        let t = self.time();
        for code in std::mem::take(&mut self.buttons) {
            self.sink.button(t, code, false);
        }
        for k in std::mem::take(&mut self.down) {
            if let Some(stroke) = self.keymap.stroke(k) {
                self.sink.key(t, stroke.code, false);
            }
        }
        if !std::mem::take(&mut self.auto_shift).is_empty()
            && let Ok(shift) = self.shift_code()
        {
            self.sink.key(t, shift, false);
        }
        self.sink.modifiers(0);
        let synced = self.sink.sync();
        result.and(synced).map(|_| names)
    }
}

/// The user's layout as the main keyboard has it in Hyprland, compiled by
/// `xkbcli` (libxkbcommon, part of Omarchy). Only the first layout of a
/// list is used; a failure with the options is tried again without them.
pub fn compile_layout() -> Result<keymap::Layout, String> {
    let keyboards = hypr::keyboards()?;
    let kb = hypr::main_keyboard(&keyboards);
    let first = |s: Option<&String>| s.and_then(|s| s.split(',').next()).unwrap_or("").trim().to_string();
    let mut layout = first(kb.map(|k| &k.layout));
    if layout.is_empty() {
        layout = "us".into();
    }
    let variant = first(kb.map(|k| &k.variant));
    let options = kb.map(|k| k.options.clone()).unwrap_or_default();
    let compile = |options: &str| -> Result<String, String> {
        let mut cmd = std::process::Command::new("xkbcli");
        cmd.args(["compile-keymap", "--layout", &layout, "--variant", &variant]);
        if !options.is_empty() {
            cmd.args(["--options", options]);
        }
        let out = crate::proc::output_within(&mut cmd, crate::proc::COMMAND_DEADLINE)
            .map_err(|err| format!("xkbcli (libxkbcommon): {err}"))?;
        if !out.status.success() || out.stdout.is_empty() {
            return Err(format!("xkbcli: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        String::from_utf8(out.stdout).map_err(|_| "xkbcli: not UTF-8".to_string())
    };
    let text = compile(&options).or_else(|_| compile(""))?;
    keymap::Layout::parse(&text)
}

/// Exit or a panic: never leave a key or button down.
impl<S: Sink, D: Desk> Drop for WlInput<S, D> {
    fn drop(&mut self) {
        if !self.held.is_empty() || !self.down.is_empty() || !self.buttons.is_empty() {
            let _ = self.let_go();
        }
    }
}

/// Is a planned pointer point on the target, with nothing that may cover it?
pub fn point_on_target(
    x: f64,
    y: f64,
    clients: &[hypr::Client],
    monitors: &[hypr::Monitor],
    target: TargetBinding,
) -> bool {
    let p = [x, y, 1.0, 1.0];
    let shown: Vec<&hypr::Client> = clients.iter().filter(|c| c.shown(monitors)).collect();
    shown
        .iter()
        .filter(|c| c.pid() == Some(target.pid) && intersect(c.rect(), p).is_some())
        .any(|win| {
            shown
                .iter()
                .filter(|o| o.pid() != Some(target.pid) && intersect(decorated(o), p).is_some())
                .all(|o| provably_below(o, win))
        })
}

/// The Private-mode rules for one batch, before anything goes out.
pub fn check_target(events: &[PlannedEvent], target: TargetBinding, desk: &dyn Desk) -> Result<(), String> {
    let keys = events
        .iter()
        .any(|e| matches!(e, PlannedEvent::KeyDown { .. } | PlannedEvent::Unicode { .. }));
    let mut points: Vec<(f64, f64)> = Vec::new();
    // A button or wheel before any move in the batch acts where the
    // pointer is now.
    let mut at_cursor = false;
    for e in events {
        match e {
            PlannedEvent::MouseMove { x, y } => points.push((*x, *y)),
            PlannedEvent::MouseDown { .. } | PlannedEvent::MouseUp { .. } | PlannedEvent::Scroll { .. }
                if points.is_empty() =>
            {
                at_cursor = true
            }
            _ => {}
        }
    }
    if points.is_empty() && !at_cursor && !keys {
        return Ok(());
    }
    let (clients, monitors) = (desk.clients()?, desk.monitors()?);
    if at_cursor {
        let c = desk.cursor()?;
        if !point_on_target(c.x, c.y, &clients, &monitors, target) {
            return Err("off_target_app: the pointer is not on the target's window (move it there first)".into());
        }
    }
    if !points
        .iter()
        .all(|(x, y)| point_on_target(*x, *y, &clients, &monitors, target))
    {
        return Err("off_target_app: the point is not on the target's window".into());
    }
    if keys {
        if let Some(layer) = desk.layer_focus()?.iter().find(|l| l.mapped && l.keyboard != 0) {
            return Err(if layer.namespace == hypr::FREEFALL_OVERLAY {
                format!(
                    "off_target_app: the Freefall overlay ({}) can take the keyboard now; \
                     keys are refused until it gives up keyboard interactivity",
                    hypr::FREEFALL_OVERLAY
                )
            } else {
                format!(
                    "off_target_app: the layer surface {:?} (a launcher or menu) can take the keyboard; \
                     keys are refused while it is open",
                    layer.namespace
                )
            });
        }
        let active = desk.active_window()?;
        if !active.is_some_and(|c| c.pid() == Some(target.pid) && c.shown(&monitors)) {
            return Err("off_target_app: the target does not have the keyboard focus".into());
        }
    }
    Ok(())
}

impl<S: Sink, D: Desk> Input for WlInput<S, D> {
    fn name(&self) -> &'static str {
        NAME
    }

    fn post(
        &mut self,
        events: &[PlannedEvent],
        mode: Mode,
        target: Option<TargetBinding>,
    ) -> Result<&'static str, String> {
        match mode {
            Mode::Drive => {}
            Mode::Background => return Err(BACKGROUND_REFUSAL.into()),
            Mode::DryRun | Mode::Guide => return Err("bad_command: this mode posts nothing".into()),
        }
        input::ops(events)?; // refuse a bad key before anything goes out
        if self.desk.locked()? {
            return Err("session_locked: the screen is locked; input is refused until it is unlocked".into());
        }
        self.layout = hypr::layout_box(&self.desk.monitors()?).ok_or("no monitor")?;
        if let Some(target) = target {
            check_target(events, target, &self.desk)?;
        }
        match self.post_raw(events) {
            Ok(()) => Ok(VIA),
            Err(err) => {
                let _ = self.let_go();
                Err(err)
            }
        }
    }

    fn held(&self) -> Vec<String> {
        self.held.names()
    }

    fn release_all(&mut self) -> Result<Vec<String>, String> {
        let events = self.held.release_events();
        self.release(events)
    }

    fn let_go(&mut self) -> Result<Vec<String>, String> {
        let events = self.held.let_go_events();
        self.release(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hypr::{parse_clients, parse_monitors};

    #[test]
    fn private_points_must_be_on_an_uncovered_target_window() {
        let m = parse_monitors(include_str!("../fixtures/hypr/monitors.json")).unwrap();
        let c = parse_clients(include_str!("../fixtures/hypr/clients.json")).unwrap();
        let tiled = TargetBinding {
            pid: 5303,
            start_time: 1,
        };
        let float = TargetBinding {
            pid: 5305,
            start_time: 1,
        };
        assert!(point_on_target(100.0, 100.0, &c, &m, tiled));
        assert!(
            !point_on_target(800.0, 400.0, &c, &m, tiled),
            "under the floating window"
        );
        assert!(point_on_target(800.0, 400.0, &c, &m, float));
        assert!(!point_on_target(100.0, 100.0, &c, &m, float));
        assert!(!point_on_target(5.0, 5.0, &c, &m, tiled), "the gap");
    }

    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    #[derive(Debug, Clone, PartialEq)]
    enum Rec {
        Motion(u32, u32),
        Button(u32, bool),
        Wheel,
        Key(u32, bool),
        Mods(u32),
        Keymap,
        Sync,
    }

    /// Records what goes out; `fail_sync` makes every sync fail.
    #[derive(Clone, Default)]
    struct Recorder {
        log: Rc<RefCell<Vec<Rec>>>,
        fail_sync: Rc<Cell<bool>>,
    }
    impl Sink for Recorder {
        fn motion(&mut self, _: u32, x: u32, y: u32, _: u32, _: u32) {
            self.log.borrow_mut().push(Rec::Motion(x, y));
        }
        fn button(&mut self, _: u32, code: u32, press: bool) {
            self.log.borrow_mut().push(Rec::Button(code, press));
        }
        fn wheel(&mut self, _: u32, _: wl_pointer::Axis, _: f64, _: i32) {
            self.log.borrow_mut().push(Rec::Wheel);
        }
        fn key(&mut self, _: u32, code: u32, press: bool) {
            self.log.borrow_mut().push(Rec::Key(code, press));
        }
        fn modifiers(&mut self, m: u32) {
            self.log.borrow_mut().push(Rec::Mods(m));
        }
        fn keymap(&mut self, _: &str) -> Result<(), String> {
            self.log.borrow_mut().push(Rec::Keymap);
            Ok(())
        }
        fn sync(&mut self) -> Result<(), String> {
            self.log.borrow_mut().push(Rec::Sync);
            if self.fail_sync.get() {
                Err("wayland roundtrip: broken pipe".into())
            } else {
                Ok(())
            }
        }
    }

    /// The fixture desktop; `fail` makes every read fail and counts reads.
    #[derive(Clone)]
    struct FakeDesk {
        cursor: Rc<Cell<(f64, f64)>>,
        layers: Rc<RefCell<Vec<hypr::LayerFocus>>>,
        active_pid: Rc<Cell<i64>>,
        fail: Rc<Cell<bool>>,
        reads: Rc<Cell<usize>>,
        locked: Rc<Cell<bool>>,
    }
    impl FakeDesk {
        fn new() -> Self {
            FakeDesk {
                cursor: Rc::new(Cell::new((800.0, 400.0))),
                layers: Rc::new(RefCell::new(vec![
                    layer("omarchy-bar", 2, 0),
                    layer("freefall-overlay", 3, 0),
                ])),
                active_pid: Rc::new(Cell::new(5305)),
                fail: Rc::new(Cell::new(false)),
                reads: Rc::new(Cell::new(0)),
                locked: Rc::new(Cell::new(false)),
            }
        }
        fn read(&self) -> Result<(), String> {
            self.reads.set(self.reads.get() + 1);
            if self.fail.get() {
                Err("hyprland ipc: timed out".into())
            } else {
                Ok(())
            }
        }
    }
    fn layer(ns: &str, level: u32, keyboard: u32) -> hypr::LayerFocus {
        hypr::LayerFocus {
            namespace: ns.into(),
            level,
            keyboard,
            mapped: true,
        }
    }
    impl Desk for FakeDesk {
        fn clients(&self) -> Result<Vec<hypr::Client>, String> {
            self.read()?;
            parse_clients(include_str!("../fixtures/hypr/clients.json"))
        }
        fn monitors(&self) -> Result<Vec<hypr::Monitor>, String> {
            self.read()?;
            parse_monitors(include_str!("../fixtures/hypr/monitors.json"))
        }
        fn cursor(&self) -> Result<hypr::CursorPos, String> {
            self.read()?;
            let (x, y) = self.cursor.get();
            Ok(hypr::CursorPos { x, y })
        }
        fn active_window(&self) -> Result<Option<hypr::Client>, String> {
            self.read()?;
            Ok(self.clients()?.into_iter().find(|c| c.pid == self.active_pid.get()))
        }
        fn layer_focus(&self) -> Result<Vec<hypr::LayerFocus>, String> {
            self.read()?;
            Ok(self.layers.borrow().clone())
        }
        fn locked(&self) -> Result<bool, String> {
            Ok(self.locked.get())
        }
    }

    const FLOAT: TargetBinding = TargetBinding {
        pid: 5305,
        start_time: 1,
    };

    fn input() -> (WlInput<Recorder, FakeDesk>, Recorder, FakeDesk) {
        let rec = Recorder::default();
        let desk = FakeDesk::new();
        let layout = keymap::Layout::parse(include_str!("../fixtures/xkb/us.xkb")).unwrap();
        let i = WlInput::new(
            rec.clone(),
            desk.clone(),
            Keymap::new(layout),
            AgentPointer::default(),
            [0.0, 0.0, 1920.0, 1080.0],
        )
        .unwrap();
        (i, rec, desk)
    }

    /// Buttons down at the end of the log.
    fn buttons_down(log: &[Rec]) -> Vec<u32> {
        let mut down = Vec::new();
        for r in log {
            match r {
                Rec::Button(c, true) if !down.contains(c) => down.push(*c),
                Rec::Button(c, false) => down.retain(|d| d != c),
                _ => {}
            }
        }
        down
    }

    #[test]
    fn nothing_goes_out_while_the_screen_is_locked() {
        let (mut i, rec, desk) = input();
        desk.locked.set(true);
        let typing = [
            PlannedEvent::KeyDown { key: "a".into() },
            PlannedEvent::KeyUp { key: "a".into() },
        ];
        let err = i.post(&typing, Mode::Drive, None).unwrap_err();
        assert!(err.starts_with("session_locked"), "{err}");
        assert!(
            !rec.log
                .borrow()
                .iter()
                .any(|r| matches!(r, Rec::Key(..) | Rec::Button(..)))
        );
        desk.locked.set(false);
        assert!(i.post(&typing, Mode::Drive, None).is_ok());
    }

    #[test]
    fn a_failed_post_and_a_failed_let_go_leave_no_button_down() {
        use freefall_client_core::lines::Button;
        let (mut i, rec, desk) = input();
        // The post sends the press, then the compositor stops answering.
        rec.fail_sync.set(true);
        let hold = [
            PlannedEvent::MouseMove { x: 800.0, y: 400.0 },
            PlannedEvent::MouseDown { button: Button::Left },
        ];
        assert!(i.post(&hold, Mode::Drive, None).is_err());
        assert!(rec.log.borrow().contains(&Rec::Button(0x110, true)));
        assert_eq!(buttons_down(&rec.log.borrow()), Vec::<u32>::new());
        assert!(i.held().is_empty());

        // A held button and key; letting go fails part way; the IPC is down.
        rec.fail_sync.set(false);
        let mut hold = hold.to_vec();
        hold.push(PlannedEvent::KeyDown { key: "shift".into() });
        i.post(&hold, Mode::Drive, None).unwrap();
        assert_eq!(i.held(), vec!["shift".to_string(), "mouse_left".to_string()]);
        rec.fail_sync.set(true);
        desk.fail.set(true);
        let reads = desk.reads.get();
        rec.log.borrow_mut().clear();
        assert!(i.let_go().is_err(), "the failure is reported");
        let log = rec.log.borrow().clone();
        assert_eq!(desk.reads.get(), reads, "letting go asks Hyprland nothing");
        assert_eq!(log[0], Rec::Motion(800, 400), "back to where it went down");
        assert!(log.contains(&Rec::Button(0x110, false)));
        assert!(log.contains(&Rec::Key(42, false)), "shift up");
        assert_eq!(log.last(), Some(&Rec::Sync));
        assert!(i.held().is_empty());
        // Nothing is left to send a second time.
        rec.log.borrow_mut().clear();
        let _ = i.release_all();
        assert!(
            !rec.log
                .borrow()
                .iter()
                .any(|r| matches!(r, Rec::Button(..) | Rec::Key(..)))
        );
    }

    #[test]
    fn private_buttons_and_wheels_without_a_move_are_checked_where_the_pointer_is() {
        use freefall_client_core::lines::Button;
        let desk = FakeDesk::new();
        let click = [
            PlannedEvent::MouseDown { button: Button::Left },
            PlannedEvent::MouseUp { button: Button::Left },
        ];
        let wheel = [PlannedEvent::Scroll { dx: 0, dy: 2 }];
        desk.cursor.set((800.0, 400.0)); // on the floating target
        assert_eq!(check_target(&click, FLOAT, &desk), Ok(()));
        assert_eq!(check_target(&wheel, FLOAT, &desk), Ok(()));
        desk.cursor.set((100.0, 100.0)); // on the other app
        for batch in [&click[..], &wheel[..], &click[1..]] {
            let err = check_target(batch, FLOAT, &desk).unwrap_err();
            assert!(err.starts_with("off_target_app: the pointer"), "{err}");
        }
        // With a move first, the move is what counts.
        let moved = [PlannedEvent::MouseMove { x: 800.0, y: 400.0 }, click[0].clone()];
        assert_eq!(check_target(&moved, FLOAT, &desk), Ok(()));
        // The cursor can not be read: refused.
        desk.fail.set(true);
        assert!(check_target(&click, FLOAT, &desk).is_err());
        // The whole post refuses it before anything goes out.
        let (mut i, rec, d) = input();
        d.cursor.set((100.0, 100.0));
        rec.log.borrow_mut().clear();
        assert!(i.post(&click, Mode::Drive, Some(FLOAT)).is_err());
        assert!(!rec.log.borrow().iter().any(|r| matches!(r, Rec::Button(_, true))));
    }

    #[test]
    fn private_keys_need_the_active_target_and_no_layer_with_the_keyboard() {
        let desk = FakeDesk::new();
        let typing = [PlannedEvent::Unicode { text: "hi".into() }];
        assert_eq!(check_target(&typing, FLOAT, &desk), Ok(()));
        desk.active_pid.set(5303);
        assert!(
            check_target(&typing, FLOAT, &desk)
                .unwrap_err()
                .contains("keyboard focus")
        );
        desk.active_pid.set(0);
        assert!(check_target(&typing, FLOAT, &desk).is_err(), "no active window");
        desk.active_pid.set(5305);
        desk.layers.borrow_mut().push(layer("walker", 3, 1));
        let err = check_target(&typing, FLOAT, &desk).unwrap_err();
        assert!(err.contains("\"walker\""), "{err}");
        desk.layers.borrow_mut().pop();
        desk.layers.borrow_mut()[1].keyboard = 2;
        let err = check_target(&typing, FLOAT, &desk).unwrap_err();
        assert!(err.contains("Freefall overlay (freefall-overlay)"), "{err}");
        // An unmapped layer does not count.
        desk.layers.borrow_mut()[1].mapped = false;
        assert_eq!(check_target(&typing, FLOAT, &desk), Ok(()));
        // The layer list can not be read: refused.
        desk.fail.set(true);
        assert!(check_target(&typing, FLOAT, &desk).is_err());
    }
}
