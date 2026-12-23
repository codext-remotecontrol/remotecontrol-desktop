package de.codext.remotecontrol.engine

import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.ReaderException
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.nio.ByteBuffer

/** Finds a QR code in the brightness of a camera picture, on the phone and without Google's ML Kit. */
internal class QrReader {
  private val reader = QRCodeReader()
  private val hints = mapOf(DecodeHintType.TRY_HARDER to true)
  private var pixels = ByteArray(0)

  fun read(brightness: ByteBuffer, rowStride: Int, width: Int, height: Int): String? {
    val size = brightness.remaining()
    if (pixels.size < size) pixels = ByteArray(size)
    brightness.get(pixels, 0, size)
    val source = PlanarYUVLuminanceSource(pixels, rowStride, height, 0, 0, width, height, false)
    // Light codes on a dark window are common on computers.
    return decode(source) ?: decode(source.invert())
  }

  private fun decode(source: LuminanceSource): String? = try {
    reader.decode(BinaryBitmap(HybridBinarizer(source)), hints).text
  } catch (_: ReaderException) {
    null
  } catch (_: RuntimeException) {
    // The library trips over some damaged codes.
    null
  }
}
