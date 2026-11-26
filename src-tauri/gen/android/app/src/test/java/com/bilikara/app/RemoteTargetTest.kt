package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteTargetTest {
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
}
