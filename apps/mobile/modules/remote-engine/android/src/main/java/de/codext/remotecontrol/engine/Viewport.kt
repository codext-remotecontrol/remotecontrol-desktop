package de.codext.remotecontrol.engine

/**
 * Where the picture is inside the view. At [zoom] 1 all of it is visible: at the top of the free area in portrait
 * ([topAligned], the same as `fitPicture` in src/session/layout.ts), else in its middle. A side that is longer than
 * the area shows [centerX] or [centerY], a point of the picture (0..1), in the middle, so a new size or area keeps
 * what the person looks at.
 */
internal class Viewport {
  var pictureWidth = 16f
  var pictureHeight = 9f

  /** The free area: left, top, right, bottom. */
  val area = floatArrayOf(0f, 0f, 1f, 1f)

  /** Zoom 1 fits the picture between the top of the area and here, which is below the area while typing in landscape. */
  var fitBottom = 1f
  var topAligned = false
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

  /** Whether there is more of the picture than fits. */
  val movable get() = !fits(width, roomX) || !fits(height, roomY)

  fun pictureX(viewX: Float) = (viewX - x) / width
  fun pictureY(viewY: Float) = (viewY - y) / height

  private val roomX get() = area[2] - area[0]
  private val roomY get() = area[3] - area[1]
  private val middleX get() = (area[0] + area[2]) / 2
  private val middleY get() = (area[1] + area[3]) / 2
  private val fit get() = minOf(roomX / pictureWidth, (fitBottom - area[1]) / pictureHeight).coerceAtLeast(1e-3f)

  private fun fits(size: Float, room: Float) = size <= room + 0.5f
  private fun restX(w: Float) = middleX - w / 2
  private fun restY(h: Float) = if (topAligned) area[1] else middleY - h / 2

  /** With [elastic] the picture may leave its limits a little, as while fingers pull at it. */
  fun place(elastic: Boolean) {
    if (!elastic) zoom = zoom.coerceIn(1f, MAX_ZOOM)
    val scale = fit * elasticZoom()
    width = pictureWidth * scale
    height = pictureHeight * scale
    x = if (fits(width, roomX)) restX(width) else limit(middleX - centerX * width, area[2] - width, area[0], elastic)
    y = if (fits(height, roomY)) restY(height) else limit(middleY - centerY * height, area[3] - height, area[1], elastic)
    if (!elastic) {
      centerX = if (fits(width, roomX)) 0.5f else (middleX - x) / width
      centerY = if (fits(height, roomY)) 0.5f else (middleY - y) / height
    }
  }

  /** Moves the point under (fromX, fromY) to (toX, toY) and scales around it. */
  fun pinch(fromX: Float, fromY: Float, toX: Float, toY: Float, factor: Float) {
    val w = pictureWidth * fit * zoom
    val h = pictureHeight * fit * zoom
    val u = (fromX - if (fits(w, roomX)) restX(w) else middleX - centerX * w) / w
    val v = (fromY - if (fits(h, roomY)) restY(h) else middleY - centerY * h) / h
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

  private fun limit(wanted: Float, least: Float, most: Float, elastic: Boolean): Float {
    val at = wanted.coerceIn(least, most)
    return if (elastic) at + stretch(wanted - at) else at
  }

  private fun stretch(over: Float): Float {
    val room = roomX
    return if (over < 0) -stretch(-over) else (1 - 1 / (over * 0.35f / room + 1)) * room
  }

  private fun elasticZoom() = when {
    zoom < 1 -> 1 - (1 - zoom) * 0.35f
    zoom > MAX_ZOOM -> MAX_ZOOM * (1 + (1 - MAX_ZOOM / zoom) * 0.35f)
    else -> zoom
  }

  companion object {
    const val MAX_ZOOM = 8f
    private const val MIN_RAW_ZOOM = 0.4f
    private const val MAX_RAW_ZOOM = 16f
  }
}
