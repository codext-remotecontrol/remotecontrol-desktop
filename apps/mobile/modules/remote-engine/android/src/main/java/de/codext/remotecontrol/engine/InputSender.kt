package de.codext.remotecontrol.engine

import android.os.SystemClock
import android.view.KeyEvent
import android.view.View

internal object Button {
  const val LEFT = 0
  const val RIGHT = 1
  const val MIDDLE = 2
  const val BACK = 3
  const val FORWARD = 4
}

/** Bits of the `modifiers` prop. */
internal object Mod {
  const val CTRL = 1
  const val ALT = 2
  const val SHIFT = 4
  const val META = 8
}

/** In the order they are pressed. */
private val MODIFIERS =
  listOf(Mod.CTRL to "ControlLeft", Mod.ALT to "AltLeft", Mod.SHIFT to "ShiftLeft", Mod.META to "MetaLeft")

/**
 * Sends input in order. The first motion after a pause leaves at once, further ones at most every [INTERVAL_MS];
 * everything else goes out immediately, after the motion before it.
 */
internal class InputSender(
  private val view: View,
  private val onModifiersUsed: () -> Unit,
  private val onClickOrKey: () -> Unit,
) {
  var session: Session? = null

  /** Held in the key bar for the next click or character. */
  var modifiers = 0

  private var x = 0f
  private var y = 0f
  private var moved = false
  private var wheelX = 0f
  private var wheelY = 0f
  private var sentAt = 0L
  private var scheduled = false
  private val flushLater = Runnable {
    scheduled = false
    flush()
  }

  private var buttons = 0
  private var clickModifiers = 0
  private val keys = HashSet<String>()

  val holding get() = buttons != 0

  /** Width of the shared display in the units it scrolls in. */
  fun remotePoints(pictureWidth: Float) = session?.displayPoints?.takeIf { it > 0 } ?: pictureWidth

  fun move(x: Float, y: Float) {
    this.x = x
    this.y = y
    moved = true
    motion()
  }

  fun wheel(dx: Float, dy: Float) {
    wheelX += dx
    wheelY += dy
    motion()
  }

  private fun motion() {
    if (scheduled) return
    val wait = sentAt + INTERVAL_MS - SystemClock.uptimeMillis()
    if (wait <= 0) return flush()
    scheduled = true
    view.postDelayed(flushLater, wait)
  }

  private fun flush() {
    if (moved) session?.move(x, y)
    if (wheelX != 0f || wheelY != 0f) session?.wheel(wheelX, wheelY)
    moved = false
    wheelX = 0f
    wheelY = 0f
    sentAt = SystemClock.uptimeMillis()
  }

  fun button(button: Int, down: Boolean) {
    val bit = 1 shl button
    if ((buttons and bit != 0) == down) return
    if (down) onClickOrKey()
    flush()
    if (down) {
      if (buttons == 0 && modifiers != 0) {
        clickModifiers = modifiers
        MODIFIERS.forEach { (bits, key) -> if (clickModifiers and bits != 0) session?.key(key, true) }
      }
      buttons = buttons or bit
      session?.button(button, true)
    } else {
      buttons = buttons and bit.inv()
      session?.button(button, false)
      if (buttons == 0 && clickModifiers != 0) {
        MODIFIERS.asReversed().forEach { (bits, key) -> if (clickModifiers and bits != 0) session?.key(key, false) }
        clickModifiers = 0
        onModifiersUsed()
      }
    }
  }

  fun click(button: Int) {
    button(button, true)
    button(button, false)
  }

  /** A key of a real keyboard. */
  fun key(code: String, down: Boolean) {
    if (down) onClickOrKey()
    flush()
    if (!down) {
      if (keys.remove(code)) session?.key(code, false)
    } else if (modifiers != 0 && !code.isModifier) {
      tapKey(code)
    } else {
      keys += code
      session?.key(code, true)
    }
  }

  fun tapKey(code: String, withModifiers: Boolean = true) {
    flush()
    val held = if (withModifiers) modifiers else 0
    session?.tapKey(held, code)
    if (held != 0) onModifiersUsed()
  }

  /** Modifiers that are down on the computer. */
  val held get() = MODIFIERS.sumOf { (bit, key) -> if (key in keys || key.replace("Left", "Right") in keys) bit else 0 }

  /** A letter from an on-screen keyboard with Ctrl or Meta, which it pressed before or only names in `metaState`. */
  fun shortcut(metaState: Int, letter: String) {
    onClickOrKey()
    flush()
    var named = if (metaState and KeyEvent.META_CTRL_ON != 0) Mod.CTRL else 0
    if (metaState and KeyEvent.META_SHIFT_ON != 0) named = named or Mod.SHIFT
    if (metaState and KeyEvent.META_META_ON != 0) named = named or Mod.META
    session?.shortcut(named and held.inv() or modifiers, letter)
    if (modifiers != 0) onModifiersUsed()
  }

  /** True when modifiers turned its first character into a shortcut. */
  fun text(text: String): Boolean {
    if (text.isEmpty()) return false
    flush()
    if (modifiers == 0) {
      session?.text(text)
      return false
    }
    val first = text.offsetByCodePoints(0, 1)
    session?.shortcut(modifiers, text.substring(0, first))
    if (first < text.length) session?.text(text.substring(first))
    onModifiersUsed()
    return true
  }

  fun releaseAll() {
    if (buttons == 0 && keys.isEmpty()) return
    flush()
    buttons = 0
    clickModifiers = 0
    keys.clear()
    session?.releaseAll()
  }

  private val String.isModifier
    get() = startsWith("Control") || startsWith("Shift") || startsWith("Alt") || startsWith("Meta") || this == "CapsLock"

  private companion object {
    const val INTERVAL_MS = 8L
  }
}
