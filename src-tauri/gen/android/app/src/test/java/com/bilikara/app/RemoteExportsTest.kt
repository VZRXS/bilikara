// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class RemoteExportsTest {
  private val lan = RemoteTarget.parse("http://192.168.1.20:8080/remote", emptySet())!!
  private val public = RemoteTarget.parse("https://rtc.kevinx96.icu/remote#room=" + "R".repeat(27) +
    "&join=" + "J".repeat(43) + "&expires=100", emptySet(), 99)!!
  private val origin = "http://192.168.1.20:8080"

  @Test fun onlyTheLanRemoteDocumentOfThisHostMayAsk() {
    assertTrue(RemoteExportPolicy.installs(lan))
    assertFalse("a public room has no export bridge", RemoteExportPolicy.installs(public))
    for (document in listOf("$origin/remote", "$origin/remote/", "$origin/remote.html")) {
      assertTrue(document, RemoteExportPolicy.accepts(lan, origin, document, true, true, 2048))
    }
    assertFalse(RemoteExportPolicy.accepts(lan, origin, "$origin/remote", false, true, 10))
    assertFalse(RemoteExportPolicy.accepts(lan, origin, "$origin/remote", true, false, 10))
    assertFalse(RemoteExportPolicy.accepts(lan, origin, "$origin/remote", true, true, 2049))
    for (other in listOf("http://192.168.1.21:8080", "http://192.168.1.20:8081", "https://192.168.1.20:8080",
      "http://user@192.168.1.20:8080")) {
      assertFalse(other, RemoteExportPolicy.accepts(lan, other, "$origin/remote", true, true, 10))
    }
    for (document in listOf("$origin/", "$origin/index.html", "$origin/remote.css", "http://192.168.1.21:8080/remote")) {
      assertFalse(document, RemoteExportPolicy.accepts(lan, origin, document, true, true, 10))
    }
    val site = "https://rtc.kevinx96.icu"
    assertFalse(RemoteExportPolicy.accepts(public, site, public.entry, true, true, 10))
  }

  @Test fun theBridgeLimitCountsUtf8BytesNotCharacters() {
    assertEquals("a".repeat(2048), RemoteExportPolicy.admit("a".repeat(2048)))
    assertNull(RemoteExportPolicy.admit("a".repeat(2049)))
    // Two-byte characters: 1024 fit exactly, 1025 exceed the limit with only 1025 UTF-16 units.
    assertNotNull(RemoteExportPolicy.admit("é".repeat(1024)))
    assertNull(RemoteExportPolicy.admit("é".repeat(1025)))
    // Four-byte characters (two UTF-16 units each).
    assertNotNull(RemoteExportPolicy.admit("😀".repeat(512)))
    assertNull(RemoteExportPolicy.admit("😀".repeat(513)))
    // A real message padded with multibyte text past the limit.
    val padded = """{"action":"export","id":"a","format":"csv","source":"played","pageSize":200,"x":"字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字字"}"""
    assertTrue(padded.length < 2048)
    assertNull(RemoteExportPolicy.admit(padded))
    assertNull(RemoteExportPolicy.admit(null))
  }

  @Test fun startsReuseTheHostExportWhitelistAndCancelsNeedAnId() {
    val start = RemoteExportPolicy.parse("""{"action":"export","id":"remote-export-1","format":"image","source":"played-2026-12-14.json","pageSize":200}""")
    assertEquals(RemoteExportPolicy.Start(ExportRequest("remote-export-1", "image", "played-2026-12-14.json", 200)), start)
    assertEquals(RemoteExportPolicy.Cancel("remote-export-1"), RemoteExportPolicy.parse("""{"action":"cancel","id":"remote-export-1"}"""))
    for (raw in listOf(
      """{"action":"export","id":"a","format":"exe","source":"played","pageSize":200}""",
      """{"action":"export","id":"a","format":"csv","source":"../host-state.json","pageSize":200}""",
      """{"action":"export","id":"a","format":"csv","source":"history","pageSize":201}""",
      """{"action":"export","id":"a","format":"csv","source":"history","pageSize":"200"}""",
      """{"action":"export","id":"a","format":"csv","source":"history","pageSize":200.5}""",
      """{"action":"export","id":"a","format":"csv","source":"history"}""",
    )) assertEquals(raw, RemoteExportPolicy.Invalid("a"), RemoteExportPolicy.parse(raw))
    assertEquals(RemoteExportPolicy.Invalid(null),
      RemoteExportPolicy.parse("""{"action":"export","id":"bad id","format":"csv","source":"history","pageSize":200}"""))
    for (raw in listOf("not json", "[]", """{"action":"download","id":"a"}""", """{"action":"cancel"}""",
      """{"action":"cancel","id":"${"x".repeat(65)}"}""", """{"action":"export","url":"http://x/"}""")) {
      val parsed = RemoteExportPolicy.parse(raw)
      assertTrue(raw, parsed == null || parsed == RemoteExportPolicy.Invalid(null))
    }
  }

  @Test fun theAppBuildsTheOnlyEndpointAndChecksTheHostReply() {
    assertEquals("$origin/api/playlist/export?format=csv&source=played&page_size=50",
      RemoteExportPolicy.url(lan.origin, ExportRequest("a", "csv", "played", 50)))
    assertEquals("text/csv", RemoteExportPolicy.mime("text/csv; charset=utf-8"))
    assertEquals("image/png", RemoteExportPolicy.mime("IMAGE/PNG"))
    assertEquals("application/zip", RemoteExportPolicy.mime("application/zip"))
    for (type in listOf(null, "", "text/html", "application/octet-stream", "image/svg+xml", "application/json")) {
      assertNull(type, RemoteExportPolicy.mime(type))
    }
    assertEquals("bilikara-played-20261214-101500.csv",
      RemoteExportPolicy.filename("attachment; filename=\"bilikara-played-20261214-101500.csv\"", "text/csv"))
    assertEquals("bilikara-history-20261214-101500.zip",
      RemoteExportPolicy.filename("attachment; filename=\"bilikara-history-20261214-101500.zip\"", "application/zip"))
    assertNull("extension must match the type",
      RemoteExportPolicy.filename("attachment; filename=\"bilikara-history.csv\"", "image/png"))
    for (disposition in listOf(null, "attachment", "attachment; filename=\"../bilikara-x.csv\"",
      "attachment; filename=\"other.csv\"", "attachment; filename=\"bilikara-a/b.csv\"",
      "attachment; filename=\"bilikara-x.exe\"")) {
      assertNull(disposition, RemoteExportPolicy.filename(disposition, "text/csv"))
    }
    assertEquals(256L * 1024 * 1024, RemoteExportPolicy.MAX_BYTES)
  }

  @Test fun repliesCarryOnlyTheIdStatusAndAFailureCode() {
    val reply = JSONObject(RemoteExportPolicy.reply("remote-export-1", "failed", "host", "Host 拒绝"))
    assertEquals(setOf("id", "status", "code", "errorMessage"), reply.keys().asSequence().toSet())
    assertEquals("remote-export-1", reply.getString("id"))
    assertEquals("failed", reply.getString("status"))
    assertEquals("host", reply.getString("code"))
    assertEquals("saved", JSONObject(RemoteExportPolicy.reply("x", "saved")).getString("status"))
  }

  @Test fun onlyAnActivatedMainFrameHttpsLinkLeavesTheRemote() {
    assertTrue(RemoteLinks.opensExternally(true, true, "https"))
    assertFalse(RemoteLinks.opensExternally(true, false, "https"))
    assertFalse(RemoteLinks.opensExternally(false, true, "https"))
    for (scheme in listOf("http", "intent", "javascript", "file", "content", "bilibili", null)) {
      assertFalse(scheme.toString(), RemoteLinks.opensExternally(true, true, scheme))
    }
  }

  @Test fun onlyAnImageCaptureInputOpensTheCamera() {
    assertTrue(RemoteCapture.wantsCamera(true, arrayOf("image/*")))
    assertTrue(RemoteCapture.wantsCamera(true, arrayOf("image/png", " image/jpeg ")))
    assertFalse(RemoteCapture.wantsCamera(false, arrayOf("image/*")))
    assertFalse(RemoteCapture.wantsCamera(true, arrayOf("image/*", "video/*")))
    assertFalse(RemoteCapture.wantsCamera(true, arrayOf("*/*")))
    assertFalse(RemoteCapture.wantsCamera(true, arrayOf("")))
    assertFalse(RemoteCapture.wantsCamera(true, null))
  }
}
