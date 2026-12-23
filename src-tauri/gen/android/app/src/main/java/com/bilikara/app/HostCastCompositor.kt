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
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference
import kotlin.math.min
import kotlin.math.roundToInt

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

  @JvmStatic @Keep
  fun open(
    path: String, source: Int, startUs: Long, endUs: Long, width: Int, height: Int,
    fpsNum: Int, fpsDen: Int, bitRate: Int, decoder: String, encoder: String,
  ): Long {
    require(width in 16..4096 && height in 16..4096 && width % 2 == 0 && height % 2 == 0)
    require(fpsNum > 0 && fpsDen > 0 && bitRate > 0 && endUs > startUs)
    require(source in SOURCE_PLAY..SOURCE_BLANK && encoder.isNotEmpty())
    require(source == SOURCE_BLANK || (path.isNotEmpty() && decoder.isNotEmpty()))
    val id = ids.getAndIncrement()
    val session = Session(
      path, source, startUs, endUs, width, height, fpsNum, fpsDen, bitRate, decoder, encoder)
    sessions[id] = session
    // Rust publishes a blank card and its complete schedule before next().
    // Never let the GL thread draw frame zero before that publication.
    if (source != SOURCE_BLANK) session.start()
    return id
  }

  /**
   * The next unit, packed as flags (bit 0 key, bit 1 end of stream), pts and
   * dts (big-endian longs), then Annex B bytes with SPS/PPS before every key.
   * Null when nothing arrived within [timeoutMs]. Throws once the pipeline failed.
   */
  @JvmStatic @Keep
  fun next(id: Long, timeoutMs: Int): ByteArray? =
    (sessions[id] ?: throw IllegalStateException("compositor closed")).take(timeoutMs)

  /** Premultiplied RGBA at the output size; used for frames drawn after this call. */
  @JvmStatic @Keep
  fun setOverlay(id: Long, rgba: ByteArray) {
    sessions[id]?.overlay(rgba)
  }

  @JvmStatic @Keep
  fun setCountdown(id: Long, rgba: ByteArray, nextUs: Long, top: Int, rows: Int, bands: ByteArray) {
    sessions[id]?.overlay(rgba, Countdown(nextUs, top, rows, bands))
  }

  internal class Countdown(
    val nextUs: Long, val top: Int, val rows: Int, val bands: ByteArray,
  ) {
    // The first image already includes the initial number. Keep the final
    // band until the muxer stops the segment, including audio drain.
    fun indexAt(pts: Long, width: Int): Int {
      if (pts < nextUs) return -1
      val last = bands.size / (width * rows * 4) - 1
      return min((pts - nextUs) / 1_000_000L, last.toLong()).toInt()
    }
  }

  private class Overlay(val rgba: ByteArray, val countdown: Countdown?)

  /**
   * Facts since the last call, see [Telemetry.take]. Samples are handed over
   * once; everything else is cumulative.
   */
  @JvmStatic @Keep
  fun facts(id: Long): LongArray = sessions[id]?.telemetry?.take() ?: LongArray(0)

  /** False when the pipeline did not end in time and still holds its codecs. */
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
      /** Texture uploads; each also stages its pixels in a direct buffer. */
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
  ) {
    val telemetry = Telemetry()
    private val queue = ArrayBlockingQueue<ByteArray>(24)
    private val slotUs = 1_000_000L * fpsDen / fpsNum
    private val outputFps = maxOf(1, (fpsNum.toDouble() / fpsDen).roundToInt())
    @Volatile private var failure: CodecFailure? = null
    @Volatile private var closed = false
    private val pendingOverlay = AtomicReference<Overlay?>(null)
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

    fun overlay(rgba: ByteArray, countdown: Countdown? = null) {
      require(rgba.size == width * height * 4) { "overlay size" }
      if (countdown != null) {
        require(source == SOURCE_BLANK && countdown.nextUs > 0)
        require(countdown.rows in 1..height && countdown.top in 0..(height - countdown.rows))
        require(countdown.bands.isNotEmpty() && countdown.bands.size % (countdown.rows * width * 4) == 0)
      }
      pendingOverlay.set(Overlay(rgba, countdown))
    }

    fun close(): Boolean {
      closed = true
      thread.join(3000)
      return !thread.isAlive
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
        encoder = MediaCodec.createByCodecName(encoderName)
        configure(encoder)
        val target = encoder.createInputSurface().also { encoderSurface = it }
        encoder.start()
        side = "pipeline"
        gl = Gl(target, width, height, telemetry)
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
            pendingOverlay.getAndSet(null)?.let { gl.overlay(it.rgba) }
            gl.draw(matrix, sourceWidth, sourceHeight)
            present(gl, pts)
            nextSlot = pts + slotUs
            lastPts = pts
          }
          if (ended || pts >= endUs) {
            decoderDone = true
            inputDone = true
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
        pendingOverlay.getAndSet(null)?.let {
          gl.overlay(it.rgba)
          countdown = it.countdown
          band = -1
        }
        countdown?.let {
          val selected = it.indexAt(pts, width)
          if (selected >= 0 && selected != band) {
            gl.countdown(it, selected)
            band = selected
          }
        }
        if (video != null) gl.draw(video.first, video.second.first, video.second.second) else gl.drawBlank()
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
            setInteger(MediaFormat.KEY_LEVEL, it.level)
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
  internal class GlBuffers(private val width: Int, height: Int) {
    private fun direct(bytes: Int) = ByteBuffer.allocateDirect(bytes).order(ByteOrder.nativeOrder())

    // GLES consumes client pixels during the call. Reuse one full-size
    // buffer even when a later countdown band comes from deep in the array.
    private val pixels by lazy(LazyThreadSafetyMode.NONE) { direct(width * height * 4) }
    private val matrix = direct(16 * Float.SIZE_BYTES).asFloatBuffer()
    val results = direct(2 * Int.SIZE_BYTES).asIntBuffer()
    val quad = direct(16 * Float.SIZE_BYTES).asFloatBuffer().apply {
      // x, y, u, v; v is flipped for the top-row-first overlay in its shader.
      put(floatArrayOf(-1f, -1f, 0f, 0f, 1f, -1f, 1f, 0f, -1f, 1f, 0f, 1f, 1f, 1f, 1f, 1f))
      flip()
    }

    fun transform(values: FloatArray): FloatBuffer = matrix.apply {
      clear()
      put(values)
      flip()
    }

    fun overlay(rgba: ByteArray): ByteBuffer = stage(rgba, 0, rgba.size)

    fun countdown(card: Countdown, index: Int): ByteBuffer {
      val size = width * card.rows * 4
      return stage(card.bands, index * size, size)
    }

    private fun stage(bytes: ByteArray, offset: Int, size: Int): ByteBuffer = pixels.apply {
      clear()
      put(bytes, offset, size)
      flip()
    }
  }

  /** EGL on the encoder's input Surface: video quad, then the overlay. */
  private class Gl(
    surface: Surface, private val width: Int, private val height: Int, private val telemetry: Telemetry,
  ) {
    private val display: EGLDisplay = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY)
    private val context: EGLContext
    private val target: EGLSurface
    val videoTexture: Int
    private val overlayTexture: Int
    private var hasOverlay = false
    private val videoProgram: Int
    private val overlayProgram: Int
    private val buffers = GlBuffers(width, height)

    init {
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
      parameters(GLES11Ext.GL_TEXTURE_EXTERNAL_OES)
      GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, overlayTexture)
      parameters(GLES20.GL_TEXTURE_2D)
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
        void main() { gl_Position = position; uv = vec2(coordinate.x, 1.0 - coordinate.y); }
        """,
        """
        precision mediump float; varying vec2 uv; uniform sampler2D overlay;
        void main() { gl_FragColor = texture2D(overlay, uv); }
        """,
      )
    }

    fun overlay(rgba: ByteArray) {
      val since = telemetry.now()
      telemetry.add(Telemetry.OVERLAYS)
      var visible = false
      var i = 3
      while (i < rgba.size) { if (rgba[i].toInt() != 0) { visible = true; break }; i += 4 }
      hasOverlay = visible
      if (!visible) return
      GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, overlayTexture)
      GLES20.glTexImage2D(GLES20.GL_TEXTURE_2D, 0, GLES20.GL_RGBA, width, height, 0,
        GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, buffers.overlay(rgba))
      telemetry.add(Telemetry.UPLOADS)
      telemetry.add(Telemetry.OVERLAY_PIXELS, width.toLong() * height)
      telemetry.sample(Telemetry.STAGE_OVERLAY_UPLOAD, since)
    }

    fun countdown(card: Countdown, index: Int) {
      val since = telemetry.now()
      GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, overlayTexture)
      GLES20.glTexSubImage2D(GLES20.GL_TEXTURE_2D, 0, 0, card.top, width, card.rows,
        GLES20.GL_RGBA, GLES20.GL_UNSIGNED_BYTE, buffers.countdown(card, index))
      telemetry.add(Telemetry.OVERLAYS)
      telemetry.add(Telemetry.UPLOADS)
      telemetry.add(Telemetry.OVERLAY_PIXELS, width.toLong() * card.rows)
      telemetry.sample(Telemetry.STAGE_OVERLAY_UPLOAD, since)
    }

    fun draw(transform: FloatArray, sourceWidth: Int, sourceHeight: Int) {
      val since = telemetry.now()
      GLES20.glDisable(GLES20.GL_BLEND)
      GLES20.glViewport(0, 0, width, height)
      GLES20.glClearColor(0f, 0f, 0f, 1f)
      GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)
      // Contain-fit with black bars, like the Audience stage.
      val scale = min(width.toFloat() / sourceWidth, height.toFloat() / sourceHeight)
      val w = (sourceWidth * scale).roundToInt()
      val h = (sourceHeight * scale).roundToInt()
      GLES20.glViewport((width - w) / 2, (height - h) / 2, w, h)
      GLES20.glUseProgram(videoProgram)
      GLES20.glActiveTexture(GLES20.GL_TEXTURE0)
      GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, videoTexture)
      GLES20.glUniformMatrix4fv(GLES20.glGetUniformLocation(videoProgram, "transform"), 1, false,
        buffers.transform(transform))
      quad(videoProgram)
      drawOverlay()
      telemetry.sample(Telemetry.STAGE_COMPOSE, since)
    }

    private fun drawOverlay() {
      if (!hasOverlay) return
      GLES20.glViewport(0, 0, width, height)
      GLES20.glEnable(GLES20.GL_BLEND)
      GLES20.glBlendFunc(GLES20.GL_ONE, GLES20.GL_ONE_MINUS_SRC_ALPHA)
      GLES20.glUseProgram(overlayProgram)
      GLES20.glBindTexture(GLES20.GL_TEXTURE_2D, overlayTexture)
      quad(overlayProgram)
    }

    fun drawBlank() {
      val since = telemetry.now()
      GLES20.glDisable(GLES20.GL_BLEND)
      GLES20.glViewport(0, 0, width, height)
      GLES20.glClearColor(0f, 0f, 0f, 1f)
      GLES20.glClear(GLES20.GL_COLOR_BUFFER_BIT)
      drawOverlay()
      telemetry.sample(Telemetry.STAGE_COMPOSE, since)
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
      EGL14.eglMakeCurrent(display, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT)
      EGL14.eglDestroySurface(display, target)
      EGL14.eglDestroyContext(display, context)
      EGL14.eglReleaseThread()
      EGL14.eglTerminate(display)
    }

    private fun quad(program: Int) {
      val position = GLES20.glGetAttribLocation(program, "position")
      val coordinate = GLES20.glGetAttribLocation(program, "coordinate")
      val quad = buffers.quad
      quad.position(0)
      GLES20.glVertexAttribPointer(position, 2, GLES20.GL_FLOAT, false, 16, quad)
      GLES20.glEnableVertexAttribArray(position)
      quad.position(2)
      GLES20.glVertexAttribPointer(coordinate, 2, GLES20.GL_FLOAT, false, 16, quad)
      GLES20.glEnableVertexAttribArray(coordinate)
      GLES20.glDrawArrays(GLES20.GL_TRIANGLE_STRIP, 0, 4)
    }

    private fun parameters(target: Int) {
      GLES20.glTexParameteri(target, GLES20.GL_TEXTURE_MIN_FILTER, GLES20.GL_LINEAR)
      GLES20.glTexParameteri(target, GLES20.GL_TEXTURE_MAG_FILTER, GLES20.GL_LINEAR)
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
