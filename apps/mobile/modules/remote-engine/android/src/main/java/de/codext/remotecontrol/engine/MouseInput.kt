package de.codext.remotecontrol.engine

import android.os.Build
import android.view.InputDevice
import android.view.MotionEvent

/** A mouse, the trackpad of a tablet's keyboard or a pen above the screen. */
internal class MouseInput(
  private val picture: Picture,
  private val pointer: Pointer,
  private val input: InputSender,
  private val settings: Settings,
) {
  private var swiping = false
  private var lastX = 0f
  private var lastY = 0f

  fun handles(e: MotionEvent) = e.isFromSource(InputDevice.SOURCE_MOUSE)

  fun onHover(e: MotionEvent) {
    if (e.actionMasked != MotionEvent.ACTION_HOVER_EXIT) point(e)
  }

  /** Wheels and buttons. False when it is something else. */
  fun onGenericMotion(e: MotionEvent): Boolean {
    when (e.actionMasked) {
      MotionEvent.ACTION_SCROLL -> {
        point(e)
        wheel(e.getAxisValue(MotionEvent.AXIS_HSCROLL) * NOTCH, -e.getAxisValue(MotionEvent.AXIS_VSCROLL) * NOTCH)
      }
      MotionEvent.ACTION_BUTTON_PRESS, MotionEvent.ACTION_BUTTON_RELEASE -> syncButtons(e)
      else -> return false
    }
    return true
  }

  fun onTouch(e: MotionEvent) {
    when (e.actionMasked) {
      MotionEvent.ACTION_DOWN -> {
        // Two fingers on a trackpad arrive as a pressed mouse without a button.
        swiping = e.buttonState == 0
        if (swiping) point(e) else syncButtons(e)
      }
      MotionEvent.ACTION_MOVE -> if (swiping) swipe(e) else syncButtons(e)
      MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> {
        if (swiping) picture.letGo() else releaseButtons()
        swiping = false
      }
    }
    lastX = e.x
    lastY = e.y
  }

  private fun swipe(e: MotionEvent) {
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
      if (e.classification == MotionEvent.CLASSIFICATION_PINCH) {
        val factor = e.getAxisValue(MotionEvent.AXIS_GESTURE_PINCH_SCALE_FACTOR)
        if (factor > 0) picture.pinch(e.x, e.y, e.x, e.y, factor)
        return
      }
      if (e.classification == MotionEvent.CLASSIFICATION_TWO_FINGER_SWIPE) {
        val x = e.getAxisValue(MotionEvent.AXIS_GESTURE_SCROLL_X_DISTANCE)
        val y = e.getAxisValue(MotionEvent.AXIS_GESTURE_SCROLL_Y_DISTANCE)
        return wheel(x, y)
      }
    }
    wheel(lastX - e.x, lastY - e.y)
  }

  /** The system already applied its own scroll direction. */
  private fun wheel(dx: Float, dy: Float) = input.wheel(dx * settings.scrollSpeed, dy * settings.scrollSpeed)

  private fun syncButtons(e: MotionEvent) {
    val inside = point(e)
    for ((bit, button) in BUTTONS) {
      val down = e.buttonState and bit != 0
      if (!down || inside) input.button(button, down)
    }
  }

  private fun releaseButtons() = BUTTONS.forEach { (_, button) -> input.button(button, false) }

  private fun point(e: MotionEvent): Boolean {
    val v = picture.viewport
    val x = v.pictureX(e.x)
    val y = v.pictureY(e.y)
    val inside = x in 0f..1f && y in 0f..1f
    if (inside || input.holding) {
      pointer.moveTo(x, y)
      pointer.place(v)
      input.move(pointer.x, pointer.y)
    }
    return inside
  }

  private companion object {
    const val NOTCH = 100f
    val BUTTONS = listOf(
      MotionEvent.BUTTON_PRIMARY to Button.LEFT,
      MotionEvent.BUTTON_SECONDARY to Button.RIGHT,
      MotionEvent.BUTTON_TERTIARY to Button.MIDDLE,
      MotionEvent.BUTTON_BACK to Button.BACK,
      MotionEvent.BUTTON_FORWARD to Button.FORWARD,
    )
  }
}
