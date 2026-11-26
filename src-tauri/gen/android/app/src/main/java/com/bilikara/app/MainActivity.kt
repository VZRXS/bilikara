package com.bilikara.app

import android.os.Bundle
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.annotation.Keep

class MainActivity : TauriActivity() {
  companion object {
    @JvmStatic @Keep
    fun renderRemoteExport(spec: String, destination: String): Int = PlaylistExport.renderRemote(spec, destination)
  }
  private var networkReady = false
  private var waitingBootstrap: WebView? = null
  private val webViewDiagnostics = HostWebViewDiagnostics(this)
  private val hostWindowControls = HostWindowControls(this)
  private val hostExports = HostExports(this)
  private val hostPlatform = HostPlatform(this, diagnostics = webViewDiagnostics)
  private val hostPresentation by lazy { HostPresentation(this) }

  // Gradle's APK versionName can differ from Tauri's base SemVer, especially
  // for preview/test builds. Rust reads this directly, not through HTTP input.
  @Keep
  fun installedAppVersion(): String = BuildConfig.VERSION_NAME

  @Keep
  fun showWebViewDiagnostics(webView: WebView) = webViewDiagnostics.show(webView)

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    webViewDiagnostics.checkOnCreate(webView)
  }

  @Keep
  fun installHostWindowControls(webView: WebView, origin: String): Boolean {
    if (!networkReady) {
      waitingBootstrap = webView
      return false
    }
    hostExports.install(webView, origin)
    hostPlatform.install(webView, origin)
    hostPresentation.install(webView, origin)
    return hostWindowControls.install(webView, origin)
  }

  internal fun closeHostPresentation() = hostPresentation.destroy()

  // Same-document Host page history supports the system Back gesture.
  override val handleBackNavigation: Boolean = true

  override fun onCreate(savedInstanceState: Bundle?) {
    ModeNetworkPolicy.install(null) {
      runOnUiThread {
        networkReady = true
        waitingBootstrap?.reload()
        waitingBootstrap = null
      }
    }
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    HostWindowInsets.install(findViewById(android.R.id.content))
    // Foreground playback and external presentation, not a background wake lock.
    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
  }

  override fun onResume() {
    super.onResume()
    HostMediaPlayback.foreground = true
    hostPresentation.setForeground(true)
  }

  override fun onConfigurationChanged(configuration: android.content.res.Configuration) {
    super.onConfigurationChanged(configuration)
    hostPresentation.onControllerDisplayChanged()
  }

  override fun onPause() {
    HostMediaPlayback.foreground = false
    hostPresentation.setForeground(false)
    super.onPause()
  }

  override fun onDestroy() {
    webViewDiagnostics.destroy()
    hostPresentation.destroy()
    super.onDestroy()
  }
}
