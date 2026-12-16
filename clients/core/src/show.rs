//! Lines that only show something on the overlay: `point` and the drawing
//! lines (`box`, `circle`, `arrow`, `label`, `clear`, ... see the brain's
//! `draw.py`). They post no input, so they run in every mode, Guide too.
//!
//! The brain sends drawing lines only to clients with the `draw` capability,
//! in its canonical form (`draw.format_line`):
//!
//! ```text
//! box X Y W H ["label"] [@id] [color=C] [width=N] [keep]
//! circle X Y R ["label"]          arrow X1 Y1 X2 Y2 ["label"] [straight]
//! step K X Y ["label"]            label X Y "text"     card X Y "text"
//! stroke X1 Y1 X2 Y2 ...          pen X Y DX DY ...    marker X Y DX DY ...
//! erase @id | erase X Y W H       answer "markdown"    clear
//! point X Y ["label"]             point #N ["label"]   (and `box #N`, ...)
//! ```
//!
//! Coordinates are frame pixels. [`Show::geometry`] maps them to global
//! points with the frame's [`Mapping`].

use serde_json::{Value, json};

use crate::plan::Mapping;

pub const SHAPES: [&str; 15] = [
    "box",
    "highlight",
    "circle",
    "ellipse",
    "line",
    "arrow",
    "stroke",
    "step",
    "label",
    "card",
    "text",
    "pen",
    "marker",
    "erase",
    "answer",
];

/// A parsed show line, still in frame pixels.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Show {
    /// `point`, `clear` or a shape from [`SHAPES`] (aliases resolved).
    pub verb: String,
    /// `#N`: draw on that element's frame.
    pub element: Option<u32>,
    /// The step number of `step K ...`.
    pub step: Option<i64>,
    pub nums: Vec<i64>,
    /// The label or text.
    pub text: Option<String>,
    pub id: Option<String>,
    pub color: Option<String>,
    pub width: Option<f64>,
    pub keep: bool,
    pub straight: bool,
}

fn alias(verb: &str) -> &str {
    match verb {
        "rect" | "rectangle" => "box",
        "oval" => "ellipse",
        "polyline" => "stroke",
        "highlighter" => "marker",
        "badge" => "step",
        v => v,
    }
}

/// True when the line's verb is `point`, `clear`, a shape, or `ink ...`.
pub fn is_show(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    first == "ink" || first == "point" || first == "clear" || SHAPES.contains(&alias(&first))
}

/// Split into words, keeping a quoted string (with its escapes) as one word.
fn words(s: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() || c == ',' {
            chars.next();
            continue;
        }
        if c == '"' || c == '\'' {
            let quote = c;
            chars.next();
            let mut text = String::from("\u{1}"); // marks a quoted word
            let mut closed = false;
            while let Some(c) = chars.next() {
                match c {
                    '\\' => match chars.next() {
                        Some('n') => text.push('\n'),
                        Some('t') => text.push('\t'),
                        Some(c) => text.push(c),
                        None => {}
                    },
                    c if c == quote => {
                        closed = true;
                        break;
                    }
                    c => text.push(c),
                }
            }
            if !closed {
                return Err("unterminated string".into());
            }
            out.push(text);
            continue;
        }
        let mut word = String::new();
        while let Some(&c) = chars.peek() {
            if c.is_whitespace() || c == ',' {
                break;
            }
            word.push(c);
            chars.next();
        }
        out.push(word);
    }
    Ok(out)
}

fn number(w: &str) -> Option<i64> {
    let v: f64 = w.parse().ok()?;
    (v.is_finite() && v.abs() < 1e7).then(|| v.round() as i64)
}

/// Parse a show line. Err is the `bad_command` reason.
pub fn parse(line: &str) -> Result<Show, String> {
    let mut ws = words(line.trim())?;
    if ws.first().is_some_and(|w| w.eq_ignore_ascii_case("ink")) {
        ws.remove(0);
    }
    let verb = ws.first().ok_or("empty line")?.to_ascii_lowercase();
    let verb = alias(&verb).to_string();
    if verb != "point" && verb != "clear" && !SHAPES.contains(&verb.as_str()) {
        return Err(format!("unknown verb {verb}"));
    }
    let mut s = Show {
        verb,
        ..Show::default()
    };
    for (i, w) in ws.into_iter().enumerate().skip(1) {
        if let Some(text) = w.strip_prefix('\u{1}') {
            s.text = Some(text.to_string());
        } else if let Some(id) = w.strip_prefix('@').or_else(|| w.strip_prefix("id=")) {
            s.id = Some(id.to_string());
        } else if let Some(n) = w.strip_prefix('#').and_then(|n| n.parse::<u32>().ok()) {
            s.element = Some(n);
        } else if let Some(c) = w.strip_prefix("color=") {
            s.color = Some(c.to_string());
        } else if let Some(v) = w.strip_prefix("width=") {
            s.width = v.parse().ok();
        } else if w.starts_with("icon=") || w.starts_with("speed=") {
            // Accepted and ignored: no SF Symbols here, ink draws at one pace.
        } else if w == "keep" {
            s.keep = true;
        } else if w == "straight" {
            s.straight = true;
        } else if let Some(n) = number(&w) {
            if s.verb == "step" && i == 1 {
                s.step = Some(n);
            } else {
                s.nums.push(n);
            }
        } else if w.chars().all(|c| c.is_ascii_alphabetic()) && s.color.is_none() && w.len() <= 7 {
            s.color = Some(w.to_ascii_lowercase()); // a bare colour name
        } else if s.verb == "point" && s.text.is_none() {
            s.text = Some(w); // `point Apply`: an unquoted label
        } else {
            return Err(format!("bad {} argument {w}", s.verb));
        }
    }
    let need = match s.verb.as_str() {
        _ if s.element.is_some() => 0,
        "box" | "highlight" | "ellipse" => 4,
        "circle" => 3,
        "line" | "arrow" => 4,
        "stroke" => 4,
        "pen" | "marker" => 4,
        "step" | "label" | "card" | "text" | "point" => 2,
        "erase" if s.id.is_some() => 0,
        "erase" => 4,
        _ => 0,
    };
    if s.nums.len() < need {
        return Err(format!("{} needs {need} numbers", s.verb));
    }
    if matches!(s.verb.as_str(), "stroke" | "pen" | "marker") && s.nums.len() % 2 == 1 {
        return Err(format!("{} needs pairs of numbers", s.verb));
    }
    if matches!(s.verb.as_str(), "label" | "card" | "text" | "answer") && s.text.is_none() {
        return Err(format!("{} needs text", s.verb));
    }
    Ok(s)
}

impl Show {
    /// The drawing as the UI gets it, in global points. `element` is the
    /// element's rect in frame pixels `[x, y, w, h]`, for `#N` lines.
    pub fn geometry(&self, m: &Mapping, element: Option<[f64; 4]>) -> Result<Value, String> {
        let sx = m.region[2] / m.frame[0] as f64;
        let sy = m.region[3] / m.frame[1] as f64;
        let inside = |x: f64, y: f64| x >= 0.0 && y >= 0.0 && x <= m.frame[0] as f64 && y <= m.frame[1] as f64;
        let pt = |x: f64, y: f64| -> Result<[f64; 2], String> {
            if !inside(x, y) {
                return Err("bad_command: point outside the frame".into());
            }
            Ok([m.region[0] + x * sx, m.region[1] + y * sy])
        };
        let rect = |x: f64, y: f64, w: f64, h: f64| -> Result<[f64; 4], String> {
            let [gx, gy] = pt(x, y)?;
            if w < 0.0 || h < 0.0 || !inside(x + w, y + h) {
                return Err("bad_command: box outside the frame".into());
            }
            Ok([gx, gy, w * sx, h * sy])
        };
        let n: Vec<f64> = self.nums.iter().map(|&v| v as f64).collect();
        let mut out = json!({ "shape": self.verb });
        let o = out.as_object_mut().expect("object");
        if let Some([x, y, w, h]) = element {
            let r = rect(x, y, w, h)?;
            o.insert("rect".into(), json!(r));
            o.insert("x".into(), json!(r[0] + r[2] / 2.0));
            o.insert("y".into(), json!(r[1] + r[3] / 2.0));
        } else {
            match self.verb.as_str() {
                "box" | "highlight" | "ellipse" | "erase" if n.len() >= 4 => {
                    o.insert("rect".into(), json!(rect(n[0], n[1], n[2], n[3])?));
                }
                "circle" => {
                    let c = pt(n[0], n[1])?;
                    o.insert("x".into(), json!(c[0]));
                    o.insert("y".into(), json!(c[1]));
                    o.insert("r".into(), json!(n[2] * (sx + sy) / 2.0));
                }
                "line" | "arrow" | "stroke" => {
                    let pts: Result<Vec<[f64; 2]>, String> = n.chunks(2).map(|p| pt(p[0], p[1])).collect();
                    o.insert("pts".into(), json!(pts?));
                }
                "pen" | "marker" => {
                    let (mut x, mut y) = (n[0], n[1]);
                    let mut pts = vec![pt(x, y)?];
                    for d in n[2..].chunks(2) {
                        x += d[0];
                        y += d[1];
                        pts.push(pt(x, y)?);
                    }
                    o.insert("pts".into(), json!(pts));
                }
                "step" | "label" | "card" | "text" | "point" | "answer" if n.len() >= 2 => {
                    let c = pt(n[0], n[1])?;
                    o.insert("x".into(), json!(c[0]));
                    o.insert("y".into(), json!(c[1]));
                }
                _ => {}
            }
        }
        if let Some(t) = &self.text {
            o.insert("text".into(), json!(t));
        }
        if let Some(k) = self.step {
            o.insert("k".into(), json!(k));
        }
        if let Some(id) = &self.id {
            o.insert("id".into(), json!(id));
        }
        if let Some(c) = &self.color {
            o.insert("color".into(), json!(c));
        }
        if let Some(w) = self.width {
            o.insert("width".into(), json!(w.clamp(1.0, 24.0)));
        }
        if self.keep {
            o.insert("keep".into(), json!(true));
        }
        if self.straight {
            o.insert("straight".into(), json!(true));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const M: Mapping = Mapping {
        region: [100.0, 50.0, 1000.0, 500.0],
        frame: [2000, 1000],
    };

    #[test]
    fn recognizes_show_lines() {
        for l in ["point 1 2", "box 1 2 3 4", "ink circle 1 2 3", "clear", "rect 1 2 3 4"] {
            assert!(is_show(l), "{l}");
        }
        for l in ["click 1 2", "type \"box\"", "press enter"] {
            assert!(!is_show(l), "{l}");
        }
    }

    #[test]
    fn parses_the_canonical_forms() {
        let s = parse(r#"box 10 20 30 40 "Save button" @b1 color=red width=4 keep"#).unwrap();
        assert_eq!(s.verb, "box");
        assert_eq!(s.nums, vec![10, 20, 30, 40]);
        assert_eq!(s.text.as_deref(), Some("Save button"));
        assert_eq!(s.id.as_deref(), Some("b1"));
        assert_eq!(s.color.as_deref(), Some("red"));
        assert!(s.keep);
        let s = parse(r#"step 3 #12 "Then here""#).unwrap();
        assert_eq!((s.step, s.element), (Some(3), Some(12)));
        let s = parse(r#"point #4 "Apply""#).unwrap();
        assert_eq!(s.element, Some(4));
        let s = parse(r#"answer "**Hi**\nthere""#).unwrap();
        assert_eq!(s.text.as_deref(), Some("**Hi**\nthere"));
        assert_eq!(parse("ink rect 1 2 3 4").unwrap().verb, "box");
        assert_eq!(parse("erase @b1").unwrap().id.as_deref(), Some("b1"));
    }

    #[test]
    fn refuses_bad_lines() {
        assert!(parse("box 1 2 3").is_err());
        assert!(parse("label 1 2").is_err());
        assert!(parse("pen 1 2 3").is_err());
        assert!(parse(r#"label 1 2 "open"#).is_err());
        assert!(parse("click 1 2").is_err());
    }

    #[test]
    fn maps_to_global_points() {
        let g = parse("box 200 100 400 200").unwrap().geometry(&M, None).unwrap();
        assert_eq!(g["rect"], json!([200.0, 100.0, 200.0, 100.0]));
        let g = parse("circle 1000 500 100").unwrap().geometry(&M, None).unwrap();
        assert_eq!(
            (g["x"].as_f64(), g["y"].as_f64(), g["r"].as_f64()),
            (Some(600.0), Some(300.0), Some(50.0))
        );
        let g = parse("pen 0 0 100 0 0 100").unwrap().geometry(&M, None).unwrap();
        assert_eq!(g["pts"], json!([[100.0, 50.0], [150.0, 50.0], [150.0, 100.0]]));
        let g = parse("point #3 \"Here\"")
            .unwrap()
            .geometry(&M, Some([0.0, 0.0, 200.0, 100.0]))
            .unwrap();
        assert_eq!((g["x"].as_f64(), g["y"].as_f64()), (Some(150.0), Some(75.0)));
        assert!(parse("box 1900 900 400 400").unwrap().geometry(&M, None).is_err());
    }
}
