package de.codext.remotecontrol.engine

/**
 * Where the picture is inside the view. At [zoom] 1 it just fits into the free area; ([centerX], [centerY]) is the
 * point of the picture (0..1) in the middle of that area, so a new size or area keeps what the person looks at.
 */
internal class Viewport {
  var pictureWidth = 16f
  var pictureHeight = 9f

  /** The free area: left, top, right, bottom. */
  val area = floatArrayOf(0f, 0f, 1f, 1f)
  var zoom = 1f
  var centerX = 0.5f
  var centerY = 0.5f

  /** The result of [place]. */
  var x = 0f
    private set
  var y = 0f
    private set
  var width = 1f
    private set
  var height = 1f
    private set

  val zoomed get() = zoom > ZOOMED

  fun pictureX(viewX: Float) = (viewX - x) / width
  fun pictureY(viewY: Float) = (viewY - y) / height

  private val middleX get() = (area[0] + area[2]) / 2
  private val middleY get() = (area[1] + area[3]) / 2
  private val fit get() = minOf((area[2] - area[0]) / pictureWidth, (area[3] - area[1]) / pictureHeight).coerceAtLeast(1e-3f)

  /** With [elastic] the picture may leave its limits a little, as while fingers pull at it. */
  fun place(elastic: Boolean) {
    if (!elastic) zoom = zoom.coerceIn(1f, MAX_ZOOM)
    val scale = fit * elasticZoom()
    width = pictureWidth * scale
    height = pictureHeight * scale
    x = placeAxis(area[0], area[2], width, centerX, elastic)
    y = placeAxis(area[1], area[3], height, centerY, elastic)
    if (!elastic) {
      centerX = (middleX - x) / width
      centerY = (middleY - y) / height
    }
  }

  /** Moves the point under (fromX, fromY) to (toX, toY) and scales around it. */
  fun pinch(fromX: Float, fromY: Float, toX: Float, toY: Float, factor: Float) {
    val w = pictureWidth * fit * zoom
    val h = pictureHeight * fit * zoom
    val u = centerX + (fromX - middleX) / w
    val v = centerY + (fromY - middleY) / h
    zoom = (zoom * factor).coerceIn(MIN_RAW_ZOOM, MAX_RAW_ZOOM)
    centerX = u - (toX - middleX) / (pictureWidth * fit * zoom)
    centerY = v - (toY - middleY) / (pictureHeight * fit * zoom)
  }

  /** Shifts the picture so that a point of it (0..1) keeps [margin] to the edges of the free area. */
  fun follow(px: Float, py: Float, margin: Float) {
    centerX -= shift(x + px * width, area[0], area[2], margin) / width
    centerY -= shift(y + py * height, area[1], area[3], margin) / height
  }

  private fun shift(at: Float, from: Float, to: Float, margin: Float): Float {
    val m = minOf(margin, (to - from) / 4)
    return at.coerceIn(from + m, to - m) - at
  }

  private fun placeAxis(from: Float, to: Float, size: Float, center: Float, elastic: Boolean): Float {
    val room = to - from
    val wanted = (from + to) / 2 - center * size
    val most = if (size <= room) from + (room - size) / 2 else from
    val least = if (size <= room) most else to - size
    return when {
      wanted > most -> if (elastic) most + stretch(wanted - most, room) else most
      wanted < least -> if (elastic) least - stretch(least - wanted, room) else least
      else -> wanted
    }
  }

  private fun stretch(distance: Float, room: Float) = (1 - 1 / (distance * 0.35f / room + 1)) * room

  private fun elasticZoom() = when {
    zoom < 1 -> 1 - (1 - zoom) * 0.35f
    zoom > MAX_ZOOM -> MAX_ZOOM * (1 + (1 - MAX_ZOOM / zoom) * 0.35f)
    else -> zoom
  }

  companion object {
    const val MAX_ZOOM = 8f
    private const val ZOOMED = 1.01f
    private const val MIN_RAW_ZOOM = 0.4f
    private const val MAX_RAW_ZOOM = 16f
  }
}
