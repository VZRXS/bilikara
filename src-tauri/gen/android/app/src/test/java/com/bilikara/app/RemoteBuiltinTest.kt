// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteBuiltinTest {
  private val lan = RemoteTarget.parse("http://192.168.1.20:8000/remote", emptySet())!!
  private val room = RemoteTarget.parse("https://rtc.kevinx96.icu/remote#room=${"a".repeat(27)}&join=${"b".repeat(43)}" +
    "&expires=${System.currentTimeMillis() + 60_000}", emptySet())!!
  private val manifest = RemoteBuiltin.parseManifest("remote.html\nremote.js\nremote-builtin.js\nremote.css\ni18n.json\npic/cat_1.jpg\n")

  @Test fun manifestKeepsOnlyPlainRelativeNames() {
    val parsed = RemoteBuiltin.parseManifest("remote.js\n../secret\n/abs.js\npic/a.png\npic/x/y.png\n.hidden\na\\b.js\n\n  i18n.json  \n")
    assertEquals(setOf("remote.js", "pic/a.png", "i18n.json"), parsed)
  }

  @Test fun onlyAllowlistedGetAssetsOnTheTargetOriginAreBundled() {
    for (target in listOf(lan, room)) {
      val origin = target.origin
      assertEquals("remote.js", RemoteBuiltin.assetFor(target, "$origin/remote.js", "GET", false, manifest))
      assertEquals("pic/cat_1.jpg", RemoteBuiltin.assetFor(target, "$origin/pic/cat_1.jpg", "get", false, manifest))
      for (raw in listOf("$origin/api/state", "$origin/api/remote.js", "$origin/media/remote.js", "$origin/missing.js",
        "$origin/remote.js?v=1", "$origin/../remote.js", "$origin/%2e%2e/remote.js", "$origin/pic/../remote.js",
        "$origin/remote.html", "$origin/remote", "https://evil.test/remote.js")) {
        assertNull(raw, RemoteBuiltin.assetFor(target, raw, "GET", false, manifest))
      }
      assertNull(RemoteBuiltin.assetFor(target, "$origin/remote.js", "POST", false, manifest))
    }
    assertNull("another LAN port", RemoteBuiltin.assetFor(lan, "http://192.168.1.20:8001/remote.js", "GET", false, manifest))
    assertNull("a cleartext room", RemoteBuiltin.assetFor(room, "http://rtc.kevinx96.icu/remote.js", "GET", false, manifest))
  }

  @Test fun theRemoteDocumentIsBundledOnlyForItsOwnEntry() {
    for (path in listOf("/remote", "/remote/", "/remote.html")) {
      assertEquals("remote.html", RemoteBuiltin.assetFor(lan, "http://192.168.1.20:8000$path", "GET", true, manifest))
    }
    assertEquals("remote.html", RemoteBuiltin.assetFor(room, room.entry, "GET", true, manifest))
    for (raw in listOf("http://192.168.1.20:8000/", "http://192.168.1.20:8000/index.html",
      "http://192.168.1.20:8000/remote?x=1", "http://192.168.1.21:8000/remote")) {
      assertNull(raw, RemoteBuiltin.assetFor(lan, raw, "GET", true, manifest))
    }
    assertNull(RemoteBuiltin.assetFor(lan, "http://192.168.1.20:8000/remote", "GET", true, setOf("remote.js")))
  }

  @Test fun theDocumentIsMarkedThemedAndLoadsTheClassifierBeforeRemoteJs() {
    val html = "<!doctype html>\n<html lang=\"zh-CN\" data-ui-client=\"remote\">\n<script src=\"/remote-transport-client.js\" defer></script>\n" +
      "  <script src=\"/remote.js\" defer></script>\n"
    val page = RemoteBuiltin.document(html, lan, nativeHost = true, theme = "dark", language = "ja")!!
    assertTrue(page.contains("<html data-remote-builtin=\"android\" data-native-host=\"true\" data-theme=\"dark\" data-app-theme=\"dark\" data-app-language=\"ja\" lang="))
    assertTrue(page.indexOf("/remote-transport-client.js") < page.indexOf("/remote-builtin.js"))
    assertTrue(page.indexOf("/remote-builtin.js") < page.indexOf("/remote.js\""))
    val public = RemoteBuiltin.document(html, room, nativeHost = true, theme = "purple", language = "fr")!!
    assertTrue(public.contains("<html data-remote-builtin=\"android\" lang="))
    assertFalse(public.contains("data-native-host"))
    assertNull(RemoteBuiltin.document("<html><body></body></html>", lan, true, null, null))
  }

  @Test fun bundledRepliesKeepEachOriginsHeaders() {
    val local = RemoteBuiltin.headers(lan)
    assertTrue(local.getValue("Content-Security-Policy").startsWith("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'"))
    assertEquals("DENY", local["X-Frame-Options"])
    val public = RemoteBuiltin.headers(room)
    // Exactly what the hosted room page sends.
    assertEquals("default-src 'self'; connect-src 'self' wss:; img-src 'self' blob: https://*.hdslb.com https://i.ytimg.com; " +
      "style-src 'self'; script-src 'self' 'wasm-unsafe-eval'; base-uri 'none'; frame-ancestors 'none'",
      public["Content-Security-Policy"])
    assertEquals("no-referrer", public["Referrer-Policy"])
    assertEquals("camera=(self), microphone=(), geolocation=()", public["Permissions-Policy"])
    assertNull(local["Permissions-Policy"])
    for (headers in listOf(local, public)) {
      assertEquals("no-store", headers["Cache-Control"])
      assertEquals("nosniff", headers["X-Content-Type-Options"])
    }
    assertEquals("text/javascript", RemoteBuiltin.mime("a.js"))
    assertEquals("image/jpeg", RemoteBuiltin.mime("pic/cat_1.jpg"))
    assertEquals("application/wasm", RemoteBuiltin.mime("zxing-reader.wasm"))
  }

  @Test fun onlyADefiniteHostReplySelectsTheHostPage() {
    assertEquals(RemoteBuiltin.Probe.UNKNOWN, RemoteBuiltin.classifyState(null, null))
    for (status in listOf(401, 403, 408, 429, 500, 502, 503)) {
      assertEquals(status.toString(), RemoteBuiltin.Probe.UNKNOWN, RemoteBuiltin.classifyState(status, null))
    }
    for (status in listOf(404, 405, 501)) {
      assertEquals(RemoteBuiltin.Probe.HOST_PAGE, RemoteBuiltin.classifyState(status, null))
    }
    assertEquals(RemoteBuiltin.Probe.BUILTIN, RemoteBuiltin.classifyState(200, true))
    assertEquals(RemoteBuiltin.Probe.HOST_PAGE, RemoteBuiltin.classifyState(200, false))
    assertEquals("not JSON", RemoteBuiltin.Probe.HOST_PAGE, RemoteBuiltin.classifyState(200, null))
  }

  @Test fun entryCookieAndAppearanceAreClosedSets() {
    assertEquals("bilikara_native=abc; Path=/; HttpOnly; SameSite=Strict",
      RemoteBuiltin.entryCookie(listOf("other=1", "bilikara_native=abc; Path=/; HttpOnly; SameSite=Strict")))
    assertNull(RemoteBuiltin.entryCookie(listOf("bilikara_native=; Max-Age=0")))
    assertNull(RemoteBuiltin.entryCookie(null))
    assertEquals("blue", RemoteBuiltin.theme("blue"))
    assertNull(RemoteBuiltin.theme("purple"))
    assertEquals("en", RemoteBuiltin.language("en"))
    assertNull(RemoteBuiltin.language("zh-CN"))
    assertEquals(0xFF1C1815.toInt(), RemoteBuiltin.background("dark"))
    assertEquals("remote.css --bg-top for blue", 0xFF0B1120.toInt(), RemoteBuiltin.background("blue"))
    assertEquals(RemoteBuiltin.background("light"), RemoteBuiltin.background(null))
    assertEquals("the page's floating panels", listOf(0xFFFFFAF4, 0xFF1E1A17, 0xFF111928).map { it.toInt() },
      listOf(null, "dark", "blue").map(RemoteBuiltin::panel))
    // Native text sits on that background, so both follow the same theme.
    assertEquals(listOf(true, true, false, false), listOf("dark", "blue", "light", null).map(RemoteBuiltin::night))
    assertEquals(RemoteBuiltin.primary("light"), RemoteBuiltin.primary(null))
    assertEquals(0xFF071C2A.toInt(), RemoteBuiltin.onPrimary("blue"))
  }

  @Test fun stateShapeAcceptsEitherRevisionFieldButNeedsTheWholeContract() {
    assertEquals(true, RemoteBuiltin.stateShape("""{"ok":true,"data":{"playlist":[],"player_settings":{},"revision":3}}"""))
    assertEquals(true, RemoteBuiltin.stateShape("""{"ok":true,"data":{"playlist":[],"player_settings":{},"state_revision":0}}"""))
    for (body in listOf("""{"ok":true,"data":{"playlist":[],"player_settings":{}}}""",
      """{"ok":true,"data":{"playlist":[],"player_settings":{},"revision":"3"}}""",
      """{"ok":true,"data":{"playlist":[],"player_settings":{},"revision":-1}}""",
      """{"ok":false,"data":{"playlist":[],"player_settings":{},"revision":1}}""",
      """{"ok":true,"data":{"player_settings":{},"revision":1}}""", """{"ok":true}""")) {
      assertEquals(body, false, RemoteBuiltin.stateShape(body))
    }
    assertNull(RemoteBuiltin.stateShape("<html>"))
  }

  @Test fun subResourcesFollowTheMainDocumentsSource() {
    val gate = RemoteBuiltin.DocumentGate()
    assertFalse(gate.bundled)
    gate.mainFrame(served = true)
    assertTrue(gate.bundled)
    gate.mainFrame(served = false)
    assertFalse("a network document keeps its own scripts", gate.bundled)
  }

  @Test fun fallbackReasonsCarryOnlyAPathOrTag() {
    assertEquals("/api/state", RemoteBuiltin.reason("/api/state"))
    assertEquals("handshake:sync", RemoteBuiltin.reason("handshake:sync"))
    for (raw in listOf("http://192.168.1.2/x", "Alice", "a".repeat(41), null, 3)) {
      assertEquals(raw.toString(), "unknown", RemoteBuiltin.reason(raw))
    }
  }

  @Test fun everyPublicSyncListNameIsAValidBundledName() {
    // Unit tests run in the app module: the repository is four levels up.
    val script = java.io.File("../../../../scripts/sync_internet_remote_assets.ps1").readText().replace("\r\n", "\n")
    val listed = Regex("\"([^\"]+)\",?").findAll(script.substringAfter("@(").substringBefore("\n)"))
      .map { it.groupValues[1] }.toList()
    assertTrue(listed.size > 40 && "remote.html" in listed)
    val pictures = java.io.File("../../../../static/pic").list().orEmpty().map { "pic/$it" }
    val names = listed + "remote-builtin.js" + pictures
    assertEquals(names.toSet(), RemoteBuiltin.parseManifest(names.joinToString("\n")))
  }

  @Test fun onlyARealEntryAnswerMarksAHostWithoutDeviceCookies() {
    for (status in listOf(200, 204, 302, 404, 405, 501)) assertTrue(status.toString(), RemoteBuiltin.entryAnswered(status))
    for (status in listOf(408, 425, 429, 500, 502, 503, 504)) assertFalse(status.toString(), RemoteBuiltin.entryAnswered(status))
  }
}
