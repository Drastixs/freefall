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
//! - Keys and buttons the agent holds are tracked (`plan::Held`) and let go
//!   of in `release_all` and `let_go`, and before a failed post returns.
//!
//! In Private mode a pointer event must land on a shown window of the
//! target that nothing may cover, and keys go out only while a window of the
//! target has the focus.

use std::io::Write;
use std::os::fd::AsFd;
use std::time::Instant;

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

pub struct WlInput {
    conn: Connection,
    queue: EventQueue<State>,
    pointer: zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
    keyboard: zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
    pointer_version: u32,
    keymap: Keymap,
    /// Keysyms down now (for the modifier mask and a fresh keymap).
    down: Vec<u32>,
    /// Keysyms down now that pressed Shift for their level.
    auto_shift: Vec<u32>,
    held: Held,
    agent: AgentPointer,
    epoch: Instant,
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
        let mut me = WlInput {
            conn,
            queue: {
                queue.roundtrip(&mut State).map_err(e("roundtrip"))?;
                queue
            },
            pointer,
            keyboard,
            pointer_version,
            keymap: Keymap::new(compile_layout()?),
            down: Vec::new(),
            auto_shift: Vec::new(),
            held: Held::default(),
            agent,
            epoch: Instant::now(),
        };
        me.upload_keymap()?;
        Ok(me)
    }

    fn time(&self) -> u32 {
        self.epoch.elapsed().as_millis() as u32
    }

    fn upload_keymap(&mut self) -> Result<(), String> {
        let mut text = self.keymap.text().into_bytes();
        text.push(0);
        let fd = rustix::fs::memfd_create("freefall-keymap", rustix::fs::MemfdFlags::CLOEXEC)
            .map_err(|err| format!("memfd: {err}"))?;
        let mut file = std::fs::File::from(fd);
        file.write_all(&text).map_err(|err| format!("keymap: {err}"))?;
        self.keyboard.keymap(KEYMAP_FORMAT, file.as_fd(), text.len() as u32);
        self.sync()
    }

    /// Send what is queued and wait until the compositor handled it.
    fn sync(&mut self) -> Result<(), String> {
        self.conn.flush().map_err(e("flush"))?;
        self.queue.roundtrip(&mut State).map(|_| ()).map_err(e("roundtrip"))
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
                let layout = hypr::layout_box(&hypr::monitors()?).ok_or("no monitor")?;
                let (w, h) = (layout[2].round().max(1.0) as u32, layout[3].round().max(1.0) as u32);
                let px = ((x - layout[0]).floor().max(0.0) as u32).min(w - 1);
                let py = ((y - layout[1]).floor().max(0.0) as u32).min(h - 1);
                self.agent.record(*x, *y);
                self.pointer.motion_absolute(t, px, py, w, h);
                self.pointer.frame();
            }
            Op::Button { button, press } => {
                let state = if *press {
                    wl_pointer::ButtonState::Pressed
                } else {
                    wl_pointer::ButtonState::Released
                };
                self.pointer.button(t, keysyms::evdev_button(*button) as u32, state);
                self.pointer.frame();
            }
            Op::Scroll { x_button, count } => {
                let (axis, sign) = match x_button {
                    4 => (wl_pointer::Axis::VerticalScroll, -1),
                    5 => (wl_pointer::Axis::VerticalScroll, 1),
                    6 => (wl_pointer::Axis::HorizontalScroll, -1),
                    _ => (wl_pointer::Axis::HorizontalScroll, 1),
                };
                for _ in 0..*count {
                    self.pointer.axis_source(wl_pointer::AxisSource::Wheel);
                    if self.pointer_version >= 2 {
                        self.pointer.axis_discrete(t, axis, WHEEL_STEP * sign as f64, sign);
                    } else {
                        self.pointer.axis(t, axis, WHEEL_STEP * sign as f64);
                    }
                    self.pointer.frame();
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
                        self.keyboard.key(t, self.shift_code()?, 1);
                        self.auto_shift.push(*keysym);
                        self.keyboard.modifiers(self.modifiers(), 0, 0, 0);
                    }
                    if !self.down.contains(keysym) {
                        self.down.push(*keysym);
                    }
                    self.keyboard.key(t, stroke.code, 1);
                    if keymap::modifier_bit(*keysym) != 0 {
                        self.keyboard.modifiers(self.modifiers(), 0, 0, 0);
                    }
                } else {
                    self.down.retain(|k| k != keysym);
                    self.keyboard.key(t, stroke.code, 0);
                    let had_auto = !self.auto_shift.is_empty();
                    self.auto_shift.retain(|k| k != keysym);
                    if had_auto && !self.shift_held() {
                        self.keyboard.key(t, self.shift_code()?, 0);
                    }
                    if keymap::modifier_bit(*keysym) != 0 || had_auto {
                        self.keyboard.modifiers(self.modifiers(), 0, 0, 0);
                    }
                }
            }
            Op::Sleep { ms } => {
                self.sync()?;
                std::thread::sleep(std::time::Duration::from_millis((*ms).min(10_000)));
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
        self.sync()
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

    fn release(&mut self, events: Vec<PlannedEvent>) -> Result<Vec<String>, String> {
        let names = self.held.names();
        let result = self.post_raw(&events);
        self.held.clear();
        // Whatever the map says, nothing may stay down.
        let left: Vec<u32> = std::mem::take(&mut self.down);
        let t = self.time();
        for k in left {
            if let Some(stroke) = self.keymap.stroke(k) {
                self.keyboard.key(t, stroke.code, 0);
            }
        }
        if !std::mem::take(&mut self.auto_shift).is_empty() {
            self.keyboard.key(t, self.shift_code()?, 0);
        }
        self.keyboard.modifiers(0, 0, 0, 0);
        self.sync()?;
        result.map(|_| names)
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
        let out = cmd
            .stdin(std::process::Stdio::null())
            .output()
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
impl Drop for WlInput {
    fn drop(&mut self) {
        if !self.held.is_empty() || !self.down.is_empty() {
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

fn check_target(events: &[PlannedEvent], target: TargetBinding) -> Result<(), String> {
    let keys = events
        .iter()
        .any(|e| matches!(e, PlannedEvent::KeyDown { .. } | PlannedEvent::Unicode { .. }));
    let points: Vec<(f64, f64)> = events
        .iter()
        .filter_map(|e| match e {
            PlannedEvent::MouseMove { x, y } => Some((*x, *y)),
            _ => None,
        })
        .collect();
    if points.is_empty() && !keys {
        return Ok(());
    }
    let (clients, monitors) = (hypr::clients()?, hypr::monitors()?);
    if !points
        .iter()
        .all(|(x, y)| point_on_target(*x, *y, &clients, &monitors, target))
    {
        return Err("off_target_app: the point is not on the target's window".into());
    }
    if keys {
        let focused = clients
            .iter()
            .find(|c| c.focus_history_id == 0 && c.shown(&monitors))
            .and_then(hypr::Client::pid);
        if focused != Some(target.pid) {
            return Err("off_target_app: the target does not have the keyboard focus".into());
        }
    }
    Ok(())
}

impl Input for WlInput {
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
        if let Some(target) = target {
            check_target(events, target)?;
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
}
