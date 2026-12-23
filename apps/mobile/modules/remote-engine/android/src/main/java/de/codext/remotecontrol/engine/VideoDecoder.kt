package de.codext.remotecontrol.engine

import android.media.MediaCodec
import android.media.MediaFormat
import android.os.Handler
import android.os.HandlerThread
import android.os.Process
import android.os.SystemClock
import android.util.Log
import android.view.Surface
import java.nio.ByteBuffer
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * Shows an H.264 stream on a surface with as little delay as the device allows: no playout buffer, every picture goes
 * to the display as soon as it is decoded.
 *
 * The codec is created, called back and released on one thread. Frames come in on engine threads and go straight into
 * a free input buffer; [lock] guards what both sides touch.
 */
internal class VideoDecoder(private val listener: Listener) {
  /** Called on the decoder's thread. */
  interface Listener {
    fun requestKeyframe()

    /** The first picture of a new stream or on a new surface is on its way to the display. */
    fun onPicture(width: Int, height: Int)
  }

  private val thread = HandlerThread("rc-video", Process.THREAD_PRIORITY_URGENT_DISPLAY).apply { start() }
  private val handler = Handler(thread.looper)
  private val lock = Any()

  private var surface: Surface? = null
  private var config: StreamConfig? = null
  private var codec: MediaCodec? = null
  private val freeInputs = ArrayDeque<Int>()
  private val waiting = ArrayDeque<ByteArray>()
  private var needKey = true
  private var keyRequestedAt = 0L
  private var lastPts = 0L

  private var profile = DecoderProfile.FULL
  private var openedAt = 0L
  private var undecoded = 0
  private var lastOutputAt = 0L
  private var shown = false

  private val askAgain = Runnable { synchronized(lock) { if (needKey && surface != null) requestKeyframe() } }

  fun setSurface(s: Surface) {
    synchronized(lock) {
      surface = s
      config = null
      dropUntilKey()
      keyRequestedAt = 0
      requestKeyframe()
    }
  }

  /** The surface is not touched any more when this returns. */
  fun clearSurface() {
    synchronized(lock) {
      surface = null
      dropUntilKey()
      detachCodec()
    }
    val done = CountDownLatch(1)
    if (handler.post(done::countDown)) done.await(RELEASE_TIMEOUT_MS, TimeUnit.MILLISECONDS)
  }

  /** The stream was interrupted; a new one starts with a key frame. */
  fun reset() = synchronized(lock) { dropUntilKey() }

  fun release() {
    clearSurface()
    thread.quitSafely()
  }

  fun onVideo(data: ByteBuffer, key: Boolean) {
    synchronized(lock) {
      if (surface == null) return
      if (key) {
        val c = H264.config(data)
        if (c != null) {
          // The codec already has the parameter sets; sending the originals again would undo the changed SPS.
          data.position(c.pictureOffset)
          if (!c.sameStream(config)) {
            config = c
            waiting.clear()
            detachCodec()
            handler.post(::open)
          }
        }
        needKey = config == null
      }
      if (needKey) return requestKeyframe()

      val c = codec
      val now = SystemClock.uptimeMillis()
      if (c != null && undecoded > MAX_UNDECODED && now - lastOutputAt > STALLED_MS) return fail(c, null)
      val index = if (c != null && waiting.isEmpty()) freeInputs.removeFirstOrNull() else null
      if (c != null && index != null) {
        submit(c, index, data)
      } else {
        if (key) waiting.clear()
        if (waiting.size >= (if (c == null) MAX_WAITING_FOR_CODEC else MAX_WAITING)) {
          dropUntilKey()
          return requestKeyframe()
        }
        waiting.addLast(ByteArray(data.remaining()).also(data::get))
      }
    }
  }

  private fun submit(c: MediaCodec, index: Int, data: ByteBuffer) {
    try {
      val buffer = c.getInputBuffer(index) ?: throw IllegalStateException("no input buffer")
      buffer.clear()
      val size = data.remaining()
      buffer.put(data)
      lastPts = maxOf(lastPts + 1, System.nanoTime() / 1000)
      if (undecoded++ == 0) lastOutputAt = SystemClock.uptimeMillis()
      c.queueInputBuffer(index, 0, size, lastPts, 0)
    } catch (e: RuntimeException) {
      fail(c, e)
    }
  }

  private fun dropUntilKey() {
    waiting.clear()
    needKey = true
  }

  private fun requestKeyframe() {
    val wait = keyRequestedAt + KEY_REQUEST_INTERVAL_MS - SystemClock.uptimeMillis()
    handler.removeCallbacks(askAgain)
    if (wait <= 0) {
      keyRequestedAt = SystemClock.uptimeMillis()
      listener.requestKeyframe()
    }
    handler.postDelayed(askAgain, if (wait > 0) wait else KEY_REQUEST_REPEAT_MS)
  }

  private fun detachCodec() {
    val c = codec ?: return
    codec = null
    freeInputs.clear()
    undecoded = 0
    handler.post { c.quietlyRelease() }
  }

  private fun fail(c: MediaCodec, e: Exception?) {
    synchronized(lock) {
      if (c !== codec) return
      Log.w(TAG, "decoder failed (${profile.name}): ${e ?: "no output"}")
      detachCodec()
      dropUntilKey()
      // A codec that ran well was taken away or hit a damaged picture; one that fails early gets simpler settings.
      if (SystemClock.uptimeMillis() - openedAt < HEALTHY_MS) profile = profile.simpler()
      handler.postDelayed(::open, if (profile == DecoderProfile.SOFTWARE) RETRY_MS else 0)
      requestKeyframe()
    }
  }

  private fun open() {
    val (target, stream) = synchronized(lock) {
      if (codec != null) return
      (surface ?: return) to (config ?: return)
    }
    while (true) {
      val opened = try {
        profile.open(stream, target, callback, handler)
      } catch (e: Exception) {
        Log.w(TAG, "decoder ${profile.name} for ${stream.width}x${stream.height}: $e")
        null
      }
      if (opened == null) {
        if (profile == DecoderProfile.SOFTWARE) {
          profile = DecoderProfile.FULL
          handler.postDelayed(::open, RETRY_MS)
          return
        }
        profile = profile.simpler()
        continue
      }
      val current = synchronized(lock) {
        (surface === target && config === stream).also {
          if (it) {
            codec = opened
            openedAt = SystemClock.uptimeMillis()
            shown = false
          }
        }
      }
      if (!current) return opened.quietlyRelease()
      Log.i(TAG, "decoder ${opened.name} (${profile.name}) for ${stream.width}x${stream.height}")
      try {
        opened.start()
      } catch (e: RuntimeException) {
        fail(opened, e)
      }
      return
    }
  }

  private val callback = object : MediaCodec.Callback() {
    override fun onInputBufferAvailable(c: MediaCodec, index: Int) {
      synchronized(lock) {
        if (c !== codec) return
        val next = waiting.removeFirstOrNull()
        if (next == null) freeInputs.addLast(index) else submit(c, index, ByteBuffer.wrap(next))
      }
    }

    override fun onOutputBufferAvailable(c: MediaCodec, index: Int, info: MediaCodec.BufferInfo) {
      synchronized(lock) { if (c !== codec) return }
      try {
        // With the current time as timestamp the display shows the newest of several pictures that arrive within one
        // refresh, instead of queueing them.
        c.releaseOutputBuffer(index, System.nanoTime())
      } catch (e: RuntimeException) {
        return fail(c, e)
      }
      val first = synchronized(lock) {
        undecoded = 0
        lastOutputAt = SystemClock.uptimeMillis()
        config.takeUnless { shown }.also { shown = true }
      }
      if (first != null) listener.onPicture(first.width, first.height)
    }

    override fun onOutputFormatChanged(c: MediaCodec, format: MediaFormat) = Unit

    override fun onError(c: MediaCodec, e: MediaCodec.CodecException) = fail(c, e)
  }

  private fun MediaCodec.quietlyRelease() {
    try {
      release()
    } catch (e: RuntimeException) {
      Log.w(TAG, "release: $e")
    }
  }

  private companion object {
    const val TAG = "RemoteEngine"
    const val KEY_REQUEST_INTERVAL_MS = 400L
    const val KEY_REQUEST_REPEAT_MS = 2000L
    const val RELEASE_TIMEOUT_MS = 1000L
    const val MAX_WAITING = 8
    const val MAX_WAITING_FOR_CODEC = 90
    const val MAX_UNDECODED = 30
    const val STALLED_MS = 1500L
    const val HEALTHY_MS = 5000L
    const val RETRY_MS = 1000L
  }
}
