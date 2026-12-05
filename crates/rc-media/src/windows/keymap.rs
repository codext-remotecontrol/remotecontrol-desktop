//! DOM `KeyboardEvent.code` -> PS/2 scan code set 1 as Windows sees it (0xE0xx = extended key). Physical keys, so
//! the host's keyboard layout decides which character comes out.

use std::collections::HashMap;
use std::sync::OnceLock;

/// How a key is injected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Scan code; bit 0xE000 marks an extended (E0-prefixed) key.
    Scan(u16),
    /// Keys whose scan code does not map back reliably (Pause is E1 1D 45, NumLock shares 0x45 with it): sent as a
    /// virtual key together with its scan code.
    Vk { vk: u16, scan: u16 },
}

pub const EXTENDED: u16 = 0xE000;

pub static TABLE: &[(&str, Key)] = &[
    ("Escape", Key::Scan(0x01)),
    ("Digit1", Key::Scan(0x02)),
    ("Digit2", Key::Scan(0x03)),
    ("Digit3", Key::Scan(0x04)),
    ("Digit4", Key::Scan(0x05)),
    ("Digit5", Key::Scan(0x06)),
    ("Digit6", Key::Scan(0x07)),
    ("Digit7", Key::Scan(0x08)),
    ("Digit8", Key::Scan(0x09)),
    ("Digit9", Key::Scan(0x0A)),
    ("Digit0", Key::Scan(0x0B)),
    ("Minus", Key::Scan(0x0C)),
    ("Equal", Key::Scan(0x0D)),
    ("Backspace", Key::Scan(0x0E)),
    ("Tab", Key::Scan(0x0F)),
    ("KeyQ", Key::Scan(0x10)),
    ("KeyW", Key::Scan(0x11)),
    ("KeyE", Key::Scan(0x12)),
    ("KeyR", Key::Scan(0x13)),
    ("KeyT", Key::Scan(0x14)),
    ("KeyY", Key::Scan(0x15)),
    ("KeyU", Key::Scan(0x16)),
    ("KeyI", Key::Scan(0x17)),
    ("KeyO", Key::Scan(0x18)),
    ("KeyP", Key::Scan(0x19)),
    ("BracketLeft", Key::Scan(0x1A)),
    ("BracketRight", Key::Scan(0x1B)),
    ("Enter", Key::Scan(0x1C)),
    ("ControlLeft", Key::Scan(0x1D)),
    ("KeyA", Key::Scan(0x1E)),
    ("KeyS", Key::Scan(0x1F)),
    ("KeyD", Key::Scan(0x20)),
    ("KeyF", Key::Scan(0x21)),
    ("KeyG", Key::Scan(0x22)),
    ("KeyH", Key::Scan(0x23)),
    ("KeyJ", Key::Scan(0x24)),
    ("KeyK", Key::Scan(0x25)),
    ("KeyL", Key::Scan(0x26)),
    ("Semicolon", Key::Scan(0x27)),
    ("Quote", Key::Scan(0x28)),
    ("Backquote", Key::Scan(0x29)),
    ("ShiftLeft", Key::Scan(0x2A)),
    ("Backslash", Key::Scan(0x2B)),
    ("KeyZ", Key::Scan(0x2C)),
    ("KeyX", Key::Scan(0x2D)),
    ("KeyC", Key::Scan(0x2E)),
    ("KeyV", Key::Scan(0x2F)),
    ("KeyB", Key::Scan(0x30)),
    ("KeyN", Key::Scan(0x31)),
    ("KeyM", Key::Scan(0x32)),
    ("Comma", Key::Scan(0x33)),
    ("Period", Key::Scan(0x34)),
    ("Slash", Key::Scan(0x35)),
    ("ShiftRight", Key::Scan(0x36)),
    ("NumpadMultiply", Key::Scan(0x37)),
    ("AltLeft", Key::Scan(0x38)),
    ("Space", Key::Scan(0x39)),
    ("CapsLock", Key::Scan(0x3A)),
    ("F1", Key::Scan(0x3B)),
    ("F2", Key::Scan(0x3C)),
    ("F3", Key::Scan(0x3D)),
    ("F4", Key::Scan(0x3E)),
    ("F5", Key::Scan(0x3F)),
    ("F6", Key::Scan(0x40)),
    ("F7", Key::Scan(0x41)),
    ("F8", Key::Scan(0x42)),
    ("F9", Key::Scan(0x43)),
    ("F10", Key::Scan(0x44)),
    (
        "NumLock",
        Key::Vk {
            vk: 0x90,
            scan: 0x45 | EXTENDED,
        },
    ),
    ("ScrollLock", Key::Scan(0x46)),
    ("Numpad7", Key::Scan(0x47)),
    ("Numpad8", Key::Scan(0x48)),
    ("Numpad9", Key::Scan(0x49)),
    ("NumpadSubtract", Key::Scan(0x4A)),
    ("Numpad4", Key::Scan(0x4B)),
    ("Numpad5", Key::Scan(0x4C)),
    ("Numpad6", Key::Scan(0x4D)),
    ("NumpadAdd", Key::Scan(0x4E)),
    ("Numpad1", Key::Scan(0x4F)),
    ("Numpad2", Key::Scan(0x50)),
    ("Numpad3", Key::Scan(0x51)),
    ("Numpad0", Key::Scan(0x52)),
    ("NumpadDecimal", Key::Scan(0x53)),
    ("IntlBackslash", Key::Scan(0x56)),
    ("F11", Key::Scan(0x57)),
    ("F12", Key::Scan(0x58)),
    ("NumpadEqual", Key::Scan(0x59)),
    ("F13", Key::Scan(0x64)),
    ("F14", Key::Scan(0x65)),
    ("F15", Key::Scan(0x66)),
    ("F16", Key::Scan(0x67)),
    ("F17", Key::Scan(0x68)),
    ("F18", Key::Scan(0x69)),
    ("F19", Key::Scan(0x6A)),
    ("F20", Key::Scan(0x6B)),
    ("F21", Key::Scan(0x6C)),
    ("F22", Key::Scan(0x6D)),
    ("F23", Key::Scan(0x6E)),
    ("KanaMode", Key::Scan(0x70)),
    ("Lang2", Key::Scan(0x71)),
    ("Lang1", Key::Scan(0x72)),
    ("IntlRo", Key::Scan(0x73)),
    ("F24", Key::Scan(0x76)),
    ("Convert", Key::Scan(0x79)),
    ("NonConvert", Key::Scan(0x7B)),
    ("IntlYen", Key::Scan(0x7D)),
    ("NumpadComma", Key::Scan(0x7E)),
    ("MediaTrackPrevious", Key::Scan(0x10 | EXTENDED)),
    ("MediaTrackNext", Key::Scan(0x19 | EXTENDED)),
    ("NumpadEnter", Key::Scan(0x1C | EXTENDED)),
    ("ControlRight", Key::Scan(0x1D | EXTENDED)),
    ("AudioVolumeMute", Key::Scan(0x20 | EXTENDED)),
    ("LaunchApp2", Key::Scan(0x21 | EXTENDED)),
    ("MediaPlayPause", Key::Scan(0x22 | EXTENDED)),
    ("MediaStop", Key::Scan(0x24 | EXTENDED)),
    ("AudioVolumeDown", Key::Scan(0x2E | EXTENDED)),
    ("AudioVolumeUp", Key::Scan(0x30 | EXTENDED)),
    ("BrowserHome", Key::Scan(0x32 | EXTENDED)),
    ("NumpadDivide", Key::Scan(0x35 | EXTENDED)),
    ("PrintScreen", Key::Scan(0x37 | EXTENDED)),
    ("AltRight", Key::Scan(0x38 | EXTENDED)),
    (
        "Pause",
        Key::Vk {
            vk: 0x13,
            scan: 0x45,
        },
    ),
    ("Home", Key::Scan(0x47 | EXTENDED)),
    ("ArrowUp", Key::Scan(0x48 | EXTENDED)),
    ("PageUp", Key::Scan(0x49 | EXTENDED)),
    ("ArrowLeft", Key::Scan(0x4B | EXTENDED)),
    ("ArrowRight", Key::Scan(0x4D | EXTENDED)),
    ("End", Key::Scan(0x4F | EXTENDED)),
    ("ArrowDown", Key::Scan(0x50 | EXTENDED)),
    ("PageDown", Key::Scan(0x51 | EXTENDED)),
    ("Insert", Key::Scan(0x52 | EXTENDED)),
    ("Delete", Key::Scan(0x53 | EXTENDED)),
    ("MetaLeft", Key::Scan(0x5B | EXTENDED)),
    ("MetaRight", Key::Scan(0x5C | EXTENDED)),
    ("ContextMenu", Key::Scan(0x5D | EXTENDED)),
    ("Power", Key::Scan(0x5E | EXTENDED)),
    ("Sleep", Key::Scan(0x5F | EXTENDED)),
    ("WakeUp", Key::Scan(0x63 | EXTENDED)),
    ("BrowserSearch", Key::Scan(0x65 | EXTENDED)),
    ("BrowserFavorites", Key::Scan(0x66 | EXTENDED)),
    ("BrowserRefresh", Key::Scan(0x67 | EXTENDED)),
    ("BrowserStop", Key::Scan(0x68 | EXTENDED)),
    ("BrowserForward", Key::Scan(0x69 | EXTENDED)),
    ("BrowserBack", Key::Scan(0x6A | EXTENDED)),
    ("LaunchApp1", Key::Scan(0x6B | EXTENDED)),
    ("LaunchMail", Key::Scan(0x6C | EXTENDED)),
    ("MediaSelect", Key::Scan(0x6D | EXTENDED)),
];

/// Older names some browsers still send.
pub static ALIASES: &[(&str, &str)] = &[
    ("OSLeft", "MetaLeft"),
    ("OSRight", "MetaRight"),
    ("VolumeMute", "AudioVolumeMute"),
    ("VolumeDown", "AudioVolumeDown"),
    ("VolumeUp", "AudioVolumeUp"),
];

fn map() -> &'static HashMap<&'static str, Key> {
    static MAP: OnceLock<HashMap<&'static str, Key>> = OnceLock::new();
    MAP.get_or_init(|| {
        let mut m: HashMap<&'static str, Key> = TABLE.iter().copied().collect();
        for (alias, target) in ALIASES {
            m.insert(alias, m[target]);
        }
        m
    })
}

pub fn lookup(code: &str) -> Option<Key> {
    map().get(code).copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn windows_keymap_codes_unique() {
        let mut codes = HashSet::new();
        let mut scans = HashSet::new();
        for (code, key) in TABLE {
            assert!(codes.insert(*code), "duplicate DOM code {code}");
            let scan = match key {
                Key::Scan(s) => *s,
                Key::Vk { vk, .. } => 0xF000 | *vk,
            };
            assert!(scans.insert(scan), "{code} reuses scan code {scan:#x}");
        }
        for (alias, target) in ALIASES {
            assert!(lookup(target).is_some() && lookup(alias) == lookup(target));
        }
    }

    #[test]
    fn windows_keymap_known_values() {
        assert_eq!(lookup("KeyA"), Some(Key::Scan(0x1E)));
        assert_eq!(lookup("KeyZ"), Some(Key::Scan(0x2C)));
        assert_eq!(lookup("Enter"), Some(Key::Scan(0x1C)));
        assert_eq!(lookup("NumpadEnter"), Some(Key::Scan(0xE01C)));
        assert_eq!(lookup("ControlRight"), Some(Key::Scan(0xE01D)));
        assert_eq!(lookup("ArrowUp"), Some(Key::Scan(0xE048)));
        assert_eq!(lookup("Delete"), Some(Key::Scan(0xE053)));
        assert_eq!(lookup("MetaLeft"), Some(Key::Scan(0xE05B)));
        assert_eq!(lookup("F1"), Some(Key::Scan(0x3B)));
        assert_eq!(lookup("F12"), Some(Key::Scan(0x58)));
        assert_eq!(lookup("F13"), Some(Key::Scan(0x64)));
        assert_eq!(lookup("F24"), Some(Key::Scan(0x76)));
        assert_eq!(lookup("AudioVolumeUp"), Some(Key::Scan(0xE030)));
        assert_eq!(
            lookup("Pause"),
            Some(Key::Vk {
                vk: 0x13,
                scan: 0x45
            })
        );
        assert_eq!(lookup("OSLeft"), lookup("MetaLeft"));
        assert_eq!(lookup("Fn"), None);
        assert!(TABLE.len() >= 145);
    }
}
