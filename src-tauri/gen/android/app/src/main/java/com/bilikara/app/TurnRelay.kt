// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.net.InetAddress

/** Only constructed for an exact, public TURN/TCP endpoint. Resolution runs off the UI thread. */
internal class TurnRelay private constructor(val bypass: String) {
  companion object {
    private val url = Regex("""(turns?):(\[[0-9a-fA-F:]+]|[a-zA-Z0-9.-]+)(?::([1-9][0-9]{0,4}))?(\?transport=tcp)?""")
    private val label = Regex("""[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?""")

    fun parse(raw: String, resolve: (String) -> Array<InetAddress> = InetAddress::getAllByName): TurnRelay? {
      if (raw.length > 512) return null
      val (scheme, name, number, tcp) = (url.matchEntire(raw) ?: return null).destructured
      if (scheme == "turn" && tcp.isEmpty()) return null
      val port = number.toIntOrNull() ?: if (scheme == "turns") 5349 else 3478
      if (port !in setOf(443, 3478, 5349)) return null
      val host = name.lowercase()
      val lookup = when {
        host.startsWith('[') -> {
          if (':' !in host) return null
          host.removeSurrounding("[", "]")
        }
        host.all { it.isDigit() || it == '.' } -> {
          val parts = host.split('.')
          if (parts.size != 4 || parts.any { it.toIntOrNull() !in 0..255 || it.toInt().toString() != it }) return null
          host
        }
        else -> {
          val labels = host.split('.')
          if (host.length > 253 || labels.size < 2 || !labels.all(label::matches) ||
            !labels.last().matches(Regex("[a-z]{2,63}")) ||
            labels.last() in setOf("localhost", "local", "internal", "invalid", "test", "onion", "arpa")) return null
          "$host." // Absolute lookup: do not use a local search domain.
        }
      }
      val addresses = runCatching {
        if (lookup.endsWith('.')) resolve(lookup) else arrayOf(InetAddress.getByName(lookup))
      }.getOrNull() ?: return null
      if (addresses.isEmpty() || !addresses.all(::publicAddress)) return null
      // Chromium's P2PSocketTcpBase resolves its proxy with an HTTPS URL for
      // both TCP and TLS. A scheme-less bypass would also open cleartext HTTP.
      return TurnRelay("https://$host:$port")
    }

    private fun publicAddress(ip: InetAddress): Boolean {
      if (ip.isAnyLocalAddress || ip.isLoopbackAddress || ip.isLinkLocalAddress ||
        ip.isSiteLocalAddress || ip.isMulticastAddress) return false
      val raw = ip.address
      // DNS64 on IPv6-only networks can synthesize the well-known NAT64 prefix.
      // Admit it only when its embedded IPv4 destination passes the same checks.
      if (raw.size == 16 && raw[0] == 0.toByte() && raw[1] == 0x64.toByte() &&
        raw[2] == 0xff.toByte() && raw[3] == 0x9b.toByte() && (4..11).all { raw[it] == 0.toByte() }) {
        return publicAddress(InetAddress.getByAddress(raw.copyOfRange(12, 16)))
      }
      val bytes = raw.map { it.toInt() and 255 }
      val (a, b, c) = bytes
      if (bytes.size == 16) {
        // Global unicast 2000::/3, excluding special assignments, documentation and 6to4.
        val special = a == 0x20 && b == 1 && (c < 2 || c == 0x0d && bytes[3] == 0xb8)
        val sixToFour = a == 0x20 && b == 2
        val documentation = a == 0x3f && b == 0xff && c < 0x10
        return a in 0x20..0x3f && !special && !sixToFour && !documentation
      }
      return a !in setOf(0, 10, 127) && a < 224 && !(a == 100 && b in 64..127) &&
        !(a == 192 && (b == 0 && c in setOf(0, 2) || b == 88 && c == 99)) &&
        !(a == 198 && (b in 18..19 || b == 51 && c == 100)) && !(a == 203 && b == 0 && c == 113)
    }
  }
}

/** Main-thread lease. A retired DNS lookup or proxy callback cannot authorize a later peer. */
internal class TurnRelayLease(private val install: (List<TurnRelay>, () -> Unit) -> Unit) {
  private var version = 0L
  private var installed = false

  fun reset(cleared: (() -> Unit)? = null): Long {
    version++
    // An explicit barrier also waits behind a previously queued revocation.
    if (installed || cleared != null) {
      installed = false
      install(emptyList()) { cleared?.invoke() }
    }
    return version
  }

  fun grant(ticket: Long, endpoints: List<TurnRelay>, ready: () -> Unit) {
    if (ticket != version || endpoints.isEmpty()) return
    installed = true
    install(endpoints) { if (ticket == version) ready() }
  }
}
