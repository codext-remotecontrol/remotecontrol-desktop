package de.codext.remotecontrol.engine

import android.animation.ValueAnimator
import android.view.SurfaceView
import android.view.View.MeasureSpec
import android.view.animation.DecelerateInterpolator
import kotlin.math.abs

/**
 * Puts the video and the pointer where the [Viewport] says. The surface keeps one layout size for good and is only
 * scaled and moved, so zooming, rotating or a new resolution never make the system resize it or show it empty.
 */
internal class Picture(
  private val surface: SurfaceView,
  private val pointer: Pointer,
  private val isTyping: () -> Boolean,
  private val onZoom: (Float) -> Unit,
) {
  val viewport = Viewport()

  /** False until there is something to see: an empty surface is black. */
  var visible = false
    set(value) {
      if (field == value) return
      field = value
      apply(elastic = false)
      pointer.hasPicture = value
    }

  private val margin get() = FOLLOW_MARGIN_DP * surface.resources.displayMetrics.density
  private var viewWidth = 0
  private var viewHeight = 0
  private val obscured = FloatArray(4)
  private var held = false

  /** Zoom, centre and free area at both ends of the animation. */
  private val from = FloatArray(8)
  private val to = FloatArray(8)
  private val animator = ValueAnimator.ofFloat(0f, 1f).apply {
    duration = ANIMATION_MS
    interpolator = DecelerateInterpolator(1.8f)
    addUpdateListener {
      val f = it.animatedValue as Float
      load { i -> from[i] + (to[i] - from[i]) * f }
      apply(elastic = f < 1)
    }
  }
  private val glide = Glide(surface) { dx, dy -> shift(dx, dy) }

  init {
    surface.pivotX = 0f
    surface.pivotY = 0f
  }

  fun layout(width: Int, height: Int) {
    surface.measure(
      MeasureSpec.makeMeasureSpec(SURFACE_WIDTH, MeasureSpec.EXACTLY),
      MeasureSpec.makeMeasureSpec(SURFACE_HEIGHT, MeasureSpec.EXACTLY),
    )
    surface.layout(0, 0, SURFACE_WIDTH, SURFACE_HEIGHT)
    if (width == viewWidth && height == viewHeight) return
    viewWidth = width
    viewHeight = height
    stop()
    updateArea()
    apply(elastic = false)
  }

  fun setObscured(left: Float, top: Float, right: Float, bottom: Float) {
    val sides = floatArrayOf(left, top, right, bottom)
    if (sides.contentEquals(obscured)) return
    sides.copyInto(obscured)
    if (viewWidth == 0) return
    if (held || !visible) {
      stop()
      updateArea()
      apply(elastic = held)
    } else {
      animate {
        viewport.place(elastic = false)
        if (viewport.movable) viewport.follow(pointer.x, pointer.y, margin)
      }
    }
  }

  fun setSize(width: Int, height: Int) {
    viewport.pictureWidth = width.toFloat()
    viewport.pictureHeight = height.toFloat()
    apply(elastic = false)
  }

  /** Stops gliding under a finger. True when it was. */
  fun hold() = glide.stop()

  fun pinch(fromX: Float, fromY: Float, toX: Float, toY: Float, factor: Float) {
    held = true
    stop()
    viewport.pinch(fromX, fromY, toX, toY, factor)
    apply(elastic = true)
  }

  fun shift(dx: Float, dy: Float) {
    viewport.pinch(0f, 0f, dx, dy, 1f)
    apply(elastic = false)
  }

  /** The fingers are gone: the picture springs back into its limits or glides on. */
  fun letGo(velocityX: Float = 0f, velocityY: Float = 0f) {
    if (!held) return
    held = false
    val x = viewport.x
    val y = viewport.y
    val width = viewport.width
    animate {
      viewport.place(elastic = false)
      if (abs(viewport.x - x) + abs(viewport.y - y) + abs(viewport.width - width) < 1) {
        glide.start(velocityX, velocityY)
        return
      }
    }
  }

  fun resetZoom() {
    stop()
    animate { viewport.zoom = 1f }
  }

  /** Keeps the pointer in sight while only a part of the picture is visible. */
  fun follow() {
    if (!viewport.movable || animator.isRunning) return pointer.place(viewport)
    glide.stop()
    viewport.follow(pointer.x, pointer.y, margin)
    apply(elastic = false)
  }

  private inline fun animate(change: () -> Unit) {
    animator.cancel()
    save(from)
    updateArea()
    change()
    viewport.place(elastic = false)
    save(to)
    load { from[it] }
    animator.start()
  }

  fun stop() {
    glide.stop()
    if (!animator.isRunning) return
    animator.cancel()
    updateArea()
  }

  private fun save(state: FloatArray) {
    state[0] = viewport.zoom
    state[1] = viewport.centerX
    state[2] = viewport.centerY
    state[3] = viewport.fitBottom
    viewport.area.copyInto(state, 4)
  }

  private inline fun load(state: (Int) -> Float) {
    viewport.zoom = state(0)
    viewport.centerX = state(1)
    viewport.centerY = state(2)
    viewport.fitBottom = state(3)
    for (i in 0..3) viewport.area[i] = state(4 + i)
  }

  private fun updateArea() {
    viewport.area[0] = obscured[0]
    viewport.area[1] = obscured[1]
    viewport.area[2] = maxOf(viewWidth - obscured[2], obscured[0] + 1)
    viewport.area[3] = maxOf(viewHeight - obscured[3], obscured[1] + 1)
    val landscape = viewWidth > viewHeight
    viewport.topAligned = !landscape
    // The keyboard leaves so little height in landscape that a whole picture would be tiny: it keeps its size there.
    viewport.fitBottom = if (landscape && isTyping()) viewHeight.toFloat() else viewport.area[3]
  }

  private fun apply(elastic: Boolean) {
    viewport.place(elastic)
    surface.scaleX = viewport.width / SURFACE_WIDTH
    surface.scaleY = viewport.height / SURFACE_HEIGHT
    surface.translationX = if (visible) viewport.x else -2f * viewWidth - viewport.width
    surface.translationY = viewport.y
    pointer.place(viewport)
    onZoom(viewport.zoom)
  }

  private companion object {
    const val SURFACE_WIDTH = 1920
    const val SURFACE_HEIGHT = 1080
    const val ANIMATION_MS = 240L
    const val FOLLOW_MARGIN_DP = 56f
  }
}
