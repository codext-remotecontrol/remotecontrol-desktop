package de.codext.remotecontrol.engine

import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.MediaStore
import androidx.annotation.RequiresApi
import java.io.File
import java.io.IOException
import java.io.RandomAccessFile

/** Moves what came from a computer out of the app's private storage, to where a person looks for it. */
internal class Downloads(context: Context) {
  private val resolver = context.contentResolver

  /** Answers with the content:// URI. The system adds a number to a name that is taken. */
  @RequiresApi(Build.VERSION_CODES.Q)
  fun take(file: File, mimeType: String?): Uri = synchronized(Downloads::class) {
    if (mimeType == MP4 && !isCompleteMp4(file)) throw IOException("${file.name} was not completed")
    val values = ContentValues().apply {
      put(MediaStore.MediaColumns.DISPLAY_NAME, file.name)
      put(MediaStore.MediaColumns.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/RemoteControl")
      put(MediaStore.MediaColumns.IS_PENDING, 1)
      // Without a type the system goes by the name.
      if (mimeType != null) put(MediaStore.MediaColumns.MIME_TYPE, mimeType)
    }
    file.inputStream().use { from ->
      val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values) ?: throw IOException("no Downloads folder")
      try {
        resolver.openOutputStream(uri)?.use { from.copyTo(it, COPY_BYTES) } ?: throw IOException("can't write to Downloads")
        resolver.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
      } catch (e: Exception) {
        resolver.delete(uri, null, null)
        throw e
      }
      file.delete()
      uri
    }
  }

  private companion object {
    const val MP4 = "video/mp4"
    const val COPY_BYTES = 1 shl 18
  }
}

/** The recorder writes the index last. Without it, or with boxes that don't end with the file, nothing can play it. */
internal fun isCompleteMp4(file: File): Boolean = RandomAccessFile(file, "r").use { f ->
  val end = f.length()
  var at = 0L
  var indexed = false
  while (at + 8 <= end) {
    f.seek(at)
    val short = f.readInt().toLong() and 0xffffffffL
    if (f.readInt() == MOOV) indexed = true
    val size = if (short == 1L && at + 16 <= end) f.readLong() else short
    if (size < 8) return@use false
    at += size
  }
  indexed && at == end
}

private const val MOOV = 0x6d6f6f76
