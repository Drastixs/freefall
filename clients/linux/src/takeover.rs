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

/// Where the agent last moved the pointer (layout coordinates), and when.
#[derive(Debug, Clone, Default)]
pub struct AgentPointer(Arc<Mutex<Option<(f64, f64, Instant)>>>);

impl AgentPointer {
    pub fn record(&self, x: f64, y: f64) {
        if let Ok(mut p) = self.0.lock() {
            *p = Some((x, y, Instant::now()));
        }
    }
    pub fn last(&self) -> Option<(f64, f64, Instant)> {
        self.0.lock().ok().and_then(|p| *p)
    }
}

/// Did the user move the pointer between two reads?
pub fn user_moved(prev: CursorPos, now: CursorPos, agent: Option<(f64, f64)>) -> bool {
    let moved = (now.x - prev.x).abs() > 0.5 || (now.y - prev.y).abs() > 0.5;
    let agents = agent.is_some_and(|(x, y)| (now.x - x).abs() <= TOLERANCE && (now.y - y).abs() <= TOLERANCE);
    moved && !agents
}

/// The watcher thread's handle. Dropping it stops the thread.
pub struct Takeover {
    tx: Sender<Signal>,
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
        let (t_tx, t_active, t_quit) = (tx.clone(), active.clone(), quit.clone());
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
                            let agent = agent.last().map(|(x, y, _)| (x, y));
                            if let Some(p) = prev
                                && user_moved(p, now, agent)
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
            epoch,
            active,
            quit,
        }
    }

    /// One Esc press from the Hyprland bind (two within 1 s stop everything).
    pub fn esc(&self) {
        let e = UserEvent {
            kind: UserEventKind::KeyDown { escape: true },
            tag: 0,
            t: self.epoch.elapsed().as_secs_f64(),
        };
        let _ = self.tx.send(Signal::User(e));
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
        assert!(!user_moved(at(10.0, 10.0), at(10.0, 10.0), None), "still");
        assert!(user_moved(at(10.0, 10.0), at(40.0, 10.0), None));
        assert!(
            !user_moved(at(10.0, 10.0), at(500.0, 300.0), Some((500.5, 300.5))),
            "the agent's move"
        );
        assert!(
            user_moved(at(500.0, 300.0), at(520.0, 300.0), Some((500.5, 300.5))),
            "the user moved on from it"
        );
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
        w.esc();
        w.esc();
        let esc: Vec<_> = m.drain();
        let mut a = InputArbiter::new();
        assert!(
            esc.iter().any(|e| a.observe(*e, false) == Decision::KillAll),
            "Esc twice from the bind"
        );
    }
}
