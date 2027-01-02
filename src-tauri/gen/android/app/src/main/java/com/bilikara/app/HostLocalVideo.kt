// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.webkit.WebView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONObject
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

/** A checked request of the Host's own page. No field can name a file. */
internal data class LocalVideoRequest(val id: String, val op: String, val kind: String?) {
  companion object {
    private val ID = Regex("[A-Za-z0-9-]{1,64}")
    fun id(input: JSONObject): String? = (input.opt("id") as? String)?.takeIf(ID::matches)

    fun checked(input: JSONObject): LocalVideoRequest? {
      val id = id(input) ?: return null
      val op = input.opt("op") as? String ?: return null
      val kind = input.opt("kind") as? String
      when (op) {
        "document", "retire" -> if (input.length() != 2 || id != "document") return null
        "pick" -> if (input.length() != 3 || (kind != "file" && kind != "folder")) return null
        else -> return null
      }
      return LocalVideoRequest(id, op, kind)
    }
  }
}

internal fun localPickerFailure(failure: LocalVideoFailure) = when (failure) {
  LocalVideoFailure.PERMISSION_LOST -> "permission"
  LocalVideoFailure.MISSING -> "file_gone"
  LocalVideoFailure.UNSEEKABLE -> "invalid_file"
  else -> "unavailable"
}

/** Only the newest Host document can retire its offers, even across Activity replacement.
 * Mutations run on the UI thread. A worker checks its ticket before handing anything to Rust. */
internal class LocalVideoPages {
  @Volatile private var latest = 0L
  fun announce(): Long = (++latest)
  fun current(ticket: Long) = ticket != 0L && ticket == latest
  fun retire(ticket: Long): Boolean {
    if (!current(ticket)) return false
    latest++
    return true
  }
}

/** The Host's system picker. Never installed for Remote. */
internal class HostLocalVideo(private val activity: AppCompatActivity) {
  private class Pick(val request: LocalVideoRequest, val generation: Long, val reply: JavaScriptReplyProxy)

  private var installed = false
  @Volatile private var closed = false
  @Volatile private var generation = 0L
  private var admitted: () -> Boolean = { false }
  private var picking: Pick? = null
  private val deadline = LocalVideoDeadline()

  private val picker = activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
    // The process may have died behind the picker. Its request is gone then, and nothing is kept.
    val pick = picking ?: return@registerForActivityResult
    val data = result.data
    val uri = data?.data ?: data?.clipData?.takeIf { it.itemCount == 1 }?.getItemAt(0)?.uri
    val clip = data?.clipData
    val flags = data?.flags ?: 0
    when {
      !current(pick) -> picking = null
      !admitted() -> {
        picking = null
        document(false)
      }
      result.resultCode != Activity.RESULT_OK -> finish(pick, JSONObject().put("ok", true).put("data", JSONObject.NULL).toString())
      uri == null || uri.scheme != "content" ||
        (clip != null && (clip.itemCount != 1 || clip.getItemAt(0).uri != uri)) -> finish(pick, failure("invalid_file"))
      flags and Intent.FLAG_GRANT_READ_URI_PERMISSION == 0 ||
        flags and Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION == 0 -> finish(pick, failure("permission"))
      else -> hand(pick, uri)
    }
  }

  private fun hand(pick: Pick, uri: Uri) {
    picks.execute {
      val source = HostLocalVideoSource.documents()
      val answer = try {
        requireNotNull(source)
        val token = uri.toString()
        val tree = pick.request.kind == "folder"
        val picked = deadline.run({ started > 0 }, { !current(pick) }) { signal ->
          source.root(token, signal, selecting = true).json().put("token", token)
        }
        if (picked.getBoolean("directory") != tree) failure("invalid_file")
        else if (!current(pick)) failure("permission")
        else HostLocalVideoSource.nativePick(tree, picked.toString())
      } catch (error: LocalVideoException) {
        failure(localPickerFailure(error.failure))
      } catch (_: Throwable) {
        failure("unavailable")
      }
      try {
        HostLocalVideoSource.nativeSettle()
      } catch (_: Throwable) {
      } finally {
        activity.runOnUiThread { finish(pick, answer) }
      }
    }
  }

  private fun current(pick: Pick) = !closed && pages.current(pick.generation)

  private fun document(active: Boolean) {
    if (!active && !pages.retire(generation)) return
    generation = if (active) pages.announce() else 0L
    // Order a new document's selections after the previous one's retirement.
    picks.execute { try { HostLocalVideoSource.nativeRetireOffers() } catch (_: UnsatisfiedLinkError) { } }
  }

  private fun finish(pick: Pick, answer: String) {
    if (picking === pick) picking = null
    reply(pick.request.id, pick.generation, pick.reply, answer)
  }

  private fun failure(code: String) = JSONObject().put("ok", false).put("code", code).toString()

  private fun reply(id: String, asked: Long, target: JavaScriptReplyProxy, answer: String) {
    if (closed || !pages.current(asked)) return
    if (!admitted()) return document(false)
    try { target.postMessage(JSONObject(answer).put("id", id).toString()) } catch (_: Exception) { }
  }

  fun install(webView: WebView, origin: String): Boolean {
    if (installed) return true
    val expected = Uri.parse(origin)
    if (expected.scheme != "http" || expected.host != "127.0.0.1" || expected.port <= 0 ||
      !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return false
    admitted = {
      val page = Uri.parse(webView.url.orEmpty())
      page.scheme == expected.scheme && page.encodedAuthority == expected.encodedAuthority &&
        page.encodedPath in listOf("/", "/index.html") && page.encodedQuery == null
    }
    WebViewCompat.addWebMessageListener(webView, "BilikaraHostLocalVideo", setOf(origin)) {
        view, message, sourceOrigin, isMainFrame, target ->
      if (closed || view !== webView || !isMainFrame || sourceOrigin != expected ||
        message.type != WebMessageCompat.TYPE_STRING || !admitted()) return@addWebMessageListener
      val raw = message.data ?: return@addWebMessageListener
      if (raw.length > 4096) return@addWebMessageListener
      val input = try { JSONObject(raw) } catch (_: Exception) { return@addWebMessageListener }
      val id = LocalVideoRequest.id(input) ?: return@addWebMessageListener
      val request = LocalVideoRequest.checked(input)
      when (request?.op) {
        "document" -> document(true)
        "retire" -> document(false)
        "pick" -> if (pages.current(generation)) pick(Pick(request, generation, target))
        else -> reply(id, generation, target, failure("invalid_file"))
      }
    }
    installed = true
    return true
  }

  private fun pick(pick: Pick) {
    if (picking != null) return reply(pick.request.id, pick.generation, pick.reply, failure("busy"))
    picking = pick
    val intent = if (pick.request.kind == "folder") Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
      else Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("video/*")
    intent.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION)
    try { picker.launch(intent) }
    catch (_: Exception) { finish(pick, failure("unavailable")) }
  }

  /**
   * The picker covers the App as well. Reading goes on after the return. A reopened
   * Host starts its new window before the old one stops, so the windows are counted.
   */
  fun foreground(on: Boolean) {
    started += if (on) 1 else -1
    if (started != if (on) 1 else 0) return
    try { HostLocalVideoSource.nativeForeground(on) } catch (_: UnsatisfiedLinkError) { }
  }

  fun destroy() {
    closed = true
    document(false)
  }

  private companion object {
    @Volatile var started = 0
    private val pages = LocalVideoPages()
    private val picks: ExecutorService = Executors.newSingleThreadExecutor { Thread(it, "bilikara-local-video-pick") }
  }
}
