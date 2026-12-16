//! The daemon's main loop. One thread owns the session; the UI socket, the
//! microphone and the user-input watchers feed it through channels.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use freefall_client_core::backend::Backends;
use freefall_client_core::privacy::{CaptureScope, TargetBinding};
use freefall_client_core::protocol::{BrainEvent, Mode, Point};
use freefall_client_core::safety::{ConfirmPolicy, UserEvent, UserEventKind};
use freefall_client_core::session::{Client, ClientConfig, Note};
use freefall_client_core::transport::WsTransport;
use serde_json::{Value, json};

use crate::brain::{self, Brain};
use crate::desktop;
use crate::mic::{Mic, MicEvent};
use crate::store::{History, Settings, keys};
use crate::texts;
use crate::ui::{Inbound, Ui};

pub const CLIENT_NAME: &str = "freefall-linux/0.2-omarchy";

/// What the OS side gives a session: backends, the bound app (Private
/// mode) and a source of user input events (takeover).
pub struct Platform {
    pub name: &'static str,
    #[allow(clippy::type_complexity)]
    pub open: fn(Mode, Option<&str>) -> Result<(Backends, Option<TargetBinding>, Option<UserSource>), String>,
}

/// User input from the OS (pointer takeover); polled by the session.
pub type UserSource = Box<dyn FnMut() -> Vec<UserEvent>>;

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

/// Bookkeeping notes from the session hook, handled after each pump.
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
}

pub struct App {
    ui: Ui,
    inbound: Receiver<Inbound>,
    platform: Platform,
    settings: Settings,
    history: History,
    brain: Option<Brain>,
    client: Option<Client<WsTransport>>,
    esc_tx: Option<Sender<UserEvent>>,
    book_rx: Receiver<Book>,
    book_tx: Sender<Book>,
    countdown: Arc<AtomicU32>,
    mic: Option<Mic>,
    mic_rx: Receiver<MicEvent>,
    mic_tx: Sender<MicEvent>,
    talking: bool,
    status: Status,
    sent_status: Option<String>,
    task: Option<Task>,
    act_started: Option<Instant>,
    epoch: Instant,
    ptr_on: bool,
    last_ptr: Option<(f64, f64)>,
    last_ptr_at: Instant,
    last_frame: Instant,
    last_state: Instant,
    reconnect: Option<(u32, Instant, String)>,
    done_at: Option<Instant>,
    /// Text typed before the session was up.
    queued: Vec<String>,
    shared_ptr: Rc<RefCell<Option<(f64, f64)>>>,
}

impl App {
    pub fn new(ui: Ui, inbound: Receiver<Inbound>, platform: Platform) -> App {
        let (book_tx, book_rx) = channel();
        let (mic_tx, mic_rx) = channel();
        let settings = Settings::load();
        let countdown = Arc::new(AtomicU32::new(settings.countdown));
        App {
            ui,
            inbound,
            platform,
            settings,
            history: History::load(),
            brain: None,
            client: None,
            esc_tx: None,
            book_rx,
            book_tx,
            countdown,
            mic: None,
            mic_rx,
            mic_tx,
            talking: false,
            status: Status {
                conn: "off",
                buddy: "idle",
                ..Status::default()
            },
            sent_status: None,
            task: None,
            act_started: None,
            epoch: Instant::now(),
            ptr_on: false,
            last_ptr: None,
            last_ptr_at: Instant::now(),
            last_frame: Instant::now(),
            last_state: Instant::now(),
            reconnect: None,
            done_at: None,
            queued: Vec::new(),
            shared_ptr: Rc::new(RefCell::new(None)),
        }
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
                Ok(Inbound::Connected) => self.greet(),
                Ok(Inbound::Msg(m)) => self.on_ui(m),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => std::process::exit(0),
            }
        }
        // 2. The microphone.
        while let Ok(ev) = self.mic_rx.try_recv() {
            match ev {
                MicEvent::Chunk(pcm, level) => {
                    if self.talking {
                        self.ui.send(&json!({"t": "level", "v": level}));
                        if let Some(c) = self.client.as_mut()
                            && let Err(e) = c.send_audio(&pcm)
                        {
                            self.lost(&e);
                        }
                    }
                }
                MicEvent::Ended(why) => {
                    if self.talking {
                        self.talking = false;
                        self.mic = None;
                        self.status.mic = false;
                        self.notice(
                            "Microphone unavailable",
                            why.as_deref().unwrap_or("The microphone stopped."),
                            "error",
                        );
                    }
                }
            }
        }
        // 3. The session.
        if self.client.is_some() {
            self.pump();
        } else {
            std::thread::sleep(Duration::from_millis(30));
            self.try_reconnect();
        }
        self.drain_book();
        // 4. Frames while something happens, the pointer, client.state.
        let busy = self.status.busy || self.talking;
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
            if let Some((x, y)) = desktop::cursor() {
                *self.shared_ptr.borrow_mut() = Some((x, y));
                if let Some(c) = self.client.as_mut() {
                    let _ = c.send_state(Vec::new(), Point { x, y }, None);
                }
            }
        }
        if let Some(t) = self.done_at
            && t.elapsed() >= Duration::from_secs(4)
        {
            self.done_at = None;
            if matches!(self.status.buddy, "done" | "error") {
                self.status.buddy = "idle";
            }
        }
        self.push_status();
    }

    // ---- UI ---------------------------------------------------------------

    fn greet(&mut self) {
        self.ui.send(
            &json!({"t": "hello", "version": 1, "daemon": format!("freefall-omarchy/{}", env!("CARGO_PKG_VERSION"))}),
        );
        self.sent_status = None;
        self.push_status();
        self.send_settings();
        self.ui.send(&json!({"t": "recent", "items": self.history.items}));
        self.ui.send(&json!({"t": "keys", "names": keys::names()}));
    }

    fn send_settings(&self) {
        let mut v = serde_json::to_value(&self.settings).unwrap_or_default();
        if let Some(o) = v.as_object_mut() {
            o.insert("recipients".into(), json!(self.settings.recipients()));
            o.insert("consented".into(), json!(self.settings.consented()));
            o.insert("effectiveMode".into(), json!(self.settings.effective_mode()));
            o.insert("demo".into(), json!(self.settings.is_demo()));
        }
        self.ui.send(&json!({"t": "settings", "settings": v}));
    }

    fn push_status(&mut self) {
        let s = &self.status;
        let v = json!({
            "t": "state",
            "conn": s.conn,
            "mode": self.settings.effective_mode(),
            "buddy": s.buddy,
            "label": s.label,
            "detail": s.detail,
            "sending": self.settings.sending_text(),
            "busy": s.busy || s.mic,
            "mic": s.mic,
        });
        let text = v.to_string();
        if self.sent_status.as_deref() != Some(&text) {
            self.ui.send(&v);
            self.sent_status = Some(text);
        }
    }

    fn notice(&self, short: &str, full: &str, level: &str) {
        self.ui
            .send(&json!({"t": "notice", "short": texts::fit(short), "full": full, "level": level}));
    }

    fn reply(&self, m: &Value, r: Result<(), String>) {
        if let Some(req) = m.get("req") {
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
        let t = m["t"].as_str().unwrap_or("").to_string();
        let r = match t.as_str() {
            "ask" => {
                let text = m["text"].as_str().unwrap_or("").trim().to_string();
                if text.is_empty() { Ok(()) } else { self.ask(text) }
            }
            "talk" => {
                if m["on"].as_bool().unwrap_or(false) {
                    self.talk_on()
                } else {
                    self.talk_off()
                }
            }
            "esc" => {
                self.esc();
                Ok(())
            }
            "stop" => {
                self.stop();
                Ok(())
            }
            "confirm" => {
                let id = m["id"].as_str().unwrap_or("");
                let ok = m["approved"].as_bool().unwrap_or(false);
                match self.client.as_mut() {
                    Some(c) => c.reply_confirm(id, ok).map(|_| ()),
                    None => Ok(()),
                }
                .map(|()| {
                    self.ui.send(&json!({"t": "confirm_end", "id": id}));
                    if self.status.buddy == "waiting" {
                        self.status.buddy = if ok { "working" } else { "thinking" };
                    }
                })
            }
            "mode" => {
                let mode = m["mode"].clone();
                self.set_settings(&json!({"mode": mode}))
            }
            "settings" => self.set_settings(&m["set"]),
            "key" => {
                let r = keys::store(m["name"].as_str().unwrap_or(""), m["value"].as_str().unwrap_or(""));
                self.ui.send(&json!({"t": "keys", "names": keys::names()}));
                if r.is_ok() {
                    self.close_session(); // the brain restarts with the new key
                }
                r
            }
            "connect" => {
                self.reconnect = None;
                self.ensure_session().map(|_| ())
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
        self.reply(&m, r);
    }

    fn set_settings(&mut self, set: &Value) -> Result<(), String> {
        let before = self.settings.clone();
        self.settings.merge(set)?;
        self.settings.save()?;
        self.countdown.store(self.settings.countdown, Ordering::Relaxed);
        let needs_new_session = before.effective_mode() != self.settings.effective_mode()
            || before.capture_mode != self.settings.capture_mode
            || before.private_app != self.settings.private_app
            || before.confirm_risky != self.settings.confirm_risky
            || brain::specs(&before) != brain::specs(&self.settings)
            || before.planner != self.settings.planner
            || before.decider != self.settings.decider
            || before.stt != self.settings.stt
            || before.stt_language != self.settings.stt_language
            || before.brain_url != self.settings.brain_url
            || before.auto_start_brain != self.settings.auto_start_brain;
        if needs_new_session {
            self.close_session();
        }
        self.send_settings();
        Ok(())
    }

    // ---- the session ----------------------------------------------------

    fn close_session(&mut self) {
        if let Some(c) = self.client.as_mut() {
            let _ = c.deny_pending();
        }
        self.client = None;
        self.esc_tx = None;
        self.talking = false;
        self.mic = None;
        self.status = Status {
            conn: "off",
            buddy: "idle",
            ..Status::default()
        };
        self.reconnect = None;
    }

    /// Start the brain if needed and open a session. Ok(true) when new.
    fn ensure_session(&mut self) -> Result<bool, String> {
        if self.client.is_some() {
            return Ok(false);
        }
        if !self.settings.consented() {
            self.ui.send(&json!({"t": "consent"}));
            return Err("Agree to what is sent, and to whom, first".into());
        }
        self.status.conn = "connecting";
        self.push_status();
        let url = if self.settings.auto_start_brain {
            let fp = brain::fingerprint(&self.settings);
            let restart = match self.brain.as_mut() {
                Some(b) => !b.alive() || b.fingerprint != fp,
                None => true,
            };
            if restart {
                self.brain = None;
                self.status.detail = "Starting the brain".into();
                self.push_status();
                match brain::start(&self.settings) {
                    Ok(b) => self.brain = Some(b),
                    Err(e) => {
                        self.status.conn = "unreachable";
                        self.status.detail.clear();
                        return Err(e);
                    }
                }
                self.status.detail.clear();
            }
            self.brain.as_ref().map(|b| b.url()).unwrap_or_default()
        } else {
            self.settings.brain_url.clone()
        };
        let mode_s = self.settings.effective_mode().to_string();
        let mode: Mode = serde_json::from_value(json!(mode_s)).map_err(|e| e.to_string())?;
        let private = (self.settings.capture_mode == "app" && !self.settings.private_app.is_empty())
            .then(|| self.settings.private_app.clone());
        let (backends, target, user_source) = (self.platform.open)(mode, private.as_deref()).inspect_err(|_| {
            self.status.conn = "unreachable";
        })?;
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
                display: 0,
            };
        }
        let transport = WsTransport::connect(&url, Duration::from_secs(10)).inspect_err(|_| {
            self.status.conn = "unreachable";
        })?;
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
        self.esc_tx = Some(esc_tx);
        client.set_opener(Box::new(desktop::open));
        let ui = self.ui.clone();
        let book = self.book_tx.clone();
        let countdown = self.countdown.clone();
        let drawing_on = self.settings.drawing_on;
        client.set_note_hook(Box::new(move |n| forward_note(&ui, &book, &countdown, drawing_on, n)));
        client.start(Duration::from_secs(10)).map_err(|e| {
            self.status.conn = "unreachable";
            if e.contains("no session.created") {
                "The brain did not answer in time, so nothing was sent to it.".to_string()
            } else {
                e
            }
        })?;
        self.client = Some(client);
        self.status.conn = "ready";
        if let Some((_, _, _)) = self.reconnect.take() {
            self.notice("Back online", texts::RECONNECTED, "info");
        }
        self.push_status();
        Ok(true)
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
        self.talking = false;
        self.mic = None;
        self.status.mic = false;
        self.status.busy = false;
        self.status.buddy = if was_busy { "error" } else { "idle" };
        self.status.conn = "connecting";
        let attempt = self.reconnect.as_ref().map_or(1, |r| r.0 + 1);
        if was_busy {
            self.finish_task("stopped");
        }
        let delays = [0.5, 1.0, 2.0, 4.0, 8.0];
        if attempt as usize > delays.len() {
            self.status.conn = "unreachable";
            self.reconnect = None;
            let full = texts::gave_up(why, delays.len());
            self.notice("Can't reach the brain", &full, "error");
            return;
        }
        let at = Instant::now() + Duration::from_secs_f64(delays[attempt as usize - 1]);
        self.notice(
            "Lost the brain. Reconnecting",
            &texts::reconnecting(why, attempt as usize, delays.len()),
            "warn",
        );
        self.reconnect = Some((attempt, at, why.to_string()));
    }

    fn try_reconnect(&mut self) {
        let Some((attempt, at, why)) = self.reconnect.clone() else {
            return;
        };
        if Instant::now() < at {
            return;
        }
        match self.ensure_session() {
            Ok(_) => {}
            Err(e) => {
                self.reconnect = Some((attempt, at, why));
                self.lost(&e);
            }
        }
    }

    fn on_brain(&mut self, ev: BrainEvent) {
        match ev {
            BrainEvent::Label(l) => {
                self.status.label = l.label.clone();
                self.status.detail = l.detail.clone().unwrap_or_default();
                let waiting = self.client.as_ref().is_some_and(|c| !c.pending.is_empty());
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
        let map = |c: &Client<WsTransport>, x: f64, y: f64| {
            c.last_mapping().and_then(|m| m.to_global(x as i64, y as i64).ok())
        };
        match kind {
            "computer.safety.started" => {
                if let (Some(c), Some(x), Some(y)) = (
                    self.client.as_ref(),
                    data["target"]["x"].as_f64(),
                    data["target"]["y"].as_f64(),
                ) && let Some((gx, gy)) = map(c, x, y)
                {
                    self.ui
                        .send(&json!({"t": "fly", "x": gx, "y": gy, "preview": true, "ripple": false}));
                }
            }
            "computer.safety.finished" => {
                if data["outcome"] == "block" && data["withdrawn"] != true {
                    let reason = data["reason"].as_str().unwrap_or("Blocked for safety");
                    self.notice("Blocked for safety", reason, "warn");
                    self.ui.send(&json!({"t": "home"}));
                }
            }
            "ink.draw" => {
                if !self.settings.drawing_on {
                    return;
                }
                let p = &data["params"];
                if let (Some(c), Some(x), Some(y)) = (self.client.as_ref(), p["x"].as_f64(), p["y"].as_f64())
                    && let Some(m) = c.last_mapping()
                {
                    let sx = m.region[2] / m.frame[0] as f64;
                    let sy = m.region[3] / m.frame[1] as f64;
                    let (gx, gy) = (m.region[0] + x * sx, m.region[1] + y * sy);
                    let w = p["w"].as_f64().unwrap_or(0.0) * sx;
                    let h = p["h"].as_f64().unwrap_or(0.0) * sy;
                    self.ui.send(
                        &json!({"t": "draw", "id": format!("ink{}", self.epoch.elapsed().as_millis()),
                        "shape": "box", "rect": [gx, gy, w, h], "color": data["color"], "ttl_ms": data["ttl_ms"]}),
                    );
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
                    } else {
                        format!("Drew a {verb}")
                    };
                    self.add_step(text, if verb == "point" { "point" } else { "draw" }, true, 0);
                }
            }
        }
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

    fn ask(&mut self, text: String) -> Result<(), String> {
        self.done_at = None;
        if let Err(e) = self.ensure_session() {
            self.queued.clear();
            return Err(e);
        }
        self.capture();
        let c = self.client.as_mut().ok_or("Not connected to the brain.")?;
        c.send_text(&text)?;
        self.status.buddy = "thinking";
        self.status.busy = true;
        Ok(())
    }

    fn talk_on(&mut self) -> Result<(), String> {
        if self.talking {
            return Ok(());
        }
        self.done_at = None;
        self.ui.send(&json!({"t": "hush"}));
        self.ensure_session()?;
        let mic = Mic::start(self.mic_tx.clone()).inspect_err(|e| self.notice("Microphone unavailable", e, "error"))?;
        self.mic = Some(mic);
        self.talking = true;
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
        self.talking = false;
        self.status.mic = false;
        // Let the last chunk arrive, then stop the recorder.
        std::thread::sleep(Duration::from_millis(60));
        while let Ok(MicEvent::Chunk(pcm, _)) = self.mic_rx.try_recv() {
            if let Some(c) = self.client.as_mut() {
                let _ = c.send_audio(&pcm);
            }
        }
        self.mic = None;
        self.capture();
        let pointer = desktop::cursor().map(|(x, y)| Point { x, y });
        if let Some(c) = self.client.as_mut() {
            c.end_audio(pointer)?;
        }
        self.status.buddy = "thinking";
        self.status.busy = true;
        Ok(())
    }

    fn esc(&mut self) {
        // One Esc: silence and clear the drawings. Two within 1 s: stop.
        self.ui.send(&json!({"t": "clear"}));
        self.ui.send(&json!({"t": "hush"}));
        if let Some(tx) = &self.esc_tx {
            let t = self.epoch.elapsed().as_secs_f64();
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

    fn stop(&mut self) {
        if let Some(tx) = &self.esc_tx {
            let t = self.epoch.elapsed().as_secs_f64();
            for dt in [0.0, 0.05] {
                let _ = tx.send(UserEvent {
                    kind: UserEventKind::KeyDown { escape: true },
                    tag: 0,
                    t: t + dt,
                });
                let _ = tx.send(UserEvent {
                    kind: UserEventKind::KeyUp,
                    tag: 0,
                    t: t + dt,
                });
            }
            self.pump();
        }
        self.talking = false;
        self.mic = None;
        self.after_stop();
    }

    fn after_stop(&mut self) {
        // Esc twice stops the session for good: the next request opens a new one.
        if let Some(mut c) = self.client.take() {
            let _ = c.deny_pending();
        }
        self.esc_tx = None;
        self.finish_task("stopped");
        self.status.mic = false;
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
        self.ask(title)
    }
}

/// The session hook: show the Drop's flight, drawings and confirmations right
/// away (before the input goes out), and keep the rest for the timeline.
fn forward_note(ui: &Ui, book: &Sender<Book>, countdown: &Arc<AtomicU32>, drawing_on: bool, n: Note) {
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
            match verb.as_str() {
                "point" => {
                    let mut v =
                        json!({"t": "point", "x": data["x"], "y": data["y"], "label": data["text"], "hold_ms": 6000});
                    if let Some(r) = data.get("rect") {
                        v["box"] = r.clone();
                    }
                    ui.send(&v);
                }
                "clear" => ui.send(&json!({"t": "clear"})),
                "erase" => match data.get("id") {
                    Some(id) => ui.send(&json!({"t": "clear", "ids": [id]})),
                    None => ui.send(&json!({"t": "clear", "rect": data["rect"]})),
                },
                "answer" => ui.send(&json!({"t": "answer", "text": data["text"], "problem": false})),
                _ if drawing_on => {
                    let mut v = data.clone();
                    let keep = v["keep"] == true;
                    if let Some(o) = v.as_object_mut() {
                        o.insert("t".into(), json!("draw"));
                        o.entry("id").or_insert(json!(cmd_id));
                        o.insert("ttl_ms".into(), json!(if keep { 0 } else { 6000 }));
                    }
                    ui.send(&v);
                }
                _ => {}
            }
            let _ = book.send(Book::Shown { verb, data });
        }
        Note::Confirm(r) => {
            let cap = countdown.load(Ordering::Relaxed) as f64;
            let secs = if r.countdown_s > 0.0 {
                r.countdown_s.min(cap)
            } else {
                cap
            };
            ui.send(&json!({"t": "confirm", "id": r.confirm_id, "summary": r.summary, "countdown_s": secs}));
        }
        Note::ConfirmGone { confirm_id } => ui.send(&json!({"t": "confirm_end", "id": confirm_id})),
    }
}
