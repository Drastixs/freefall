//! Screen frames on Hyprland: displays and windows from the IPC.
//!
//! - Full screen: `grim -t ppm -o <output> -` (stock on Omarchy), with a
//!   deadline ([`crate::proc::COMMAND_DEADLINE`]); a display that is off
//!   (`dpmsStatus` false) is not grabbed.
//! - Private mode: never the composited screen. Each of the target's windows
//!   comes alone from Hyprland ([`crate::toplevel`], the window's own
//!   surfaces only), and is put at its place (`at`, `size` from the IPC) on
//!   a black canvas of the plan's region at the monitor's scale. So nothing
//!   of another app reaches the frame: not a window below a translucent
//!   target (Omarchy makes terminals translucent), not one over it, not
//!   another app's popup, not a window in an animation, not a layer surface
//!   (bar, launcher, notifications, Freefall's own overlay).
//!
//! Coordinates: display bounds, window rects, `CapturePlan` rects and the
//! pointer are Hyprland layout coordinates (logical pixels). grim gives the
//! output's real pixels (logical size times the monitor scale, after its
//! transform), so the crop scales by `image width / logical width`; a window
//! buffer is its logical size times the scale, and is fit to its rect.
//!
//! Private mode fails closed: the target's windows are read before and
//! after the copies; if they moved, the copies are taken again, and after
//! three tries the frame is all black. A gone target is an error.

use freefall_client_core::backend::{Capture, Frame};
use freefall_client_core::privacy::{CapturePlan, ProcessProbe, TargetBinding, WindowInfo};
use freefall_client_core::protocol::DisplayInfo;

use crate::hypr::{Client, Monitor};
use crate::pixels::{self, Canvas, JPEG_QUALITY, MAX_FRAME_WIDTH};

pub fn intersect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let x1 = a[0].max(b[0]);
    let y1 = a[1].max(b[1]);
    let x2 = (a[0] + a[2]).min(b[0] + b[2]);
    let y2 = (a[1] + a[3]).min(b[1] + b[3]);
    (x2 > x1 && y2 > y1).then_some([x1, y1, x2 - x1, y2 - y1])
}

/// Enabled monitors in Hyprland id order; display N is the N-th (1-based).
pub fn ordered(mut monitors: Vec<Monitor>) -> Vec<Monitor> {
    monitors.retain(|m| !m.disabled);
    monitors.sort_by_key(|m| m.id);
    monitors
}

pub fn display_infos(monitors: &[Monitor]) -> Vec<DisplayInfo> {
    monitors
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let [x, y, w, h] = m.logical();
            DisplayInfo {
                id: i as u32 + 1,
                width_pt: w,
                height_pt: h,
                scale: m.scale,
                origin: [x, y],
            }
        })
        .collect()
}

/// The owning app instance of a window: its pid plus the /proc start time.
pub fn owner(c: &Client, probe: &dyn ProcessProbe) -> Option<TargetBinding> {
    let pid = c.pid()?;
    Some(TargetBinding {
        pid,
        start_time: probe.start_time(pid)?,
    })
}

/// Windows with a live owner, most recently focused first (the closest
/// Hyprland gives to top first).
pub fn window_infos(clients: &[Client], monitors: &[Monitor], probe: &dyn ProcessProbe) -> Vec<WindowInfo> {
    let mut list: Vec<&Client> = clients.iter().collect();
    list.sort_by_key(|c| c.focus_history_id);
    list.into_iter()
        .filter_map(|c| {
            Some(WindowInfo {
                owner: owner(c, probe)?,
                rect: c.rect(),
                on_screen: c.shown(monitors),
            })
        })
        .collect()
}

/// Hyprland draws borders, shadows and (Omarchy, floating windows) a 30 px
/// titlebar outside a window's rect; a titlebar shows the window's title.
/// Other windows count this much bigger: top, then each other side.
pub const DECORATION: [f64; 2] = [40.0, 8.0];

/// A window's rect with room for what Hyprland draws around it.
pub fn decorated(c: &Client) -> [f64; 4] {
    let [x, y, w, h] = c.rect();
    let [top, side] = DECORATION;
    [x - side, y - top, w + 2.0 * side, h + top + side]
}

fn special(c: &Client) -> bool {
    c.workspace.id < 0
}

/// True only when Hyprland's rules put `other` under `target` for sure.
pub fn provably_below(other: &Client, target: &Client) -> bool {
    let plain = |c: &Client| !c.floating && !c.pinned && c.fullscreen == 0;
    // A special workspace is drawn over the regular one on its monitor.
    if special(target) && !special(other) {
        return true;
    }
    if special(other) && !special(target) {
        return false;
    }
    // Tiled windows are drawn under floating and fullscreen ones.
    (target.floating || target.fullscreen > 0) && plain(other)
}

/// Pixel rect of the canvas for a layout rect, scale `s` from `origin`.
/// `outer` rounds outwards (black), else inwards (kept pixels).
fn to_px(r: [f64; 4], origin: [f64; 2], s: f64, outer: bool) -> [i64; 4] {
    let (x1, y1) = ((r[0] - origin[0]) * s, (r[1] - origin[1]) * s);
    let (x2, y2) = (x1 + r[2] * s, y1 + r[3] * s);
    let (x1, y1, x2, y2) = if outer {
        (x1.floor(), y1.floor(), x2.ceil(), y2.ceil())
    } else {
        (x1.ceil(), y1.ceil(), x2.floor(), y2.floor())
    };
    [x1 as i64, y1 as i64, (x2 - x1) as i64, (y2 - y1) as i64]
}

/// Crop a monitor image to `region` (full screen). `monitor` is the
/// monitor's layout rect, `image` its pixels (RGB, any scale).
pub fn compose(image: &Canvas, monitor: [f64; 4], region: [f64; 4]) -> Result<Canvas, String> {
    if monitor[2] <= 0.0 || image.width == 0 {
        return Err("empty monitor".into());
    }
    let s = image.width as f64 / monitor[2];
    let origin = [monitor[0], monitor[1]];
    let region = intersect(region, monitor).ok_or("the region is not on this display")?;
    let [rx, ry, rw, rh] = to_px(region, origin, s, true);
    let rx = rx.clamp(0, image.width as i64);
    let ry = ry.clamp(0, image.height as i64);
    let rw = rw.min(image.width as i64 - rx).max(0);
    let rh = rh.min(image.height as i64 - ry).max(0);
    if rw == 0 || rh == 0 {
        return Err("empty region".into());
    }
    let mut out = Canvas::black(rw as u32, rh as u32);
    // Pixels of `image` inside `r` (canvas pixels of the output) to `out`.
    let copy = |out: &mut Canvas, r: [i64; 4]| {
        let x1 = r[0].max(rx);
        let y1 = r[1].max(ry);
        let x2 = (r[0] + r[2]).min(rx + rw);
        let y2 = (r[1] + r[3]).min(ry + rh);
        for y in y1..y2.max(y1) {
            let src = ((y as usize) * image.width as usize + x1 as usize) * 3;
            let dst = (((y - ry) as usize) * out.width as usize + (x1 - rx) as usize) * 3;
            let n = (x2 - x1).max(0) as usize * 3;
            out.rgb[dst..dst + n].copy_from_slice(&image.rgb[src..src + n]);
        }
    };
    copy(&mut out, [rx, ry, rw, rh]);
    Ok(out)
}

/// A Private frame: `region` (layout) at `scale` pixels per point, black,
/// with each window image drawn into its layout rect (later ones on top).
/// A window image of another size than `rect * scale` (a resize in
/// flight) is fit to the rect, nearest pixel.
pub fn place_windows(region: [f64; 4], scale: f64, windows: &[([f64; 4], &Canvas)]) -> Canvas {
    let s = if scale > 0.0 { scale } else { 1.0 };
    let (cw, ch) = (
        (region[2] * s).round().max(1.0) as u32,
        (region[3] * s).round().max(1.0) as u32,
    );
    let mut out = Canvas::black(cw, ch);
    for (rect, img) in windows {
        if img.width == 0 || img.height == 0 || rect[2] <= 0.0 || rect[3] <= 0.0 {
            continue;
        }
        let Some(r) = intersect(*rect, region) else { continue };
        let x1 = (((r[0] - region[0]) * s).floor().max(0.0) as u32).min(cw);
        let y1 = (((r[1] - region[1]) * s).floor().max(0.0) as u32).min(ch);
        let x2 = (((r[0] + r[2] - region[0]) * s).ceil().max(0.0) as u32).min(cw);
        let y2 = (((r[1] + r[3] - region[1]) * s).ceil().max(0.0) as u32).min(ch);
        let (fx, fy) = (img.width as f64 / rect[2], img.height as f64 / rect[3]);
        for py in y1..y2 {
            // The output pixel's centre in layout points, then in the image.
            let ly = region[1] + (py as f64 + 0.5) / s;
            if ly < rect[1] || ly >= rect[1] + rect[3] {
                continue;
            }
            let sy = (((ly - rect[1]) * fy) as u32).min(img.height - 1) as usize;
            for px in x1..x2 {
                let lx = region[0] + (px as f64 + 0.5) / s;
                if lx < rect[0] || lx >= rect[0] + rect[2] {
                    continue;
                }
                let sx = (((lx - rect[0]) * fx) as u32).min(img.width - 1) as usize;
                let src = (sy * img.width as usize + sx) * 3;
                let dst = (py as usize * cw as usize + px as usize) * 3;
                out.rgb[dst..dst + 3].copy_from_slice(&img.rgb[src..src + 3]);
            }
        }
    }
    out
}

/// The target's shown windows on `display` that `keep` names (each keep
/// rect is one window's rect clipped to the display), oldest focus first so
/// the most recent is drawn on top. None when the plan is stale.
pub fn planned_windows(
    clients: &[Client],
    monitors: &[Monitor],
    target: TargetBinding,
    keep: &[[f64; 4]],
    display: [f64; 4],
) -> Option<Vec<Client>> {
    if keep.is_empty() {
        return None;
    }
    let mut out: Vec<Client> = Vec::new();
    for k in keep {
        let win = clients.iter().find(|c| {
            c.pid() == Some(target.pid)
                && c.shown(monitors)
                && intersect(c.rect(), display) == Some(*k)
                && !out.iter().any(|o| o.address == c.address)
        })?;
        out.push(win.clone());
    }
    out.sort_by_key(|c| std::cmp::Reverse(c.focus_history_id));
    Some(out)
}

/// What must not change while the target's windows are copied: their
/// addresses, places and sizes.
pub fn windows_key(windows: &[Client]) -> Vec<(String, [i32; 2], [i32; 2])> {
    let mut k: Vec<_> = windows.iter().map(|c| (c.address.clone(), c.at, c.size)).collect();
    k.sort();
    k
}

/// The live state of `monitor`: an error when it is gone or off (DPMS),
/// since nothing is drawn on it and a grab would never end.
pub fn live_monitor(monitors: &[Monitor], name: &str) -> Result<Monitor, String> {
    let m = monitors
        .iter()
        .find(|m| m.name == name && !m.disabled)
        .ok_or_else(|| format!("display {name} is gone"))?;
    if !m.dpms_status {
        return Err(format!("display {name} is off (DPMS); no frame until it is on"));
    }
    Ok(m.clone())
}

pub fn encode(canvas: Canvas, owner: Option<TargetBinding>) -> Result<Frame, String> {
    let small = canvas.fit_width(MAX_FRAME_WIDTH);
    Ok(Frame {
        jpeg: small.jpeg(JPEG_QUALITY)?,
        width: small.width,
        height: small.height,
        owner,
    })
}

/// How many times a Private-mode grab is taken again when the target's
/// windows moved.
pub const LAYOUT_TRIES: usize = 3;

/// The IPC, grim and the window export behind [`HyprCapture`], so the rules
/// run in tests.
pub trait Screen {
    fn monitors(&self) -> Result<Vec<Monitor>, String>;
    fn clients(&self) -> Result<Vec<Client>, String>;
    /// One output's pixels (full screen only).
    fn grab(&self, output: &str) -> Result<Canvas, String>;
    /// One window's own pixels, nothing else (Private mode).
    fn grab_window(&self, window: &Client) -> Result<Canvas, String>;
}

/// The real screen: Hyprland IPC, `grim` and the toplevel export.
pub struct Hyprland;

/// `grim` for one output, with the command deadline.
pub fn grim(output: &str) -> Result<Canvas, String> {
    let out = crate::proc::output_within(
        std::process::Command::new("grim").args(["-t", "ppm", "-o", output, "-"]),
        crate::proc::COMMAND_DEADLINE,
    )
    .map_err(|e| format!("{e} (grim is part of Omarchy)"))?;
    if !out.status.success() {
        return Err(format!("grim: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    pixels::from_ppm(&out.stdout)
}

impl Screen for Hyprland {
    fn monitors(&self) -> Result<Vec<Monitor>, String> {
        crate::hypr::monitors()
    }
    fn clients(&self) -> Result<Vec<Client>, String> {
        crate::hypr::clients()
    }
    fn grab(&self, output: &str) -> Result<Canvas, String> {
        grim(output)
    }
    #[cfg(target_os = "linux")]
    fn grab_window(&self, window: &Client) -> Result<Canvas, String> {
        crate::toplevel::capture(&window.address)
    }
    #[cfg(not(target_os = "linux"))]
    fn grab_window(&self, _window: &Client) -> Result<Canvas, String> {
        Err("window capture runs on Linux only".into())
    }
}

pub struct HyprCapture<S: Screen> {
    screen: S,
    probe: Box<dyn ProcessProbe>,
    target: Option<TargetBinding>,
    monitors: Vec<Monitor>,
}

impl<S: Screen> HyprCapture<S> {
    pub fn new(screen: S, probe: Box<dyn ProcessProbe>, target: Option<TargetBinding>) -> Result<Self, String> {
        let monitors = ordered(screen.monitors()?);
        if monitors.is_empty() {
            return Err("Hyprland reports no enabled monitor".into());
        }
        Ok(HyprCapture {
            screen,
            probe,
            target,
            monitors,
        })
    }

    /// Kept for callers of the old API. Private frames hold only the
    /// target's own window surfaces, so no layer (Freefall's overlay
    /// included) is ever in them; the names change nothing.
    pub fn show_layers(self, _namespaces: Vec<String>) -> Self {
        self
    }

    fn live(&self) -> Result<(), String> {
        match self.target {
            Some(t) if self.probe.start_time(t.pid) != Some(t.start_time) => {
                Err("the target exited or its pid was reused".into())
            }
            _ => Ok(()),
        }
    }

    fn private(&self, monitor: &Monitor, plan: &CapturePlan, target: TargetBinding) -> Result<Frame, String> {
        let keep = plan.keep.as_deref().unwrap_or(&[]);
        if keep.is_empty() {
            return Err("no target window".into());
        }
        let mut last_err = None;
        for _ in 0..LAYOUT_TRIES {
            self.live()?;
            let monitors = self.screen.monitors()?;
            let monitor = live_monitor(&monitors, &monitor.name)?;
            let clients = self.screen.clients()?;
            // A plan made from an older layout (the window moved since):
            // try again with the live layout.
            let Some(windows) = planned_windows(&clients, &monitors, target, keep, monitor.logical()) else {
                continue;
            };
            // The export protocol names a window by the low 32 bits of its
            // address only: refuse if another window has the same handle.
            if handles_clash(&clients, &windows)? {
                return Err("window capture: another window has the same capture handle as the target".into());
            }
            let images = match windows
                .iter()
                .map(|w| self.screen.grab_window(w))
                .collect::<Result<Vec<Canvas>, String>>()
            {
                Ok(images) => images,
                Err(err) => {
                    // A popup or an animation that is not complete: try again.
                    last_err = Some(err);
                    continue;
                }
            };
            let after = self.screen.clients()?;
            let still: Vec<Client> = after
                .into_iter()
                .filter(|c| windows.iter().any(|w| w.address == c.address))
                .collect();
            if windows_key(&still) != windows_key(&windows) {
                continue; // the target moved or resized during the copy
            }
            self.live()?;
            let placed: Vec<([f64; 4], &Canvas)> = windows.iter().map(|w| w.rect()).zip(images.iter()).collect();
            return encode(place_windows(plan.region, monitor.scale, &placed), Some(target));
        }
        // Still moving, or the plan is stale: a black frame shows nothing,
        // and the next cycle plans from the live layout.
        if let Some(err) = last_err {
            return Err(err);
        }
        let [_, _, w, h] = plan.region;
        let scale = monitor.scale.max(1e-3);
        encode(
            Canvas::black((w * scale).round().max(1.0) as u32, (h * scale).round().max(1.0) as u32),
            Some(target),
        )
    }
}

/// True when a window that is not one of `windows` has the same export
/// handle (low 32 bits of the address) as one of them.
fn handles_clash(clients: &[Client], windows: &[Client]) -> Result<bool, String> {
    for w in windows {
        let mine = crate::toplevel::handle(&w.address)?;
        for c in clients.iter().filter(|c| c.address != w.address) {
            if crate::toplevel::handle(&c.address).ok() == Some(mine) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl<S: Screen> Capture for HyprCapture<S> {
    fn refresh(&mut self) {
        if let Ok(m) = self.screen.monitors() {
            let m = ordered(m);
            if !m.is_empty() {
                self.monitors = m;
            }
        }
    }

    fn displays(&self) -> Vec<DisplayInfo> {
        display_infos(&self.monitors)
    }

    fn display_bounds(&self, display: u32) -> Option<[f64; 4]> {
        self.monitors
            .get(display.checked_sub(1)? as usize)
            .map(Monitor::logical)
    }

    fn windows(&self) -> Vec<WindowInfo> {
        match (self.screen.clients(), self.screen.monitors()) {
            (Ok(c), Ok(m)) => window_infos(&c, &m, self.probe.as_ref()),
            // No list means no target window: Private mode sends no frame.
            _ => Vec::new(),
        }
    }

    fn grab(&mut self, display: u32, plan: &CapturePlan) -> Result<Frame, String> {
        let monitor = self
            .monitors
            .get(display.checked_sub(1).ok_or("unknown display")? as usize)
            .ok_or("unknown display")?
            .clone();
        match (self.target, &plan.keep) {
            (Some(target), Some(_)) => self.private(&monitor, plan, target),
            (None, None) => {
                let monitor = live_monitor(&self.screen.monitors()?, &monitor.name)?;
                let image = self.screen.grab(&monitor.name)?;
                encode(compose(&image, monitor.logical(), plan.region)?, None)
            }
            _ => Err("capture plan does not match the session's scope".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hypr::{parse_clients, parse_monitors};
    use std::cell::RefCell;
    use std::collections::HashMap;

    const MONITORS: &str = include_str!("../fixtures/hypr/monitors.json");
    const CLIENTS: &str = include_str!("../fixtures/hypr/clients.json");

    struct Probe(HashMap<u32, u64>);
    impl ProcessProbe for Probe {
        fn start_time(&self, pid: u32) -> Option<u64> {
            self.0.get(&pid).copied()
        }
    }
    fn probe() -> Probe {
        Probe(HashMap::from([(5303, 100), (5305, 200)]))
    }
    const TILED: TargetBinding = TargetBinding {
        pid: 5303,
        start_time: 100,
    };
    const FLOAT: TargetBinding = TargetBinding {
        pid: 5305,
        start_time: 200,
    };
    const SCREEN: [f64; 4] = [0.0, 0.0, 1920.0, 1080.0];

    #[test]
    fn displays_and_windows_in_layout_coordinates() {
        let m = ordered(parse_monitors(MONITORS).unwrap());
        let d = display_infos(&m);
        assert_eq!((d[0].id, d[0].width_pt, d[0].origin), (1, 1920.0, [0.0, 0.0]));
        let w = window_infos(&parse_clients(CLIENTS).unwrap(), &m, &probe());
        assert_eq!(w.len(), 2);
        assert_eq!((w[0].owner, w[0].rect), (TILED, [12.0, 38.0, 1896.0, 1030.0]));
        assert!(w.iter().all(|w| w.on_screen));
        let none = window_infos(&parse_clients(CLIENTS).unwrap(), &m, &Probe(HashMap::new()));
        assert!(none.is_empty(), "no live owner, no window");
    }

    #[test]
    fn a_shared_capture_handle_is_refused() {
        let c = parse_clients(CLIENTS).unwrap();
        let target = vec![c[1].clone()];
        assert_eq!(handles_clash(&c, &target), Ok(false));
        let mut twin = c.clone();
        // Same low 32 bits, 4 GiB apart.
        let low = crate::toplevel::handle(&c[1].address).unwrap();
        twin[0].address = format!("0x1{low:08x}");
        assert_eq!(handles_clash(&twin, &target), Ok(true));
    }

    #[test]
    fn private_plans_name_only_the_targets_shown_windows() {
        let (m, c) = (parse_monitors(MONITORS).unwrap(), parse_clients(CLIENTS).unwrap());
        let keep = [[700.0, 300.0, 640.0, 400.0]];
        let w = planned_windows(&c, &m, FLOAT, &keep, SCREEN).unwrap();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].pid(), Some(5305));
        assert!(planned_windows(&c, &m, FLOAT, &[], SCREEN).is_none(), "no keep");
        assert!(
            planned_windows(&c, &m, FLOAT, &[[12.0, 38.0, 1896.0, 1030.0]], SCREEN).is_none(),
            "another app's rect"
        );
        let mut away = c.clone();
        away[1].workspace.id = 4;
        assert!(planned_windows(&away, &m, FLOAT, &keep, SCREEN).is_none(), "not shown");
        // Two target windows: the older focus is drawn first, the newer on top.
        let mut two = c.clone();
        two[0].pid = 5305;
        let both = [[12.0, 38.0, 1896.0, 1030.0], [700.0, 300.0, 640.0, 400.0]];
        let w = planned_windows(&two, &m, FLOAT, &both, SCREEN).unwrap();
        assert_eq!(w.iter().map(|c| c.focus_history_id).collect::<Vec<_>>(), vec![1, 0]);
        let mut off = m.clone();
        off[0].dpms_status = false;
        assert!(live_monitor(&off, "Virtual-1").unwrap_err().contains("DPMS"));
        assert!(live_monitor(&m, "HDMI-9").is_err());
        assert_eq!(live_monitor(&m, "Virtual-1").unwrap().name, "Virtual-1");
    }

    #[test]
    fn windows_go_to_their_place_at_the_monitor_scale() {
        // Region (100, 50) 40x20 points at scale 2: 80x40 pixels.
        let region = [100.0, 50.0, 40.0, 20.0];
        let mut win = Canvas::black(20, 20); // a 10x10-point window at 2x
        for (i, v) in win.rgb.iter_mut().enumerate() {
            *v = if (i / 3) % 20 < 10 { 100 } else { 200 }; // left half 100, right 200
        }
        let out = place_windows(region, 2.0, &[([110.0, 55.0, 10.0, 10.0], &win)]);
        assert_eq!((out.width, out.height), (80, 40));
        let px = |x: usize, y: usize| out.rgb[(y * 80 + x) * 3];
        assert_eq!(px(19, 10), 0, "left of the window");
        assert_eq!(px(20, 10), 100, "the window's first column");
        assert_eq!(px(29, 29), 100);
        assert_eq!(px(30, 29), 200);
        assert_eq!(px(39, 29), 200, "its last column");
        assert_eq!(px(40, 29), 0, "right of it");
        assert_eq!(px(25, 30), 0, "below it");
        // An image of another size (resize in flight) fills the rect; a
        // window partly out of the region is clipped.
        let small = painted(5, 5);
        let out = place_windows(region, 2.0, &[([130.0, 40.0, 20.0, 20.0], &small)]);
        assert_eq!(out.rgb[60 * 3], 200);
        assert_eq!(out.rgb[(19 * 80 + 79) * 3], 200);
        assert_eq!(out.rgb[(20 * 80 + 79) * 3], 0);
        assert_eq!(out.rgb[59 * 3], 0);
    }

    #[test]
    fn stacking_rules() {
        let c = parse_clients(CLIENTS).unwrap();
        let (tiled, float) = (&c[0], &c[1]);
        assert!(provably_below(tiled, float));
        assert!(!provably_below(float, tiled));
        let mut full = tiled.clone();
        full.fullscreen = 2;
        assert!(!provably_below(&full, float), "fullscreen is over floating");
        let mut pinned = tiled.clone();
        pinned.pinned = true;
        assert!(!provably_below(&pinned, float));
        let mut scratch = float.clone();
        scratch.workspace.id = -98;
        assert!(!provably_below(&scratch, tiled), "special workspace is on top");
        assert!(provably_below(float, &scratch));
    }

    fn painted(w: u32, h: u32) -> Canvas {
        let mut c = Canvas::black(w, h);
        c.rgb.fill(200);
        c
    }

    #[test]
    fn compose_crops_at_any_scale() {
        // A 2x monitor at layout (100, 0), 40x20 logical, 80x40 pixels.
        let img = painted(80, 40);
        let mon = [100.0, 0.0, 40.0, 20.0];
        let out = compose(&img, mon, mon).unwrap();
        assert_eq!((out.width, out.height), (80, 40));
        assert!(out.rgb.iter().all(|v| *v == 200));
        let out = compose(&img, mon, [110.0, 0.0, 20.0, 10.0]).unwrap();
        assert_eq!((out.width, out.height), (40, 20));
        assert!(compose(&img, mon, [0.0, 0.0, 50.0, 50.0]).is_err());
    }

    /// What the fake desktop shows: the target's window is translucent over
    /// a tiled window with secret text (grey 200 everywhere on the screen,
    /// 77 in a window copy).
    struct FakeScreen {
        monitors: RefCell<Vec<Monitor>>,
        clients: RefCell<Vec<Vec<Client>>>,
        grabs: RefCell<usize>,
        window_grabs: RefCell<Vec<String>>,
    }
    impl Screen for FakeScreen {
        fn monitors(&self) -> Result<Vec<Monitor>, String> {
            Ok(self.monitors.borrow().clone())
        }
        fn clients(&self) -> Result<Vec<Client>, String> {
            let mut q = self.clients.borrow_mut();
            Ok(if q.len() > 1 { q.remove(0) } else { q[0].clone() })
        }
        fn grab(&self, output: &str) -> Result<Canvas, String> {
            assert_eq!(output, "Virtual-1");
            *self.grabs.borrow_mut() += 1;
            Ok(painted(1920, 1080))
        }
        fn grab_window(&self, window: &Client) -> Result<Canvas, String> {
            self.window_grabs.borrow_mut().push(window.address.clone());
            let mut c = Canvas::black(window.size[0] as u32, window.size[1] as u32);
            c.rgb.fill(77);
            Ok(c)
        }
    }

    #[test]
    fn full_screen_and_private_frames_through_the_trait() {
        use freefall_client_core::privacy::{CaptureScope, plan_capture};
        let screen = |queue: Vec<Vec<Client>>| FakeScreen {
            monitors: RefCell::new(parse_monitors(MONITORS).unwrap()),
            clients: RefCell::new(queue),
            grabs: RefCell::new(0),
            window_grabs: RefCell::new(Vec::new()),
        };
        let c = parse_clients(CLIENTS).unwrap();
        let mut full = HyprCapture::new(screen(vec![c.clone()]), Box::new(probe()), None).unwrap();
        let b = full.display_bounds(1).unwrap();
        let plan = plan_capture(&CaptureScope::FullScreen { display: 1 }, b, &full.windows()).unwrap();
        let f = full.grab(1, &plan).unwrap();
        assert_eq!((f.width, f.height, f.owner), (1920, 1080, None));

        let mut private = HyprCapture::new(screen(vec![c.clone()]), Box::new(probe()), Some(FLOAT)).unwrap();
        let scope = CaptureScope::Private {
            display: 1,
            binding: FLOAT,
            name: "foot".into(),
        };
        let plan = plan_capture(&scope, b, &private.windows()).unwrap();
        let f = private.grab(1, &plan).unwrap();
        assert_eq!(f.owner, Some(FLOAT));
        assert_eq!((f.width, f.height), (656, 416), "the window plus 8 points of padding");
        assert_eq!(*private.screen.grabs.borrow(), 0, "Private mode never grabs the screen");
        assert_eq!(*private.screen.window_grabs.borrow(), vec![c[1].address.clone()]);
        assert!(full.grab(1, &plan).is_err(), "a Private plan in a full-screen session");

        // The pixels are the window copy, never the screen (200) below it.
        let canvas = {
            let w = private.screen.grab_window(&c[1]).unwrap();
            place_windows(plan.region, 1.0, &[(c[1].rect(), &w)])
        };
        assert!(canvas.rgb.iter().all(|v| *v == 77 || *v == 0));
        assert_eq!(f.jpeg, encode(canvas, None).unwrap().jpeg);

        // The target moves during every copy: three tries, then black.
        let mut moving = Vec::new();
        for i in 0..20 {
            let mut c = c.clone();
            c[1].size[0] += i;
            moving.push(c);
        }
        // The first read matches the plan; each later read moved again.
        moving[0] = c.clone();
        let mut cap = HyprCapture::new(screen(moving), Box::new(probe()), Some(FLOAT)).unwrap();
        let f = cap.grab(1, &plan).unwrap();
        assert!(!cap.screen.window_grabs.borrow().is_empty());
        let black = encode(Canvas::black(f.width, f.height), None).unwrap();
        assert_eq!(f.jpeg, black.jpeg, "an all-black frame");
        // Another app's window moving does not matter: it is not in the frame.
        let mut others = Vec::new();
        for i in 0..20 {
            let mut c = c.clone();
            c[0].at[0] += i;
            others.push(c);
        }
        let mut cap = HyprCapture::new(screen(others), Box::new(probe()), Some(FLOAT)).unwrap();
        assert_ne!(cap.grab(1, &plan).unwrap().jpeg, black.jpeg);
        assert_eq!(cap.screen.window_grabs.borrow().len(), 1);
        // The target moved since the plan: nothing copied, a black frame.
        let mut moved = c.clone();
        moved[1].at[0] += 50;
        let mut cap = HyprCapture::new(screen(vec![moved]), Box::new(probe()), Some(FLOAT)).unwrap();
        assert_eq!(cap.grab(1, &plan).unwrap().jpeg, black.jpeg);
        assert!(cap.screen.window_grabs.borrow().is_empty());
        // The target is gone: an error, never a frame.
        let mut cap = HyprCapture::new(screen(vec![c.clone()]), Box::new(Probe(HashMap::new())), Some(FLOAT)).unwrap();
        assert!(cap.grab(1, &plan).is_err());
        // The display is off (DPMS): an error at once, nothing grabbed.
        for target in [None, Some(FLOAT)] {
            let mut cap = HyprCapture::new(screen(vec![c.clone()]), Box::new(probe()), target).unwrap();
            cap.screen.monitors.borrow_mut()[0].dpms_status = false;
            let plan = if target.is_some() {
                plan.clone()
            } else {
                plan_capture(&CaptureScope::FullScreen { display: 1 }, b, &[]).unwrap()
            };
            assert!(cap.grab(1, &plan).unwrap_err().contains("DPMS"));
            assert_eq!(*cap.screen.grabs.borrow(), 0);
            assert!(cap.screen.window_grabs.borrow().is_empty());
        }
    }
}
