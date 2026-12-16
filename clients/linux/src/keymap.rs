//! The XKB keymap the virtual keyboard uploads.
//!
//! Hyprland reads a virtual keyboard's keycodes through the user's own
//! layout when it matches its binds, whatever keymap the keyboard uploads.
//! A keymap that gives keysyms arbitrary keycodes (as `wtype` does) makes
//! Hyprland see other keys: on Omarchy, `l` became XF86PowerOff (the power
//! menu) and `Ω` XF86Calculator. So the keymap here is the user's layout,
//! compiled by `xkbcli compile-keymap` (libxkbcommon), and every keysym that
//! layout has is typed with its own keycode (with Shift for the second
//! level): the app and Hyprland see the same key a person would press.
//!
//! Characters the layout does not have go on keycodes the layout leaves
//! without symbols (one level each); when there are more than free codes,
//! the oldest ones are given up and the map is uploaded again.
//!
//! Pure, so it is tested on any OS (`fixtures/xkb/us.xkb`).

use std::collections::HashMap;

/// wl_keyboard modifier bits in the "complete" XKB compatibility map.
pub const SHIFT: u32 = 1;
pub const CONTROL: u32 = 4;
pub const MOD1: u32 = 8; // Alt
pub const MOD4: u32 = 64; // Super

/// Modifier keysyms with their modifier bit.
pub const MODIFIER_BITS: [(u32, u32); 8] = [
    (0xffe1, SHIFT),
    (0xffe2, SHIFT),
    (0xffe3, CONTROL),
    (0xffe4, CONTROL),
    (0xffe9, MOD1),
    (0xffea, MOD1),
    (0xffeb, MOD4),
    (0xffec, MOD4),
];

pub const SHIFT_L: u32 = 0xffe1;

/// XWayland apps see keycodes up to 255 only.
pub const MAX_XKB_CODE: u32 = 255;

pub fn modifier_bit(keysym: u32) -> u32 {
    MODIFIER_BITS.iter().find(|(k, _)| *k == keysym).map_or(0, |(_, b)| *b)
}

const PUNCTUATION: &[(&str, char)] = &[
    ("space", ' '),
    ("exclam", '!'),
    ("quotedbl", '"'),
    ("numbersign", '#'),
    ("dollar", '$'),
    ("percent", '%'),
    ("ampersand", '&'),
    ("apostrophe", '\''),
    ("parenleft", '('),
    ("parenright", ')'),
    ("asterisk", '*'),
    ("plus", '+'),
    ("comma", ','),
    ("minus", '-'),
    ("period", '.'),
    ("slash", '/'),
    ("colon", ':'),
    ("semicolon", ';'),
    ("less", '<'),
    ("equal", '='),
    ("greater", '>'),
    ("question", '?'),
    ("at", '@'),
    ("bracketleft", '['),
    ("backslash", '\\'),
    ("bracketright", ']'),
    ("asciicircum", '^'),
    ("underscore", '_'),
    ("grave", '`'),
    ("braceleft", '{'),
    ("bar", '|'),
    ("braceright", '}'),
    ("asciitilde", '~'),
];

const NAMED: &[(&str, u32)] = &[
    ("BackSpace", 0xff08),
    ("Tab", 0xff09),
    ("Return", 0xff0d),
    ("Escape", 0xff1b),
    ("Delete", 0xffff),
    ("Home", 0xff50),
    ("Left", 0xff51),
    ("Up", 0xff52),
    ("Right", 0xff53),
    ("Down", 0xff54),
    ("Prior", 0xff55),
    ("Next", 0xff56),
    ("End", 0xff57),
    ("Insert", 0xff63),
    ("Help", 0xff6a),
    ("Caps_Lock", 0xffe5),
    ("Shift_L", 0xffe1),
    ("Shift_R", 0xffe2),
    ("Control_L", 0xffe3),
    ("Control_R", 0xffe4),
    ("Alt_L", 0xffe9),
    ("Alt_R", 0xffea),
    ("Super_L", 0xffeb),
    ("Super_R", 0xffec),
    ("XF86AudioLowerVolume", 0x1008ff11),
    ("XF86AudioMute", 0x1008ff12),
    ("XF86AudioRaiseVolume", 0x1008ff13),
];

/// A keysym name from a compiled keymap to its value, for the names the
/// client types: ASCII, the named keys, F1 to F12, `Uxxxx` and hex. Other
/// names are unknown here (their characters use a free keycode instead).
pub fn keysym_value(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_ascii_alphanumeric()
    {
        return Some(c as u32);
    }
    if let Some((_, c)) = PUNCTUATION.iter().find(|(n, _)| *n == name) {
        return Some(*c as u32);
    }
    if let Some((_, v)) = NAMED.iter().find(|(n, _)| *n == name) {
        return Some(*v);
    }
    if let Some(n) = name.strip_prefix('F').and_then(|n| n.parse::<u32>().ok())
        && (1..=12).contains(&n)
    {
        return Some(0xffbe + n - 1);
    }
    if let Some(hex) = name.strip_prefix("0x") {
        return u32::from_str_radix(hex, 16).ok();
    }
    if let Some(hex) = name.strip_prefix('U')
        && hex.len() >= 4
        && let Ok(cp) = u32::from_str_radix(hex, 16)
    {
        return Some(0x0100_0000 + cp);
    }
    None
}

/// How to type one keysym: an evdev code (`zwp_virtual_keyboard_v1.key`),
/// with Shift held for the layout's second level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stroke {
    pub code: u32,
    pub shift: bool,
}

/// A compiled keymap: what each keycode types, and the codes left free.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    text: String,
    /// Keysym to (xkb keycode, level 0 or 1): the first level wins, then the
    /// lowest code.
    strokes: HashMap<u32, (u32, u8)>,
    /// Named keycodes up to 255 with no symbols, lowest first.
    free: Vec<(u32, String)>,
}

/// A section of a compiled keymap: from its head to the first line that is
/// exactly "};".
fn section<'a>(text: &'a str, head: &str) -> Option<&'a str> {
    let start = text.find(head)?;
    let rest = &text[start..];
    let end = rest.find("\n};").map(|e| e + 3)?;
    Some(&rest[..end])
}

impl Layout {
    /// Parse `xkbcli compile-keymap` output.
    pub fn parse(text: &str) -> Result<Layout, String> {
        let keycodes = section(text, "xkb_keycodes").ok_or("keymap: no xkb_keycodes")?;
        let symbols = section(text, "xkb_symbols").ok_or("keymap: no xkb_symbols")?;
        let mut codes: HashMap<String, u32> = HashMap::new();
        let mut aliases: HashMap<String, String> = HashMap::new();
        for line in keycodes.lines().map(str::trim) {
            if let Some(rest) = line.strip_prefix("alias") {
                // alias <AC12> = <BKSL>;
                let names: Vec<&str> = rest
                    .split(['<', '>'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.contains('=') && !s.contains(';'))
                    .collect();
                if let [from, to, ..] = names.as_slice() {
                    aliases.insert(from.to_string(), to.to_string());
                }
            } else if let Some(rest) = line.strip_prefix('<')
                && let Some((name, value)) = rest.split_once('>')
                && let Some(n) = value.trim().strip_prefix('=')
                && let Ok(code) = n.trim().trim_end_matches(';').trim().parse::<u32>()
            {
                codes.insert(name.to_string(), code);
            }
        }
        let mut strokes: HashMap<u32, (u32, u8)> = HashMap::new();
        let mut with_symbols: Vec<u32> = Vec::new();
        let mut rest = symbols;
        while let Some(i) = rest.find("key <") {
            rest = &rest[i + 5..];
            let Some((name, after)) = rest.split_once('>') else {
                break;
            };
            let Some(end) = after.find("};") else { break };
            let body = &after[..end];
            rest = &after[end..];
            let name = aliases.get(name).map(String::as_str).unwrap_or(name);
            let Some(&code) = codes.get(name) else { continue };
            // The first `[ ... ]` that is a symbol list, not `symbols[1]`.
            let Some(list) = body
                .split('[')
                .skip(1)
                .filter_map(|b| b.split_once(']').map(|(l, _)| l))
                .find(|l| l.trim().parse::<u32>().is_err())
            else {
                continue;
            };
            with_symbols.push(code);
            for (level, sym) in list.split(',').map(str::trim).take(2).enumerate() {
                if let Some(v) = keysym_value(sym) {
                    let new = (code, level as u8);
                    if strokes.get(&v).is_none_or(|old| (new.1, new.0) < (old.1, old.0)) {
                        strokes.insert(v, new);
                    }
                }
            }
        }
        let mut free: Vec<(u32, String)> = codes
            .iter()
            .filter(|(_, c)| (9..=MAX_XKB_CODE).contains(*c) && !with_symbols.contains(c))
            .map(|(n, c)| (*c, n.clone()))
            .collect();
        free.sort();
        free.dedup_by_key(|(c, _)| *c);
        if !strokes.contains_key(&SHIFT_L) {
            return Err("keymap: the layout has no Shift_L".into());
        }
        Ok(Layout {
            text: text.to_string(),
            strokes,
            free,
        })
    }

    pub fn free_codes(&self) -> usize {
        self.free.len()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Keymap {
    layout: Layout,
    /// Keysyms on free codes, in the order of `layout.free`.
    extra: Vec<u32>,
}

impl Keymap {
    pub fn new(layout: Layout) -> Keymap {
        Keymap {
            layout,
            extra: Vec::new(),
        }
    }

    pub fn stroke(&self, keysym: u32) -> Option<Stroke> {
        if let Some((code, level)) = self.layout.strokes.get(&keysym) {
            return Some(Stroke {
                code: code - 8,
                shift: *level == 1,
            });
        }
        let i = self.extra.iter().position(|s| *s == keysym)?;
        Some(Stroke {
            code: self.layout.free[i].0 - 8,
            shift: false,
        })
    }

    /// Make room for `needed`. Returns true when the map changed and must be
    /// uploaded again. Keysyms in `keep` (held down now) keep their codes.
    /// When more are needed than there are free codes, the first ones get a
    /// code; ask again for the rest.
    pub fn ensure(&mut self, needed: &[u32], keep: &[u32]) -> bool {
        let mut changed = false;
        for sym in needed {
            if self.stroke(*sym).is_some() {
                continue;
            }
            if self.extra.len() < self.layout.free.len() {
                self.extra.push(*sym);
                changed = true;
                continue;
            }
            // Full: reuse the first code not held down and not needed now.
            let Some(i) = self.extra.iter().position(|s| !keep.contains(s) && !needed.contains(s)) else {
                break;
            };
            self.extra[i] = *sym;
            changed = true;
        }
        changed
    }

    /// The keymap text: the layout, plus one-level keys on the free codes.
    pub fn text(&self) -> String {
        let mut add = String::new();
        for (sym, (_, name)) in self.extra.iter().zip(&self.layout.free) {
            add.push_str(&format!(
                "\tkey <{name}> {{ type= \"ONE_LEVEL\", symbols[1]= [ 0x{sym:x} ] }};\n"
            ));
        }
        let text = &self.layout.text;
        match text
            .find("xkb_symbols")
            .and_then(|s| text[s..].find("\n};").map(|e| s + e + 1))
        {
            Some(at) => format!("{}{add}{}", &text[..at], &text[at..]),
            None => text.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const US: &str = include_str!("../fixtures/xkb/us.xkb");

    #[test]
    fn the_us_layout_types_with_its_own_keycodes() {
        let layout = Layout::parse(US).unwrap();
        let k = Keymap::new(layout.clone());
        // evdev codes: KEY_L 38, KEY_1 2, KEY_LEFTSHIFT 42, KEY_ESC 1.
        let s = |code, shift| Some(Stroke { code, shift });
        assert_eq!(k.stroke('l' as u32), s(38, false));
        assert_eq!(k.stroke('L' as u32), s(38, true));
        assert_eq!(k.stroke('!' as u32), s(2, true));
        assert_eq!(k.stroke(' ' as u32), s(57, false));
        assert_eq!(k.stroke(SHIFT_L), s(42, false));
        assert_eq!(k.stroke(0xff1b), s(1, false), "Escape");
        assert_eq!(k.stroke(0xff0d), s(28, false), "Return, not KP_Enter");
        assert_eq!(k.stroke(0xffeb), s(125, false), "Super_L");
        assert_eq!(k.stroke(0xffc9), s(88, false), "F12");
        assert_eq!(k.stroke('~' as u32), s(41, true));
        assert_eq!(k.stroke('\\' as u32), s(43, false));
        for c in (0x20u8..=0x7e).map(char::from) {
            assert!(k.stroke(c as u32).is_some(), "{c:?} is on the US layout");
        }
        assert_eq!(k.stroke(0xe9), None, "é is not");
        assert_eq!(layout.free_codes(), 14);
        assert_eq!(k.text(), US, "nothing added yet");
    }

    #[test]
    fn other_characters_go_on_free_codes() {
        let mut k = Keymap::new(Layout::parse(US).unwrap());
        assert!(!k.ensure(&['a' as u32, 0xff0d], &[]), "on the layout");
        assert!(k.ensure(&[0xe9, 0x0100_20ac, 0xe9], &[]));
        assert_eq!(
            k.stroke(0xe9),
            Some(Stroke {
                code: 97 - 8,
                shift: false
            }),
            "the first free code, <AB11>"
        );
        let t = k.text();
        assert!(t.contains("\tkey <AB11> { type= \"ONE_LEVEL\", symbols[1]= [ 0xe9 ] };\n"));
        assert!(t.contains("[ 0x10020ac ]"));
        let sym = t.find("xkb_symbols").unwrap();
        assert!(
            t[sym..].find("key <AB11> { type").unwrap() < t[sym..].find("\n};").unwrap(),
            "inside xkb_symbols"
        );
        // More than fit: the oldest not held and not needed now give way.
        let many: Vec<u32> = (0..20).map(|i| 0x0100_4e00 + i).collect();
        assert!(k.ensure(&many[..10], &[0xe9]));
        assert!(k.ensure(&many[10..], &[0xe9]));
        assert!(k.stroke(0xe9).is_some(), "held: kept");
        assert!(k.stroke(many[19]).is_some());
        assert!(k.stroke(0x0100_20ac).is_none(), "given up");
        assert_eq!(
            k.stroke('a' as u32),
            Some(Stroke { code: 30, shift: false }),
            "the layout does not move"
        );
    }

    #[test]
    fn keysym_names() {
        assert_eq!(keysym_value("a"), Some(0x61));
        assert_eq!(keysym_value("7"), Some(0x37));
        assert_eq!(keysym_value("exclam"), Some(0x21));
        assert_eq!(keysym_value("Return"), Some(0xff0d));
        assert_eq!(keysym_value("F1"), Some(0xffbe));
        assert_eq!(keysym_value("U20AC"), Some(0x0100_20ac));
        assert_eq!(keysym_value("0x1008ff12"), Some(0x1008ff12));
        assert_eq!(keysym_value("odiaeresis"), None);
        assert_eq!(keysym_value("NoSymbol"), None);
        assert_eq!(modifier_bit(0xffe4), CONTROL);
        assert_eq!(modifier_bit(0x61), 0);
    }
}
