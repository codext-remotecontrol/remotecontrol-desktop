package de.codext.remotecontrol.engine

import java.nio.ByteBuffer

/** crates/rc-mobile/src/jni_api.rs, which finds everything in this file by name and signature. */
internal object Native {
  init {
    System.loadLibrary("rc_mobile")
  }

  @JvmStatic external fun init(config: String): Boolean
  @JvmStatic external fun fingerprint(): String?
  @JvmStatic external fun hostFingerprint(id: String): String?
  @JvmStatic external fun forgetHost(id: String)
  @JvmStatic external fun presence(relay: String?, ids: String, done: NativeResult)
  @JvmStatic external fun checkRelay(url: String, done: NativeResult)
  @JvmStatic external fun wake(macs: String, done: NativeResult)

  /** 0 when the options are invalid. */
  @JvmStatic external fun connect(options: String, callbacks: NativeCallbacks): Long
  @JvmStatic external fun free(session: Long)

  @JvmStatic external fun move(session: Long, x: Float, y: Float)
  @JvmStatic external fun button(session: Long, button: Int, down: Boolean)
  @JvmStatic external fun wheel(session: Long, dx: Float, dy: Float)
  @JvmStatic external fun key(session: Long, code: String, down: Boolean)
  @JvmStatic external fun tapKey(session: Long, modifiers: Int, code: String)
  @JvmStatic external fun text(session: Long, text: String)
  @JvmStatic external fun shortcut(session: Long, modifiers: Int, text: String)
  @JvmStatic external fun releaseAll(session: Long)

  /** Both wait until it is sent, for seconds if need be. False when nothing was sent. */
  @JvmStatic external fun clipboardText(session: Long, text: String, paste: Boolean): Boolean
  @JvmStatic external fun clipboardImage(session: Long, png: ByteArray, paste: Boolean): Boolean

  @JvmStatic external fun command(session: Long, json: String): Boolean
  @JvmStatic external fun retry(session: Long, password: String)
  @JvmStatic external fun acceptHostKey(session: Long)
  @JvmStatic external fun offeredFingerprint(session: Long): String?
  @JvmStatic external fun snapshot(session: Long): String?
}

/** Called on engine threads. Buffers are valid only during the call. */
internal interface NativeCallbacks {
  fun onEvent(json: String)
  fun onCursor(x: Float, y: Float, visible: Boolean)
  fun onCursorShape(id: Long, hotX: Int, hotY: Int, png: ByteArray)
  fun onCursorRef(id: Long)

  /** One H.264 access unit (Annex B); key frames start with SPS and PPS. */
  fun onVideo(data: ByteBuffer, key: Boolean, seq: Int, tsUs: Long)

  /** Interleaved stereo floats at 48 kHz. */
  fun onAudio(pcm: ByteBuffer)
  fun onClipboardText(text: String)
  fun onClipboardImage(png: ByteArray)
}

internal fun interface NativeResult {
  fun done(json: String)
}
