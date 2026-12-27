// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test
import java.net.URL

class HostUpdateTest {
  @Test fun apkSourcesAreFixedHttpsReleasePaths() {
    val name = "v0.8.0-preview.1/bilikara-v0.8.0-preview.1-android-arm64.apk"
    for (base in listOf("https://github.com/VZRXS/bilikara/releases/download/", "https://api.kevinx96.icu/bilikara/releases/download/")) {
      assertTrue(HostUpdate.allowedSource(base + name))
      for (bad in listOf("?token=secret", "#fragment", "/extra")) assertFalse(HostUpdate.allowedSource(base + name + bad))
      assertFalse(HostUpdate.allowedSource(base + "../" + name))
      assertFalse(HostUpdate.allowedSource(base.replace("https:", "http:") + name))
    }
    for (url in listOf("file:///private.apk", "https://127.0.0.1/file.apk", "https://github.com.evil.test/$name", "https://user@github.com/VZRXS/bilikara/releases/download/$name", "https://github.com:123/VZRXS/bilikara/releases/download/$name", "https://github.com/VZRXS/bilikara/releases/download/" + name.replace("/", "%2f"), "invalid url")) {
      assertFalse(url, HostUpdate.allowedSource(url))
    }
  }

  @Test fun redirectsStayOnTheHostsThatHoldThePackages() {
    val name = "bilikara/releases/download/v0.9.0/bilikara-v0.9.0-android-arm64.apk"
    assertTrue(HostUpdate.allowedRedirect(URL("https://download.kevinx96.icu/$name")))
    assertTrue(HostUpdate.allowedRedirect(URL("https://release-assets.githubusercontent.com/github-production-release-asset/1?sig=2")))
    for (url in listOf("http://download.kevinx96.icu/$name", "https://download.kevinx96.icu/other.apk", "https://download.kevinx96.icu/$name?next=1",
      "https://user@download.kevinx96.icu/$name", "https://download.kevinx96.icu.evil.test/$name")) assertFalse(url, HostUpdate.allowedRedirect(URL(url)))
  }

  @Test fun aSlowSourceMakesWayAfterAMinute() {
    val total = 50_000_000L
    assertTrue("too early to say", HostUpdate.keepsUp(59_000, 0, total))
    assertFalse("nothing yet", HostUpdate.keepsUp(60_000, 0, total))
    assertFalse("over ten minutes to go", HostUpdate.keepsUp(60_000, 4_000_000, total))
    assertTrue("under ten minutes to go", HostUpdate.keepsUp(60_000, 5_000_000, total))
    assertTrue(HostUpdate.keepsUp(1_000_000, total, total))
  }

  /** The attempts made and whether one delivered. `slow` and `slower` leave if they may. */
  private fun attempts(vararg sources: Pair<String, Double>): Pair<List<String>, Boolean> {
    val made = mutableListOf<String>()
    val delivered = HostUpdate.firstThatDelivers(sources.toList()) { source, another, quicker ->
      made += if (another) "$source may leave" else source
      val rate = when (source) { "slow" -> 0.5; "slower" -> 0.2; else -> 9.0 }
      if (source == "dead") error("no answer")
      if (another && rate < 1 || HostUpdate.behind(60_000, (rate * 60_000).toLong(), quicker)) throw HostUpdate.SlowSource(rate)
    }
    return made to delivered
  }

  @Test fun aSlowSourceIsLeftOnlyForAnAnswerAndAskedAgainWhenTheOthersFail() {
    assertEquals(listOf("slow may leave", "quick") to true, attempts("slow" to 2.0, "quick" to 1.0))
    assertEquals("back to the slow one, without the rule",
      listOf("slow may leave", "dead", "slow") to true, attempts("slow" to 2.0, "dead" to 1.0))
    assertEquals("the other one did not answer its sample", listOf("slow") to true, attempts("slow" to 2.0, "dead" to 0.0))
    assertEquals(listOf("slow") to true, attempts("slow" to 0.0))
    assertEquals(listOf("dead may leave", "dead") to false, attempts("dead" to 2.0, "dead" to 1.0))
  }

  @Test fun ofTwoSlowSourcesTheQuickerOneGetsTheTime() {
    assertEquals("the second stays: it is not behind", listOf("slower may leave", "slow") to true, attempts("slower" to 2.0, "slow" to 1.0))
    assertEquals("the second is behind the first", listOf("slow may leave", "slower", "slow") to true, attempts("slow" to 2.0, "slower" to 1.0))
    assertFalse("too early to say", HostUpdate.behind(59_000, 0, 0.5))
    assertFalse("nothing was left", HostUpdate.behind(60_000, 0, 0.0))
  }
}
