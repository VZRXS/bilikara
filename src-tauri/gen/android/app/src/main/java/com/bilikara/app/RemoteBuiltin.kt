// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.net.URI

/** The App's bundled Remote page, served under the scanned Host or room origin.
 * Only allowlisted Remote assets come from the APK; API, events, media and
 * signaling stay on the network, so the origin, cookie and bridges are unchanged.
 * Assets and their manifest are generated from scripts/sync_internet_remote_assets.ps1. */
internal object RemoteBuiltin {
  const val ASSET_ROOT = "remote-builtin"
  const val MANIFEST = "$ASSET_ROOT/manifest.txt"
  const val SCRIPT = "remote-builtin.js"
  private val documents = setOf("/remote", "/remote/", "/remote.html")
  private val themes = setOf("light", "dark", "blue")
  private val languages = setOf("zh", "en", "ja")

  // Remote page background (--bg-top) per theme; the window and WebView paint
  // it before the first document frame so no white flash appears.
  fun background(theme: String?) = when (theme) {
    "dark" -> 0xFF1C1815.toInt()
    "blue" -> 0xFF0B1120.toInt()
    else -> 0xFFF7F2EA.toInt()
  }

  // The page's floating panel over that background, and its text (--ink).
  fun panel(theme: String?) = when (theme) {
    "dark" -> 0xFF1E1A17.toInt()
    "blue" -> 0xFF111928.toInt()
    else -> 0xFFFFFAF4.toInt()
  }
  fun ink(theme: String?) = when (theme) {
    "dark" -> 0xFFF6F1EB.toInt()
    "blue" -> 0xFFF0F4F8.toInt()
    else -> 0xFF1D1A18.toInt()
  }

  // Native text, dialogs and system bar icons on that background: the App theme
  // decides, never the system's dark mode.
  fun night(theme: String?) = theme == "dark" || theme == "blue"

  // The page's --primary-action-bg / --primary-action-color pair per theme.
  fun primary(theme: String?) = when (theme) {
    "dark" -> 0xFFB24733.toInt()
    "blue" -> 0xFF00D2FF.toInt()
    else -> 0xFFD05A3F.toInt()
  }
  fun onPrimary(theme: String?) = if (theme == "blue") 0xFF071C2A.toInt() else 0xFFFFFFFF.toInt()

  fun theme(raw: String?) = raw?.takeIf { it in themes }
  fun language(raw: String?) = raw?.takeIf { it in languages }

  fun parseManifest(text: String): Set<String> = text.lineSequence().map { it.trim() }
    .filter { it.isNotEmpty() && safeName(it) }.toSet()

  private fun safeName(name: String) = name.length <= 128 &&
    Regex("""[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*(?:/[A-Za-z0-9_-]+(?:\.[A-Za-z0-9_-]+)*)?""").matches(name) &&
    !name.startsWith(".")

  /** The bundled asset for a request, or null to keep the existing network path. */
  fun assetFor(target: RemoteTarget, raw: String, method: String, mainFrame: Boolean, manifest: Set<String>): String? {
    if (!method.equals("GET", ignoreCase = true)) return null
    val uri = try { URI(raw) } catch (_: Exception) { return null }
    if (uri.rawQuery != null) return null
    if (mainFrame) {
      if (!target.allowsDocument(raw) || uri.rawPath !in documents) return null
      return "remote.html".takeIf { it in manifest }
    }
    if (!target.allows(raw)) return null
    val path = uri.rawPath ?: return null
    if (!path.startsWith("/") || path in documents || path.startsWith("/api/") || path.startsWith("/media/")) return null
    val name = path.substring(1)
    if (!safeName(name)) return null
    return name.takeIf { it in manifest && it != "remote.html" }
  }

  fun mime(name: String) = when (name.substringAfterLast('.', "").lowercase()) {
    "html" -> "text/html"
    "js" -> "text/javascript"
    "css" -> "text/css"
    "json" -> "application/json"
    "png" -> "image/png"
    "jpg", "jpeg" -> "image/jpeg"
    "webp" -> "image/webp"
    "svg" -> "image/svg+xml"
    "ico" -> "image/x-icon"
    "wasm" -> "application/wasm"
    else -> "text/plain"
  }

  // Mirror the headers each origin already sends for these documents. A bundled
  // copy must not widen what the Host or the hosted room page permits. The public
  // policies are those of the hosted page, word for word: covers of Bilibili and
  // YouTube, and for its scan the camera (same-origin only), a chosen photo
  // (blob:) and the WebAssembly QR reader.
  // RemoteModeActivity still grants only video capture to that main document,
  // after the App's own camera permission.
  fun headers(target: RemoteTarget): Map<String, String> = mapOf(
    "Cache-Control" to "no-store",
    "Referrer-Policy" to "no-referrer",
    "X-Content-Type-Options" to "nosniff",
  ) + if (target.isPublic) mapOf(
    "Content-Security-Policy" to "default-src 'self'; connect-src 'self' wss:; img-src 'self' blob: https://*.hdslb.com https://i.ytimg.com; style-src 'self'; script-src 'self' 'wasm-unsafe-eval'; base-uri 'none'; frame-ancestors 'none'",
    "Permissions-Policy" to "camera=(self), microphone=(), geolocation=()",
  ) else mapOf(
    "Content-Security-Policy" to "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob: https://*.hdslb.com https://*.bilibili.com https://i.ytimg.com; media-src 'self' blob:; connect-src 'self' https://rtc.kevinx96.icu wss://rtc.kevinx96.icu; font-src 'self' data:; object-src 'none'; frame-src 'none'; base-uri 'self'",
    "X-Frame-Options" to "DENY",
  )

  /** Marks the bundled document and inserts the classifier before remote.js.
   * A LAN native Host also receives the marker its own server would add. */
  fun document(html: String, target: RemoteTarget, nativeHost: Boolean, theme: String?, language: String?): String? {
    val tag = "<html "
    val script = "<script src=\"/remote.js\" defer></script>"
    if (!html.contains(tag) || !html.contains(script)) return null
    val attributes = buildString {
      append("data-remote-builtin=\"android\" ")
      if (!target.isPublic && nativeHost) append("data-native-host=\"true\" ")
      theme(theme)?.let { append("data-theme=\"$it\" data-app-theme=\"$it\" ") }
      language(language)?.let { append("data-app-language=\"$it\" ") }
    }
    return html.replaceFirst(tag, tag + attributes)
      .replaceFirst(script, "<script src=\"/$SCRIPT\" defer></script>\n  $script")
  }

  enum class Probe { BUILTIN, HOST_PAGE, UNKNOWN }

  /** Classifies the native /api/state probe. Only a definite reply from the
   * Host itself selects its page; network failure or a busy Host leaves the
   * bundled page to retry and decide. [stateShape] is null when a successful
   * reply is not JSON, else whether it carries the Host's own state contract. */
  fun classifyState(status: Int?, stateShape: Boolean?): Probe {
    if (status == null) return Probe.UNKNOWN
    if (status == 404 || status == 405 || status == 501) return Probe.HOST_PAGE
    if (status !in 200..299) return Probe.UNKNOWN
    return if (stateShape == true) Probe.BUILTIN else Probe.HOST_PAGE
  }

  /** The Host's state contract inside the {ok, data} envelope: a playlist, its
   * player settings and a numeric `revision` (or `state_revision`). */
  fun stateShape(body: String): Boolean? {
    val payload = runCatching { org.json.JSONObject(body) }.getOrNull() ?: return null
    val data = payload.optJSONObject("data") ?: return false
    val revision = listOf("revision", "state_revision").any { (data.opt(it) as? Number)?.toDouble()?.let { v -> v >= 0 && v.isFinite() } == true }
    return payload.optBoolean("ok") && data.optJSONArray("playlist") != null &&
      data.optJSONObject("player_settings") != null && revision
  }

  /** One page's resources come from one source: sub-resources are bundled only
   * while the current main document is the App's own copy. */
  class DocumentGate {
    @Volatile var bundled = false
      private set
    fun mainFrame(served: Boolean) { bundled = served }
  }

  enum class Join { COOKIE, ANSWERED_WITHOUT_COOKIE, UNREACHABLE }

  /** Whether a /remote entry reply is the Host's real answer. A busy or failing
   * Host (408, 425, 429, 5xx) is transient: it must not mark a Host as one that
   * never issues a device cookie. */
  fun entryAnswered(status: Int) = status in 200..399 || status == 404 || status == 405 || status == 501

  /** A sanitized fallback reason for diagnostics: an API path or handshake tag. */
  fun reason(raw: Any?): String = (raw as? String)?.takeIf { Regex("""[a-z0-9/_:-]{1,40}""").matches(it) } ?: "unknown"

  /** The session cookie a LAN /remote entry sets, ready for CookieManager. */
  fun entryCookie(setCookie: List<String>?): String? = setCookie?.firstOrNull {
    it.startsWith("bilikara_native=") && it.substringBefore(';').length > "bilikara_native=".length
  }
}
