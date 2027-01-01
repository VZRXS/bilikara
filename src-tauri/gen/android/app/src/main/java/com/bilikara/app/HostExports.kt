// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Activity
import android.content.ClipData
import android.content.ClipDescription
import android.content.ClipboardManager
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.PersistableBundle
import android.webkit.CookieManager
import android.webkit.WebView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONObject
import androidx.core.content.FileProvider
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.concurrent.Executors
import java.net.HttpURLConnection
import java.net.URL

/** Origin-scoped save-only bridge. No arbitrary URL, path, bytes or native IPC. */
internal class HostExports(private val activity: AppCompatActivity) {
  companion object {
    private var sharing = false
    /** Fixed Host-only download, bounded bytes and a private FileProvider grant. */
    fun shareCastReport(activity: AppCompatActivity, origin: String, complete: (JSONObject?, String?) -> Unit) {
      if (sharing) { complete(null, "cast_busy"); return }
      sharing = true
      val cookie = CookieManager.getInstance().getCookie(origin).orEmpty()
      Thread({
        var failure: String? = null
        var file: java.io.File? = null
        try {
          val connection = URL("$origin/api/cast/self-test/download").openConnection() as HttpURLConnection
          val bytes = try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 5000; connection.readTimeout = 30000
            connection.setRequestProperty("Cookie", cookie); connection.setRequestProperty("Origin", origin)
            require(connection.responseCode == 200)
            connection.inputStream.use { stream ->
              val output = ByteArrayOutputStream(); val buffer = ByteArray(8192)
              while (true) {
                val count = stream.read(buffer); if (count < 0) break
                require(output.size() + count <= 4 * 1024 * 1024)
                output.write(buffer, 0, count)
              }
              output.toByteArray()
            }
          } finally { connection.disconnect() }
          val directory = java.io.File(activity.cacheDir, "cast-reports").apply { mkdirs() }
          // Never overwrite a URI previously granted to another application.
          // Retain the current report until the next explicit share.
          directory.listFiles()?.filter { it.name.startsWith("bilikara-cast-self-test-") && it.extension == "json" }?.forEach { previous ->
            val uri = androidx.core.content.FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", previous)
            activity.revokeUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            previous.delete()
          }
          file = java.io.File.createTempFile("bilikara-cast-self-test-", ".json", directory).apply { writeBytes(bytes) }
        } catch (_: Exception) { failure = "cast_report_unavailable" }
        activity.runOnUiThread {
          try {
            if (failure != null) complete(null, failure)
            else {
              val uri = androidx.core.content.FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", requireNotNull(file))
              val intent = Intent(Intent.ACTION_SEND).setType("application/json")
                .putExtra(Intent.EXTRA_STREAM, uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                .apply { clipData = android.content.ClipData.newRawUri("bilikara report", uri) }
              activity.startActivity(Intent.createChooser(intent, null))
              complete(JSONObject().put("shared", true), null)
            }
          } catch (_: Exception) { complete(null, "cast_share_unavailable") }
          finally { sharing = false }
        }
      }, "bilikara-cast-report").start()
    }
  }
  /** Serializes downloads and grant cleanup across Host activity recreation. */
  class Diagnostics(private val activity: AppCompatActivity) {
    companion object {
      private val io = Executors.newSingleThreadExecutor { task -> Thread(task, "bilikara-diagnostics") }
    }
    // MainActivity builds this while Android instantiates it, before its base
    // Context is attached; cacheDir is only safe once an export runs.
    private val files by lazy {
      DiagnosticFiles(File(activity.cacheDir, "diagnostics")) { file ->
        activity.revokeUriPermission(uri(file), Intent.FLAG_GRANT_READ_URI_PERMISSION)
      }
    }
    private var busy = false
    private var closed = false

    private fun uri(file: File): Uri =
      FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", file)

    fun close() {
      closed = true
      // The receiving app can still be reading the shared URI after Host exits.
    }

    fun export(origin: String, token: String, format: String, copy: Boolean, complete: (JSONObject?, String?) -> Unit) {
      if (busy) { complete(null, "diagnostics_busy"); return }
      val limit = DiagnosticDownload.limit(token, format, copy)
      val cookie = CookieManager.getInstance().getCookie(origin)
      val unavailable = if (copy) "diagnostics_copy_unavailable" else "diagnostics_share_unavailable"
      if (closed || limit == null || cookie.isNullOrEmpty()) { complete(null, unavailable); return }
      busy = true
      io.execute {
        var file: File? = null
        var text: String? = null
        var failure: String? = null
        val mime = if (format == "zip") "application/zip" else "text/plain"
        try {
          val connection = URL("$origin/api/diagnostics/prepared/$token?format=$format").openConnection() as HttpURLConnection
          try {
            connection.instanceFollowRedirects = false
            connection.connectTimeout = 5000
            connection.readTimeout = 30000
            connection.setRequestProperty("Cookie", cookie)
            connection.setRequestProperty("Origin", origin)
            check(connection.responseCode == 200 && connection.contentType?.substringBefore(';') == mime)
            if (connection.contentLength > limit) throw DiagnosticDownload.TooLarge()
            connection.inputStream.use { input ->
              if (copy) {
                val output = ByteArrayOutputStream()
                DiagnosticDownload.transfer(input, output, limit)
                text = output.toString("UTF-8")
              } else {
                val filename = DiagnosticDownload.filename(connection.getHeaderField("Content-Disposition"), format)
                file = files.replace(filename) { output -> DiagnosticDownload.transfer(input, output, limit) }
              }
            }
          } finally { connection.disconnect() }
        } catch (_: DiagnosticDownload.TooLarge) {
          failure = if (copy) "diagnostics_clipboard_too_large" else unavailable
        } catch (_: Exception) { failure = unavailable }
        activity.runOnUiThread {
          try {
            if (failure != null || closed) complete(null, failure ?: unavailable)
            else if (copy) {
              val clip = ClipData.newPlainText("bilikara diagnostics", requireNotNull(text))
              if (Build.VERSION.SDK_INT >= 33) {
                clip.description.extras = PersistableBundle().apply {
                  putBoolean(ClipDescription.EXTRA_IS_SENSITIVE, true)
                }
              }
              requireNotNull(activity.getSystemService(ClipboardManager::class.java)).setPrimaryClip(clip)
              complete(JSONObject().put("copied", true), null)
            } else {
              val content = uri(requireNotNull(file))
              val intent = Intent(Intent.ACTION_SEND).setType(mime).putExtra(Intent.EXTRA_STREAM, content)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                .apply { clipData = ClipData.newRawUri("bilikara diagnostics", content) }
              activity.startActivity(Intent.createChooser(intent, null))
              complete(JSONObject().put("shared", true), null)
            }
          } catch (_: Exception) { complete(null, unavailable) }
          finally { busy = false }
        }
      }
    }
  }

  private data class Pending(val request: ExportRequest, val reply: JavaScriptReplyProxy,
    var file: java.io.File? = null)
  private var pending: Pending? = null
  private var installed = false
  private val picker = activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
    val job = pending ?: return@registerForActivityResult
    val uri = result.data?.data
    if (result.resultCode != Activity.RESULT_OK || uri == null) {
      complete(job, "cancelled")
    } else if (uri.scheme != "content") {
      complete(job, "failed", "文件选择器未返回可写文档")
    } else {
      Thread({
        try {
          // Looked up before the stream, which empties the file at once.
          if (HostLocalVideoSource.original(activity, uri)) {
            activity.runOnUiThread { complete(job, "failed", "这是已添加的本地视频，不能覆盖，请换一个文件名或位置") }
            return@Thread
          }
          activity.contentResolver.openOutputStream(uri, "w")?.use { stream ->
            requireNotNull(job.file).inputStream().use { it.copyTo(stream) }
          } ?: error("No output stream")
          activity.runOnUiThread { complete(job, "saved") }
        } catch (_: Exception) {
          activity.runOnUiThread { complete(job, "failed", "无法保存导出文件，请检查剩余空间或重新选择位置") }
        }
      }, "bilikara-export-save").start()
    }
  }

  private fun complete(job: Pending, status: String, error: String = "") {
    if (pending !== job) return
    pending = null
    job.file?.delete()
    job.file = null
    reply(job.reply, job.request.id, status, error)
  }

  private fun reply(target: JavaScriptReplyProxy, id: String, status: String, error: String = "") {
    // A replaced/destroyed WebView may no longer have a receiver.
    try { target.postMessage(JSONObject().put("id", id).put("status", status)
      .put("errorMessage", error).toString()) } catch (_: Exception) { }
  }

  fun install(webView: WebView, origin: String): Boolean {
    if (installed) return true
    val expected = Uri.parse(origin)
    if (expected.scheme != "http" || expected.host != "127.0.0.1" || expected.port <= 0 ||
      !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return false
    WebViewCompat.addWebMessageListener(webView, "BilikaraHostExport", setOf(origin)) {
        _, message, sourceOrigin, isMainFrame, reply ->
      if (!isMainFrame || sourceOrigin != expected || message.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
      val page = Uri.parse(webView.url ?: "")
      if (page.scheme != expected.scheme || page.authority != expected.authority ||
        page.path !in listOf("/", "/index.html")) return@addWebMessageListener
      val raw = message.data ?: return@addWebMessageListener
      if (raw.length > 2048) return@addWebMessageListener
      val input = try { JSONObject(raw) } catch (_: Exception) { return@addWebMessageListener }
      val id = input.optString("id")
      val request = ExportRequest.validated(id, input.optString("format"), input.optString("source"), input.optInt("pageSize"))
      if (request == null) {
        reply(reply, id.take(64), "failed", "无效的导出选项")
      } else if (pending != null) {
        reply(reply, id, "failed", "另一项导出尚未完成")
      } else {
        val job = Pending(request, reply)
        pending = job
        val cookie = CookieManager.getInstance().getCookie(origin).orEmpty()
        Thread({
          var file: java.io.File? = null
          try {
            // Construct the sole allowed endpoint ourselves, with the Host's
            // HttpOnly session. No credentials ever cross the JS bridge. The
            // shared Rust service renders the file, as on desktop and iOS.
            val query = "format=${request.format}&source=${Uri.encode(request.source)}&page_size=${request.pageSize}"
            val connection = URL("$origin/api/playlist/export?$query").openConnection() as HttpURLConnection
            val (mime, name) = try {
              connection.instanceFollowRedirects = false
              connection.connectTimeout = 5000
              // The Host renders the whole file before its response starts.
              connection.readTimeout = 180000
              connection.setRequestProperty("Cookie", cookie)
              connection.setRequestProperty("Origin", origin)
              if (connection.responseCode != 200) throw ExportFailure(hostMessage(connection))
              val mime = connection.contentType.orEmpty().substringBefore(';').trim()
              require(mime in listOf("text/csv", "image/png", "application/zip")) { "Unexpected export type" }
              val name = requireNotNull(Regex("filename=\"(bilikara-[A-Za-z0-9._-]{1,160}\\.(?:csv|png|zip))\"")
                .find(connection.getHeaderField("Content-Disposition").orEmpty())?.groupValues?.get(1))
              val directory = java.io.File(activity.cacheDir, "host-exports").apply { mkdirs() }
              // Only one Host export is pending; earlier files are abandoned leftovers.
              directory.listFiles()?.forEach { it.delete() }
              val target = java.io.File.createTempFile("bilikara-export-", ".tmp", directory)
              file = target
              connection.inputStream.use { input ->
                target.outputStream().use { output ->
                  val buffer = ByteArray(64 * 1024)
                  var total = 0L
                  while (true) {
                    val count = input.read(buffer)
                    if (count < 0) break
                    total += count
                    require(total <= 256L * 1024 * 1024) { "Export too large" }
                    output.write(buffer, 0, count)
                  }
                }
              }
              mime to name
            } finally { connection.disconnect() }
            val target = requireNotNull(file)
            activity.runOnUiThread {
              if (pending === job) {
                job.file = target
                try {
                  picker.launch(Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                    .setType(mime).putExtra(Intent.EXTRA_TITLE, name))
                } catch (_: Exception) { complete(job, "failed", "无法打开系统文件保存窗口") }
              } else target.delete()
            }
          } catch (failure: ExportFailure) {
            file?.delete()
            activity.runOnUiThread { complete(job, "failed", failure.message.orEmpty()) }
          } catch (_: Exception) {
            file?.delete()
            activity.runOnUiThread { complete(job, "failed", "无法生成导出文件，请返回 Host 后重试；记录过大时请减少每页歌曲数或改用 CSV") }
          }
        }, "bilikara-export-prepare").start()
      }
    }
    installed = true
    return true
  }
}

private class ExportFailure(message: String) : Exception(message)

/** The Host's own bounded error text, or a generic retry hint. */
private fun hostMessage(connection: HttpURLConnection): String = try {
  val body = connection.errorStream?.use { stream ->
    val bytes = ByteArray(4096)
    var size = 0
    while (size < bytes.size) {
      val count = stream.read(bytes, size, bytes.size - size)
      if (count < 0) break
      size += count
    }
    String(bytes, 0, size, Charsets.UTF_8)
  }.orEmpty()
  JSONObject(body).optString("error").take(200).ifEmpty { null }
} catch (_: Exception) { null } ?: "无法生成导出文件，请返回 Host 后重试"
