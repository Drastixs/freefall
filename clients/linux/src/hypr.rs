//! Hyprland IPC: the request socket
//! `$XDG_RUNTIME_DIR/hypr/$HYPRLAND_INSTANCE_SIGNATURE/.socket.sock`.
//!
//! One request per connection: write `j/<query>`, read the JSON answer until
//! the compositor closes the socket. Hyprland 0.57 takes Lua for
//! `dispatch`, but the `j/...` queries still answer JSON; this module only
//! queries. One query is Lua (`repl`, read only): the layers' keyboard
//! interactivity, which `j/layers` does not give.
//!
//! All rects are in Hyprland's global layout coordinates (logical pixels,
//! the space of `cursorpos`). The parsers are pure and tested on any OS with
//! JSON recorded on a stock Omarchy 4.6.1 VM (`fixtures/hypr/`).

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;

/// A request that takes longer than this is a failure: the caller fails closed.
pub const TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct WorkspaceRef {
    /// Missing for an empty `specialWorkspace` (none shown).
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Monitor {
    pub id: i64,
    pub name: String,
    /// Top-left in layout coordinates.
    pub x: i32,
    pub y: i32,
    /// The mode in pixels, before transform and scale.
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// wl_output transform: 1, 3, 5 and 7 turn by 90 or 270 degrees.
    #[serde(default)]
    pub transform: u32,
    #[serde(default)]
    pub focused: bool,
    #[serde(rename = "activeWorkspace", default)]
    pub active_workspace: WorkspaceRef,
    /// A special workspace (scratchpad) shown over the active one, when its
    /// name is not empty.
    #[serde(rename = "specialWorkspace", default)]
    pub special_workspace: WorkspaceRef,
    #[serde(default)]
    pub disabled: bool,
    /// False while the display is off (DPMS): nothing is drawn on it, so a
    /// grab of it would wait for ever.
    #[serde(rename = "dpmsStatus", default = "yes")]
    pub dpms_status: bool,
}

fn yes() -> bool {
    true
}

impl Monitor {
    /// `[x, y, w, h]` in layout coordinates (logical pixels).
    pub fn logical(&self) -> [f64; 4] {
        let (w, h) = if self.transform % 2 == 1 {
            (self.height, self.width)
        } else {
            (self.width, self.height)
        };
        let s = if self.scale > 0.0 { self.scale } else { 1.0 };
        [self.x as f64, self.y as f64, w as f64 / s, h as f64 / s]
    }

    /// Workspace ids shown on this monitor now.
    pub fn shown(&self) -> Vec<i64> {
        let mut out = vec![self.active_workspace.id];
        if !self.special_workspace.name.is_empty() {
            out.push(self.special_workspace.id);
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Client {
    pub address: String,
    /// -1 or 0 when Hyprland does not know it.
    pub pid: i64,
    pub at: [i32; 2],
    pub size: [i32; 2],
    pub workspace: WorkspaceRef,
    #[serde(default)]
    pub mapped: bool,
    #[serde(default)]
    pub hidden: bool,
    #[serde(default)]
    pub floating: bool,
    #[serde(default)]
    pub pinned: bool,
    /// 0 none, 1 maximized, 2 fullscreen.
    #[serde(default)]
    pub fullscreen: i64,
    /// 0 is the focused window, then older focus.
    #[serde(rename = "focusHistoryID", default)]
    pub focus_history_id: i64,
    #[serde(default)]
    pub monitor: i64,
    #[serde(default)]
    pub class: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub xwayland: bool,
}

impl Client {
    pub fn rect(&self) -> [f64; 4] {
        [
            self.at[0] as f64,
            self.at[1] as f64,
            self.size[0] as f64,
            self.size[1] as f64,
        ]
    }
    pub fn pid(&self) -> Option<u32> {
        u32::try_from(self.pid).ok().filter(|p| *p > 0)
    }
    /// On a workspace a monitor shows, mapped and not hidden.
    pub fn shown(&self, monitors: &[Monitor]) -> bool {
        self.mapped
            && !self.hidden
            && self.size[0] > 0
            && self.size[1] > 0
            && monitors
                .iter()
                .any(|m| !m.disabled && m.shown().contains(&self.workspace.id))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
pub struct CursorPos {
    pub x: f64,
    pub y: f64,
}

/// A layer-shell surface (bar, dock, notifications, launcher, lock).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Layer {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub pid: i64,
}

impl Layer {
    pub fn rect(&self) -> [f64; 4] {
        [self.x as f64, self.y as f64, self.w as f64, self.h as f64]
    }
}

/// A layer surface as the Lua API gives it, with its keyboard interactivity
/// (0 none, 1 exclusive, 2 on demand).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerFocus {
    pub namespace: String,
    /// 0 background, 1 bottom, 2 top, 3 overlay.
    pub level: u32,
    pub keyboard: u32,
    pub mapped: bool,
}

/// The namespace of Freefall's own overlay (the daemon's layer surface).
pub const FREEFALL_OVERLAY: &str = "freefall-overlay";

/// Lua for `repl`: one line per layer, `level TAB keyboard TAB mapped TAB
/// namespace`, and `end` last so a cut answer is not taken for no layers.
pub const LAYER_FOCUS_LUA: &str = "local o={} for _,l in ipairs(hl.get_layers()) do \
o[#o+1]=string.format('%d\\t%d\\t%s\\t%s',l.layer,l.keyboard_interactivity,tostring(l.mapped),l.namespace) end \
o[#o+1]='end' return table.concat(o,'\\n')";

pub fn parse_layer_focus(text: &str) -> Result<Vec<LayerFocus>, String> {
    let bad = || {
        format!(
            "hyprland layers (lua): unexpected answer {:?}",
            text.chars().take(80).collect::<String>()
        )
    };
    let mut lines: Vec<&str> = text.trim_end().split('\n').collect();
    if lines.pop() != Some("end") {
        return Err(bad());
    }
    lines
        .into_iter()
        .map(|line| {
            let mut f = line.splitn(4, '\t');
            let (Some(level), Some(keyboard), Some(mapped), Some(namespace)) = (f.next(), f.next(), f.next(), f.next())
            else {
                return Err(bad());
            };
            Ok(LayerFocus {
                level: level.parse().map_err(|_| bad())?,
                keyboard: keyboard.parse().map_err(|_| bad())?,
                mapped: match mapped {
                    "true" => true,
                    "false" => false,
                    _ => return Err(bad()),
                },
                namespace: namespace.to_string(),
            })
        })
        .collect()
}

/// `j/activewindow`: `{}` when no window has the focus.
pub fn parse_active_window(json: &str) -> Result<Option<Client>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("hyprland activewindow: {e}"))?;
    if v.as_object().is_some_and(|o| o.is_empty()) {
        return Ok(None);
    }
    serde_json::from_value(v)
        .map(Some)
        .map_err(|e| format!("hyprland activewindow: {e}"))
}

/// A keyboard as Hyprland lists it, with the XKB names of its layout.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Keyboard {
    pub name: String,
    #[serde(default)]
    pub rules: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub variant: String,
    #[serde(default)]
    pub options: String,
    #[serde(default)]
    pub main: bool,
}

#[derive(Debug, Deserialize)]
struct Devices {
    #[serde(default)]
    keyboards: Vec<Keyboard>,
}

pub fn parse_keyboards(json: &str) -> Result<Vec<Keyboard>, String> {
    serde_json::from_str::<Devices>(json)
        .map(|d| d.keyboards)
        .map_err(|e| format!("hyprland devices: {e}"))
}

/// The keyboard whose layout Hyprland uses for binds: the main one.
pub fn main_keyboard(list: &[Keyboard]) -> Option<&Keyboard> {
    list.iter()
        .find(|k| k.main)
        .or_else(|| list.iter().find(|k| !k.layout.is_empty()))
}

/// Layers 2 (top) and 3 (overlay) are drawn over windows.
pub const LAYERS_OVER_WINDOWS: [&str; 2] = ["2", "3"];

#[derive(Debug, Deserialize)]
struct LayerMonitor {
    levels: std::collections::BTreeMap<String, Vec<Layer>>,
}

pub fn parse_monitors(json: &str) -> Result<Vec<Monitor>, String> {
    serde_json::from_str(json).map_err(|e| format!("hyprland monitors: {e}"))
}

pub fn parse_clients(json: &str) -> Result<Vec<Client>, String> {
    serde_json::from_str(json).map_err(|e| format!("hyprland clients: {e}"))
}

pub fn parse_cursor(json: &str) -> Result<CursorPos, String> {
    serde_json::from_str(json).map_err(|e| format!("hyprland cursorpos: {e}"))
}

/// Layer surfaces drawn over windows (top and overlay), on every monitor.
pub fn parse_layers_over_windows(json: &str) -> Result<Vec<Layer>, String> {
    let by_monitor: std::collections::BTreeMap<String, LayerMonitor> =
        serde_json::from_str(json).map_err(|e| format!("hyprland layers: {e}"))?;
    Ok(by_monitor
        .into_values()
        .flat_map(|m| {
            m.levels
                .into_iter()
                .filter(|(level, _)| LAYERS_OVER_WINDOWS.contains(&level.as_str()))
                .flat_map(|(_, layers)| layers)
        })
        .collect())
}

/// The layout's bounding box over enabled monitors, `[x, y, w, h]`.
pub fn layout_box(monitors: &[Monitor]) -> Option<[f64; 4]> {
    let mut it = monitors.iter().filter(|m| !m.disabled).map(Monitor::logical);
    let first = it.next()?;
    let (mut x1, mut y1, mut x2, mut y2) = (first[0], first[1], first[0] + first[2], first[1] + first[3]);
    for r in it {
        x1 = x1.min(r[0]);
        y1 = y1.min(r[1]);
        x2 = x2.max(r[0] + r[2]);
        y2 = y2.max(r[1] + r[3]);
    }
    Some([x1, y1, x2 - x1, y2 - y1])
}

/// The request socket from the session environment.
pub fn socket_path(env: &dyn Fn(&str) -> Option<String>) -> Result<PathBuf, String> {
    let sig = env("HYPRLAND_INSTANCE_SIGNATURE")
        .filter(|s| !s.is_empty() && !s.contains('/'))
        .ok_or(
            "not a Hyprland session: HYPRLAND_INSTANCE_SIGNATURE is not set (Freefall for Omarchy needs Hyprland)",
        )?;
    let runtime = env("XDG_RUNTIME_DIR")
        .filter(|s| !s.is_empty())
        .ok_or("XDG_RUNTIME_DIR is not set")?;
    Ok(PathBuf::from(runtime).join("hypr").join(sig).join(".socket.sock"))
}

/// Send one request and read the whole answer.
pub fn request(cmd: &str) -> Result<String, String> {
    let path = socket_path(&|k| std::env::var(k).ok())?;
    request_at(&path, cmd)
}

#[cfg(unix)]
pub fn request_at(path: &std::path::Path, cmd: &str) -> Result<String, String> {
    use std::os::unix::net::UnixStream;
    let e = |err: std::io::Error| format!("hyprland ipc {cmd}: {err}");
    let mut s = UnixStream::connect(path).map_err(e)?;
    s.set_read_timeout(Some(TIMEOUT)).map_err(e)?;
    s.set_write_timeout(Some(TIMEOUT)).map_err(e)?;
    s.write_all(cmd.as_bytes()).map_err(e)?;
    let mut out = String::new();
    s.read_to_string(&mut out).map_err(e)?;
    Ok(out)
}

#[cfg(not(unix))]
pub fn request_at(_path: &std::path::Path, _cmd: &str) -> Result<String, String> {
    Err("Hyprland runs on Linux only".into())
}

pub fn monitors() -> Result<Vec<Monitor>, String> {
    parse_monitors(&request("j/monitors")?)
}

pub fn clients() -> Result<Vec<Client>, String> {
    parse_clients(&request("j/clients")?)
}

pub fn cursor_pos() -> Result<CursorPos, String> {
    parse_cursor(&request("j/cursorpos")?)
}

pub fn keyboards() -> Result<Vec<Keyboard>, String> {
    parse_keyboards(&request("j/devices")?)
}

pub fn layers_over_windows() -> Result<Vec<Layer>, String> {
    parse_layers_over_windows(&request("j/layers")?)
}

pub fn layer_focus() -> Result<Vec<LayerFocus>, String> {
    parse_layer_focus(&request(&format!("repl {LAYER_FOCUS_LUA}"))?)
}

pub fn active_window() -> Result<Option<Client>, String> {
    parse_active_window(&request("j/activewindow")?)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITORS: &str = include_str!("../fixtures/hypr/monitors.json");
    const CLIENTS: &str = include_str!("../fixtures/hypr/clients.json");
    const CURSOR: &str = include_str!("../fixtures/hypr/cursorpos.json");
    const LAYERS: &str = include_str!("../fixtures/hypr/layers.json");
    const DEVICES: &str = include_str!("../fixtures/hypr/devices.json");

    #[test]
    fn the_main_keyboard_names_the_layout() {
        let k = parse_keyboards(DEVICES).unwrap();
        let main = main_keyboard(&k).unwrap();
        assert_eq!(main.name, "at-translated-set-2-keyboard");
        assert_eq!((main.layout.as_str(), main.variant.as_str()), ("us", ""));
        assert_eq!(main.options, "omarchy:shift_caps_compose");
        assert_eq!(main_keyboard(&[]), None);
    }

    #[test]
    fn parses_what_omarchy_answers() {
        let m = parse_monitors(MONITORS).unwrap();
        assert_eq!(m.len(), 1);
        assert_eq!((m[0].name.as_str(), m[0].width, m[0].height), ("Virtual-1", 1920, 1080));
        assert_eq!(m[0].logical(), [0.0, 0.0, 1920.0, 1080.0]);
        assert!(m[0].focused);
        assert_eq!(m[0].shown(), vec![1], "no special workspace shown");
        let c = parse_clients(CLIENTS).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(
            (c[0].class.as_str(), c[0].floating, c[0].focus_history_id),
            ("ff-tiled", false, 0)
        );
        assert_eq!(c[1].rect(), [700.0, 300.0, 640.0, 400.0]);
        assert!(c[1].floating && c[1].shown(&m));
        assert_eq!(c[0].pid(), Some(5303));
        assert_eq!(parse_cursor(CURSOR).unwrap(), CursorPos { x: 960.0, y: 540.0 });
        let l = parse_layers_over_windows(LAYERS).unwrap();
        let names: Vec<&str> = l.iter().map(|l| l.namespace.as_str()).collect();
        assert_eq!(names, vec!["omarchy-bar", "omarchy-dock", "omarchy-notifications"]);
        assert!(parse_clients("not json").is_err());
    }

    #[test]
    fn layer_focus_and_active_window() {
        let l = parse_layer_focus("2\t0\ttrue\tomarchy-bar\n3\t1\ttrue\twalker\n3\t2\tfalse\tfreefall-overlay\nend\n")
            .unwrap();
        assert_eq!(l.len(), 3);
        assert_eq!(
            l[1],
            LayerFocus {
                namespace: "walker".into(),
                level: 3,
                keyboard: 1,
                mapped: true
            }
        );
        assert!(!l[2].mapped);
        assert_eq!(parse_layer_focus("end"), Ok(vec![]));
        assert!(parse_layer_focus("").is_err(), "a cut answer");
        assert!(parse_layer_focus("Error: [string]:1: bad").is_err());
        assert!(parse_layer_focus("x\t0\ttrue\tbar\nend").is_err());
        assert_eq!(parse_active_window("{}"), Ok(None));
        let c = parse_clients(CLIENTS).unwrap();
        let one = serde_json::to_string(&serde_json::from_str::<Vec<serde_json::Value>>(CLIENTS).unwrap()[1]).unwrap();
        assert_eq!(parse_active_window(&one).unwrap(), Some(c[1].clone()));
        assert!(parse_active_window("nope").is_err());
        let m = parse_monitors(MONITORS).unwrap();
        assert!(m[0].dpms_status);
        let off = MONITORS.replacen("\"dpmsStatus\": true", "\"dpmsStatus\": false", 1);
        assert!(!parse_monitors(&off).unwrap()[0].dpms_status);
    }

    #[test]
    fn scale_transform_and_layout() {
        let mut m = parse_monitors(MONITORS).unwrap().remove(0);
        m.width = 2880;
        m.height = 1800;
        m.scale = 1.5;
        assert_eq!(m.logical(), [0.0, 0.0, 1920.0, 1200.0]);
        let mut side = m.clone();
        side.x = 1920;
        side.y = -200;
        side.transform = 1;
        side.scale = 1.0;
        side.width = 1920;
        side.height = 1080;
        assert_eq!(side.logical(), [1920.0, -200.0, 1080.0, 1920.0]);
        assert_eq!(
            layout_box(&[m.clone(), side.clone()]),
            Some([0.0, -200.0, 3000.0, 1920.0])
        );
        side.disabled = true;
        assert_eq!(layout_box(&[m.clone(), side]), Some([0.0, 0.0, 1920.0, 1200.0]));
        assert_eq!(layout_box(&[]), None);
        m.special_workspace = WorkspaceRef {
            id: -98,
            name: "special:scratch".into(),
        };
        assert_eq!(m.shown(), vec![1, -98]);
    }

    #[test]
    fn a_window_shows_only_on_a_shown_workspace() {
        let m = parse_monitors(MONITORS).unwrap();
        let mut c = parse_clients(CLIENTS).unwrap().remove(0);
        assert!(c.shown(&m));
        c.workspace.id = 3;
        assert!(!c.shown(&m));
        c.workspace.id = 1;
        c.hidden = true;
        assert!(!c.shown(&m));
        c.hidden = false;
        c.pid = -1;
        assert_eq!(c.pid(), None);
    }

    #[test]
    fn the_socket_needs_hyprland() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
        };
        let ok = socket_path(&env(&[
            ("HYPRLAND_INSTANCE_SIGNATURE", "abc_1"),
            ("XDG_RUNTIME_DIR", "/run/user/1000"),
        ]));
        assert_eq!(ok.unwrap(), PathBuf::from("/run/user/1000/hypr/abc_1/.socket.sock"));
        assert!(
            socket_path(&env(&[("XDG_RUNTIME_DIR", "/run/user/1000")]))
                .unwrap_err()
                .contains("Hyprland")
        );
        assert!(
            socket_path(&env(&[
                ("HYPRLAND_INSTANCE_SIGNATURE", "../x"),
                ("XDG_RUNTIME_DIR", "/r")
            ]))
            .is_err()
        );
    }

    #[cfg(unix)]
    #[test]
    fn reads_the_answer_until_the_compositor_closes() {
        use std::os::unix::net::UnixListener;
        let dir = std::env::temp_dir().join(format!("ff-hypr-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".socket.sock");
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 64];
            let n = s.read(&mut buf).unwrap();
            assert_eq!(&buf[..n], b"j/cursorpos");
            s.write_all(br#"{"x": 12, "y": 34}"#).unwrap();
        });
        let answer = request_at(&path, "j/cursorpos").unwrap();
        server.join().unwrap();
        assert_eq!(parse_cursor(&answer).unwrap(), CursorPos { x: 12.0, y: 34.0 });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
