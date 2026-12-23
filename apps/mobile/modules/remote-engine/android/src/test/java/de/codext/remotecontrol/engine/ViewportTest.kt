package de.codext.remotecontrol.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class ViewportTest {
  private val v = Viewport().apply {
    pictureWidth = 1600f
    pictureHeight = 900f
    floatArrayOf(0f, 0f, 800f, 1000f).copyInto(area)
    place(elastic = false)
  }

  @Test
  fun fitsAndCentres() {
    assertEquals(800f, v.width, 0.01f)
    assertEquals(450f, v.height, 0.01f)
    assertEquals(275f, v.y, 0.01f)
  }

  @Test
  fun thePointUnderTheFingersStaysThere() {
    val before = v.pictureX(200f)
    v.pinch(200f, 500f, 200f, 500f, 3f)
    v.place(elastic = true)
    assertEquals(before, v.pictureX(200f), 0.001f)
    assertEquals(0.5f, v.pictureY(500f), 0.001f)
  }

  @Test
  fun panningStopsAtTheEdges() {
    v.pinch(400f, 500f, 400f, 500f, 4f)
    v.pinch(0f, 0f, 9000f, 0f, 1f)
    v.place(elastic = false)
    assertEquals(0f, v.x, 0.01f)
    v.pinch(0f, 0f, -9000f, 0f, 1f)
    v.place(elastic = false)
    assertEquals(800f, v.x + v.width, 0.01f)
  }

  @Test
  fun zoomStaysWithinItsLimits() {
    v.pinch(400f, 500f, 400f, 500f, 0.5f)
    v.place(elastic = false)
    assertEquals(1f, v.zoom, 0f)
    repeat(5) { v.pinch(400f, 500f, 400f, 500f, 3f) }
    v.place(elastic = false)
    assertEquals(Viewport.MAX_ZOOM, v.zoom, 0f)
  }

  @Test
  fun rotatingKeepsTheCentre() {
    v.pinch(100f, 400f, 100f, 400f, 4f)
    v.place(elastic = false)
    val centre = v.pictureX(400f)
    floatArrayOf(0f, 0f, 1000f, 800f).copyInto(v.area)
    v.place(elastic = false)
    assertEquals(centre, v.pictureX(500f), 0.001f)
  }

  @Test
  fun followingBringsThePointerIntoSight() {
    v.pinch(400f, 500f, 400f, 500f, 6f)
    v.place(elastic = false)
    v.follow(0.95f, 0.5f, 60f)
    v.place(elastic = false)
    assertTrue(v.x + 0.95f * v.width <= 741f)
  }
}
