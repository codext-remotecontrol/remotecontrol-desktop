package de.codext.remotecontrol.engine

import com.google.zxing.BarcodeFormat
import com.google.zxing.qrcode.QRCodeWriter
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import java.nio.ByteBuffer
import java.util.Random
import kotlin.math.cos
import kotlin.math.sin

class QrReaderTest {
  private val link = "https://codext.de/remotecontrol/connect#id=123456789&pw=ab12cd"
  private val reader = QrReader()

  @Test
  fun readsAConnectLink() = assertEquals(link, reader.read(photo()))

  @Test
  fun readsLightOnDark() = assertEquals(link, reader.read(photo(dark = 215, light = 35)))

  @Test
  fun readsItTurnedSmallAndNoisy() {
    for (degrees in listOf(12, 90, 200)) {
      assertEquals("$degrees", link, reader.read(photo(degrees = degrees, side = 190, noise = 24)))
    }
  }

  @Test
  fun seesNothingWhereNothingIs() = assertNull(reader.read(photo(side = 0, noise = 24)))

  private fun QrReader.read(p: ByteArray) = read(ByteBuffer.wrap(p), STRIDE, WIDTH, HEIGHT)

  /** The brightness plane of a camera: rows are longer than the picture, the last one is not. */
  private fun photo(degrees: Int = 0, side: Int = 360, dark: Int = 35, light: Int = 215, noise: Int = 0): ByteArray {
    val code = QRCodeWriter().encode(link, BarcodeFormat.QR_CODE, 0, 0)
    val angle = Math.toRadians(degrees.toDouble())
    val random = Random(1)
    return ByteArray(STRIDE * (HEIGHT - 1) + WIDTH) { i ->
      val dx = i % STRIDE - WIDTH / 2.0
      val dy = i / STRIDE - HEIGHT / 2.0
      val u = if (side == 0) -1.0 else (dx * cos(angle) + dy * sin(angle)) / side + 0.5
      val v = if (side == 0) -1.0 else (dy * cos(angle) - dx * sin(angle)) / side + 0.5
      val black = u in 0.0..<1.0 && v in 0.0..<1.0 && code.get((u * code.width).toInt(), (v * code.height).toInt())
      ((if (black) dark else light) + random.nextInt(noise + 1)).coerceIn(0, 255).toByte()
    }
  }

  private companion object {
    const val WIDTH = 1280
    const val HEIGHT = 720
    const val STRIDE = 1344
  }
}
