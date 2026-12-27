// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.net.NetworkInterface
import java.net.URI
import java.util.Collections

internal class RemoteTarget private constructor(val address: String, val port: Int, val entry: String,
                                               val expires: Long? = null) {
  val isPublic get() = expires != null
  val origin = if (isPublic) PUBLIC_ORIGIN else "http://$address" + if (port == 80) "" else ":$port"
  val proxyBypasses get() = if (isPublic) listOf("$PUBLIC_ORIGIN:443", "wss://$PUBLIC_HOST:443")
    else listOf("http://$address:$port")

  // WebView can report the inherited fragment on a redirect, or the bare
  // document URL for a network request and after history.replaceState.
  private val publicDocuments = if (isPublic) setOf(entry, entry.replace("/remote#", "/remote.html#"),
    "$PUBLIC_ORIGIN/remote", "$PUBLIC_ORIGIN/remote.html") else emptySet()
  fun allowsDocument(raw: String) = if (isPublic) raw in publicDocuments else allows(raw)
  fun allowsEarPlayback(sourceOrigin: String, document: String) = allowsLanRemotePage(sourceOrigin, document)
  /** This LAN Host's own Remote document (ear playback, history export). */
  fun allowsLanRemotePage(sourceOrigin: String, document: String): Boolean {
    if (isPublic || !allows(sourceOrigin) || !allows(document)) return false
    return URI(document).rawPath in setOf("/remote", "/remote/", "/remote.html")
  }
  fun allowsCamera(sourceOrigin: String, document: String) =
    isPublic && (sourceOrigin == origin || sourceOrigin == "$origin/") && allowsDocument(document)

  fun allows(raw: String): Boolean {
    val uri = try { URI(raw) } catch (_: Exception) { return false }
    if (isPublic) return uri.scheme == "https" && uri.rawAuthority == PUBLIC_HOST
    return uri.scheme == "http" && uri.rawUserInfo == null && uri.host == address &&
      (uri.rawAuthority == "$address:$port" || port == 80 && uri.rawAuthority == address)
  }

  companion object {
    private const val PUBLIC_HOST = "rtc.kevinx96.icu"
    private const val PUBLIC_ORIGIN = "https://$PUBLIC_HOST"
    private val room = Regex("""https://rtc\.kevinx96\.icu/remote(?:\.html)?#room=[A-Za-z0-9_-]{27}&join=[A-Za-z0-9_-]{43}&expires=([1-9][0-9]{0,15})""")
    private val qr = Regex("""http://([0-9]{1,3}(?:\.[0-9]{1,3}){3}):([1-9][0-9]{0,4})/remote(?:/|\.html)?""")

    fun parse(raw: String?, localAddresses: Set<String>, now: Long = System.currentTimeMillis()): RemoteTarget? {
      if (raw == null || raw.length > 512) return null
      room.matchEntire(raw)?.let {
        val expires = it.groupValues[1].toLong()
        if (expires <= now || expires > 9007199254740991L) return null
        return RemoteTarget(PUBLIC_HOST, 443, raw.replace("/remote.html#", "/remote#"), expires)
      }
      val match = qr.matchEntire(raw) ?: return null
      val (address, portText) = match.destructured
      val octets = address.split('.').map { part ->
        val value = part.toInt()
        if (value > 255 || value.toString() != part) return null
        value
      }
      val (a, b) = octets
      val privateIp = a == 10 || a == 172 && b in 16..31 || a == 192 && b == 168 ||
        a == 169 && b == 254 || a == 100 && b in 64..127
      val port = portText.toInt()
      if (!privateIp || port > 65535 || address in localAddresses) return null
      return RemoteTarget(address, port, "http://$address:$port/remote")
    }

    fun onDevice(raw: String?, now: Long = System.currentTimeMillis()): RemoteTarget? = try {
      val interfaces = Collections.list(NetworkInterface.getNetworkInterfaces())
      parse(raw, interfaces.flatMap { Collections.list(it.inetAddresses) }.mapNotNull { it.hostAddress }.toSet(), now)
    } catch (_: Exception) { null }
  }
}
