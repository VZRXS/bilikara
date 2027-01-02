// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.os.Bundle
import android.view.WindowManager
import android.webkit.WebView
import androidx.activity.enableEdgeToEdge
import androidx.annotation.Keep

// Keep the original Java class and inherited JNI methods for native callers.
class NativeHostActivity : MainActivity()
open class MainActivity : TauriActivity() {
  private var networkReady = false
  private val webViewDiagnostics = HostWebViewDiagnostics(this)
  private val hostWindowControls = HostWindowControls(this)
  private val hostLocalPlayback = HostLocalPlayback(this)
  private val hostExports = HostExports(this)
  private val hostLocalVideo = HostLocalVideo(this)
  private val hostPlatform = HostPlatform(this, diagnostics = webViewDiagnostics, wifiDetection = HostWifiDetection(this),
    cameraPermission = CameraPermission(this))
  private val hostPresentation by lazy { HostPresentation(this).also { it.localPlayback = hostLocalPlayback } }

  // Gradle's APK versionName can differ from Tauri's base SemVer, especially
  // for preview/test builds. Rust reads this directly, not through HTTP input.
  @Keep
  fun installedAppVersion(): String = BuildConfig.VERSION_NAME

  @Keep
  fun showWebViewDiagnostics(webView: WebView) = webViewDiagnostics.show(webView)

  override fun onWebViewCreate(webView: WebView) {
    super.onWebViewCreate(webView)
    // Registered before the first load so a failed startup check can still ask.
    HostStartupNetwork.install(webView, this)
    webViewDiagnostics.checkOnCreate(webView)
  }

  @Keep
  fun installHostWindowControls(webView: WebView, origin: String): Boolean {
    if (!networkReady) return false
    hostExports.install(webView, origin)
    hostLocalVideo.install(webView, origin)
    hostPlatform.install(webView, origin)
    hostPresentation.install(webView, origin)
    hostLocalPlayback.install(webView, origin)
    return hostWindowControls.install(webView, origin)
  }

  internal fun closeHostPresentation() = hostPresentation.destroy()

  // Same-document Host page history supports the system Back gesture.
  override val handleBackNavigation: Boolean = true

  override fun onCreate(savedInstanceState: Bundle?) {
    // The router normally catches a reopen. Also cover a Host intent Android
    // queued before the old window started finishing (including Recents).
    if (HostRelaunch.defer(this)) {
      setVisible(false)
      finish()
      super.onCreate(savedInstanceState)
      return
    }
    HostRelaunch.attached(this)
    ModeNetworkPolicy.install(null) {
      runOnUiThread { networkReady = true }
    }
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
    HostWindowInsets.install(findViewById(android.R.id.content))
    // Foreground playback and external presentation, not a background wake lock.
    window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
  }

  override fun onStart() {
    super.onStart()
    hostLocalVideo.foreground(true)
  }

  override fun onStop() {
    hostLocalVideo.foreground(false)
    super.onStop()
  }

  override fun onResume() {
    super.onResume()
    HostMediaPlayback.foreground = true
    HostEndingService.watch(this)
    hostLocalPlayback.foreground(true)
    hostPresentation.setForeground(true)
  }

  override fun onConfigurationChanged(configuration: android.content.res.Configuration) {
    super.onConfigurationChanged(configuration)
    hostPresentation.onControllerDisplayChanged()
  }

  override fun onPause() {
    HostMediaPlayback.foreground = false
    hostLocalPlayback.foreground(false)
    hostPresentation.setForeground(false)
    super.onPause()
  }

  override fun finishAfterTransition() {
    // A return transition can delay isFinishing until after the launcher tap.
    HostRelaunch.finishing(this)
    super.finishAfterTransition()
  }

  override fun onDestroy() {
    // Publish before super forwards the last non-configuration destroy to Tao.
    HostRelaunch.destroyed(this)
    hostPlatform.close()
    webViewDiagnostics.destroy()
    hostLocalPlayback.destroy()
    hostLocalVideo.destroy()
    hostPresentation.destroy()
    super.onDestroy()
  }
}
