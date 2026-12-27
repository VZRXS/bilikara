// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteEarPlaybackTest {
  @Test fun onlyForegroundAudioStartsButTrackChangesKeepOneLeaseAcrossLockScreen() {
    val updates = mutableListOf<String?>()
    val page = RemoteEarPlayback({ updates.add(it.ticket) }, { fail() })
    page.observe("waiting", true)
    page.observe("playing", false)
    assertTrue(updates.isEmpty())
    page.foregrounded()
    val first = page.ticket
    assertNotNull(first)
    page.observe("playing", false)
    page.observe("waiting", false)
    assertFalse(page.playing)
    page.observe("playing", false)
    page.observe("off", false)
    page.foregrounded()
    assertEquals(listOf(first, first, first, null), updates)
  }

  @Test fun systemStopDisarmsUntilPageAcknowledgesAndOldControlsCannotStopNewPlayback() {
    var stops = 0
    val page = RemoteEarPlayback({}, { stops++ })
    page.observe("playing", true)
    val first = page.ticket
    page.stop(first)
    page.observe("playing", true)
    page.foregrounded()
    assertNull(page.ticket)
    page.observe("off", true)
    page.observe("playing", true)
    val second = page.ticket
    assertNotNull(second)
    assertNotEquals(first, second)
    page.stop(first)
    assertEquals(second, page.ticket)
    assertEquals(1, stops)
  }

  @Test fun refusedOrEndedKeepAliveKeepsListeningAndRetriesWhenResumed() {
    val updates = mutableListOf<String?>()
    val page = RemoteEarPlayback({ updates.add(it.ticket) }, { fail("a lost keep-alive must not reach the page: $it") })
    page.observe("playing", true)
    val first = page.ticket!!
    page.lost(first)
    assertNull(page.ticket)
    // Track changes while still in the foreground do not retry a refused start.
    page.observe("waiting", true)
    page.observe("playing", true)
    assertNull(page.ticket)
    page.foregrounded()
    val second = page.ticket!!
    assertNotEquals(first, second)
    page.lost(first)
    assertEquals(second, page.ticket)
    page.observe("off", false)
    page.observe("playing", true)
    assertNotNull(page.ticket)
    assertEquals(listOf(first, null, second, null, page.ticket), updates)
  }

  @Test fun waitingDeadlineDoesNotSlideAndMediaPauseKeepsTheControlsAlive() {
    val controls = mutableListOf<String>()
    val locks = mutableListOf<String>()
    val wake = RemoteEarWake({ locks.add(it?.toString() ?: "indefinite") }, { locks.add("release") })
    val page = RemoteEarPlayback(wake::update, { controls.add(it) })
    page.observe("playing", true)
    val ticket = page.ticket!!
    page.observe("waiting", false)
    wake.update(page) // Repeated service start, same waiting interval.
    page.observe("playing", false) // Reacquire even after the OS timeout.
    page.mediaKey(ticket, false)
    page.observe("paused", false)
    assertEquals(ticket, page.ticket)
    page.mediaKey(ticket, true)
    page.observe("playing", false)
    page.stop(ticket)
    page.mediaKey(ticket, true)
    assertEquals(listOf("indefinite", "600000", "indefinite", "release", "indefinite", "release"), locks)
    assertEquals(listOf("pause", "play", "stop"), controls)
  }

  @Test fun onlySelectedLanRemoteDocumentCanControlPlayback() {
    val origin = "http://10.1.2.3:8020"
    val local = RemoteTarget.parse("$origin/remote", emptySet())!!
    assertTrue(local.allowsEarPlayback(origin, "$origin/remote#queue"))
    for (other in listOf("$origin/", "$origin/remote.js", "http://10.1.2.3:8021/remote",
      "http://10.1.2.4:8020/remote", "$origin/x/../remote")) assertFalse(local.allowsEarPlayback(origin, other))
    assertFalse(local.allowsEarPlayback("https://elsewhere.test", local.entry))
    val site = "https://rtc.kevinx96.icu"
    val public = RemoteTarget.parse("$site/remote#room=${"r".repeat(27)}&join=${"j".repeat(43)}&expires=100", emptySet(), 1)!!
    assertFalse(public.allowsEarPlayback(site, public.entry))
  }
}
