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

use app::{App, Platform, UserSource};

/// A new random secret for the brain we start (64 hex digits).
pub fn owner_token() -> Result<String, String> {
    freefall_client_core::owner::nonce()
}

type Opened = (
    freefall_client_core::backend::Backends,
    Option<freefall_client_core::privacy::TargetBinding>,
    Option<UserSource>,
);

/// Fake screen and input: for tests, and for the UI work before the
/// Hyprland backends are in.
fn open_fake(_mode: Mode, private: Option<&str>) -> Result<Opened, String> {
    if private.is_some() {
        return Err("Private mode needs the Hyprland backends".into());
    }
    let (b, _handles) = fakes::backends(None);
    Ok((b, None, None))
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
            // The Hyprland backends come in a later change; until then the
            // daemon runs with the fake screen and input.
            let _ = fake;
            let platform = Platform {
                name: "fake",
                open: open_fake,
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
