//! The words the UI shows. Same wording as the macOS app (CompanionNotice,
//! Step.words), so the behavior and the text agree.

use freefall_client_core::lines::{self, Line};

pub const LIMIT: usize = 40;

pub const RECONNECTED: &str = "Freefall is connected to the brain again. A task that was running when the connection dropped was stopped; ask again to run it.";

/// One line within `LIMIT` characters: whole words, then "…".
pub fn fit(text: &str) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= LIMIT {
        return one;
    }
    let mut out = String::new();
    for word in one.split(' ') {
        let next = if out.is_empty() {
            word.to_string()
        } else {
            format!("{out} {word}")
        };
        if next.chars().count() > LIMIT - 1 {
            break;
        }
        out = next;
    }
    if out.is_empty() {
        out = one.chars().take(LIMIT - 1).collect();
    }
    while out.ends_with([',', ';', ':', '-']) {
        out.pop();
    }
    out + "…"
}

/// At most `n` characters, with "…" when cut.
pub fn short(text: &str, n: usize) -> String {
    if text.chars().count() <= n {
        text.to_string()
    } else {
        text.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}

/// A plain short line and the full reason for an `error` event.
pub fn error(code: &str, message: &str) -> (String, String) {
    let msg = message.trim();
    if !msg.is_empty() && msg.chars().count() <= LIMIT {
        return (msg.to_string(), msg.to_string());
    }
    let lower = msg.to_lowercase();
    let short = match code {
        "timeout" => "Took too long, so I stopped",
        "stuck" => "Stuck on the same step, so I stopped",
        "max_turns" => "Ran out of steps before finishing",
        "unverified" => "Done, but I could not confirm it",
        "instant" => "That command did not run",
        "insert" => "Insert did not run",
        "agent_acting" => "Another agent is acting",
        "acting_lock" => "Cannot create the acting lock",
        "audio" | "audio_busy" | "audio_empty" => "I could not hear that",
        "capture_start" => "Screen capture stopped",
        _ if ["401", "403", "api key", "unauthorized"]
            .iter()
            .any(|k| lower.contains(k)) =>
        {
            "The model refused the key"
        }
        _ if ["429", "quota", "rate limit"].iter().any(|k| lower.contains(k)) => "The model is busy or out of quota",
        _ if ["timed out", "took longer", "timeout"]
            .iter()
            .any(|k| lower.contains(k)) =>
        {
            "The model took too long"
        }
        _ if ["connect", "network", "offline"].iter().any(|k| lower.contains(k)) => "Could not reach the model",
        _ => "That did not work",
    };
    (
        fit(short),
        if msg.is_empty() {
            short.to_string()
        } else {
            msg.to_string()
        },
    )
}

pub fn reconnecting(reason: &str, attempt: usize, total: usize) -> String {
    let why = reason.trim();
    format!(
        "Freefall lost its connection to the brain{}. It is reconnecting by itself (try {attempt} of {total}). Nothing runs until it is back.",
        if why.is_empty() {
            String::new()
        } else {
            format!(" ({why})")
        }
    )
}

pub fn gave_up(reason: &str, tries: usize) -> String {
    let why = reason.trim();
    format!(
        "Freefall could not reach the brain after {tries} tries{}. Check Settings > Brain, or ask again to try once more.",
        if why.is_empty() {
            String::new()
        } else {
            format!(" ({why})")
        }
    )
}

/// Plain words and a glyph name for a command line ("click 712 116" -> "Clicked").
pub fn step(line: &str, via: &str) -> (String, &'static str) {
    let Ok(l) = lines::parse(line) else {
        return (line.to_string(), "step");
    };
    let (text, glyph) = match l {
        Line::Type { text } | Line::TypeElement { text, .. } => (format!("Typed \"{}\"", short(&text, 40)), "type"),
        Line::Click { count: 2, .. } | Line::Double { .. } => ("Double-clicked".into(), "click"),
        Line::Click { .. } => ("Clicked".into(), "click"),
        Line::Press { keys } => (format!("Pressed {}", keys.join("+")), "key"),
        Line::Hold { key } => (format!("Held {key}"), "key"),
        Line::Release { key } => (format!("Released {key}"), "key"),
        Line::Scroll { .. } => ("Scrolled".into(), "scroll"),
        Line::Drag { .. } => ("Dragged".into(), "drag"),
        Line::Move { .. } => ("Moved".into(), "move"),
        Line::Wait { ms } => (format!("Waited {ms} ms"), "wait"),
        Line::PressElement { .. } => ("Pressed".into(), "click"),
        Line::FocusElement { .. } => ("Focused".into(), "click"),
        Line::Open { target } => (format!("Opened {target}"), "open"),
        Line::NoInput { verb } => match verb.as_str() {
            "inspect" => ("Looked closer".into(), "look"),
            "done" => {
                let t = quoted(line);
                (if t.is_empty() { "Done".into() } else { t }, "done")
            }
            "say" => (format!("Said \"{}\"", short(&quoted(line), 60)), "say"),
            _ => (line.to_string(), "step"),
        },
    };
    if via == "dry-run" {
        // Only the first word changes case: "Opened Files" -> "Would have: opened Files".
        let mut c = text.chars();
        let first = c
            .next()
            .map(|f| f.to_lowercase().collect::<String>())
            .unwrap_or_default();
        (format!("Would have: {first}{}", c.as_str()), glyph)
    } else {
        (text, glyph)
    }
}

/// The text after the verb, without its quotes.
fn quoted(line: &str) -> String {
    let rest = line
        .trim()
        .split_once(char::is_whitespace)
        .map(|x| x.1)
        .unwrap_or("")
        .trim();
    let rest = rest.strip_prefix(':').unwrap_or(rest).trim();
    rest.strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .unwrap_or(rest)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_whole_words() {
        assert_eq!(fit("Blocked for safety"), "Blocked for safety");
        assert_eq!(fit("two\nlines   and  spaces"), "two lines and spaces");
        let f = fit("This is a very long line that will not fit in the label at all");
        assert!(f.ends_with('…') && f.chars().count() <= LIMIT);
    }

    #[test]
    fn error_by_code_and_text() {
        let long = "x".repeat(50);
        assert_eq!(error("timeout", &long).0, "Took too long, so I stopped");
        assert_eq!(
            error("model", &format!("HTTP 401 {long}")).0,
            "The model refused the key"
        );
        assert_eq!(error("model", "short one").0, "short one");
    }

    #[test]
    fn step_words() {
        assert_eq!(step("click 10 20", "post").0, "Clicked");
        assert_eq!(step("type \"Jev\"", "post").0, "Typed \"Jev\"");
        assert_eq!(step("press ctrl+l", "post").0, "Pressed ctrl+l");
        assert_eq!(step("open Files", "open").0, "Opened Files");
        assert_eq!(step("say \"Hi there\"", "noop").0, "Said \"Hi there\"");
        assert_eq!(step("done", "noop").0, "Done");
        assert_eq!(step("open Files", "dry-run").0, "Would have: opened Files");
    }
}
