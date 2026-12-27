// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.Context
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.view.Surface
import android.view.TextureView
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.annotation.Keep
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import android.net.Uri
import android.os.ParcelFileDescriptor
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicInteger
import kotlin.math.roundToInt

/** The Activity owns only the stage, native worker and device-local selection. */
@Keep
internal class HostLocalPlayback(private val activity: MainActivity) {
  private val main = Handler(Looper.getMainLooper())
  private val prefs by lazy { activity.getSharedPreferences("host-local-playback", Context.MODE_PRIVATE) }
  private var worker: Handler? = null
  private var thread: HandlerThread? = null
  private var player: AndroidLocalPlayer? = null // worker thread only
  private var webView: WebView? = null
  private var texture: TextureView? = null
  private var matte: View? = null
  private var waitingExecution: String? = null
  // The page document whose requests are served (main thread). A newer
  // document retires the previous one's execution before it is served.
  private var document: String? = null
  // Retirements whose audio release is not confirmed; fences replacements.
  private val retiring = AtomicInteger(0)
  @Volatile private var activeExecution: String? = null
  private var surface: Surface? = null
  private var originalBackground: android.graphics.drawable.Drawable? = null
  private var geometry: JSONObject? = null
  private var width = 0
  private var height = 0
  @Volatile private var foreground = false
  @Volatile private var destroyed = false
  private var settings = AndroidLocalPlayer.Settings()
  // Dual-screen Audience stage (main thread). The one decoder paints there
  // while the Audience page reports a visible stage, else into the Host stage.
  private var audienceFrame: FrameLayout? = null
  private var audienceWeb: WebView? = null
  private var audienceBackground: android.graphics.drawable.Drawable? = null
  private var audienceLease = 0L
  private var audienceTexture: TextureView? = null
  private var audienceMatte: View? = null
  private var audienceSurface: Surface? = null
  private var audienceGeometry: JSONObject? = null
  // The surface last handed to the worker; later moves are ordered after it.
  private var applied: Surface? = null
  private val capable by lazy {
    runCatching { nativeAvailable() }.getOrDefault(false)
  }

  external fun nativeAvailable(): Boolean
  private external fun nativeOpen(client: String, program: String): Int
  private external fun nativeValid(): Boolean
  private external fun nativeAudioEnd(): Long
  private external fun nativeRead(start: Long, key: Float, frames: Int, target: FloatArray): Boolean
  private external fun nativeClose()

  private fun startWorker(): Handler {
    worker?.let { return it }
    val executor = HandlerThread("bilikara-local-playback")
    executor.start()
    thread = executor
    return Handler(executor.looper).also { worker = it }
  }

  fun install(web: WebView, origin: String) {
    if (webView != null || !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
    val expected = Uri.parse(origin)
    if (expected.scheme != "http" || expected.host != "127.0.0.1" || expected.port <= 0) return
    webView = web
    originalBackground = web.background
    WebViewCompat.addWebMessageListener(web, "BilikaraAndroidLocal", setOf(origin)) {
        _, message, source, mainFrame, reply ->
      if (!mainFrame || source != expected || message.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
      val page = Uri.parse(web.url.orEmpty())
      if (page.scheme != expected.scheme || page.authority != expected.authority ||
          page.path !in listOf("/", "/index.html")) return@addWebMessageListener
      val raw = message.data ?: return@addWebMessageListener
      if (raw.length > 16384 || destroyed) return@addWebMessageListener
      val request = runCatching { JSONObject(raw) }.getOrNull() ?: return@addWebMessageListener
      val id = request.optInt("id")
      if (id <= 0) return@addWebMessageListener
      val body = request.optJSONObject("body") ?: JSONObject()
      val from = request.optString("document")
      if (from.isEmpty() || from.length > 128) return@addWebMessageListener
      if (request.optString("method") == "document") {
        retireDocument(from, reply, id)
        return@addWebMessageListener
      }
      // A replaced document's late requests can never reach the new execution.
      if (from != document) {
        answer(reply, id, error("native-document-unavailable"))
        return@addWebMessageListener
      }
      when (request.optString("method")) {
        "status" -> {
          if (available() && prefs.getBoolean("native", false)) ensureStage(web)
          answer(reply, id, status())
        }
        "preference" -> {
          val engine = body.optString("engine")
          if (engine == "legacy" || engine == "android" && available()) {
            prefs.edit().putBoolean("native", engine == "android").apply()
            if (engine == "android") ensureStage(web)
            answer(reply, id, status())
          } else answer(reply, id, error("native-unavailable"))
        }
        "surface" -> {
          geometry = body
          if (available() && prefs.getBoolean("native", false)) ensureStage(web)
          layoutStage()
          answer(reply, id, JSONObject())
        }
        "command" -> dispatch(id, body, reply)
      }
    }
  }

  private fun available() = capable && webView?.parent is FrameLayout
  private fun status(): JSONObject {
    val available = available()
    val reason = when {
      !capable -> "native-companion-unavailable"
      !available -> "native-stage-unavailable"
      else -> JSONObject.NULL
    }
    return JSONObject().put("configured", if (available && prefs.getBoolean("native", false)) "android" else "legacy")
      .put("platform", "android")
      .put("retirement_pending", retiring.get() > 0)
      .put("active_execution", activeExecution ?: JSONObject.NULL)
      .put("android", JSONObject().put("available", available).put("qualification", "experimental")
        .put("reason", reason).put("audience", true))
  }

  // Adopt a new page document. Its requests are served only after the
  // previous document's execution and audio sink are released on the worker.
  private fun retireDocument(next: String, reply: JavaScriptReplyProxy, id: Int) {
    document = next
    waitingExecution = null
    val executor = worker
    if (executor == null) { answer(reply, id, accepted()); return }
    retiring.incrementAndGet()
    executor.post {
      // An unconfirmed release keeps the fence; Legacy must not compete with it.
      if (closePlayer()) {
        retiring.decrementAndGet()
        answer(reply, id, accepted())
      } else answer(reply, id, retirementPending())
    }
  }

  private fun answer(reply: JavaScriptReplyProxy, id: Int, result: JSONObject) {
    val message = JSONObject().put("id", id).put("result", result).toString()
    main.post { if (!destroyed) runCatching { reply.postMessage(message) } }
  }

  private fun event(reply: JavaScriptReplyProxy, data: JSONObject) {
    val message = JSONObject().put("observation", data).toString()
    main.post { if (!destroyed) runCatching { reply.postMessage(message) } }
  }

  private fun error(code: String) = JSONObject().put("accepted", false).put("code", code)
  private fun retirementPending() = error("native-retirement-pending").put("retirement_pending", true)
  private fun accepted() = JSONObject().put("accepted", true)

  private fun dispatch(id: Int, command: JSONObject, reply: JavaScriptReplyProxy) {
    val op = command.optString("op")
    // A stop is always served: retirement must stay confirmable even when
    // the stage became unavailable after the execution started.
    if (op != "stop" && !available()) { answer(reply, id, error("native-unavailable")); return }
    if (op == "load" && !prefs.getBoolean("native", false)) {
      answer(reply, id, error("native-disabled"))
      return
    }
    if (op == "load" && retiring.get() > 0) {
      answer(reply, id, retirementPending())
      return
    }
    if (op == "load" && surface == null) {
      val execution = command.optString("execution_id")
      waitingExecution = execution
      webView?.let(::ensureStage)
      var tries = 0
      val wait = object : Runnable {
        override fun run() {
          if (destroyed || waitingExecution != execution) {
            answer(reply, id, error("cancelled"))
          } else if (surface != null) {
            waitingExecution = null
            dispatch(id, command, reply)
          } else if (++tries < 80) {
            main.postDelayed(this, 25)
          } else {
            waitingExecution = null
            answer(reply, id, error("native-surface-unavailable"))
          }
        }
      }
      main.post(wait)
      return
    }
    if (op == "stop" && waitingExecution == command.optString("execution_id")) waitingExecution = null
    // Surface capture happens on the owning UI thread. Its destruction is
    // forwarded in order and invalidates that execution rather than reusing it.
    val target = if (op == "load") target().also { applied = it } else surface
    val executor = startWorker()
    executor.post {
      val result = try {
        when (op) {
          "load" -> {
            require(player == null && target != null && target.isValid)
            val identity = command.getJSONObject("program")
            val epoch = command.getString("execution_id")
            val token = command.getString("client_id")
            require(epoch.length in 1..128 && token.length in 1..128)
            // The load carries its settings atomically.
            command.optJSONObject("settings")?.let { settings = AndroidLocalPlayer.Settings().updated(it) }
            val fd = nativeOpen(token, identity.toString())
            check(fd >= 0)
            player = AndroidLocalPlayer(
              executor, identity, epoch, target, ParcelFileDescriptor.adoptFd(fd), settings, nativeAudioEnd(),
              { nativeValid() }, { start, key, frames, pcm -> nativeRead(start, key, frames, pcm) },
              { data -> event(reply, data) }, { w, h -> main.post { width = w; height = h; layoutStage(); layoutAudience() } },
              { retireFailed() },
            )
            activeExecution = epoch
            player!!.start(command.optDouble("start_seconds", 0.0), command.optBoolean("play") && foreground,
              command.optBoolean("play"))
            accepted()
          }
          "settings" -> {
            // Only the executing program accepts updates; a retired or
            // delayed execution cannot change the next one's settings.
            if (!matches(command)) error("stale-program")
            else {
              settings = settings.updated(command)
              player?.settings(settings)
              accepted()
            }
          }
          "stop" -> {
            // Idempotent. A missing or different execution has no sink here.
            if (!matches(command) || closePlayer()) accepted()
            else { retiring.incrementAndGet(); retirementPending() }
          }
          "play", "pause", "seek" -> {
            val current = player
            if (current == null || !matches(command)) error("stale-program")
            else when (op) {
              "seek" -> accepted().put("seek_id", current.seek(command.getDouble("seconds"),
                (command.opt("play") as? Boolean), foreground))
              else -> { current.intent(op == "play", foreground); accepted() }
            }
          }
          else -> error("native-unsupported-command")
        }
      } catch (_: Exception) {
        if (op == "load" && player == null || matches(command)) {
          player?.failure("native-execution-failed")
          retireFailed()
        }
        error("native-command-failed")
      }
      answer(reply, id, result)
    }
  }

  private fun matches(command: JSONObject): Boolean = player?.matches(command) == true

  /** Worker only. True once the sink is released; pins follow the decoder. */
  private fun closePlayer(): Boolean {
    val previous = player
    player = null
    activeExecution = null
    return try { previous?.close() ?: true } finally { nativeClose() }
  }

  private fun retireFailed() {
    if (!closePlayer()) retiring.incrementAndGet()
  }

  fun foreground(active: Boolean) {
    foreground = active
    worker?.post { player?.foreground(active) }
  }

  fun destroy() {
    destroyed = true
    texture?.let { (it.parent as? ViewGroup)?.removeView(it) }
    matte?.let { (it.parent as? ViewGroup)?.removeView(it) }
    worker?.post { closePlayer(); thread?.quitSafely() }
  }

  /** The Audience surface while its page shows a stage, else the Host's. */
  private fun target(): Surface? {
    val other = audienceSurface
    return if (audienceFrame != null && audienceGeometry?.optBoolean("visible") == true && other?.isValid == true) other
      else surface
  }

  // Moves the picture only. The decoder, audio sink and clock keep running.
  private fun retarget() {
    val next = target() ?: return
    if (next === applied) return
    applied = next
    worker?.post { moveTo(next) }
  }

  /** Worker only. A surface the codec cannot adopt ends this execution
   * through the fenced Legacy fallback rather than the process. */
  private fun moveTo(next: Surface?) {
    val current = player ?: return
    try {
      current.retarget(next?.takeIf { it.isValid } ?: throw IllegalStateException("surface"))
    } catch (_: Exception) {
      current.failure("native-surface-lost")
      retireFailed()
    }
  }

  /** Main thread. A dual-screen Audience window (lease = presentation
   * generation) may receive the picture; it never issues engine commands. */
  fun attachAudience(lease: Long, frame: FrameLayout, web: WebView) {
    if (destroyed) return
    detachAudience()
    audienceLease = lease
    audienceFrame = frame
    audienceWeb = web
    audienceBackground = web.background
  }

  /** Main thread. Returns false for a stale or unknown Audience window. */
  fun audienceSurface(lease: Long, body: JSONObject): Boolean {
    if (destroyed || lease != audienceLease || audienceFrame == null) return false
    val numbers = listOf("x", "y", "width", "height").map { body.optDouble(it, 0.0) }
    val visible = body.optBoolean("visible") && numbers.all { it.isFinite() }
    audienceGeometry = JSONObject().put("visible", visible).put("x", numbers[0]).put("y", numbers[1])
      .put("width", numbers[2]).put("height", numbers[3])
    if (visible && available() && prefs.getBoolean("native", false)) ensureAudienceStage()
    layoutAudience()
    retarget()
    return true
  }

  /** Main thread. Returns the picture to the Host before the window goes. */
  fun detachAudience() {
    val frame = audienceFrame ?: return
    audienceFrame = null
    audienceGeometry = null
    retarget()
    audienceWeb?.background = audienceBackground
    audienceWeb = null
    audienceTexture?.let { frame.removeView(it) }
    audienceMatte?.let { frame.removeView(it) }
    audienceTexture = null
    audienceMatte = null
  }

  private fun ensureAudienceStage() {
    if (audienceTexture != null) return
    val frame = audienceFrame ?: return
    val web = audienceWeb ?: return
    val view = TextureView(frame.context)
    view.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
      private var own: Surface? = null
      override fun onSurfaceTextureAvailable(value: SurfaceTexture, width: Int, height: Int) {
        val created = Surface(value)
        own = created
        if (audienceTexture !== view) return
        audienceSurface = created
        retarget()
      }
      override fun onSurfaceTextureSizeChanged(value: SurfaceTexture, width: Int, height: Int) = Unit
      override fun onSurfaceTextureUpdated(value: SurfaceTexture) = Unit
      override fun onSurfaceTextureDestroyed(value: SurfaceTexture): Boolean {
        val retired = own
        own = null
        if (audienceSurface === retired) audienceSurface = null
        // Losing the Audience returns the picture to the Host stage; only a
        // missing Host stage ends the execution (fenced Legacy fallback).
        val painting = retired != null && applied === retired
        val fallback = surface
        if (painting) applied = fallback
        val executor = worker
        if (executor == null) { retired?.release(); return true }
        executor.post {
          if (painting) moveTo(fallback)
          retired?.release()
          value.release()
        }
        return false
      }
    }
    val background = View(frame.context).apply { setBackgroundColor(Color.BLACK) }
    frame.addView(background, frame.indexOfChild(web), FrameLayout.LayoutParams(1, 1))
    audienceMatte = background
    frame.addView(view, frame.indexOfChild(web), FrameLayout.LayoutParams(1, 1))
    audienceTexture = view
  }

  private fun layoutAudience() {
    val web = audienceWeb ?: return
    val view = audienceTexture
    val frame = audienceGeometry
    if (view == null || frame == null) {
      web.background = audienceBackground
      return
    }
    place(view, audienceMatte, web, frame, audienceBackground)
  }

  private fun ensureStage(web: WebView) {
    if (texture != null) return
    val parent = web.parent as? FrameLayout ?: return
    val view = TextureView(activity)
    view.surfaceTextureListener = object : TextureView.SurfaceTextureListener {
      override fun onSurfaceTextureAvailable(value: SurfaceTexture, width: Int, height: Int) {
        surface = Surface(value)
      }
      override fun onSurfaceTextureSizeChanged(value: SurfaceTexture, width: Int, height: Int) = Unit
      override fun onSurfaceTextureUpdated(value: SurfaceTexture) = Unit
      override fun onSurfaceTextureDestroyed(value: SurfaceTexture): Boolean {
        val retired = surface
        surface = null
        val executor = worker
        if (executor == null) { retired?.release(); return true }
        executor.post {
          player?.failure("native-surface-lost")
          retireFailed()
          retired?.release()
          value.release()
        }
        return false
      }
    }
    val background = View(activity).apply { setBackgroundColor(Color.BLACK) }
    parent.addView(background, parent.indexOfChild(web), FrameLayout.LayoutParams(1, 1))
    matte = background
    parent.addView(view, parent.indexOfChild(web), FrameLayout.LayoutParams(1, 1))
    texture = view
  }

  private fun layoutStage() {
    val frame = geometry ?: return
    val web = webView ?: return
    val view = texture ?: return
    place(view, matte, web, frame, originalBackground)
  }

  // Positions a stage beneath its WebView from CSS-pixel geometry.
  private fun place(view: TextureView, matte: View?, web: WebView, frame: JSONObject,
      background: android.graphics.drawable.Drawable?) {
    val visible = frame.optBoolean("visible")
    @Suppress("DEPRECATION") val scale = web.scale.takeIf { it.isFinite() && it > 0f }
      ?: web.resources.displayMetrics.density
    val w = if (visible) frame.optDouble("width", 1.0).times(scale).roundToInt().coerceIn(1, web.width.coerceAtLeast(1)) else 1
    val h = if (visible) frame.optDouble("height", 1.0).times(scale).roundToInt().coerceIn(1, web.height.coerceAtLeast(1)) else 1
    val params = view.layoutParams as FrameLayout.LayoutParams
    if (params.width != w || params.height != h) {
      params.width = w
      params.height = h
      view.layoutParams = params
    }
    view.x = web.x + if (visible) (frame.optDouble("x", 0.0) * scale).toFloat() else 0f
    view.y = web.y + if (visible) (frame.optDouble("y", 0.0) * scale).toFloat() else 0f
    matte?.let {
      if (it.layoutParams.width != w || it.layoutParams.height != h) {
        it.layoutParams = FrameLayout.LayoutParams(w, h)
      }
      it.x = view.x
      it.y = view.y
      it.visibility = if (visible) View.VISIBLE else View.INVISIBLE
    }
    val matrix = Matrix()
    if (width > 0 && height > 0) {
      val ratio = width.toFloat() / height
      val stageRatio = w.toFloat() / h
      matrix.setScale(minOf(1f, ratio / stageRatio), minOf(1f, stageRatio / ratio), w / 2f, h / 2f)
    }
    view.setTransform(matrix)
    if (visible) web.setBackgroundColor(Color.TRANSPARENT) else web.background = background
  }
}
