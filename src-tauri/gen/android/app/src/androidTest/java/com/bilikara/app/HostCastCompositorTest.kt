package com.bilikara.app

import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test
import org.junit.runner.RunWith
import java.io.ByteArrayOutputStream
import java.io.File
import java.nio.ByteBuffer
import java.nio.ByteOrder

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
    HostCastCompositor.setOverlay(id, overlay)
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
    val buffers = HostCastCompositor.GlBuffers(width, height)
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

    val rgba = ByteArray(width * height * 4) { 42 }
    val pixels = buffers.overlay(rgba)
    fun checkPixels(data: ByteBuffer, expected: ByteArray) {
      assertTrue(data.isDirect)
      assertEquals(native, data.order())
      assertSame(pixels, data)
      assertEquals(0, data.position())
      assertEquals(expected.size, data.remaining())
      assertArrayEquals(expected, ByteArray(data.remaining()).also { data.get(it) })
    }
    checkPixels(pixels, rgba)
    val rows = 8
    val band = width * rows * 4
    val bands = ByteArray(29 * band) { (it / band + it % 113).toByte() }
    val countdown = HostCastCompositor.Countdown(1_000_000L, 60, rows, bands)
    for (i in listOf(0, 1, 28, 0)) {
      checkPixels(buffers.countdown(countdown, i), bands.copyOfRange(i * band, (i + 1) * band))
    }
    // A new full overlay must expand the limit again after a short upload.
    checkPixels(buffers.overlay(rgba), rgba)
  }

  @Test fun blankCountdownUploadsTwoBandsOnTheEncoderSurface() {
    val blank = open(
      "", HostCastCompositor.SOURCE_BLANK, 0, 3_000_000, width, height, 30, 500_000)
    val rgba = ByteArray(width * height * 4) { if (it % 4 == 3) -1 else 0 }
    val rows = 16
    val size = width * rows * 4
    val bands = ByteArray(2 * size) { if (it % 4 == 3 || it % 4 == it / size) -1 else 0 }
    HostCastCompositor.setCountdown(blank, rgba, 1_000_000L, 60, rows, bands)
    assertEquals(90, drain(blank, "compositor-countdown.h264", 0, 30))
  }

  @Test fun countdownSelectsByFramePtsEvenWithDelayedOutput() {
    val rows = 8
    val bands = ByteArray(2 * rows * width * 4)
    val countdown = HostCastCompositor.Countdown(1_000_000L, 60, rows, bands)
    val delayed = java.util.ArrayDeque<Pair<Long, Int>>()
    for (frame in 0..126) {
      if (frame <= 90) {
        val pts = frame * 1_000_000L / 30
        delayed.addLast(pts to countdown.indexAt(pts, width))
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
    val partial = HostCastCompositor.Countdown(400_000L, 60, rows, ByteArray(rows * width * 4))
    assertEquals(-1, partial.indexAt(399_999L, width))
    assertEquals(0, partial.indexAt(400_000L, width))
    assertEquals(0, partial.indexAt(1_400_000L, width))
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
    HostCastCompositor.setOverlay(blank, overlay)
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
