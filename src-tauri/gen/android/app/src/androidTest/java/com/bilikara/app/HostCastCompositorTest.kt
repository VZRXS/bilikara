// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.graphics.PixelFormat
import android.media.ImageReader
import android.opengl.EGL14
import android.opengl.GLES20
import android.os.Handler
import android.os.HandlerThread
import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/**
 * The composited cast's device pipeline: MediaCodec decode, GLES overlay and
 * MediaCodec H.264 encode, driven the way Rust drives it over JNI.
 *
 * Asset `compositor-source.mp4`: 320x180 blue, a white 40x40 box at (260,120),
 * 30 fps, 90 frames, H.264 Main, GOP 30 (FFmpeg lavfi + libx264, test-only).
 * The encoded streams are left in the app's external files directory as
 * `compositor-output.h264`, `compositor-hold.h264` and `compositor-blank.h264`
 * for an outside decoder to check the pixels.
 */
@RunWith(AndroidJUnit4::class)
class HostCastCompositorTest {
  private val width = 320
  private val height = 180

  private fun source(): File {
    val instrumentation = InstrumentationRegistry.getInstrumentation()
    val file = File(instrumentation.targetContext.cacheDir, "compositor-source.mp4")
    instrumentation.context.assets.open("compositor-source.mp4").use { input ->
      file.outputStream().use { input.copyTo(it) }
    }
    return file
  }

  /** The first usable components in the platform's order, by role. */
  private fun components(path: String, source: Int, width: Int, height: Int, fps: Int, bits: Int): Map<String, String> =
    HostCastCompositor.candidates(path, source, width, height, fps, 1, bits).lines().map { it.split("\t") }
      .filter { it[0] != "I" && it[7] == "1" && it[8] == "0" }
      .groupBy({ it[0] }, { it[1] }).mapValues { it.value.first() }

  private fun open(
    path: String, source: Int, startUs: Long, endUs: Long, width: Int, height: Int, fps: Int, bits: Int,
  ): Long {
    val names = components(path, source, width, height, fps, bits)
    return HostCastCompositor.open(
      path, source, startUs, endUs, width, height, fps, 1, bits, names["D"].orEmpty(), names.getValue("E"))
  }

  /** What Rust sends first: the whole picture is new. */
  private fun setWhole(id: Long, rgba: ByteArray) {
    val all = intArrayOf(0, 0, width, height)
    HostCastCompositor.setOverlay(id, all, rgba, all, 0, 0, null, null)
  }

  private class Unit(val flags: Int, val pts: Long, val dts: Long, val data: ByteArray)

  private fun next(id: Long, deadline: Long): Unit {
    while (System.nanoTime() < deadline) {
      val packed = HostCastCompositor.next(id, 200) ?: continue
      val buffer = ByteBuffer.wrap(packed)
      val flags = buffer.get().toInt()
      return Unit(flags, buffer.long, buffer.long, packed.copyOfRange(17, packed.size))
    }
    fail("compositor stalled")
    throw IllegalStateException()
  }

  private fun nal(data: ByteArray, type: Int): Boolean =
    (0 until data.size - 3).any {
      data[it].toInt() == 0 && data[it + 1].toInt() == 0 && data[it + 2].toInt() == 1 &&
        data[it + 3].toInt() and 0x1f == type
    }

  @Test fun decodesOverlaysAndEncodesOnSurfaces() {
    // Two seconds from the start of a three-second source at a 30 fps cap.
    val id = open(
      source().path, HostCastCompositor.SOURCE_PLAY, 0, 2_000_000, width, height, 30, 1_000_000)
    val overlay = ByteArray(width * height * 4)
    for (y in 10 until 50) for (x in 10 until 50) {
      val i = (y * width + x) * 4
      overlay[i] = 255.toByte()
      overlay[i + 3] = 255.toByte()
    }
    setWhole(id, overlay)
    val stream = ByteArrayOutputStream()
    val deadline = System.nanoTime() + 60_000_000_000
    var units = 0
    var keys = 0
    var last = Long.MIN_VALUE
    while (true) {
      val unit = next(id, deadline)
      if (unit.flags and 2 != 0) break
      val key = unit.flags and 1 != 0
      if (units == 0) assertTrue("first unit is a key frame", key)
      if (key) {
        keys++
        assertTrue("SPS before every key frame", nal(unit.data, 7))
        assertTrue("PPS before every key frame", nal(unit.data, 8))
      }
      assertTrue("increasing presentation times", unit.pts > last)
      assertEquals("no B-frames: decode time equals presentation time", unit.pts, unit.dts)
      assertTrue(unit.pts in 0 until 2_000_000)
      last = unit.pts
      stream.write(unit.data)
      units++
    }
    val facts = HostCastCompositor.facts(id)
    assertTrue("released", HostCastCompositor.close(id))
    val names = components(source().path, HostCastCompositor.SOURCE_PLAY, width, height, 30, 1_000_000)
    Log.i("HostCastCompositorTest", "components=$names units=$units keys=$keys last=$last")
    assertEquals(units.toLong(), facts[HostCastCompositor.Telemetry.FRAMES])
    assertEquals(units.toLong(), facts[HostCastCompositor.Telemetry.PACKETS])
    assertEquals(1, facts[HostCastCompositor.Telemetry.OVERLAYS])
    assertTrue(facts[HostCastCompositor.Telemetry.FIRST_DECODED] > 0)
    assertEquals(1, facts[HostCastCompositor.Telemetry.UPLOADS])
    // Codecs may round a surface timestamp by a microsecond.
    assertTrue(kotlin.math.abs(last - facts[HostCastCompositor.Telemetry.SENT_PTS]) <= 1)
    assertTrue(facts[HostCastCompositor.Telemetry.DECODED_PTS] >= last - 1)
    assertTrue("each unit is copied out and packed",
      facts[HostCastCompositor.Telemetry.ENCODED_COPIES] >= 2 * units)
    assertTrue("stage samples", facts.size > HostCastCompositor.Telemetry.TOTALS + 1)
    assertTrue("about 60 frames, got $units", units in 55..61)
    assertTrue("one-second GOP, got $keys keys", keys >= 2)
    val directory = InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)
    assertNotNull(directory)
    File(directory, "compositor-output.h264").writeBytes(stream.toByteArray())
  }

  /** A missing component fails by name and leaves its peers usable. */
  @Test fun namedComponentsFailTypedAndTheNextOneStillStarts() {
    val path = source().path
    val names = components(path, HostCastCompositor.SOURCE_PLAY, width, height, 30, 1_000_000)
    for ((decoder, encoder, side) in listOf(
      Triple(names.getValue("D"), "c2.bilikara.missing.encoder", "encoder"),
      Triple("c2.bilikara.missing.decoder", names.getValue("E"), "decoder"),
    )) {
      val id = HostCastCompositor.open(
        path, HostCastCompositor.SOURCE_PLAY, 0, 1_000_000, width, height, 30, 1, 1_000_000, decoder, encoder)
      try {
        next(id, System.nanoTime() + 10_000_000_000)
        fail("a missing component produced output")
      } catch (error: IllegalStateException) {
        val text = error.message.orEmpty()
        assertTrue(text, text.startsWith("codec-failure|initialization|$side|c2.bilikara.missing.$side|"))
      } finally {
        assertTrue(HostCastCompositor.close(id))
      }
    }
    val id = open(path, HostCastCompositor.SOURCE_PLAY, 0, 1_000_000, width, height, 30, 1_000_000)
    assertTrue(next(id, System.nanoTime() + 30_000_000_000).flags and 1 != 0)
    assertTrue(HostCastCompositor.close(id))
  }

  /** Every unit until the end flag; checks the grid and parameter sets. */
  private fun drain(id: Long, name: String, expectedStart: Long, fps: Long): Int {
    val stream = ByteArrayOutputStream()
    val deadline = System.nanoTime() + 60_000_000_000
    var units = 0
    while (true) {
      val unit = next(id, deadline)
      if (unit.flags and 2 != 0) break
      if (units == 0) assertTrue("first unit is a key frame", unit.flags and 1 != 0)
      if (unit.flags and 1 != 0) assertTrue("SPS before every key frame", nal(unit.data, 7))
      assertEquals("frame grid", expectedStart + units * 1_000_000L / fps, unit.pts)
      stream.write(unit.data)
      units++
    }
    HostCastCompositor.close(id)
    val directory = InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)
    File(directory, name).writeBytes(stream.toByteArray())
    return units
  }

  @Test fun glBuffersAreDirectNativeAndReusableAcrossCountdownBands() {
    val buffers = HostCastCompositor.GlBuffers()
    val native = ByteOrder.nativeOrder()
    assertTrue(buffers.quad.isDirect)
    assertEquals(native, buffers.quad.order())
    assertTrue(buffers.results.isDirect)
    assertEquals(native, buffers.results.order())
    val values = FloatArray(16) { it.toFloat() }
    val matrix = buffers.transform(values)
    assertTrue(matrix.isDirect)
    assertEquals(native, matrix.order())
    assertEquals(16, matrix.remaining())
    assertEquals(15f, matrix.get(15), 0f)
    assertSame(matrix, buffers.transform(values))

    val rgba = ByteArray(width * height * 4) { (it % 113).toByte() }
    val pixels = buffers.stage(rgba, 0, rgba.size)
    fun checkPixels(data: ByteBuffer, expected: ByteArray) {
      assertTrue(data.isDirect)
      assertEquals(native, data.order())
      assertSame(pixels, data)
      assertEquals(0, data.position())
      assertEquals(expected.size, data.remaining())
      assertArrayEquals(expected, ByteArray(data.remaining()).also { data.get(it) })
    }
    checkPixels(pixels, rgba)
    val part = 40 * 8 * 4
    for (i in listOf(0, 1, 28, 0)) {
      checkPixels(buffers.stage(rgba, i * part, part), rgba.copyOfRange(i * part, (i + 1) * part))
    }
    // A larger upload must expand the limit again after a short one.
    checkPixels(buffers.stage(rgba, 0, rgba.size), rgba)
  }

  /**
   * Regional updates against the whole overlay they add up to, read back from
   * the GPU: shown, moved, joined, gone, and shown elsewhere.
   */
  @Test fun regionalUpdatesDrawExactlyTheWholeOverlay() {
    for ((width, height) in listOf(320 to 180, 1920 to 1080)) {
      val reader = ImageReader.newInstance(width, height, PixelFormat.RGBA_8888, 2)
      val telemetry = HostCastCompositor.Telemetry()
      val gl = HostCastCompositor.Gl(width, height, telemetry)
      try {
        gl.connect(reader.surface)
        val whole = ByteArray(width * height * 4)
        /** Every texel differs from its neighbors, premultiplied. */
        fun paint(x: Int, y: Int, columns: Int, rows: Int, alpha: Int) {
          for (row in y until y + rows) for (column in x until x + columns) {
            val i = (row * width + column) * 4
            whole[i] = (column % (alpha + 1)).toByte()
            whole[i + 1] = (row % (alpha + 1)).toByte()
            whole[i + 2] = ((column / 7 + row) % (alpha + 1)).toByte()
            whole[i + 3] = alpha.toByte()
          }
        }
        fun step(name: String, rects: IntArray, visible: IntArray) {
          val pixels = ByteArrayOutputStream()
          for (i in rects.indices step 4) for (row in rects[i + 1] until rects[i + 1] + rects[i + 3]) {
            pixels.write(whole, (row * width + rects[i]) * 4, rects[i + 2] * 4)
          }
          val uploads = telemetry.take()[HostCastCompositor.Telemetry.UPLOADS]
          gl.overlay(HostCastCompositor.Patch(width, height, rects, pixels.toByteArray(), visible))
          assertEquals(name, rects.size / 4L, telemetry.take()[HostCastCompositor.Telemetry.UPLOADS] - uploads)
          gl.drawBlank()
          val read = ByteBuffer.allocateDirect(whole.size).order(ByteOrder.nativeOrder())
          GLES20.glReadPixels(0, 0, width, height, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, read)
          assertEquals(name, GLES20.GL_NO_ERROR, GLES20.glGetError())
          for (y in 0 until height) for (x in 0 until width) for (channel in 0 until 3) {
            // Over opaque black a premultiplied color stays as it is.
            val expected = whole[(y * width + x) * 4 + channel]
            val actual = read.get(((height - 1 - y) * width + x) * 4 + channel)
            if (actual != expected) fail("$name ${width}x$height at $x,$y channel $channel: $actual, not $expected")
          }
        }
        step("nothing yet", intArrayOf(), intArrayOf())
        paint(10, 12, 40, 20, 255)
        paint(width - 62, height - 40, 60, 30, 255)
        val toast = intArrayOf(10, 12, 40, 20)
        val card = intArrayOf(width - 62, height - 40, 60, 30)
        step("two notices", toast + card, toast + card)
        paint(10, 12, 40, 20, 0)
        paint(10, 6, 40, 20, 128)
        step("moved and faded", intArrayOf(10, 6, 40, 26), intArrayOf(10, 6, 40, 20) + card)
        paint(60, 40, 20, 20, 200)
        // The joined area holds pixels that were never uploaded.
        step("joined", intArrayOf(60, 40, 20, 20), intArrayOf(10, 6, 70, 54) + card)
        paint(10, 6, 40, 20, 0)
        paint(60, 40, 20, 20, 0)
        step("one gone", intArrayOf(10, 6, 40, 20, 60, 40, 20, 20), card)
        // Drawing everything would show any pixel left behind in the texture.
        step("nothing stale", intArrayOf(), intArrayOf(0, 0, width, height))
        paint(width - 62, height - 40, 60, 30, 0)
        step("all gone", card, intArrayOf())
      } finally {
        gl.release()
        reader.close()
      }
    }
  }

  /** A pair that fails after EGL started must not keep its context or surface. */
  @Test fun refusedSurfaceIsReleasedAndUsableAgain() {
    fun gl() = HostCastCompositor.Gl(width, height, HostCastCompositor.Telemetry())
    ImageReader.newInstance(width, height, PixelFormat.RGBA_8888, 2).use { reader ->
      val holder = gl().apply { connect(reader.surface) }
      repeat(3) {
        val refused = gl()
        try {
          refused.connect(reader.surface)
          fail("one surface accepted two producers")
        } catch (expected: IllegalStateException) {
          assertEquals("eglCreateWindowSurface", expected.message)
        } finally {
          refused.release()
        }
      }
      holder.release()
      // The buffer format is the EGL implementation's choice: only its arrival counts.
      val frames = HandlerThread("compositor-test").also { it.start() }
      val arrived = CountDownLatch(1)
      reader.setOnImageAvailableListener({ arrived.countDown() }, Handler(frames.looper))
      val next = gl().apply { connect(reader.surface) }
      next.drawBlank()
      next.present(1_000)
      assertTrue("the surface takes pictures again", arrived.await(5, TimeUnit.SECONDS))
      next.release()
      frames.quitSafely()
      assertEquals(EGL14.EGL_NO_CONTEXT, EGL14.eglGetCurrentContext())
    }
  }

  /** A board with both kinds of notice, in builds with the feature `cast-skia`. */
  private fun board(width: Int, height: Int, failAfter: Int): Long {
    val board = try {
      System.loadLibrary("bilikara_app")
      HostCastSkia.sample(width, height, failAfter)
    } catch (missing: UnsatisfiedLinkError) {
      0
    }
    assumeTrue("built without cast-skia", board != 0L)
    return board
  }

  /**
   * One scene by Skia, and by upload once Skia gave up. Nothing else than
   * [HostCastCompositor.Gl] restores the state between them: a leftover of Skia
   * shows as a black or misplaced picture here.
   */
  @Test fun skiaDrawsTheUploadedPictureAndLeavesTheContextUsable() {
    val (width, height) = 1280 to 720
    fun read(): ByteArray {
      val read = ByteBuffer.allocateDirect(width * height * 4).order(ByteOrder.nativeOrder())
      GLES20.glReadPixels(0, 0, width, height, GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, read)
      assertEquals(GLES20.GL_NO_ERROR, GLES20.glGetError())
      return ByteArray(read.remaining()).also { read.get(it) }
    }
    /** The pictures of one context, and the level that drew the last. */
    fun pictures(failAfter: Int, count: Int): Pair<List<ByteArray>, String> {
      val board = board(width, height, failAfter)
      ImageReader.newInstance(width, height, PixelFormat.RGBA_8888, 2).use { reader ->
        val gl = HostCastCompositor.Gl(width, height, HostCastCompositor.Telemetry())
        try {
          gl.connect(reader.surface)
          gl.scenes(board)
          return List(count) { gl.drawBlank(it * 33_333L); read() } to HostCastSkia.level(board)
        } finally {
          gl.release()
          HostCastSkia.release(board)
        }
      }
    }
    val (uploaded, below) = pictures(0, 2)
    assertEquals("gles2_regional", below)
    assertTrue("a notice", uploaded[0].indices.count { it % 4 != 3 && uploaded[0][it].toInt() != 0 } > 10_000)
    assertArrayEquals("kept", uploaded[0], uploaded[1])
    // Two by Skia, then the third fails half-way and is drawn again.
    val (stepped, after) = pictures(2, 4)
    assertEquals("gles2_regional", after)
    assertArrayEquals("Skia again", stepped[0], stepped[1])
    assertArrayEquals("the same picture by upload", uploaded[0], stepped[2])
    assertArrayEquals(uploaded[0], stepped[3])
    // Black behind, so nothing is blurred. Software Mesa stays within 3
    // (skia_tests.rs); a phone may compute an edge less precisely.
    val worst = uploaded[0].indices.maxOf {
      kotlin.math.abs((uploaded[0][it].toInt() and 255) - (stepped[0][it].toInt() and 255))
    }
    Log.i("HostCastCompositorTest", "skia against upload: worst=$worst")
    assertTrue("a value differs by $worst", worst <= 8)
  }

  /**
   * Skia between decoder and encoder, giving up after 20 pictures. The stream
   * has no gap; an outside decoder checks that the notices stay.
   */
  @Test fun aStreamGoesOnWithoutSkiaInTheMiddleOfASong() {
    val board = board(width, height, 20)
    val names = components(source().path, HostCastCompositor.SOURCE_PLAY, width, height, 30, 1_000_000)
    val id = HostCastCompositor.open(source().path, HostCastCompositor.SOURCE_PLAY, 0, 2_000_000,
      width, height, 30, 1, 1_000_000, names.getValue("D"), names.getValue("E"), board)
    val stream = ByteArrayOutputStream()
    val deadline = System.nanoTime() + 60_000_000_000
    var units = 0
    while (true) {
      val unit = next(id, deadline)
      if (unit.flags and 2 != 0) break
      assertEquals("no upload was refused", 0, unit.flags and 4)
      stream.write(unit.data)
      units++
    }
    val facts = HostCastCompositor.facts(id)
    assertTrue("released", HostCastCompositor.close(id))
    assertEquals("gles2_regional", HostCastSkia.level(board))
    HostCastSkia.release(board)
    assertTrue("about 60 frames, got $units", units in 55..61)
    assertEquals("one scene, uploaded once", 1, facts[HostCastCompositor.Telemetry.OVERLAYS])
    val directory = InstrumentationRegistry.getInstrumentation().targetContext.getExternalFilesDir(null)
    File(directory, "compositor-skia.h264").writeBytes(stream.toByteArray())
  }

  @Test fun blankCountdownUploadsTwoSecondsOnTheEncoderSurface() {
    val blank = open(
      "", HostCastCompositor.SOURCE_BLANK, 0, 3_000_000, width, height, 30, 500_000)
    val rgba = ByteArray(width * height * 4) { if (it % 4 == 3) -1 else 0 }
    val size = 40 * 16 * 4
    val bands = ByteArray(2 * size) { if (it % 4 == 3 || it % 4 == it / size) -1 else 0 }
    val all = intArrayOf(0, 0, width, height)
    HostCastCompositor.setOverlay(blank, all, rgba, all, 1_000_000L, 1_000_000L, intArrayOf(140, 60, 40, 16), bands)
    assertEquals(90, drain(blank, "compositor-countdown.h264", 0, 30))
  }

  @Test fun countdownSelectsByFramePtsEvenWithDelayedOutput() {
    val rows = 8
    val bands = ByteArray(2 * rows * width * 4)
    val countdown = HostCastCompositor.Countdown(1_000_000L, 1_000_000L, 0, 60, width, rows, bands)
    val delayed = java.util.ArrayDeque<Pair<Long, Int>>()
    for (frame in 0..126) {
      if (frame <= 90) {
        val pts = frame * 1_000_000L / 30
        delayed.addLast(pts to countdown.indexAt(pts))
      }
      if (frame >= 36) {
        val (pts, band) = delayed.removeFirst()
        assertEquals("frame at $pts", when {
          pts < 1_000_000 -> -1
          pts < 2_000_000 -> 0
          else -> 1
        }, band)
      }
    }
    assertTrue(delayed.isEmpty())
    val partial = HostCastCompositor.Countdown(400_000L, 1_000_000L, 0, 60, width, rows, ByteArray(rows * width * 4))
    assertEquals(-1, partial.indexAt(399_999L))
    assertEquals(0, partial.indexAt(400_000L))
    assertEquals(0, partial.indexAt(1_400_000L))
  }

  @Test fun holdsAndBlanksOnTheFrameGrid() {
    // Pause: the first frame at or after 1.5 s (1.5 s exactly at 30 fps),
    // repeated for half a second on the 30 fps grid.
    val hold = open(
      source().path, HostCastCompositor.SOURCE_HOLD, 1_500_000, 2_000_000, width, height, 30, 1_000_000)
    assertEquals(15, drain(hold, "compositor-hold.h264", 1_500_000, 30))
    // A card: black with an opaque green overlay quarter, no source at all.
    val blank = open(
      "", HostCastCompositor.SOURCE_BLANK, 0, 1_000_000, width, height, 25, 500_000)
    val overlay = ByteArray(width * height * 4)
    for (y in 0 until height / 2) for (x in 0 until width / 2) {
      val i = (y * width + x) * 4
      overlay[i + 1] = 255.toByte()
      overlay[i + 3] = 255.toByte()
    }
    setWhole(blank, ByteArray(width * height * 4) { -1 })
    // Nothing is drawn before the first read, so this one can be replaced.
    try {
      setWhole(blank, overlay)
      fail("an undrawn change was overwritten")
    } catch (expected: IllegalStateException) {
    }
    assertTrue(HostCastCompositor.recallOverlay(blank))
    assertFalse(HostCastCompositor.recallOverlay(blank))
    setWhole(blank, overlay)
    assertEquals(25, drain(blank, "compositor-blank.h264", 0, 25))
  }

  @Test fun frameRateCapAndCloseMidStream() {
    // A 15 fps cap keeps every other source frame.
    val id = open(
      source().path, HostCastCompositor.SOURCE_PLAY, 1_000_000, 3_000_000, width, height, 15, 500_000)
    val deadline = System.nanoTime() + 60_000_000_000
    val first = next(id, deadline)
    assertTrue(first.flags and 1 != 0)
    assertTrue("starts at the requested position", first.pts in 1_000_000 until 1_040_000)
    val second = next(id, deadline)
    assertTrue("15 fps spacing: ${second.pts - first.pts}", second.pts - first.pts in 60_000..70_000)
    HostCastCompositor.close(id)
    try {
      HostCastCompositor.next(id, 10)
      fail("a closed session refuses reads")
    } catch (expected: IllegalStateException) {
    }
  }
}
