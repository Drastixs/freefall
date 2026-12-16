//! The UI socket: `$XDG_RUNTIME_DIR/freefall/ui.sock`, JSON lines both ways
//! (omarchy/DESIGN.md, "UI socket protocol"). The Omarchy shell plugin and
//! `freefall-omarchy ctl` connect here.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

/// What the reader threads hand to the main loop.
#[derive(Debug)]
pub enum Inbound {
    Connected,
    Msg(Value),
}

/// Every connected UI. Cheap to clone; writes never block for long.
#[derive(Clone, Default)]
pub struct Ui {
    conns: Arc<Mutex<Vec<UnixStream>>>,
}

impl Ui {
    /// Send one event to every UI. A UI that cannot keep up is dropped.
    pub fn send(&self, v: &Value) {
        let mut line = v.to_string();
        line.push('\n');
        let mut conns = self.conns.lock().unwrap_or_else(|e| e.into_inner());
        conns.retain_mut(|s| s.write_all(line.as_bytes()).is_ok());
    }
}

/// Seconds since the daemon started: one clock for the UI threads and the loop.
pub fn now() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

impl Ui {
    /// How many UIs are connected now.
    pub fn count(&self) -> usize {
        self.conns.lock().map(|c| c.len()).unwrap_or(0)
    }
}

fn uid() -> u32 {
    std::fs::metadata("/proc/self")
        .map(|m| std::os::unix::fs::MetadataExt::uid(&m))
        .unwrap_or(0)
}

pub fn socket_path() -> PathBuf {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(format!("/tmp/freefall-{}", uid())));
    base.join("freefall").join("ui.sock")
}

/// Listen on `path` (mode 0600, its directory 0700). One reader thread per
/// connection; messages go to `tx`.
pub fn serve(path: &Path, ui: Ui, tx: Sender<Inbound>) -> Result<(), String> {
    let dir = path.parent().ok_or("bad socket path")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    if UnixStream::connect(path).is_ok() {
        return Err("another freefall-omarchy is already running".into());
    }
    let _ = std::fs::remove_file(path);
    let listener = UnixListener::bind(path).map_err(|e| format!("cannot listen on {}: {e}", path.display()))?;
    let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let Ok(writer) = stream.try_clone() else { continue };
            let _ = writer.set_write_timeout(Some(Duration::from_millis(250)));
            ui.conns.lock().unwrap_or_else(|e| e.into_inner()).push(writer);
            let tx = tx.clone();
            if tx.send(Inbound::Connected).is_err() {
                return;
            }
            thread::spawn(move || {
                let reader = BufReader::new(stream);
                for line in reader.lines() {
                    let Ok(line) = line else { break };
                    if line.len() > 1 << 20 {
                        break; // nothing the UI sends is this long
                    }
                    let Ok(mut v) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };
                    let Some(o) = v.as_object_mut() else { continue };
                    // When the line came in: the loop can be busy, and "Esc
                    // twice within 1 s" must use the real time.
                    o.insert("_at".into(), serde_json::json!(now()));
                    if tx.send(Inbound::Msg(v)).is_err() {
                        break;
                    }
                }
            });
        }
    });
    Ok(())
}

/// `freefall-omarchy ctl ...`: send one message and leave.
pub fn send_once(msg: &Value) -> Result<(), String> {
    let path = socket_path();
    let mut s = UnixStream::connect(&path).map_err(|e| format!("freefall-omarchy is not running ({e})"))?;
    let mut line = msg.to_string();
    line.push('\n');
    s.write_all(line.as_bytes()).map_err(|e| e.to_string())
}
