package de.codext.remotecontrol.engine

import android.view.View
import android.widget.OverScroller

/** Motion that goes on after the fingers left, as in every Android list. */
internal class Glide(private val view: View, private val onMove: (dx: Float, dy: Float) -> Unit) : Runnable {
  private val scroller = OverScroller(view.context)
  private var x = 0
  private var y = 0

  fun start(velocityX: Float, velocityY: Float) {
    stop()
    x = 0
    y = 0
    scroller.fling(0, 0, velocityX.toInt(), velocityY.toInt(), -FAR, FAR, -FAR, FAR)
    view.postOnAnimation(this)
  }

  /** True when it was still moving. */
  fun stop(): Boolean {
    val moving = !scroller.isFinished
    scroller.forceFinished(true)
    view.removeCallbacks(this)
    return moving
  }

  override fun run() {
    if (!scroller.computeScrollOffset()) return
    val dx = scroller.currX - x
    val dy = scroller.currY - y
    x = scroller.currX
    y = scroller.currY
    if (dx != 0 || dy != 0) onMove(dx.toFloat(), dy.toFloat())
    view.postOnAnimation(this)
  }

  private companion object {
    const val FAR = 1_000_000
  }
}
