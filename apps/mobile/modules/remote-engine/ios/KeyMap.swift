import UIKit

/// Physical keys as `KeyboardEvent.code`.
enum KeyMap {
  static func code(_ key: UIKeyboardHIDUsage) -> String? { codes[key] }

  static let modifiers: Set<String> = [
    "ShiftLeft", "ShiftRight", "ControlLeft", "ControlRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight", "CapsLock",
  ]

  private static let codes: [UIKeyboardHIDUsage: String] = [
    .keyboardA: "KeyA", .keyboardB: "KeyB", .keyboardC: "KeyC", .keyboardD: "KeyD", .keyboardE: "KeyE",
    .keyboardF: "KeyF", .keyboardG: "KeyG", .keyboardH: "KeyH", .keyboardI: "KeyI", .keyboardJ: "KeyJ",
    .keyboardK: "KeyK", .keyboardL: "KeyL", .keyboardM: "KeyM", .keyboardN: "KeyN", .keyboardO: "KeyO",
    .keyboardP: "KeyP", .keyboardQ: "KeyQ", .keyboardR: "KeyR", .keyboardS: "KeyS", .keyboardT: "KeyT",
    .keyboardU: "KeyU", .keyboardV: "KeyV", .keyboardW: "KeyW", .keyboardX: "KeyX", .keyboardY: "KeyY",
    .keyboardZ: "KeyZ", .keyboard1: "Digit1", .keyboard2: "Digit2", .keyboard3: "Digit3", .keyboard4: "Digit4",
    .keyboard5: "Digit5", .keyboard6: "Digit6", .keyboard7: "Digit7", .keyboard8: "Digit8", .keyboard9: "Digit9",
    .keyboard0: "Digit0", .keyboardF1: "F1", .keyboardF2: "F2", .keyboardF3: "F3", .keyboardF4: "F4",
    .keyboardF5: "F5", .keyboardF6: "F6", .keyboardF7: "F7", .keyboardF8: "F8", .keyboardF9: "F9",
    .keyboardF10: "F10", .keyboardF11: "F11", .keyboardF12: "F12", .keyboardF13: "F13", .keyboardF14: "F14",
    .keyboardF15: "F15", .keyboardF16: "F16", .keyboardF17: "F17", .keyboardF18: "F18", .keyboardF19: "F19",
    .keyboardF20: "F20", .keyboardF21: "F21", .keyboardF22: "F22", .keyboardF23: "F23", .keyboardF24: "F24",
    .keyboardReturnOrEnter: "Enter", .keyboardEscape: "Escape", .keyboardDeleteOrBackspace: "Backspace",
    .keyboardTab: "Tab", .keyboardSpacebar: "Space", .keyboardHyphen: "Minus", .keyboardEqualSign: "Equal",
    .keyboardOpenBracket: "BracketLeft", .keyboardCloseBracket: "BracketRight", .keyboardBackslash: "Backslash",
    .keyboardNonUSPound: "Backslash", .keyboardSemicolon: "Semicolon", .keyboardQuote: "Quote",
    .keyboardGraveAccentAndTilde: "Backquote", .keyboardComma: "Comma", .keyboardPeriod: "Period",
    .keyboardSlash: "Slash", .keyboardCapsLock: "CapsLock", .keyboardPrintScreen: "PrintScreen",
    .keyboardScrollLock: "ScrollLock", .keyboardPause: "Pause", .keyboardInsert: "Insert", .keyboardHome: "Home",
    .keyboardPageUp: "PageUp", .keyboardDeleteForward: "Delete", .keyboardEnd: "End", .keyboardPageDown: "PageDown",
    .keyboardRightArrow: "ArrowRight", .keyboardLeftArrow: "ArrowLeft", .keyboardDownArrow: "ArrowDown",
    .keyboardUpArrow: "ArrowUp", .keyboardNonUSBackslash: "IntlBackslash", .keyboardApplication: "ContextMenu",
    .keyboardHelp: "Help", .keyboardInternational1: "IntlRo", .keyboardInternational2: "KanaMode",
    .keyboardInternational3: "IntlYen", .keyboardInternational4: "Convert", .keyboardInternational5: "NonConvert",
    .keyboardLANG1: "Lang1", .keyboardLANG2: "Lang2", .keyboardLeftControl: "ControlLeft",
    .keyboardLeftShift: "ShiftLeft", .keyboardLeftAlt: "AltLeft", .keyboardLeftGUI: "MetaLeft",
    .keyboardRightControl: "ControlRight", .keyboardRightShift: "ShiftRight", .keyboardRightAlt: "AltRight",
    .keyboardRightGUI: "MetaRight", .keypadNumLock: "NumLock", .keypadSlash: "NumpadDivide",
    .keypadAsterisk: "NumpadMultiply", .keypadHyphen: "NumpadSubtract", .keypadPlus: "NumpadAdd",
    .keypadEnter: "NumpadEnter", .keypadPeriod: "NumpadDecimal", .keypadComma: "NumpadComma",
    .keypadEqualSign: "NumpadEqual", .keypad0: "Numpad0", .keypad1: "Numpad1", .keypad2: "Numpad2",
    .keypad3: "Numpad3", .keypad4: "Numpad4", .keypad5: "Numpad5", .keypad6: "Numpad6", .keypad7: "Numpad7",
    .keypad8: "Numpad8", .keypad9: "Numpad9",
  ]
}
