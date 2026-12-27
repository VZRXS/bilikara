// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewFeature
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import android.os.Handler
import android.os.Looper
import java.util.ArrayDeque

/** WebViewClient does not see every redirect hop. Enforce the same boundary
 * in Chromium's network stack, including service workers and subresources.
 * A bound, non-listening TCP port rejects traffic without exposing any data to
 * an existing loopback service. Keep the reservation for the process lifetime. */
internal object ModeNetworkPolicy {
  private val rejectPort by lazy {
    Socket().apply { bind(InetSocketAddress(InetAddress.getByAddress(byteArrayOf(127, 0, 0, 1)), 0)) }
  }

  private val main = Handler(Looper.getMainLooper())
  private val pending = ArrayDeque<() -> Unit>()

  fun install(target: RemoteTarget?, relays: List<TurnRelay> = emptyList(), ready: () -> Unit): Boolean {
    if (!WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE)) return false
    val reject = "http://127.0.0.1:${rejectPort.localPort}"
    val rules = ProxyConfig.Builder().removeImplicitRules()
    if (target == null) {
      rules.addProxyRule(reject, ProxyConfig.MATCH_HTTP).addDirect(ProxyConfig.MATCH_HTTPS)
        .addBypassRule("http://127.0.0.1").addBypassRule("http://localhost")
    } else {
      rules.addProxyRule(reject)
      target.proxyBypasses.forEach { rules.addBypassRule(it) }
      if (target.isPublic) relays.forEach { rules.addBypassRule(it.bypass) }
    }
    // ProxyOverride is process-wide and asynchronous. A delayed grant must
    // finish before its revocation or the next Activity's policy is applied.
    main.post {
      pending.addLast {
        ProxyController.getInstance().setProxyOverride(rules.build(), { main.post(it) }) {
          try { ready() } finally {
            pending.removeFirst()
            pending.peekFirst()?.invoke()
          }
        }
      }
      if (pending.size == 1) pending.first.invoke()
    }
    return true
  }
}
