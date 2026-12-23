package de.codext.remotecontrol.engine

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ViewportTest {
  private val v = Viewport().apply {
    pictureWidth = 1600f
    pictureHeight = 900f
    floatArrayOf(0f, 0f, 800f, 1000f).copyInto(area)
    fitBottom = 1000f
    place(elastic = false)
  }

  @Test
  fun fitsAndCentres() {
    assertEquals(800f, v.width, 0.01f)
    assertEquals(450f, v.height, 0.01f)
    assertEquals(275f, v.y, 0.01f)
  }

  @Test
  fun portraitPutsItAtTheTop() {
    v.topAligned = true
    v.area[1] = 90f
    v.place(elastic = false)
    assertEquals(90f, v.y, 0.01f)
    assertFalse(v.movable)
  }

  @Test
  fun outgrowingTheAreaMakesNoJump() {
    v.topAligned = true
    v.place(elastic = false)
    var grown = 0
    repeat(60) {
      val (top, tall) = v.y to v.height
      v.pinch(400f, 200f, 400f, 200f, 1.02f)
      v.place(elastic = true)
      if (v.height > 1000f) grown++
      assertEquals("step $it", top, v.y, (v.height - tall) / 2)
    }
    assertTrue(grown in 1..59)
  }

  @Test
  fun typingInLandscapeKeepsTheSizeAndShowsThePointer() {
    floatArrayOf(0f, 0f, 1600f, 900f).copyInto(v.area)
    v.fitBottom = 900f
    v.place(elastic = false)
    v.area[3] = 300f
    v.place(elastic = false)
    assertEquals(900f, v.height, 0.01f)
    assertTrue(v.movable)
    v.follow(0.5f, 0.9f, 60f)
    v.place(elastic = false)
    assertEquals(240f, v.y + 0.9f * v.height, 0.5f)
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
    v.fitBottom = 800f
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
