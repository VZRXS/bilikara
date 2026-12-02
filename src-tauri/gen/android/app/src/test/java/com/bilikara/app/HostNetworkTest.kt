package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class HostNetworkTest {
  @Test fun settingsActionAndReplyFollowSystemVersion() {
    val actions = mutableListOf<String>()
    assertEquals("wifi_settings", openHostWifiSettings(28) { actions.add(it) })
    assertEquals("internet_connectivity", openHostWifiSettings(29) { actions.add(it) })
    assertEquals(listOf("android.settings.WIFI_SETTINGS", "android.settings.panel.action.INTERNET_CONNECTIVITY"), actions)
  }
  @Test fun forwardsEventBurstsToRustAndIgnoresUnrelatedCapabilities() {
    val kinds = mutableListOf<Int>()
    val events = NetworkEvents<String> { kinds.add(it) }
    events.available(); events.links(); events.links()
    events.capabilities("wifi", true, false); events.capabilities("wifi", true, false)
    events.capabilities("wifi", true, true); events.lost("wifi")
    events.capabilities("wifi", true, true)
    assertEquals(listOf(1, 3, 3, 4, 4, 2, 4), kinds)
  }

  @Test fun countsDistinctFreshBssidsForTheConnectedSsidOnly() {
    val now = 100_000L
    val points = listOf(WifiAccessPoint("x", 1, 2412, -70, now), WifiAccessPoint("x", 1, 2412, -65, now),
      WifiAccessPoint("x", 2, 5200, -50, now), WifiAccessPoint("other", 3, 6000, -25, now),
      WifiAccessPoint("x", 4, 5955, -30, now - 60_001))
    assertEquals(WifiScanSummary(2, 5200, now), summarizeAccessPoints("x", points, now))
    assertNull(summarizeAccessPoints(null, points, now))
    assertNull(bssidNumber("02:00:00:00:00:00"))
    assertNull(bssidNumber("ff:ff:ff:ff:ff:ff"))
    assertEquals(0x020000000001L, bssidNumber("02:00:00:00:00:01"))
  }

  @Test fun permissionReplyDistinguishesDenialLocationOffAndBusyWithoutDoublePrompt() {
    val request = WifiPermissionRequest()
    val denied = WifiPermissionState(false, true, true)
    val blocked = denied.copy(canAskAgain = false)
    val noLocation = WifiPermissionState(true, false, false)
    var launches = 0
    val replies = mutableListOf<Pair<WifiPermissionState?, String?>>()
    fun ask(state: WifiPermissionState, foreground: Boolean) =
      request.request(state, foreground, { launches++ }, { value, code -> replies.add(value to code) })
    ask(denied, false); ask(denied, true); ask(denied, true); request.finish(denied)
    ask(blocked, true); ask(noLocation, true)
    assertEquals(1, launches)
    assertEquals(listOf(null to "permission_unavailable", null to "permission_request_busy", denied to null,
      blocked to null, noLocation to null), replies)
  }
}
