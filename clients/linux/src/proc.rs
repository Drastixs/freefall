//! Process identity on Linux: a pid plus its start time from /proc, so a
//! reused pid never passes as the bound target.

use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use freefall_client_core::privacy::ProcessProbe;

/// How long an external command on the session thread may take (`grim`,
/// `xkbcli`). A command that is still running then is killed.
pub const COMMAND_DEADLINE: Duration = Duration::from_secs(3);

/// Run `cmd` (stdin closed, stdout and stderr read) and wait at most
/// `deadline`. A command that is still running then is killed and the
/// result is an error, so a stuck tool can not stop the session.
pub fn output_within(cmd: &mut Command, deadline: Duration) -> Result<Output, String> {
    let name = cmd.get_program().to_string_lossy().into_owned();
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    let reader = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_end(&mut buf);
            }
            buf
        })
    };
    let out = reader(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = reader(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let end = Instant::now() + deadline;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                // The readers end when the pipes close; a grandchild that
                // keeps a pipe open must not block us, so they are not joined.
                return Err(format!(
                    "{name}: no answer within {} ms; it was stopped",
                    deadline.as_millis()
                ));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name}: {e}"));
            }
        }
    };
    Ok(Output {
        status,
        stdout: out.join().unwrap_or_default(),
        stderr: err.join().unwrap_or_default(),
    })
}

/// Field 22 (starttime, clock ticks since boot) of /proc/<pid>/stat. The
/// command name (field 2) is in parentheses and may hold spaces or ')', so
/// parse after the last ')'.
pub fn start_time_from_stat(stat: &str) -> Option<u64> {
    let rest = &stat[stat.rfind(')')? + 1..];
    // rest starts at field 3 (state); starttime is field 22, so index 19 here.
    rest.split_whitespace().nth(19)?.parse().ok()
}

/// Reads /proc on Linux; on other systems it knows no process.
pub struct ProcProbe;

impl ProcessProbe for ProcProbe {
    fn start_time(&self, pid: u32) -> Option<u64> {
        if cfg!(target_os = "linux") {
            std::fs::read_to_string(format!("/proc/{pid}/stat"))
                .ok()
                .as_deref()
                .and_then(start_time_from_stat)
        } else {
            None
        }
    }
}

/// The names a process answers to for `--private`: /proc/PID/comm and the
/// file name of /proc/PID/exe. Empty off Linux.
pub fn names(pid: u32) -> Vec<String> {
    let mut out = Vec::new();
    if !cfg!(target_os = "linux") {
        return out;
    }
    if let Ok(comm) = std::fs::read_to_string(format!("/proc/{pid}/comm")) {
        out.push(comm.trim().to_string());
    }
    if let Ok(exe) = std::fs::read_link(format!("/proc/{pid}/exe"))
        && let Some(name) = exe_name(&exe.to_string_lossy())
        && !out.contains(&name)
    {
        out.push(name);
    }
    out.retain(|n| !n.is_empty());
    out
}

/// File name of an executable path; drops the " (deleted)" suffix /proc adds.
pub fn exe_name(path: &str) -> Option<String> {
    let path = path.strip_suffix(" (deleted)").unwrap_or(path);
    path.rsplit('/').next().filter(|n| !n.is_empty()).map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_command_that_hangs_is_stopped_at_the_deadline() {
        let start = Instant::now();
        let err = output_within(Command::new("sleep").arg("30"), Duration::from_millis(200)).unwrap_err();
        assert!(err.contains("no answer within 200 ms"), "{err}");
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
        let ok = output_within(
            Command::new("sh").args(["-c", "printf abc; printf e >&2"]),
            COMMAND_DEADLINE,
        )
        .unwrap();
        assert!(ok.status.success());
        assert_eq!((ok.stdout.as_slice(), ok.stderr.as_slice()), (&b"abc"[..], &b"e"[..]));
        // Much output (a grim frame is megabytes) must not block on a full pipe.
        let big = output_within(
            Command::new("head").args(["-c", "5000000", "/dev/zero"]),
            COMMAND_DEADLINE,
        )
        .unwrap();
        assert_eq!(big.stdout.len(), 5_000_000);
        assert!(output_within(&mut Command::new("/nonexistent/ff-tool"), COMMAND_DEADLINE).is_err());
    }

    #[test]
    fn exe_names() {
        assert_eq!(exe_name("/usr/bin/gedit"), Some("gedit".into()));
        assert_eq!(exe_name("/opt/app/bin/app (deleted)"), Some("app".into()));
        assert_eq!(exe_name("/"), None);
    }

    #[test]
    fn parses_start_time_even_with_odd_command_names() {
        let stat = "4242 (my app) (x)) S 1 4242 4242 0 -1 4194560 1000 0 0 0 12 3 0 0 20 0 4 0 987654 123456789 2000";
        assert_eq!(start_time_from_stat(stat), Some(987654));
        assert_eq!(start_time_from_stat("garbage"), None);
        assert_eq!(start_time_from_stat("1 (x) S 1 2"), None);
    }
}
