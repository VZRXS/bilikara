package com.bilikara.app

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.webkit.*
import kotlin.math.roundToInt
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import com.google.android.material.button.MaterialButton
import org.json.JSONObject

// Shared control roles for the loading fallback and the error page: one primary
// action, neutral secondary actions, 14dp corners and no Material shadow.
private fun MaterialButton.styleAction(primary: Boolean) {
  isAllCaps = false
  cornerRadius = (14 * resources.displayMetrics.density).roundToInt()
  insetTop = 0
  insetBottom = 0
  stateListAnimator = null
  elevation = 0f
  backgroundTintList = android.content.res.ColorStateList.valueOf(androidx.core.content.ContextCompat.getColor(context,
    if (primary) R.color.bilikara_primary else R.color.bilikara_secondary_fill))
  setTextColor(androidx.core.content.ContextCompat.getColor(context,
    if (primary) R.color.bilikara_on_primary else R.color.bilikara_secondary_text))
}

internal fun installRemoteBridge(view: WebView, target: RemoteTarget, onAction: (String) -> Unit) {
  if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
  WebViewCompat.addWebMessageListener(view, "BilikaraRemoteMode", setOf(target.origin)) {
      _, message, origin, main, _ ->
    if (!main || !target.allows(origin.toString()) || !target.allows(view.url.orEmpty()) ||
      message.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
    val raw = message.data ?: return@addWebMessageListener
    if (raw.length > 100) return@addWebMessageListener
    val action = runCatching { JSONObject(raw).getString("action") }.getOrNull()
    if (action == "hello" || action == "exit-remote-mode") onAction(action)
  }
}

/** Plain Activity. The LAN page never shares a WebView or bridges with Tauri. */
class RemoteModeActivity : AppCompatActivity() {
  private lateinit var frame: LinearLayout
  private lateinit var fallback: MaterialButton
  private var page: WebView? = null
  private var attempt = 0
  private var checkingBack = false
  private val deadline = RemoteLoadDeadline({ task, ms -> frame.postDelayed(task, ms) }, { frame.removeCallbacks(it) })
  private var exiting = false
  private var selection: ValueCallback<Array<Uri>>? = null
  private val picker = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
    val image = uri?.takeIf {
      it.scheme == "content" && it.authority != "$packageName.fileprovider" &&
        runCatching { contentResolver.getType(it)?.startsWith("image/") == true }.getOrDefault(false)
    }
    selection?.onReceiveValue(image?.let { arrayOf(it) })
    selection = null
  }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    if (RemoteModeRestart.awaitingStop) { finish(); return }
    val prefs = ModeRoute.preferences(this)
    val target = RemoteTarget.onDevice(prefs.getString("target", null))
    if (target == null) { ModeRoute.openHost(this); return }
    check(prefs.edit().putInt("task", taskId).commit())
    enableEdgeToEdge()
    frame = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
    setContentView(frame)
    HostWindowInsets.install(frame)
    fallback = MaterialButton(this).apply {
      setText(R.string.remote_mode_host)
      styleAction(primary = false)
      setOnClickListener { leave() }
    }
    // Give an old page its full header: the fallback never covers its menu.
    onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
      override fun handleOnBackPressed() {
        if (checkingBack) return
        val view = page
        if (view == null || !target.allows(view.url.orEmpty())) { leave(); return }
        checkingBack = true
        val url = view.url
        view.evaluateJavascript("typeof window.bilikaraRemoteBack === 'function' ? window.bilikaraRemoteBack() : " +
          "!(document.activeElement || document.body).dispatchEvent(new KeyboardEvent('keydown',{key:'Escape',bubbles:true,cancelable:true}))") { result ->
          checkingBack = false
          if (page !== view || url != view.url || exiting || isDestroyed || result == "true") return@evaluateJavascript
          if (result == "false") {
            if (view.canGoBack()) view.goBack() else leave()
          } else {
            androidx.appcompat.app.AlertDialog.Builder(this@RemoteModeActivity)
              .setMessage(R.string.remote_mode_leave_question)
              .setNegativeButton(android.R.string.cancel, null)
              .setPositiveButton(R.string.remote_mode_host) { _, _ -> leave() }.show()
          }
        }
      }
    })
    connect(target)
  }

  private fun connect(target: RemoteTarget) {
    val generation = ++attempt
    frame.removeAllViews()
    fallback.visibility = View.VISIBLE
    val actionHeight = (44 * resources.displayMetrics.density).roundToInt()
    frame.addView(fallback, LinearLayout.LayoutParams(-2, actionHeight).apply {
      gravity = Gravity.END
      marginEnd = (14 * resources.displayMetrics.density).roundToInt()
    })
    deadline.start { showError(target) }
    if (!ModeNetworkPolicy.install(target) {
        runOnUiThread { if (generation == attempt && !exiting && !isDestroyed && !isFinishing) load(target) }
      }) showError(target)
  }

  private fun load(target: RemoteTarget) {
    // Keep the native exit reachable while loading. Reveal the document once
    // its own header (or the old-page fallback) has claimed its final height.
    val view = WebView(this).apply { visibility = View.INVISIBLE }
    page = view
    view.settings.apply {
      userAgentString += " bilikaraRemoteMode/1"
      javaScriptEnabled = true
      domStorageEnabled = true
      allowFileAccess = false
      allowContentAccess = false
      setSupportMultipleWindows(false)
    }
    installRemoteBridge(view, target) { action ->
      if (page === view) when (action) {
        // A late handshake can hide the fallback without resizing an already
        // visible document. At the next navigation its height is decided anew.
        "hello" -> if (fallback.visibility == View.VISIBLE) {
          fallback.visibility = if (view.visibility == View.VISIBLE) View.INVISIBLE else View.GONE
        }
        "exit-remote-mode" -> leave()
      }
    }
    view.webViewClient = object : WebViewClient() {
      override fun shouldOverrideUrlLoading(v: WebView, request: WebResourceRequest): Boolean {
        if (target.allows(request.url.toString())) return false
        if (request.isForMainFrame && request.hasGesture() && request.url.scheme == "https") {
          runCatching { startActivity(Intent(Intent.ACTION_VIEW, request.url).addCategory(Intent.CATEGORY_BROWSABLE)) }
        }
        return true
      }
      override fun shouldInterceptRequest(v: WebView, request: WebResourceRequest): WebResourceResponse? {
        if (target.allows(request.url.toString())) return null
        val image = RemoteCover.fetch(request.url.toString(), request.method, request.isForMainFrame,
          request.requestHeaders.entries.firstOrNull { it.key.equals("Accept", ignoreCase = true) }?.value)
        if (image != null) return WebResourceResponse(image.type, null, 200, "OK",
          mapOf("X-Content-Type-Options" to "nosniff"), image.bytes.inputStream())
        return WebResourceResponse("text/plain", "UTF-8", 403, "Forbidden", emptyMap(), null)
      }
      override fun onPageStarted(v: WebView, url: String, icon: android.graphics.Bitmap?) {
        if (page !== v) return
        deadline.start { showError(target) }
        v.visibility = View.INVISIBLE
        fallback.visibility = View.VISIBLE
      }
      override fun onPageFinished(v: WebView, url: String) {
        if (page === v && url == v.url && target.allows(url)) {
          deadline.cancel()
          v.visibility = View.VISIBLE
        }
      }
      override fun onReceivedError(v: WebView, request: WebResourceRequest, error: WebResourceError) {
        if (request.isForMainFrame && page === v) showError(target)
      }
      override fun onReceivedHttpError(v: WebView, request: WebResourceRequest, response: WebResourceResponse) {
        if (request.isForMainFrame && page === v) showError(target)
      }
      override fun onRenderProcessGone(v: WebView, detail: RenderProcessGoneDetail): Boolean {
        if (page === v) showError(target)
        return true
      }
    }
    view.webChromeClient = object : WebChromeClient() {
      override fun onPermissionRequest(request: PermissionRequest) = request.deny()
      override fun onShowFileChooser(v: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
        if (selection != null || !target.allows(v.url.orEmpty())) { callback.onReceiveValue(null); return true }
        selection = callback
        try { picker.launch(arrayOf("image/*")) } catch (_: android.content.ActivityNotFoundException) {
          selection = null
          callback.onReceiveValue(null)
        }
        return true
      }
    }
    frame.addView(view, LinearLayout.LayoutParams(-1, 0, 1f))
    view.loadUrl(target.entry)
  }

  private fun discardPage() {
    attempt++
    deadline.cancel()
    checkingBack = false
    selection?.onReceiveValue(null)
    selection = null
    page?.let { view ->
      page = null
      frame.removeView(view)
      view.destroy()
    }
  }

  private fun showError(target: RemoteTarget) {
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
        setText(R.string.remote_mode_error)
      })
      val density = resources.displayMetrics.density
      fun action(label: Int, primary: Boolean, run: () -> Unit) = addView(MaterialButton(context).apply {
        setText(label)
        styleAction(primary)
        minWidth = (164 * density).roundToInt()
        setOnClickListener { run() }
      }, LinearLayout.LayoutParams(-2, (44 * density).roundToInt()).apply { topMargin = (8 * density).roundToInt() })
      action(R.string.remote_mode_retry, primary = true) { connect(target) }
      action(R.string.remote_mode_scan, primary = false) { leave(true) }
      action(R.string.remote_mode_host, primary = false) { leave() }
    }, LinearLayout.LayoutParams(-1, -1))
  }

  private fun leave(rescan: Boolean = false) {
    if (exiting) return
    exiting = true
    discardPage()
    ModeRoute.openHost(this, rescan)
  }

  override fun onDestroy() {
    discardPage()
    super.onDestroy()
  }
}
