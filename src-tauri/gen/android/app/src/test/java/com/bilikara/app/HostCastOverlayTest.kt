// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import com.bilikara.app.HostCastCompositor.Changes
import com.bilikara.app.HostCastCompositor.Countdown
import com.bilikara.app.HostCastCompositor.Patch
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** The parts of the overlay hand-over that need no codec and no GPU. */
class HostCastOverlayTest {
  private fun patch(rects: IntArray, visible: IntArray = rects): Patch {
    val pixels = rects.indices.step(4).sumOf { rects[it + 2] * rects[it + 3] * 4 }
    return Patch(320, 180, rects, ByteArray(pixels), visible)
  }

  @Test fun regionsMustLieInsideThePictureAndMatchTheirPixels() {
    patch(intArrayOf(0, 0, 320, 180))
    patch(intArrayOf(318, 178, 2, 2))
    patch(intArrayOf())
    for (bad in listOf(
      intArrayOf(0, 0, 322, 180), intArrayOf(-2, 0, 4, 4), intArrayOf(2, 0, 320, 2), intArrayOf(0, 180, 2, 2),
      intArrayOf(0, 0, 0, 2), intArrayOf(0, 0, 2), IntArray(9 * 4) { 2 }, intArrayOf(Int.MAX_VALUE, 0, 2, 2),
    )) {
      assertThrows(IllegalArgumentException::class.java) { Patch(320, 180, bad, ByteArray(0), intArrayOf()) }
      assertThrows(IllegalArgumentException::class.java) { Patch(320, 180, intArrayOf(), ByteArray(0), bad) }
    }
    assertThrows(IllegalArgumentException::class.java) {
      Patch(320, 180, intArrayOf(0, 0, 2, 2), ByteArray(15), intArrayOf())
    }
  }

  /** Rasterizes the triangles like a GPU does, at pixel centers. */
  @Test fun everyVisiblePixelIsDrawnOnceWithItsOwnTexel() {
    for ((width, height) in listOf(320 to 180, 1920 to 1080)) {
      val visible = intArrayOf(10, 4, 6, 8, width - 4, height - 2, 4, 2, 0, height - 12, 12, 6)
      val vertices = Patch(width, height, intArrayOf(), ByteArray(0), visible).vertices()
      assertEquals(visible.size / 4 * 6 * 4, vertices.size)
      val drawn = HashMap<Pair<Int, Int>, Int>()
      for (triangle in vertices.indices step 12) {
        val corners = (0 until 3).map { vertices.slice(triangle + it * 4 until triangle + it * 4 + 4) }
        // Window coordinates count from the bottom.
        val xs = corners.map { (it[0] + 1) / 2 * width }
        val ys = corners.map { (1 - it[1]) / 2 * height }
        fun edge(a: Int, b: Int, x: Float, y: Float) = (xs[b] - xs[a]) * (y - ys[a]) - (ys[b] - ys[a]) * (x - xs[a])
        val area = edge(0, 1, xs[2], ys[2])
        for (y in Math.round(ys.min()) until Math.round(ys.max())) for (x in Math.round(xs.min()) until Math.round(xs.max())) {
          val weights = listOf(1 to 2, 2 to 0, 0 to 1).map { (a, b) -> edge(a, b, x + .5f, y + .5f) / area }
          // A center on the shared diagonal belongs to one of the two triangles.
          val inside = weights.all { it > 1e-3f } ||
            (weights.all { it > -1e-3f } && triangle % 24 == 0)
          if (!inside) continue
          drawn.merge(x to y, 1, Int::plus)
          val u = weights.zip(corners).sumOf { (weight, corner) -> (weight * corner[2]).toDouble() } * width
          val v = weights.zip(corners).sumOf { (weight, corner) -> (weight * corner[3]).toDouble() } * height
          assertEquals("column $x", x + .5, u, .1)
          assertEquals("row $y", y + .5, v, .1)
        }
      }
      val expected = HashSet<Pair<Int, Int>>()
      for (i in visible.indices step 4) {
        for (y in visible[i + 1] until visible[i + 1] + visible[i + 3]) {
          for (x in visible[i] until visible[i] + visible[i + 2]) expected.add(x to y)
        }
      }
      assertEquals(expected, drawn.keys)
      assertTrue("once", drawn.values.all { it == 1 })
    }
  }

  @Test fun atMostOneChangeWaitsAndTakingItBackKeepsTheCountdown() {
    val changes = Changes()
    assertNull(changes.take())
    assertFalse(changes.recall())
    val first = patch(intArrayOf(0, 0, 2, 2))
    val countdown = Countdown(1_000_000, 1_000_000, 8, 8, 4, 4, ByteArray(2 * 64))
    changes.put(first, countdown)
    // Its pixels are relative to it: a second one would lose the first.
    assertThrows(IllegalStateException::class.java) { changes.put(first, null) }
    assertTrue(changes.recall())
    assertFalse(changes.recall())
    val both = patch(intArrayOf(0, 0, 4, 2))
    changes.put(both, null)
    val taken = changes.take()!!
    assertSame(both, taken.patch)
    assertSame(countdown, taken.countdown)
    assertFalse("drawn, so no longer taken back", changes.recall())
    assertNull(changes.take())
  }

  @Test fun theCountdownIsRepaintedOnlyWhenAChangeReachesIt() {
    val card = Countdown(400_000, 250_000, 100, 60, 8, 8, ByteArray(2 * 8 * 8 * 4))
    assertEquals(256, card.size)
    assertTrue(patch(intArrayOf(0, 0, 320, 180)).touches(card))
    assertTrue(patch(intArrayOf(0, 0, 2, 2, 106, 66, 2, 2)).touches(card))
    for (beside in listOf(
      intArrayOf(92, 60, 8, 8), intArrayOf(108, 60, 8, 8), intArrayOf(100, 52, 8, 8), intArrayOf(100, 68, 8, 8),
    )) assertFalse(patch(beside).touches(card))
    // Only what changed counts, not what is visible.
    assertFalse(patch(intArrayOf(), intArrayOf(0, 0, 320, 180)).touches(card))
    assertArrayEquals(
      intArrayOf(-1, 0, 0, 1, 1),
      longArrayOf(399_999, 400_000, 649_999, 650_000, 9_000_000).map(card::indexAt).toIntArray(),
    )
  }
}
