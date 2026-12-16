//! The daemon's main loop. One thread owns the session; the UI socket, the
//! microphone, the keyring and the session start feed it through channels,
//! so nothing slow runs on the loop.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freefall_client_core::backend::Backends;
use freefall_client_core::plan::Mapping;
use freefall_client_core::privacy::{CaptureScope, TargetBinding, WindowInfo, private_display};
use freefall_client_core::protocol::{BrainEvent, DisplayInfo, Mode, Point};
use freefall_client_core::safety::{ConfirmPolicy, UserEvent, UserEventKind};
use freefall_client_core::session::{Client, ClientConfig, Note};
use freefall_client_core::transport::WsTransport;
use serde_json::{Value, json};

use crate::brain::{self, Brain};
use crate::desktop;
use crate::mic::{Mic, MicEvent};
use crate::store::{History, Settings, keys};
use crate::texts;
use crate::ui::{self, Inbound, Ui};

pub const CLIENT_NAME: &str = "freefall-linux/0.2-omarchy";

/// `input.text.append`: typed text, or a history replay.
const TEXT_EVENT: &str = "input.text.append";
/// Reconnect delays after a lost brain, in seconds (as on macOS).
const RECONNECT: [f64; 5] = [0.5, 1.0, 2.0, 4.0, 8.0];
/// How long a drawing stays when the brain gives no time.
const DRAW_TTL_MS: u64 = 6000;
const INK_TTL_MS: u64 = 1200;
/// The UI answers a confirm when its countdown ends; this is the daemon's
/// own limit after that, for a UI that went away.
const CONFIRM_GRACE: Duration = Duration::from_secs(1);
/// Speech kept while the session starts: 60 s of PCM16 at 24 kHz.
const AUDIO_BUFFER_MAX: usize = 60 * 48_000;

/// What the OS side gives a session: backends, the bound app (Private
/// mode) and a source of user input events (takeover).
pub struct Platform {
    pub name: &'static str,
    pub open: fn(Mode, Option<&str>) -> Result<Parts, String>,
}

/// One session's OS parts.
pub struct Parts {
    pub backends: Backends,
    /// The app instance Private mode is bound to.
    pub target: Option<TargetBinding>,
    /// The display to capture (ids start at 1).
    pub display: u32,
    /// User input the session polls (takeover, stop).
    pub user: Option<UserSource>,
    /// The takeover watcher, kept for the session.
    pub watcher: Option<Box<dyn Watcher>>,
}

/// The OS side of "the user wants the agent to stop".
pub trait Watcher {
    /// One Esc press. False when it was the agent's own Escape.
    fn esc(&self) -> bool;
    /// Stop everything now.
    fn stop(&self);
    /// Watch the pointer only while the agent is busy.
    fn set_active(&self, on: bool);
}

/// User input from the OS (pointer takeover); polled by the session.
pub type UserSource = Box<dyn FnMut() -> Vec<UserEvent>>;

/// The display for a Private session: the one that shows most of the
/// target's top window, else the focused display, else the first one.
/// Display ids start at 1 (0 is no display).
pub fn private_display_id(
    target: TargetBinding,
    displays: &[DisplayInfo],
    windows: &[WindowInfo],
    focused: Option<u32>,
) -> u32 {
    private_display(target, displays, windows)
        .or(focused.filter(|f| displays.iter().any(|d| d.id == *f)))
        .or(displays.first().map(|d| d.id))
        .unwrap_or(1)
}

/// The pill text for a brain label. The brain says "Listening" (or "Idle")
/// when it waits for the next request, also when the microphone is off: the
/// pill then shows the state's own word ("Done", "Error", nothing when idle).
fn shown_label(brain_label: &str, talking: bool) -> String {
    match brain_label {
        "Listening" | "Idle" if !talking => String::new(),
        l => l.to_string(),
    }
}

fn now_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[derive(Default, Clone)]
struct Status {
    conn: &'static str,
    buddy: &'static str,
    label: String,
    detail: String,
    busy: bool,
    mic: bool,
}

struct Task {
    id: String,
    title: String,
    started: f64,
    steps: Vec<Value>,
    notes: String,
    mode: String,
}

struct Confirm {
    id: String,
    summary: String,
    deadline: Instant,
}

/// Bookkeeping notes from the session hook, handled after each pump (the
/// hook runs inside the session, so it cannot call back into it).
enum Book {
    Act(Instant),
    Acted {
        line: String,
        ok: bool,
        via: String,
        at: Instant,
    },
    Shown {
        verb: String,
        data: Value,
    },
    Confirm {
        id: String,
        summary: String,
        secs: f64,
    },
    ConfirmGone(String),
}

/// The slow part of a session start, done on a worker thread.
struct Started {
    brain: Option<Brain>,
    transport: WsTransport,
}

type StartResult = Result<Started, (Option<Brain>, String)>;

/// A keyring call done on a worker thread.
struct KeysDone {
    names: Vec<String>,
    req: Option<Value>,
    result: Result<(), String>,
    stored: bool,
}

pub struct App {
    ui: Ui,
    inbound: Receiver<Inbound>,
    platform: Platform,
    settings: Settings,
    history: History,
    brain: Option<Brain>,
    client: Option<Client<WsTransport>>,
    starting: Option<Receiver<StartResult>>,
    esc_tx: Option<Sender<UserEvent>>,
    watcher: Option<Box<dyn Watcher>>,
    book_rx: Receiver<Book>,
    book_tx: Sender<Book>,
    keys_rx: Receiver<KeysDone>,
    keys_tx: Sender<KeysDone>,
    key_names: Vec<String>,
    countdown: Arc<AtomicU32>,
    drawing_on: Arc<AtomicBool>,
    mic: Option<Mic>,
    mic_rx: Receiver<MicEvent>,
    talking: bool,
    status: Status,
    sent_status: Option<String>,
    task: Option<Task>,
    act_started: Option<Instant>,
    confirms: Vec<Confirm>,
    ptr_on: bool,
    last_ptr: Option<(f64, f64)>,
    last_ptr_at: Instant,
    last_frame: Instant,
    last_state: Instant,
    reconnect: Option<(u32, Instant, String)>,
    done_at: Option<Instant>,
    /// Text events and speech that wait for the session to start.
    queued: Vec<(String, Value)>,
    audio_buf: Vec<Vec<u8>>,
    end_pending: Option<Option<Point>>,
}

impl App {
    pub fn new(ui: Ui, inbound: Receiver<Inbound>, platform: Platform) -> App {
        let (book_tx, book_rx) = channel();
        let (keys_tx, keys_rx) = channel();
        let (_, mic_rx) = channel();
        let settings = Settings::load();
        let countdown = Arc::new(AtomicU32::new(settings.countdown));
        let drawing_on = Arc::new(AtomicBool::new(settings.drawing_on));
        let app = App {
            ui,
            inbound,
            platform,
            settings,
            history: History::load(),
            brain: None,
            client: None,
            starting: None,
            esc_tx: None,
            watcher: None,
            book_rx,
            book_tx,
            keys_rx,
            keys_tx,
            key_names: Vec::new(),
            countdown,
            drawing_on,
            mic: None,
            mic_rx,
            talking: false,
            status: Status {
                conn: "off",
                buddy: "idle",
                ..Status::default()
            },
            sent_status: None,
            task: None,
            act_started: None,
            confirms: Vec::new(),
            ptr_on: false,
            last_ptr: None,
            last_ptr_at: Instant::now(),
            last_frame: Instant::now(),
            last_state: Instant::now(),
            reconnect: None,
            done_at: None,
            queued: Vec::new(),
            audio_buf: Vec::new(),
            end_pending: None,
        };
        app.keyring(None, None);
        app
    }

    pub fn run(mut self) -> ! {
        loop {
            self.tick();
        }
    }

    fn tick(&mut self) {
        // 1. The UI.
        loop {
            match self.inbound.try_recv() {
                Ok(Inbound::Connected(id)) => self.greet(id),
                Ok(Inbound::Msg(m)) => self.on_ui(m),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => std::process::exit(0),
            }
        }
        // 2. The keyring and the session start.
        while let Ok(k) = self.keys_rx.try_recv() {
            self.on_keys(k);
        }
        self.poll_start();
        // 3. The microphone.
        while let Ok(ev) = self.mic_rx.try_recv() {
            self.on_mic(ev);
        }
        // 4. The session.
        if self.client.is_some() {
            self.pump();
        } else {
            std::thread::sleep(Duration::from_millis(30));
            self.try_reconnect();
        }
        self.drain_book();
        self.expire_confirms();
        // 5. Frames while something happens, the pointer, client.state.
        let busy = self.status.busy || self.talking;
        if let Some(w) = &self.watcher {
            w.set_active(self.status.busy);
        }
        if busy && self.last_frame.elapsed() >= Duration::from_secs(1) {
            self.capture();
        }
        if self.ptr_on && self.last_ptr_at.elapsed() >= Duration::from_millis(33) {
            self.last_ptr_at = Instant::now();
            if let Some(p) = desktop::cursor()
                && Some(p) != self.last_ptr
            {
                self.last_ptr = Some(p);
                self.ui.send(&json!({"t": "ptr", "x": p.0, "y": p.1}));
            }
        }
        if self.client.is_some() && self.last_state.elapsed() >= Duration::from_millis(500) {
            self.last_state = Instant::now();
            if let Some((x, y)) = desktop::cursor()
                && let Some(c) = self.client.as_mut()
            {
                let _ = c.send_state(Vec::new(), Point { x, y }, None);
            }
        }
        if let Some(t) = self.done_at
            && t.elapsed() >= Duration::from_secs(4)
        {
            self.done_at = None;
            if matches!(self.status.buddy, "done" | "error") {
                self.status.buddy = "idle";
                self.clear_label();
            }
        }
        self.push_status();
    }

    // ---- UI ---------------------------------------------------------------

    /// The greeting, to the new UI only (omarchy/DESIGN.md: hello, state,
    /// settings, recent, keys and the open confirm requests). The other UIs
    /// have all of it already.
    fn greet(&mut self, id: u64) {
        let to = |v: &Value| self.ui.send_to(id, v);
        to(&json!({"t": "hello", "version": 1, "daemon": format!("freefall-omarchy/{}", env!("CARGO_PKG_VERSION"))}));
        to(&self.status_event());
        to(&self.settings_event());
        to(&json!({"t": "recent", "items": self.history.items}));
        to(&json!({"t": "keys", "names": self.key_names}));
        // A UI that came back (a shell reload) must see the open requests.
        let now = Instant::now();
        for c in &self.confirms {
            let left = c.deadline.saturating_duration_since(now + CONFIRM_GRACE).as_secs_f64();
            to(&json!({"t": "confirm", "id": c.id, "summary": c.summary, "countdown_s": left.max(0.5)}));
        }
        self.ui.ready(id);
    }

    fn settings_event(&self) -> Value {
        let mut v = serde_json::to_value(&self.settings).unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            o.insert("recipients".into(), json!(self.settings.recipients()));
            o.insert("consented".into(), json!(self.settings.consented()));
            o.insert("effectiveMode".into(), json!(self.settings.effective_mode()));
            o.insert("demo".into(), json!(self.settings.is_demo()));
        }
        json!({"t": "settings", "settings": v})
    }

    fn send_settings(&self) {
        self.ui.send(&self.settings_event());
    }

    fn status_event(&self) -> Value {
        let s = &self.status;
        json!({
            "t": "state",
            "conn": s.conn,
            "mode": self.settings.effective_mode(),
            "buddy": s.buddy,
            "label": s.label,
            "detail": s.detail,
            "sending": self.settings.sending_text(),
            "busy": s.busy || s.mic,
            "mic": s.mic,
        })
    }

    fn push_status(&mut self) {
        let v = self.status_event();
        let text = v.to_string();
        if self.sent_status.as_deref() != Some(&text) {
            self.ui.send(&v);
            self.sent_status = Some(text);
        }
    }

    /// No label: the pill shows the word for the state.
    fn clear_label(&mut self) {
        self.status.label.clear();
        self.status.detail.clear();
    }

    fn notice(&self, short: &str, full: &str, level: &str) {
        self.ui
            .send(&json!({"t": "notice", "short": texts::fit(short), "full": full, "level": level}));
    }

    fn reply(&self, req: Option<&Value>, r: Result<(), String>) {
        if let Some(req) = req {
            let v = match &r {
                Ok(()) => json!({"t": "result", "req": req, "ok": true}),
                Err(e) => json!({"t": "result", "req": req, "ok": false, "error": e}),
            };
            self.ui.send(&v);
        } else if let Err(e) = r {
            self.notice(&e, &e, "error");
        }
    }

    fn on_ui(&mut self, m: Value) {
        let at = m["_at"].as_f64().unwrap_or_else(ui::now);
        let r = match m["t"].as_str().unwrap_or("") {
            "ask" => {
                let text = m["text"].as_str().unwrap_or("").trim().to_string();
                if text.is_empty() {
                    Ok(())
                } else {
                    self.send_text(json!({"text": text}))
                }
            }
            "talk" => {
                if m["on"].as_bool().unwrap_or(false) {
                    self.talk_on()
                } else {
                    self.talk_off()
                }
            }
            "esc" => {
                self.esc(at);
                Ok(())
            }
            "stop" => {
                self.stop(at);
                Ok(())
            }
            "confirm" => {
                let id = m["id"].as_str().unwrap_or("").to_string();
                let ok = m["approved"].as_bool().unwrap_or(false);
                self.answer_confirm(&id, ok)
            }
            "mode" => {
                let mode = m["mode"].clone();
                self.set_settings(&json!({"mode": mode}))
            }
            "settings" => self.set_settings(&m["set"]),
            "key" => {
                // The keyring can ask to be unlocked: never on the loop.
                let name = m["name"].as_str().unwrap_or("").to_string();
                let value = m["value"].as_str().unwrap_or("").to_string();
                self.keyring(Some((name, value)), m.get("req").cloned());
                return;
            }
            "connect" => {
                self.reconnect = None;
                self.want_session().map(|_| ())
            }
            "answer" => match m["action"].as_str() {
                Some("insert") => self.insert_answer(m["text"].as_str().unwrap_or("")),
                _ => Ok(()),
            },
            "history" => match m["action"].as_str() {
                Some("clear") => {
                    self.history.clear();
                    self.ui.send(&json!({"t": "recent", "items": self.history.items}));
                    Ok(())
                }
                Some("replay") => self.replay(m["id"].as_str().unwrap_or("")),
                _ => Ok(()),
            },
            "toggle" => {
                self.ui.send(&json!({"t": "toggle"}));
                Ok(())
            }
            "ptr" => {
                self.ptr_on = m["on"].as_bool().unwrap_or(false);
                self.last_ptr = None;
                Ok(())
            }
            _ => Ok(()),
        };
        self.reply(m.get("req"), r);
    }

    /// Store a key (or only read the names) on a worker thread.
    fn keyring(&self, store: Option<(String, String)>, req: Option<Value>) {
        let tx = self.keys_tx.clone();
        std::thread::spawn(move || {
            let stored = store.is_some();
            let result = match store {
                Some((name, value)) => keys::store(&name, &value),
                None => Ok(()),
            };
            let _ = tx.send(KeysDone {
                names: keys::names(),
                req,
                result,
                stored,
            });
        });
    }

    fn on_keys(&mut self, k: KeysDone) {
        self.key_names = k.names;
        self.ui.send(&json!({"t": "keys", "names": self.key_names}));
        if k.stored && k.result.is_ok() {
            // The brain reads its keys when it starts: start a new one.
            self.close_session();
            self.brain = None;
        }
        if k.stored {
            self.reply(k.req.as_ref(), k.result);
        }
    }

    fn set_settings(&mut self, set: &Value) -> Result<(), String> {
        let before = self.settings.clone();
        self.settings.merge(set)?;
        self.settings.save()?;
        self.countdown.store(self.settings.countdown, Ordering::Relaxed);
        self.drawing_on.store(self.settings.drawing_on, Ordering::Relaxed);
        let needs_new_session = before.effective_mode() != self.settings.effective_mode()
            || before.capture_mode != self.settings.capture_mode
            || before.private_app != self.settings.private_app
            || before.confirm_risky != self.settings.confirm_risky
            || before.drive_consent != self.settings.drive_consent
            || brain::fingerprint(&before) != brain::fingerprint(&self.settings)
            || before.brain_url != self.settings.brain_url
            || before.auto_start_brain != self.settings.auto_start_brain;
        if needs_new_session {
            self.close_session();
        }
        self.send_settings();
        Ok(())
    }

    // ---- the session ----------------------------------------------------

    /// Tell the UI that open confirm requests are gone.
    fn drop_confirms(&mut self) {
        for c in std::mem::take(&mut self.confirms) {
            self.ui.send(&json!({"t": "confirm_end", "id": c.id}));
        }
    }

    /// Throw away what waits for a session that will not come.
    fn drop_waiting(&mut self) {
        self.queued.clear();
        self.audio_buf.clear();
        self.end_pending = None;
        if self.talking {
            self.talking = false;
            self.mic = None;
            self.status.mic = false;
        }
    }

    fn close_session(&mut self) {
        if let Some(c) = self.client.as_mut() {
            let _ = c.deny_pending();
        }
        self.drain_book();
        self.drop_confirms();
        self.client = None;
        self.starting = None;
        self.esc_tx = None;
        self.watcher = None;
        self.drop_waiting();
        self.status = Status {
            conn: "off",
            buddy: "idle",
            ..Status::default()
        };
        self.reconnect = None;
    }

    /// Ok(true) when the session is up; Ok(false) when it is starting (the
    /// caller queues its work).
    fn want_session(&mut self) -> Result<bool, String> {
        if self.client.is_some() {
            return Ok(true);
        }
        if !self.settings.consented() {
            self.ui.send(&json!({"t": "consent"}));
            return Err("Agree to what is sent, and to whom, first".into());
        }
        if self.starting.is_none() {
            self.begin_session();
        }
        Ok(false)
    }

    /// Start the brain (if needed) and connect, on a worker thread.
    fn begin_session(&mut self) {
        self.status.conn = "connecting";
        self.status.detail = "Connecting to the brain".into();
        self.push_status();
        let settings = self.settings.clone();
        let old = self.brain.take();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(start_session(&settings, old));
        });
        self.starting = Some(rx);
    }

    fn poll_start(&mut self) {
        let Some(rx) = &self.starting else { return };
        let r = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err((None, "The session start stopped".into())),
        };
        self.starting = None;
        self.status.detail.clear();
        let r = match r {
            Ok(s) => {
                self.brain = s.brain;
                self.finish_session(s.transport)
            }
            Err((b, e)) => {
                self.brain = b;
                Err(e)
            }
        };
        match r {
            Ok(()) => self.flush_waiting(),
            Err(e) if self.reconnect.is_some() => {
                self.drop_waiting();
                self.lost(&e);
            }
            Err(e) => {
                self.drop_waiting();
                self.status.conn = "unreachable";
                self.status.buddy = "error";
                self.status.busy = false;
                self.done_at = Some(Instant::now());
                self.notice("Can't reach the brain", &e, "error");
                self.ui.send(&json!({"t": "answer", "text": e, "problem": true}));
            }
        }
    }

    /// The quick part of a session start: backends, hooks, the handshake.
    fn finish_session(&mut self, transport: WsTransport) -> Result<(), String> {
        let mode_s = self.settings.effective_mode().to_string();
        let mode: Mode = serde_json::from_value(json!(mode_s)).map_err(|e| e.to_string())?;
        let private = (self.settings.capture_mode == "app" && !self.settings.private_app.is_empty())
            .then(|| self.settings.private_app.clone());
        let parts = (self.platform.open)(mode, private.as_deref())?;
        let (backends, target, user_source, display) = (parts.backends, parts.target, parts.user, parts.display);
        let mut cfg = ClientConfig::new(CLIENT_NAME);
        cfg.mode = mode;
        cfg.drive_consent = self.settings.drive_consent;
        cfg.confirm = ConfirmPolicy::Ask;
        cfg.extra_capabilities = vec!["draw".into()];
        if let Some(b) = &self.brain {
            cfg.owner_token = Some(b.token.clone());
            cfg.confirmations = (!self.settings.confirm_risky).then_some(false);
        }
        if let (Some(name), Some(t)) = (&private, target) {
            cfg.scope = CaptureScope::Private {
                name: name.clone(),
                binding: t,
                display,
            };
        }
        let mut client = Client::new(cfg, transport, backends);
        // User input: Esc from the Hyprland bind, takeover from the platform.
        let (esc_tx, esc_rx) = channel::<UserEvent>();
        let mut source = user_source;
        client.set_user_monitor(Box::new(move || {
            let mut evs: Vec<UserEvent> = esc_rx.try_iter().collect();
            if let Some(s) = source.as_mut() {
                evs.extend(s());
            }
            evs
        }));
        client.set_opener(Box::new(desktop::open));
        let ui = self.ui.clone();
        let book = self.book_tx.clone();
        let countdown = self.countdown.clone();
        let drawing_on = self.drawing_on.clone();
        client.set_note_hook(Box::new(move |n| {
            forward_note(&ui, &book, &countdown, drawing_on.load(Ordering::Relaxed), n)
        }));
        client.start(Duration::from_secs(10)).map_err(|e| {
            if e.contains("no session.created") {
                "The brain did not answer in time, so nothing was sent to it.".to_string()
            } else {
                e
            }
        })?;
        self.client = Some(client);
        self.esc_tx = Some(esc_tx);
        self.watcher = parts.watcher;
        self.status.conn = "ready";
        if self.reconnect.take().is_some() {
            self.notice("Back online", texts::RECONNECTED, "info");
        }
        self.push_status();
        Ok(())
    }

    /// Send what the user asked while the session started.
    fn flush_waiting(&mut self) {
        let queued = std::mem::take(&mut self.queued);
        let audio = std::mem::take(&mut self.audio_buf);
        let end = self.end_pending.take();
        if queued.is_empty() && audio.is_empty() && end.is_none() {
            return;
        }
        self.capture();
        let Some(c) = self.client.as_mut() else { return };
        let mut r = Ok(());
        for (kind, data) in &queued {
            r = r.and_then(|()| c.send_event(kind, data));
        }
        for pcm in &audio {
            r = r.and_then(|()| c.send_audio(pcm));
        }
        if let Some(pointer) = end {
            r = r.and_then(|()| c.end_audio(pointer));
        }
        if let Err(e) = r {
            self.lost(&e);
        }
    }

    fn pump(&mut self) {
        let Some(c) = self.client.as_mut() else { return };
        // Esc twice and takeover between brain messages, too.
        if let Err(e) = c.poll_user() {
            self.lost(&e);
            return;
        }
        if c.stopped() {
            self.after_stop();
            return;
        }
        match c.pump(Duration::from_millis(30)) {
            Ok(Some(ev)) => self.on_brain(ev),
            Ok(None) => {}
            Err(e) => self.lost(&e),
        }
        if self.client.as_ref().is_some_and(|c| c.stopped()) {
            self.after_stop();
        }
    }

    fn capture(&mut self) {
        self.last_frame = Instant::now();
        if let Some(c) = self.client.as_mut() {
            match c.capture_once() {
                Ok(true) => {}
                Ok(false) => {
                    if let Some(why) = c
                        .log
                        .last()
                        .filter(|l| l.starts_with("no frame") || l.starts_with("capture stopped"))
                    {
                        let short = if why.contains("NoWindow") || why.contains("no window") {
                            "Show the shared app's window"
                        } else {
                            "Screen capture stopped"
                        };
                        let why = why.clone();
                        self.notice(short, &why, "warn");
                    }
                }
                Err(e) => self.notice("Screen capture failed. Try reconnecting.", &e, "error"),
            }
        }
    }

    fn lost(&mut self, why: &str) {
        let was_busy = self.status.busy || self.talking;
        self.client = None;
        self.esc_tx = None;
        self.watcher = None;
        self.drop_confirms();
        self.drop_waiting();
        self.status.busy = false;
        self.status.buddy = if was_busy { "error" } else { "idle" };
        self.status.conn = "connecting";
        let attempt = self.reconnect.as_ref().map_or(1, |r| r.0 + 1);
        if was_busy {
            self.finish_task("stopped");
        }
        if attempt as usize > RECONNECT.len() {
            self.status.conn = "unreachable";
            self.reconnect = None;
            let full = texts::gave_up(why, RECONNECT.len());
            self.notice("Can't reach the brain", &full, "error");
            return;
        }
        let at = Instant::now() + Duration::from_secs_f64(RECONNECT[attempt as usize - 1]);
        self.notice(
            "Lost the brain. Reconnecting",
            &texts::reconnecting(why, attempt as usize, RECONNECT.len()),
            "warn",
        );
        self.reconnect = Some((attempt, at, why.to_string()));
    }

    fn try_reconnect(&mut self) {
        let Some((_, at, _)) = &self.reconnect else { return };
        if Instant::now() >= *at && self.starting.is_none() {
            self.begin_session();
        }
    }

    fn on_brain(&mut self, ev: BrainEvent) {
        match ev {
            BrainEvent::Label(l) => {
                self.status.label = shown_label(&l.label, self.talking);
                self.status.detail = l.detail.clone().unwrap_or_default();
                let waiting = !self.confirms.is_empty();
                self.status.buddy = match l.label.as_str() {
                    "Listening" if self.talking => "listening",
                    "Listening" | "Idle" => {
                        if matches!(self.status.buddy, "done" | "error") {
                            self.status.buddy
                        } else {
                            "idle"
                        }
                    }
                    "Thinking" => "thinking",
                    "Working" => "working",
                    "Waiting for you" => "waiting",
                    "Paused" => "paused",
                    _ if waiting => "waiting",
                    _ => self.status.buddy,
                };
                self.status.busy = matches!(l.label.as_str(), "Thinking" | "Working" | "Waiting for you");
                if matches!(l.label.as_str(), "Paused" | "Listening" | "Idle") && !self.talking {
                    self.ui.send(&json!({"t": "home"}));
                }
            }
            BrainEvent::Say(s) => {
                self.ui.send(&json!({"t": "say", "text": s.text}));
                self.ui.send(&json!({"t": "answer", "text": s.text, "problem": false}));
            }
            BrainEvent::Error(e) => {
                let (short, full) = texts::error(&e.code, &e.message);
                self.notice(&short, &full, "error");
                self.ui.send(&json!({"t": "answer", "text": full, "problem": true}));
                self.status.buddy = "error";
                self.status.busy = false;
                self.clear_label();
                self.done_at = Some(Instant::now());
            }
            BrainEvent::TaskUpdated(t) => {
                // Task ids start again in each session; the session keeps them apart.
                let raw = match &t.task_id {
                    Value::String(s) => s.clone(),
                    v => v.to_string(),
                };
                let session = self.client.as_ref().and_then(|c| c.session.clone()).unwrap_or_default();
                let id = if session.is_empty() {
                    raw
                } else {
                    format!("{session}:{raw}")
                };
                let notes = match &t.notes {
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"),
                    Some(Value::String(s)) => s.clone(),
                    _ => String::new(),
                };
                match t.state.as_str() {
                    "active" | "queued" => {
                        if self.task.as_ref().is_none_or(|k| k.id != id) {
                            self.task = Some(Task {
                                id: id.clone(),
                                title: t.title.clone(),
                                started: now_s(),
                                steps: Vec::new(),
                                notes: notes.clone(),
                                mode: self.settings.effective_mode().into(),
                            });
                        }
                        let started = self.task.as_ref().map(|k| k.started).unwrap_or_else(now_s);
                        self.ui.send(&json!({"t": "task", "id": id, "state": t.state, "title": t.title, "notes": notes, "started": started}));
                        self.status.busy = true;
                    }
                    state => {
                        if let Some(k) = self.task.as_mut() {
                            k.notes = notes;
                            k.title = t.title.clone();
                        }
                        self.finish_task(state);
                        // The last label ("Working") is old now: the pill
                        // shows the state's own word ("Done").
                        self.clear_label();
                        if state == "done" && self.status.buddy != "error" {
                            self.status.buddy = "done";
                            self.done_at = Some(Instant::now());
                        }
                        self.status.busy = false;
                        self.ui.send(&json!({"t": "home"}));
                    }
                }
            }
            BrainEvent::Data(kind, data) => self.on_data(&kind, &data),
            BrainEvent::ConfirmRequest(_) => {
                self.status.buddy = "waiting";
            }
            _ => {}
        }
    }

    fn on_data(&mut self, kind: &str, data: &Value) {
        let mapping = self.client.as_ref().and_then(|c| c.last_mapping());
        match kind {
            // No preview flight on computer.safety.started: on Hyprland the
            // overlay is in the frames, so the Drop jumping to the target
            // before the act reads to the brain as an unexpected screen
            // change, and the decider stops the plan ("needs replan"). The
            // Drop flies when the act is sent (Note::Act).
            "computer.safety.finished" => {
                if data["outcome"] == "block" && data["withdrawn"] != true {
                    let reason = data["reason"].as_str().unwrap_or("Blocked for safety");
                    self.notice("Blocked for safety", reason, "warn");
                    self.ui.send(&json!({"t": "home"}));
                }
            }
            "ink.draw" => {
                if self.drawing_on.load(Ordering::Relaxed)
                    && let Some(m) = mapping
                    && let Some(v) = ink_event(&m, data, ui::now())
                {
                    self.ui.send(&v);
                }
            }
            _ => {}
        }
    }

    fn drain_book(&mut self) {
        while let Ok(b) = self.book_rx.try_recv() {
            match b {
                Book::Act(t) => {
                    self.act_started = Some(t);
                    if !matches!(self.status.buddy, "waiting") {
                        self.status.buddy = "working";
                    }
                }
                Book::Acted { line, ok, via, at } => {
                    let ms = self
                        .act_started
                        .take()
                        .map(|t| at.saturating_duration_since(t).as_millis() as u64)
                        .unwrap_or(0);
                    let (text, glyph) = texts::step(&line, &via);
                    self.add_step(text, glyph, ok, ms);
                }
                Book::Shown { verb, data } => {
                    let text = if verb == "point" {
                        format!(
                            "Pointed at {}",
                            data["text"]
                                .as_str()
                                .map(|t| format!("\"{}\"", texts::short(t, 24)))
                                .unwrap_or_else(|| "a place".into())
                        )
                    } else if verb == "clear" || verb == "erase" {
                        "Cleared the drawings".into()
                    } else if verb == "answer" {
                        "Answered".into()
                    } else {
                        format!("Drew a {verb}")
                    };
                    let glyph = match verb.as_str() {
                        "point" => "point",
                        "answer" => "say",
                        _ => "draw",
                    };
                    self.add_step(text, glyph, true, 0);
                }
                Book::Confirm { id, summary, secs } => {
                    if self.ui.count() == 0 {
                        // No UI to show the card: no, at once (as on macOS).
                        let _ = self.answer_confirm(&id, false);
                    } else {
                        let deadline = Instant::now() + Duration::from_secs_f64(secs) + CONFIRM_GRACE;
                        self.confirms.push(Confirm { id, summary, deadline });
                    }
                }
                Book::ConfirmGone(id) => self.confirms.retain(|c| c.id != id),
            }
        }
    }

    /// A countdown that ended with no answer from the UI means no.
    fn expire_confirms(&mut self) {
        let now = Instant::now();
        let late: Vec<String> = self
            .confirms
            .iter()
            .filter(|c| c.deadline <= now)
            .map(|c| c.id.clone())
            .collect();
        for id in late {
            let _ = self.answer_confirm(&id, false);
        }
    }

    fn answer_confirm(&mut self, id: &str, ok: bool) -> Result<(), String> {
        let open = self.confirms.iter().position(|c| c.id == id);
        if let Some(i) = open {
            self.confirms.remove(i);
        }
        let r = match self.client.as_mut() {
            Some(c) => c.reply_confirm(id, ok).map(|_| ()),
            None => Ok(()),
        };
        self.ui.send(&json!({"t": "confirm_end", "id": id}));
        if self.status.buddy == "waiting" && self.confirms.is_empty() {
            self.status.buddy = if ok { "working" } else { "thinking" };
        }
        r
    }

    fn add_step(&mut self, text: String, glyph: &str, ok: bool, ms: u64) {
        let step = json!({"text": text, "glyph": glyph, "ok": ok, "ms": ms});
        if let Some(k) = self.task.as_mut() {
            k.steps.push(step.clone());
            self.ui
                .send(&json!({"t": "step", "task": k.id, "text": step["text"], "glyph": glyph, "ok": ok, "ms": ms}));
        }
    }

    fn finish_task(&mut self, state: &str) {
        let Some(k) = self.task.take() else { return };
        let ended = now_s();
        let item = json!({"id": k.id, "title": k.title, "mode": k.mode, "state": state,
            "started": k.started, "ended": ended, "steps": k.steps, "notes": k.notes});
        self.ui.send(&json!({"t": "task", "id": k.id, "state": state, "title": k.title, "notes": k.notes, "started": k.started, "ended": ended}));
        self.history.push(item);
        self.ui.send(&json!({"t": "recent", "items": self.history.items}));
    }

    // ---- what the user does ---------------------------------------------

    /// Typed text or a replay: send it now, or when the session is up.
    fn send_text(&mut self, data: Value) -> Result<(), String> {
        self.done_at = None;
        if self.want_session()? {
            self.capture();
            let c = self.client.as_mut().ok_or("Not connected to the brain.")?;
            c.send_event(TEXT_EVENT, &data)?;
        } else {
            self.queued.push((TEXT_EVENT.into(), data));
        }
        self.clear_label(); // not the last task's "Paused" or "Working"
        self.status.buddy = "thinking";
        self.status.busy = true;
        Ok(())
    }

    fn on_mic(&mut self, ev: MicEvent) {
        match ev {
            MicEvent::Chunk(pcm, level) => {
                if !self.talking {
                    return;
                }
                self.ui.send(&json!({"t": "level", "v": level}));
                if let Some(c) = self.client.as_mut() {
                    if let Err(e) = c.send_audio(&pcm) {
                        self.lost(&e);
                    }
                } else if self.audio_buf.len() * crate::mic::CHUNK < AUDIO_BUFFER_MAX {
                    self.audio_buf.push(pcm);
                }
            }
            MicEvent::Ended(why) => {
                if self.talking {
                    self.talking = false;
                    self.mic = None;
                    self.status.mic = false;
                    self.audio_buf.clear();
                    self.notice(
                        "Microphone unavailable",
                        why.as_deref().unwrap_or("The microphone stopped."),
                        "error",
                    );
                }
            }
        }
    }

    fn talk_on(&mut self) -> Result<(), String> {
        if self.talking {
            return Ok(());
        }
        self.done_at = None;
        self.ui.send(&json!({"t": "hush"}));
        let up = self.want_session()?;
        // A new channel for each recording: events from an old recorder
        // (a late "ended") cannot stop this one.
        let (tx, rx) = channel();
        let mic = Mic::start(tx).inspect_err(|e| self.notice("Microphone unavailable", e, "error"))?;
        self.mic_rx = rx;
        self.mic = Some(mic);
        self.talking = true;
        self.end_pending = None;
        if !up {
            self.audio_buf.clear();
        }
        self.status.mic = true;
        self.status.buddy = "listening";
        self.status.label = "Listening".into();
        self.capture();
        Ok(())
    }

    fn talk_off(&mut self) -> Result<(), String> {
        if !self.talking {
            return Ok(());
        }
        // Let the last chunk arrive, then stop the recorder.
        std::thread::sleep(Duration::from_millis(60));
        while let Ok(ev) = self.mic_rx.try_recv() {
            if matches!(ev, MicEvent::Chunk(..)) {
                self.on_mic(ev);
            }
        }
        self.talking = false;
        self.status.mic = false;
        self.mic = None;
        let pointer = desktop::cursor().map(|(x, y)| Point { x, y });
        if self.client.is_some() {
            self.capture();
            if let Some(c) = self.client.as_mut() {
                c.end_audio(pointer)?;
            }
        } else if self.starting.is_some() {
            self.end_pending = Some(pointer);
        }
        self.clear_label(); // not "Listening": the microphone is off
        self.status.buddy = "thinking";
        self.status.busy = true;
        Ok(())
    }

    fn send_esc(&self, t: f64) {
        // With a watcher, Esc goes through it: it knows the agent's own
        // Escape (drive mode types it, and the bind sees it too).
        if let Some(w) = &self.watcher {
            w.esc();
            return;
        }
        if let Some(tx) = &self.esc_tx {
            let _ = tx.send(UserEvent {
                kind: UserEventKind::KeyDown { escape: true },
                tag: 0,
                t,
            });
            let _ = tx.send(UserEvent {
                kind: UserEventKind::KeyUp,
                tag: 0,
                t,
            });
        }
    }

    /// One Esc: silence and clear the drawings. Two within 1 s: stop. `at`
    /// is when the UI line came in, not when the loop got to it.
    fn esc(&mut self, at: f64) {
        self.ui.send(&json!({"t": "clear"}));
        self.ui.send(&json!({"t": "hush"}));
        if self.client.is_none() && (self.starting.is_some() || !self.queued.is_empty()) {
            // Nothing runs yet: Esc cancels what waits for the session.
            self.close_session();
            return;
        }
        self.send_esc(at);
    }

    fn stop(&mut self, at: f64) {
        if let Some(w) = &self.watcher {
            w.stop();
            self.pump();
        } else if self.esc_tx.is_some() {
            self.send_esc(at);
            self.send_esc(at + 0.05);
            self.pump();
        }
        self.drop_waiting();
        self.starting = None;
        self.after_stop();
    }

    fn after_stop(&mut self) {
        // Esc twice stops the session for good: the next request opens a new one.
        if let Some(mut c) = self.client.take() {
            let _ = c.deny_pending();
        }
        self.drain_book();
        self.drop_confirms();
        self.esc_tx = None;
        self.watcher = None;
        self.drop_waiting();
        self.finish_task("stopped");
        self.status.busy = false;
        self.status.buddy = "paused";
        self.status.label = "Paused".into();
        self.status.detail = "Stopped".into();
        self.status.conn = "off";
        self.done_at = Some(Instant::now());
        self.ui.send(&json!({"t": "clear"}));
        self.ui.send(&json!({"t": "home"}));
    }

    fn insert_answer(&mut self, text: &str) -> Result<(), String> {
        if text.trim().is_empty() {
            return Err("Nothing to insert".into());
        }
        let c = self.client.as_mut().ok_or("Not connected to the brain.")?;
        c.send_event("answer.insert", &json!({"text": texts::short(text, 2000)}))
    }

    /// Run a past task again as a dry run. The title can be model text, so
    /// the brain gets it as a replay, not as the user's own words.
    fn replay(&mut self, id: &str) -> Result<(), String> {
        let title = self
            .history
            .items
            .iter()
            .find(|i| i["id"] == id)
            .and_then(|i| i["title"].as_str())
            .ok_or("That task is not in the history")?
            .to_string();
        self.set_settings(&json!({"mode": "dry-run"}))?;
        self.send_text(json!({"text": title, "replay": true}))
    }
}

/// The worker half of a session start: a brain of the current settings,
/// then the WebSocket.
fn start_session(s: &Settings, old: Option<Brain>) -> StartResult {
    let mut brain = old;
    let url = if s.auto_start_brain {
        let fp = brain::fingerprint(s);
        let restart = match brain.as_mut() {
            Some(b) => !b.alive() || b.fingerprint != fp,
            None => true,
        };
        if restart {
            drop(brain.take()); // the old brain stops when its stdin closes
            brain = Some(brain::start(s).map_err(|e| (None, e))?);
        }
        brain.as_ref().map(|b| b.url()).unwrap_or_default()
    } else {
        s.brain_url.clone()
    };
    match WsTransport::connect(&url, Duration::from_secs(10)) {
        Ok(transport) => Ok(Started { brain, transport }),
        Err(e) => Err((brain, e)),
    }
}

/// The session hook: show the Drop's flight, drawings and confirmations right
/// away (before the input goes out), and keep the rest for the timeline.
fn forward_note(ui: &Ui, book: &Sender<Book>, countdown: &AtomicU32, drawing_on: bool, n: Note) {
    match n {
        Note::Act { at, .. } => {
            if let Some([x, y]) = at {
                ui.send(&json!({"t": "fly", "x": x, "y": y, "preview": false, "ripple": true}));
            }
            let _ = book.send(Book::Act(Instant::now()));
        }
        Note::Acted { line, ok, via, .. } => {
            if !freefall_client_core::show::is_show(&line) {
                let _ = book.send(Book::Acted {
                    line,
                    ok,
                    via,
                    at: Instant::now(),
                });
            }
        }
        Note::Show { cmd_id, verb, data } => {
            if let Some(v) = show_event(&cmd_id, &verb, &data, drawing_on) {
                ui.send(&v);
            }
            let _ = book.send(Book::Shown { verb, data });
        }
        Note::Confirm(r) => {
            let cap = countdown.load(Ordering::Relaxed) as f64;
            let secs = if r.countdown_s.is_finite() && r.countdown_s > 0.0 {
                r.countdown_s.min(cap)
            } else {
                cap
            };
            ui.send(&json!({"t": "confirm", "id": r.confirm_id, "summary": r.summary, "countdown_s": secs}));
            let _ = book.send(Book::Confirm {
                id: r.confirm_id,
                summary: r.summary,
                secs,
            });
        }
        Note::ConfirmGone { confirm_id } => {
            ui.send(&json!({"t": "confirm_end", "id": confirm_id}));
            let _ = book.send(Book::ConfirmGone(confirm_id));
        }
    }
}

fn put_rect(o: &mut serde_json::Map<String, Value>, [x, y, w, h]: [f64; 4]) {
    o.insert("x".into(), json!(x));
    o.insert("y".into(), json!(y));
    o.insert("w".into(), json!(w));
    o.insert("h".into(), json!(h));
}

fn points(v: &Value) -> Vec<[f64; 2]> {
    v.as_array()
        .map(|a| {
            a.iter()
                .filter_map(|p| Some([p.get(0)?.as_f64()?, p.get(1)?.as_f64()?]))
                .collect()
        })
        .unwrap_or_default()
}

fn rect_of(v: &Value) -> Option<[f64; 4]> {
    let a = v.as_array().filter(|a| a.len() == 4)?;
    Some([a[0].as_f64()?, a[1].as_f64()?, a[2].as_f64()?, a[3].as_f64()?])
}

/// A `show` line as a UI event (omarchy/DESIGN.md): `point`, `clear`,
/// `answer` or `draw`. Geometry is in global points.
pub fn show_event(cmd_id: &str, verb: &str, data: &Value, drawing_on: bool) -> Option<Value> {
    match verb {
        "point" => {
            let mut v =
                json!({"t": "point", "x": data["x"], "y": data["y"], "label": data["text"], "hold_ms": DRAW_TTL_MS});
            if let Some(r) = data.get("rect") {
                v["box"] = r.clone();
            }
            Some(v)
        }
        "clear" => Some(json!({"t": "clear"})),
        "erase" => {
            let mut v = json!({"t": "clear"});
            if let Some(id) = data.get("id") {
                v["ids"] = json!([id]);
            } else if let Some(r) = data.get("rect").and_then(rect_of) {
                put_rect(v.as_object_mut()?, r);
            }
            Some(v)
        }
        "answer" => Some(json!({"t": "answer", "text": data["text"], "problem": false})),
        _ if !drawing_on => None,
        shape => {
            let mut v = json!({"t": "draw", "shape": shape, "id": data.get("id").cloned().unwrap_or(json!(cmd_id))});
            let o = v.as_object_mut()?;
            for k in ["text", "color", "width", "k"] {
                if let Some(x) = data.get(k) {
                    o.insert(k.into(), x.clone());
                }
            }
            let keep = data["keep"] == true;
            o.insert("ttl_ms".into(), json!(if keep { 0 } else { DRAW_TTL_MS }));
            let pts = points(&data["pts"]);
            if let Some(r) = data.get("rect").and_then(rect_of) {
                put_rect(o, r);
            } else if shape == "circle" {
                let (x, y, r) = (data["x"].as_f64()?, data["y"].as_f64()?, data["r"].as_f64()?);
                put_rect(o, [x - r, y - r, 2.0 * r, 2.0 * r]);
            } else if !pts.is_empty() {
                let (first, last) = (pts[0], pts[pts.len() - 1]);
                if matches!(shape, "line" | "arrow") {
                    o.insert("x1".into(), json!(first[0]));
                    o.insert("y1".into(), json!(first[1]));
                    o.insert("x2".into(), json!(last[0]));
                    o.insert("y2".into(), json!(last[1]));
                }
                let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
                for [x, y] in &pts {
                    x0 = x0.min(*x);
                    y0 = y0.min(*y);
                    x1 = x1.max(*x);
                    y1 = y1.max(*y);
                }
                put_rect(o, [x0, y0, x1 - x0, y1 - y0]);
                if pts.len() > 2 || !matches!(shape, "line" | "arrow") {
                    o.insert("pts".into(), json!(pts));
                }
            } else {
                o.insert("x".into(), data.get("x").cloned()?);
                o.insert("y".into(), data.get("y").cloned()?);
            }
            Some(v)
        }
    }
}

/// An `ink.draw` event (frame pixels) as a UI `draw` event, as macOS draws
/// it: `w` or `2r` or 40, `h` or `w`, 1200 ms.
pub fn ink_event(m: &Mapping, data: &Value, now: f64) -> Option<Value> {
    let p = &data["params"];
    let (x, y) = (p["x"].as_f64()?, p["y"].as_f64()?);
    let w = p["w"]
        .as_f64()
        .or_else(|| p["r"].as_f64().map(|r| r * 2.0))
        .unwrap_or(40.0);
    let h = p["h"].as_f64().unwrap_or(w);
    let sx = m.region[2] / m.frame[0] as f64;
    let sy = m.region[3] / m.frame[1] as f64;
    let mut v = json!({
        "t": "draw",
        "id": format!("ink{}", (now * 1000.0) as u64),
        // Ink has a rect and no points, so only the rect shapes of the UI
        // can draw it: the brain's "rect" (the inspect flash) and any other
        // name become a box.
        "shape": data["shape"]
            .as_str()
            .filter(|s| matches!(*s, "box" | "highlight" | "ellipse" | "circle"))
            .unwrap_or("box"),
        "ttl_ms": data["ttl_ms"].as_u64().unwrap_or(INK_TTL_MS),
    });
    let o = v.as_object_mut()?;
    put_rect(o, [m.region[0] + x * sx, m.region[1] + y * sy, w * sx, h * sy]);
    if let Some(t) = p["text"].as_str() {
        o.insert("text".into(), json!(t));
    }
    if let Some(c) = data.get("color").filter(|c| !c.is_null()) {
        o.insert("color".into(), c.clone());
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draw(verb: &str, data: Value) -> Value {
        show_event("c1", verb, &data, true).unwrap()
    }

    #[test]
    fn draw_events_follow_the_design() {
        let b = draw(
            "box",
            json!({"shape": "box", "rect": [10.0, 20.0, 30.0, 40.0], "color": "red"}),
        );
        assert_eq!(
            (b["t"].clone(), b["x"].clone(), b["w"].clone()),
            (json!("draw"), json!(10.0), json!(30.0))
        );
        assert_eq!(b["id"], "c1");
        assert_eq!(b["ttl_ms"], DRAW_TTL_MS);

        let c = draw("circle", json!({"x": 100.0, "y": 100.0, "r": 10.0, "keep": true}));
        assert_eq!(
            (c["x"].clone(), c["y"].clone(), c["w"].clone()),
            (json!(90.0), json!(90.0), json!(20.0))
        );
        assert_eq!(c["ttl_ms"], 0);

        let a = draw("arrow", json!({"pts": [[0.0, 0.0], [50.0, 20.0]]}));
        assert_eq!((a["x1"].clone(), a["y2"].clone()), (json!(0.0), json!(20.0)));
        assert!(a.get("pts").is_none());

        let s = draw(
            "stroke",
            json!({"pts": [[0.0, 5.0], [10.0, 0.0], [20.0, 9.0]], "id": "@s"}),
        );
        assert_eq!(s["pts"].as_array().unwrap().len(), 3);
        assert_eq!(
            (s["w"].clone(), s["h"].clone(), s["id"].clone()),
            (json!(20.0), json!(9.0), json!("@s"))
        );

        let l = draw("label", json!({"x": 5.0, "y": 6.0, "text": "Here"}));
        assert_eq!((l["x"].clone(), l["text"].clone()), (json!(5.0), json!("Here")));

        assert!(show_event("c1", "box", &json!({"rect": [0, 0, 1, 1]}), false).is_none());
    }

    #[test]
    fn erase_and_clear() {
        let e = show_event("c", "erase", &json!({"id": "@a"}), true).unwrap();
        assert_eq!(e, json!({"t": "clear", "ids": ["@a"]}));
        let e = show_event("c", "erase", &json!({"rect": [1.0, 2.0, 3.0, 4.0]}), true).unwrap();
        assert_eq!((e["x"].clone(), e["h"].clone()), (json!(1.0), json!(4.0)));
        assert_eq!(
            show_event("c", "clear", &json!({}), false).unwrap(),
            json!({"t": "clear"})
        );
    }

    #[test]
    fn private_display_ids_start_at_one() {
        let app = TargetBinding { pid: 7, start_time: 1 };
        let other = TargetBinding { pid: 8, start_time: 1 };
        let display = |id, x| DisplayInfo {
            id,
            width_pt: 1920.0,
            height_pt: 1080.0,
            scale: 1.0,
            origin: [x, 0.0],
        };
        let win = |owner, x| WindowInfo {
            owner,
            rect: [x, 100.0, 800.0, 600.0],
            on_screen: true,
        };
        let one = [display(1, 0.0)];
        let two = [display(1, 0.0), display(2, 1920.0)];
        // One display: 1, never 0 (0 is "unknown display" for every frame).
        assert_eq!(private_display_id(app, &one, &[win(app, 10.0)], None), 1);
        // The display that shows the target's window.
        assert_eq!(
            private_display_id(app, &two, &[win(other, 10.0), win(app, 2000.0)], Some(1)),
            2
        );
        // No window of the target yet: the focused display, then the first.
        assert_eq!(private_display_id(app, &two, &[win(other, 10.0)], Some(2)), 2);
        assert_eq!(private_display_id(app, &two, &[], Some(9)), 1);
        assert_eq!(private_display_id(app, &[], &[], None), 1);
    }

    #[test]
    fn the_idle_label_is_not_listening_when_the_mic_is_off() {
        assert_eq!(shown_label("Listening", false), "");
        assert_eq!(shown_label("Idle", false), "");
        assert_eq!(shown_label("Listening", true), "Listening");
        assert_eq!(shown_label("Thinking", false), "Thinking");
        assert_eq!(shown_label("Paused", false), "Paused");
    }

    #[test]
    fn ink_uses_radius_and_default_time() {
        let m = Mapping {
            region: [100.0, 0.0, 1000.0, 500.0],
            frame: [500, 250],
        };
        let v = ink_event(
            &m,
            &json!({"shape": "circle", "params": {"x": 10, "y": 10, "r": 5}}),
            1.0,
        )
        .unwrap();
        assert_eq!((v["x"].clone(), v["y"].clone()), (json!(120.0), json!(20.0)));
        assert_eq!((v["w"].clone(), v["h"].clone()), (json!(20.0), json!(20.0)));
        assert_eq!(v["ttl_ms"], INK_TTL_MS);
        assert_eq!(v["shape"], "circle");
        // The inspect flash ("Looked closer") is a "rect": the UI draws a box.
        let flash = json!({"shape": "rect", "params": {"x": 10, "y": 10, "w": 50, "h": 20}, "ttl_ms": 1200});
        let v = ink_event(&m, &flash, 1.0).unwrap();
        assert_eq!(v["shape"], "box");
        assert_eq!((v["w"].clone(), v["h"].clone()), (json!(100.0), json!(40.0)));
        assert_eq!(v["ttl_ms"], 1200);
    }
}
