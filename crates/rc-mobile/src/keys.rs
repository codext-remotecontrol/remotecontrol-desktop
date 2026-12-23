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

/// `KeyboardEvent.code` and whether Shift is needed, or `None` when no key types this character.
pub fn key_for(c: char, layout: Layout) -> Option<(String, bool)> {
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
    if c.is_ascii_digit() {
        return Some((format!("Digit{c}"), layout == Layout::Azerty));
    }
    let (code, shift) = match c {
        ' ' => ("Space", false),
        '\n' | '\r' => ("Enter", false),
        '\t' => ("Tab", false),
        '-' if layout == Layout::Qwertz => ("Slash", false),
        '+' if layout == Layout::Qwertz => ("BracketRight", false),
        '#' if layout == Layout::Qwertz => ("Backslash", false),
        '-' => ("Minus", false),
        '_' => ("Minus", true),
        '=' => ("Equal", false),
        '+' => ("Equal", true),
        '[' => ("BracketLeft", false),
        ']' => ("BracketRight", false),
        '{' => ("BracketLeft", true),
        '}' => ("BracketRight", true),
        '\\' => ("Backslash", false),
        '|' => ("Backslash", true),
        ';' => ("Semicolon", false),
        ':' => ("Semicolon", true),
        '\'' => ("Quote", false),
        '"' => ("Quote", true),
        ',' => ("Comma", false),
        '<' => ("Comma", true),
        '.' => ("Period", false),
        '>' => ("Period", true),
        '/' => ("Slash", false),
        '?' => ("Slash", true),
        '`' => ("Backquote", false),
        '~' => ("Backquote", true),
        _ => return None,
    };
    Some((code.into(), shift))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_follow_the_layout() {
        let code = |c, l| key_for(c, l).unwrap();
        assert_eq!(code('z', Layout::Us), ("KeyZ".into(), false));
        assert_eq!(code('z', Layout::Qwertz), ("KeyY".into(), false));
        assert_eq!(code('Y', Layout::Qwertz), ("KeyZ".into(), true));
        assert_eq!(code('a', Layout::Azerty), ("KeyQ".into(), false));
        assert_eq!(code('m', Layout::Azerty), ("Semicolon".into(), false));
        assert_eq!(key_for('ß', Layout::Us), None);
    }

    #[test]
    fn modifier_order() {
        let m: Vec<_> = modifiers(META | CTRL).collect();
        assert_eq!(m, ["ControlLeft", "MetaLeft"]);
        assert_eq!(modifiers(0).count(), 0);
    }
}
