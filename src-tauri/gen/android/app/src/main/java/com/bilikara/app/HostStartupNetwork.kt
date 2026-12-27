// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.webkit.WebView
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONObject

/** Answers the packaged startup page without Tauri IPC, so it still works
 * after IPC failed: "vpn" (whether this app's active network is a VPN) and
 * "origin" (the class of URL wry recorded for the page, which it reports as
 * the IPC origin). Read-only, no permission beyond ACCESS_NETWORK_STATE, and
 * no address, URL or name leaves this object; only fixed classes do. */
internal object HostStartupNetwork {
  private const val ORIGIN = "http://tauri.localhost"

  /** Origin classes one WebView's startup page saw after ACL rejections, kept
   * for the WebView diagnostics report (to confirm the inferred cause).
   * Sampled after the rejection: only "pending" confirms the inference;
   * "local" may already reflect onPageStarted and does not exclude it. */
  internal class Samples {
    @Volatile var first: String? = null
      private set
    @Volatile var last: String? = null
      private set
    @Synchronized fun record(origin: String) { if (first == null) first = origin; last = origin }
  }

  /** Each WebView gets its own Samples and its listener writes only there, so
   * a late callback from a replaced WebView cannot reach the current report. */
  internal class SampleSlot {
    @Volatile var current = Samples()
      private set
    fun next(): Samples = Samples().also { current = it }
  }
  private val slot = SampleSlot()

  internal fun accepts(sourceOrigin: String, isMainFrame: Boolean, isString: Boolean, data: String?): Boolean =
    isMainFrame && sourceOrigin == ORIGIN && isString && (data == "vpn" || data == "origin")

  /** Unknown capabilities (no service, no active network) stay unknown. A
   * per-app VPN that excludes bilikara leaves no VPN on its active network. */
  internal fun vpn(capabilitiesKnown: Boolean, vpnTransport: Boolean): Boolean? =
    if (capabilitiesKnown) vpnTransport else null

  internal fun recordedOrigin(url: String?): String = when {
    url == null -> "unknown"
    url == "about:blank" -> "pending"
    url == ORIGIN || url.startsWith("$ORIGIN/") -> "local"
    else -> "other"
  }

  internal fun vpnReply(vpn: Boolean?): String = JSONObject().put("vpn", vpn ?: JSONObject.NULL).toString()

  internal fun originReply(origin: String): String = JSONObject().put("origin", origin).toString()

  internal fun diagnosticsLine(vpn: Boolean?): String =
    "VPN：${when (vpn) { true -> "已开启"; false -> "未开启"; null -> "无法判断" }}"

  internal fun originLine(first: String?, last: String?): String =
    "启动检查被拒后记录的页面来源：${if (first == null) "本次未采样" else "首次 $first，最近 ${last ?: first}"}"

  fun active(context: Context): Boolean? {
    val connectivity = context.getSystemService(ConnectivityManager::class.java) ?: return null
    val capabilities = runCatching { connectivity.getNetworkCapabilities(connectivity.activeNetwork) }.getOrNull()
    return vpn(capabilities != null, capabilities?.hasTransport(NetworkCapabilities.TRANSPORT_VPN) == true)
  }

  fun lastRejectedOriginLine(): String = slot.current.let { originLine(it.first, it.last) }

  /** The URL wry attaches to this WebView's IPC requests (read on the main
   * thread, where wry writes it). Diagnostic only: it never grants anything. */
  private fun wryRecordedUrl(webView: WebView): String? = runCatching {
    (WebViewCompat.getWebViewClient(webView) as? RustWebViewClient)?.currentUrl
  }.getOrNull()

  /** Before the first load, so the startup page can ask on any failure. A
   * failure to register leaves the ordinary startup unchanged. */
  fun install(webView: WebView, context: Context) {
    val samples = slot.next()
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
    runCatching {
      WebViewCompat.addWebMessageListener(webView, "BilikaraStartupNetwork", setOf(ORIGIN)) {
          view, message, sourceOrigin, isMainFrame, replyProxy ->
        val isString = message.type == WebMessageCompat.TYPE_STRING
        // Read the payload only after the frame, origin and type checks.
        if (!accepts(sourceOrigin.toString(), isMainFrame, isString, if (isString) message.data else null)) {
          return@addWebMessageListener
        }
        val reply = when (message.data) {
          "vpn" -> vpnReply(active(context))
          else -> recordedOrigin(wryRecordedUrl(view)).also(samples::record).let(::originReply)
        }
        replyProxy.postMessage(reply)
      }
    }
  }
}
