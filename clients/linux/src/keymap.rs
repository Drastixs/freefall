//! The XKB keymap the virtual keyboard uploads, made for the keysyms it
//! needs (as `wtype` does): every keysym gets its own keycode with one
//! level, so any Unicode character types without Shift or a layout, and a
//! held modifier is seen by the app as that modifier (ctrl+shift+c is
//! Control, Shift and `c`).
//!
//! The base map holds the modifiers, the named keys, F1 to F12 and printable
//! ASCII, in a fixed order, so their keycodes never change. Other characters
//! are added when text needs them; past [`MAX_CODES`] the map starts again
//! from the base. Pure, so it is tested on any OS.

use crate::keysyms;

/// XKB keycodes are evdev codes plus 8; the first one used is 9 (evdev 1).
pub const FIRST_XKB: u32 = 9;
/// XWayland apps see at most keycode 255.
pub const MAX_CODES: usize = (255 - FIRST_XKB + 1) as usize;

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

pub fn modifier_bit(keysym: u32) -> u32 {
    MODIFIER_BITS.iter().find(|(k, _)| *k == keysym).map_or(0, |(_, b)| *b)
}

fn base() -> Vec<u32> {
    let mut out: Vec<u32> = MODIFIER_BITS.iter().map(|(k, _)| *k).collect();
    for sym in keysyms::named_keysyms().chain(0xffbe..=0xffc9).chain(0x20..=0x7e) {
        if !out.contains(&sym) {
            out.push(sym);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq)]
pub struct Keymap {
    syms: Vec<u32>,
}

impl Default for Keymap {
    fn default() -> Self {
        Keymap { syms: base() }
    }
}

impl Keymap {
    /// The evdev code (`zwp_virtual_keyboard_v1.key`) of a keysym in this map.
    pub fn code(&self, keysym: u32) -> Option<u32> {
        self.syms
            .iter()
            .position(|s| *s == keysym)
            .map(|i| i as u32 + FIRST_XKB - 8)
    }

    /// Make room for `needed`. Returns true when the map changed and must be
    /// uploaded again. `keep` (keysyms held down now) stay in a fresh map.
    /// When more are needed than fit, the first ones get a code; ask again
    /// for the rest.
    pub fn ensure(&mut self, needed: &[u32], keep: &[u32]) -> bool {
        let missing: Vec<u32> =
            needed
                .iter()
                .copied()
                .filter(|s| self.code(*s).is_none())
                .fold(Vec::new(), |mut v, s| {
                    if !v.contains(&s) {
                        v.push(s);
                    }
                    v
                });
        if missing.is_empty() {
            return false;
        }
        if self.syms.len() + missing.len() > MAX_CODES {
            let mut fresh = base();
            for s in keep.iter().chain(&missing) {
                if !fresh.contains(s) {
                    fresh.push(*s);
                }
            }
            fresh.truncate(MAX_CODES);
            self.syms = fresh;
        } else {
            self.syms.extend(missing);
        }
        true
    }

    pub fn len(&self) -> usize {
        self.syms.len()
    }

    pub fn is_empty(&self) -> bool {
        self.syms.is_empty()
    }

    /// The keymap in XKB text format (`XKB_KEYMAP_FORMAT_TEXT_V1`).
    pub fn text(&self) -> String {
        let max = FIRST_XKB + self.syms.len() as u32 - 1;
        let mut codes = String::new();
        let mut symbols = String::new();
        for (i, sym) in self.syms.iter().enumerate() {
            let kc = FIRST_XKB + i as u32;
            codes.push_str(&format!("    <I{kc}> = {kc};\n"));
            symbols.push_str(&format!("    key <I{kc}> {{ [ 0x{sym:x} ] }};\n"));
        }
        for (name, bit) in [("Shift", SHIFT), ("Control", CONTROL), ("Mod1", MOD1), ("Mod4", MOD4)] {
            let keys: Vec<String> = MODIFIER_BITS
                .iter()
                .filter(|(_, b)| *b == bit)
                .filter_map(|(k, _)| self.code(*k))
                .map(|c| format!("<I{}>", c + 8))
                .collect();
            if !keys.is_empty() {
                symbols.push_str(&format!("    modifier_map {name} {{ {} }};\n", keys.join(", ")));
            }
        }
        format!(
            "xkb_keymap {{\n  xkb_keycodes \"freefall\" {{\n    minimum = 8;\n    maximum = {};\n{codes}  }};\n  \
             xkb_types \"freefall\" {{ include \"complete\" }};\n  \
             xkb_compatibility \"freefall\" {{ include \"complete\" }};\n  \
             xkb_symbols \"freefall\" {{\n{symbols}  }};\n}};\n",
            max.max(8)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base_codes_are_fixed_and_text_lists_every_key() {
        let k = Keymap::default();
        assert_eq!(k.code(0xffe1), Some(1), "Shift_L is evdev 1, xkb 9");
        assert_eq!(k.code(0xffe3), Some(3));
        let a = k.code(0x61).unwrap();
        assert_eq!(Keymap::default().code(0x61), Some(a), "same code every time");
        assert!(k.code(0xe9).is_none());
        let t = k.text();
        assert!(t.contains("<I9> = 9;"));
        assert!(t.contains("key <I9> { [ 0xffe1 ] };"));
        assert!(t.contains(&format!("key <I{}> {{ [ 0x61 ] }};", a + 8)));
        assert!(t.contains("modifier_map Shift { <I9>, <I10> };"));
        assert!(t.contains("modifier_map Mod4 {"));
        assert!(t.contains(&format!("maximum = {};", k.len() as u32 + 8)));
        assert!(k.len() < 160);
    }

    #[test]
    fn grows_for_text_and_starts_again_when_full() {
        let mut k = Keymap::default();
        let base = k.len();
        assert!(!k.ensure(&[0x61, 0xff0d], &[]), "already there");
        assert!(k.ensure(&[0xe9, 0x0100_20ac, 0xe9], &[]));
        assert_eq!(k.len(), base + 2);
        assert_eq!(k.code(0xe9), Some(base as u32 + 1));
        assert!(k.text().contains("[ 0x10020ac ]"));
        let many: Vec<u32> = (0..200).map(|i| 0x0100_4e00 + i).collect();
        assert!(k.ensure(&many[..50], &[]));
        assert!(k.ensure(&many[50..], &[0xe9]));
        assert_eq!(k.len(), MAX_CODES, "as many as fit; the rest come one by one");
        assert!(k.code(0xe9).is_some(), "a held key keeps a code");
        assert!(k.code(many[50]).is_some());
        assert!(k.ensure(&many[199..], &[]));
        assert!(k.code(many[199]).is_some());
        assert_eq!(k.code(0x61), Keymap::default().code(0x61), "the base does not move");
        assert_eq!(modifier_bit(0xffe4), CONTROL);
        assert_eq!(modifier_bit(0x61), 0);
    }
}
