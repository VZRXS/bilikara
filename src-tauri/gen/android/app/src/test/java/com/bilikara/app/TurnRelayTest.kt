// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.net.InetAddress
import org.junit.Assert.*
import org.junit.Test

class TurnRelayTest {
  private val publicIp = InetAddress.getByAddress(byteArrayOf(8, 8, 8, 8))

  @Test fun onlyPublicExactTcpTurnEndpointsAreEligible() {
    val resolve = { name: String -> assertEquals("relay.example.org.", name); arrayOf(publicIp) }
    for ((url, endpoint) in mapOf("turns:relay.example.org" to "relay.example.org:5349",
      "turn:relay.example.org?transport=tcp" to "relay.example.org:3478",
      "turns:Relay.EXAMPLE.org:443?transport=tcp" to "relay.example.org:443")) {
      assertEquals("https://$endpoint", TurnRelay.parse(url, resolve)?.bypass)
    }
    assertEquals("https://8.8.8.8:443", TurnRelay.parse("turn:8.8.8.8:443?transport=tcp")?.bypass)
    assertEquals("https://[2606:4700::1111]:443", TurnRelay.parse("turns:[2606:4700::1111]:443")?.bypass)
    assertNotNull(TurnRelay.parse("turns:[64:ff9b::808:808]"))
    assertNull(TurnRelay.parse("turns:[64:ff9b::a00:1]"))
    assertNull(TurnRelay.parse("turns:10.0.0.1:443") { arrayOf(publicIp) })
    for (url in listOf("https://relay.example.org", "stun:relay.example.org:3478", "turn:relay.example.org",
      "turn:relay.example.org?transport=udp", "turns:relay.example.org?transport=udp",
      "turns:*.example.org", "turns:example.org:22", "turns:example.org:0443", "turns:user@relay.example.org",
      "turns:relay.example.org/path", "turns:relay.example.org\n", "turns:localhost", "turns:my-host.local",
      "turns:127.1", "turns:2130706433", "turns:0177.0.0.1", "turns:[face]")) {
      var lookedUp = false
      assertNull(url, TurnRelay.parse(url) { lookedUp = true; arrayOf(publicIp) })
      assertFalse(url, lookedUp)
    }
    for (ip in listOf("127.0.0.1", "10.0.0.1", "192.168.1.2", "100.64.0.1", "169.254.169.254",
      "198.18.0.1", "::1", "fc00::1", "fe80::1", "2002::1", "2001:db8::1")) {
      val address = InetAddress.getByName(ip)
      assertNull(ip, TurnRelay.parse("turns:relay.example.org:443") { arrayOf(publicIp, address) })
    }
    assertNull(TurnRelay.parse("turns:relay.example.org") { emptyArray() })
  }

  @Test fun endingOrReplacingPeerRevokesGrantAndIgnoresStaleDnsAndProxyCallbacks() {
    val policies = mutableListOf<List<String>>()
    val completions = mutableListOf<() -> Unit>()
    val lease = TurnRelayLease { rules, applied -> policies += rules.map { it.bypass }; completions += applied }
    val relay = TurnRelay.parse("turns:8.8.8.8:443")!!
    val old = lease.reset()
    val peer = lease.reset()
    lease.grant(old, listOf(relay)) { fail("stale lookup") }
    assertTrue(policies.isEmpty())
    var acknowledgements = 0
    lease.grant(peer, listOf(relay)) { acknowledgements++ }
    assertEquals(listOf(listOf("https://8.8.8.8:443")), policies)
    assertEquals(0, acknowledgements)
    val next = lease.reset()
    completions[0]()
    assertEquals(0, acknowledgements)
    assertTrue(policies.last().isEmpty())
    lease.grant(next, listOf(relay)) { acknowledgements++ }
    completions.last()()
    assertEquals(1, acknowledgements)
    var returned = false
    lease.reset { returned = true }
    assertEquals(listOf(listOf("https://8.8.8.8:443"), emptyList(), listOf("https://8.8.8.8:443"), emptyList()), policies)
    assertFalse(returned)
    completions.last()()
    assertTrue(returned)
  }
}
