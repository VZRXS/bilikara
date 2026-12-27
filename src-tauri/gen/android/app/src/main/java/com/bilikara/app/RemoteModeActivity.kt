// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.animation.ValueAnimator
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Rect
import android.graphics.drawable.ColorDrawable
import android.graphics.drawable.GradientDrawable
import android.graphics.drawable.InsetDrawable
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.PixelCopy
import android.view.ViewGroup
import android.widget.ImageView
import android.view.Gravity
import android.view.View
import android.webkit.*
import kotlin.math.roundToInt
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.appcompat.app.AppCompatDelegate
import androidx.core.content.FileProvider
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.google.android.material.button.MaterialButton
import org.json.JSONObject
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

// Shared control roles for the loading fallback and the error page: one primary
// action, neutral secondary actions, 14dp corners and no Material shadow.
private fun MaterialButton.styleAction(primary: Boolean, theme: String?) {
  isAllCaps = false
  cornerRadius = (14 * resources.displayMetrics.density).roundToInt()
  insetTop = 0
  insetBottom = 0
  stateListAnimator = null
  elevation = 0f
  backgroundTintList = android.content.res.ColorStateList.valueOf(if (primary) RemoteBuiltin.primary(theme)
    else androidx.core.content.ContextCompat.getColor(context, R.color.bilikara_secondary_fill))
  setTextColor(if (primary) RemoteBuiltin.onPrimary(theme)
    else androidx.core.content.ContextCompat.getColor(context, R.color.bilikara_secondary_text))
}

/** Call after show(): the shared floating panel (18dp corners, theme fill) and the
 * shared action roles, in place of Material's stock colours, square corners and
 * capitals. Only the button that goes ahead is primary. */
internal fun AlertDialog.paintPanel(theme: String?) {
  fun dp(value: Int) = (value * context.resources.displayMetrics.density).roundToInt()
  window?.setBackgroundDrawable(InsetDrawable(GradientDrawable().apply {
    cornerRadius = dp(18).toFloat()
    setColor(RemoteBuiltin.panel(theme))
  }, dp(16)))
  for (id in listOf(androidx.appcompat.R.id.alertTitle, android.R.id.message)) {
    findViewById<TextView>(id)?.setTextColor(RemoteBuiltin.ink(theme))
  }
  for (which in listOf(AlertDialog.BUTTON_POSITIVE, AlertDialog.BUTTON_NEGATIVE, AlertDialog.BUTTON_NEUTRAL)) {
    val button = getButton(which) as? MaterialButton ?: continue
    button.styleAction(primary = which == AlertDialog.BUTTON_POSITIVE, theme)
    button.insetTop = dp(2) // 44dp in the 48dp target
    button.insetBottom = dp(2)
    button.setPadding(dp(14), button.paddingTop, dp(14), button.paddingBottom)
    // Filled buttons need room between them, side by side or stacked, and the
    // same room below as at their right.
    (button.parent as? LinearLayout)?.run {
      dividerDrawable = GradientDrawable().apply { setSize(dp(8), dp(8)) }
      showDividers = LinearLayout.SHOW_DIVIDER_MIDDLE
      setPadding(paddingLeft, paddingTop, paddingRight, dp(10))
    }
  }
}

/** The bundled public page's explicit scan: the App's camera permission and its
 * settings page, answered on the same channel with the request's id. The Activity
 * decides whether the requesting document may use the camera at all. */
internal fun interface RemoteCameraRequests {
  fun handle(action: String, origin: String, reply: (JSONObject) -> Unit)
}

internal fun installRemoteBridge(view: WebView, target: RemoteTarget, camera: RemoteCameraRequests? = null,
  onAppearance: (theme: String?, language: String?) -> Unit = { _, _ -> }, onAction: (String) -> Unit) {
  if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
  WebViewCompat.addWebMessageListener(view, "BilikaraRemoteMode", setOf(target.origin)) {
      _, message, origin, main, reply ->
    if (!main || !target.allows(origin.toString()) || !target.allowsDocument(view.url.orEmpty()) ||
      message.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
    val raw = message.data ?: return@addWebMessageListener
    if (raw.length > 100) return@addWebMessageListener
    val message = runCatching { JSONObject(raw) }.getOrNull() ?: return@addWebMessageListener
    val action = message.opt("action") as? String ?: return@addWebMessageListener
    if (action == "camera-permission" || action == "open-app-settings") {
      val id = message.opt("id") as? String ?: return@addWebMessageListener
      if (camera == null || !id.matches(Regex("[A-Za-z0-9_-]{1,32}"))) return@addWebMessageListener
      camera.handle(action, origin.toString()) { result ->
        runCatching { reply.postMessage(result.put("id", id).toString()) }
      }
      return@addWebMessageListener
    }
    // The theme and language chosen in the page, both closed sets.
    if (action == "appearance") {
      onAppearance(RemoteBuiltin.theme(message.opt("theme") as? String), RemoteBuiltin.language(message.opt("language") as? String))
      return@addWebMessageListener
    }
    // Interface path or handshake tag only: no address, room or identity.
    if (action == "fallback-host-page") android.util.Log.i("bilikara", "Remote fallback: ${RemoteBuiltin.reason(message.opt("reason"))}")
    if (action in setOf("hello", "exit-remote-mode", "rescan-remote-mode", "fallback-host-page") ||
        target.isPublic && action in setOf("room-form", "room-left")) onAction(action)
  }
}

// Earlier hosted clients insert the form on their first request, after load.
// An already-authorized client also marks the document when its room is usable.
internal fun watchPublicRoom(view: WebView, deadline: RemoteLoadDeadline, currentDocument: () -> Boolean, ready: () -> Unit) {
  deadline.watchDocument({ result ->
    if (currentDocument()) {
      view.evaluateJavascript("""!!document.getElementById('internet-join-password') ||
        document.documentElement.dataset.remoteTransport === 'internet'""") { result(it == "true" && currentDocument()) }
    }
  }, ready)
}

private const val PROBE_TIMEOUT = 3000
private const val PROBE_LIMIT = 8 * 1024 * 1024

// A state larger than the bound cannot be judged here; the page decides.
private fun java.io.InputStream.readNBytesCompat(limit: Int): ByteArray? {
  val out = java.io.ByteArrayOutputStream()
  val buffer = ByteArray(16 * 1024)
  while (true) {
    val read = read(buffer)
    if (read < 0) return out.toByteArray()
    if (out.size() + read > limit) return null
    out.write(buffer, 0, read)
  }
}

// After a fallback the hosted room page asks for the room password again. The
// bundled page kept the one the user submitted for this session only; fill and
// submit it once, then forget it. The identity field restores itself.
private const val ROOM_AUTOFILL = """(()=>{const key="bilikara.builtinRemote.roomPassword";let value;
  try{value=sessionStorage.getItem(key)}catch{return}if(!value)return;
  // Earlier hosted pages insert the form only after their first request; wait
  // for it within the 65-second join deadline.
  let done=false;const observer=new MutationObserver(()=>fill());
  const fill=()=>{const input=document.getElementById("internet-join-password");if(done||!input)return;
    done=true;observer.disconnect();try{sessionStorage.removeItem(key)}catch{}input.value=value;
    input.dispatchEvent(new Event("input",{bubbles:true}));const form=input.form;if(form?.requestSubmit)form.requestSubmit()};
  observer.observe(document.documentElement,{childList:true,subtree:true});
  setTimeout(()=>{observer.disconnect();try{sessionStorage.removeItem(key)}catch{}},65000);fill()})()"""

/** Both Remote transports run without a Tauri WebView or Host bridges. */
class RemoteModeActivity : AppCompatActivity() {
  private lateinit var frame: LinearLayout
  private lateinit var fallback: MaterialButton
  private var page: WebView? = null
  private var earPlayback: RemoteEarPlayback? = null
  private var resumed = false
  private val recovery = RemoteDocumentRecovery(android.os.SystemClock::elapsedRealtime)
  private var attempt = 0
  private var checkingBack = false
  private val deadline = RemoteLoadDeadline({ task, ms -> frame.postDelayed(task, ms) }, { frame.removeCallbacks(it) })
  private var exiting = false
  private var roomLeft = false
  private var leavingRoom: Runnable? = null
  private var cameraRequest: PermissionRequest? = null
  private var cameraPrompt = false
  // The bundled public page asks before its own camera request (Pure K assistance scans).
  private val cameraPermission = CameraPermission(this)
  private val camera = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
    cameraPrompt = false
    cameraRequest?.let { request ->
      if (granted && cameraAllowed(request)) request.grant(arrayOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE))
      else request.deny()
    }
    cameraRequest = null
  }
  private lateinit var target: RemoteTarget
  // This Remote session starts with the App's bundled page. It falls back to the
  // Host-provided page at most once and never switches back within the session.
  @Volatile private var builtin = false
  private var fellBack = false
  private var builtinManifest: Set<String> = emptySet()
  private var theme: String? = null
  private var language: String? = null
  private var overlay: View? = null
  // Armed by a fallback, then bound to the next real document: a same-document
  // URL change (the restored invitation) must not consume it.
  private var autofillRoom = false
  private var autofillDocument = false
  private val documentGate = RemoteBuiltin.DocumentGate()
  private var relayLookup: Job? = null
  private val relayLease = TurnRelayLease { endpoints, applied ->
    if (!ModeNetworkPolicy.install(target, endpoints, applied) && endpoints.isEmpty()) applied()
  }
  private fun resetRelays(cleared: (() -> Unit)? = null): Long {
    relayLookup?.cancel()
    relayLookup = null
    return relayLease.reset(cleared)
  }

  private fun installTurnBridge(view: WebView) {
    if (!target.isPublic || !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
    val room = target.entry.substringAfter("#room=").substringBefore('&')
    WebViewCompat.addWebMessageListener(view, "BilikaraRoomTurn", setOf(target.origin)) { _, message, origin, main, reply ->
      if (!main || page !== view || exiting || !target.allows(origin.toString()) ||
        !target.allowsDocument(view.url.orEmpty()) || message.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
      val raw = message.data ?: return@addWebMessageListener
      if (raw.length > 4608) return@addWebMessageListener
      val input = runCatching { JSONObject(raw) }.getOrNull() ?: return@addWebMessageListener
      if (input.opt("room") != room) return@addWebMessageListener
      val id = input.opt("id") as? Int ?: return@addWebMessageListener
      val urls = input.optJSONArray("urls") ?: return@addWebMessageListener
      fun respond(ok: Boolean) = reply.postMessage(JSONObject().put("id", id).put("ok", ok).toString())
      if (urls.length() == 0) {
        resetRelays()
        return@addWebMessageListener
      }
      val ticket = resetRelays()
      if (id <= 0 || urls.length() > 8) { respond(false); return@addWebMessageListener }
      relayLookup = lifecycleScope.launch {
        val endpoints = withContext(Dispatchers.IO) {
          (0 until urls.length()).map { (urls.opt(it) as? String)?.let { value -> TurnRelay.parse(value) } }
        }
        if (endpoints.any { it == null }) respond(false)
        else relayLease.grant(ticket, endpoints.filterNotNull().distinctBy { it.bypass }) { respond(true) }
      }
    }
  }

  private fun installEarPlaybackBridge(view: WebView) {
    if (target.isPublic || !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
    WebViewCompat.addWebMessageListener(view, "BilikaraRemoteEarPlayback", setOf(target.origin)) { _, msg, origin, main, reply ->
      if (!main || page !== view || exiting || !target.allowsEarPlayback(origin.toString(), view.url.orEmpty()) ||
        msg.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
      val signal = msg.data ?: return@addWebMessageListener
      val playback = earPlayback ?: RemoteEarPlayback(
        changed = { RemoteEarPlaybackService.update(applicationContext, it) },
        sendToPage = { reply.postMessage(it) }
      ).also { earPlayback = it }
      playback.observe(signal, resumed)
    }
  }

  private fun releaseEarPlayback() {
    earPlayback?.observe("off", false)
    earPlayback = null
  }

  override fun onResume() {
    super.onResume()
    resumed = true
    earPlayback?.foregrounded()
    if (!::target.isInitialized || exiting) return
    val view = page
    if (view != null && target.allowsDocument(view.url.orEmpty())) {
      view.evaluateJavascript("window.dispatchEvent(new Event('remote-foreground'))", null)
    } else recoverMissingDocument()
  }

  private fun recoverMissingDocument() {
    if (!exiting && !isFinishing && !isDestroyed && recovery.takeRetry(resumed)) connect(target)
  }

  override fun onPause() {
    resumed = false
    // Keep the attached Remote WebView and its audio/clock running on screen-off.
    super.onPause()
  }
  private fun cameraAllowed(request: PermissionRequest) = !exiting &&
    target.allowsCamera(request.origin.toString(), page?.url.orEmpty()) &&
    PermissionRequest.RESOURCE_VIDEO_CAPTURE in request.resources
  // This instance's tag in its cache file names: a later instance (after a
  // recreation or a process restore) removes only files of instances that are gone.
  private val cacheOwner = RemoteCacheFiles.newOwner()
  // The page's image inputs. Each library or camera launch keeps its launcher
  // until its own result returns; a result goes only to the request that made
  // it, while that request's page document is still the current one.
  private val images: RemoteImageRequests<ValueCallback<Array<Uri>>, Uri> =
    RemoteImageRequests(object : RemoteImageRequests.Io<ValueCallback<Array<Uri>>, Uri> {
      override fun deliver(callback: ValueCallback<Array<Uri>>, result: Uri?) { callback.onReceiveValue(result?.let { arrayOf(it) }) }
      override fun launchLibrary(): Boolean = runCatching { picker.launch(arrayOf("image/*")) }.isSuccess
      override fun requestCamera(answer: (Boolean?) -> Unit) {
        cameraPermission.request { state, _ ->
          answer(when (state) {
            CameraPermissionPolicy.GRANTED -> true
            CameraPermissionPolicy.DENIED, CameraPermissionPolicy.BLOCKED -> false
            // No camera, or the request could not be shown.
            else -> null
          })
        }
      }
      override fun newCapture(): Pair<java.io.File, Uri> {
        val file = RemoteCacheFiles.captureFile(java.io.File(cacheDir, RemoteCacheFiles.CAPTURES), cacheOwner)
        return file to FileProvider.getUriForFile(this@RemoteModeActivity, "$packageName.fileprovider", file)
      }
      override fun launchCamera(uri: Uri): Boolean = runCatching { takePicture.launch(uri) }.isSuccess
      override fun notice(refused: Boolean) {
        android.widget.Toast.makeText(this@RemoteModeActivity,
          words(if (refused) R.string.remote_mode_camera_denied else R.string.remote_mode_camera_unavailable),
          android.widget.Toast.LENGTH_LONG).show()
      }
    })
  private val picker: androidx.activity.result.ActivityResultLauncher<Array<String>> =
    registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
      val image = uri?.takeIf {
        it.scheme == "content" && it.authority != "$packageName.fileprovider" &&
          runCatching { contentResolver.getType(it)?.startsWith("image/") == true }.getOrDefault(false)
      }
      images.libraryResult(image)
    }
  // A capture input (the LAN scanner's camera button) takes one photo with the
  // system camera into this App's private cache and hands only that photo over.
  private val takePicture: androidx.activity.result.ActivityResultLauncher<Uri> =
    registerForActivityResult(ActivityResultContracts.TakePicture()) { taken -> images.cameraResult(taken) }
  private val exports = RemoteExports(this, cacheOwner)

  // Native text beside the page speaks the App's language, not the system's.
  private fun words(id: Int): CharSequence = createConfigurationContext(android.content.res.Configuration().apply {
    fontScale = 0f
    language?.let { setLocale(java.util.Locale.forLanguageTag(it)) }
  }).getText(id)

  // Everything native around the page follows the App theme like the page does:
  // the inset strips, system bar icons, buttons, error text and dialogs.
  private fun paintAppearance() {
    delegate.localNightMode = if (RemoteBuiltin.night(theme)) AppCompatDelegate.MODE_NIGHT_YES
      else AppCompatDelegate.MODE_NIGHT_NO
    enableEdgeToEdge()
    val background = RemoteBuiltin.background(theme)
    window.setBackgroundDrawable(ColorDrawable(background))
    if (::frame.isInitialized) frame.setBackgroundColor(background)
    if (::fallback.isInitialized) fallback.apply {
      text = words(R.string.remote_mode_host)
      styleAction(primary = false, theme)
    }
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    RemoteCacheFiles.register(cacheOwner)
    // Files of an instance that is gone (recreated, or a process restore) have
    // no other owner left; this instance's own files are never touched.
    val cache = cacheDir
    Thread({ runCatching { RemoteCacheFiles.sweep(cache) } }, "bilikara-remote-cache-sweep").start()
    if (RemoteModeRestart.awaitingStop) { finish(); return }
    val prefs = ModeRoute.preferences(this)
    target = RemoteTargetStorage.read(prefs.getString("target", null)) ?: run { ModeRoute.openHost(this); return }
    check(prefs.edit().putInt("task", taskId).commit())
    theme = RemoteBuiltin.theme(prefs.getString("theme", null))
    language = RemoteBuiltin.language(prefs.getString("language", null))
    builtinManifest = runCatching {
      assets.open(RemoteBuiltin.MANIFEST).bufferedReader().use { RemoteBuiltin.parseManifest(it.readText()) }
    }.getOrDefault(emptySet())
    builtin = "remote.html" in builtinManifest && RemoteBuiltin.SCRIPT in builtinManifest
    // Paint the Remote page colour of this App's theme before any document frame.
    paintAppearance()
    frame = LinearLayout(this).apply {
      orientation = LinearLayout.VERTICAL
      setBackgroundColor(RemoteBuiltin.background(theme))
    }
    setContentView(frame)
    HostWindowInsets.install(frame, resizeForKeyboard = true)
    fallback = MaterialButton(this).apply {
      text = words(R.string.remote_mode_host)
      styleAction(primary = false, theme)
      setOnClickListener { leave() }
    }
    // Give an old page its full header: the fallback never covers its menu.
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        if (checkingBack) return
        val view = page
        if (view == null || !target.allowsDocument(view.url.orEmpty())) { leave(); return }
        checkingBack = true
        val url = view.url
        view.evaluateJavascript("typeof window.bilikaraRemoteBack === 'function' ? window.bilikaraRemoteBack() : " +
          "!(document.activeElement || document.body).dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}))") { result ->
          checkingBack = false
          if (page !== view || url != view.url || exiting || isDestroyed || result == "true") return@evaluateJavascript
          if (result == "false") {
            if (view.canGoBack()) view.goBack() else leave()
          } else {
            AlertDialog.Builder(this@RemoteModeActivity)
              .setMessage(words(R.string.remote_mode_leave_question))
              .setNegativeButton(words(android.R.string.cancel), null)
              .setPositiveButton(words(R.string.remote_mode_host)) { _, _ -> leave() }.show().paintPanel(theme)
          }
        }
      }
    })
    connect(target)
  }

  private fun connect(target: RemoteTarget) {
    recovery.missing = false
    if (target.expires?.let { it <= System.currentTimeMillis() } == true) {
      showError(target, R.string.remote_mode_expired)
      return
    }
    val generation = ++attempt
    frame.removeAllViews()
    fallback.visibility = View.VISIBLE
    val actionHeight = (44 * resources.displayMetrics.density).roundToInt()
    frame.addView(fallback, LinearLayout.LayoutParams(-2, actionHeight).apply {
      gravity = Gravity.END
      marginEnd = (14 * resources.displayMetrics.density).roundToInt()
    })
    deadline.start { showError(target) }
    // A LAN Host is probed natively while the WebView policy is applied: the
    // probe joins through /remote (no intermediate page in the WebView) and
    // selects the Host's own page only when the Host itself rejects the core
    // state contract. Network failure leaves the bundled page to retry.
    var policyReady = false
    var probeDone = !builtin || target.isPublic
    fun proceed() {
      if (policyReady && probeDone && generation == attempt && !exiting && !isDestroyed && !isFinishing) load(target)
    }
    if (!probeDone) lifecycleScope.launch {
      val probe = withContext(Dispatchers.IO) { probe(target) }
      if (generation != attempt) return@launch
      if (probe == RemoteBuiltin.Probe.HOST_PAGE && builtin) { builtin = false; fellBack = true }
      probeDone = true
      proceed()
    }
    if (!ModeNetworkPolicy.install(target) {
        runOnUiThread { policyReady = true; proceed() }
      }) showError(target)
  }

  private fun openLan(target: RemoteTarget, path: String) =
    // Direct, like the WebView's LAN bypass: never through a system HTTP proxy.
    (java.net.URL(target.origin + path).openConnection(java.net.Proxy.NO_PROXY) as java.net.HttpURLConnection).apply {
      connectTimeout = PROBE_TIMEOUT
      readTimeout = PROBE_TIMEOUT
      instanceFollowRedirects = false
      useCaches = false
      CookieManager.getInstance().getCookie(target.origin)?.let { setRequestProperty("Cookie", it) }
    }

  /** The Host's LAN entry, made natively before each bundled document: it keeps
   * or (after a data reset retired the old one) issues the device cookie, so the
   * WebView never shows the intermediate entry page. Without any cookie and no
   * reply, the network entry path remains. Runs off the main thread. */
  private fun joinLan(target: RemoteTarget): RemoteBuiltin.Join {
    val cookies = CookieManager.getInstance()
    var answered = false
    try {
      val entry = openLan(target, "/remote")
      try {
        answered = RemoteBuiltin.entryAnswered(entry.responseCode)
        val header = entry.headerFields.entries.firstOrNull { it.key.equals("Set-Cookie", ignoreCase = true) }?.value
        RemoteBuiltin.entryCookie(header)?.let { cookies.setCookie(target.origin, it); cookies.flush() }
      } finally { entry.disconnect() }
    } catch (_: java.io.IOException) {
    } catch (_: RuntimeException) {
    }
    return when {
      cookies.getCookie(target.origin)?.contains("bilikara_native=") == true -> RemoteBuiltin.Join.COOKIE
      answered -> RemoteBuiltin.Join.ANSWERED_WITHOUT_COOKIE
      else -> RemoteBuiltin.Join.UNREACHABLE
    }
  }

  private fun probe(target: RemoteTarget): RemoteBuiltin.Probe {
    return try {
      // A Host that answers its entry without a device cookie (the Python source
      // Host or an older one) serves its own page for the whole session.
      when (joinLan(target)) {
        RemoteBuiltin.Join.COOKIE -> {}
        RemoteBuiltin.Join.ANSWERED_WITHOUT_COOKIE -> return RemoteBuiltin.Probe.HOST_PAGE
        RemoteBuiltin.Join.UNREACHABLE -> return RemoteBuiltin.Probe.UNKNOWN
      }
      val state = openLan(target, "/api/state")
      try {
        state.setRequestProperty("Accept", "application/json")
        val status = state.responseCode
        if (status !in 200..299) return RemoteBuiltin.classifyState(status, null)
        val bytes = state.inputStream.use { it.readNBytesCompat(PROBE_LIMIT) } ?: return RemoteBuiltin.Probe.UNKNOWN
        RemoteBuiltin.classifyState(status, RemoteBuiltin.stateShape(String(bytes, Charsets.UTF_8)))
      } finally { state.disconnect() }
    } catch (_: java.io.IOException) {
      RemoteBuiltin.Probe.UNKNOWN
    } catch (_: RuntimeException) {
      RemoteBuiltin.Probe.UNKNOWN
    }
  }

  private fun load(target: RemoteTarget) {
    // Keep the native exit reachable while loading. Reveal the document once
    // its own header (or the old-page fallback) has claimed its final height.
    val view = WebView(this).apply {
      visibility = View.INVISIBLE
      setBackgroundColor(RemoteBuiltin.background(theme))
    }
    page = view
    installTurnBridge(view)
    installEarPlaybackBridge(view)
    exports.install(view, target, { images.document }) { page === view && !exiting }
    view.settings.apply {
      userAgentString += " bilikaraRemoteMode/1"
      javaScriptEnabled = true
      mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
      domStorageEnabled = true
      allowFileAccess = false
      allowContentAccess = false
      setSupportMultipleWindows(false)
    }
    var roomFormReady = false
    var headerReady = false
    fun revealPublicRoom() {
      deadline.cancel()
      view.visibility = View.VISIBLE
    }
    fun claimExit() {
      // A room-form handshake claims the new UI. Older hosted forms are
      // detected separately on load and retain the system Back exit.
      if (headerReady && (!target.isPublic || roomFormReady) && fallback.visibility == View.VISIBLE) {
        fallback.visibility = if (view.visibility == View.VISIBLE) View.INVISIBLE else View.GONE
      }
    }
    val cameraRequests = RemoteCameraRequests { action, origin, reply ->
      val result = JSONObject()
      // Only the bundled public document, which alone may use the camera, of the current page.
      if (page !== view || exiting || !builtin || !documentGate.bundled ||
        !target.allowsCamera(origin, view.url.orEmpty())) {
        reply(result.put("ok", false).put("code", "permission_unavailable"))
      } else if (action == "camera-permission") {
        cameraPermission.request { state, error ->
          reply(if (state != null) result.put("ok", true).put("data", CameraPermissionPolicy.json(state))
            else result.put("ok", false).put("code", error))
        }
      } else {
        reply(if (runCatching { cameraPermission.openSettings() }.isSuccess) result.put("ok", true)
          else result.put("ok", false).put("code", "app_settings_unavailable"))
      }
    }
    installRemoteBridge(view, target, cameraRequests, onAppearance = { nextTheme, nextLanguage ->
      // Only the bundled document speaks for the App; a peer's own page does not.
      if (page === view && !exiting && builtin && documentGate.bundled && (nextTheme != null && nextTheme != theme || nextLanguage != null && nextLanguage != language)) {
        theme = nextTheme ?: theme
        language = nextLanguage ?: language
        paintAppearance()
      }
    }) { action ->
      if (page === view) when (action) {
        // A late handshake can hide the fallback without resizing an already
        // visible document. At the next navigation its height is decided anew.
        "hello" -> { headerReady = true; claimExit(); if (target.isPublic) revealPublicRoom() }
        "exit-remote-mode" -> leave()
        "rescan-remote-mode" -> leave(true)
        "room-form" -> { roomFormReady = true; claimExit(); revealPublicRoom() }
        "room-left" -> { roomLeft = exiting; leavingRoom?.run() }
        "fallback-host-page" -> fallBack(view)
      }
    }
    view.webViewClient = object : WebViewClient() {
      override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean {
        if (target.allowsDocument(request.url.toString())) return false
        if (RemoteLinks.opensExternally(request.isForMainFrame, request.hasGesture(), request.url.scheme)) {
          runCatching { startActivity(Intent(Intent.ACTION_VIEW, request.url).addCategory(Intent.CATEGORY_BROWSABLE)) }
        }
        return true
      }
      override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest): WebResourceResponse? {
        builtinResponse(request)?.let { return it }
        if (if (request.isForMainFrame) target.allowsDocument(request.url.toString()) else target.allows(request.url.toString())) return null
        val image = RemoteCover.fetch(request.url.toString(), request.method, request.isForMainFrame,
          request.requestHeaders.entries.firstOrNull { it.key.equals("Accept", ignoreCase = true) }?.value)
        if (image != null) return WebResourceResponse(image.type, null, 200, "OK",
          mapOf("X-Content-Type-Options" to "nosniff"), image.bytes.inputStream())
        return WebResourceResponse("text/plain", "UTF-8", 403, "Forbidden", emptyMap(), null)
      }
      override fun onPageStarted(v: WebView, url: String, icon: android.graphics.Bitmap?) {
        if (page !== v) return
        images.documentChanged()
        releaseEarPlayback()
        exports.discard()
        resetRelays()
        cameraRequest?.deny()
        cameraRequest = null
        if (target.isPublic && !target.allowsDocument(url)) { showError(target); return }
        // A redirect starts the document again; keep the armed fill until it finishes.
        autofillDocument = autofillDocument || autofillRoom
        autofillRoom = false
        roomFormReady = false
        headerReady = false
        deadline.start { showError(target) }
        v.visibility = View.INVISIBLE
        fallback.visibility = View.VISIBLE
      }
      override fun onPageFinished(v: WebView, url: String) {
        val committed = v.url ?: return
        // The hosted form can strip its invitation fragment before this callback.
        val sameDocument = committed == url || target.isPublic && target.allowsDocument(committed) &&
          committed.substringBefore('#') == url.substringBefore('#')
        if (page === v && sameDocument && target.allowsDocument(url)) {
          if (!target.isPublic || roomFormReady) deadline.cancel()
          else watchPublicRoom(v, deadline, {
            val current = v.url.orEmpty()
            page === v && target.allowsDocument(current) && current.substringBefore('#') == committed.substringBefore('#')
          }) { fallback.visibility = View.GONE }
          v.visibility = View.VISIBLE
          hideOverlay()
          if (autofillDocument && target.isPublic) {
            autofillDocument = false
            v.evaluateJavascript(ROOM_AUTOFILL, null)
          }
        }
      }
      override fun onReceivedError(v: WebView, request: WebResourceRequest, error: WebResourceError) {
        if (request.isForMainFrame && page === v) showError(target)
      }
      override fun onReceivedHttpError(v: WebView, request: WebResourceRequest, response: WebResourceResponse) {
        if (request.isForMainFrame && page === v) showError(target)
      }
      override fun onRenderProcessGone(v: WebView, detail: RenderProcessGoneDetail): Boolean {
        if (page === v) {
          showError(target)
          recoverMissingDocument()
        }
        return true
      }
    }
    view.webChromeClient = object : WebChromeClient() {
      override fun onPermissionRequest(request: PermissionRequest) {
        if (page !== view || cameraPrompt || !cameraAllowed(request)) { request.deny(); return }
        val permission = android.Manifest.permission.CAMERA
        if (checkSelfPermission(permission) == android.content.pm.PackageManager.PERMISSION_GRANTED) {
          request.grant(arrayOf(PermissionRequest.RESOURCE_VIDEO_CAPTURE))
        } else {
          cameraRequest = request
          cameraPrompt = true
          camera.launch(permission)
        }
      }
      override fun onPermissionRequestCanceled(request: PermissionRequest) {
        if (cameraRequest === request) cameraRequest = null
      }
      override fun onShowFileChooser(v: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
        if (!target.allowsDocument(v.url.orEmpty())) { callback.onReceiveValue(null); return true }
        // The system camera is the LAN scanner's capture path only; a public room
        // keeps its live in-page camera and the photo library.
        images.open(callback, capture = !target.isPublic && RemoteCapture.wantsCamera(params.isCaptureEnabled, params.acceptTypes))
        return true
      }
    }
    frame.addView(view, LinearLayout.LayoutParams(-1, 0, 1f))
    view.loadUrl(target.entry)
  }

  /** Bundled Remote bytes for an allowlisted GET, or null for the network path.
   * A LAN document is bundled only once the Host has issued its device cookie. */
  private fun builtinResponse(request: WebResourceRequest): WebResourceResponse? {
    if (!builtin) return null
    if (request.isForMainFrame) {
      val served = builtinAsset(request)
      documentGate.mainFrame(served != null)
      return served
    }
    // A network document keeps its own scripts and styles: no mixed page.
    return if (documentGate.bundled) builtinAsset(request) else null
  }

  private fun builtinAsset(request: WebResourceRequest): WebResourceResponse? {
    val name = RemoteBuiltin.assetFor(target, request.url.toString(), request.method, request.isForMainFrame,
      builtinManifest) ?: return null
    if (request.isForMainFrame && !target.isPublic && joinLan(target) != RemoteBuiltin.Join.COOKIE) return null
    val bytes = runCatching { assets.open("${RemoteBuiltin.ASSET_ROOT}/$name").use { it.readBytes() } }
      .getOrNull() ?: return null
    val body = if (name != "remote.html") bytes else RemoteBuiltin.document(String(bytes, Charsets.UTF_8), target,
      nativeHost = !target.isPublic, theme = theme, language = language)?.toByteArray(Charsets.UTF_8) ?: return null
    val mime = RemoteBuiltin.mime(name)
    val text = mime.startsWith("text/") || mime == "application/json" || mime == "image/svg+xml"
    return WebResourceResponse(mime, if (text) "UTF-8" else null, 200, "OK", RemoteBuiltin.headers(target),
      body.inputStream())
  }

  /** The bundled page reported that the Host rejects its core contract. Reload
   * the same entry from the Host (or the hosted room page) once, behind a still
   * image of the current page. */
  private fun fallBack(view: WebView) {
    if (!builtin || fellBack || exiting || page !== view) return
    fellBack = true
    showOverlay {
      if (page !== view || exiting) return@showOverlay
      val reload = object : Runnable {
        override fun run() {
          frame.removeCallbacks(this)
          if (leavingRoom === this) leavingRoom = null
          if (page !== view || exiting) return
          builtin = false
          // The hosted room page removed its invitation fragment, so loading the
          // entry again would only change the fragment. Restore it and reload.
          if (target.isPublic) view.evaluateJavascript(
            "history.replaceState(null,'',${JSONObject.quote(target.entry)});location.reload()", null)
          else view.loadUrl(target.entry)
        }
      }
      if (!target.isPublic) { reload.run(); return@showOverlay }
      // One peer per room identity: leave before the hosted page joins again.
      autofillRoom = true
      leavingRoom = reload
      frame.postDelayed(reload, 3500)
      view.evaluateJavascript("""(()=>{const t=window.BilikaraRemoteTransport;
        if(t?.leaveAndroidRoom){t.leaveAndroidRoom(true);return true}
        t?.disconnect?.();return false})()""") { queued ->
        if (queued != "true" && leavingRoom === reload) reload.run()
      }
    }
  }

  private fun animationsEnabled() = if (Build.VERSION.SDK_INT >= 26) ValueAnimator.areAnimatorsEnabled()
    else Settings.Global.getFloat(contentResolver, Settings.Global.ANIMATOR_DURATION_SCALE, 1f) != 0f

  // A still image of the current page covers the reload; a solid theme colour
  // stands in when the window cannot be copied.
  private fun showOverlay(then: () -> Unit) {
    val image = ImageView(this).apply {
      setBackgroundColor(RemoteBuiltin.background(theme))
      scaleType = ImageView.ScaleType.FIT_XY
      isClickable = true
    }
    fun attach(bitmap: Bitmap?) {
      if (isDestroyed || isFinishing) return
      bitmap?.let(image::setImageBitmap)
      overlay?.let { (it.parent as? ViewGroup)?.removeView(it) }
      addContentView(image, ViewGroup.LayoutParams(-1, -1))
      overlay = image
      then()
    }
    if (Build.VERSION.SDK_INT < 26 || frame.width <= 0 || frame.height <= 0) { attach(null); return }
    val bitmap = Bitmap.createBitmap(frame.width, frame.height, Bitmap.Config.ARGB_8888)
    val origin = IntArray(2).also(frame::getLocationInWindow)
    try {
      PixelCopy.request(window, Rect(origin[0], origin[1], origin[0] + frame.width, origin[1] + frame.height), bitmap,
        { result -> attach(if (result == PixelCopy.SUCCESS) bitmap else null) }, Handler(Looper.getMainLooper()))
    } catch (_: IllegalArgumentException) {
      attach(null)
    }
  }

  private fun hideOverlay(immediately: Boolean = false) {
    val view = overlay ?: return
    overlay = null
    val remove = { (view.parent as? ViewGroup)?.removeView(view); Unit }
    if (immediately || !animationsEnabled()) remove()
    else view.animate().alpha(0f).setDuration(200).withEndAction(remove).start()
  }

  private fun discardPage(relaysCleared: (() -> Unit)? = null) {
    hideOverlay(immediately = true)
    releaseEarPlayback()
    attempt++
    deadline.cancel()
    checkingBack = false
    cameraRequest?.deny()
    cameraRequest = null
    images.documentChanged()
    exports.discard()
    page?.let { view ->
      page = null
      frame.removeView(view)
      view.destroy()
    }
    resetRelays(relaysCleared)
  }

  private fun showError(target: RemoteTarget, reason: Int = R.string.remote_mode_error) {
    if (exiting) { leavingRoom?.run(); return }
    recovery.missing = reason != R.string.remote_mode_expired
    discardPage()
    frame.removeAllViews()
    frame.addView(LinearLayout(this).apply {
      orientation = LinearLayout.VERTICAL
      gravity = Gravity.CENTER
      val inset = (20 * resources.displayMetrics.density).roundToInt()
      setPadding(inset, inset, inset, inset)
      addView(TextView(context).apply {
        gravity = Gravity.CENTER
        setPadding(0, 0, 0, inset)
        text = words(reason)
      })
      val density = resources.displayMetrics.density
      fun action(label: Int, primary: Boolean, run: () -> Unit) = addView(MaterialButton(context).apply {
        text = words(label)
        styleAction(primary, theme)
        minWidth = (164 * density).roundToInt()
        setOnClickListener { run() }
      }, LinearLayout.LayoutParams(-2, (44 * density).roundToInt()).apply { topMargin = (8 * density).roundToInt() })
      action(R.string.remote_mode_retry, primary = true) { connect(target) }
      action(R.string.remote_mode_scan, primary = false) { leave(true) }
      action(R.string.remote_mode_host, primary = false) { leave() }
    }, LinearLayout.LayoutParams(-1, -1))
  }

  // The error page may have no renderer left to execute leaveAndroidRoom().
  // Use an offline document at the same origin to remove just this room's key.
  private fun forgetUnavailableRoom(done: () -> Unit) {
    val room = target.entry.substringAfter("#room=").substringBefore('&')
    val key = JSONObject.quote("bilikara.internetRemote.room.$room")
    val cleanup = WebView(this)
    page = cleanup
    cleanup.settings.apply {
      javaScriptEnabled = true
      domStorageEnabled = true
      blockNetworkLoads = true
      allowFileAccess = false
      allowContentAccess = false
    }
    val finish = Runnable { if (page === cleanup) { deadline.cancel(); done() } }
    deadline.start { finish.run() }
    cleanup.webViewClient = object : WebViewClient() {
      override fun onPageFinished(view: WebView, url: String) {
        if (page === cleanup) view.evaluateJavascript("localStorage.removeItem($key)") { finish.run() }
      }
      override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        finish.run()
        return true
      }
    }
    cleanup.loadDataWithBaseURL(target.origin, "<!doctype html><title></title>", "text/html", "UTF-8", null)
  }

  private fun leave(rescan: Boolean = false) {
    if (exiting) return
    exiting = true
    val view = page
    fun finishReturn() {
      leavingRoom?.let { frame.removeCallbacks(it) }
      leavingRoom = null
      if (target.isPublic) {
        fun returnToHost() = discardPage { if (!isDestroyed && !isFinishing) ModeRoute.openHost(this, rescan) }
        if (roomLeft) returnToHost()
        else {
          discardPage()
          forgetUnavailableRoom(::returnToHost)
        }
      } else {
        discardPage()
        ModeRoute.openHost(this, rescan)
      }
    }
    if (view == null || !target.isPublic || !target.allowsDocument(view.url.orEmpty())) { finishReturn(); return }
    val finish = Runnable { finishReturn() }
    leavingRoom = finish
    // A dead renderer or a suspended peer cannot acknowledge departure.
    frame.postDelayed(finish, 3500)
    view.evaluateJavascript("""(()=>{const t=window.BilikaraRemoteTransport;
      if(t?.leaveAndroidRoom){t.leaveAndroidRoom();return true}
      t?.reportKtvAway?.(true);t?.disconnect?.();return false})()""") { queued ->
      if (queued != "true" && leavingRoom === finish) finish.run()
    }
  }

  override fun onDestroy() {
    leavingRoom?.let { frame.removeCallbacks(it) }
    leavingRoom = null
    discardPage()
    images.destroyed()
    RemoteCacheFiles.unregister(cacheOwner)
    super.onDestroy()
  }
}
