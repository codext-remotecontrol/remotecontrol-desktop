package de.codext.remotecontrol.engine

import org.junit.Assert.assertEquals
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.io.File

class DownloadsTest {
  private fun box(name: String, payload: Int, size: Int = payload + 8) = ByteArrayOutputStream().also {
    DataOutputStream(it).apply {
      writeInt(size)
      writeBytes(name)
      write(ByteArray(payload))
    }
  }.toByteArray()

  private fun longBox(name: String, payload: Int) = ByteArrayOutputStream().also {
    DataOutputStream(it).apply {
      writeInt(1)
      writeBytes(name)
      writeLong(payload + 16L)
      write(ByteArray(payload))
    }
  }.toByteArray()

  private fun complete(vararg boxes: ByteArray): Boolean {
    val file = File.createTempFile("recording", ".mp4")
    try {
      file.writeBytes(boxes.fold(ByteArray(0)) { all, next -> all + next })
      return isCompleteMp4(file)
    } finally {
      file.delete()
    }
  }

  @Test
  fun `a recording is complete once its index is written`() {
    val start = box("ftyp", 16) + box("free", 0)
    assertEquals(true, complete(start, box("mdat", 500), box("moov", 90)))
    assertEquals(true, complete(box("ftyp", 16), longBox("mdat", 500), box("moov", 90)))
    assertEquals("no index", false, complete(start, box("mdat", 500)))
    assertEquals("size still open", false, complete(start, box("mdat", 500, size = 0), box("moov", 90)))
    assertEquals("cut off", false, complete(start, box("mdat", 500), box("moov", 90, size = 200)))
    assertEquals("empty", false, complete())
  }
}
