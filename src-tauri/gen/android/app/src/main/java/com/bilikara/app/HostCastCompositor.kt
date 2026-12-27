// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.graphics.SurfaceTexture
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaExtractor
import android.media.MediaFormat
import android.opengl.EGL14
import android.opengl.EGLConfig
import android.opengl.EGLContext
import android.opengl.EGLDisplay
import android.opengl.EGLExt
import android.opengl.EGLSurface
import android.opengl.GLES11Ext
import android.opengl.GLES20
import android.os.Build
import android.os.Handler
import android.os.HandlerThread
import android.view.Surface
import androidx.annotation.Keep
import java.io.IOException
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.nio.FloatBuffer
import java.util.concurrent.ArrayBlockingQueue
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import kotlin.math.min
import kotlin.math.roundToInt

/** The lowest H.264 level that a picture of this size and rate fits (Table A-1). */
internal fun avcLevel(width: Int, height: Int, fps: Int): Int {
  val blocks = ((width + 15) / 16) * ((height + 15) / 16)
  val rate = blocks * fps
  return when {
    blocks <= 3_600 && rate <= 108_000 -> MediaCodecInfo.CodecProfileLevel.AVCLevel31
    blocks <= 5_120 && rate <= 216_000 -> MediaCodecInfo.CodecProfileLevel.AVCLevel32
    blocks <= 8_192 && rate <= 245_760 -> MediaCodecInfo.CodecProfileLevel.AVCLevel4
    blocks <= 8_704 && rate <= 522_240 -> MediaCodecInfo.CodecProfileLevel.AVCLevel42
    else -> MediaCodecInfo.CodecProfileLevel.AVCLevel52
  }
}

/**
 * Composited cast video (L2, external units): MediaCodec decode into a
 * SurfaceTexture, GLES draws the frame and Rust's overlay into the H.264
 * encoder's input Surface, MediaCodec encodes. Pictures never reach the CPU:
 * a decoded one belongs to the texture's queue until the next updateTexImage,
 * a drawn one to the encoder's from the swap on (Rust: live_audio/frame.rs).
 * Rust pulls encoded units through JNI and muxes them with the L1 audio.
 * Times are source microseconds; played frames keep their source timestamps.
 * A held stream repeats the frame at the start, a blank one draws only the
 * overlay on black; both run on the capped frame grid (pause and cards of a
 * continuous cast).
 *
 * Rust chooses the components: [candidates] lists what this device reports for
 * the actual input format, [open] runs exactly the named pair, and a failure
 * says which side failed and how ([CodecFailure]).
 */
@Keep
object HostCastCompositor {
  private val sessions = ConcurrentHashMap<Long, Session>()
  private val ids = AtomicLong(1)

  const val SOURCE_PLAY = 0
  const val SOURCE_HOLD = 1
  const val SOURCE_BLANK = 2

  /** Rectangles per list, like Rust's overlay layers. */
  private const val MAX_RECTS = 8

  /**
   * One failure in the form Rust parses: kind, side, component, detail. The
   * detail is for the local log only.
   */
  internal class CodecFailure(
    kind: String, side: String, component: String, detail: String?, cause: Throwable? = null,
  ) : IllegalStateException("codec-failure|$kind|$side|$component|${detail.orEmpty()}", cause)

  /** Refused parameters, a missing instance and a dead component differ. */
  internal fun codecFailure(error: Throwable, side: String, component: String, started: Boolean): CodecFailure {
    if (error is CodecFailure) return error
    val kind = when {
      error is MediaCodec.CodecException && (
        error.errorCode == MediaCodec.CodecException.ERROR_INSUFFICIENT_RESOURCE ||
          error.errorCode == MediaCodec.CodecException.ERROR_RECLAIMED || error.isTransient) -> "resources"
      started -> "backend"
      else -> "initialization"
    }
    val detail = (error as? MediaCodec.CodecException)?.diagnosticInfo ?: error.message ?: error.javaClass.simpleName
    return CodecFailure(kind, side, component, detail, error)
  }

  /**
   * Lines of tab-separated fields. `D` and `E` are decoders and encoders in the
   * platform's order: name, canonical name, hardware, software only, vendor,
   * accepts the format, surface, restricted (1, 0 or empty when the system
   * does not say). `I` is the input track: width, height, frame rate in
   * thousandths, rotation, color range and standard.
   */
  @JvmStatic @Keep
  fun candidates(
    path: String, source: Int, width: Int, height: Int, fpsNum: Int, fpsDen: Int, bitRate: Int,
  ): String {
    val codecs = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos
    val lines = ArrayList<String>()
    if (source != SOURCE_BLANK) {
      val input = inputFormat(path)
      val mime = input.getString(MediaFormat.KEY_MIME)!!
      lines += listOf(
        "I", number(input, MediaFormat.KEY_WIDTH), number(input, MediaFormat.KEY_HEIGHT),
        frameRate(input)?.let { (it * 1000).roundToInt() } ?: "", number(input, MediaFormat.KEY_ROTATION),
        number(input, MediaFormat.KEY_COLOR_RANGE), number(input, MediaFormat.KEY_COLOR_STANDARD),
      ).joinToString("\t")
      val wanted = decoderQuery(input, mime)
      codecs.filter { !it.isEncoder && supports(it, mime) }.forEach { lines += describe("D", it, mime, wanted) }
    }
    val avc = MediaFormat.MIMETYPE_VIDEO_AVC
    val wanted = MediaFormat.createVideoFormat(avc, width, height).apply {
      setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
      setInteger(MediaFormat.KEY_BIT_RATE, bitRate)
      setInteger(MediaFormat.KEY_FRAME_RATE, maxOf(1, (fpsNum.toDouble() / fpsDen).roundToInt()))
    }
    codecs.filter { it.isEncoder && supports(it, avc) }.forEach { lines += describe("E", it, avc, wanted) }
    return lines.joinToString("\n")
  }

  /**
   * One line, separated by tabs: the chip as the system names it, then whether
   * the preferred H.264 encoder is a hardware one and manages 1080p at 30 and
   * at 60 pictures a second (1, 0, or empty when the system does not say).
   */
  @JvmStatic @Keep
  fun hardware(): String {
    val avc = MediaFormat.MIMETYPE_VIDEO_AVC
    val modern = Build.VERSION.SDK_INT >= 29
    val encoders = MediaCodecList(MediaCodecList.REGULAR_CODECS).codecInfos.filter { it.isEncoder && supports(it, avc) }
    val encoder = encoders.firstOrNull { modern && it.isHardwareAccelerated } ?: encoders.firstOrNull()
    val video = runCatching { encoder?.getCapabilitiesForType(avc)?.videoCapabilities }.getOrNull()
    val named = if (Build.VERSION.SDK_INT >= 31) listOf(Build.SOC_MANUFACTURER, Build.SOC_MODEL) else listOf(Build.HARDWARE)
    val chip = named.filter { it.isNotBlank() && it != Build.UNKNOWN }.joinToString(" ").replace(Regex("\\s+"), " ")
    return listOf(
      chip, if (modern && encoder != null) (if (encoder.isHardwareAccelerated) "1" else "0") else "",
      manages(video, 30), manages(video, 60),
    ).joinToString("\t")
  }

  /**
   * The manufacturer's guarantee where there is one. Without it the format
   * range answers for 30 pictures a second only: it promises no speed.
   */
  private fun manages(video: MediaCodecInfo.VideoCapabilities?, fps: Int): String {
    if (video == null) return ""
    if (!runCatching { video.areSizeAndRateSupported(1920, 1080, fps.toDouble()) }.getOrDefault(false)) return "0"
    val unsaid = if (fps <= 30) "1" else ""
    if (Build.VERSION.SDK_INT < 29) return unsaid
    val points = video.supportedPerformancePoints
    if (points.isNullOrEmpty()) return unsaid
    val wanted = MediaCodecInfo.VideoCapabilities.PerformancePoint(1920, 1080, fps)
    return if (points.any { it.covers(wanted) }) "1" else "0"
  }

  private fun number(format: MediaFormat, key: String): Any =
    if (format.containsKey(key)) runCatching { format.getInteger(key) }.getOrNull() ?: "" else ""

  private fun frameRate(format: MediaFormat): Double? {
    if (!format.containsKey(MediaFormat.KEY_FRAME_RATE)) return null
    val rate = runCatching { format.getInteger(MediaFormat.KEY_FRAME_RATE).toDouble() }.getOrNull()
      ?: runCatching { format.getFloat(MediaFormat.KEY_FRAME_RATE).toDouble() }.getOrNull()
    return rate?.takeIf { it > 0 && it < 1000 }
  }

  private fun inputFormat(path: String): MediaFormat {
    val extractor = MediaExtractor()
    try {
      extractor.setDataSource(path)
      return extractor.getTrackFormat(videoTrack(extractor))
    } catch (error: IOException) {
      throw CodecFailure("source", "decoder", "", error.message, error)
    } finally {
      extractor.release()
    }
  }

  private fun videoTrack(extractor: MediaExtractor): Int = (0 until extractor.trackCount).firstOrNull {
    extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("video/") == true
  } ?: throw CodecFailure("source", "decoder", "", "no video track")

  /**
   * Only fields every supported system can match: the container's private
   * keys make isFormatSupported reject or throw. A float frame rate does so
   * before Android 10, and profiles are matched since Android 7.
   */
  private fun decoderQuery(input: MediaFormat, mime: String): MediaFormat =
    MediaFormat.createVideoFormat(
      mime, input.getInteger(MediaFormat.KEY_WIDTH), input.getInteger(MediaFormat.KEY_HEIGHT)).apply {
      frameRate(input)?.let { setInteger(MediaFormat.KEY_FRAME_RATE, maxOf(1, it.roundToInt())) }
      for (key in listOf(MediaFormat.KEY_PROFILE, MediaFormat.KEY_LEVEL)) {
        (number(input, key) as? Int)?.let { setInteger(key, it) }
      }
    }

  private fun supports(info: MediaCodecInfo, mime: String) =
    info.supportedTypes.any { it.equals(mime, ignoreCase = true) }

  private fun describe(role: String, info: MediaCodecInfo, mime: String, wanted: MediaFormat): String {
    fun flag(value: Boolean) = if (value) "1" else "0"
    val capabilities = runCatching { info.getCapabilitiesForType(mime) }.getOrNull()
    val modern = Build.VERSION.SDK_INT >= 29
    val surface = when {
      capabilities == null -> false
      role == "D" -> true
      else -> MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface in capabilities.colorFormats
    }
    val restricted = capabilities != null && role == "D" && (
      capabilities.isFeatureRequired(MediaCodecInfo.CodecCapabilities.FEATURE_SecurePlayback) ||
        capabilities.isFeatureRequired(MediaCodecInfo.CodecCapabilities.FEATURE_TunneledPlayback))
    return listOf(
      role, info.name, if (modern) info.canonicalName else "",
      if (modern) flag(info.isHardwareAccelerated) else "",
      if (modern) flag(info.isSoftwareOnly) else "",
      if (modern) flag(info.isVendor) else "",
      flag(runCatching { capabilities!!.isFormatSupported(wanted) }.getOrDefault(false)),
      flag(surface), flag(restricted),
    ).joinToString("\t")
  }

  /** With a [board] the pictures take their overlay from there ([HostCastSkia]), not from [setOverlay]. */
  @JvmStatic @Keep
  fun open(
    path: String, source: Int, startUs: Long, endUs: Long, width: Int, height: Int,
    fpsNum: Int, fpsDen: Int, bitRate: Int, decoder: String, encoder: String, board: Long = 0,
  ): Long {
    require(width in 16..4096 && height in 16..4096 && width % 2 == 0 && height % 2 == 0)
    require(fpsNum > 0 && fpsDen > 0 && bitRate > 0 && endUs > startUs)
    require(source in SOURCE_PLAY..SOURCE_BLANK && encoder.isNotEmpty())
    require(source == SOURCE_BLANK || (path.isNotEmpty() && decoder.isNotEmpty()))
    val id = ids.getAndIncrement()
    val session = Session(
      path, source, startUs, endUs, width, height, fpsNum, fpsDen, bitRate, decoder, encoder, board)
    sessions[id] = session
    // Rust publishes a blank card and its complete schedule before next().
    // Never let the GL thread draw frame zero before that publication.
    if (source != SOURCE_BLANK) session.start()
    return id
  }

  /**
   * The next unit, packed as flags, pts and dts (big-endian longs), then Annex B
   * bytes with SPS/PPS before every key. Flags: bit 0 key, bit 1 end of stream,
   * bit 2 only says that a change of the overlay was refused, bit 3 that it was
   * the whole picture: until one succeeds, pictures keep the overlay they had.
   * Null when nothing arrived within [timeoutMs]. Throws once the pipeline failed.
   */
  @JvmStatic @Keep
  fun next(id: Long, timeoutMs: Int): ByteArray? =
    (sessions[id] ?: throw IllegalStateException("compositor closed")).take(timeoutMs)

  /**
   * One change of the overlay, for pictures drawn after this call. [rects] are
   * x, y, width and height of what changed, [pixels] their premultiplied RGBA
   * one after another without gaps, and [visible] where the overlay is not
   * empty. [band] and [bands] start a countdown on a blank source; without
   * them the last one stays. Refused while an undrawn change waits, because its
   * pixels would be lost: [recallOverlay] first.
   */
  @JvmStatic @Keep
  fun setOverlay(
    id: Long, rects: IntArray, pixels: ByteArray, visible: IntArray, nextUs: Long, stepUs: Long, band: IntArray?,
    bands: ByteArray?,
  ) {
    sessions[id]?.overlay(rects, pixels, visible,
      if (band == null || bands == null) null else Countdown(nextUs, stepUs, band[0], band[1], band[2], band[3], bands))
  }

  /** Takes back a change no picture was drawn with; the next one then covers both. */
  @JvmStatic @Keep
  fun recallOverlay(id: Long): Boolean = sessions[id]?.changes?.recall() ?: false

  /** Pictures of the rectangle that counts down, one per [stepUs] from [nextUs] on. */
  internal class Countdown(
    val nextUs: Long, val stepUs: Long, val left: Int, val top: Int, val columns: Int, val rows: Int, val bands: ByteArray,
  ) {
    val size = columns * rows * 4

    // The first image already includes the initial number. Keep the final
    // band until the muxer stops the segment, including audio drain.
    fun indexAt(pts: Long): Int {
      if (pts < nextUs) return -1
      return min((pts - nextUs) / stepUs, bands.size / size - 1L).toInt()
    }
  }

  /** The changed rectangles of a [width] x [height] overlay and what to draw of it. */
  internal class Patch(
    private val width: Int, private val height: Int,
    val rects: IntArray, val pixels: ByteArray, val visible: IntArray,
  ) {
    init {
      for (list in listOf(rects, visible)) {
        require(list.size % 4 == 0 && list.size <= 4 * MAX_RECTS) { "overlay regions" }
        for (i in list.indices step 4) {
          require(list[i] >= 0 && list[i + 1] >= 0 && list[i + 2] > 0 && list[i + 3] > 0 &&
            list[i + 2] <= width - list[i] && list[i + 3] <= height - list[i + 1]) { "overlay region" }
        }
      }
      require(rects.indices.step(4).sumOf { rects[it + 2].toLong() * rects[it + 3] * 4 } == pixels.size.toLong()) {
        "overlay size"
      }
    }

    val whole = rects.size == 4 && rects[2] == width && rects[3] == height

    fun touches(card: Countdown): Boolean = rects.indices.step(4).any {
      rects[it] < card.left + card.columns && card.left < rects[it] + rects[it + 2] &&
        rects[it + 1] < card.top + card.rows && card.top < rects[it + 1] + rects[it + 3]
    }

    /**
     * Two triangles per visible rectangle: position, then texture coordinate.
     * Edges lie between pixels, so each pixel center samples its own texel.
     */
    fun vertices(): FloatArray {
      val result = FloatArray(visible.size / 4 * 6 * 4)
      var at = 0
      for (i in visible.indices step 4) {
        val left = visible[i].toFloat() / width
        val top = visible[i + 1].toFloat() / height
        val right = (visible[i] + visible[i + 2]).toFloat() / width
        val bottom = (visible[i + 1] + visible[i + 3]).toFloat() / height
        for ((u, v) in listOf(left to bottom, right to bottom, left to top, left to top, right to bottom, right to top)) {
          result[at++] = 2 * u - 1
          result[at++] = 1 - 2 * v
          result[at++] = u
          result[at++] = v
        }
      }
      return result
    }
  }

  /**
   * Hands changes to the drawing thread, which draws when the codecs let it.
   * Patches build on each other, so at most one may wait.
   */
  internal class Changes {
    class Update(val patch: Patch?, val countdown: Countdown?)

    private var patch: Patch? = null
    private var countdown: Countdown? = null

    @Synchronized fun put(patch: Patch, countdown: Countdown?) {
      check(this.patch == null) { "undrawn overlay change" }
      this.patch = patch
      if (countdown != null) this.countdown = countdown
    }

    /** A waiting countdown stays: it does not depend on the pixels. */
    @Synchronized fun recall(): Boolean = (patch != null).also { patch = null }

    @Synchronized fun take(): Update? {
      if (patch == null && countdown == null) return null
      return Update(patch, countdown).also {
        patch = null
        countdown = null
      }
    }
  }

  /**
   * Facts since the last call, see [Telemetry.take]. Samples are handed over
   * once; everything else is cumulative.
   */
  @JvmStatic @Keep
  fun facts(id: Long): LongArray = sessions[id]?.telemetry?.take() ?: LongArray(0)

  /**
   * Waits for a session thread that was told to stop. A codec that died or hangs
   * leaves it in eglSwapBuffers, on a picture nobody takes. Its codecs are then
   * released from outside, so the next attempt finds their instances free; each
   * on its own thread, because that call may hang as well. False when the thread
   * outlives [limitMs]: Android keeps the queue of a dead codec service, and the
   * parked thread with it, until the process ends.
   */
  internal fun end(
    thread: Thread, codecs: List<() -> Unit>, patienceMs: Long = 1_000, limitMs: Long = 3_000,
  ): Boolean {
    thread.join(patienceMs)
    if (thread.isAlive) {
      for (release in codecs) {
        Thread({ runCatching(release) }, "cast-codec-release").apply { isDaemon = true }.start()
      }
      thread.join(limitMs - patienceMs)
    }
    return !thread.isAlive
  }

  /** False when the pipeline did not end in time. */
  @JvmStatic @Keep
  fun close(id: Long): Boolean = sessions.remove(id)?.close() ?: true

  /**
   * Bounded measurements of one session. Stage numbers are shared with Rust.
   * Codec times run from handing a picture over to getting it back; drawing
   * and submitting are CPU time. When the GPU finished stays unknown: waiting
   * for it here would change what is measured.
   */
  internal class Telemetry(private val clock: () -> Long = System::nanoTime) {
    private val opened = clock()
    private val samples = LongArray(CAPACITY)
    private var count = 0
    private var lost = 0L
    private val totals = LongArray(TOTALS)
    private val sent = LongArray(INFLIGHT) { Long.MIN_VALUE }
    private val sentAt = LongArray(INFLIGHT)
    private var cursor = 0

    fun now(): Long = clock()

    @Synchronized fun sample(stage: Int, since: Long) {
      val us = ((clock() - since) / 1_000).coerceIn(0, 0xffff_ffffL)
      if (count == CAPACITY) { lost++; return }
      val startup = if (totals[FRAMES] <= STARTUP_FRAMES) 1L else 0L
      samples[count++] = stage.toLong() shl 40 or (startup shl 32) or us
    }

    @Synchronized fun add(total: Int, value: Long = 1) { totals[total] += value }

    @Synchronized fun set(total: Int, value: Long) { totals[total] = value }

    /** Encoded bytes this code moves once more. */
    @Synchronized fun copied(bytes: Int) {
      totals[ENCODED_COPIES]++
      totals[ENCODED_BYTES] += bytes.toLong()
    }

    /** First time only, as microseconds since the session was opened, at least 1. */
    @Synchronized fun mark(total: Int) {
      if (totals[total] == 0L) totals[total] = maxOf(1, (clock() - opened) / 1_000)
    }

    /** A picture entered the encoder at its presentation time. */
    @Synchronized fun submitted(pts: Long) {
      sent[cursor] = pts
      sentAt[cursor] = clock()
      cursor = (cursor + 1) % INFLIGHT
      totals[FRAMES]++
      totals[SENT_PTS] = pts
      totals[QUEUE_MAX] = maxOf(totals[QUEUE_MAX], totals[FRAMES] - totals[PACKETS])
    }

    @Synchronized fun encoded(pts: Long) {
      totals[PACKETS]++
      // Surface timestamps may come back rounded to the codec's clock.
      val index = sent.indices.firstOrNull { sent[it] != Long.MIN_VALUE && kotlin.math.abs(sent[it] - pts) <= 1 }
        ?: return
      sample(STAGE_ENCODE, sentAt[index])
      sent[index] = Long.MIN_VALUE
    }

    /** [TOTALS] cumulative values, lost samples, then packed samples. */
    @Synchronized fun take(): LongArray {
      val result = LongArray(TOTALS + 1 + count)
      totals.copyInto(result)
      result[TOTALS] = lost
      samples.copyInto(result, TOTALS + 1, 0, count)
      count = 0
      lost = 0
      return result
    }

    companion object {
      const val STAGE_DECODE = 0
      const val STAGE_OVERLAY_UPLOAD = 4
      const val STAGE_COMPOSE = 5
      const val STAGE_SUBMIT = 6
      const val STAGE_ENCODE = 7
      const val FRAMES = 0
      const val PACKETS = 1
      const val HELD = 2
      const val PLANNED_DROPS = 3
      const val UNEXPECTED_DROPS = 4
      const val QUEUE_MAX = 5
      const val OVERLAYS = 6
      const val OVERLAY_PIXELS = 7
      const val CONFIGURED = 8
      const val FIRST_DECODED = 9
      const val FIRST_COMPOSITED = 10
      /** Uploaded rectangles; each is also staged in a direct buffer. */
      const val UPLOADS = 11
      const val ENCODED_COPIES = 12
      const val ENCODED_BYTES = 13
      /** Newest picture times: valid after FIRST_DECODED, and once FRAMES counts. */
      const val DECODED_PTS = 14
      const val SENT_PTS = 15
      const val TOTALS = 16
      const val STARTUP_FRAMES = 30
      private const val CAPACITY = 1024
      private const val INFLIGHT = 64
    }
  }

  private class Session(
    private val path: String,
    private val source: Int,
    private val startUs: Long,
    private val endUs: Long,
    private val width: Int,
    private val height: Int,
    private val fpsNum: Int,
    private val fpsDen: Int,
    private val bitRate: Int,
    private val decoderName: String,
    private val encoderName: String,
    private val board: Long,
  ) {
    val telemetry = Telemetry()
    private val queue = ArrayBlockingQueue<ByteArray>(24)
    private val slotUs = 1_000_000L * fpsDen / fpsNum
    private val outputFps = maxOf(1, (fpsNum.toDouble() / fpsDen).roundToInt())
    @Volatile private var failure: CodecFailure? = null
    @Volatile private var closed = false
    /** This session's codecs, for [close]. */
    private val codecs = CopyOnWriteArrayList<MediaCodec>()
    val changes = Changes()
    private val thread = Thread({ run() }, "cast-compositor")

    fun start() = thread.start()

    fun take(timeoutMs: Int): ByteArray? {
      if (source == SOURCE_BLANK && thread.state == Thread.State.NEW) {
        synchronized(this) {
          if (!closed && thread.state == Thread.State.NEW) thread.start()
        }
      }
      queue.poll()?.let { return it }
      failure?.let { throw it }
      return queue.poll(timeoutMs.toLong(), TimeUnit.MILLISECONDS) ?: failure?.let { throw it }
    }

    fun overlay(rects: IntArray, pixels: ByteArray, visible: IntArray, countdown: Countdown?) {
      if (countdown != null) {
        require(source == SOURCE_BLANK && countdown.nextUs > 0 && countdown.stepUs > 0)
        require(countdown.columns in 1..width && countdown.left in 0..(width - countdown.columns))
        require(countdown.rows in 1..height && countdown.top in 0..(height - countdown.rows))
        require(countdown.bands.isNotEmpty() && countdown.bands.size % countdown.size == 0)
      }
      changes.put(Patch(width, height, rects, pixels, visible), countdown)
    }

    fun close(): Boolean {
      closed = true
      return end(thread, codecs.map { it::release })
    }

    private fun put(unit: ByteArray) {
      while (!closed) if (queue.offer(unit, 100, TimeUnit.MILLISECONDS)) return
    }

    private fun run() {
      var extractor: MediaExtractor? = null
      var decoder: MediaCodec? = null
      var encoder: MediaCodec? = null
      var gl: Gl? = null
      var texture: SurfaceTexture? = null
      var decoderSurface: Surface? = null
      var encoderSurface: Surface? = null
      var frames: HandlerThread? = null
      // What the current step depends on, for an exception that names nothing.
      var side = "encoder"
      var running = false
      try {
        encoder = MediaCodec.createByCodecName(encoderName).also { codecs += it }
        configure(encoder)
        val target = encoder.createInputSurface().also { encoderSurface = it }
        encoder.start()
        side = "pipeline"
        // Held before it connects: a refused surface or shader is released too.
        gl = Gl(width, height, telemetry)
        gl.connect(target)
        if (board != 0L) gl.scenes(board)
        if (source == SOURCE_BLANK) {
          telemetry.mark(Telemetry.CONFIGURED)
          side = "encoder"
          running = true
          still(encoder, gl, startUs, null)
          return
        }

        side = "decoder"
        extractor = MediaExtractor()
        try {
          extractor.setDataSource(path)
        } catch (error: IOException) {
          throw CodecFailure("source", "decoder", decoderName, error.message, error)
        }
        val track = videoTrack(extractor)
        extractor.selectTrack(track)
        val input = extractor.getTrackFormat(track)
        extractor.seekTo(startUs, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)

        val ready = Semaphore(0)
        frames = HandlerThread("cast-compositor-frames").also { it.start() }
        texture = SurfaceTexture(gl.videoTexture).apply {
          setOnFrameAvailableListener({ ready.release() }, Handler(frames.looper))
        }
        decoderSurface = Surface(texture)
        decoder = MediaCodec.createByCodecName(decoderName).apply {
          codecs += this
          configure(input, decoderSurface, null, 0)
          start()
        }
        telemetry.mark(Telemetry.CONFIGURED)
        running = true
        // The surface transform applies the track's rotation, so a quarter
        // turn swaps the picture that is fitted into the output.
        val turned = (number(input, MediaFormat.KEY_ROTATION) as? Int ?: 0) % 180 != 0
        val sourceWidth = input.getInteger(if (turned) MediaFormat.KEY_HEIGHT else MediaFormat.KEY_WIDTH)
        val sourceHeight = input.getInteger(if (turned) MediaFormat.KEY_WIDTH else MediaFormat.KEY_HEIGHT)
        // A source above the output rate loses pictures by design.
        val capped = (frameRate(input) ?: 0.0) > fpsNum.toDouble() / fpsDen * 1.01
        val submitted = DecodeTimes()
        val matrix = FloatArray(16)
        val info = MediaCodec.BufferInfo()
        var inputDone = false
        var decoderDone = false
        var nextSlot = Long.MIN_VALUE
        var lastPts = Long.MIN_VALUE
        var config: ByteArray? = null
        if (source == SOURCE_HOLD) {
          val held = holdFirst(extractor, decoder, ready, texture, matrix, info) ?: return
          telemetry.set(Telemetry.DECODED_PTS, held)
          telemetry.mark(Telemetry.FIRST_DECODED)
          side = "encoder"
          still(encoder, gl, held, Pair(matrix, Pair(sourceWidth, sourceHeight)))
          return
        }
        while (!closed) {
          side = "decoder"
          if (!inputDone) {
            val index = decoder.dequeueInputBuffer(2_000)
            if (index >= 0) {
              val buffer = decoder.getInputBuffer(index)!!
              val size = extractor.readSampleData(buffer, 0)
              if (size < 0 || extractor.sampleTime >= endUs + 1_000_000) {
                decoder.queueInputBuffer(index, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
                inputDone = true
              } else {
                submitted.put(extractor.sampleTime, telemetry.now())
                decoder.queueInputBuffer(index, 0, size, extractor.sampleTime, 0)
                extractor.advance()
              }
            }
          }
          // Drain the encoder before drawing more; a full queue back-pressures here.
          // Once decoding ended only the encoder's tail remains: wait for it.
          side = "encoder"
          when (val drained = drain(encoder, info, config, if (decoderDone) 10_000 else 0)) {
            null -> return
            else -> config = drained.config.also { if (drained.ended) return }
          }
          side = "decoder"
          if (decoderDone) continue
          val index = decoder.dequeueOutputBuffer(info, 2_000)
          if (index < 0) continue
          val pts = info.presentationTimeUs
          val ended = info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0
          if (info.size > 0) {
            telemetry.set(Telemetry.DECODED_PTS, pts)
            telemetry.mark(Telemetry.FIRST_DECODED)
            submitted.take(pts)?.let { telemetry.sample(Telemetry.STAGE_DECODE, it) }
          }
          // Constant-rate cap: keep a frame once its slot has (nearly) come.
          val keep = info.size > 0 && pts in startUs until endUs && pts > lastPts &&
            (nextSlot == Long.MIN_VALUE || pts >= nextSlot - slotUs / 4)
          if (!keep && info.size > 0 && pts in startUs until endUs) {
            telemetry.add(if (capped) Telemetry.PLANNED_DROPS else Telemetry.UNEXPECTED_DROPS)
          }
          decoder.releaseOutputBuffer(index, keep)
          if (keep) {
            if (!ready.tryAcquire(2_500, TimeUnit.MILLISECONDS)) throw frameTimeout()
            side = "pipeline"
            texture.updateTexImage()
            texture.getTransformMatrix(matrix)
            changes.take()?.patch?.let { change(gl, it) }
            gl.draw(matrix, sourceWidth, sourceHeight, pts - startUs)
            present(gl, pts)
            nextSlot = pts + slotUs
            lastPts = pts
          }
          if (ended || pts >= endUs) {
            decoderDone = true
            inputDone = true
            side = "encoder"
            encoder.signalEndOfInputStream()
          }
        }
      } catch (error: Throwable) {
        val component = when (side) { "decoder" -> decoderName; "encoder" -> encoderName; else -> "" }
        if (!closed) failure = codecFailure(error, side, component, running)
      } finally {
        runCatching { decoder?.stop() }
        runCatching { decoder?.release() }
        runCatching { encoder?.stop() }
        runCatching { encoder?.release() }
        runCatching { decoderSurface?.release() }
        runCatching { texture?.release() }
        runCatching { gl?.release() }
        runCatching { encoderSurface?.release() }
        runCatching { frames?.quitSafely() }
        runCatching { extractor?.release() }
      }
    }

    private fun change(gl: Gl, patch: Patch) {
      if (!gl.overlay(patch)) put(pack(if (patch.whole) 12 else 4, 0, ByteArray(0)))
    }

    private fun frameTimeout() =
      CodecFailure("stalled", "decoder", decoderName, "decoded picture never reached its surface")

    private fun present(gl: Gl, pts: Long) {
      val since = telemetry.now()
      // Before the swap: the encoder may return the picture at once.
      telemetry.submitted(pts)
      gl.present(pts * 1_000)
      telemetry.sample(Telemetry.STAGE_SUBMIT, since)
      telemetry.mark(Telemetry.FIRST_COMPOSITED)
    }

    /** When recent access units were queued, by presentation time. */
    private class DecodeTimes {
      private val pts = LongArray(64) { Long.MIN_VALUE }
      private val at = LongArray(64)
      private var next = 0
      fun put(time: Long, now: Long) {
        pts[next] = time
        at[next] = now
        next = (next + 1) % pts.size
      }
      fun take(time: Long): Long? {
        val index = pts.indexOf(time)
        if (index < 0) return null
        pts[index] = Long.MIN_VALUE
        return at[index]
      }
    }

    /**
     * Decodes up to the first frame at or after [startUs] into the texture and
     * stops the decoder there. Returns that frame's time, null once closed.
     */
    private fun holdFirst(
      extractor: MediaExtractor, decoder: MediaCodec, ready: Semaphore, texture: SurfaceTexture,
      matrix: FloatArray, info: MediaCodec.BufferInfo,
    ): Long? {
      var inputDone = false
      while (!closed) {
        if (!inputDone) {
          val index = decoder.dequeueInputBuffer(2_000)
          if (index >= 0) {
            val buffer = decoder.getInputBuffer(index)!!
            val size = extractor.readSampleData(buffer, 0)
            if (size < 0) {
              decoder.queueInputBuffer(index, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
              inputDone = true
            } else {
              decoder.queueInputBuffer(index, 0, size, extractor.sampleTime, 0)
              extractor.advance()
            }
          }
        }
        val index = decoder.dequeueOutputBuffer(info, 2_000)
        if (index < 0) continue
        if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0 && info.size == 0) {
          decoder.releaseOutputBuffer(index, false)
          throw CodecFailure("source", "decoder", decoderName, "no frame at the hold position")
        }
        val pts = info.presentationTimeUs
        val keep = info.size > 0 && pts >= startUs
        decoder.releaseOutputBuffer(index, keep)
        if (!keep) continue
        if (!ready.tryAcquire(2_500, TimeUnit.MILLISECONDS)) throw frameTimeout()
        texture.updateTexImage()
        texture.getTransformMatrix(matrix)
        return pts
      }
      return null
    }

    /**
     * Encodes one picture on the frame grid from [originUs] until [endUs]:
     * the held texture ([video]: transform and source size) or black.
     */
    private fun still(
      encoder: MediaCodec, gl: Gl, originUs: Long, video: Pair<FloatArray, Pair<Int, Int>>?,
    ) {
      val info = MediaCodec.BufferInfo()
      var config: ByteArray? = null
      var frame = 0L
      var countdown: Countdown? = null
      var band = -1
      while (!closed) {
        // Exact grid times (no accumulated rounding of the slot).
        val pts = originUs + frame * 1_000_000L * fpsDen / fpsNum
        if (pts >= endUs) {
          encoder.signalEndOfInputStream()
          while (true) {
            val drained = drain(encoder, info, config, 10_000) ?: return
            config = drained.config
            if (drained.ended) return
          }
        }
        config = (drain(encoder, info, config, 0) ?: return).config
        changes.take()?.let { update ->
          update.countdown?.let {
            countdown = it
            band = -1
          }
          update.patch?.let { patch ->
            change(gl, patch)
            // The patch shows the first second there.
            if (countdown?.let(patch::touches) == true) band = -1
          }
        }
        countdown?.let {
          val selected = it.indexAt(pts)
          if (selected >= 0 && selected != band) {
            gl.countdown(it, selected)
            band = selected
          }
        }
        val since = pts - originUs
        if (video != null) gl.draw(video.first, video.second.first, video.second.second, since) else gl.drawBlank(since)
        present(gl, pts)
        telemetry.add(Telemetry.HELD)
        frame++
      }
    }

    private class Drained(val config: ByteArray?, val ended: Boolean)

    /** Moves every ready encoder output into the queue; null once closed. */
    private fun drain(
      encoder: MediaCodec, info: MediaCodec.BufferInfo, known: ByteArray?, waitUs: Long,
    ): Drained? {
      var config = known
      var wait = waitUs
      while (true) {
        if (closed) return null
        val index = encoder.dequeueOutputBuffer(info, wait)
        wait = 0
        if (index == MediaCodec.INFO_TRY_AGAIN_LATER) return Drained(config, false)
        if (index == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
          val format = encoder.outputFormat
          config = listOfNotNull(format.getByteBuffer("csd-0"), format.getByteBuffer("csd-1"))
            .map { buffer -> ByteArray(buffer.remaining()).also { buffer.duplicate().get(it) } }
            .fold(ByteArray(0)) { all, part -> all + part }
          continue
        }
        if (index < 0) continue
        val buffer = encoder.getOutputBuffer(index)!!
        val bytes = ByteArray(info.size)
        buffer.position(info.offset)
        buffer.get(bytes)
        telemetry.copied(bytes.size)
        val flags = info.flags
        encoder.releaseOutputBuffer(index, false)
        if (flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
          config = bytes
          continue
        }
        if (bytes.isNotEmpty()) {
          val key = flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
          val joined = key && !hasSps(bytes)
          val data = if (joined) (config ?: error("missing SPS/PPS")) + bytes else bytes
          if (joined) telemetry.copied(data.size)
          telemetry.copied(data.size) // into the packed unit
          telemetry.encoded(info.presentationTimeUs)
          put(pack(if (key) 1 else 0, info.presentationTimeUs, data))
        }
        if (flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) {
          put(pack(2, 0, ByteArray(0)))
          return Drained(config, true)
        }
      }
    }

    /**
     * Encoders differ in what they accept: try High profile with CBR, then the
     * encoder's default profile, then its default rate control. SPS/PPS are
     * prepended here (from the codec config), never requested from the codec.
     */
    private fun configure(encoder: MediaCodec) {
      val capabilities = encoder.codecInfo.getCapabilitiesForType(MediaFormat.MIMETYPE_VIDEO_AVC)
      val cbr = capabilities.encoderCapabilities.isBitrateModeSupported(
        MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR)
      // TS timestamps here are presentation times only, so B-frames must be
      // off; High profile is requested only where that can be guaranteed.
      val high = if (Build.VERSION.SDK_INT >= 29) capabilities.profileLevels
        .filter { it.profile == MediaCodecInfo.CodecProfileLevel.AVCProfileHigh }
        .maxByOrNull { it.level } else null
      var failure: Exception? = null
      for ((profile, rateControl) in listOf(high to cbr, null to cbr, null to false).distinct()) {
        val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height).apply {
          setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
          setInteger(MediaFormat.KEY_BIT_RATE, bitRate)
          setInteger(MediaFormat.KEY_FRAME_RATE, outputFps)
          setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
          if (rateControl) {
            setInteger(MediaFormat.KEY_BITRATE_MODE, MediaCodecInfo.EncoderCapabilities.BITRATE_MODE_CBR)
          }
          if (Build.VERSION.SDK_INT >= 29) setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
          profile?.let {
            setInteger(MediaFormat.KEY_PROFILE, it.profile)
            // The encoder writes this level into the stream. Its highest one
            // would tell a TV that the picture needs far more than it does.
            setInteger(MediaFormat.KEY_LEVEL, minOf(it.level, avcLevel(width, height, outputFps)))
          }
        }
        try {
          encoder.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
          return
        } catch (error: IllegalArgumentException) {
          failure = error
        } catch (error: MediaCodec.CodecException) {
          failure = error
        }
        encoder.reset()
      }
      throw codecFailure(failure ?: IllegalStateException("no configuration"), "encoder", encoderName, false)
    }
  }

  private fun hasSps(bytes: ByteArray): Boolean {
    var i = 0
    while (i + 3 < bytes.size) {
      if (bytes[i].toInt() == 0 && bytes[i + 1].toInt() == 0 && bytes[i + 2].toInt() == 1 &&
        bytes[i + 3].toInt() and 0x1f == 7) return true
      i++
    }
    return false
  }

  private fun pack(flags: Int, pts: Long, data: ByteArray): ByteArray =
    ByteBuffer.allocate(17 + data.size).order(ByteOrder.BIG_ENDIAN).apply {
      put(flags.toByte())
      putLong(pts)
      putLong(pts)
      put(data)
    }.array()

  // Owned by one GL thread. Never pass a heap buffer (including an
  // array-backed slice with a nonzero offset) to Android's GLES JNI.
  internal class GlBuffers {
    private fun direct(bytes: Int) = ByteBuffer.allocateDirect(bytes).order(ByteOrder.nativeOrder())

    // GLES consumes client pixels during the call, so one buffer serves every
    // upload. It only grows to the largest one.
    private var pixels = direct(0)
    private val matrix = direct(16 * Float.SIZE_BYTES).asFloatBuffer()
    val results = direct(2 * Int.SIZE_BYTES).asIntBuffer()
    val quad = direct(16 * Float.SIZE_BYTES).asFloatBuffer().apply {
      // x, y, u, v
      put(floatArrayOf(-1f, -1f, 0f, 0f, 1f, -1f, 1f, 0f, -1f, 1f, 0f, 1f, 1f, 1f, 1f, 1f))
      flip()
    }

    val regions = direct(MAX_RECTS * 6 * 4 * Float.SIZE_BYTES).asFloatBuffer()

    fun place(vertices: FloatArray): FloatBuffer = regions.apply {
      clear()
      put(vertices)
      flip()
    }

    fun transform(values: FloatArray): FloatBuffer = matrix.apply {
      clear()
      put(values)
      flip()
    }

    fun stage(bytes: ByteArray, offset: Int, size: Int): ByteBuffer {
      if (pixels.capacity() < size) pixels = direct(size)
      return pixels.apply {
        clear()
        put(bytes, offset, size)
        flip()
      }
    }
  }

  /**
   * EGL on the encoder's input Surface: the video quad, then the visible parts
   * of the overlay. Its texture always equals the whole overlay; only what
   * changed is uploaded. The encoder averages chroma of the finished picture,
   * which is drawn anew every time, so nothing old can remain at an edge.
   */
  internal class Gl(
    private val width: Int, private val height: Int, private val telemetry: Telemetry,
  ) {
    private val display: EGLDisplay = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY)
    private var context: EGLContext = EGL14.EGL_NO_CONTEXT
    private var target: EGLSurface = EGL14.EGL_NO_SURFACE
    var videoTexture = 0
      private set
    private var overlayTexture = 0
    private var allocated = false
    private var quads = 0
    private var scenes = false
    private var videoProgram = 0
    private var overlayProgram = 0
    private val buffers = GlBuffers()

    fun connect(surface: Surface) {
      val version = IntArray(2)
      check(EGL14.eglInitialize(display, version, 0, version, 1)) { "eglInitialize" }
      val attributes = intArrayOf(
        EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8,
        EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT, EGL_RECORDABLE_ANDROID, 1, EGL14.EGL_NONE,
      )
      val configs = arrayOfNulls<EGLConfig>(1)
      val count = IntArray(1)
      check(EGL14.eglChooseConfig(display, attributes, 0, configs, 0, 1, count, 0) && count[0] > 0) {
        "eglChooseConfig"
      }
      context = EGL14.eglCreateContext(display, configs[0], EGL14.EGL_NO_CONTEXT,
        intArrayOf(EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE), 0)
      check(context != EGL14.EGL_NO_CONTEXT) { "eglCreateContext" }
      target = EGL14.eglCreateWindowSurface(display, configs[0], surface, intArrayOf(EGL14.EGL_NONE), 0)
      check(target != EGL14.EGL_NO_SURFACE) { "eglCreateWindowSurface" }
      check(EGL14.eglMakeCurrent(display, target, target, context)) { "eglMakeCurrent" }
      val textures = buffers.results
      GLES20.glGenTextures(2, textures)
      videoTexture = textures[0]
      overlayTexture = textures[1]
      GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, videoTexture)
      parameters(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, GLES20.GL_LINEAR)
      GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, overlayTexture)
      // One texel per pixel: never blend in a neighbor from outside a region.
      parameters(GLES20.GL_TEXTURE_2D, GLES20.GL_NEAREST)
      videoProgram = program(
        """
        attribute vec4 position; attribute vec4 coordinate; uniform mat4 transform; varying vec2 uv;
        void main() { gl_Position = position; uv = (transform * coordinate).xy; }
        """,
        """
        #extension GL_OES_EGL_image_external : require
        precision mediump float; varying vec2 uv; uniform samplerExternalOES frame;
        void main() { gl_FragColor = texture2D(frame, uv); }
        """,
      )
      overlayProgram = program(
        """
        attribute vec4 position; attribute vec4 coordinate; varying vec2 uv;
        void main() { gl_Position = position; uv = coordinate.xy; }
        """,
        """
        #ifdef GL_FRAGMENT_PRECISION_HIGH
        precision highp float;
        #else
        precision mediump float;
        #endif
        varying vec2 uv; uniform sampler2D overlay;
        void main() { gl_FragColor = texture2D(overlay, uv); }
        """,
      )
    }

    /**
     * Draws the scenes of [board] from now on, with Skia where the system
     * allows it. Rust says when that ended; the pictures then take patches of
     * the same scenes.
     */
    fun scenes(board: Long) {
      scenes = true
      HostCastSkia.open(board, width, height, Build.VERSION.SDK_INT)
    }

    /** False when the system refused the pixels: the overlay before it stays. */
    fun overlay(patch: Patch): Boolean {
      val since = telemetry.now()
      telemetry.add(Telemetry.OVERLAYS)
      if (patch.rects.isNotEmpty()) {
        failed() // not ours
        bindOverlay()
        var offset = 0
        for (i in patch.rects.indices step 4) {
          val (x, y, columns, rows) = patch.rects.slice(i until i + 4)
          upload(x, y, columns, rows, patch.pixels, offset)
          offset += columns * rows * 4
        }
        telemetry.sample(Telemetry.STAGE_OVERLAY_UPLOAD, since)
        if (failed()) return false
      }
      quads = patch.visible.size / 4
      buffers.place(patch.vertices())
      return true
    }

    /** Takes every waiting error; a lost context may repeat its own forever. */
    private fun failed(): Boolean {
      var failed = false
      repeat(8) {
        if (GLES20.glGetError() == GLES20.GL_NO_ERROR) return failed
        failed = true
      }
      return failed
    }

    fun countdown(card: Countdown, index: Int) {
      val since = telemetry.now()
      telemetry.add(Telemetry.OVERLAYS)
      bindOverlay()
      upload(card.left, card.top, card.columns, card.rows, card.bands, index * card.size)
      telemetry.sample(Telemetry.STAGE_OVERLAY_UPLOAD, since)
    }

    /**
     * Rows are packed: GLES 2 cannot skip the rest of a wider row. The whole
     * picture replaces the texture, for a system that cannot change a part.
     */
    private fun upload(x: Int, y: Int, columns: Int, rows: Int, bytes: ByteArray, offset: Int) {
      val pixels = buffers.stage(bytes, offset, columns * rows * 4)
      if (columns == width && rows == height) {
        GLES20.glTexImage2D(GLES20.GL_TEXTURE_2D, 0, GLES20.GL_RGBA, width, height, 0,
          GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, pixels)
      } else {
        GLES20.glTexSubImage2D(GLES20.GL_TEXTURE_2D, 0, x, y, columns, rows,
          GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, pixels)
      }
      telemetry.add(Telemetry.UPLOADS)
      telemetry.add(Telemetry.OVERLAY_PIXELS, columns.toLong() * rows)
    }

    /**
     * Allocated once, by the first overlay, and cleared on the GPU: a visible
     * rectangle may join two notices and include pixels nobody ever uploads.
     */
    private fun bindOverlay() {
      GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, overlayTexture)
      if (allocated) return
      allocated = true
      GLES20.glTexImage2D(GLES20.GL_TEXTURE_2D, 0, GLES20.GL_RGBA, width, height, 0,
        GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, null)
      val framebuffer = buffers.results
      GLES20.glGenFramebuffers(1, framebuffer)
      GLES20.glBindFramebuffer(GLES20.GL_FRAMEBUFFER, framebuffer[0])
      GLES20.glFramebufferTexture2D(GLES20.GL_FRAMEBUFFER, GLES20.GL_COLOR_ATTACHMENT0,
        GLES20.GL_TEXTURE_2D, overlayTexture, 0)
      val complete = GLES20.glCheckFramebufferStatus(GLES20.GL_FRAMEBUFFER) == GLES20.GL_FRAMEBUFFER_COMPLETE
      if (complete) {
        GLES20.glClearColor(0f, 0f, 0f, 0f)
        GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)
      }
      GLES20.glBindFramebuffer(GLES20.GL_FRAMEBUFFER, 0)
      GLES20.glDeleteFramebuffers(1, framebuffer)
      if (!complete) upload(0, 0, width, height, ByteArray(width * height * 4), 0)
    }

    /** [sinceUs] is the time since the segment began; only scenes depend on it. */
    fun draw(transform: FloatArray, sourceWidth: Int, sourceHeight: Int, sinceUs: Long = 0) {
      // Contain-fit with black bars, like the Audience stage.
      val scale = min(width.toFloat() / sourceWidth, height.toFloat() / sourceHeight)
      val w = (sourceWidth * scale).roundToInt()
      val h = (sourceHeight * scale).roundToInt()
      picture(sinceUs, Video(transform, (width - w) / 2, (height - h) / 2, w, h))
    }

    fun drawBlank(sinceUs: Long = 0) = picture(sinceUs, null)

    /** Where the decoded picture goes, from the lower left corner. */
    private class Video(val transform: FloatArray, val x: Int, val y: Int, val w: Int, val h: Int)

    private fun picture(sinceUs: Long, video: Video?) {
      val since = telemetry.now()
      var painted = scenes && if (video == null) HostCastSkia.prepare(sinceUs, 0, null, 0, 0, 0, 0)
        else HostCastSkia.prepare(
          sinceUs, videoTexture, video.transform, video.x, height - video.y - video.h, video.w, video.h)
      if (scenes && !painted) scenePatch(sinceUs)
      drawVideo(video)
      if (painted && !HostCastSkia.draw(sinceUs)) {
        // It may have drawn a part. The same picture again, by upload.
        painted = false
        scenePatch(sinceUs)
        drawVideo(video)
      }
      if (!painted) drawOverlay()
      telemetry.sample(Telemetry.STAGE_COMPOSE, since)
    }

    /** The scene of this picture as pixels, once Rust gave up drawing it. */
    private fun scenePatch(sinceUs: Long) {
      while (true) {
        val parts = HostCastSkia.patch(sinceUs) ?: return
        val patch = Patch(width, height, parts[0] as IntArray, parts[1] as ByteArray, parts[2] as IntArray)
        if (overlay(patch)) return
        if (!HostCastSkia.uploadFailed()) throw CodecFailure("backend", "pipeline", "", "overlay upload")
      }
    }

    private fun drawVideo(video: Video?) {
      GLES20.glDisable(GLES20.GL_BLEND)
      GLES20.glViewport(0, 0, width, height)
      GLES20.glClearColor(0f, 0f, 0f, 1f)
      GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)
      if (video == null) return
      GLES20.glViewport(video.x, video.y, video.w, video.h)
      GLES20.glUseProgram(videoProgram)
      GLES20.glActiveTexture(GLES20.GL_TEXTURE0)
      GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, videoTexture)
      GLES20.glUniformMatrix4fv(GLES20.glGetUniformLocation(videoProgram, "transform"), 1, false,
        buffers.transform(video.transform))
      attributes(videoProgram, buffers.quad)
      GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)
    }

    private fun drawOverlay() {
      if (quads == 0) return
      GLES20.glViewport(0, 0, width, height)
      GLES20.glEnable(GLES20.GL_BLEND)
      GLES20.glBlendFunc(GLES20.GL_ONE, GLES20.GL_ONE_MINUS_SRC_ALPHA)
      GLES20.glUseProgram(overlayProgram)
      GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, overlayTexture)
      attributes(overlayProgram, buffers.regions)
      GLES20.glDrawArrays(GLES20.GL_TRIANGLES, 0, 6 * quads)
    }

    fun present(nanos: Long) {
      EGLExt.eglPresentationTimeANDROID(display, target, nanos)
      if (EGL14.eglSwapBuffers(display, target)) return
      val code = EGL14.eglGetError()
      // A lost context can be created again. A dead native window means the
      // encoder behind it went away.
      throw when (code) {
        EGL14.EGL_CONTEXT_LOST -> CodecFailure("gpu_context_lost", "pipeline", "", "eglSwapBuffers")
        EGL14.EGL_BAD_NATIVE_WINDOW, EGL14.EGL_BAD_SURFACE ->
          CodecFailure("backend", "encoder", "", "eglSwapBuffers $code")
        else -> CodecFailure("backend", "pipeline", "", "eglSwapBuffers $code")
      }
    }

    fun release() {
      if (scenes) HostCastSkia.close()
      EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT)
      EGL14.eglDestroySurface(display, target)
      EGL14.eglDestroyContext(display, context)
      EGL14.eglReleaseThread()
      EGL14.eglTerminate(display)
    }

    /** x, y, u and v per vertex. */
    private fun attributes(program: Int, vertices: FloatBuffer) {
      val position = GLES20.glGetAttribLocation(program, "position")
      val coordinate = GLES20.glGetAttribLocation(program, "coordinate")
      vertices.position(0)
      GLES20.glVertexAttribPointer(position, 2, GLES20.GL_FLOAT, false, 16, vertices)
      GLES20.glEnableVertexAttribArray(position)
      vertices.position(2)
      GLES20.glVertexAttribPointer(coordinate, 2, GLES20.GL_FLOAT, false, 16, vertices)
      GLES20.glEnableVertexAttribArray(coordinate)
    }

    private fun parameters(target: Int, filter: Int) {
      GLES20.glTexParameteri(target, GLES20.GL_TEXTURE_MIN_FILTER, filter)
      GLES20.glTexParameteri(target, GLES20.GL_TEXTURE_MAG_FILTER, filter)
      GLES20.glTexParameteri(target, GLES20.GL_TEXTURE_WRAP_S, GLES20.GL_CLAMP_TO_EDGE)
      GLES20.glTexParameteri(target, GLES20.GL_TEXTURE_WRAP_T, GLES20.GL_CLAMP_TO_EDGE)
    }

    private fun program(vertex: String, fragment: String): Int {
      fun shader(type: Int, source: String): Int = GLES20.glCreateShader(type).also {
        GLES20.glShaderSource(it, source)
        GLES20.glCompileShader(it)
        val ok = buffers.results.put(0, 0)
        GLES20.glGetShaderiv(it, GLES20.GL_COMPILE_STATUS, ok)
        check(ok[0] != 0) { "shader: " + GLES20.glGetShaderInfoLog(it) }
      }
      return GLES20.glCreateProgram().also {
        GLES20.glAttachShader(it, shader(GLES20.GL_VERTEX_SHADER, vertex))
        GLES20.glAttachShader(it, shader(GLES20.GL_FRAGMENT_SHADER, fragment))
        GLES20.glLinkProgram(it)
        val ok = buffers.results.put(0, 0)
        GLES20.glGetProgramiv(it, GLES20.GL_LINK_STATUS, ok)
        check(ok[0] != 0) { "program: " + GLES20.glGetProgramInfoLog(it) }
      }
    }

    private companion object {
      const val EGL_RECORDABLE_ANDROID = 0x3142
    }
  }
}
