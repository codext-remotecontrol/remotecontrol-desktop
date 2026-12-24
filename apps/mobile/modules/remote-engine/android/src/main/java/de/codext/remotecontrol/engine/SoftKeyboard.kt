package de.codext.remotecontrol.engine

import android.content.Context
import android.icu.text.BreakIterator
import android.os.SystemClock
import android.provider.Settings
import android.text.InputType
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

/** The on-screen keyboard. What it types goes to the computer letter by letter, also while it composes a word. */
internal class SoftKeyboard(
  private val view: View,
  private val input: InputSender,
  private val onEditAction: (String) -> Unit,
  private val onClosed: () -> Unit,
) {
  private val manager = view.context.getSystemService(Context.INPUT_METHOD_SERVICE) as InputMethodManager

  var wanted = false
    private set
  private var seen = false
  private var connection: Connection? = null
  private var turnedAt = 0L
  private val giveUp = Runnable { if (isVisible() == true) seen = true else if (!seen) closed() }
  private val checkClosed = Runnable { if (isVisible() == true) seen = true else if (seen) closed() }

  fun setWanted(on: Boolean) {
    if (on == wanted) return
    wanted = on
    if (on) {
      show()
    } else {
      manager.hideSoftInputFromWindow(view.windowToken, 0)
      manager.restartInput(view)
    }
  }

  private fun show() {
    seen = false
    view.requestFocus()
    manager.restartInput(view)
    view.post { if (wanted) manager.showSoftInput(view, 0) }
    // With a real keyboard attached the system may keep the on-screen one hidden.
    view.removeCallbacks(giveUp)
    view.postDelayed(giveUp, APPEAR_MS)
  }

  fun onInsets() {
    if (!wanted) return
    val visible = isVisible() ?: return
    if (visible) seen = true else if (seen) checkClosedIn(BLINK_MS)
  }

  /** While the screen turns or folds, the system takes the keyboard away for a moment and brings it back. */
  fun onScreenTurned() {
    turnedAt = SystemClock.uptimeMillis()
    checkClosedIn(TURN_MS)
  }

  private fun checkClosedIn(ms: Long) {
    view.removeCallbacks(checkClosed)
    view.postDelayed(checkClosed, maxOf(ms, turnedAt + TURN_MS - SystemClock.uptimeMillis()))
  }

  private fun isVisible() = ViewCompat.getRootWindowInsets(view)?.isVisible(WindowInsetsCompat.Type.ime())

  /** The system hides the keyboard while the app is away. */
  fun onWindowFocus() {
    if (!wanted) return
    show()
    // It may have stayed, and then nothing else tells.
    checkClosedIn(BLINK_MS)
  }

  fun onFocusLost() {
    if (wanted && view.hasWindowFocus()) closed()
  }

  private fun closed() {
    if (!wanted || !view.hasWindowFocus()) return
    wanted = false
    manager.restartInput(view)
    onClosed()
  }

  /** Something else than typing may have moved the cursor on the computer: a correction would delete other text there. */
  fun endWord() {
    connection?.endWord()
  }

  fun connect(info: EditorInfo): InputConnection? {
    if (!wanted) return null
    info.inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
    info.imeOptions = EditorInfo.IME_ACTION_NONE or EditorInfo.IME_FLAG_NO_EXTRACT_UI or EditorInfo.IME_FLAG_NO_FULLSCREEN
    // Google's keyboard then neither corrects words nor learns them. Others need to take it for a password; Google's
    // would hide its emoji and turn off dictation.
    if (!usesGoogleKeyboard()) {
      info.inputType = info.inputType or InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD
      info.imeOptions = info.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
    }
    info.initialSelStart = 0
    info.initialSelEnd = 0
    return Connection().also { connection = it }
  }

  private fun usesGoogleKeyboard() =
    Settings.Secure.getString(view.context.contentResolver, Settings.Secure.DEFAULT_INPUT_METHOD)
      ?.startsWith("com.google.android.inputmethod.latin/") == true

  /**
   * To the keyboard this is a field that holds only the word being composed. A change of that word reaches the
   * computer as backspaces and the new ending, so autocorrection and gliding work and nothing arrives twice.
   */
  private inner class Connection : BaseInputConnection(view, true) {
    private var composing = ""
    private val held = HashSet<String>()

    override fun setComposingText(text: CharSequence, newCursorPosition: Int): Boolean {
      super.setComposingText(text, newCursorPosition)
      replaceComposing(text.toString())
      return true
    }

    override fun commitText(text: CharSequence, newCursorPosition: Int): Boolean {
      super.commitText(text, newCursorPosition)
      replaceComposing(text.toString())
      endComposing()
      return true
    }

    override fun finishComposingText(): Boolean {
      super.finishComposingText()
      endComposing()
      return true
    }

    override fun closeConnection() {
      endComposing()
      // Some keyboards close without letting go of a Ctrl that was only tapped.
      held.forEach { input.key(it, false) }
      super.closeConnection()
    }

    override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
      repeat(beforeLength) { input.tapKey("Backspace") }
      repeat(afterLength) { input.tapKey("Delete") }
      return true
    }

    override fun deleteSurroundingTextInCodePoints(beforeLength: Int, afterLength: Int) =
      deleteSurroundingText(beforeLength, afterLength)

    override fun performEditorAction(actionCode: Int): Boolean {
      input.tapKey("Enter")
      return true
    }

    /** Paste in the keyboard's suggestions, and the buttons of its editing panel. */
    override fun performContextMenuAction(id: Int): Boolean {
      onEditAction(EDIT_ACTIONS[id] ?: return false)
      return true
    }

    @Suppress("DEPRECATION")
    override fun sendKeyEvent(event: KeyEvent): Boolean {
      val down = event.action == KeyEvent.ACTION_DOWN
      val edit = EDIT_KEYS[event.keyCode] ?: undoWithoutCtrl(event)
      if (edit != null) {
        if (down) onEditAction(edit)
        return true
      }
      if (event.action == KeyEvent.ACTION_MULTIPLE) {
        event.characters?.let(input::text)
      } else if (event.keyCode == KeyEvent.KEYCODE_DEL) {
        if (down) backspace()
      } else if (event.unicodeChar and Character.MIN_SUPPLEMENTARY_CODE_POINT.inv() >= ' '.code) {
        // A character, not a position: on the computer's keyboard it may sit elsewhere.
        if (down) input.text(String(Character.toChars(event.unicodeChar)))
      } else if ((event.isCtrlPressed || event.isMetaPressed) && event.getUnicodeChar(0).toChar().isLetter()) {
        if (down) input.shortcut(event.metaState, event.getUnicodeChar(0).toChar().toString())
      } else {
        val code = domCode(event) ?: return super.sendKeyEvent(event)
        if (down) held += code else held -= code
        input.key(code, down)
      }
      return true
    }

    /** The undo and redo buttons of some keyboards: a Z that says it is held with Ctrl, which nobody pressed. */
    private fun undoWithoutCtrl(event: KeyEvent) =
      if (event.keyCode != KeyEvent.KEYCODE_Z || !event.isCtrlPressed || input.held and Mod.CTRL != 0) null
      else if (event.isShiftPressed) "redo" else "undo"

    private fun backspace() {
      input.tapKey("Backspace")
      if (composing.isEmpty()) return
      composing = composing.substring(0, boundaries(composing).preceding(composing.length))
      super.setComposingText(composing, 1)
    }

    private fun replaceComposing(text: String) {
      val kept = commonStart(composing, text)
      val removed = composing.substring(kept)
      if (removed.isNotEmpty()) {
        val ends = boundaries(removed)
        while (ends.next() != BreakIterator.DONE) input.tapKey("Backspace", withModifiers = false)
      }
      composing = text
      // The computer got a shortcut instead of a letter, so there is no word to go on with.
      if (input.text(text.substring(kept))) endWord()
    }

    fun endWord() {
      if (composing.isEmpty()) return
      endComposing()
      manager.restartInput(view)
    }

    private fun endComposing() {
      composing = ""
      editable?.clear()
    }

    private fun commonStart(a: String, b: String): Int {
      val same = a.commonPrefixWith(b).length
      if (same == a.length || same == 0) return same
      val ends = boundaries(a)
      return if (ends.isBoundary(same)) same else ends.preceding(same)
    }

    /** What a backspace removes at once, such as an emoji of several code points. */
    private fun boundaries(s: String) = BreakIterator.getCharacterInstance().apply { setText(s) }
  }

  private companion object {
    /** The names of `editAction` in keys.ts, which knows the shortcut on that computer. */
    val EDIT_ACTIONS = mapOf(
      android.R.id.paste to "paste",
      android.R.id.pasteAsPlainText to "paste",
      android.R.id.copy to "copy",
      android.R.id.cut to "cut",
      android.R.id.undo to "undo",
      android.R.id.redo to "redo",
      android.R.id.selectAll to "selectAll",
    )

    val EDIT_KEYS = mapOf(
      KeyEvent.KEYCODE_PASTE to "paste",
      KeyEvent.KEYCODE_COPY to "copy",
      KeyEvent.KEYCODE_CUT to "cut",
    )
    const val APPEAR_MS = 4000L
    const val TURN_MS = 1500L

    /** Long enough for a change to another keyboard. */
    const val BLINK_MS = 300L
  }
}
