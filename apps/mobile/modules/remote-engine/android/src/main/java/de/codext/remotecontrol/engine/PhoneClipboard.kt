package de.codext.remotecontrol.engine

import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.ImageDecoder
import android.net.Uri
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PersistableBundle
import android.util.Log
import androidx.core.content.FileProvider
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import kotlin.math.roundToInt

/** Its own class, so it can't clash with the FileProvider of another library in the merged manifest. */
class ClipboardImageProvider : FileProvider()

internal class PhoneClipboard(private val context: Context) {
  sealed interface Content {
    class Text(val text: String) : Content
    class Png(val data: ByteArray) : Content
  }

  private val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
  private val main = Handler(Looper.getMainLooper())

  /** It may be a password, so the system's preview must not show it. */
  fun setText(text: String) = set(ClipData.newPlainText(LABEL, text), sensitive = true)

  fun setImage(png: ByteArray) = quietly {
    val folder = File(context.cacheDir, FOLDER).apply { mkdirs() }
    folder.listFiles()?.forEach { it.delete() }
    // Apps cache what they loaded from a URI, so every image gets its own.
    val file = File(folder, "${System.currentTimeMillis()}.png").apply { writeBytes(png) }
    val uri = FileProvider.getUriForFile(context, "${context.packageName}.remoteengine.clipboard", file)
    set(ClipData.newUri(context.contentResolver, LABEL, uri), sensitive = false)
  }

  /** Text wins over an image. Null when it is empty or this app may not read it now. */
  fun read(): Content? = quietly {
    val clip = manager.primaryClip
    val item = clip?.takeIf { it.itemCount > 0 }?.getItemAt(0)
    val text = item?.text?.toString() ?: item?.htmlText?.let { item.coerceToText(context).toString() }
    when {
      item == null -> null
      !text.isNullOrEmpty() -> Content.Text(text)
      item.uri != null && clip.description.hasImage(item.uri) -> png(item.uri)?.let(Content::Png)
      else -> item.coerceToText(context).toString().takeIf { it.isNotEmpty() }?.let(Content::Text)
    }
  }

  private fun ClipDescription.hasImage(uri: Uri) =
    hasMimeType("image/*") || context.contentResolver.getType(uri)?.startsWith("image/") == true

  private fun png(uri: Uri): ByteArray? {
    val data = context.contentResolver.openInputStream(uri)?.use { it.readBytes() } ?: return null
    val info = BitmapFactory.Options().apply { inJustDecodeBounds = true }
    BitmapFactory.decodeByteArray(data, 0, data.size, info)
    val side = maxOf(info.outWidth, info.outHeight)
    if (info.outMimeType == "image/png" && side <= MAX_SIDE) return data
    return ByteArrayOutputStream().also { decode(data, side).compress(Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
  }

  private fun decode(data: ByteArray, side: Int): Bitmap {
    if (Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
      // Only powers of two count.
      val shrink = generateSequence(1) { it * 2 }.first { side / it <= MAX_SIDE }
      val options = BitmapFactory.Options().apply { inSampleSize = shrink }
      return BitmapFactory.decodeByteArray(data, 0, data.size, options)
    }
    // Unlike BitmapFactory this turns photos the right way up.
    return ImageDecoder.decodeBitmap(ImageDecoder.createSource(ByteBuffer.wrap(data))) { decoder, info, _ ->
      decoder.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
      val scale = MAX_SIDE / maxOf(info.size.width, info.size.height).toFloat()
      fun shrunk(length: Int) = (length * scale).roundToInt().coerceAtLeast(1)
      if (scale < 1) decoder.setTargetSize(shrunk(info.size.width), shrunk(info.size.height))
    }
  }

  private fun set(clip: ClipData, sensitive: Boolean) {
    clip.description.extras = PersistableBundle().apply {
      putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, sensitive)
      putBoolean(ClipDescription.EXTRA_IS_REMOTE_DEVICE, true)
    }
    main.post { quietly { manager.setPrimaryClip(clip) } }
  }

  /** The system refuses clips that are too large and reading in the background. */
  private fun <T> quietly(block: () -> T): T? = try {
    block()
  } catch (e: Exception) {
    Log.w("RemoteEngine", "clipboard: $e")
    null
  }

  private companion object {
    const val LABEL = "RemoteControl"
    const val FOLDER = "remote-clipboard"
    const val MAX_SIDE = 3000
  }
}
