package de.codext.remotecontrol.engine

import java.io.ByteArrayOutputStream
import java.nio.ByteBuffer

/** Parameter sets of a key frame, each with its start code, and where the picture itself begins. */
internal class StreamConfig(val sps: ByteArray, val pps: ByteArray, val width: Int, val height: Int, val pictureOffset: Int) {
  fun sameStream(o: StreamConfig?) = o != null && sps.contentEquals(o.sps) && pps.contentEquals(o.pps)
}

internal object H264 {
  private const val SLICE = 1
  private const val IDR = 5
  private const val SPS = 7
  private const val PPS = 8

  /** Reads the parameter sets in front of the first slice. Null when there are none. */
  fun config(data: ByteBuffer): StreamConfig? {
    var sps: ByteArray? = null
    val pps = ByteArrayOutputStream()
    var nal = startCode(data, data.position())
    while (nal >= 0) {
      val header = afterStartCode(data, nal)
      if (header >= data.limit()) return null
      val type = data.get(header).toInt() and 0x1f
      if (type in SLICE..IDR) {
        if (sps == null || pps.size() == 0) return null
        val info = Sps.forLowLatency(sps) ?: return null
        return StreamConfig(START + info.nal, pps.toByteArray(), info.width, info.height, nal)
      }
      val next = startCode(data, header)
      if (next < 0) return null
      val body = ByteArray(next - header) { data.get(header + it) }.trimZeros()
      when (type) {
        SPS -> sps = body
        PPS -> pps.write(START + body)
      }
      nal = next
    }
    return null
  }

  private val START = byteArrayOf(0, 0, 0, 1)

  /** Index of the next start code (its first zero), or -1. */
  private fun startCode(d: ByteBuffer, from: Int): Int {
    var i = from
    val end = d.limit() - 3
    while (i <= end) {
      if (d.get(i) == 0.toByte() && d.get(i + 1) == 0.toByte()) {
        if (d.get(i + 2) == 1.toByte()) return i
        if (i < end && d.get(i + 2) == 0.toByte() && d.get(i + 3) == 1.toByte()) return i
      }
      i++
    }
    return -1
  }

  private fun afterStartCode(d: ByteBuffer, at: Int) = if (d.get(at + 2) == 1.toByte()) at + 3 else at + 4

  private fun ByteArray.trimZeros(): ByteArray {
    var n = size
    while (n > 0 && this[n - 1] == 0.toByte()) n--
    return copyOf(n)
  }
}

/**
 * An SPS that says "no picture is ever reordered". Without that note in the VUI many decoders hold back several
 * pictures, because the profile would allow B frames. Our hosts never send any.
 */
internal class Sps private constructor(val nal: ByteArray, val width: Int, val height: Int) {
  companion object {
    private val WITH_CHROMA_INFO = setOf(100, 110, 122, 244, 44, 83, 86, 118, 128, 138, 139, 134, 135)
    private const val EXTENDED_SAR = 255

    fun forLowLatency(nal: ByteArray): Sps? = try {
      rewrite(nal)
    } catch (_: IndexOutOfBoundsException) {
      null
    }

    private fun rewrite(nal: ByteArray): Sps {
      val b = BitCopier(nal)
      b.bits(8)
      val profile = b.bits(8)
      b.bits(16)
      b.ue()
      var chroma = 1
      if (profile in WITH_CHROMA_INFO) {
        chroma = b.ue()
        if (chroma == 3) b.bits(1)
        b.ue()
        b.ue()
        b.bits(1)
        if (b.flag()) repeat(if (chroma == 3) 12 else 8) { if (b.flag()) b.scalingList(if (it < 6) 16 else 64) }
      }
      b.ue()
      when (b.ue()) {
        0 -> b.ue()
        1 -> {
          b.bits(1)
          b.ue()
          b.ue()
          repeat(b.ue()) { b.ue() }
        }
      }
      val refFrames = b.ue()
      b.bits(1)
      val widthMbs = b.ue() + 1
      val heightUnits = b.ue() + 1
      val fields = if (b.flag()) 1 else 2
      if (fields == 2) b.bits(1)
      b.bits(1)
      var width = widthMbs * 16
      var height = heightUnits * 16 * fields
      if (b.flag()) {
        val x = if (chroma == 1 || chroma == 2) 2 else 1
        val y = (if (chroma == 1) 2 else 1) * fields
        width -= x * (b.ue() + b.ue())
        height -= y * (b.ue() + b.ue())
      }

      if (b.replaceFlag(true)) {
        b.vuiUpToRestriction()
        if (b.replaceFlag(true)) {
          b.bits(1)
          repeat(4) { b.ue() }
        } else {
          b.writeRestrictionDefaults()
        }
      } else {
        b.writeBits(0, 8)
        b.writeBits(1, 1)
        b.writeRestrictionDefaults()
      }
      b.writeUe(0)
      b.writeUe(maxOf(refFrames, 1))
      return Sps(b.finish(), width, height)
    }

    private fun BitCopier.scalingList(size: Int) {
      var last = 8
      var next = 8
      repeat(size) {
        if (next != 0) next = (last + se() + 256) % 256
        if (next != 0) last = next
      }
    }

    private fun BitCopier.vuiUpToRestriction() {
      if (flag() && bits(8) == EXTENDED_SAR) bits(32)
      if (flag()) bits(1)
      if (flag()) {
        bits(4)
        if (flag()) bits(24)
      }
      if (flag()) {
        ue()
        ue()
      }
      if (flag()) {
        bits(32)
        bits(32)
        bits(1)
      }
      var hrd = false
      repeat(2) {
        if (flag()) {
          hrd = true
          val count = ue() + 1
          bits(8)
          repeat(count) {
            ue()
            ue()
            bits(1)
          }
          bits(20)
        }
      }
      if (hrd) bits(1)
      bits(1)
    }

    /** The values the standard assumes when they are absent. */
    private fun BitCopier.writeRestrictionDefaults() {
      writeBits(1, 1)
      writeUe(2)
      writeUe(1)
      writeUe(16)
      writeUe(16)
    }
  }
}

/** Reads a NAL unit bit by bit and copies what it reads. */
private class BitCopier(nal: ByteArray) {
  private val data: ByteArray
  private var pos = 0
  private val out = ByteArrayOutputStream(nal.size + 16)
  private var partial = 0
  private var partialBits = 0

  init {
    val raw = ByteArrayOutputStream(nal.size)
    var zeros = 0
    for (v in nal) {
      if (zeros >= 2 && v == 3.toByte()) {
        zeros = 0
        continue
      }
      zeros = if (v == 0.toByte()) zeros + 1 else 0
      raw.write(v.toInt())
    }
    data = raw.toByteArray()
  }

  private fun read(): Int {
    val v = (data[pos shr 3].toInt() shr (7 - (pos and 7))) and 1
    pos++
    return v
  }

  fun bits(n: Int): Int {
    var v = 0
    repeat(n) {
      val bit = read()
      writeBits(bit, 1)
      v = (v shl 1) or bit
    }
    return v
  }

  fun flag() = bits(1) == 1

  /** Reads a flag and writes [value] in its place. */
  fun replaceFlag(value: Boolean): Boolean {
    writeBits(if (value) 1 else 0, 1)
    return read() == 1
  }

  fun ue(): Int {
    var zeros = 0
    while (bits(1) == 0) if (++zeros > 31) throw IndexOutOfBoundsException()
    return (1L shl zeros).toInt() - 1 + bits(zeros)
  }

  fun se(): Int {
    val v = ue()
    return if (v % 2 == 1) (v + 1) / 2 else -(v / 2)
  }

  fun writeBits(value: Int, n: Int) {
    for (i in n - 1 downTo 0) {
      partial = (partial shl 1) or ((value shr i) and 1)
      if (++partialBits == 8) {
        out.write(partial)
        partial = 0
        partialBits = 0
      }
    }
  }

  fun writeUe(value: Int) {
    val length = 32 - Integer.numberOfLeadingZeros(value + 1)
    writeBits(0, length - 1)
    writeBits(value + 1, length)
  }

  /** Adds the stop bit and the emulation prevention bytes. */
  fun finish(): ByteArray {
    writeBits(1, 1)
    while (partialBits != 0) writeBits(0, 1)
    val nal = ByteArrayOutputStream(out.size() + 8)
    var zeros = 0
    for (v in out.toByteArray()) {
      if (zeros >= 2 && v in 0..3) {
        nal.write(3)
        zeros = 0
      }
      nal.write(v.toInt())
      zeros = if (v == 0.toByte()) zeros + 1 else 0
    }
    return nal.toByteArray()
  }
}
