//! The UI socket: `$XDG_RUNTIME_DIR/freefall/ui.sock`, JSON lines both ways
//! (omarchy/DESIGN.md, "UI socket protocol"). The Omarchy shell plugin and
//! `freefall-omarchy ctl` connect here.
//!
//! Each UI has a bounded queue and its own writer thread, so a slow UI never
//! blocks the main loop, and a short stall does not lose the UI. A UI is
//! dropped only when its queue is full or a write fails. A dropped UI is
//! closed in both directions, so the plugin sees the close and connects
//! again.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::Shutdown;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Sender, SyncSender, TrySendError, sync_channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

/// Lines that can wait for one UI. The busiest events (`ptr` and `level`)
/// come about 55 times a second, so this is more than 15 s of them.
const QUEUE: usize = 1024;
/// One write can block this long before the UI counts as gone.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// `freefall-omarchy ctl` writes its line at once. A connection that sends no
/// line in this time is a UI (the plugin waits for `hello`).
const FIRST_LINE: Duration = Duration::from_millis(100);
/// Nothing the UI sends is this long.
const MAX_LINE: usize = 1 << 20;

/// What the reader threads hand to the main loop.
#[derive(Debug)]
pub enum Inbound {
    /// A new UI, by its id. It gets no broadcast until [`Ui::ready`].
    Connected(u64),
    Msg(Value),
}

struct Conn {
    id: u64,
    /// For the shutdown only; the writer thread has its own clone.
    stream: UnixStream,
    tx: SyncSender<Arc<str>>,
    alive: Arc<AtomicBool>,
    /// It got its greeting: broadcasts go to it.
    ready: bool,
}

impl Conn {
    /// Close both directions: the UI sees the end of the stream, and our
    /// reader thread stops.
    fn close(&self) {
        self.alive.store(false, Ordering::Relaxed);
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// Queue one line. False when the UI is gone or cannot keep up.
    fn push(&self, line: &Arc<str>) -> bool {
        if !self.alive.load(Ordering::Relaxed) {
            return false;
        }
        match self.tx.try_send(line.clone()) {
            Ok(()) => true,
            Err(TrySendError::Full(_) | TrySendError::Disconnected(_)) => false,
        }
    }
}

/// Every connected UI. Cheap to clone; sends never block.
#[derive(Clone, Default)]
pub struct Ui {
    conns: Arc<Mutex<Vec<Conn>>>,
    next: Arc<AtomicU64>,
}

fn line_of(v: &Value) -> Arc<str> {
    let mut line = v.to_string();
    line.push('\n');
    line.into()
}

impl Ui {
    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<Conn>> {
        self.conns.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Send one event to every UI that has its greeting. A UI that cannot
    /// keep up is closed and dropped.
    pub fn send(&self, v: &Value) {
        let line = line_of(v);
        self.lock().retain(|c| {
            let keep = !c.ready || c.push(&line);
            if !keep {
                c.close();
            }
            keep
        });
    }

    /// Send one event to one UI only (its greeting).
    pub fn send_to(&self, id: u64, v: &Value) {
        let line = line_of(v);
        self.lock().retain(|c| {
            let keep = c.id != id || c.push(&line);
            if !keep {
                c.close();
            }
            keep
        });
    }

    /// The UI has its greeting: from now on it gets every broadcast.
    pub fn ready(&self, id: u64) {
        if let Some(c) = self.lock().iter_mut().find(|c| c.id == id) {
            c.ready = true;
        }
    }

    /// How many UIs are connected now.
    pub fn count(&self) -> usize {
        let mut conns = self.lock();
        conns.retain(|c| c.alive.load(Ordering::Relaxed));
        conns.iter().filter(|c| c.ready).count()
    }

    /// Add a UI with a writer thread and a queue of `cap` lines. Returns its
    /// id and the flag that the reader clears at the end of the stream.
    fn add(&self, stream: &UnixStream, cap: usize) -> Option<(u64, Arc<AtomicBool>)> {
        let mut writer = stream.try_clone().ok()?;
        let handle = stream.try_clone().ok()?;
        let _ = writer.set_write_timeout(Some(WRITE_TIMEOUT));
        let (tx, rx) = sync_channel::<Arc<str>>(cap);
        let alive = Arc::new(AtomicBool::new(true));
        let flag = alive.clone();
        thread::spawn(move || {
            // Ends when the UI is dropped (the sender goes away) or a write fails.
            for line in rx {
                if writer.write_all(line.as_bytes()).is_err() {
                    flag.store(false, Ordering::Relaxed);
                    let _ = writer.shutdown(Shutdown::Both);
                    return;
                }
            }
        });
        let id = self.next.fetch_add(1, Ordering::Relaxed) + 1;
        self.lock().push(Conn {
            id,
            stream: handle,
            tx,
            alive: alive.clone(),
            ready: false,
        });
        Some((id, alive))
    }
}

/// Seconds since the daemon started: one clock for the UI threads and the loop.
pub fn now() -> f64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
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
            let (ui, tx) = (ui.clone(), tx.clone());
            thread::spawn(move || connection(stream, ui, tx));
        }
    });
    Ok(())
}

/// Parse one line from a UI and add when it came in.
fn parse(line: &[u8]) -> Option<Value> {
    let mut v = serde_json::from_slice::<Value>(line).ok()?;
    // When the line came in: the loop can be busy, and "Esc twice within
    // 1 s" must use the real time.
    v.as_object_mut()?.insert("_at".into(), serde_json::json!(now()));
    Some(v)
}

/// One connection. A `ctl` call (its first line has `"ctl": true`) is not a
/// UI: it gets no greeting and no events. Any other connection is a UI.
fn connection(stream: UnixStream, ui: Ui, tx: Sender<Inbound>) {
    let Ok(read_half) = stream.try_clone() else { return };
    let mut reader = BufReader::new(read_half);
    let _ = stream.set_read_timeout(Some(FIRST_LINE));
    let mut first = Vec::new();
    let r = reader.read_until(b'\n', &mut first);
    let _ = stream.set_read_timeout(None);
    let timed_out = matches!(&r, Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut));
    if timed_out {
        // No full line yet: a UI. Keep the bytes that came; the line ends later.
    } else if r.is_err() || first.is_empty() {
        return; // closed before a line: a probe, not a UI
    } else if !first.ends_with(b"\n") && reader.read_until(b'\n', &mut first).is_err() {
        return;
    }
    let first_msg = if timed_out { None } else { parse(&first) };
    let is_ctl = first_msg.as_ref().is_some_and(|v| v["ctl"] == true);
    let alive = if is_ctl {
        None
    } else {
        let Some((id, alive)) = ui.add(&stream, QUEUE) else {
            return;
        };
        if tx.send(Inbound::Connected(id)).is_err() {
            return;
        }
        Some(alive)
    };
    let mut pending = first_msg.filter(|_| first.len() <= MAX_LINE);
    let mut carry = if timed_out { first } else { Vec::new() };
    loop {
        if let Some(v) = pending.take()
            && tx.send(Inbound::Msg(v)).is_err()
        {
            break;
        }
        let mut line = std::mem::take(&mut carry);
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) if line.len() > MAX_LINE => break,
            Ok(_) => pending = parse(&line),
        }
    }
    // The UI went away (or sent too much): close it, so its writer stops too.
    if let Some(alive) = alive {
        alive.store(false, Ordering::Relaxed);
    }
    let _ = stream.shutdown(Shutdown::Both);
}

/// `freefall-omarchy ctl ...`: send one message and leave. The `ctl` mark
/// tells the daemon that this is not a UI, so it sends no greeting.
pub fn send_once(msg: &Value) -> Result<(), String> {
    let path = socket_path();
    let mut s = UnixStream::connect(&path).map_err(|e| format!("freefall-omarchy is not running ({e})"))?;
    let mut msg = msg.clone();
    if let Some(o) = msg.as_object_mut() {
        o.insert("ctl".into(), Value::Bool(true));
    }
    s.write_all(line_of(&msg).as_bytes()).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Read;
    use std::sync::mpsc::channel;

    fn read_lines(s: &UnixStream, n: usize) -> Vec<Value> {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        (0..n)
            .map(|_| {
                let mut l = String::new();
                r.read_line(&mut l).unwrap();
                serde_json::from_str(&l).unwrap()
            })
            .collect()
    }

    /// True when the peer sees the end of the stream within 5 s.
    fn sees_close(s: &mut UnixStream) -> bool {
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            match s.read(&mut buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
    }

    #[test]
    fn a_short_stall_keeps_the_ui() {
        let ui = Ui::default();
        let (ours, theirs) = UnixStream::pair().unwrap();
        let (id, _) = ui.add(&ours, QUEUE).unwrap();
        ui.ready(id);
        // The UI reads nothing for a while; all lines wait in its queue.
        for i in 0..500 {
            ui.send(&json!({"t": "level", "v": i}));
        }
        thread::sleep(Duration::from_millis(300));
        assert_eq!(ui.count(), 1);
        let got = read_lines(&theirs, 500);
        assert_eq!(got[499]["v"], 499);
    }

    #[test]
    fn a_dropped_ui_sees_the_close() {
        let ui = Ui::default();
        let (ours, mut theirs) = UnixStream::pair().unwrap();
        let (id, _) = ui.add(&ours, 2).unwrap();
        ui.ready(id);
        // Lines larger than the socket buffer: the writer blocks, the queue fills.
        let big = "x".repeat(1 << 20);
        for _ in 0..8 {
            ui.send(&json!({"t": "say", "text": big}));
        }
        assert_eq!(ui.count(), 0, "the UI that cannot keep up is dropped");
        assert!(
            sees_close(&mut theirs),
            "the plugin must see the close to connect again"
        );
    }

    #[test]
    fn the_greeting_goes_to_the_new_ui_only() {
        let ui = Ui::default();
        let (old_ours, old_theirs) = UnixStream::pair().unwrap();
        let (new_ours, new_theirs) = UnixStream::pair().unwrap();
        let (old, _) = ui.add(&old_ours, QUEUE).unwrap();
        ui.ready(old);
        let (new, _) = ui.add(&new_ours, QUEUE).unwrap();
        // A broadcast before the greeting skips the new UI.
        ui.send(&json!({"t": "home"}));
        ui.send_to(new, &json!({"t": "hello"}));
        ui.ready(new);
        ui.send(&json!({"t": "clear"}));
        assert_eq!(
            read_lines(&old_theirs, 2),
            vec![json!({"t": "home"}), json!({"t": "clear"})]
        );
        assert_eq!(
            read_lines(&new_theirs, 2),
            vec![json!({"t": "hello"}), json!({"t": "clear"})]
        );
    }

    #[test]
    fn ctl_calls_are_not_uis() {
        let dir = std::env::temp_dir().join(format!("ff-ui-test-{}", std::process::id()));
        let path = dir.join("ui.sock");
        let ui = Ui::default();
        let (tx, rx) = channel();
        serve(&path, ui.clone(), tx).unwrap();
        let recv = || rx.recv_timeout(Duration::from_secs(5)).unwrap();

        // A ctl call: its message, no Connected.
        let mut ctl = UnixStream::connect(&path).unwrap();
        ctl.write_all(b"{\"t\":\"esc\",\"ctl\":true}\n").unwrap();
        drop(ctl);
        match recv() {
            Inbound::Msg(m) => assert_eq!(m["t"], "esc"),
            other => panic!("expected the esc message, got {other:?}"),
        }

        // The plugin: it says nothing first, and it is a UI.
        let plugin = UnixStream::connect(&path).unwrap();
        let Inbound::Connected(id) = recv() else {
            panic!("expected Connected")
        };
        ui.ready(id);
        assert_eq!(ui.count(), 1);
        // A UI that writes at once is a UI too, and its line still counts.
        let mut other = UnixStream::connect(&path).unwrap();
        other.write_all(b"{\"t\":\"ptr\",\"on\":true}\n").unwrap();
        assert!(matches!(recv(), Inbound::Connected(_)));
        match recv() {
            Inbound::Msg(m) => assert_eq!(m["t"], "ptr"),
            other => panic!("expected the ptr message, got {other:?}"),
        }
        // A UI that goes away is no longer counted.
        drop(plugin);
        let until = Instant::now() + Duration::from_secs(5);
        while ui.count() > 0 && Instant::now() < until {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(ui.count(), 0);
        drop(other);
        let _ = std::fs::remove_dir_all(dir);
    }
}
