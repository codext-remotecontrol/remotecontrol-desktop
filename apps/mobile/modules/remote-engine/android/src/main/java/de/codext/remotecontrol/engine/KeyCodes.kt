package de.codext.remotecontrol.engine

import android.view.KeyEvent

/** `KeyboardEvent.code` of a key, or null for keys that belong to the phone. */
internal fun domCode(e: KeyEvent): String? = when (e.keyCode) {
  KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_HOME, KeyEvent.KEYCODE_POWER, KeyEvent.KEYCODE_APP_SWITCH -> null
  // The scan code is the position on the keyboard; the key code already follows the layout set on the phone.
  else -> SCAN_CODES.getOrNull(e.scanCode)?.takeIf { it != "-" } ?: byKeyCode(e.keyCode)
}

/** By Linux input event code. */
private val SCAN_CODES = (
  "- Escape Digit1 Digit2 Digit3 Digit4 Digit5 Digit6 Digit7 Digit8 Digit9 Digit0 Minus Equal Backspace Tab " +
    "KeyQ KeyW KeyE KeyR KeyT KeyY KeyU KeyI KeyO KeyP BracketLeft BracketRight Enter ControlLeft " +
    "KeyA KeyS KeyD KeyF KeyG KeyH KeyJ KeyK KeyL Semicolon Quote Backquote ShiftLeft Backslash " +
    "KeyZ KeyX KeyC KeyV KeyB KeyN KeyM Comma Period Slash ShiftRight NumpadMultiply AltLeft Space CapsLock " +
    "F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 NumLock ScrollLock Numpad7 Numpad8 Numpad9 NumpadSubtract " +
    "Numpad4 Numpad5 Numpad6 NumpadAdd Numpad1 Numpad2 Numpad3 Numpad0 NumpadDecimal - - IntlBackslash F11 F12 " +
    "IntlRo - - Convert KanaMode NonConvert - NumpadEnter ControlRight NumpadDivide PrintScreen AltRight - " +
    "Home ArrowUp PageUp ArrowLeft ArrowRight End ArrowDown PageDown Insert Delete - - - - - NumpadEqual - Pause - " +
    "NumpadComma Lang1 Lang2 IntlYen MetaLeft MetaRight ContextMenu"
  ).split(' ')

private fun byKeyCode(k: Int): String? = when (k) {
  in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z -> "Key${'A' + (k - KeyEvent.KEYCODE_A)}"
  in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 -> "Digit${k - KeyEvent.KEYCODE_0}"
  in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12 -> "F${k - KeyEvent.KEYCODE_F1 + 1}"
  in KeyEvent.KEYCODE_NUMPAD_0..KeyEvent.KEYCODE_NUMPAD_9 -> "Numpad${k - KeyEvent.KEYCODE_NUMPAD_0}"
  else -> OTHER_KEYS[k]
}

private val OTHER_KEYS = mapOf(
  KeyEvent.KEYCODE_ESCAPE to "Escape",
  KeyEvent.KEYCODE_ENTER to "Enter",
  KeyEvent.KEYCODE_TAB to "Tab",
  KeyEvent.KEYCODE_SPACE to "Space",
  KeyEvent.KEYCODE_DEL to "Backspace",
  KeyEvent.KEYCODE_FORWARD_DEL to "Delete",
  KeyEvent.KEYCODE_INSERT to "Insert",
  KeyEvent.KEYCODE_DPAD_UP to "ArrowUp",
  KeyEvent.KEYCODE_DPAD_DOWN to "ArrowDown",
  KeyEvent.KEYCODE_DPAD_LEFT to "ArrowLeft",
  KeyEvent.KEYCODE_DPAD_RIGHT to "ArrowRight",
  KeyEvent.KEYCODE_MOVE_HOME to "Home",
  KeyEvent.KEYCODE_MOVE_END to "End",
  KeyEvent.KEYCODE_PAGE_UP to "PageUp",
  KeyEvent.KEYCODE_PAGE_DOWN to "PageDown",
  KeyEvent.KEYCODE_MINUS to "Minus",
  KeyEvent.KEYCODE_EQUALS to "Equal",
  KeyEvent.KEYCODE_LEFT_BRACKET to "BracketLeft",
  KeyEvent.KEYCODE_RIGHT_BRACKET to "BracketRight",
  KeyEvent.KEYCODE_BACKSLASH to "Backslash",
  KeyEvent.KEYCODE_SEMICOLON to "Semicolon",
  KeyEvent.KEYCODE_APOSTROPHE to "Quote",
  KeyEvent.KEYCODE_GRAVE to "Backquote",
  KeyEvent.KEYCODE_COMMA to "Comma",
  KeyEvent.KEYCODE_PERIOD to "Period",
  KeyEvent.KEYCODE_SLASH to "Slash",
  KeyEvent.KEYCODE_SHIFT_LEFT to "ShiftLeft",
  KeyEvent.KEYCODE_SHIFT_RIGHT to "ShiftRight",
  KeyEvent.KEYCODE_CTRL_LEFT to "ControlLeft",
  KeyEvent.KEYCODE_CTRL_RIGHT to "ControlRight",
  KeyEvent.KEYCODE_ALT_LEFT to "AltLeft",
  KeyEvent.KEYCODE_ALT_RIGHT to "AltRight",
  KeyEvent.KEYCODE_META_LEFT to "MetaLeft",
  KeyEvent.KEYCODE_META_RIGHT to "MetaRight",
  KeyEvent.KEYCODE_CAPS_LOCK to "CapsLock",
  KeyEvent.KEYCODE_NUM_LOCK to "NumLock",
  KeyEvent.KEYCODE_SCROLL_LOCK to "ScrollLock",
  KeyEvent.KEYCODE_SYSRQ to "PrintScreen",
  KeyEvent.KEYCODE_BREAK to "Pause",
  KeyEvent.KEYCODE_MENU to "ContextMenu",
  KeyEvent.KEYCODE_NUMPAD_ENTER to "NumpadEnter",
  KeyEvent.KEYCODE_NUMPAD_ADD to "NumpadAdd",
  KeyEvent.KEYCODE_NUMPAD_SUBTRACT to "NumpadSubtract",
  KeyEvent.KEYCODE_NUMPAD_MULTIPLY to "NumpadMultiply",
  KeyEvent.KEYCODE_NUMPAD_DIVIDE to "NumpadDivide",
  KeyEvent.KEYCODE_NUMPAD_DOT to "NumpadDecimal",
  KeyEvent.KEYCODE_NUMPAD_EQUALS to "NumpadEqual",
)
