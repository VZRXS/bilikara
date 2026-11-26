package com.bilikara.app

import java.net.NetworkInterface
import java.net.URI
import java.util.Collections

internal class RemoteTarget private constructor(val address: String, val port: Int) {
  val origin = "http://$address" + if (port == 80) "" else ":$port"
  // Keep the explicit port in storage so restoration uses the same QR validator.
  val entry = "http://$address:$port/remote"

  fun allows(raw: String): Boolean {
    val uri = try { URI(raw) } catch (_: Exception) { return false }
    return uri.scheme == "http" && uri.rawUserInfo == null && uri.host == address &&
      (uri.rawAuthority == "$address:$port" || port == 80 && uri.rawAuthority == address)
  }

  companion object {
    private val qr = Regex("""http://([0-9]{1,3}(?:\.[0-9]{1,3}){3}):([1-9][0-9]{0,4})/remote(?:/|\.html)?""")

    fun parse(raw: String?, localAddresses: Set<String>): RemoteTarget? {
      val match = qr.matchEntire(raw ?: return null) ?: return null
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
      return RemoteTarget(address, port)
    }

    fun onDevice(raw: String?): RemoteTarget? = try {
      val interfaces = Collections.list(NetworkInterface.getNetworkInterfaces())
      parse(raw, interfaces.flatMap { Collections.list(it.inetAddresses) }.mapNotNull { it.hostAddress }.toSet())
    } catch (_: Exception) { null }
  }
}
