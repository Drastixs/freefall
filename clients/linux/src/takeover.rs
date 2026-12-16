//! User takeover and Esc on Hyprland, for the core's `InputArbiter`.
//!
//! A Wayland client can not watch global input. So:
//!
//! - Pointer: a thread reads `j/cursorpos` about 20 times a second. A pointer
//!   that moved to a place the agent did not put it is the user's: it goes
//!   to the session as a `MouseMove` (three within 0.25 s take over, the
//!   arbiter's rule). The input backend records every place it moves the
//!   pointer to in an [`AgentPointer`] before it posts the motion.
//! - Esc: a non-consuming Hyprland bind on Escape tells the daemon, which
//!   calls [`Takeover::esc`]. Two within a second stop everything.
//!
//! A watcher that can no longer read the pointer reports a stop: the user
//! would otherwise have no way to take over.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use freefall_client_core::safety::{UserEvent, UserEventKind};

use crate::hypr::CursorPos;
use crate::monitor::Signal;

/// About 20 reads a second.
pub const PERIOD: Duration = Duration::from_millis(50);
/// The agent's own pointer is within this many layout pixels of where it
/// posted it (Hyprland reports whole pixels; the agent posts pixel centres).
pub const TOLERANCE: f64 = 2.0;
/// Reads that fail in a row before the watcher reports a stop (about 1 s).
pub const MAX_FAILURES: u32 = 20;
/// The agent's moves the watcher still counts as its own: a read can come
/// after the next move is recorded but before the compositor applied it.
pub const RECENT_MOVES: Duration = Duration::from_secs(1);
const KEEP_MOVES: usize = 32;

/// An Esc from the Hyprland bind this soon after the agent pressed Escape
/// is the agent's own key, not the user's.
pub const OWN_ESCAPE: Duration = Duration::from_millis(400);

/// Where the agent last moved the pointer (layout coordinates), and when;
/// and when it last pressed Escape (the Hyprland bind sees that key too).
#[derive(Debug, Clone, Default)]
pub struct AgentPointer {
    /// Recent moves, oldest first.
    pointer: Arc<Mutex<std::collections::VecDeque<(f64, f64, Instant)>>>,
    escape: Arc<Mutex<Option<Instant>>>,
}

impl AgentPointer {
    pub fn record(&self, x: f64, y: f64) {
        if let Ok(mut p) = self.pointer.lock() {
            p.push_back((x, y, Instant::now()));
            while p.len() > KEEP_MOVES {
                p.pop_front();
            }
        }
    }
    /// The last place the agent moved the pointer to, and when.
    pub fn last(&self) -> Option<(f64, f64, Instant)> {
        self.pointer.lock().ok().and_then(|p| p.back().copied())
    }
    /// The places the watcher counts as the agent's: the last one, and every
    /// one from the last [`RECENT_MOVES`].
    pub fn recent(&self) -> Vec<(f64, f64)> {
        let Ok(p) = self.pointer.lock() else { return Vec::new() };
        let n = p.len();
        p.iter()
            .enumerate()
            .filter(|(i, m)| *i + 1 == n || m.2.elapsed() <= RECENT_MOVES)
            .map(|(_, m)| (m.0, m.1))
            .collect()
    }
    pub fn record_escape(&self) {
        if let Ok(mut e) = self.escape.lock() {
            *e = Some(Instant::now());
        }
    }
    /// Did the agent press Escape within [`OWN_ESCAPE`]?
    pub fn escaped_just_now(&self) -> bool {
        self.escape
            .lock()
            .ok()
            .and_then(|e| *e)
            .is_some_and(|t| t.elapsed() <= OWN_ESCAPE)
    }
}

/// Did the user move the pointer between two reads?
/// `agent` are the places the agent moved the pointer to lately.
pub fn user_moved(prev: CursorPos, now: CursorPos, agent: &[(f64, f64)]) -> bool {
    let moved = (now.x - prev.x).abs() > 0.5 || (now.y - prev.y).abs() > 0.5;
    let agents = agent
        .iter()
        .any(|(x, y)| (now.x - x).abs() <= TOLERANCE && (now.y - y).abs() <= TOLERANCE);
    moved && !agents
}

/// The watcher thread's handle. Dropping it stops the thread.
pub struct Takeover {
    tx: Sender<Signal>,
    agent: AgentPointer,
    epoch: Instant,
    active: Arc<AtomicBool>,
    quit: Arc<AtomicBool>,
}

impl Takeover {
    /// Start watching with the real `j/cursorpos`.
    pub fn start(tx: Sender<Signal>, agent: AgentPointer) -> Takeover {
        Self::start_with(tx, agent, crate::hypr::cursor_pos, PERIOD)
    }

    /// Start watching with any pointer source (tests).
    pub fn start_with(
        tx: Sender<Signal>,
        agent: AgentPointer,
        read: impl Fn() -> Result<CursorPos, String> + Send + 'static,
        period: Duration,
    ) -> Takeover {
        let epoch = Instant::now();
        let active = Arc::new(AtomicBool::new(true));
        let quit = Arc::new(AtomicBool::new(false));
        let (t_tx, t_active, t_quit, t_agent) = (tx.clone(), active.clone(), quit.clone(), agent.clone());
        std::thread::Builder::new()
            .name("freefall-takeover".into())
            .spawn(move || {
                let mut prev: Option<CursorPos> = None;
                let mut failures = 0;
                while !t_quit.load(Ordering::Relaxed) {
                    std::thread::sleep(period);
                    if !t_active.load(Ordering::Relaxed) {
                        prev = None;
                        continue;
                    }
                    match read() {
                        Ok(now) => {
                            failures = 0;
                            if let Some(p) = prev
                                && user_moved(p, now, &t_agent.recent())
                            {
                                let e = UserEvent {
                                    kind: UserEventKind::MouseMove,
                                    tag: 0,
                                    t: epoch.elapsed().as_secs_f64(),
                                };
                                if t_tx.send(Signal::User(e)).is_err() {
                                    return;
                                }
                            }
                            prev = Some(now);
                        }
                        Err(_) => {
                            failures += 1;
                            if failures >= MAX_FAILURES {
                                let _ = t_tx.send(Signal::Stop);
                                return;
                            }
                        }
                    }
                }
            })
            .expect("spawn the takeover watcher");
        Takeover {
            tx,
            agent,
            epoch,
            active,
            quit,
        }
    }

    /// One Esc press from the Hyprland bind (two within 1 s stop everything).
    /// The agent's own Escape (drive mode) reaches the bind too: an Esc
    /// right after it is ignored. Returns whether the press counted.
    pub fn esc(&self) -> bool {
        if self.agent.escaped_just_now() {
            return false;
        }
        let e = UserEvent {
            kind: UserEventKind::KeyDown { escape: true },
            tag: 0,
            t: self.epoch.elapsed().as_secs_f64(),
        };
        self.tx.send(Signal::User(e)).is_ok()
    }

    /// Stop everything at once (the UI's stop button).
    pub fn stop(&self) {
        let _ = self.tx.send(Signal::Stop);
    }

    /// Read the pointer only while the agent is busy (saves wake-ups).
    pub fn set_active(&self, on: bool) {
        self.active.store(on, Ordering::Relaxed);
    }
}

impl Drop for Takeover {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::monitor::ChannelMonitor;
    use freefall_client_core::safety::{Decision, InputArbiter};

    fn at(x: f64, y: f64) -> CursorPos {
        CursorPos { x, y }
    }

    #[test]
    fn only_motion_the_agent_did_not_make_is_the_users() {
        assert!(!user_moved(at(10.0, 10.0), at(10.0, 10.0), &[]), "still");
        assert!(user_moved(at(10.0, 10.0), at(40.0, 10.0), &[]));
        let agent_at = [(500.5, 300.5)];
        assert!(
            !user_moved(at(10.0, 10.0), at(500.0, 300.0), &agent_at),
            "the agent's move"
        );
        assert!(
            user_moved(at(500.0, 300.0), at(520.0, 300.0), &agent_at),
            "the user moved on from it"
        );
        // Read after the next move was recorded but before it was applied.
        let agent = AgentPointer::default();
        agent.record(100.5, 100.5);
        agent.record(130.5, 100.5);
        assert!(!user_moved(at(70.0, 100.0), at(100.0, 100.0), &agent.recent()));
        assert_eq!(agent.last().map(|m| (m.0, m.1)), Some((130.5, 100.5)));
    }

    #[test]
    fn the_watcher_reports_user_motion_and_esc_and_a_lost_pointer() {
        use std::sync::atomic::AtomicUsize;
        let (mut m, tx) = ChannelMonitor::new();
        let agent = AgentPointer::default();
        // The pointer: still, then the agent's jump, then the user drags it.
        let path = [
            (5.0, 5.0),
            (5.0, 5.0),
            (300.0, 200.0),
            (300.0, 200.0),
            (310.0, 200.0),
            (320.0, 200.0),
            (330.0, 200.0),
        ];
        let n = Arc::new(AtomicUsize::new(0));
        let n2 = n.clone();
        agent.record(300.4, 200.4);
        let w = Takeover::start_with(
            tx,
            agent.clone(),
            move || {
                let i = n2.fetch_add(1, Ordering::SeqCst);
                path.get(i).map(|(x, y)| at(*x, *y)).ok_or("gone".to_string())
            },
            Duration::from_millis(2),
        );
        let mut events = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) && events.len() < 5 {
            events.extend(m.drain());
            std::thread::sleep(Duration::from_millis(5));
        }
        let moves = events.iter().filter(|e| e.kind == UserEventKind::MouseMove).count();
        assert_eq!(moves, 3, "only the user's three moves: {events:?}");
        let mut a = InputArbiter::new();
        let mut decisions: Vec<Decision> = events
            .iter()
            .filter(|e| e.kind == UserEventKind::MouseMove)
            .map(|e| a.observe(*e, true))
            .collect();
        assert_eq!(
            decisions.pop(),
            Some(Decision::Interrupt),
            "three quick moves take over"
        );
        // After the path ends, reads fail: the watcher reports a stop (Esc twice).
        assert!(
            events
                .iter()
                .filter(|e| e.kind == UserEventKind::KeyDown { escape: true })
                .count()
                >= 2,
            "a lost pointer is a stop: {events:?}"
        );
        agent.record_escape();
        assert!(!w.esc(), "right after the agent's own Escape");
        assert!(m.drain().is_empty());
        std::thread::sleep(OWN_ESCAPE + Duration::from_millis(50));
        assert!(w.esc() && w.esc());
        let esc: Vec<_> = m.drain();
        let mut a = InputArbiter::new();
        assert!(
            esc.iter().any(|e| a.observe(*e, false) == Decision::KillAll),
            "Esc twice from the bind"
        );
    }
}
