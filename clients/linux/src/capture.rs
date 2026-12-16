//! Screen frames on Hyprland: displays and windows from the IPC, pixels from
//! `grim -t ppm -o <output> -` (stock on Omarchy).
//!
//! Coordinates: display bounds, window rects, `CapturePlan` rects and the
//! pointer are Hyprland layout coordinates (logical pixels). grim gives the
//! output's real pixels (logical size times the monitor scale, after its
//! transform), so the crop scales by `image width / logical width`.
//!
//! Private mode fails closed. Hyprland reports no z-order beyond floating,
//! fullscreen, pinned and the special workspace, so the frame keeps only the
//! target's window rects, and paints black every part of them that another
//! window may cover (any other window that is not provably below) and every
//! layer surface drawn over windows (bar, dock, notifications, launcher,
//! and also Freefall's own overlay, which shows answers and settings). A
//! caller can name layer namespaces to keep instead ([`HyprCapture::show_layers`]);
//! it must then keep other apps' content out of them during Private mode.
//! The layout is read before and after the grab: if it changed, the grab is
//! taken again, and after three tries the frame is all black.

use freefall_client_core::backend::{Capture, Frame};
use freefall_client_core::privacy::{CapturePlan, ProcessProbe, TargetBinding, WindowInfo};
use freefall_client_core::protocol::DisplayInfo;

use crate::hypr::{Client, Layer, Monitor};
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

/// What a Private-mode frame of `display` may show: `plan.keep` must be the
/// target's own shown windows (clipped to the display), else no frame.
/// Returns the rects (layout coordinates) to paint black inside them.
/// Layers whose namespace is in `shown_layers` are not painted black.
#[allow(clippy::too_many_arguments)]
pub fn private_mask(
    clients: &[Client],
    layers: &[Layer],
    shown_layers: &[String],
    monitors: &[Monitor],
    target: TargetBinding,
    probe: &dyn ProcessProbe,
    keep: &[[f64; 4]],
    display: [f64; 4],
) -> Result<Vec<[f64; 4]>, String> {
    if probe.start_time(target.pid) != Some(target.start_time) {
        return Err("the target exited or its pid was reused".into());
    }
    let shown: Vec<&Client> = clients.iter().filter(|c| c.shown(monitors)).collect();
    let is_target = |c: &Client| c.pid() == Some(target.pid);
    if keep.is_empty() {
        return Err("no target window".into());
    }
    let mut black = Vec::new();
    for k in keep {
        let win = shown
            .iter()
            .find(|c| is_target(c) && intersect(c.rect(), display) == Some(*k))
            .ok_or("a planned window is no longer the target's")?;
        for other in shown.iter().filter(|c| !is_target(c)) {
            if let Some(r) = intersect(decorated(other), *k)
                && !provably_below(other, win)
            {
                black.push(r);
            }
        }
        for layer in layers.iter().filter(|l| !shown_layers.contains(&l.namespace)) {
            if let Some(r) = intersect(layer.rect(), *k) {
                black.push(r);
            }
        }
    }
    Ok(black)
}

/// What could change what a Private-mode frame shows: every shown window's
/// place and stacking flags, the shown workspaces and the layers over windows.
pub fn layout_key(clients: &[Client], layers: &[Layer], monitors: &[Monitor]) -> String {
    let mut parts: Vec<String> = clients
        .iter()
        .filter(|c| c.shown(monitors))
        .map(|c| {
            format!(
                "{} {} {:?} {:?} {} {} {} {}",
                c.address, c.pid, c.at, c.size, c.workspace.id, c.floating, c.pinned, c.fullscreen
            )
        })
        .collect();
    parts.sort();
    parts.extend(layers.iter().map(|l| format!("{:?}", l.rect())));
    parts.extend(monitors.iter().map(|m| format!("{} {:?}", m.name, m.shown())));
    parts.join("\n")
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

/// Crop a monitor image to `plan.region`; in Private mode keep only
/// `plan.keep` and paint `black` over it. `monitor` is the monitor's layout
/// rect, `image` its pixels (RGB, any scale).
pub fn compose(image: &Canvas, monitor: [f64; 4], plan: &CapturePlan, black: &[[f64; 4]]) -> Result<Canvas, String> {
    if monitor[2] <= 0.0 || image.width == 0 {
        return Err("empty monitor".into());
    }
    let s = image.width as f64 / monitor[2];
    let origin = [monitor[0], monitor[1]];
    let region = intersect(plan.region, monitor).ok_or("the region is not on this display")?;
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
    match &plan.keep {
        None => copy(&mut out, [rx, ry, rw, rh]),
        Some(keep) => {
            for k in keep {
                copy(&mut out, to_px(*k, origin, s, false));
            }
            for b in black {
                let [x, y, w, h] = to_px(*b, origin, s, true);
                let (x1, y1) = ((x - rx).max(0), (y - ry).max(0));
                let (x2, y2) = ((x + w - rx).min(rw), (y + h - ry).min(rh));
                for yy in y1..y2.max(y1) {
                    let d = ((yy as usize) * out.width as usize + x1 as usize) * 3;
                    let n = (x2 - x1).max(0) as usize * 3;
                    out.rgb[d..d + n].fill(0);
                }
            }
        }
    }
    Ok(out)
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

/// How many times a Private-mode grab is taken again when the layout changed.
pub const LAYOUT_TRIES: usize = 3;

/// The IPC and grim behind [`HyprCapture`], so the rules run in tests.
pub trait Screen {
    fn monitors(&self) -> Result<Vec<Monitor>, String>;
    fn clients(&self) -> Result<Vec<Client>, String>;
    fn layers(&self) -> Result<Vec<Layer>, String>;
    /// One output's pixels.
    fn grab(&self, output: &str) -> Result<Canvas, String>;
}

/// The real screen: Hyprland IPC and `grim`.
pub struct Hyprland;

impl Screen for Hyprland {
    fn monitors(&self) -> Result<Vec<Monitor>, String> {
        crate::hypr::monitors()
    }
    fn clients(&self) -> Result<Vec<Client>, String> {
        crate::hypr::clients()
    }
    fn layers(&self) -> Result<Vec<Layer>, String> {
        crate::hypr::layers_over_windows()
    }
    fn grab(&self, output: &str) -> Result<Canvas, String> {
        let out = std::process::Command::new("grim")
            .args(["-t", "ppm", "-o", output, "-"])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .output()
            .map_err(|e| format!("grim: {e} (grim is part of Omarchy)"))?;
        if !out.status.success() {
            return Err(format!("grim: {}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        pixels::from_ppm(&out.stdout)
    }
}

pub struct HyprCapture<S: Screen> {
    screen: S,
    probe: Box<dyn ProcessProbe>,
    target: Option<TargetBinding>,
    monitors: Vec<Monitor>,
    shown_layers: Vec<String>,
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
            shown_layers: Vec::new(),
        })
    }

    /// Layer namespaces (exact) that Private frames show instead of painting
    /// black, e.g. `freefall-overlay`. Whoever draws them must keep other
    /// apps' content (and its own answers) off them while Private mode runs.
    pub fn show_layers(mut self, namespaces: Vec<String>) -> Self {
        self.shown_layers = namespaces;
        self
    }

    fn private(&self, monitor: &Monitor, plan: &CapturePlan, target: TargetBinding) -> Result<Frame, String> {
        let keep = plan.keep.as_deref().unwrap_or(&[]);
        if self.probe.start_time(target.pid) != Some(target.start_time) {
            return Err("the target exited or its pid was reused".into());
        }
        for _ in 0..LAYOUT_TRIES {
            let (monitors, clients, layers) = (self.screen.monitors()?, self.screen.clients()?, self.screen.layers()?);
            let before = layout_key(&clients, &layers, &monitors);
            // A plan made from an older layout (the window moved since): no
            // pixels from it; try again with the live layout.
            let Ok(black) = private_mask(
                &clients,
                &layers,
                &self.shown_layers,
                &monitors,
                target,
                self.probe.as_ref(),
                keep,
                monitor.logical(),
            ) else {
                continue;
            };
            let image = self.screen.grab(&monitor.name)?;
            let (m2, c2, l2) = (self.screen.monitors()?, self.screen.clients()?, self.screen.layers()?);
            if layout_key(&c2, &l2, &m2) != before {
                continue; // something moved during the grab: take it again
            }
            return encode(compose(&image, monitor.logical(), plan, &black)?, Some(target));
        }
        // Still moving, or the plan is stale: a black frame shows nothing,
        // and the next cycle plans from the live layout.
        let [_, _, w, h] = plan.region;
        encode(Canvas::black(w.max(1.0) as u32, h.max(1.0) as u32), Some(target))
    }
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
                let image = self.screen.grab(&monitor.name)?;
                encode(compose(&image, monitor.logical(), plan, &[])?, None)
            }
            _ => Err("capture plan does not match the session's scope".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hypr::{parse_clients, parse_layers_over_windows, parse_monitors};
    use std::cell::RefCell;
    use std::collections::HashMap;

    const MONITORS: &str = include_str!("../fixtures/hypr/monitors.json");
    const CLIENTS: &str = include_str!("../fixtures/hypr/clients.json");
    const LAYERS: &str = include_str!("../fixtures/hypr/layers.json");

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
    fn private_mode_blacks_out_what_may_cover_the_target() {
        let (m, c, l) = (
            parse_monitors(MONITORS).unwrap(),
            parse_clients(CLIENTS).unwrap(),
            parse_layers_over_windows(LAYERS).unwrap(),
        );
        // The tiled window: the floating one is over it, and so are the bar,
        // dock and notification layers where they cross it.
        let keep = [[12.0, 38.0, 1896.0, 1030.0]];
        let black = private_mask(&c, &l, &[], &m, TILED, &probe(), &keep, SCREEN).unwrap();
        assert!(
            black.contains(&[692.0, 260.0, 656.0, 448.0]),
            "floating window above, with its titlebar"
        );
        assert!(black.contains(&[1341.0, 38.0, 567.0, 1030.0]), "notifications");
        assert!(black.contains(&[12.0, 873.0, 1896.0, 195.0]), "dock");
        assert!(!black.iter().any(|r| r[1] < 38.0), "the bar does not cross it");
        // The floating window: the tiled one is under it for sure.
        let keep = [[700.0, 300.0, 640.0, 400.0]];
        let black = private_mask(&c, &[], &[], &m, FLOAT, &probe(), &keep, SCREEN).unwrap();
        assert!(black.is_empty(), "{black:?}");
        // A full-screen overlay blacks out all; only named layers are kept.
        let overlay = |namespace: &str| Layer {
            x: 0,
            y: 0,
            w: 1920,
            h: 1080,
            namespace: namespace.into(),
            pid: 1,
        };
        let layers = [overlay("freefall-overlay")];
        let black = private_mask(&c, &layers, &[], &m, FLOAT, &probe(), &keep, SCREEN).unwrap();
        assert_eq!(black, keep.to_vec());
        let shown = ["freefall-overlay".to_string()];
        let black = private_mask(&c, &layers, &shown, &m, FLOAT, &probe(), &keep, SCREEN).unwrap();
        assert!(black.is_empty(), "{black:?}");
        let black = private_mask(&c, &[overlay("walker")], &shown, &m, FLOAT, &probe(), &keep, SCREEN).unwrap();
        assert_eq!(black, keep.to_vec());
        // Two floating windows: no z-order, so the overlap goes black.
        let mut both = c.clone();
        both[0].floating = true;
        let black = private_mask(&both, &[], &[], &m, FLOAT, &probe(), &keep, SCREEN).unwrap();
        assert_eq!(
            black,
            vec![[700.0, 300.0, 640.0, 400.0]],
            "the other one's rect and titlebar, inside this one"
        );
        // A rect that is not the target's, a gone target, no keep: no frame.
        assert!(
            private_mask(
                &c,
                &l,
                &[],
                &m,
                FLOAT,
                &probe(),
                &[[12.0, 38.0, 1896.0, 1030.0]],
                SCREEN
            )
            .is_err()
        );
        let gone = TargetBinding {
            pid: 5305,
            start_time: 1,
        };
        assert!(private_mask(&c, &l, &[], &m, gone, &probe(), &keep, SCREEN).is_err());
        assert!(private_mask(&c, &l, &[], &m, FLOAT, &probe(), &[], SCREEN).is_err());
        // The target on another workspace is not shown.
        let mut away = c.clone();
        away[1].workspace.id = 4;
        assert!(private_mask(&away, &l, &[], &m, FLOAT, &probe(), &keep, SCREEN).is_err());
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
    fn compose_crops_keeps_and_blacks_at_any_scale() {
        // A 2x monitor at layout (100, 0), 40x20 logical, 80x40 pixels.
        let img = painted(80, 40);
        let mon = [100.0, 0.0, 40.0, 20.0];
        let full = CapturePlan {
            region: mon,
            keep: None,
            windows: None,
        };
        let out = compose(&img, mon, &full, &[]).unwrap();
        assert_eq!((out.width, out.height), (80, 40));
        assert!(out.rgb.iter().all(|v| *v == 200));
        let plan = CapturePlan {
            region: [110.0, 0.0, 20.0, 10.0],
            keep: Some(vec![[110.0, 0.0, 10.0, 10.0]]),
            windows: Some(1),
        };
        let out = compose(&img, mon, &plan, &[[110.0, 0.0, 2.0, 2.0]]).unwrap();
        assert_eq!((out.width, out.height), (40, 20));
        let px = |x: usize, y: usize| out.rgb[(y * 40 + x) * 3];
        assert_eq!(px(0, 0), 0, "blacked out");
        assert_eq!(px(3, 3), 0, "blacked out (2 logical = 4 pixels)");
        assert_eq!(px(5, 5), 200, "kept");
        assert_eq!(px(19, 19), 200, "kept");
        assert_eq!(px(20, 0), 0, "outside keep");
        assert!(
            compose(
                &img,
                mon,
                &CapturePlan {
                    region: [0.0, 0.0, 50.0, 50.0],
                    ..full.clone()
                },
                &[]
            )
            .is_err()
        );
    }

    struct FakeScreen {
        monitors: Vec<Monitor>,
        clients: RefCell<Vec<Vec<Client>>>,
        layers: Vec<Layer>,
        grabs: RefCell<usize>,
    }
    impl Screen for FakeScreen {
        fn monitors(&self) -> Result<Vec<Monitor>, String> {
            Ok(self.monitors.clone())
        }
        fn clients(&self) -> Result<Vec<Client>, String> {
            let mut q = self.clients.borrow_mut();
            Ok(if q.len() > 1 { q.remove(0) } else { q[0].clone() })
        }
        fn layers(&self) -> Result<Vec<Layer>, String> {
            Ok(self.layers.clone())
        }
        fn grab(&self, output: &str) -> Result<Canvas, String> {
            assert_eq!(output, "Virtual-1");
            *self.grabs.borrow_mut() += 1;
            Ok(painted(1920, 1080))
        }
    }

    #[test]
    fn full_screen_and_private_frames_through_the_trait() {
        use freefall_client_core::privacy::{CaptureScope, plan_capture};
        let screen = |queue: Vec<Vec<Client>>| FakeScreen {
            monitors: parse_monitors(MONITORS).unwrap(),
            clients: RefCell::new(queue),
            layers: vec![],
            grabs: RefCell::new(0),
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
        assert!(full.grab(1, &plan).is_err(), "a Private plan in a full-screen session");

        // Another window moves during every grab: three tries, then black.
        let mut moving = Vec::new();
        for i in 0..20 {
            let mut c = c.clone();
            c[0].at[0] += i;
            moving.push(c);
        }
        let mut cap = HyprCapture::new(screen(moving), Box::new(probe()), Some(FLOAT)).unwrap();
        let f = cap.grab(1, &plan).unwrap();
        assert_eq!(*cap.screen.grabs.borrow(), LAYOUT_TRIES);
        assert_eq!(f.owner, Some(FLOAT));
        let black = encode(Canvas::black(f.width, f.height), None).unwrap();
        assert_eq!(f.jpeg, black.jpeg, "an all-black frame");
        // The target moved since the plan: nothing grabbed, a black frame.
        let mut moved = c.clone();
        moved[1].at[0] += 50;
        let mut cap = HyprCapture::new(screen(vec![moved]), Box::new(probe()), Some(FLOAT)).unwrap();
        assert_eq!(cap.grab(1, &plan).unwrap().owner, Some(FLOAT));
        assert_eq!(*cap.screen.grabs.borrow(), 0);
        // The target is gone: an error, never a frame.
        let mut cap = HyprCapture::new(screen(vec![c.clone()]), Box::new(Probe(HashMap::new())), Some(FLOAT)).unwrap();
        assert!(cap.grab(1, &plan).is_err());
    }
}
