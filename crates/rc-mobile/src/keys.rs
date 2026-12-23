//! Characters from a phone's on-screen keyboard as physical keys, for shortcuts such as Cmd+C.

use serde::Deserialize;

/// Layout of the remote computer's keyboard: shortcuts travel as key positions, so Z sits elsewhere in Germany.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Us,
    Qwertz,
    Azerty,
}

pub const CTRL: u32 = 1;
pub const ALT: u32 = 2;
pub const SHIFT: u32 = 4;
pub const META: u32 = 8;

/// The held-down keys for a modifier mask, in the order they are pressed.
pub fn modifiers(mask: u32) -> impl DoubleEndedIterator<Item = &'static str> {
    [
        (CTRL, "ControlLeft"),
        (ALT, "AltLeft"),
        (SHIFT, "ShiftLeft"),
        (META, "MetaLeft"),
    ]
    .into_iter()
    .filter(move |(bit, _)| mask & bit != 0)
    .map(|(_, code)| code)
}

/// (without Shift, with Shift, key)
type Signs = &'static [(&'static str, &'static str, &'static str)];

const US: Signs = &[
    ("`", "~", "Backquote"),
    ("1", "!", "Digit1"),
    ("2", "@", "Digit2"),
    ("3", "#", "Digit3"),
    ("4", "$", "Digit4"),
    ("5", "%", "Digit5"),
    ("6", "^", "Digit6"),
    ("7", "&", "Digit7"),
    ("8", "*", "Digit8"),
    ("9", "(", "Digit9"),
    ("0", ")", "Digit0"),
    ("-", "_", "Minus"),
    ("=", "+", "Equal"),
    ("[", "{", "BracketLeft"),
    ("]", "}", "BracketRight"),
    ("\\", "|", "Backslash"),
    (";", ":", "Semicolon"),
    ("'", "\"", "Quote"),
    (",", "<", "Comma"),
    (".", ">", "Period"),
    ("/", "?", "Slash"),
];

const QWERTZ: Signs = &[
    ("^", "°", "Backquote"),
    ("1", "!", "Digit1"),
    ("2", "\"", "Digit2"),
    ("3", "§", "Digit3"),
    ("4", "$", "Digit4"),
    ("5", "%", "Digit5"),
    ("6", "&", "Digit6"),
    ("7", "/", "Digit7"),
    ("8", "(", "Digit8"),
    ("9", ")", "Digit9"),
    ("0", "=", "Digit0"),
    ("ß", "?", "Minus"),
    ("ü", "Ü", "BracketLeft"),
    ("+", "*", "BracketRight"),
    ("#", "'", "Backslash"),
    ("ö", "Ö", "Semicolon"),
    ("ä", "Ä", "Quote"),
    (",", ";", "Comma"),
    (".", ":", "Period"),
    ("-", "_", "Slash"),
    ("<", ">", "IntlBackslash"),
];

const AZERTY: Signs = &[
    ("&", "1", "Digit1"),
    ("é", "2", "Digit2"),
    ("\"", "3", "Digit3"),
    ("'", "4", "Digit4"),
    ("(", "5", "Digit5"),
    ("è", "7", "Digit7"),
    ("ç", "9", "Digit9"),
    ("à", "0", "Digit0"),
    (")", "°", "Minus"),
    ("^", "¨", "BracketLeft"),
    ("ù", "%", "Quote"),
    (",", "?", "KeyM"),
    (";", ".", "Comma"),
    (":", "/", "Period"),
    ("<", ">", "IntlBackslash"),
];

/// Where Apple's and the PC's French keyboards differ.
const AZERTY_PC: Signs = &[
    ("-", "6", "Digit6"),
    ("_", "8", "Digit8"),
    ("=", "+", "Equal"),
    ("$", "£", "BracketRight"),
    ("*", "µ", "Backslash"),
    ("!", "§", "Slash"),
    ("²", "", "Backquote"),
];

const AZERTY_MAC: Signs = &[
    ("§", "6", "Digit6"),
    ("!", "8", "Digit8"),
    ("-", "_", "Equal"),
    ("$", "*", "BracketRight"),
    ("`", "£", "Backslash"),
    ("=", "+", "Slash"),
    ("@", "#", "Backquote"),
];

/// `KeyboardEvent.code` and whether Shift is needed, or `None` when no key (or only one with AltGr) types this character.
pub fn key_for(c: char, layout: Layout, mac: bool) -> Option<(String, bool)> {
    let lower = c.to_ascii_lowercase();
    if lower.is_ascii_lowercase() {
        let shift = c.is_ascii_uppercase();
        let at = match (layout, lower) {
            (Layout::Qwertz, 'y') => 'z',
            (Layout::Qwertz, 'z') => 'y',
            (Layout::Azerty, 'a') => 'q',
            (Layout::Azerty, 'q') => 'a',
            (Layout::Azerty, 'z') => 'w',
            (Layout::Azerty, 'w') => 'z',
            (Layout::Azerty, 'm') => return Some(("Semicolon".into(), shift)),
            (_, l) => l,
        };
        return Some((format!("Key{}", at.to_ascii_uppercase()), shift));
    }
    match c {
        ' ' => return Some(("Space".into(), false)),
        '\n' | '\r' => return Some(("Enter".into(), false)),
        '\t' => return Some(("Tab".into(), false)),
        _ => {}
    }
    let (signs, more): (Signs, Signs) = match layout {
        Layout::Us => (US, &[]),
        Layout::Qwertz => (QWERTZ, &[]),
        Layout::Azerty => (AZERTY, if mac { AZERTY_MAC } else { AZERTY_PC }),
    };
    let mut buf = [0; 4];
    let c: &str = c.encode_utf8(&mut buf);
    signs.iter().chain(more).find_map(|(plain, shifted, code)| {
        (c == *plain || c == *shifted).then(|| ((*code).into(), c == *shifted))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_follow_the_layout() {
        let code = |c, l| key_for(c, l, false).unwrap();
        assert_eq!(code('z', Layout::Us), ("KeyZ".into(), false));
        assert_eq!(code('z', Layout::Qwertz), ("KeyY".into(), false));
        assert_eq!(code('Y', Layout::Qwertz), ("KeyZ".into(), true));
        assert_eq!(code('a', Layout::Azerty), ("KeyQ".into(), false));
        assert_eq!(code('m', Layout::Azerty), ("Semicolon".into(), false));
        assert_eq!(key_for('ß', Layout::Us, false), None);
    }

    #[test]
    fn signs_follow_the_layout() {
        let key = |c, l, mac| {
            let (code, shift) = key_for(c, l, mac).unwrap();
            format!("{}{code}", if shift { "Shift+" } else { "" })
        };
        assert_eq!(key('/', Layout::Us, false), "Slash");
        assert_eq!(key('/', Layout::Qwertz, true), "Shift+Digit7");
        assert_eq!(key('-', Layout::Qwertz, false), "Slash");
        assert_eq!(key('+', Layout::Qwertz, false), "BracketRight");
        assert_eq!(key('=', Layout::Qwertz, false), "Shift+Digit0");
        assert_eq!(key('1', Layout::Azerty, false), "Shift+Digit1");
        assert_eq!(key('6', Layout::Azerty, true), "Shift+Digit6");
        assert_eq!(key('-', Layout::Azerty, false), "Digit6");
        assert_eq!(key('-', Layout::Azerty, true), "Equal");
        assert_eq!(key_for('[', Layout::Qwertz, false), None);
    }

    #[test]
    fn modifier_order() {
        let m: Vec<_> = modifiers(META | CTRL).collect();
        assert_eq!(m, ["ControlLeft", "MetaLeft"]);
        assert_eq!(modifiers(0).count(), 0);
    }
}
