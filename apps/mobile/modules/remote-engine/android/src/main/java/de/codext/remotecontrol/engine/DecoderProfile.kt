package de.codext.remotecontrol.engine

import android.media.MediaCodec
import android.media.MediaCodecInfo.CodecCapabilities
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.os.Handler
import android.view.Surface
import java.nio.ByteBuffer

private const val AVC = MediaFormat.MIMETYPE_VIDEO_AVC

/** How a decoder is set up, fastest first. When one fails the next one is tried. */
internal enum class DecoderProfile {
  /** Everything known to cut delay on this chip. */
  FULL,

  /** Only what Android itself defines. */
  STANDARD,
  PLAIN,
  SOFTWARE;

  fun simpler() = entries[minOf(ordinal + 1, SOFTWARE.ordinal)]

  /** A configured codec, not started yet. Throws when this device refuses the profile. */
  fun open(stream: StreamConfig, surface: Surface, callback: MediaCodec.Callback, handler: Handler): MediaCodec {
    val info = pick(software = this == SOFTWARE)
    val codec = if (info != null) MediaCodec.createByCodecName(info.name) else MediaCodec.createDecoderByType(AVC)
    try {
      codec.setCallback(callback, handler)
      codec.configure(format(stream, codec.codecInfo), surface, null, 0)
      return codec
    } catch (e: Exception) {
      codec.release()
      throw e
    }
  }

  private fun format(stream: StreamConfig, info: MediaCodecInfo) =
    MediaFormat.createVideoFormat(AVC, stream.width, stream.height).apply {
      setByteBuffer("csd-0", ByteBuffer.wrap(stream.sps))
      setByteBuffer("csd-1", ByteBuffer.wrap(stream.pps))
      setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, maxOf(stream.width * stream.height, MIN_INPUT_SIZE))
      if (this@DecoderProfile > STANDARD) return@apply
      setInteger(MediaFormat.KEY_PRIORITY, 0)
      if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
      if (this@DecoderProfile == FULL) addVendorKeys(info)
    }

  private fun MediaFormat.addVendorKeys(info: MediaCodecInfo) {
    val chip = info.name.lowercase().removePrefix("omx.").removePrefix("c2.").substringBefore('.')
    val qualcomm = chip == "qti" || chip == "qcom"
    // Qualcomm takes the maximum as "as fast as you can"; "lito" (Snapdragon 765) hangs with it.
    if (!qualcomm) {
      setInteger(MediaFormat.KEY_OPERATING_RATE, FAST_RATE)
    } else if (Build.BOARD != "lito") {
      setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
    }
    if (info.lowLatency) return
    when {
      qualcomm -> {
        setInteger("vendor.qti-ext-dec-picture-order.enable", 1)
        setInteger("vendor.qti-ext-dec-low-latency.enable", 1)
      }
      chip == "exynos" -> setInteger("vendor.rtc-ext-dec-low-latency.enable", 1)
      chip == "mtk" -> setInteger("vdec-lowlatency", 1)
      chip == "hisi" -> {
        setInteger("vendor.hisi-ext-low-latency-video-dec.video-scene-for-low-latency-req", 1)
        setInteger("vendor.hisi-ext-low-latency-video-dec.video-scene-for-low-latency-rdy", -1)
      }
    }
  }

  private companion object {
    const val MIN_INPUT_SIZE = 1 shl 20
    const val FAST_RATE = 120

    val decoders by lazy {
      MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter { c ->
        !c.isEncoder && c.supportedTypes.any { it.equals(AVC, ignoreCase = true) }
      }
    }

    /** Null means the system's default. */
    fun pick(software: Boolean): MediaCodecInfo? =
      if (software) decoders.firstOrNull { it.software } else decoders.firstOrNull { !it.software && it.lowLatency }

    val MediaCodecInfo.lowLatency: Boolean
      get() = Build.VERSION.SDK_INT >= Build.VERSION_CODES.R &&
        getCapabilitiesForType(AVC).isFeatureSupported(CodecCapabilities.FEATURE_LowLatency)

    val MediaCodecInfo.software: Boolean
      get() = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
        isSoftwareOnly
      } else {
        name.startsWith("OMX.google.", ignoreCase = true) || name.startsWith("c2.android.", ignoreCase = true)
      }
  }
}
