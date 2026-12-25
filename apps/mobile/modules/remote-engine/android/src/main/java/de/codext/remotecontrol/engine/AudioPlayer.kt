package de.codext.remotecontrol.engine

import android.content.Context
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.os.Process
import android.os.SystemClock
import android.util.Log
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.thread
import kotlin.concurrent.withLock
import kotlin.math.abs

/**
 * Plays the computer's sound about [TARGET] behind its arrival. The track exists only while there is something to
 * hear, so music on the phone is turned down only that long.
 */
internal class AudioPlayer(context: Context) {
  private val manager = context.getSystemService(Context.AUDIO_SERVICE) as AudioManager
  private val lock = ReentrantLock()
  private val changed = lock.newCondition()

  private val ring = FloatArray(MAX + MAX_PACKET)
  private var start = 0
  private var size = 0
  private var lowest = 0
  private var lowestSince = 0L
  private var heardAt = 0L
  private var running = false
  private var released = false

  private var inBackground = false

  /** What the phone's output needs on top, found out by its dropouts: Bluetooth fetches more at once than a speaker. */
  private var extra = 0

  /** When what arrives was last too little: the output runs dry then as well. */
  private var shortAt = 0L

  /** Something else, such as a call, has the speaker until about then. */
  private var mutedUntil = 0L

  private val attributes = AudioAttributes.Builder()
    .setUsage(AudioAttributes.USAGE_MEDIA)
    .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
    .build()
  private val focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK)
    .setAudioAttributes(attributes)
    .setOnAudioFocusChangeListener { change ->
      if (change == AudioManager.AUDIOFOCUS_LOSS || change == AudioManager.AUDIOFOCUS_LOSS_TRANSIENT) mute()
    }
    .build()

  fun write(pcm: ByteBuffer) {
    val samples = pcm.order(ByteOrder.nativeOrder()).asFloatBuffer()
    val n = samples.remaining()
    if (n == 0 || n > MAX_PACKET) return
    lock.withLock {
      if (!allowed()) return
      val now = SystemClock.uptimeMillis()
      if ((0 until n).any { abs(samples.get(it)) > SILENCE }) heardAt = now
      if (now - heardAt > SILENT_MS) return

      if (size + n > MAX) skip(size + n - MAX / 2)
      val at = (start + size) % ring.size
      val first = minOf(n, ring.size - at)
      samples.get(ring, at, first)
      samples.get(ring, 0, n - first)
      size += n
      if (!running) {
        running = true
        thread(name = "rc-audio") { play() }
      }
      changed.signal()
    }
  }

  fun setInBackground(background: Boolean) = lock.withLock {
    inBackground = background
    changed.signal()
  }

  fun release() = lock.withLock {
    released = true
    changed.signal()
  }

  private fun allowed() = !released && !inBackground && SystemClock.uptimeMillis() >= mutedUntil

  private fun mute() = lock.withLock {
    mutedUntil = SystemClock.uptimeMillis() + MUTE_MS
    changed.signal()
  }

  private fun skip(samples: Int) {
    val n = minOf(samples, size)
    start = (start + n) % ring.size
    size -= n
  }

  private fun play() {
    Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
    var track: AudioTrack? = null
    try {
      if (manager.requestAudioFocus(focus) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED) return mute()
      track = createTrack()
      track.play()
      lock.withLock {
        // What piled up while the output opened is only delay.
        skip(maxOf(0, size - TARGET - extra))
        lowestSince = 0
      }
      val chunk = FloatArray(CHUNK)
      var primed = false
      var dropouts = 0
      var frames = track.bufferSizeInFrames
      while (true) {
        primed = nextChunk(chunk, primed) ?: break
        if (!primed) continue
        if (track.write(chunk, 0, CHUNK, AudioTrack.WRITE_BLOCKING) < 0) break
        // Another output, such as headphones, starts over with a buffer of full size.
        if (track.bufferSizeInFrames > frames) {
          extra = 0
          frames = track.setBufferSizeInFrames(TRACK_FRAMES)
        }
        val before = dropouts
        dropouts = track.underrunCount
        if (dropouts > before && SystemClock.uptimeMillis() - shortAt > SETTLE_MS && frames < MOST / 2) {
          frames = track.setBufferSizeInFrames(frames + CHUNK / 2)
          extra = maxOf(0, frames - TRACK_FRAMES) * 2
          primed = false
        }
      }
    } catch (e: RuntimeException) {
      Log.w("RemoteEngine", "sound: $e")
    } finally {
      track?.release()
      manager.abandonAudioFocusRequest(focus)
      lock.withLock {
        running = false
        size = 0
      }
    }
  }

  /** Fills [chunk]. False when the buffer ran dry and has to fill up again, null when playing should end. */
  private fun nextChunk(chunk: FloatArray, primed: Boolean): Boolean? = lock.withLock {
    val need = if (primed) CHUNK else TARGET + extra
    var wait = TimeUnit.MILLISECONDS.toNanos(if (primed) UNDERRUN_MS else IDLE_MS)
    while (size < need && allowed() && wait > 0) {
      wait = changed.awaitNanos(wait)
      shortAt = SystemClock.uptimeMillis()
    }
    if (!allowed()) return null
    if (size < need) return if (primed) false else null

    catchUp()
    val first = minOf(CHUNK, ring.size - start)
    ring.copyInto(chunk, 0, start, start + first)
    ring.copyInto(chunk, first, 0, CHUNK - first)
    skip(CHUNK)
    true
  }

  /**
   * After a pause in the network the buffer stays as long as that pause, so the next one is not heard. What was not
   * needed for [CATCH_UP_MS] is only delay.
   */
  private fun catchUp() {
    val now = SystemClock.uptimeMillis()
    if (lowestSince == 0L || size < lowest) lowest = size
    if (lowestSince == 0L) lowestSince = now
    if (now - lowestSince < CATCH_UP_MS) return
    if (lowest > TARGET) skip(lowest - TARGET / 2)
    lowestSince = 0
  }

  private fun createTrack(): AudioTrack {
    val format = AudioFormat.Builder()
      .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
      .setSampleRate(RATE)
      .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
      .build()
    val least = AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_FLOAT)
    return AudioTrack.Builder()
      .setAudioAttributes(attributes)
      .setAudioFormat(format)
      .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
      .setBufferSizeInBytes(maxOf(least, MOST * Float.SIZE_BYTES))
      .build()
      .apply { bufferSizeInFrames = TRACK_FRAMES + extra / 2 }
  }

  private companion object {
    const val RATE = 48_000
    const val PER_MS = RATE / 1000 * 2
    const val CHUNK = 10 * PER_MS

    /** Together with the track's own buffer about 60 ms. */
    const val TARGET = 40 * PER_MS
    const val TRACK_FRAMES = 20 * RATE / 1000
    const val MOST = 100 * PER_MS
    const val MAX = 300 * PER_MS
    const val MAX_PACKET = 120 * PER_MS
    const val UNDERRUN_MS = 30L
    const val SETTLE_MS = 60L
    const val IDLE_MS = 1500L
    const val CATCH_UP_MS = 20_000L
    const val MUTE_MS = 5000L
    const val SILENT_MS = 2000L
    const val SILENCE = 1e-4f
  }
}
