package com.bilikara.app

import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.util.concurrent.Executor

/** WebViewClient does not see every redirect hop. Enforce the same boundary
 * in Chromium's network stack, including service workers and subresources.
 * A bound, non-listening TCP port rejects traffic without exposing any data to
 * an existing loopback service. Keep the reservation for the process lifetime. */
internal object ModeNetworkPolicy {
  private val rejectPort by lazy {
    Socket().apply { bind(InetSocketAddress(InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1)), 0)) }
  }

  fun install(target: RemoteTarget?, ready: () -> Unit): Boolean {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return false
    val reject = "http://127.0.0.1:${rejectPort.localPort}"
    val rules = ProxyConfig.Builder().removeImplicitRules()
    if (target == null) {
      rules.addProxyRule(reject, ProxyConfig.MATCH_HTTP).addDirect(ProxyConfig.MATCH_HTTPS)
        .addBypassRule("http://127.0.0.1").addBypassRule("http://localhost")
    } else {
      rules.addProxyRule(reject)
      target.proxyBypasses.forEach { rules.addBypassRule(it) }
    }
    ProxyController.getInstance().setProxyOverride(rules.build(), Executor { it.run() }) { ready() }
    return true
  }
}
