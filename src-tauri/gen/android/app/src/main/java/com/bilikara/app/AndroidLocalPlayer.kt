// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.os.Handler
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.view.Surface
import org.json.JSONObject
import kotlin.math.roundToLong

/** All codec, PCM and sink operations run on the same Activity-owned worker. */
internal class AndroidLocalPlayer(
  private val handler: Handler,
  private val program: JSONObject,
  private val execution: String,
  private var surface: Surface,
  private val source: ParcelFileDescriptor,
  private var settings: Settings,
  private val audioEnd: Long,
  private val valid: () -> Boolean,
  private val read: (Long, Float, Int, FloatArray) -> Boolean,
  private val emit: (JSONObject) -> Unit,
  private val size: (Int, Int) -> Unit,
  private val retire: () -> Unit,
) {
  companion object {
    const val RATE = 48000
    private const val CHUNK = 480
    private const val EXTRA_BUFFER = RATE / 12
    private val identityFields = listOf("playback_generation", "item_id", "item_incarnation_id",
      "selected_audio_variant_id", "artifact_set_id")
  }

  data class Settings(val volume: Float = 1f, val mute: Boolean = false,
    val key: Float = 0f, val delayMs: Int = 0) {
    fun updated(input: JSONObject) = Settings(
      input.optDouble("volume", volume.toDouble()).coerceIn(0.0, 4.0).toFloat(),
      input.optBoolean("muted", mute),
      input.optDouble("key_shift", key.toDouble()).coerceIn(-12.0, 12.0).toFloat(),
      input.optInt("av_delay_ms", delayMs).coerceIn(-5000, 5000),
    )
  }

  private val extractor = MediaExtractor()
  private var codec: MediaCodec? = null
  private var sink: AudioTrack? = null
  private lateinit var format: MediaFormat
  private val outputInfo = MediaCodec.BufferInfo()
  private val samples = FloatArray(CHUNK * 2)
  private val tick = Runnable { pump() }
  private var sequence = 0L
  private var seekId = 0L
  private var pendingSeek = 0L
  private var duration = 0L
  private var origin = 0L
  private var base = 0L
  private var end = 0L
  private var submitted = 0L
  private var cursor = 0L
  private var sampleCount = 0
  private var sampleOffset = 0
  private var lastAdvance = 0L
  private var nextCheck = 0L
  private var nextReport = 0L
  private var position = 0L
  private var initialFrame = false
  private var ready = false
  private var playing = false
  private var desired = false
  private var active = false
  private var closed = false
  private var ended = false
  private var inputEnded = false
  private var videoEnded = false
  private var outputIndex = -1
  private var framesRendered = 0L

  fun matches(command: JSONObject): Boolean {
    val other = command.optJSONObject("program") ?: return false
    return command.optString("execution_id") == execution
      && identityFields.all { program.optString(it) == other.optString(it) }
  }

  fun start(seconds: Double, play: Boolean, requested: Boolean) {
    extractor.setDataSource(source.fileDescriptor)
    val track = (0 until extractor.trackCount).firstOrNull {
      extractor.getTrackFormat(it).getString(MediaFormat.KEY_MIME)?.startsWith("video/") == true
    } ?: error("no-video")
    extractor.selectTrack(track)
    format = extractor.getTrackFormat(track)
    origin = extractor.sampleTime.coerceAtLeast(0)
    duration = format.getLong(MediaFormat.KEY_DURATION) * RATE / 1_000_000
    require(duration in 1..RATE.toLong() * 21600)
    size(format.getInteger(MediaFormat.KEY_WIDTH), format.getInteger(MediaFormat.KEY_HEIGHT))
    desired = requested
    active = play || !requested
    reset((seconds.coerceAtLeast(0.0) * RATE).roundToLong())
  }

  private fun reset(frame: Long) {
    handler.removeCallbacks(tick)
    releaseSink()
    codec?.release()
    codec = null
    position = frame.coerceIn(0, duration)
    val offset = settings.delayMs.toLong() * RATE / 1000
    base = if (position == 0L) minOf(0L, offset) else position
    cursor = base
    val audio = if (audioEnd > 0) audioEnd else duration
    end = maxOf(duration, audio + offset)
    submitted = 0
    lastAudioFrame = 0
    sampleOffset = 0
    sampleCount = 0
    ended = false
    initialFrame = false
    playing = false
    inputEnded = false
    videoEnded = false
    outputIndex = -1

    extractor.seekTo(origin + position * 1_000_000 / RATE, MediaExtractor.SEEK_TO_PREVIOUS_SYNC)
    val decoder = MediaCodec.createDecoderByType(format.getString(MediaFormat.KEY_MIME)!!)
    codec = decoder
    decoder.configure(format, surface, null, 0)
    decoder.setOnFrameRenderedListener({ rendered, _, _ ->
      if (codec === rendered && !closed) framesRendered++
    }, handler)
    decoder.start()
    val channel = AudioFormat.CHANNEL_OUT_STEREO
    val encoding = AudioFormat.ENCODING_PCM_FLOAT
    val minimum = AudioTrack.getMinBufferSize(RATE, channel, encoding)
    check(minimum > 0)
    sink = AudioTrack.Builder()
      .setAudioAttributes(AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA)
        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build())
      .setAudioFormat(AudioFormat.Builder().setSampleRate(RATE).setEncoding(encoding).setChannelMask(channel).build())
      .setBufferSizeInBytes(maxOf(minimum, EXTRA_BUFFER * 8))
      .setTransferMode(AudioTrack.MODE_STREAM).build()
    check(sink?.state == AudioTrack.STATE_INITIALIZED)
    applySinkVolume()
    nextCheck = 0
    lastAdvance = SystemClock.elapsedRealtime()
    handler.post(tick)
  }

  fun foreground(value: Boolean) {
    try { intent(desired, value) } catch (_: Exception) { failure("native-lifecycle-failed"); retire() }
  }

  fun intent(play: Boolean, foreground: Boolean) {
    desired = play
    active = foreground
    if (!desired || !active) {
      if (sink?.playState == AudioTrack.PLAYSTATE_PLAYING) sink?.pause()
      position = clock().coerceIn(0, duration)
      playing = false
      observe("paused")
    } else if (!ended) {
      lastAdvance = SystemClock.elapsedRealtime()
      if (initialFrame) sink?.play()
    }
  }

  fun seek(seconds: Double, play: Boolean?, foreground: Boolean): Long {
    require(seconds.isFinite())
    if (play != null) desired = play
    active = foreground
    val frame = (seconds.coerceIn(0.0, duration.toDouble() / RATE) * RATE).roundToLong()
    pendingSeek = ++seekId
    reset(frame)
    return seekId
  }

  /** Moves the picture to another window's surface (the dual-screen Audience
   * or back to the Host). The decoder, audio sink and clock stay untouched while
   * playing; a paused picture is re-decoded at its position so the new surface
   * is not left blank. A codec that refuses a new surface is reconfigured. */
  fun retarget(next: Surface) {
    if (next === surface || closed) return
    surface = next
    val media = codec ?: return
    if (!desired || !active) {
      // An ended program renders nothing more; a later seek reconfigures.
      if (!ended) reset(position)
      else runCatching { media.setOutputSurface(next) }
      return
    }
    try {
      media.setOutputSurface(next)
    } catch (_: Exception) {
      reset(clock().coerceIn(0, duration))
    }
  }

  fun settings(value: Settings) {
    val changedDelay = settings.delayMs != value.delayMs
    settings = value
    // Flush old samples when changing the signed mapping. A seek and a delay
    // edit use the same clock reset and decoder preroll on this serial worker.
    if (changedDelay && !ended) reset(clock().coerceIn(0, duration))
    applySinkVolume()
  }

  private fun applySinkVolume() {
    sink?.setVolume(if (settings.mute) 0f else settings.volume.coerceAtMost(1f))
  }

  // The consumed AudioTrack frame count is the master. The decode and write
  // cursors can be ahead by a whole buffer and are never reported as playback.
  private fun played(): Long = (sink?.playbackHeadPosition?.toLong()?.and(0xffffffffL) ?: 0)
    .coerceIn(0, submitted)
  private fun clock(): Long = base + played()

  private fun renderVideo(media: MediaCodec, master: Long) {
    // At most one frame waits at the output; decoder and audio remain bounded.
    if (!inputEnded) {
      val slot = media.dequeueInputBuffer(0)
      if (slot >= 0) {
        val buffer = media.getInputBuffer(slot) ?: error("video-input")
        val bytes = extractor.readSampleData(buffer, 0)
        if (bytes < 0) {
          media.queueInputBuffer(slot, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM)
          inputEnded = true
        } else {
          require(extractor.sampleFlags and MediaExtractor.SAMPLE_FLAG_ENCRYPTED == 0)
          media.queueInputBuffer(slot, 0, bytes, extractor.sampleTime, 0)
          extractor.advance()
        }
      }
    }
    if (videoEnded) return
    if (outputIndex < 0) outputIndex = media.dequeueOutputBuffer(outputInfo, 0)
    if (outputIndex < 0) return
    val eos = outputInfo.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0
    val frame = (outputInfo.presentationTimeUs - origin) * RATE / 1_000_000
    val wanted = if (initialFrame) master else position
    // Opening and seek preroll discard keyframe lead-in, not audible media.
    val hasFrame = outputInfo.size > 0 ||
      !eos && outputInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG == 0
    if (hasFrame && frame > wanted + RATE / 100 && initialFrame && wanted < duration) return
    val inRange = frame >= wanted - (if (initialFrame) RATE / 8 else RATE / 24)
    val render = hasFrame && inRange
    media.releaseOutputBuffer(outputIndex, render)
    outputIndex = -1
    if (eos) videoEnded = true
    if (render) initialFrame = true
  }

  private fun fill(audio: AudioTrack) {
    if (cursor >= end && sampleOffset == sampleCount) return
    if (submitted - played() >= EXTRA_BUFFER) return
    if (sampleOffset == sampleCount) {
      val count = minOf(CHUNK.toLong(), end - cursor).toInt()
      val offset = settings.delayMs.toLong() * RATE / 1000
      check(read(cursor - offset, settings.key, count, samples))
      val boost = settings.volume.coerceAtLeast(1f)
      if (boost > 1f) for (index in 0 until count * 2) samples[index] = (samples[index] * boost).coerceIn(-1f, 1f)
      sampleOffset = 0
      sampleCount = count * 2
      cursor += count
    }
    val written = audio.write(samples, sampleOffset, sampleCount - sampleOffset, AudioTrack.WRITE_NON_BLOCKING)
    check(written >= 0 && written % 2 == 0)
    sampleOffset += written
    submitted += written / 2
  }

  private fun pump() {
    if (closed) return
    try {
      val now = SystemClock.elapsedRealtime()
      if (now >= nextCheck) {
        if (!valid()) {
          failure("stale-program")
          retire()
          return
        }
        nextCheck = now + 200
      }
      val audio = sink ?: return
      val media = codec ?: return
      val play = desired && active && !ended
      if (!initialFrame || play) renderVideo(media, clock())
      if (!initialFrame && videoEnded && position >= duration - RATE / 4) initialFrame = true
      if (initialFrame && (!ready || pendingSeek != 0L)) {
        if (!ready) {
          ready = true
          observe("ready")
        }
        if (pendingSeek != 0L) {
          observe("seek-settled", JSONObject().put("seek_id", pendingSeek))
          pendingSeek = 0
        }
      }
      if (initialFrame && play) {
        repeat(4) { fill(audio) }
        if (audio.playState != AudioTrack.PLAYSTATE_PLAYING && submitted > 0) audio.play()
        val audible = played()
        if (audible > lastAudioFrame) lastAdvance = now
        lastAudioFrame = audible
        position = (base + audible).coerceIn(0, duration)
        if (!playing && audible > 0) {
          playing = true
          observe("playing")
        }
        if (cursor >= end && sampleOffset == sampleCount && audible >= submitted && videoEnded) {
          ended = true
          playing = false
          desired = false
          audio.pause()
          observe("eos")
        }
      }
      if (!ended && (play || !initialFrame) && now - lastAdvance > 5000) {
        failure("native-playback-stalled")
        retire()
        return
      }
      if (now >= nextReport && ready && !ended) {
        observe("position")
        nextReport = now + 250
      }
      handler.postDelayed(tick, if (play || !initialFrame) 5 else 100)
    } catch (_: Exception) {
      failure("native-decode-or-sink-failed")
      retire()
    }
  }

  private var lastAudioFrame = 0L

  private fun observe(type: String, data: JSONObject = JSONObject()) = emit(data.put("type", type)
    .put("seq", ++sequence).put("program", program).put("execution_id", execution)
    .put("position", position.toDouble() / RATE).put("duration", duration.toDouble() / RATE)
    .put("frames_rendered", framesRendered))

  fun failure(code: String) = observe("error", JSONObject().put("fatal", true).put("code", code))

  private fun releaseSink() {
    val old = sink
    sink = null
    if (old != null) {
      runCatching { old.pause(); old.flush() }
      old.release()
    }
  }

  /** True once the AudioTrack is released; decoder and file always close. */
  fun close(): Boolean {
    closed = true
    handler.removeCallbacks(tick)
    val released = runCatching { releaseSink() }.isSuccess
    runCatching { codec?.release() }
    codec = null
    runCatching { extractor.release() }
    runCatching { source.close() }
    return released
  }
}
