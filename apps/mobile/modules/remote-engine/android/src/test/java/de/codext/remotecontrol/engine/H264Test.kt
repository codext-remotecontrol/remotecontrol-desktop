package de.codext.remotecontrol.engine

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.nio.ByteBuffer

class H264Test {
  /** 1280x720 baseline from x264, with a VUI and no reordering allowed by its last fields. */
  private val x264 = bytes(
    0x67, 0x42, 0xc0, 0x1f, 0xda, 0x01, 0x40, 0x16, 0xec, 0x04, 0x40, 0x00, 0x00, 0x03, 0x00, 0x40, 0x00, 0x00, 0x0f,
    0x03, 0xc6, 0x0c, 0xa8,
  )

  /** 640x480 baseline, four reference frames, nothing about reordering. */
  private val plain = bytes(0x67, 0x42, 0x00, 0x1e, 0x95, 0xa0, 0x50, 0x1e, 0x40)

  private val pps = bytes(0x68, 0xce, 0x3c, 0x80)

  @Test
  fun findsTheParameterSetsInFrontOfThePicture() {
    val start = bytes(0, 0, 0, 1)
    val frame = start + bytes(0x09, 0x10) + start + x264 + start + pps + bytes(0, 0, 1, 0x65, 0x88, 0x84)
    val c = H264.config(ByteBuffer.wrap(frame))!!
    assertEquals(1280 to 720, c.width to c.height)
    assertArrayEquals(start + pps, c.pps)
    assertEquals(frame.size - 6, c.pictureOffset)
  }

  @Test
  fun aFrameWithoutParameterSetsHasNoConfig() {
    assertNull(H264.config(ByteBuffer.wrap(bytes(0, 0, 0, 1, 0x65, 0x88))))
    assertNull(H264.config(ByteBuffer.wrap(bytes(0, 0, 0, 1, 0x67, 0x42))))
    assertNull(H264.config(ByteBuffer.wrap(bytes())))
  }

  @Test
  fun rewritingAgainChangesNothing() {
    for (sps in listOf(x264, plain)) {
      val once = Sps.forLowLatency(sps)!!
      val twice = Sps.forLowLatency(once.nal)!!
      assertArrayEquals(once.nal, twice.nal)
      assertEquals(once.width to once.height, twice.width to twice.height)
    }
  }

  @Test
  fun aBrokenSpsIsRefused() = assertNull(Sps.forLowLatency(x264.copyOf(6)))

  private fun bytes(vararg v: Int) = ByteArray(v.size) { v[it].toByte() }
}
