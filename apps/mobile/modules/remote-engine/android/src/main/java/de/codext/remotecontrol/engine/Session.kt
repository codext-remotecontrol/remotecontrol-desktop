package de.codext.remotecontrol.engine

import android.content.Context
import android.graphics.BitmapFactory
import android.net.wifi.WifiManager
import android.os.Build
import org.json.JSONObject
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.locks.ReentrantReadWriteLock
import kotlin.concurrent.read
import kotlin.concurrent.write

/** What a [Session] shows on. Called on engine threads. */
internal interface SessionScreen {
  fun onVideo(data: ByteBuffer, key: Boolean)
  fun onCursor()
  fun onStatus(connected: Boolean)

  /** On the main thread. Answers with a file:// URI, or null without a picture. */
  fun snapshot(maxWidth: Int, png: Boolean, done: (String?) -> Unit)
}

/** A connection by its handle. It lives until [close], with or without a screen. */
internal class Session(val id: String, private val context: Context, private val onEvent: (Map<String, Any?>) -> Unit) :
  NativeCallbacks {
  private val lock = ReentrantReadWriteLock()
  private var pointer = 0L

  @Volatile var screen: SessionScreen? = null
    private set

  @Volatile private var open = true

  @Volatile var connected = false
    private set

  @Volatile var rttMs = 0
    private set

  /** Width of the shared display in points, 0 while unknown. */
  @Volatile var displayPoints = 0f
    private set

  class Cursor(val x: Float, val y: Float, val visible: Boolean)

  @Volatile var cursor: Cursor? = null
    private set

  @Volatile var cursorShape: CursorShape? = null
    private set
  private val shapes = ConcurrentHashMap<Long, CursorShape>()

  private val audio = lazy { AudioPlayer(context) }
  private val clipboard = PhoneClipboard(context)
  private var wifi: WifiManager.WifiLock? = null

  fun connect(options: String): Boolean {
    val p = Native.connect(options, this)
    lock.write { pointer = p }
    return p != 0L
  }

  fun close() {
    open = false
    connected = false
    val p = lock.write { pointer.also { pointer = 0 } }
    // Nobody can get at the pointer any more, so this needs no lock and can't wait for a callback that does.
    if (p != 0L) Native.free(p)
    if (audio.isInitialized()) audio.value.release()
    updateWifi()
  }

  private inline fun <T> native(block: (Long) -> T): T? = lock.read { if (pointer == 0L) null else block(pointer) }

  fun move(x: Float, y: Float) = native { Native.move(it, x, y) }
  fun button(button: Int, down: Boolean) = native { Native.button(it, button, down) }
  fun wheel(dx: Float, dy: Float) = native { Native.wheel(it, dx, dy) }
  fun key(code: String, down: Boolean) = native { Native.key(it, code, down) }
  fun tapKey(modifiers: Int, code: String) = native { Native.tapKey(it, modifiers, code) }
  fun text(text: String) = native { Native.text(it, text) }
  fun shortcut(modifiers: Int, text: String) = native { Native.shortcut(it, modifiers, text) }
  fun releaseAll() = native { Native.releaseAll(it) }
  fun command(json: String) = native { Native.command(it, json) } ?: false
  fun requestKeyframe() = command("""{"t":"keyframe"}""")
  fun retry(password: String) = native { Native.retry(it, password) }
  fun acceptHostKey() = native { Native.acceptHostKey(it) }
  fun offeredFingerprint() = native { Native.offeredFingerprint(it) }

  /** What was sent, as JavaScript names it. */
  fun sendClipboard(paste: Boolean): String {
    when (val c = clipboard.read()) {
      is PhoneClipboard.Content.Text -> native { Native.clipboardText(it, c.text, paste) }?.let { return "text" }
      is PhoneClipboard.Content.Png -> native { Native.clipboardImage(it, c.data, paste) }?.let { return "image" }
      null -> Unit
    }
    return "empty"
  }

  fun show(on: SessionScreen) {
    screen = on
    updateWifi()
  }

  fun hide(from: SessionScreen) {
    if (screen !== from) return
    screen = null
    updateWifi()
  }

  fun setInBackground(background: Boolean) {
    if (background) releaseAll()
    if (audio.isInitialized()) audio.value.setInBackground(background)
  }

  /** Wi-Fi saves power by answering late, which costs up to 100 ms per packet. */
  @Synchronized
  private fun updateWifi() {
    val wanted = connected && screen != null
    if (wanted == (wifi != null)) return
    if (wanted) {
      val manager = context.getSystemService(Context.WIFI_SERVICE) as? WifiManager ?: return
      @Suppress("DEPRECATION")
      val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        WifiManager.WIFI_MODE_FULL_LOW_LATENCY
      } else {
        WifiManager.WIFI_MODE_FULL_HIGH_PERF
      }
      wifi = manager.createWifiLock(mode, "RemoteControl:session").apply {
        setReferenceCounted(false)
        acquire()
      }
    } else {
      wifi?.release()
      wifi = null
    }
  }

  override fun onEvent(json: String) {
    if (!open) return
    val event = JSONObject(json)
    when (event.optString("type")) {
      "status" -> {
        connected = event.optString("status") == "connected"
        updateWifi()
        screen?.onStatus(connected)
      }
      "host" -> readDisplay(event)
      "stats" -> rttMs = event.optDouble("rttMs", 0.0).toInt()
    }
    onEvent(event.toMap())
  }

  private fun readDisplay(host: JSONObject) {
    val displays = host.optJSONArray("displays") ?: return
    val active = (0 until displays.length()).map(displays::getJSONObject)
      .firstOrNull { it.optInt("id") == host.optInt("activeDisplay") } ?: return
    displayPoints = (active.optDouble("width", 0.0) / active.optDouble("scale", 1.0).coerceAtLeast(1.0)).toFloat()
  }

  override fun onCursor(x: Float, y: Float, visible: Boolean) {
    cursor = Cursor(x, y, visible)
    screen?.onCursor()
  }

  override fun onCursorShape(id: Long, hotX: Int, hotY: Int, png: ByteArray) {
    val image = BitmapFactory.decodeByteArray(png, 0, png.size) ?: return
    val shape = CursorShape(image, hotX, hotY)
    shapes[id] = shape
    cursorShape = shape
    screen?.onCursor()
  }

  override fun onCursorRef(id: Long) {
    cursorShape = shapes[id] ?: return
    screen?.onCursor()
  }

  override fun onVideo(data: ByteBuffer, key: Boolean, seq: Int, tsUs: Long) {
    screen?.onVideo(data, key)
  }

  override fun onAudio(pcm: ByteBuffer) {
    if (open) audio.value.write(pcm)
  }

  override fun onClipboardText(text: String) {
    if (open) clipboard.setText(text)
  }

  override fun onClipboardImage(png: ByteArray) {
    if (open) clipboard.setImage(png)
  }
}

/** The open connections by handle. */
internal object Sessions {
  private val open = ConcurrentHashMap<String, Session>()
  private var last = 0

  operator fun get(id: String): Session? = open[id]

  @Synchronized
  fun connect(context: Context, options: String, onEvent: (String, Map<String, Any?>) -> Unit): Session? {
    val id = "s${++last}"
    val session = Session(id, context) { onEvent(id, it) }
    open[id] = session
    return session.takeIf { it.connect(options) } ?: null.also { open.remove(id) }
  }

  fun disconnect(id: String) = open.remove(id)?.close()

  fun closeAll() = open.keys.toList().forEach(::disconnect)

  fun setInBackground(background: Boolean) = open.values.forEach { it.setInBackground(background) }
}
