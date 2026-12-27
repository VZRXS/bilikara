// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.net.URI
import javax.net.ssl.HttpsURLConnection

/** Fetch only raster covers from the Remote page's img-src CDNs. Chromium's
 * own proxy stays pinned even for redirects, frames, fetch and service workers. */
internal object RemoteCover {
  private val raster = setOf("image/jpeg", "image/png", "image/webp", "image/avif", "image/gif")
  private const val MAX_BYTES = 8 * 1024 * 1024

  fun admits(uri: URI): Boolean {
    val host = uri.host ?: return false
    return uri.scheme == "https" && uri.rawUserInfo == null && uri.port in setOf(-1, 443) &&
      (host.endsWith(".hdslb.com") || host.endsWith(".bilibili.com") || host == "i.ytimg.com")
  }

  data class Image(val type: String, val bytes: ByteArray)

  fun fetch(raw: String, method: String, mainFrame: Boolean, accept: String?,
            connect: (URI) -> HttpsURLConnection = { it.toURL().openConnection() as HttpsURLConnection }): Image? {
    if (mainFrame || method != "GET" || accept?.split(',')?.any {
        it.trim().substringBefore(';').startsWith("image/")
      } != true) return null
    return try {
      var uri = URI(raw)
      repeat(4) {
        if (!admits(uri)) return null
        val connection = connect(uri)
        try {
          connection.instanceFollowRedirects = false
          connection.connectTimeout = 5000
          connection.readTimeout = 5000
          connection.setRequestProperty("Accept", raster.joinToString(", "))
          when (connection.responseCode) {
            301, 302, 303, 307, 308 -> uri = uri.resolve(connection.getHeaderField("Location") ?: return null)
            200 -> {
              val type = connection.contentType?.substringBefore(';')?.trim()?.lowercase() ?: return null
              if (type !in raster || connection.contentLength > MAX_BYTES) return null
              connection.inputStream.use { input ->
                val bytes = java.io.ByteArrayOutputStream()
                val buffer = ByteArray(8192)
                while (true) {
                  val count = input.read(buffer)
                  if (count == -1) break
                  if (bytes.size() + count > MAX_BYTES) return null
                  bytes.write(buffer, 0, count)
                }
                return Image(type, bytes.toByteArray())
              }
            }
            else -> return null
          }
        } finally { connection.disconnect() }
      }
      null
    } catch (_: Exception) { null }
  }
}
