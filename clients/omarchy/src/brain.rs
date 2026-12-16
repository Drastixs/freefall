//! The brain this daemon starts: `python -m freefall.cli serve` on a free
//! loopback port, with an owner token, the planner and decision endpoints and
//! the keys from the keyring as environment variables. The brain exits when
//! its stdin closes (FREEFALL_EXIT_WITH_APP), so it never outlives us.

use std::fs::OpenOptions;
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::time::{Duration, Instant};

use crate::store::{self, Settings, keys};

pub struct Brain {
    child: Child,
    _stdin: Option<ChildStdin>,
    pub port: u16,
    pub token: String,
    /// What it was started with; a change means a restart.
    pub fingerprint: String,
}

impl Brain {
    pub fn url(&self) -> String {
        format!("ws://127.0.0.1:{}/v1/session", self.port)
    }

    pub fn alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    /// Why it exited, from the end of its log.
    pub fn exit_reason(&mut self) -> String {
        let code = self.child.try_wait().ok().flatten();
        let tail = std::fs::read_to_string(log_path())
            .ok()
            .and_then(|t| t.lines().rev().find(|l| !l.trim().is_empty()).map(str::to_string))
            .unwrap_or_default();
        format!(
            "The brain stopped ({}): {tail}",
            code.map_or("?".into(), |c| c.to_string())
        )
    }
}

impl Drop for Brain {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn log_path() -> PathBuf {
    store::state_dir().join("brain.log")
}

/// The Python that has the brain installed.
pub fn python(s: &Settings) -> PathBuf {
    if !s.brain_python.is_empty() {
        return PathBuf::from(&s.brain_python);
    }
    let venv = store::data_dir().join("venv/bin/python");
    if venv.exists() { venv } else { PathBuf::from("python3") }
}

/// The planner and decider specs and their environment.
pub fn specs(s: &Settings) -> (String, String) {
    if s.is_demo() {
        return ("fake:demo".into(), "local".into());
    }
    let planner = format!("openai-compatible:{}", s.planner.model);
    let decider = if s.decider.url.is_empty() || s.decider.model.is_empty() {
        "local".to_string()
    } else {
        format!("structured:decider-compatible:{}", s.decider.model)
    };
    (planner, decider)
}

/// What the running brain was started with. A changed key restarts the
/// brain from the key message itself, so no key is read here.
pub fn fingerprint(s: &Settings) -> String {
    let (p, d) = specs(s);
    format!(
        "{p}|{d}|{}|{}|{}|{}|{}",
        s.planner.url,
        s.decider.url,
        s.stt,
        s.stt_language,
        python(s).display()
    )
}

fn free_port() -> Result<u16, String> {
    let l = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    Ok(l.local_addr().map_err(|e| e.to_string())?.port())
}

pub fn start(s: &Settings) -> Result<Brain, String> {
    let port = free_port()?;
    let token = crate::owner_token()?;
    let (planner, decider) = specs(s);
    let py = python(s);
    let mut cmd = Command::new(&py);
    cmd.args(["-u", "-m", "freefall.cli", "serve", "--host", "127.0.0.1", "--port"])
        .arg(port.to_string())
        .args(["--provider", &planner, "--decider", &decider]);
    if !s.is_demo() && !s.stt.is_empty() {
        cmd.args(["--stt", &s.stt]);
        if !s.stt_language.is_empty() {
            cmd.args(["--stt-language", &s.stt_language]);
        }
    } else {
        cmd.args(["--stt", "fake:show me a dry run"]);
    }
    // Opt-in local timing log per session, for debugging.
    if let Some(dir) = std::env::var_os("FREEFALL_RUNS_DIR") {
        cmd.arg("--runs-dir").arg(dir);
    }
    cmd.env("FREEFALL_OWNER_TOKEN", &token)
        .env("FREEFALL_EXIT_WITH_APP", "1")
        .env("FREEFALL_MODELS_DIR", store::data_dir().join("models"))
        .env("PYTHONUNBUFFERED", "1")
        .env_remove("FREEFALL_PROVIDER")
        .env_remove("FREEFALL_DECIDER");
    if !s.planner.url.is_empty() {
        cmd.env("FREEFALL_OPENAI_COMPATIBLE_BASE_URL", &s.planner.url);
    }
    if !s.decider.url.is_empty() {
        cmd.env("FREEFALL_DECIDER_COMPATIBLE_BASE_URL", &s.decider.url);
    }
    // Keys: the brain reads OPENAI_COMPATIBLE_API_KEY and
    // DECIDER_COMPATIBLE_API_KEY; the user may keep one key for both.
    let planner_key = keys::lookup(&s.planner.key_env);
    let decider_key = keys::lookup(&s.decider.key_env).or_else(|| planner_key.clone());
    if let Some(k) = &planner_key {
        cmd.env("OPENAI_COMPATIBLE_API_KEY", k);
    }
    if let Some(k) = &decider_key {
        cmd.env("DECIDER_COMPATIBLE_API_KEY", k);
    }
    if let Some(k) = keys::lookup("OPENAI_API_KEY") {
        cmd.env("OPENAI_API_KEY", k);
    }
    if s.stt.starts_with("openai-compatible:") && !s.planner.url.is_empty() {
        // Speech to text on the planner's server.
        cmd.env("FREEFALL_OPENAI_COMPATIBLE_BASE_URL", &s.planner.url);
    }
    let log_file = log_path();
    std::fs::create_dir_all(store::state_dir()).map_err(|e| e.to_string())?;
    // Keep one old log; the log can hold task text, so only the user reads it.
    if std::fs::metadata(&log_file).is_ok_and(|m| m.len() > 5 << 20) {
        let _ = std::fs::rename(&log_file, log_file.with_extension("log.1"));
    }
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&log_file)
        .map_err(|e| format!("cannot open {}: {e}", log_file.display()))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    cmd.stdin(Stdio::piped()).stdout(log).stderr(err);
    let mut child = cmd.spawn().map_err(|e| {
        format!(
            "Freefall's brain is not installed ({}: {e}). Run the installer again.",
            py.display()
        )
    })?;
    let stdin = child.stdin.take();
    let mut brain = Brain {
        child,
        _stdin: stdin,
        port,
        token,
        fingerprint: fingerprint(s),
    };
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        if !brain.alive() {
            return Err(brain.exit_reason());
        }
        if TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(200)).is_ok() {
            return Ok(brain);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    Err("The brain did not start in 25 s. See ~/.local/state/freefall/brain.log".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_and_real_specs() {
        let mut s = Settings::default();
        assert_eq!(specs(&s), ("fake:demo".into(), "local".into()));
        s.planner.url = "https://ai.example/v1".into();
        s.planner.model = "big".into();
        assert_eq!(specs(&s), ("openai-compatible:big".into(), "local".into()));
        s.decider.url = "https://other.example/v1".into();
        s.decider.model = "small".into();
        assert_eq!(specs(&s).1, "structured:decider-compatible:small");
    }
}
