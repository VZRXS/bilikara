// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.LinkProperties
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.wifi.WifiInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.SystemClock
import androidx.core.content.ContextCompat
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

/** Per callback (default and Wi-Fi may refer to the same network). The Rust
 * monitor coalesces event bursts; never suppress an address or route change. */
internal class NetworkEvents<N>(private val notify: (Int) -> Unit) {
  private val capabilities = mutableMapOf<N, Pair<Boolean, Boolean>>()
  fun available() = notify(1)
  fun lost(network: N) { capabilities.remove(network); notify(2) }
  fun links() = notify(3)
  fun capabilities(network: N, wifi: Boolean, validated: Boolean) {
    val current = Pair(wifi, validated)
    if (capabilities.put(network, current) != current) notify(4)
  }
}

internal fun bssidNumber(value: String?): Long? {
  if (value == null || !MAC.matches(value)) return null
  return value.replace(":", "").toLong(16)
}
private val MAC = Regex("(?:[0-9a-fA-F]{2}:){5}[0-9a-fA-F]{2}")

internal class WifiAccessPoint(val ssid: String, val bssid: Long, val mhz: Int, val rssi: Int, val seenMs: Long)
internal fun currentSsidRows(ssid: String?, points: List<WifiAccessPoint>, now: Long): List<WifiAccessPoint> {
  if (ssid.isNullOrEmpty() || ssid == WifiManager.UNKNOWN_SSID) return emptyList()
  val rows = points.filter { it.ssid == ssid && now - it.seenMs in 0..60_000L }
  return if (rows.size <= 65535) rows else emptyList()
}

// Private JNI. Cache observations need only BSSIDs; active scans also need
// frequency, RSSI and sample age so Rust can select from valid radios.
internal fun observationResult(mac: Long, mhz: Int, rssi: Int, rows: List<WifiAccessPoint>): LongArray =
  longArrayOf(mac, mhz.toLong(), rssi.toLong()) + LongArray(rows.size) { rows[it].bssid }

internal fun scanResult(status: Long, rows: List<WifiAccessPoint>, current: Int, now: Long): LongArray {
  val result = LongArray(2 + 4 * rows.size)
  result[0] = status
  result[1] = current.toLong()
  rows.forEachIndexed { index, row ->
    val offset = 2 + 4 * index
    result[offset] = row.bssid
    result[offset + 1] = row.mhz.toLong()
    result[offset + 2] = row.rssi.toLong()
    result[offset + 3] = now - row.seenMs
  }
  return result
}

internal fun pacingLinkResult(sdk: Int, read: () -> Pair<Int, Int>?): LongArray {
  if (sdk < 29) return longArrayOf()
  val (frequency, tx) = try { read() } catch (_: SecurityException) { null } ?: return longArrayOf()
  if (frequency <= 0 || tx <= 0) return longArrayOf()
  return longArrayOf(frequency.toLong(), tx.toLong())
}

/** Process-owned JNI adapter. Only created in the Host process. */
internal class HostNetwork(private val context: Context) {
  private val connectivity = context.getSystemService(ConnectivityManager::class.java)
  private val wifi = context.getSystemService(WifiManager::class.java)

  private fun callback(notify: (Int) -> Unit) = object : ConnectivityManager.NetworkCallback() {
    val events = NetworkEvents<Network>(notify)
    override fun onAvailable(network: Network) = events.available()
    override fun onLost(network: Network) = events.lost(network)
    override fun onLinkPropertiesChanged(network: Network, properties: LinkProperties) = events.links()
    override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = events.capabilities(network,
      caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI), caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED))
  }

  fun register(notify: (Int) -> Unit) {
    // Without an explicit Handler (API 24/25) Android uses its separate
    // connectivity callback thread. Both registrations last for the Host process.
    val request = NetworkRequest.Builder().addTransportType(NetworkCapabilities.TRANSPORT_WIFI).build()
    runCatching { connectivity.registerDefaultNetworkCallback(callback(notify)) }
    runCatching { connectivity.registerNetworkCallback(request, callback(notify)) }
  }

  @Suppress("DEPRECATION")
  private fun connection(): WifiInfo? = wifi?.connectionInfo

  @Suppress("DEPRECATION")
  private fun scanRows(info: WifiInfo): List<WifiAccessPoint> {
    val points = wifi.scanResults.mapNotNull { result ->
      val address = bssidNumber(result.BSSID) ?: return@mapNotNull null
      val ssid = if (Build.VERSION.SDK_INT >= 33) result.wifiSsid?.toString()
        else result.SSID?.takeIf { it.isNotEmpty() }?.let { "\"$it\"" }
      ssid?.let { WifiAccessPoint(it, address, result.frequency, result.level, result.timestamp / 1000) }
    }
    return currentSsidRows(info.ssid, points, SystemClock.elapsedRealtime())
  }

  // Route-bound, two numbers only. No network identifiers, scan or permission prompt.
  @Suppress("DEPRECATION")
  fun pacingLink(local: Long): LongArray = pacingLinkResult(Build.VERSION.SDK_INT) {
    if (Build.VERSION.SDK_INT < 29) return@pacingLinkResult null
    for (network in connectivity.allNetworks) {
      val caps = connectivity.getNetworkCapabilities(network) ?: continue
      if (!caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
          caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) continue
      val links = connectivity.getLinkProperties(network) ?: continue
      if (links.linkAddresses.none { row ->
          val bytes = row.address.address
          bytes.size == 4 && bytes.fold(0L) { ip, byte -> (ip shl 8) or (byte.toLong() and 255L) } == local
        }) continue
      val info = if (Build.VERSION.SDK_INT >= 31) caps.transportInfo as? WifiInfo else connection()
      if (info != null) return@pacingLinkResult info.frequency to info.txLinkSpeedMbps
    }
    null
  }

  // Private JNI tuple. Only Rust's session-salted hash leaves the process.
  fun observation(): LongArray {
    val empty = longArrayOf()
    if (!context.wifiDetectionGranted() || !context.wifiLocationEnabled()) return empty
    val info = connection() ?: return empty
    val mac = bssidNumber(info.bssid) ?: return empty
    val cached = try { scanRows(info) } catch (_: SecurityException) { emptyList() }
    return observationResult(mac, info.frequency, info.rssi, cached)
  }

  /** Called on a Rust detection worker, never on the callback/UI thread. A
   * successful startScan only queues the scan; wait for the OS completion. */
  @Suppress("DEPRECATION")
  fun detect(timeoutMs: Long): LongArray {
    fun result(status: Long, scan: List<WifiAccessPoint> = emptyList(), current: Int = 0) =
      scanResult(status, scan, current, SystemClock.elapsedRealtime())
    if (!context.wifiDetectionGranted()) return result(1)
    if (!context.wifiLocationEnabled()) return result(2)
    val manager = wifi ?: return result(4)
    if (timeoutMs <= 0 || !manager.isWifiEnabled) return result(5)
    val deadline = SystemClock.elapsedRealtime() + timeoutMs.coerceAtMost(8000)
    val completed = CountDownLatch(1)
    var updated = false
    val receiver = object : BroadcastReceiver() {
      override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == WifiManager.SCAN_RESULTS_AVAILABLE_ACTION) {
          updated = intent.getBooleanExtra(WifiManager.EXTRA_RESULTS_UPDATED, false)
          completed.countDown()
        }
      }
    }
    try {
      ContextCompat.registerReceiver(context, receiver, IntentFilter(WifiManager.SCAN_RESULTS_AVAILABLE_ACTION),
        ContextCompat.RECEIVER_NOT_EXPORTED)
      try {
        val queued = manager.startScan()
        if (queued && !completed.await((deadline - SystemClock.elapsedRealtime()).coerceAtLeast(0),
            TimeUnit.MILLISECONDS)) return result(5)
        if (!context.wifiDetectionGranted()) return result(1)
        if (!context.wifiLocationEnabled()) return result(2)
        val info = connection() ?: return result(5)
        val scan = scanRows(info)
        if (!queued) return result(3, scan, info.frequency)
        if (!updated || scan.isEmpty()) return result(5)
        return result(0, scan, info.frequency)
      } finally { context.unregisterReceiver(receiver) }
    } catch (_: SecurityException) {
      return result(if (!context.wifiDetectionGranted()) 1 else if (!context.wifiLocationEnabled()) 2 else 5)
    }
  }
}
