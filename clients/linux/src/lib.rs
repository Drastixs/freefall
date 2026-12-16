//! Freefall client for Omarchy (Arch Linux, Hyprland 0.57+). No other
//! desktop is supported: no X11, no other Wayland compositor.
//!
//! The session, protocol, safety and privacy rules come from
//! `freefall-client-core`. This crate adds the Hyprland backends:
//!
//! - [`hypr`]: the Hyprland IPC socket (`j/monitors`, `j/clients`,
//!   `j/cursorpos`, `j/layers`), typed.
//! - [`capture`]: displays and windows from the IPC in layout coordinates.
//!   Full-screen frames from `grim`; Private frames from the target's own
//!   windows only ([`toplevel`], Hyprland's toplevel export), so no other
//!   app is in them, even under a translucent window (fail closed).
//! - [`wl_input`] (drive mode): the wlr virtual pointer and the virtual
//!   keyboard with a keymap made for the keysyms needed ([`keymap`]).
//! - [`takeover`]: reads the pointer about 20 times a second; motion the
//!   agent did not make is the user's. Esc comes from a Hyprland bind
//!   through the daemon ([`takeover::Takeover::esc`]).
//! - Accessibility ([`atspi`], [`ax`], [`atspi_dbus`]): AT-SPI over D-Bus,
//!   only the target's own connections (pid plus start time); extents are
//!   window-relative plus the window's place from the IPC. Background mode
//!   acts through Action, EditableText and Component.GrabFocus, never the
//!   pointer. Password text is never read. Full-screen sessions do not
//!   touch AT-SPI at all.
//!
//! Everything OS-specific is behind `cfg(target_os = "linux")`; the rules
//! (IPC parsing, masks, keymaps, the AT-SPI walk, key maps) are pure and
//! tested on any OS.

pub mod atspi;
pub mod ax;
pub mod capture;
pub mod hypr;
pub mod input;
pub mod keymap;
pub mod keysyms;
pub mod monitor;
pub mod pixels;
pub mod proc;
pub mod takeover;
pub mod target;

#[cfg(target_os = "linux")]
pub mod atspi_dbus;
#[cfg(target_os = "linux")]
pub mod toplevel;
#[cfg(target_os = "linux")]
pub mod wl_input;

use freefall_client_core::backend::Backends;
use freefall_client_core::fakes;
use freefall_client_core::privacy::TargetBinding;
use freefall_client_core::protocol::Mode;
use freefall_client_core::runner::{self, Args, FAKE_TARGET, RunHooks};
use freefall_client_core::session::UserMonitor;

use crate::monitor::ChannelMonitor;
use crate::takeover::Takeover;

pub const CLIENT_NAME: &str = "freefall-linux/0.1";

/// Shown before the first frame: what is shared, with whom, and how to stop.
pub fn disclosure(a: &Args) -> String {
    let what = match &a.private {
        Some(name) => format!("only the windows of {name} (Private mode)"),
        None => "your full screen (display 1)".into(),
    };
    format!(
        "Freefall is sharing {what} with the brain at {} until this run ends. \
         Press Ctrl+C here to stop (the Freefall daemon adds Esc twice); moving the pointer takes over.",
        a.brain
    )
}

/// The real backends for one session, with the app instance `private`
/// resolved to, the user-input monitor for the session, and the takeover
/// watcher (keep it alive for the session; it also takes Esc presses).
pub struct Real {
    pub backends: Backends,
    pub target: Option<TargetBinding>,
    pub monitor: Option<ChannelMonitor>,
    pub takeover: Option<Takeover>,
}

/// Acting modes need a way for the user to stop the agent.
pub fn require_monitor(mode: Mode, monitor: Option<ChannelMonitor>) -> Result<ChannelMonitor, String> {
    match monitor {
        Some(m) => Ok(m),
        None if mode.posts_nothing() => Ok(ChannelMonitor::idle()),
        None => Err(format!(
            "{} mode needs a way to stop the agent (the pointer watcher on Hyprland), and none is available",
            mode.as_str()
        )),
    }
}

/// Run against the brain with the real Hyprland backends.
pub fn run_real(a: &Args, output: impl FnMut(String)) -> Result<(), String> {
    let real = hyprland_backends(a.mode, a.private.as_deref())?;
    let _takeover = real.takeover;
    let monitor = require_monitor(a.mode, real.monitor)?;
    let hooks = RunHooks {
        // Unused without --private (full screen binds nothing).
        target: real.target.unwrap_or(FAKE_TARGET),
        user_events: user_monitor(monitor),
    };
    runner::run_with_output(CLIENT_NAME, a, real.backends, hooks, output)
}

/// The core's `UserMonitor`: the session polls it between brain messages and
/// before every command.
pub fn user_monitor(mut monitor: ChannelMonitor) -> UserMonitor {
    Box::new(move || monitor.drain())
}

/// The binary: `--fake` runs the fake backends on any OS; otherwise the real
/// Hyprland backends (Omarchy only).
pub fn main() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let a = match runner::parse_args(&args) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return 2;
        }
    };
    let print = |line: String| println!("{line}");
    let result = if a.fake {
        let backends = fakes::backends(a.private.as_ref().map(|_| FAKE_TARGET)).0;
        runner::run_with_output(CLIENT_NAME, &a, backends, RunHooks::fake(), print)
    } else {
        eprintln!("{}", disclosure(&a));
        run_real(&a, print)
    };
    runner::exit_code(result)
}

/// The Hyprland backends for one session. `private` is an app name (Wayland
/// app id, process name, executable or AT-SPI name) or `pid:N`; None is full
/// screen. Needs a Hyprland session (`HYPRLAND_INSTANCE_SIGNATURE`).
/// Drive mode connects the virtual pointer and keyboard; the other modes
/// post nothing (background acts on AT-SPI elements only).
pub fn hyprland_backends(mode: Mode, private: Option<&str>) -> Result<Real, String> {
    hyprland_backends_with(mode, private, &Options::default())
}

/// Settings for [`hyprland_backends_with`].
#[derive(Clone, Debug, Default)]
pub struct Options {
    /// Kept so callers still build; it changes nothing now. Private frames
    /// hold only the target's own window surfaces (Hyprland's toplevel
    /// export), so no layer surface, Freefall's overlay included, is ever
    /// in them, and nothing needs to be painted black.
    pub shown_layers: Vec<String>,
}

/// [`hyprland_backends`] with [`Options`].
pub fn hyprland_backends_with(mode: Mode, private: Option<&str>, options: &Options) -> Result<Real, String> {
    #[cfg(target_os = "linux")]
    {
        linux::build(mode, private, options)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (mode, private, options);
        Err("the Hyprland backends run on Linux only; use --fake here".into())
    }
}

/// The name the binaries used before Omarchy: the same as [`hyprland_backends`].
pub fn real_backends(mode: Mode, private: Option<&str>) -> Result<Real, String> {
    hyprland_backends(mode, private)
}

/// A window's place for AT-SPI: the target's shown windows.
pub fn places(clients: &[hypr::Client], monitors: &[hypr::Monitor], pid: u32) -> Vec<atspi::Place> {
    clients
        .iter()
        .filter(|c| c.pid() == Some(pid) && c.shown(monitors))
        .map(|c| atspi::Place {
            title: c.title.clone(),
            rect: c.rect(),
        })
        .collect()
}

/// `--private` candidates from the compositor: every window's owner, named
/// by its Wayland app id and its process names.
pub fn window_candidates(
    clients: &[hypr::Client],
    probe: &dyn freefall_client_core::privacy::ProcessProbe,
) -> Vec<target::Candidate> {
    clients
        .iter()
        .filter_map(|c| {
            let binding = capture::owner(c, probe)?;
            let mut names = proc::names(binding.pid);
            if !c.class.is_empty() {
                names.push(c.class.clone());
            }
            Some(target::Candidate { binding, names })
        })
        .collect()
}

#[cfg(target_os = "linux")]
mod linux {
    use super::*;
    use freefall_client_core::backend::{Accessibility, AxAction, Input};
    use freefall_client_core::privacy::{AxNode, ProcessProbe};
    use freefall_client_core::protocol::AxElement;

    use crate::capture::{HyprCapture, Hyprland};
    use crate::proc::ProcProbe;
    use crate::takeover::AgentPointer;
    use crate::target::Candidate;

    fn atspi_candidates(src: &mut atspi_dbus::DbusSource, probe: &ProcProbe) -> Vec<Candidate> {
        src.app_names()
            .into_iter()
            .filter_map(|(pid, name)| {
                let start_time = probe.start_time(pid)?;
                let mut names = crate::proc::names(pid);
                names.push(name);
                Some(Candidate {
                    binding: TargetBinding { pid, start_time },
                    names,
                })
            })
            .collect()
    }

    pub fn build(mode: Mode, private: Option<&str>, options: &Options) -> Result<Real, String> {
        hypr::socket_path(&|k| std::env::var(k).ok())?;
        let probe = ProcProbe;
        // AT-SPI only in Private mode: full screen reads no app's tree, so it
        // neither connects to the accessibility bus nor turns it on.
        let mut atspi = match private {
            Some(_) => Some(
                atspi_dbus::DbusSource::connect()
                    .map_err(|err| format!("Private mode needs the AT-SPI bus (at-spi2-core): {err}"))?,
            ),
            None => None,
        };
        let target = match (private, atspi.as_mut()) {
            (Some(name), Some(a)) => {
                let mut candidates = window_candidates(&hypr::clients()?, &probe);
                candidates.extend(atspi_candidates(a, &probe));
                Some(target::resolve(name, &target::merge(candidates))?)
            }
            _ => None,
        };
        let capture =
            HyprCapture::new(Hyprland, Box::new(ProcProbe), target)?.show_layers(options.shown_layers.clone());
        let (monitor, tx) = ChannelMonitor::new();
        let agent = AgentPointer::default();
        let input: Box<dyn Input> = if mode == Mode::Drive {
            Box::new(wl_input::WlInput::connect(agent.clone())?)
        } else {
            Box::new(input::ElementsOnly)
        };
        let takeover = Takeover::start(tx, agent);
        Ok(Real {
            backends: Backends {
                capture: Box::new(capture),
                ax: ax_backend(atspi),
                input,
                probe: Box::new(ProcProbe),
            },
            target,
            monitor: Some(monitor),
            takeover: Some(takeover),
        })
    }

    fn ax_backend(atspi: Option<atspi_dbus::DbusSource>) -> Box<dyn Accessibility> {
        match atspi {
            Some(src) => Box::new(ax::AtspiAx::new(
                src,
                Box::new(ProcProbe),
                Box::new(|pid| Ok(places(&hypr::clients()?, &hypr::monitors()?, pid))),
            )),
            None => Box::new(NoAccessibility),
        }
    }

    /// Full screen: no target, so no app's tree is ever read.
    struct NoAccessibility;

    impl Accessibility for NoAccessibility {
        fn tree(&mut self, _t: TargetBinding, _r: [f64; 4], _f: [u32; 2]) -> Result<Vec<AxNode>, String> {
            Ok(Vec::new())
        }
        fn act(&mut self, _t: TargetBinding, _e: &AxElement, _a: &AxAction) -> Result<&'static str, String> {
            Err("no_target_app".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use freefall_client_core::protocol::platform_of;

    #[test]
    fn disclosure_platform_and_the_stop_monitor_rule() {
        let full = runner::parse_args(&["--fake".to_string()]).unwrap();
        assert!(disclosure(&full).contains("full screen") && disclosure(&full).contains("Ctrl+C"));
        let private = runner::parse_args(&["--private".to_string(), "foot".to_string()]).unwrap();
        assert!(disclosure(&private).contains("only the windows of foot"));
        assert_eq!(platform_of(CLIENT_NAME), Some("linux"));
        assert!(require_monitor(Mode::DryRun, None).is_ok());
        assert!(require_monitor(Mode::Guide, None).is_ok());
        assert!(
            require_monitor(Mode::Background, None)
                .unwrap_err()
                .contains("stop the agent")
        );
        assert!(require_monitor(Mode::Background, Some(ChannelMonitor::new().0)).is_ok());
        let (m, tx) = ChannelMonitor::new();
        let mut poll = user_monitor(m);
        tx.send(monitor::Signal::Stop).unwrap();
        let events = poll();
        assert_eq!(events.len(), 2, "a stop reaches the session as Esc twice");
        assert!(poll().is_empty());
        #[cfg(not(target_os = "linux"))]
        assert!(real_backends(Mode::DryRun, None).err().unwrap().contains("Linux only"));
    }

    #[test]
    fn candidates_and_places_come_from_hyprland() {
        struct Live;
        impl freefall_client_core::privacy::ProcessProbe for Live {
            fn start_time(&self, pid: u32) -> Option<u64> {
                (pid == 5305).then_some(77)
            }
        }
        let m = hypr::parse_monitors(include_str!("../fixtures/hypr/monitors.json")).unwrap();
        let c = hypr::parse_clients(include_str!("../fixtures/hypr/clients.json")).unwrap();
        let cands = window_candidates(&c, &Live);
        assert_eq!(cands.len(), 1, "only live owners");
        assert!(cands[0].names.contains(&"ff-float".to_string()));
        assert_eq!(
            target::resolve("FF-FLOAT", &cands),
            Ok(TargetBinding {
                pid: 5305,
                start_time: 77
            })
        );
        assert_eq!(
            places(&c, &m, 5305),
            vec![atspi::Place {
                title: "foot".into(),
                rect: [700.0, 300.0, 640.0, 400.0]
            }]
        );
        assert!(places(&c, &m, 1).is_empty());
    }

    #[test]
    fn a_dry_run_without_a_stop_monitor_keeps_running() {
        use freefall_client_core::safety::Decision;
        use freefall_client_core::transport::{Transport, mem_pair};
        use freefall_client_core::{Client, ClientConfig};
        use std::time::Duration;

        for mode in [Mode::DryRun, Mode::Guide] {
            let (client_end, mut brain) = mem_pair();
            let created = r#"{"type":"session.created","id":"e","session":"s_1","ts":1.0,"data":{"session":"s_1","brain":"freefall/0.2"}}"#;
            brain.send_text(created.into()).unwrap();
            let mut cfg = ClientConfig::new(CLIENT_NAME);
            cfg.mode = mode;
            let mut c = Client::new(cfg, client_end, fakes::backends(None).0);
            c.set_user_monitor(user_monitor(require_monitor(mode, None).unwrap()));
            c.start(Duration::from_secs(1)).unwrap();
            for frame in 1..=3 {
                assert_eq!(
                    c.poll_user().unwrap(),
                    Decision::Ignore,
                    "{} poll {frame}",
                    mode.as_str()
                );
                assert!(c.capture_once().unwrap(), "{} frame {frame} sent", mode.as_str());
            }
            assert!(!c.stopped());
        }
    }
}
