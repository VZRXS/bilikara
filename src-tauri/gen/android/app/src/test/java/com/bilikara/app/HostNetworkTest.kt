// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class HostNetworkTest {
  @Test fun pacingLinkOnlyReturnsFrequencyAndTransmitRateWithoutRequestingPermissions() {
    assertArrayEquals(longArrayOf(5240, 1253), pacingLinkResult(35) { 5240 to 1253 })
    assertArrayEquals(longArrayOf(2462, 206), pacingLinkResult(29) { 2462 to 206 })
    assertEquals(0, pacingLinkResult(35) { null }.size)
    assertEquals(0, pacingLinkResult(35) { 5240 to -1 }.size)
    assertEquals(0, pacingLinkResult(35) { throw SecurityException() }.size)
    var calls = 0
    assertEquals(0, pacingLinkResult(28) { calls++; 5240 to 1253 }.size)
    assertEquals(0, calls)
  }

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

  @Test fun privateScanPreservesFreshRowsInOrderForTheConnectedSsidOnly() {
    val now = 100_000L
    val radio24 = 0x100102030400L
    val radio5 = 0x1201020304f0L
    val points = listOf(WifiAccessPoint("x", radio24, 2412, -70, now), WifiAccessPoint("x", radio24, 2412, -65, now),
      WifiAccessPoint("x", radio5, 5200, -50, now - 20), WifiAccessPoint("other", 3, 6000, -25, now),
      WifiAccessPoint("x", 4, 5955, -30, now - 60_001), WifiAccessPoint("x", 0x020000000000L, 5200, -10, now))
    val scan = currentSsidRows("x", points, now)
    val rows = longArrayOf(radio24, 2412, -70, 1500, radio24, 2412, -65, 1500,
      radio5, 5200, -50, 1520, 0x020000000000L, 5200, -10, 1500)
    assertArrayEquals(longArrayOf(0, 2412) + rows, scanResult(0, scan, 2412, now + 1500))
    assertArrayEquals(longArrayOf(radio24, 2412, -65, radio24, radio24, radio5, 0x020000000000L),
      observationResult(radio24, 2412, -65, scan))
    assertArrayEquals(longArrayOf(3, 2412) + rows, scanResult(3, scan, 2412, now + 1500))
    assertTrue(currentSsidRows(null, points, now).isEmpty())
    assertNull(bssidNumber("not-a-bssid"))
    assertEquals(0x020000000000L, bssidNumber("02:00:00:00:00:00"))
    assertEquals(0xffffffffffffL, bssidNumber("ff:ff:ff:ff:ff:ff"))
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
