package de.codext.remotecontrol.engine

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.os.SystemClock
import android.view.View

/** An image of the computer's pointer in its pixels, with the pixel that points. */
internal class CursorShape(val image: Bitmap, val hotX: Int, val hotY: Int) {
  companion object {
    /** Until the computer sent its own. */
    val ARROW by lazy {
      val image = Bitmap.createBitmap(26, 38, Bitmap.Config.ARGB_8888)
      val path = Path().apply {
        moveTo(2f, 2f)
        for ((x, y) in listOf(2f to 29f, 8.5f to 23f, 13f to 33.5f, 17.5f to 31.5f, 13f to 21.5f, 22f to 21.5f)) lineTo(x, y)
        close()
      }
      val paint = Paint(Paint.ANTI_ALIAS_FLAG)
      Canvas(image).run {
        drawPath(path, paint.apply { color = Color.BLACK })
        drawPath(path, paint.apply { color = Color.WHITE; style = Paint.Style.STROKE; strokeWidth = 2.5f })
      }
      CursorShape(image, 2, 2)
    }
  }
}

/** Laid out at the image's size once; moving and scaling it only changes properties and draws nothing again. */
internal class PointerView(context: Context) : View(context) {
  private val paint = Paint(Paint.FILTER_BITMAP_FLAG)
  private val smallest = SMALLEST_DP * resources.displayMetrics.density

  var shape = CursorShape.ARROW
    set(value) {
      if (field === value) return
      field = value
      fitLayout()
      invalidate()
    }

  init {
    pivotX = 0f
    pivotY = 0f
  }

  fun fitLayout() = layout(0, 0, shape.image.width, shape.image.height)

  /** [x] and [y] in the parent, [scale] from the computer's pixels to ours. */
  fun place(x: Float, y: Float, scale: Float) {
    val s = maxOf(scale, smallest / shape.image.height)
    scaleX = s
    scaleY = s
    translationX = x - (shape.hotX + 0.5f) * s
    translationY = y - (shape.hotY + 0.5f) * s
  }

  override fun onDraw(canvas: Canvas) = canvas.drawBitmap(shape.image, 0f, 0f, paint)

  private companion object {
    const val SMALLEST_DP = 16f
  }
}

/**
 * Where the pointer is (0..1 of the picture). It follows the person at once; what the computer reports counts only
 * when they have not moved it for a moment, because those reports are always a little late.
 */
internal class Pointer(private val view: PointerView, private val settings: Settings) {
  var x = 0.5f
    private set
  var y = 0.5f
    private set

  /** Without a picture there is nothing to point at, and its scale is unknown. */
  var hasPicture = false
    set(value) {
      field = value
      updateVisibility()
    }

  /** A finger covers it anyway. */
  var hiddenByFinger = false
    set(value) {
      field = value
      updateVisibility()
    }

  private var shownOnHost = true
  private var movedAt = 0L
  private var viewport: Viewport? = null
  private var session: Session? = null
  private val catchUp = Runnable { adoptHost() }

  init {
    updateVisibility()
  }

  fun setSession(s: Session?) {
    session = s
    movedAt = 0
    shownOnHost = true
    view.shape = CursorShape.ARROW
    onHost()
  }

  fun moveTo(newX: Float, newY: Float) {
    x = newX.coerceIn(0f, 1f)
    y = newY.coerceIn(0f, 1f)
    movedAt = SystemClock.uptimeMillis()
    view.removeCallbacks(catchUp)
    view.postDelayed(catchUp, settleTime())
  }

  /** The computer's pointer moved or looks different. */
  fun onHost() {
    val s = session ?: return
    s.cursorShape?.let { view.shape = it }
    adoptHost()
    updateVisibility()
  }

  private fun adoptHost() {
    val c = session?.cursor ?: return
    shownOnHost = c.visible
    if (c.visible && SystemClock.uptimeMillis() - movedAt >= settleTime()) {
      x = c.x
      y = c.y
    }
    updateVisibility()
    viewport?.let(::place)
  }

  private fun settleTime() = SETTLE_MS + (session?.rttMs ?: 0)

  fun place(v: Viewport) {
    viewport = v
    view.place(v.x + x * v.width, v.y + y * v.height, v.width / v.pictureWidth)
  }

  fun updateVisibility() {
    val shown = hasPicture && (settings.trackpad || (shownOnHost && !hiddenByFinger))
    view.visibility = if (shown) View.VISIBLE else View.INVISIBLE
  }

  private companion object {
    const val SETTLE_MS = 250L
  }
}

internal class Settings {
  var trackpad = false
  var naturalScrolling = true
  var pointerSpeed = 1f
  var scrollSpeed = 1f
  var haptics = true
}
