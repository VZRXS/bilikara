// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class HostStartupNetworkTest {
  @Test fun onlyThePackagedStartupPageMayAskAndOnlyWithText() {
    for (query in listOf("vpn", "origin")) {
      assertTrue(HostStartupNetwork.accepts("http://tauri.localhost", true, true, query))
    }
    assertFalse(HostStartupNetwork.accepts("http://tauri.localhost", false, true, "vpn"))
    assertFalse(HostStartupNetwork.accepts("http://tauri.localhost", true, false, "vpn"))
    assertFalse(HostStartupNetwork.accepts("https://tauri.localhost", true, true, "vpn"))
    assertFalse(HostStartupNetwork.accepts("http://127.0.0.1:8080", true, true, "vpn"))
    assertFalse(HostStartupNetwork.accepts("http://tauri.localhost.evil.test", true, true, "vpn"))
    assertFalse(HostStartupNetwork.accepts("http://tauri.localhost", true, true, "status"))
    assertFalse(HostStartupNetwork.accepts("http://tauri.localhost", true, true, null))
  }

  @Test fun vpnIsTrueOnlyForAKnownVpnTransportAndUnknownStaysUnknown() {
    assertEquals(true, HostStartupNetwork.vpn(capabilitiesKnown = true, vpnTransport = true))
    assertEquals(false, HostStartupNetwork.vpn(capabilitiesKnown = true, vpnTransport = false))
    // No service, no active network or no capabilities: unknown, not "off".
    assertNull(HostStartupNetwork.vpn(capabilitiesKnown = false, vpnTransport = true))
    assertEquals("{\"vpn\":true}", HostStartupNetwork.vpnReply(true))
    assertEquals("{\"vpn\":false}", HostStartupNetwork.vpnReply(false))
    assertEquals("{\"vpn\":null}", HostStartupNetwork.vpnReply(null))
  }

  @Test fun recordedOriginIsReportedOnlyAsAClass() {
    assertEquals("pending", HostStartupNetwork.recordedOrigin("about:blank"))
    assertEquals("local", HostStartupNetwork.recordedOrigin("http://tauri.localhost/android-alpha.html"))
    assertEquals("local", HostStartupNetwork.recordedOrigin("http://tauri.localhost"))
    assertEquals("other", HostStartupNetwork.recordedOrigin("http://tauri.localhost.evil.test/"))
    assertEquals("other", HostStartupNetwork.recordedOrigin("http://127.0.0.1:1234/bootstrap/secret"))
    assertEquals("unknown", HostStartupNetwork.recordedOrigin(null))
    assertEquals("{\"origin\":\"pending\"}", HostStartupNetwork.originReply("pending"))
  }

  @Test fun diagnosticsReportStatesTheVpnAndTheRecordedOriginClass() {
    assertEquals("VPN：已开启", HostStartupNetwork.diagnosticsLine(true))
    assertEquals("VPN：未开启", HostStartupNetwork.diagnosticsLine(false))
    assertEquals("VPN：无法判断", HostStartupNetwork.diagnosticsLine(null))
    assertEquals("启动检查被拒后记录的页面来源：本次未采样", HostStartupNetwork.originLine(null, null))
    assertEquals("启动检查被拒后记录的页面来源：首次 pending，最近 local",
      HostStartupNetwork.originLine("pending", "local"))
  }

  @Test fun samplesBelongToTheCurrentWebView() {
    val slot = HostStartupNetwork.SampleSlot()
    val a = slot.next()
    a.record("pending")
    a.record("local")
    assertEquals("pending" to "local", slot.current.first to slot.current.last)
    // WebView A is replaced by B: B starts empty and a late callback from A's
    // listener cannot write into B's report.
    val b = slot.next()
    a.record("other")
    assertEquals(null to null, slot.current.first to slot.current.last)
    b.record("pending")
    assertEquals("pending" to "pending", slot.current.first to slot.current.last)
    assertSame(b, slot.current)
  }
}
