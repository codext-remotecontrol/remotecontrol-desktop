//! DOM `KeyboardEvent.code` -> macOS virtual key codes (Carbon `kVK_*`, HIToolbox/Events.h).

/// How a key is sent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// A normal key. `flags` are the extra event flags real hardware sets for it (keypad, fn).
    Code { code: u16, flags: u64 },
    /// A modifier key; `mask` is its device-independent flag, `side` its device-dependent (left/right) bit.
    Modifier { code: u16, mask: u64, side: u64 },
    /// Caps Lock toggles the alpha shift flag.
    CapsLock,
    /// A media / special key sent as an NX system-defined event (`NX_KEYTYPE_*`).
    Media(u32),
}

pub const SHIFT: u64 = 0x0002_0000;
pub const CONTROL: u64 = 0x0004_0000;
pub const ALTERNATE: u64 = 0x0008_0000;
pub const COMMAND: u64 = 0x0010_0000;
pub const ALPHA_SHIFT: u64 = 0x0001_0000;
pub const NUMERIC_PAD: u64 = 0x0020_0000;
pub const SECONDARY_FN: u64 = 0x0080_0000;

// Device-dependent modifier bits (IOKit/hidsystem/IOLLEvent.h, NX_DEVICE*KEYMASK).
const L_CTRL: u64 = 0x0001;
const L_SHIFT: u64 = 0x0002;
const R_SHIFT: u64 = 0x0004;
const L_CMD: u64 = 0x0008;
const R_CMD: u64 = 0x0010;
const L_ALT: u64 = 0x0020;
const R_ALT: u64 = 0x0040;
const R_CTRL: u64 = 0x2000;

const FN: u64 = SECONDARY_FN;
const PAD: u64 = NUMERIC_PAD;

/// The key for a DOM code, or `None` for codes this Mac can't produce.
pub fn keycode(dom_code: &str) -> Option<Key> {
    let code = |code: u16| Some(Key::Code { code, flags: 0 });
    let fkey = |code: u16| Some(Key::Code { code, flags: FN });
    let pad = |code: u16| Some(Key::Code { code, flags: PAD });
    let nav = |code: u16| {
        Some(Key::Code {
            code,
            flags: FN | PAD,
        })
    };
    let modifier = |code: u16, mask: u64, side: u64| Some(Key::Modifier { code, mask, side });
    match dom_code {
        "KeyA" => code(0x00),
        "KeyS" => code(0x01),
        "KeyD" => code(0x02),
        "KeyF" => code(0x03),
        "KeyH" => code(0x04),
        "KeyG" => code(0x05),
        "KeyZ" => code(0x06),
        "KeyX" => code(0x07),
        "KeyC" => code(0x08),
        "KeyV" => code(0x09),
        "IntlBackslash" => code(0x0A),
        "KeyB" => code(0x0B),
        "KeyQ" => code(0x0C),
        "KeyW" => code(0x0D),
        "KeyE" => code(0x0E),
        "KeyR" => code(0x0F),
        "KeyY" => code(0x10),
        "KeyT" => code(0x11),
        "Digit1" => code(0x12),
        "Digit2" => code(0x13),
        "Digit3" => code(0x14),
        "Digit4" => code(0x15),
        "Digit6" => code(0x16),
        "Digit5" => code(0x17),
        "Equal" => code(0x18),
        "Digit9" => code(0x19),
        "Digit7" => code(0x1A),
        "Minus" => code(0x1B),
        "Digit8" => code(0x1C),
        "Digit0" => code(0x1D),
        "BracketRight" => code(0x1E),
        "KeyO" => code(0x1F),
        "KeyU" => code(0x20),
        "BracketLeft" => code(0x21),
        "KeyI" => code(0x22),
        "KeyP" => code(0x23),
        "Enter" => code(0x24),
        "KeyL" => code(0x25),
        "KeyJ" => code(0x26),
        "Quote" => code(0x27),
        "KeyK" => code(0x28),
        "Semicolon" => code(0x29),
        "Backslash" => code(0x2A),
        "Comma" => code(0x2B),
        "Slash" => code(0x2C),
        "KeyN" => code(0x2D),
        "KeyM" => code(0x2E),
        "Period" => code(0x2F),
        "Tab" => code(0x30),
        "Space" => code(0x31),
        "Backquote" => code(0x32),
        "Backspace" => code(0x33),
        "Escape" => code(0x35),
        "MetaRight" | "OSRight" => modifier(0x36, COMMAND, R_CMD),
        "MetaLeft" | "OSLeft" => modifier(0x37, COMMAND, L_CMD),
        "ShiftLeft" => modifier(0x38, SHIFT, L_SHIFT),
        "CapsLock" => Some(Key::CapsLock),
        "AltLeft" => modifier(0x3A, ALTERNATE, L_ALT),
        "ControlLeft" => modifier(0x3B, CONTROL, L_CTRL),
        "ShiftRight" => modifier(0x3C, SHIFT, R_SHIFT),
        "AltRight" => modifier(0x3D, ALTERNATE, R_ALT),
        "ControlRight" => modifier(0x3E, CONTROL, R_CTRL),
        "Fn" => modifier(0x3F, SECONDARY_FN, 0),
        "F17" => fkey(0x40),
        "NumpadDecimal" => pad(0x41),
        "NumpadMultiply" => pad(0x43),
        "NumpadAdd" => pad(0x45),
        "NumLock" | "NumpadClear" => pad(0x47),
        "NumpadDivide" => pad(0x4B),
        "NumpadEnter" => pad(0x4C),
        "NumpadSubtract" => pad(0x4E),
        "F18" => fkey(0x4F),
        "F19" => fkey(0x50),
        "NumpadEqual" => pad(0x51),
        "Numpad0" => pad(0x52),
        "Numpad1" => pad(0x53),
        "Numpad2" => pad(0x54),
        "Numpad3" => pad(0x55),
        "Numpad4" => pad(0x56),
        "Numpad5" => pad(0x57),
        "Numpad6" => pad(0x58),
        "Numpad7" => pad(0x59),
        "F20" => fkey(0x5A),
        "Numpad8" => pad(0x5B),
        "Numpad9" => pad(0x5C),
        "IntlYen" => code(0x5D),
        "IntlRo" => code(0x5E),
        "NumpadComma" => pad(0x5F),
        "F5" => fkey(0x60),
        "F6" => fkey(0x61),
        "F7" => fkey(0x62),
        "F3" => fkey(0x63),
        "F8" => fkey(0x64),
        "F9" => fkey(0x65),
        "Lang2" => code(0x66),
        "F11" => fkey(0x67),
        "Lang1" | "KanaMode" => code(0x68),
        "F13" | "PrintScreen" => fkey(0x69),
        "F16" => fkey(0x6A),
        "F14" | "ScrollLock" => fkey(0x6B),
        "F10" => fkey(0x6D),
        "ContextMenu" => code(0x6E),
        "F12" => fkey(0x6F),
        "F15" | "Pause" => fkey(0x71),
        "Insert" | "Help" => nav(0x72),
        "Home" => nav(0x73),
        "PageUp" => nav(0x74),
        "Delete" => nav(0x75),
        "F4" => fkey(0x76),
        "End" => nav(0x77),
        "F2" => fkey(0x78),
        "PageDown" => nav(0x79),
        "F1" => fkey(0x7A),
        "ArrowLeft" => nav(0x7B),
        "ArrowRight" => nav(0x7C),
        "ArrowDown" => nav(0x7D),
        "ArrowUp" => nav(0x7E),
        "AudioVolumeUp" | "VolumeUp" => Some(Key::Media(0)),
        "AudioVolumeDown" | "VolumeDown" => Some(Key::Media(1)),
        "BrightnessUp" => Some(Key::Media(2)),
        "BrightnessDown" => Some(Key::Media(3)),
        "AudioVolumeMute" | "VolumeMute" => Some(Key::Media(7)),
        "Eject" => Some(Key::Media(14)),
        "MediaPlayPause" => Some(Key::Media(16)),
        "MediaTrackNext" => Some(Key::Media(17)),
        "MediaTrackPrevious" => Some(Key::Media(18)),
        "MediaFastForward" => Some(Key::Media(19)),
        "MediaRewind" => Some(Key::Media(20)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    const ALL: &[&str] = &[
        "KeyA",
        "KeyB",
        "KeyC",
        "KeyD",
        "KeyE",
        "KeyF",
        "KeyG",
        "KeyH",
        "KeyI",
        "KeyJ",
        "KeyK",
        "KeyL",
        "KeyM",
        "KeyN",
        "KeyO",
        "KeyP",
        "KeyQ",
        "KeyR",
        "KeyS",
        "KeyT",
        "KeyU",
        "KeyV",
        "KeyW",
        "KeyX",
        "KeyY",
        "KeyZ",
        "Digit0",
        "Digit1",
        "Digit2",
        "Digit3",
        "Digit4",
        "Digit5",
        "Digit6",
        "Digit7",
        "Digit8",
        "Digit9",
        "F1",
        "F2",
        "F3",
        "F4",
        "F5",
        "F6",
        "F7",
        "F8",
        "F9",
        "F10",
        "F11",
        "F12",
        "F13",
        "F14",
        "F15",
        "F16",
        "F17",
        "F18",
        "F19",
        "F20",
        "Minus",
        "Equal",
        "BracketLeft",
        "BracketRight",
        "Backslash",
        "Semicolon",
        "Quote",
        "Backquote",
        "Comma",
        "Period",
        "Slash",
        "IntlBackslash",
        "IntlRo",
        "IntlYen",
        "Lang1",
        "Lang2",
        "Enter",
        "Tab",
        "Space",
        "Backspace",
        "Delete",
        "Escape",
        "Insert",
        "Home",
        "End",
        "PageUp",
        "PageDown",
        "ArrowLeft",
        "ArrowRight",
        "ArrowUp",
        "ArrowDown",
        "ShiftLeft",
        "ShiftRight",
        "ControlLeft",
        "ControlRight",
        "AltLeft",
        "AltRight",
        "MetaLeft",
        "MetaRight",
        "Fn",
        "ContextMenu",
        "NumLock",
        "Numpad0",
        "Numpad1",
        "Numpad2",
        "Numpad3",
        "Numpad4",
        "Numpad5",
        "Numpad6",
        "Numpad7",
        "Numpad8",
        "Numpad9",
        "NumpadDecimal",
        "NumpadMultiply",
        "NumpadAdd",
        "NumpadSubtract",
        "NumpadDivide",
        "NumpadEnter",
        "NumpadEqual",
        "NumpadComma",
    ];

    fn code_of(k: Key) -> Option<u16> {
        match k {
            Key::Code { code, .. } | Key::Modifier { code, .. } => Some(code),
            _ => None,
        }
    }

    #[test]
    fn full_table_is_unique() {
        let mut seen: HashMap<u16, &str> = HashMap::new();
        for &dom in ALL {
            let k = keycode(dom).unwrap_or_else(|| panic!("{dom} is not mapped"));
            let c = code_of(k).unwrap();
            if let Some(prev) = seen.insert(c, dom) {
                panic!("{dom} and {prev} both map to {c:#x}");
            }
        }
        assert_eq!(seen.len(), ALL.len());
    }

    #[test]
    fn well_known_codes() {
        assert_eq!(keycode("KeyA"), Some(Key::Code { code: 0, flags: 0 }));
        assert_eq!(
            keycode("Enter"),
            Some(Key::Code {
                code: 0x24,
                flags: 0
            })
        );
        assert_eq!(
            keycode("ArrowUp"),
            Some(Key::Code {
                code: 0x7E,
                flags: FN | PAD
            })
        );
        assert_eq!(
            keycode("F1"),
            Some(Key::Code {
                code: 0x7A,
                flags: FN
            })
        );
        assert_eq!(
            keycode("Numpad5"),
            Some(Key::Code {
                code: 0x57,
                flags: PAD
            })
        );
        assert_eq!(
            keycode("MetaLeft"),
            Some(Key::Modifier {
                code: 0x37,
                mask: COMMAND,
                side: L_CMD
            })
        );
        assert_eq!(keycode("OSRight"), keycode("MetaRight"));
        assert_eq!(keycode("CapsLock"), Some(Key::CapsLock));
        assert_eq!(keycode("MediaPlayPause"), Some(Key::Media(16)));
        assert_eq!(keycode("AudioVolumeMute"), Some(Key::Media(7)));
        assert_eq!(keycode("Unidentified"), None);
        assert_eq!(keycode(""), None);
    }
}
