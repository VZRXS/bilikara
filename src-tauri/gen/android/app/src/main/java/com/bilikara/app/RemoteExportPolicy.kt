// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.json.JSONObject

/** What the LAN Remote page may ask the App to save. The page names only the
 * validated export options; the App builds the sole allowed Host request itself.
 * No URL, path, bytes or credential crosses the bridge. A public room has no
 * bridge at all, and nothing else in the Remote WebView can download. */
internal object RemoteExportPolicy {
  const val BRIDGE = "BilikaraRemoteExport"
  const val MAX_MESSAGE = 2048
  const val MAX_BYTES = 256L * 1024 * 1024
  private val extensions = mapOf("text/csv" to "csv", "image/png" to "png", "application/zip" to "zip")
  private val filename = Regex("filename=\"(bilikara-[A-Za-z0-9._-]{1,160}\\.(csv|png|zip))\"")
  private val id = Regex("[A-Za-z0-9_-]{1,64}")

  sealed interface Message
  data class Start(val request: ExportRequest) : Message
  data class Cancel(val id: String) : Message
  /** A malformed start keeps its id (when it has one) for the failure reply. */
  data class Invalid(val id: String?) : Message

  fun installs(target: RemoteTarget) = !target.isPublic

  /** The message text when it fits the bridge limit in UTF-8 bytes. A UTF-16
   * length above the limit is rejected before encoding, since UTF-8 never needs
   * fewer bytes than UTF-16 code units. */
  fun admit(raw: String?): String? =
    raw?.takeIf { it.length <= MAX_MESSAGE && it.toByteArray(Charsets.UTF_8).size <= MAX_MESSAGE }

  /** The main frame of the LAN Remote document of this Host only, text only. */
  fun accepts(target: RemoteTarget, sourceOrigin: String, document: String, isMainFrame: Boolean,
    isString: Boolean, length: Int): Boolean =
    !target.isPublic && isMainFrame && isString && length <= MAX_MESSAGE &&
      target.allowsLanRemotePage(sourceOrigin, document)

  fun parse(raw: String): Message? {
    val input = runCatching { JSONObject(raw) }.getOrNull() ?: return null
    val requestId = (input.opt("id") as? String)?.takeIf { id.matches(it) }
    return when (input.opt("action")) {
      "cancel" -> requestId?.let(::Cancel)
      "export" -> {
        val pageSize = input.opt("pageSize") as? Int
        val request = if (requestId == null || pageSize == null) null else ExportRequest.validated(requestId,
          input.opt("format") as? String ?: "", input.opt("source") as? String ?: "", pageSize)
        if (request != null) Start(request) else Invalid(requestId)
      }
      else -> null
    }
  }

  /** The single endpoint; every field is already restricted to URL-safe characters. */
  fun url(origin: String, request: ExportRequest) =
    "$origin/api/playlist/export?format=${request.format}&source=${request.source}&page_size=${request.pageSize}"

  fun mime(contentType: String?): String? =
    contentType?.substringBefore(';')?.trim()?.lowercase()?.takeIf { it in extensions }

  /** The Host's own file name, accepted only with the extension of its content type. */
  fun filename(disposition: String?, mime: String): String? =
    filename.find(disposition.orEmpty())?.takeIf { it.groupValues[2] == extensions[mime] }?.groupValues?.get(1)

  fun reply(id: String, status: String, code: String = "", message: String = ""): String =
    JSONObject().put("id", id).put("status", status).put("code", code).put("errorMessage", message).toString()
}
