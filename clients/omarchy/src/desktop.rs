//! Small Hyprland and desktop helpers the daemon needs by itself: the
//! pointer position (Hyprland IPC) and `open "Name"` (a desktop entry or a
//! folder, started through uwsm as Omarchy does).

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::Value;

fn hypr_socket() -> Option<PathBuf> {
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let rt = std::env::var("XDG_RUNTIME_DIR").ok()?;
    Some(Path::new(&rt).join("hypr").join(sig).join(".socket.sock"))
}

/// One Hyprland IPC request (`j/cursorpos`, `j/monitors`, ...).
pub fn hypr(request: &str) -> Result<Value, String> {
    let path = hypr_socket().ok_or("Hyprland is not running")?;
    let mut s = UnixStream::connect(path).map_err(|e| format!("Hyprland IPC: {e}"))?;
    s.set_read_timeout(Some(Duration::from_millis(500))).ok();
    s.write_all(request.as_bytes()).map_err(|e| e.to_string())?;
    let mut out = String::new();
    s.read_to_string(&mut out).map_err(|e| e.to_string())?;
    serde_json::from_str(&out).map_err(|e| format!("Hyprland IPC answer: {e}"))
}

pub fn cursor() -> Option<(f64, f64)> {
    let v = hypr("j/cursorpos").ok()?;
    Some((v["x"].as_f64()?, v["y"].as_f64()?))
}

fn app_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut dirs = vec![home.join(".local/share/applications")];
    let data = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".into());
    dirs.extend(data.split(':').map(|d| Path::new(d).join("applications")));
    dirs
}

fn entry_name(text: &str) -> Option<String> {
    let mut in_entry = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
        } else if in_entry && let Some(n) = line.strip_prefix("Name=") {
            return Some(n.trim().to_string());
        }
    }
    None
}

fn hidden(text: &str) -> bool {
    text.lines()
        .any(|l| matches!(l.trim(), "NoDisplay=true" | "Hidden=true"))
}

/// The desktop entry for an app name: exact name first, then file id, then
/// a name that starts with it.
pub fn find_app(name: &str) -> Option<PathBuf> {
    let want = name.trim().to_lowercase();
    let mut starts = None;
    for dir in app_dirs() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("desktop") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else {
                continue;
            };
            if hidden(&text) {
                continue;
            }
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
            let n = entry_name(&text).unwrap_or_default().to_lowercase();
            if n == want || stem == want {
                return Some(p);
            }
            if starts.is_none() && !want.is_empty() && n.starts_with(&want) {
                starts = Some(p);
            }
        }
    }
    starts
}

fn spawn(cmd: &mut Command) -> Result<(), String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|mut child| {
            // Reap it, so no zombie stays until the daemon exits.
            std::thread::spawn(move || child.wait());
        })
        .map_err(|e| e.to_string())
}

/// `open "Name"`: a folder (absolute or under home) or an app.
pub fn open(name: &str) -> Result<(), String> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let folder = if let Some(rest) = name.strip_prefix("~/") {
        home.join(rest)
    } else if Path::new(name).is_absolute() {
        PathBuf::from(name)
    } else {
        home.join(name)
    };
    if folder.is_dir() {
        return spawn(Command::new("xdg-open").arg(&folder)).map_err(|e| format!("bad_command: open failed: {e}"));
    }
    let entry = find_app(name).ok_or_else(|| format!("bad_command: no app named {name:?}"))?;
    let id = entry
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or_default()
        .to_string();
    spawn(Command::new("uwsm").args(["app", "--", &id]))
        .or_else(|_| spawn(Command::new("gtk-launch").arg(&id)))
        .map_err(|e| format!("bad_command: open failed: {e}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_the_entry_name() {
        let t = "[Desktop Entry]\nType=Application\nName=Files\n[Desktop Action new]\nName=New\n";
        assert_eq!(super::entry_name(t).as_deref(), Some("Files"));
        assert!(super::hidden("[Desktop Entry]\nNoDisplay=true\n"));
    }
}
