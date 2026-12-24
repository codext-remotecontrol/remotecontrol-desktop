package de.codext.remotecontrol.engine

import android.view.MotionEvent
import android.view.VelocityTracker
import android.view.View
import android.view.ViewConfiguration
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.hypot

/** What the fingers do beyond input for the computer. */
internal interface TouchActions {
  fun toggleControls()
  fun hapticClick()
  fun hapticStrong()
}

/**
 * Turns fingers into input: the table in docs/MOBILE.md as one state machine, so that a touch is always exactly one
 * thing. Once it became a pinch, a scroll or a drag it stays that until the fingers are gone.
 */
internal class TouchInput(
  private val view: View,
  private val picture: Picture,
  private val pointer: Pointer,
  private val input: InputSender,
  private val settings: Settings,
  private val actions: TouchActions,
) {
  private enum class State {
    IDLE,

    /** One finger that hasn't moved yet. */
    TAP,

    /** Held long enough in touch mode: a right click, or a drag when it moves. */
    LONG_PRESS,
    PAN,
    DRAG,

    /** The pointer moves, without a button. */
    MOVE,

    /** Two fingers that haven't moved yet. */
    TWO,
    SCROLL,
    PINCH,
    THREE,

    /** Nothing more until every finger is gone. */
    DONE,
  }

  private val density get() = view.resources.displayMetrics.density
  private val slop get() = ViewConfiguration.get(view.context).scaledTouchSlop.toFloat()
  private val maxVelocity get() = ViewConfiguration.get(view.context).scaledMaximumFlingVelocity.toFloat()
  private val minVelocity get() = MIN_GLIDE_DP * density

  private var state = State.IDLE

  /** The finger is the pointer. Else the view is a trackpad. */
  private var direct = true
  private var tapAllowed = false
  private var dragWaits = false
  private var fingerId = 0
  private var secondId = 0
  private var downAt = 0L
  private var startX = 0f
  private var startY = 0f
  private var lastX = 0f
  private var lastY = 0f
  private var lastAt = 0L
  private var speed = 0f
  private var startSpan = 0f
  private var lastSpan = 0f
  private var scrollX = true
  private var scrollY = true
  private var velocity: VelocityTracker? = null

  /** The last click, to put the second one of a double click on the same spot. */
  private var clickedAt = 0L
  private var clickX = 0f
  private var clickY = 0f
  private var clickU = 0f
  private var clickV = 0f

  /** Where the pointer was before the finger came down. */
  private var pointerX = 0f
  private var pointerY = 0f

  private val longPress = Runnable { onHeld() }
  private val edgePan = Runnable { panAtEdge() }
  private val momentum = Glide(view) { dx, dy -> scroll(dx, dy) }

  fun stop() {
    momentum.stop()
    picture.hold()
  }

  fun onTouch(e: MotionEvent) {
    if (e.actionMasked == MotionEvent.ACTION_DOWN) {
      velocity?.recycle()
      velocity = VelocityTracker.obtain()
    }
    velocity?.addMovement(e)
    when (e.actionMasked) {
      MotionEvent.ACTION_DOWN -> down(e)
      MotionEvent.ACTION_POINTER_DOWN -> fingerAdded(e)
      MotionEvent.ACTION_MOVE -> moved(e)
      MotionEvent.ACTION_POINTER_UP -> if (e.cancelled) cancel() else fingerLifted(e)
      MotionEvent.ACTION_UP -> if (e.cancelled) cancel() else up(e)
      MotionEvent.ACTION_CANCEL -> cancel()
    }
    if (e.actionMasked == MotionEvent.ACTION_UP || e.actionMasked == MotionEvent.ACTION_CANCEL) {
      velocity?.recycle()
      velocity = null
      state = State.IDLE
      pointer.hiddenByFinger = false
    }
  }

  private fun down(e: MotionEvent) {
    val wasGliding = momentum.stop() or picture.hold()
    direct = !settings.trackpad || e.getToolType(0) == MotionEvent.TOOL_TYPE_STYLUS
    fingerId = e.getPointerId(0)
    downAt = e.eventTime
    start(e.x, e.y, e.eventTime)
    pointerX = pointer.x
    pointerY = pointer.y
    // A finger that stops a movement means only that.
    tapAllowed = !wasGliding
    val again = e.eventTime - clickedAt < DOUBLE_TAP_MS && hypot(e.x - clickX, e.y - clickY) < DOUBLE_TAP_DP * density
    dragWaits = !direct && again
    state = State.TAP
    pointer.hiddenByFinger = direct
    if (direct || dragWaits) {
      view.postDelayed(longPress, if (direct) ViewConfiguration.getLongPressTimeout().toLong() else HOLD_TO_DRAG_MS)
    }
  }

  private fun start(x: Float, y: Float, at: Long) {
    startX = x
    startY = y
    lastX = x
    lastY = y
    lastAt = at
    speed = 0f
  }

  private fun onHeld() {
    if (state != State.TAP) return
    if (dragWaits) return startDrag()
    if (!picture.viewport.contains(startX, startY)) return
    state = State.LONG_PRESS
    actions.hapticStrong()
  }

  private fun fingerAdded(e: MotionEvent) {
    view.removeCallbacks(longPress)
    when (state) {
      State.TAP, State.LONG_PRESS, State.MOVE, State.PAN -> {
        tapAllowed = tapAllowed && (state == State.TAP || state == State.MOVE)
        // The pointer moved a little before the second finger came.
        if (state == State.MOVE && tapAllowed) restorePointer()
        state = State.TWO
        downAt = e.eventTime
        secondId = e.getPointerId(e.actionIndex)
        startPair(e)
      }
      State.TWO -> state = if (tapAllowed) State.THREE else State.DONE
      State.THREE -> state = State.DONE
      else -> Unit
    }
  }

  private fun startPair(e: MotionEvent) {
    start(e.middleX(), e.middleY(), e.eventTime)
    startSpan = e.span()
    lastSpan = startSpan
  }

  private fun moved(e: MotionEvent) {
    val finger = e.findPointerIndex(fingerId)
    if (finger < 0) return
    val pair = state == State.TWO || state == State.SCROLL || state == State.PINCH || state == State.THREE
    if (pair && e.findPointerIndex(secondId) < 0) return
    val x = if (pair) e.middleX() else e.getX(finger)
    val y = if (pair) e.middleY() else e.getY(finger)
    val distance = hypot(x - startX, y - startY)
    when (state) {
      State.TAP -> oneFingerMoved(distance)
      State.LONG_PRESS -> if (distance > slop) {
        startDrag()
        drag(x, y, e.eventTime)
      }
      State.PAN -> picture.pinch(lastX, lastY, x, y, 1f)
      State.DRAG -> drag(x, y, e.eventTime)
      State.MOVE -> {
        if (distance > slop || e.eventTime - downAt > QUICK_TAP_MS) tapAllowed = false
        if (direct) pointTo(x, y) else movePointer(x, y, e.eventTime)
      }
      State.TWO -> return twoFingersMoved(e, x, y, distance)
      State.SCROLL -> scroll(x - lastX, y - lastY)
      State.PINCH -> pinch(e, x, y)
      State.THREE -> if (distance > 2 * slop) state = State.DONE
      else -> return
    }
    lastX = x
    lastY = y
    lastAt = e.eventTime
  }

  private fun oneFingerMoved(distance: Float) {
    if (!direct) {
      if (dragWaits) {
        if (distance > slop / 2) startDrag()
      } else if (distance > MOVE_SLOP_DP * density) {
        state = State.MOVE
      }
      return
    }
    if (distance <= slop) return
    tapAllowed = false
    view.removeCallbacks(longPress)
    state = when {
      picture.viewport.movable -> State.PAN
      picture.viewport.contains(startX, startY) -> State.MOVE
      else -> State.DONE
    }
    if (state == State.MOVE) pointer.hiddenByFinger = false
  }

  private fun twoFingersMoved(e: MotionEvent, x: Float, y: Float, distance: Float) {
    val spread = abs(e.span() - startSpan)
    if (maxOf(spread, distance) <= slop) return
    tapAllowed = false
    if (spread > distance) {
      state = State.PINCH
    } else {
      state = State.SCROLL
      scrollX = abs(x - startX) > AXIS_LOCK * abs(y - startY)
      scrollY = abs(y - startY) > AXIS_LOCK * abs(x - startX)
      if (direct) pointAt(startX, startY)
    }
    lastX = x
    lastY = y
    lastSpan = e.span()
  }

  private fun pinch(e: MotionEvent, x: Float, y: Float) {
    val span = e.span()
    val factor = span / lastSpan
    lastSpan = span
    if (direct) {
      picture.pinch(lastX, lastY, x, y, factor)
    } else {
      val v = picture.viewport
      val px = v.x + pointer.x * v.width
      val py = v.y + pointer.y * v.height
      picture.pinch(px, py, px, py, factor)
    }
  }

  private fun fingerLifted(e: MotionEvent) {
    val lifted = e.getPointerId(e.actionIndex)
    when (state) {
      State.TWO -> {
        if (tapAllowed && e.eventTime - downAt < TAP_MS) rightClick(startX, startY)
        state = State.DONE
      }
      State.THREE -> {
        if (e.eventTime - downAt < TAP_MS) actions.toggleControls()
        state = State.DONE
      }
      State.SCROLL -> if (lifted == fingerId || lifted == secondId) {
        glide(momentum::start)
        state = State.DONE
      }
      State.PINCH -> if (lifted == fingerId || lifted == secondId) {
        if (direct && picture.viewport.movable) {
          if (lifted == fingerId) fingerId = secondId
          val i = e.findPointerIndex(fingerId)
          start(e.getX(i), e.getY(i), e.eventTime)
          velocity?.clear()
          state = State.PAN
        } else {
          picture.letGo()
          state = State.DONE
        }
      }
      State.PAN -> if (lifted == fingerId) {
        picture.letGo()
        state = State.DONE
      }
      State.DRAG -> if (lifted == fingerId) {
        endDrag()
        state = State.DONE
      }
      else -> Unit
    }
  }

  private fun up(e: MotionEvent) {
    view.removeCallbacks(longPress)
    when (state) {
      // A finger that rests on a trackpad doesn't click.
      State.TAP -> if (tapAllowed && (direct || e.eventTime - downAt < TAP_MS)) click(e)
      State.LONG_PRESS -> rightClick(startX, startY)
      State.MOVE -> if (tapAllowed) {
        restorePointer()
        click(e)
      }
      State.DRAG -> endDrag()
      State.PAN -> glide(picture::letGo)
      else -> Unit
    }
    picture.letGo()
  }

  fun cancel() {
    view.removeCallbacks(longPress)
    if (state == State.DRAG) endDrag()
    picture.letGo()
    state = State.DONE
  }

  private fun glide(start: (Float, Float) -> Unit) {
    val v = velocity ?: return start(0f, 0f)
    v.computeCurrentVelocity(1000, maxVelocity)
    var x = v.getXVelocity(fingerId)
    var y = v.getYVelocity(fingerId)
    if (state == State.SCROLL) {
      x = if (scrollX) (x + v.getXVelocity(secondId)) / 2 else 0f
      y = if (scrollY) (y + v.getYVelocity(secondId)) / 2 else 0f
    }
    if (hypot(x, y) < minVelocity) start(0f, 0f) else start(x, y)
  }

  private fun click(e: MotionEvent) {
    val again = e.eventTime - clickedAt < DOUBLE_TAP_MS && hypot(startX - clickX, startY - clickY) < SNAP_DP * density
    if (direct) {
      if (again) movePointerTo(clickU, clickV) else if (!pointAt(startX, startY)) return
    }
    input.click(if (e.isStylusButtonPressed) Button.RIGHT else Button.LEFT)
    actions.hapticClick()
    clickedAt = e.eventTime
    if (direct && again) return
    clickX = startX
    clickY = startY
    clickU = pointer.x
    clickV = pointer.y
  }

  private fun rightClick(x: Float, y: Float) {
    if (direct && !pointAt(x, y)) return
    input.click(Button.RIGHT)
    if (state != State.LONG_PRESS) actions.hapticStrong()
  }

  private fun startDrag() {
    if (direct && !pointAt(startX, startY)) {
      state = State.DONE
      return
    }
    if (state != State.LONG_PRESS) actions.hapticStrong()
    state = State.DRAG
    pointer.hiddenByFinger = false
    input.button(Button.LEFT, true)
    if (direct) view.postOnAnimation(edgePan)
  }

  private fun drag(x: Float, y: Float, at: Long) {
    if (state != State.DRAG) return
    if (direct) pointTo(x, y) else movePointer(x, y, at)
  }

  private fun pointTo(x: Float, y: Float) = movePointerTo(picture.viewport.pictureX(x), picture.viewport.pictureY(y))

  private fun endDrag() {
    view.removeCallbacks(edgePan)
    input.button(Button.LEFT, false)
    clickedAt = 0
  }

  /** Dragging at the edge of a zoomed picture brings in what is beyond it. */
  private fun panAtEdge() {
    if (state != State.DRAG) return
    val v = picture.viewport
    if (v.movable) {
      val dx = edge(lastX, v.area[0], v.area[2])
      val dy = edge(lastY, v.area[1], v.area[3])
      if (dx != 0f || dy != 0f) {
        picture.shift(dx, dy)
        drag(lastX, lastY, lastAt)
      }
    }
    view.postOnAnimation(edgePan)
  }

  private fun edge(at: Float, from: Float, to: Float): Float {
    val zone = EDGE_DP * density
    return (maxOf(from + zone - at, 0f) - maxOf(at - (to - zone), 0f)).coerceIn(-zone, zone) * EDGE_SPEED
  }

  /** Moves the pointer the way a trackpad does: exact when slow, far when fast. */
  private fun movePointer(x: Float, y: Float, at: Long) {
    val dx = x - lastX
    val dy = y - lastY
    val ms = (at - lastAt).coerceIn(1, 100)
    speed += (hypot(dx, dy) / density / ms - speed) * SPEED_SMOOTHING
    val gain = (SLOW_GAIN + (FAST_GAIN - SLOW_GAIN) * (1 - exp(-speed * speed / (2 * FAST * FAST)))) * settings.pointerSpeed
    val v = picture.viewport
    movePointerTo(pointer.x + dx * gain / v.width, pointer.y + dy * gain / v.height)
    picture.follow()
  }

  private fun restorePointer() {
    movePointerTo(pointerX, pointerY)
    picture.follow()
  }

  private fun movePointerTo(x: Float, y: Float) {
    pointer.moveTo(x, y)
    pointer.place(picture.viewport)
    input.move(pointer.x, pointer.y)
  }

  /** Moves the pointer under a finger. False beside the picture. */
  private fun pointAt(x: Float, y: Float): Boolean {
    val v = picture.viewport
    if (!v.contains(x, y)) return false
    pointTo(x, y)
    return true
  }

  /** The content follows the fingers, whatever the size of the picture. */
  private fun scroll(dx: Float, dy: Float) {
    val pointsPerDp = input.remotePoints(picture.viewport.pictureWidth) / picture.viewport.width * density
    val gain = pointsPerDp.coerceIn(1f, MAX_SCROLL_GAIN) / density * settings.scrollSpeed
    val direction = if (settings.naturalScrolling) -gain else gain
    input.wheel(if (scrollX) dx * direction else 0f, if (scrollY) dy * direction else 0f)
  }

  /** Near the edge counts as on it: corners and menu bars are hard to hit. */
  private fun Viewport.contains(viewX: Float, viewY: Float): Boolean {
    val near = NEAR_DP * density
    return viewX in x - near..x + width + near && viewY in y - near..y + height + near
  }

  private fun MotionEvent.middleX() = (getX(findPointerIndex(fingerId)) + getX(findPointerIndex(secondId))) / 2
  private fun MotionEvent.middleY() = (getY(findPointerIndex(fingerId)) + getY(findPointerIndex(secondId))) / 2

  private fun MotionEvent.span(): Float {
    val a = findPointerIndex(fingerId)
    val b = findPointerIndex(secondId)
    return maxOf(hypot(getX(a) - getX(b), getY(a) - getY(b)), MIN_SPAN_DP * density)
  }

  private val MotionEvent.cancelled get() = flags and MotionEvent.FLAG_CANCELED != 0
  private val MotionEvent.isStylusButtonPressed get() = buttonState and MotionEvent.BUTTON_STYLUS_PRIMARY != 0

  private companion object {
    const val TAP_MS = 350L
    const val QUICK_TAP_MS = 180L
    const val DOUBLE_TAP_MS = 400L
    const val DOUBLE_TAP_DP = 48f
    const val SNAP_DP = 20f
    const val HOLD_TO_DRAG_MS = 250L
    const val MOVE_SLOP_DP = 2.5f
    const val NEAR_DP = 20f
    const val MIN_SPAN_DP = 24f
    const val MIN_GLIDE_DP = 120f
    const val AXIS_LOCK = 0.4f
    const val MAX_SCROLL_GAIN = 4f
    const val EDGE_DP = 36f
    const val EDGE_SPEED = 0.25f

    /** Pointer speed: finger speeds in dp per ms. */
    const val SLOW_GAIN = 0.65f
    const val FAST_GAIN = 2.8f
    const val FAST = 0.55f
    const val SPEED_SMOOTHING = 0.4f
  }
}
