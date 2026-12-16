//! Settings (`~/.config/freefall/omarchy.json`), history
//! (`~/.local/state/freefall/history.json`) and API keys (the login keyring
//! through `secret-tool`). Files are written whole, mode 0600.

use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use serde_json::Value;

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("freefall")
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("freefall")
}

pub fn data_dir() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"))
        .join("freefall")
}

/// Write `bytes` to `path` through a temporary file, mode 0600.
pub fn write_private(path: &PathBuf, bytes: &[u8]) -> Result<(), String> {
    let dir = path.parent().ok_or("bad path")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())?;
    f.sync_all().ok();
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
#[derive(Default)]
pub struct Endpoint {
    /// OpenAI-compatible base URL, e.g. https://host/v1. Empty: the Demo model.
    pub url: String,
    pub model: String,
    /// The environment variable the brain reads the key from.
    pub key_env: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub mode: String,
    pub drive_consent: bool,
    pub confirm_risky: bool,
    pub countdown: u32,
    pub show_buddy: bool,
    pub follow_cursor: bool,
    pub drawing_on: bool,
    pub cursor_speed: String,
    pub pointer_tolerance: String,
    pub planner: Endpoint,
    pub decider: Endpoint,
    /// Speech to text: `parakeet:v3` (on this computer), `openai-compatible:<model>`, ...
    pub stt: String,
    pub stt_language: String,
    pub capture_mode: String,
    pub private_app: String,
    pub brain_url: String,
    pub auto_start_brain: bool,
    pub onboarded: bool,
    /// The companies the user agreed to send data to (hosts of the endpoints).
    pub consent: Vec<String>,
    /// Python that runs the brain. Empty: the installed venv, then python3.
    pub brain_python: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            mode: "background".into(),
            drive_consent: false,
            confirm_risky: true,
            countdown: 3,
            show_buddy: true,
            follow_cursor: true,
            drawing_on: true,
            cursor_speed: "normal".into(),
            pointer_tolerance: "standard".into(),
            planner: Endpoint {
                key_env: "OPENAI_COMPATIBLE_API_KEY".into(),
                ..Endpoint::default()
            },
            decider: Endpoint {
                key_env: "DECIDER_COMPATIBLE_API_KEY".into(),
                ..Endpoint::default()
            },
            stt: "parakeet:v3".into(),
            stt_language: String::new(),
            capture_mode: "screen".into(),
            private_app: String::new(),
            brain_url: "ws://127.0.0.1:8765/v1/session".into(),
            auto_start_brain: true,
            onboarded: false,
            consent: Vec::new(),
            brain_python: String::new(),
        }
    }
}

pub const MODES: [&str; 4] = ["dry-run", "background", "drive", "guide"];

impl Settings {
    pub fn path() -> PathBuf {
        config_dir().join("omarchy.json")
    }

    pub fn load() -> Settings {
        std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        write_private(&Self::path(), &bytes)
    }

    /// Merge a partial settings object from the UI. Unknown keys and wrong
    /// types are ignored; values are clamped to what the UI offers.
    pub fn merge(&mut self, set: &Value) -> Result<(), String> {
        let mut cur = serde_json::to_value(&*self).map_err(|e| e.to_string())?;
        let (Some(dst), Some(src)) = (cur.as_object_mut(), set.as_object()) else {
            return Err("settings must be an object".into());
        };
        for (k, v) in src {
            if let Some(old) = dst.get_mut(k) {
                match (old.as_object_mut(), v.as_object()) {
                    (Some(o), Some(n)) => {
                        for (k2, v2) in n {
                            if o.contains_key(k2) {
                                o.insert(k2.clone(), v2.clone());
                            }
                        }
                    }
                    _ => *old = v.clone(),
                }
            }
        }
        let mut next: Settings = serde_json::from_value(cur).map_err(|e| format!("bad settings: {e}"))?;
        if !MODES.contains(&next.mode.as_str()) {
            next.mode = self.mode.clone();
        }
        next.countdown = next.countdown.clamp(1, 10);
        if !["slow", "normal", "fast"].contains(&next.cursor_speed.as_str()) {
            next.cursor_speed = "normal".into();
        }
        if !["sensitive", "standard", "assistive"].contains(&next.pointer_tolerance.as_str()) {
            next.pointer_tolerance = "standard".into();
        }
        if !["screen", "app"].contains(&next.capture_mode.as_str()) {
            next.capture_mode = "screen".into();
        }
        for e in [&next.planner.url, &next.decider.url] {
            if !e.is_empty() && !(e.starts_with("https://") || e.starts_with("http://")) {
                return Err("An endpoint URL must start with https:// or http://".into());
            }
        }
        for k in [&next.planner.key_env, &next.decider.key_env] {
            if !KEY_NAMES.contains(&k.as_str()) {
                return Err(format!("unknown key name {k}"));
            }
        }
        *self = next;
        Ok(())
    }

    /// The mode that runs: Drive without consent is Background, and the Demo
    /// model only plans (Dry-run, or Guide).
    pub fn effective_mode(&self) -> &str {
        match self.mode.as_str() {
            "drive" if !self.drive_consent => "background",
            m if self.is_demo() && m != "guide" => "dry-run",
            m => m,
        }
    }

    pub fn is_demo(&self) -> bool {
        self.planner.url.is_empty() || self.planner.model.is_empty()
    }

    /// The hosts that get the screen, voice and app text.
    pub fn recipients(&self) -> Vec<String> {
        let mut hosts: Vec<String> = [&self.planner, &self.decider]
            .iter()
            .filter(|e| !e.url.is_empty())
            .filter_map(|e| host_of(&e.url))
            .collect();
        if let Some(h) = self
            .stt
            .strip_prefix("openai-compatible:")
            .and(host_of(&self.planner.url))
        {
            hosts.push(h);
        }
        hosts.sort();
        hosts.dedup();
        hosts
    }

    /// Consent covers every current recipient.
    pub fn consented(&self) -> bool {
        self.recipients().iter().all(|h| self.consent.contains(h))
    }

    /// The "sending" line of the command box.
    pub fn sending_text(&self) -> String {
        let hosts = self.recipients();
        let local = hosts.iter().all(|h| h == "127.0.0.1" || h == "localhost");
        if self.is_demo() {
            "Demo model: nothing leaves this computer".into()
        } else if hosts.is_empty() || local {
            "Stays on this computer".into()
        } else if self.capture_mode == "app" {
            format!("{} → {}", self.private_app, hosts.join(", "))
        } else {
            format!("Screen and voice → {}", hosts.join(", "))
        }
    }
}

pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let host = rest.split(['/', '?', '#']).next()?;
    let host = host.rsplit_once('@').map_or(host, |(_, h)| h);
    let host = if host.starts_with('[') {
        host.split(']').next()?.trim_start_matches('[')
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// The key names the UI may store. The brain reads them as environment variables.
pub const KEY_NAMES: [&str; 3] = [
    "OPENAI_COMPATIBLE_API_KEY",
    "DECIDER_COMPATIBLE_API_KEY",
    "OPENAI_API_KEY",
];

/// API keys in the login keyring (gnome-keyring on Omarchy).
pub mod keys {
    use super::*;

    const SERVICE: &str = "freefall";

    pub fn store(name: &str, value: &str) -> Result<(), String> {
        if !KEY_NAMES.contains(&name) {
            return Err(format!("unknown key name {name}"));
        }
        if value.is_empty() {
            let ok = Command::new("secret-tool")
                .args(["clear", "service", SERVICE, "account", name])
                .status()
                .map_err(|e| format!("secret-tool: {e}"))?;
            return if ok.success() {
                Ok(())
            } else {
                Err("Could not delete the key".into())
            };
        }
        if value.contains('\n') || value.len() > 4096 {
            return Err("That does not look like an API key".into());
        }
        let mut child = Command::new("secret-tool")
            .args([
                "store",
                &format!("--label=Freefall {name}"),
                "service",
                SERVICE,
                "account",
                name,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("secret-tool: {e}"))?;
        child
            .stdin
            .take()
            .ok_or("no stdin")?
            .write_all(value.as_bytes())
            .map_err(|e| e.to_string())?;
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err("Could not save to the keyring. Is it unlocked?".into())
        }
    }

    pub fn lookup(name: &str) -> Option<String> {
        let out = Command::new("secret-tool")
            .args(["lookup", "service", SERVICE, "account", name])
            .stderr(Stdio::null())
            .output()
            .ok()?;
        let v = String::from_utf8(out.stdout).ok()?.trim().to_string();
        (out.status.success() && !v.is_empty()).then_some(v)
    }

    /// The names that have a stored key (never the values).
    pub fn names() -> Vec<String> {
        KEY_NAMES
            .iter()
            .filter(|n| lookup(n).is_some())
            .map(|n| n.to_string())
            .collect()
    }
}

/// Finished tasks, newest first.
pub struct History {
    pub items: Vec<Value>,
}

impl History {
    const KEEP: usize = 200;

    fn path() -> PathBuf {
        state_dir().join("history.json")
    }

    pub fn load() -> History {
        let items = std::fs::read(Self::path())
            .ok()
            .and_then(|b| serde_json::from_slice::<Vec<Value>>(&b).ok())
            .unwrap_or_default();
        History { items }
    }

    pub fn push(&mut self, item: Value) {
        self.items.insert(0, item);
        self.items.truncate(Self::KEEP);
        let _ = self.save();
    }

    pub fn clear(&mut self) {
        self.items.clear();
        let _ = self.save();
    }

    fn save(&self) -> Result<(), String> {
        let bytes = serde_json::to_vec(&self.items).map_err(|e| e.to_string())?;
        write_private(&Self::path(), &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn merge_keeps_types_and_limits() {
        let mut s = Settings::default();
        s.merge(&json!({"countdown": 40, "mode": "nope", "planner": {"url": "https://ai.example/v1", "model": "m"}, "bogus": 1}))
            .unwrap();
        assert_eq!(s.countdown, 10);
        assert_eq!(s.mode, "background");
        assert_eq!(s.planner.url, "https://ai.example/v1");
        assert_eq!(s.planner.key_env, "OPENAI_COMPATIBLE_API_KEY");
        assert!(s.merge(&json!({"planner": {"url": "ftp://x"}})).is_err());
        assert!(s.merge(&json!({"decider": {"keyEnv": "HOME"}})).is_err());
    }

    #[test]
    fn effective_mode_and_recipients() {
        let mut s = Settings::default();
        assert!(s.is_demo());
        assert_eq!(s.effective_mode(), "dry-run");
        s.planner.url = "https://ai.example.org:8443/v1".into();
        s.planner.model = "big".into();
        s.decider.url = "http://127.0.0.1:9000/v1".into();
        s.mode = "drive".into();
        assert_eq!(s.effective_mode(), "background");
        s.drive_consent = true;
        assert_eq!(s.effective_mode(), "drive");
        assert_eq!(s.recipients(), vec!["127.0.0.1", "ai.example.org"]);
        assert!(!s.consented());
        s.consent = s.recipients();
        assert!(s.consented());
        assert_eq!(s.sending_text(), "Screen and voice → 127.0.0.1, ai.example.org");
    }

    #[test]
    fn host_parsing() {
        assert_eq!(
            host_of("https://u:p@Host.Example:1/v1").as_deref(),
            Some("host.example")
        );
        assert_eq!(host_of("http://[::1]:8000/v1").as_deref(), Some("::1"));
        assert_eq!(host_of("nonsense"), None);
    }
}
