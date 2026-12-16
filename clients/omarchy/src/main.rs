//! freefall-omarchy: the daemon behind the Omarchy shell plugin.
//!
//!   freefall-omarchy daemon [--fake]   run the daemon (systemd user unit)
//!   freefall-omarchy ctl esc|stop|toggle|talk on|talk off|ask TEXT
//!   freefall-omarchy key NAME          store an API key from stdin

mod app;
mod brain;
mod desktop;
mod mic;
mod store;
mod texts;
mod ui;

use std::io::Read;
use std::sync::mpsc::channel;

use freefall_client_core::fakes;
use freefall_client_core::protocol::Mode;
use serde_json::json;

use app::{App, Parts, Platform, Watcher};

/// A new random secret for the brain we start (64 hex digits).
pub fn owner_token() -> Result<String, String> {
    freefall_client_core::owner::nonce()
}

/// The layer of the shell plugin's overlay. Private frames show it, so the
/// target is not hidden under it; it carries only Freefall's own UI.
const OVERLAY_LAYER: &str = "freefall-overlay";

/// Fake screen and input, for tests.
fn open_fake(_mode: Mode, private: Option<&str>) -> Result<Parts, String> {
    if private.is_some() {
        return Err("Private mode needs the Hyprland backends".into());
    }
    let (backends, _handles) = fakes::backends(None);
    Ok(Parts {
        backends,
        target: None,
        display: 1,
        user: None,
        watcher: None,
    })
}

struct HyprWatcher(freefall_linux::takeover::Takeover);

impl Watcher for HyprWatcher {
    fn esc(&self) -> bool {
        self.0.esc()
    }
    fn stop(&self) {
        self.0.stop()
    }
    fn set_active(&self, on: bool) {
        self.0.set_active(on)
    }
}

/// The Hyprland backends: grim, the virtual pointer and keyboard, AT-SPI and
/// the takeover watcher.
fn open_hyprland(mode: Mode, private: Option<&str>) -> Result<Parts, String> {
    let options = freefall_linux::Options {
        shown_layers: vec![OVERLAY_LAYER.into()],
    };
    let real = freefall_linux::hyprland_backends_with(mode, private, &options)?;
    let monitor = freefall_linux::require_monitor(mode, real.monitor)?;
    // Private mode: the display that shows the target's window, else the
    // focused one. Display ids start at 1, in Hyprland's monitor order.
    let display = match real.target {
        Some(target) => {
            let focused = freefall_linux::hypr::monitors().ok().and_then(|m| {
                freefall_linux::capture::ordered(m)
                    .iter()
                    .position(|m| m.focused)
                    .map(|i| i as u32 + 1)
            });
            app::private_display_id(
                target,
                &real.backends.capture.displays(),
                &real.backends.capture.windows(),
                focused,
            )
        }
        None => 1,
    };
    Ok(Parts {
        backends: real.backends,
        target: real.target,
        display,
        user: Some(freefall_linux::user_monitor(monitor)),
        watcher: real.takeover.map(|t| Box::new(HyprWatcher(t)) as Box<dyn Watcher>),
    })
}

fn usage() -> ! {
    eprintln!(
        "usage: freefall-omarchy daemon [--fake]\n       freefall-omarchy ctl esc|stop|toggle|talk on|talk off|ask TEXT\n       freefall-omarchy key NAME   (reads the key from stdin)"
    );
    std::process::exit(2)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("daemon") => {
            let fake = args.iter().any(|a| a == "--fake") || std::env::var_os("FREEFALL_FAKE_BACKENDS").is_some();
            let platform = if fake {
                Platform {
                    name: "fake",
                    open: open_fake,
                }
            } else {
                Platform {
                    name: "hyprland",
                    open: open_hyprland,
                }
            };
            let ui = ui::Ui::default();
            let (tx, rx) = channel();
            if let Err(e) = ui::serve(&ui::socket_path(), ui.clone(), tx) {
                eprintln!("freefall-omarchy: {e}");
                std::process::exit(1);
            }
            eprintln!(
                "freefall-omarchy: listening on {} ({} backends)",
                ui::socket_path().display(),
                platform.name
            );
            App::new(ui, rx, platform).run();
        }
        Some("ctl") => {
            let rest: Vec<&str> = args[1..].iter().map(String::as_str).collect();
            let msg = match rest.as_slice() {
                ["esc"] => json!({"t": "esc"}),
                ["stop"] => json!({"t": "stop"}),
                ["toggle"] => json!({"t": "toggle"}),
                ["talk", "on"] => json!({"t": "talk", "on": true}),
                ["talk", "off"] => json!({"t": "talk", "on": false}),
                ["ask", text @ ..] if !text.is_empty() => json!({"t": "ask", "text": text.join(" ")}),
                _ => usage(),
            };
            if let Err(e) = ui::send_once(&msg) {
                eprintln!("freefall-omarchy: {e}");
                std::process::exit(1);
            }
        }
        Some("key") => {
            let Some(name) = args.get(1) else { usage() };
            let mut value = String::new();
            let _ = std::io::stdin().read_to_string(&mut value);
            if let Err(e) = store::keys::store(name, value.trim()) {
                eprintln!("freefall-omarchy: {e}");
                std::process::exit(1);
            }
        }
        _ => usage(),
    }
}
