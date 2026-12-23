package de.codext.remotecontrol.engine

import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import java.io.File

/** Pictures of the computer's screen in the cache folder. They show private things, so none stays for long. */
internal class Snapshots(context: Context) {
  private val folder = File(context.cacheDir, "remote-snapshots")

  fun deleteAll() = deleteOlderThan(0)

  private fun deleteOlderThan(age: Long) {
    val oldest = System.currentTimeMillis() - age
    folder.listFiles()?.forEach { if (it.lastModified() < oldest) it.delete() }
  }

  /** Answers with a file:// URI. */
  fun save(bitmap: Bitmap, png: Boolean): String {
    folder.mkdirs()
    // Younger ones may still be on their way to the app they were shared with.
    deleteOlderThan(LIFE_MS)
    val file = File(folder, "${System.currentTimeMillis()}.${if (png) "png" else "jpg"}")
    file.outputStream().use {
      bitmap.compress(if (png) Bitmap.CompressFormat.PNG else Bitmap.CompressFormat.JPEG, JPEG_QUALITY, it)
    }
    return Uri.fromFile(file).toString()
  }

  private companion object {
    const val JPEG_QUALITY = 85
    const val LIFE_MS = 24 * 60 * 60 * 1000L
  }
}
