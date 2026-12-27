// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Activity
import android.content.Intent
import android.net.Uri
import android.webkit.CookieManager
import android.webkit.WebView
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.Proxy
import java.net.URL

/** The Android side of the LAN Remote history export: the page's bridge, the
 * Host request, the private cache and the system save window. Ordering,
 * cancellation and ownership belong to [RemoteExportJobs]. */
internal class RemoteExports(private val activity: AppCompatActivity, private val cacheOwner: String) {
  @Volatile private var origin = ""
  @Volatile private var cookie = ""
  @Volatile private var connection: HttpURLConnection? = null

  private val jobs: RemoteExportJobs<Uri> = RemoteExportJobs(object : RemoteExportJobs.Io<Uri> {
    override fun worker(body: () -> Unit) { Thread(body, "bilikara-remote-export").start() }
    override fun main(body: () -> Unit) { activity.runOnUiThread(body) }
    override fun createTemp(): File =
      RemoteCacheFiles.exportFile(File(activity.cacheDir, RemoteCacheFiles.EXPORTS), cacheOwner)
    override fun download(request: ExportRequest, file: File, cancelled: () -> Boolean): Pair<String, String> {
      // Direct, like the WebView's LAN bypass: never through a system proxy.
      val opened = URL(RemoteExportPolicy.url(origin, request)).openConnection(Proxy.NO_PROXY) as HttpURLConnection
      connection = opened
      try {
        check(!cancelled()) { "cancelled" }
        opened.instanceFollowRedirects = false
        opened.useCaches = false
        opened.connectTimeout = 5000
        // The Host renders the whole file before its response starts.
        opened.readTimeout = 180000
        // This device's Host identity; it never reaches the page.
        opened.setRequestProperty("Cookie", cookie)
        opened.setRequestProperty("Origin", origin)
        if (opened.responseCode != 200) throw RemoteExportRefusal(hostErrorText(opened).orEmpty())
        val mime = requireNotNull(RemoteExportPolicy.mime(opened.contentType))
        val name = requireNotNull(RemoteExportPolicy.filename(opened.getHeaderField("Content-Disposition"), mime))
        require(opened.contentLengthLong <= RemoteExportPolicy.MAX_BYTES)
        val complete = opened.inputStream.use { input ->
          file.outputStream().use { copyUnlessCancelled(input, it, RemoteExportPolicy.MAX_BYTES, cancelled) }
        }
        check(complete) { "cancelled" }
        return mime to name
      } finally {
        connection = null
        opened.disconnect()
      }
    }
    override fun abortDownload() {
      // A read may be blocked for up to the read timeout; closing the
      // connection ends it. Off the main thread: disconnect can touch the socket.
      connection?.let { open -> Thread({ runCatching { open.disconnect() } }, "bilikara-remote-export-abort").start() }
    }
    override fun openSaveWindow(mime: String, name: String): Boolean = runCatching {
      picker.launch(Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
        .setType(mime).putExtra(Intent.EXTRA_TITLE, name))
    }.isSuccess
    // One non-truncating read/write descriptor: its size is checked and its
    // bytes written through the same open (see RemoteExportJobs).
    override fun openTarget(target: Uri): RemoteExportJobs.Target? {
      // A provider that cannot open the document read/write (often a
      // stream-only cloud provider) cannot have it checked before writing.
      val descriptor = try {
        activity.contentResolver.openFileDescriptor(target, "rw")
      } catch (_: java.io.FileNotFoundException) {
        throw RemoteExportUnverifiable()
      } catch (_: IllegalArgumentException) {
        throw RemoteExportUnverifiable()
      } catch (_: UnsupportedOperationException) {
        throw RemoteExportUnverifiable()
      } ?: return null
      val stream = java.io.FileOutputStream(descriptor.fileDescriptor)
      return object : RemoteExportJobs.Target {
        override fun size(): Long? =
          descriptor.statSize.takeIf { it >= 0 } ?: runCatching { stream.channel.size() }.getOrNull()?.takeIf { it >= 0 }
        override fun output(): java.io.OutputStream = object : java.io.OutputStream() {
          override fun write(b: Int) = stream.write(b)
          override fun write(b: ByteArray, off: Int, len: Int) = stream.write(b, off, len)
          override fun flush() = stream.flush()
          // The descriptor is closed with the target.
          override fun close() = flush()
        }
        override fun truncate(length: Long) { stream.channel.truncate(length) }
        override fun close() {
          runCatching { stream.flush() }
          descriptor.close()
        }
      }
    }
  })

  // Registered while the Activity is constructed, like its other launchers. The
  // result goes to the job that opened this window; anything writable must be a
  // content document.
  private val picker: ActivityResultLauncher<Intent> = activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
    jobs.saveWindowResult(result.data?.data?.takeIf { result.resultCode == Activity.RESULT_OK && it.scheme == "content" })
  }

  /** [document] is the page generation the message belongs to; [current] tells
   * whether the WebView is still this Activity's live Remote page. */
  fun install(view: WebView, target: RemoteTarget, document: () -> Long, current: () -> Boolean) {
    if (!RemoteExportPolicy.installs(target) || !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return
    WebViewCompat.addWebMessageListener(view, RemoteExportPolicy.BRIDGE, setOf(target.origin)) {
        _, message, sourceOrigin, isMainFrame, reply ->
      // Read the payload only after the frame, origin, document and type checks.
      if (!current() || !RemoteExportPolicy.accepts(target, sourceOrigin.toString(), view.url.orEmpty(),
          isMainFrame, message.type == WebMessageCompat.TYPE_STRING, 0)) return@addWebMessageListener
      val raw = RemoteExportPolicy.admit(message.data) ?: return@addWebMessageListener
      when (val parsed = RemoteExportPolicy.parse(raw)) {
        is RemoteExportPolicy.Start -> {
          origin = target.origin
          cookie = CookieManager.getInstance().getCookie(target.origin).orEmpty()
          jobs.start(parsed.request, document()) { send(reply, it) }
        }
        is RemoteExportPolicy.Cancel -> jobs.cancel(parsed.id, document())
        is RemoteExportPolicy.Invalid -> parsed.id?.let { send(reply, RemoteExportPolicy.reply(it, "failed", "invalid")) }
        null -> {}
      }
    }
  }

  /** The page is gone (navigation, error page, exit or destroy): its export
   * stops without a reply. */
  fun discard() = jobs.discard()

  private fun send(reply: JavaScriptReplyProxy, message: String) {
    // A replaced or destroyed WebView may no longer have a receiver.
    runCatching { reply.postMessage(message) }
  }
}

/** The Host's bounded JSON error text, if any. */
private fun hostErrorText(connection: HttpURLConnection): String? = runCatching {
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
}.getOrNull()
