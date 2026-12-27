// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteTargetTest {
  @Test fun publicInvitationStartsWithOnlyDocumentSiteAndSignalingProxyBypasses() {
    val site = "https://rtc.kevinx96.icu"
    val entry = "$site/remote.html#room=" + "R".repeat(27) + "&join=" + "J".repeat(43) + "&expires=100"
    val t = RemoteTarget.parse(entry, emptySet(), 99)!!
    val canonical = entry.replace("/remote.html#", "/remote#")
    assertEquals(canonical, t.entry)
    assertEquals(canonical, RemoteTarget.parse(canonical, emptySet(), 99)?.entry)
    assertEquals(site, t.origin)
    assertEquals(listOf("$site:443", "wss://rtc.kevinx96.icu:443"), t.proxyBypasses)
    assertTrue(t.allowsDocument(entry))
    assertTrue(t.allowsDocument("$site/remote.html"))
    for (path in listOf("/remote.html", "/remote")) {
      val document = site + path
      val invitation = document + "#" + entry.substringAfter('#')
      for (allowed in listOf(document, invitation)) {
        assertTrue(allowed, t.allowsDocument(allowed))
        assertTrue(t.allowsCamera(site, allowed))
      }
      for (rejected in listOf(document + "?", document + "#", document + "/",
        invitation.replace("#", "?flag=1#"), invitation.replace("=100", "=101"),
        invitation.replace("&join=J", "&join=X"), invitation.replace("#room=R", "#room=X"),
        invitation.replace("rtc.", "user@rtc."), invitation.replace(".icu/", ".icu.evil/"),
        invitation.replace(".icu/", ".icu:444/"), invitation.replace("https:", "http:"),
        invitation.replace(path+"#", "/other#"), invitation.replace(path+"#", "/x/.."+path+"#"))) {
        assertFalse(rejected, t.allowsDocument(rejected))
        assertFalse(rejected, t.allowsCamera(site, rejected))
      }
    }
    assertTrue(t.allows("$site/remote.css"))
    assertFalse(t.allowsDocument("$site/remote.css"))
    assertFalse(t.allowsDocument(entry.replace("R", "X")))
    assertTrue(t.allowsCamera(site, entry))
    assertFalse(t.allowsCamera("https://other.invalid", entry))
    assertFalse(t.allowsCamera(site, "$site/other"))
    val lan = RemoteTarget.parse("http://10.0.0.2:80/remote", emptySet())!!
    assertFalse(lan.allowsCamera(lan.origin, lan.entry))
    assertNull(RemoteTarget.parse(entry, emptySet(), 100))
    for (bad in listOf(entry.replace("https:", "http:"), entry.replace("rtc.", "x@rtc."),
      entry.replace(".icu/", ".icu.evil/"), entry.replace(".icu/", ".icu:443/"),
      entry.replace("html#", "html?#"), entry.replace("&join=", "&join=x"), entry.replace("=100", "=0100"),
      entry.replace("=100", "=9007199254740992"), entry+"\u0000", entry+"\n", entry+"&room=x", entry+"x".repeat(512))) {
      assertNull(RemoteTarget.parse(bad, emptySet(), 99))
    }
    for (bad in listOf("http://rtc.kevinx96.icu/remote.html", "$site:444/test",
      "https://user@rtc.kevinx96.icu/", "https://rtc.kevinx96.icu.evil/", "http://127.0.0.1/api/state",
      "https://stun.cloudflare.com:3478/", "wss://other.invalid/socket")) assertFalse(t.allows(bad))
    assertEquals(listOf("http://10.0.0.2:80"), RemoteTarget.parse("http://10.0.0.2:80/remote", emptySet())!!.proxyBypasses)
  }

  @Test fun acceptsOnlyCanonicalPrivateIpv4AndExplicitPort() {
    val local = setOf("10.1.2.3")
    for (ip in listOf("10.0.0.1", "172.16.0.1", "172.31.255.1", "192.168.1.1", "100.64.0.1", "100.127.0.1", "169.254.1.1")) {
      for (path in listOf("/remote", "/remote/", "/remote.html")) {
        assertEquals("http://$ip:80/remote", RemoteTarget.parse("http://$ip:80$path", local)?.entry)
      }
    }
    for (ip in listOf("127.0.0.1", "10.1.2.3", "172.32.0.1", "100.128.1.1", "100.63.0.1", "8.8.8.8",
        "10.1.256.1", "010.1.2.4", "0xa000001", "localhost", "[::1]", "user@10.0.0.1")) {
      assertNull(ip, RemoteTarget.parse("http://$ip:123/remote", local))
    }
    for (suffix in listOf("/remote", ":0/remote", ":65536/remote", ":01/remote", ":80//remote",
        ":80/remote?", ":80/remote#", ":80/a/../remote", ":80/remote\n")) {
      assertNull(suffix, RemoteTarget.parse("http://10.0.0.1$suffix", local))
    }
    assertNull(RemoteTarget.parse("https://10.0.0.1:443/remote", local))
  }

  @Test fun navigationResourcesAndMessagesShareOneOrigin() {
    val t = RemoteTarget.parse("http://10.0.0.2:8080/remote", emptySet())!!
    assertTrue(t.allows(t.origin))
    assertTrue(t.allows(t.origin + "/api/state?revision=1"))
    for (url in listOf("http://10.0.0.2", "http://10.0.0.2:8081", "https://10.0.0.2:8080",
        "http://127.0.0.1:8080", "http://10.0.0.2.evil:8080", "http://user@10.0.0.2:8080",
        "http://10.0.0.2:8080@192.168.1.2", "file:///tmp/file", "content://provider", "javascript:alert(1)")) {
      assertFalse(url, t.allows(url))
    }
    val standard = RemoteTarget.parse("http://10.0.0.2:80/remote", emptySet())!!
    assertTrue(standard.allows("http://10.0.0.2/api/state"))
    assertFalse(standard.allows("http://10.0.0.2:8080/api/state"))
  }

  @Test fun trampolineStartsExactlyOnceAfterDeathAndOnlyWhileOpen() {
    val gate = HandoffGate()
    assertFalse(gate.take(hostAlive = true, closing = false))
    assertFalse(gate.take(hostAlive = false, closing = true))
    assertTrue(gate.take(hostAlive = false, closing = false))
    assertFalse(gate.take(hostAlive = false, closing = false))
  }

  @Test fun pendingHandoffAndRetainedTaskResumeButSwipedTaskDoesNot() {
    assertTrue(ModeRoute.restore(true, ModeRoute.PENDING, emptySet()))
    assertTrue(ModeRoute.restore(true, 17, setOf(17)))
    assertFalse(ModeRoute.restore(true, 17, setOf(18)))
    assertFalse(ModeRoute.restore(false, 17, setOf(17)))
  }

  @Test fun handshakeTimeoutDoesNotCancelAnAcknowledgedHostDrain() {
    val gate = HandoffGate()
    assertTrue(gate.timedOut(hostAlive = true))
    assertFalse(gate.timedOut(hostAlive = false))
    gate.acknowledgeStop()
    assertFalse(gate.timedOut(hostAlive = true))
    assertFalse(gate.take(hostAlive = true, closing = false))
    assertTrue(gate.take(hostAlive = false, closing = false))
    assertFalse(gate.take(hostAlive = false, closing = false))
  }
}
