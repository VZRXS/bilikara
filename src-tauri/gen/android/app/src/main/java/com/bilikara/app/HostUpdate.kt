// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.Intent
import android.content.pm.ApplicationInfo
import android.content.pm.PackageInfo
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import android.provider.Settings
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.FileProvider
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.net.URI
import java.security.MessageDigest

/** APK transport and Android package validation. Never bypass the OS installer.
 * Only an explicit Host update action can start this operation. */
internal class HostUpdate(private val activity: AppCompatActivity) {
  private var busy = false
  private var last = "failed"
  private val waiting = mutableListOf<(String) -> Unit>()

  /** The source works, at `rate` bytes a millisecond, but another one is probably quicker. */
  internal class SlowSource(val rate: Double) : Exception()

  /** For a page that was loaded during the download, which asked for nothing itself:
   * how the running one ends, or how the last one ended. */
  fun outcome(complete: (String) -> Unit) { if (busy) waiting += complete else complete(last) }

  fun install(input: JSONObject, reply: (JSONObject?, String?) -> Unit) {
    if (busy) { reply(null, "更新正在进行，请稍候"); return }
    last = "failed"
    val complete = { result: String?, error: String? ->
      busy = false; last = result ?: "failed"
      reply(result?.let { JSONObject().put("result", it) }, error)
      waiting.toList().also { waiting.clear() }.forEach { it(last) }
    }
    if (testPackage || !Build.SUPPORTED_ABIS.contains("arm64-v8a")) {
      complete(null, "当前测试签名或设备架构不支持正式包覆盖更新，请使用对应的测试 APK"); return
    }
    val bytes = input.optLong("bytes")
    val hash = input.optString("sha256")
    val urls = input.optJSONArray("urls")
    if (bytes !in 1..MAX_BYTES || !hash.matches(Regex("[a-f0-9]{64}")) || urls == null || urls.length() !in 1..2) {
      complete(null, "APK 发布元数据无效"); return
    }
    val sources = (0 until urls.length()).map { urls.optString(it) }
    if (sources.any { !allowedSource(it) }) { complete(null, "APK 下载地址无效"); return }
    busy = true
    Thread({
      val directory = File(activity.cacheDir, "updates")
      val partial = File(directory, "bilikara-update.partial")
      val apk = File(directory, "bilikara-update.apk")
      try {
        check(directory.mkdirs() || directory.isDirectory)
        check(directory.canonicalFile.parentFile == activity.cacheDir.canonicalFile)
        check(directory.usableSpace > bytes * 2)
        val until = SystemClock.elapsedRealtime() + TOTAL_MS
        val downloaded = firstThatDelivers(fastestFirst(sources)) { source, another, quicker ->
          try { download(source, partial, bytes, hash, another, quicker, until) }
          catch (failure: Exception) { partial.delete(); throw failure }
        }
        check(downloaded) { "APK download or digest failed" }
        validatePackage(partial)
        check(!apk.exists() || apk.delete())
        check(partial.renameTo(apk))
        activity.runOnUiThread {
          try {
            val result = if (Build.VERSION.SDK_INT >= 26 && !activity.packageManager.canRequestPackageInstalls()) {
              activity.startActivity(Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${activity.packageName}")))
              "permission"
            } else {
              val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", apk)
              activity.startActivity(Intent(Intent.ACTION_VIEW).setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))
              "installer"
            }
            complete(result, null)
          } catch (_: Exception) { complete(null, "无法打开系统安装器，请检查安装权限") }
        }
      } catch (_: Exception) {
        partial.delete()
        activity.runOnUiThread { complete(null, "APK 下载或校验失败：请检查网络、空间，以及版本与签名是否匹配") }
      }
    }, "bilikara-apk-update").start()
  }

  @Suppress("DEPRECATION")
  private fun validatePackage(file: File) {
    val flags = if (Build.VERSION.SDK_INT >= 28) PackageManager.GET_SIGNING_CERTIFICATES else PackageManager.GET_SIGNATURES
    val candidate = activity.packageManager.getPackageArchiveInfo(file.path, flags) ?: error("Invalid APK")
    val installed = activity.packageManager.getPackageInfo(activity.packageName, flags)
    check(candidate.packageName == activity.packageName)
    val nextCode = if (Build.VERSION.SDK_INT >= 28) candidate.longVersionCode else candidate.versionCode.toLong()
    val oldCode = if (Build.VERSION.SDK_INT >= 28) installed.longVersionCode else installed.versionCode.toLong()
    check(nextCode > oldCode) { "Not an Android upgrade" }
    check((candidate.applicationInfo?.flags ?: ApplicationInfo.FLAG_DEBUGGABLE) and ApplicationInfo.FLAG_DEBUGGABLE == 0)
    fun signers(info: PackageInfo): Set<String> {
      val signatures = if (Build.VERSION.SDK_INT >= 28) info.signingInfo?.apkContentsSigners else info.signatures
      return signatures.orEmpty().map { signature -> digestHex(MessageDigest.getInstance("SHA-256").digest(signature.toByteArray())) }.toSet()
    }
    val expected = signers(installed)
    // Exact signer parity intentionally fails closed on unplanned key rotation.
    check(expected.isNotEmpty() && signers(candidate) == expected)
  }

  companion object {
    /** Under its own id and key: a release cannot replace it. */
    val testPackage = BuildConfig.DEBUG || BuildConfig.APPLICATION_ID != "com.bilikara.app"
    const val MAX_BYTES = 256L * 1024 * 1024
    /** All sources: a slow network may take its time, silence ends a source after 30 s.
     * The page waits five minutes longer (installUpdate in android-platform.js) and
     * the Host ten (ANDROID_DOWNLOAD_SECONDS). */
    private const val TOTAL_MS = 60L * 60 * 1000
    private const val SLOW_AFTER_MS = 60L * 1000
    private const val SLOW_REST_MS = 10L * 60 * 1000
    private const val SAMPLE_BYTES = 1024L * 1024
    private const val SAMPLE_MS = 4000L
    internal fun allowedSource(value: String): Boolean {
      val uri = try { URI(value) } catch (_: Exception) { return false }
      val prefix = when (uri.host) {
        "github.com" -> "/VZRXS/bilikara/releases/download/"
        "api.kevinx96.icu" -> "/bilikara/releases/download/"
        else -> return false
      }
      if (uri.scheme != "https" || uri.port !in listOf(-1,443) || uri.userInfo != null || uri.rawQuery != null || uri.rawFragment != null) return false
      val tail = uri.rawPath?.removePrefix(prefix) ?: return false
      val parts = tail.split('/')
      return uri.rawPath!!.startsWith(prefix) && parts.size == 2 && parts[0].matches(Regex("v[0-9A-Za-z.-]{1,79}")) &&
        parts[1] == "bilikara-${parts[0]}-android-arm64.apk"
    }
    /** Where the two sources send the client for the bytes themselves. */
    internal fun allowedRedirect(url: URL): Boolean = url.protocol == "https" && url.userInfo == null && url.port in listOf(-1,443) &&
      (allowedSource(url.toString()) || url.host in setOf("release-assets.githubusercontent.com", "objects.githubusercontent.com") ||
        url.host == "download.kevinx96.icu" && allowedSource(url.toString().replaceFirst("//download.", "//api.")))

    /** At the average rate so far. A slow source makes way for the next one after a minute. */
    internal fun keepsUp(elapsedMs: Long, done: Long, total: Long) =
      elapsedMs < SLOW_AFTER_MS || elapsedMs * (total - done) <= SLOW_REST_MS * done

    /** Whether a source stays behind the average rate of one that was left. */
    internal fun behind(elapsedMs: Long, done: Long, quicker: Double) = elapsedMs >= SLOW_AFTER_MS && done < quicker * elapsedMs

    /** Tries the sources (address and sampled speed) in turn. `attempt` learns when it
     * may leave a slow source with [SlowSource]: for a next one that answered its sample,
     * or for one that was left and had been quicker. At the end the quickest one that
     * was left gets all the time there is, so that none starts again after half of it. */
    internal fun firstThatDelivers(sources: List<Pair<String, Double>>, attempt: (String, Boolean, Double) -> Unit): Boolean {
      val slow = mutableListOf<Pair<String, Double>>()
      for ((index, source) in sources.withIndex()) {
        val another = index + 1 < sources.size && sources[index + 1].second > 0
        try { attempt(source.first, another, slow.maxOfOrNull { it.second } ?: 0.0); return true }
        catch (left: SlowSource) { slow += source.first to left.rate }
        catch (_: Exception) { }
      }
      return slow.sortedByDescending { it.second }.any { source -> try { attempt(source.first, false, 0.0); true } catch (_: Exception) { false } }
    }

    private fun open(source: URL, until: Long, configure: (HttpURLConnection) -> Unit = {}): HttpURLConnection {
      var url = source
      repeat(6) {
        check(SystemClock.elapsedRealtime() < until)
        val connection = url.openConnection() as HttpURLConnection
        connection.instanceFollowRedirects = false; connection.connectTimeout = 15000; connection.readTimeout = 30000
        connection.setRequestProperty("User-Agent", "bilikara-android")
        configure(connection)
        val redirected = try { connection.responseCode in setOf(301,302,303,307,308) }
          catch (failure: Exception) { connection.disconnect(); throw failure }
        if (!redirected) return connection
        val next = connection.getHeaderField("Location")
        connection.disconnect()
        url = URL(url, next ?: error("Missing redirect"))
        check(allowedRedirect(url))
      }
      error("Too many redirects")
    }

    /** GitHub is quick in one country and the mirror in another: both send the
     * start of the package at the same time, and the quicker one is used first.
     * Each comes with its speed, 0 without an answer. */
    private fun fastestFirst(sources: List<String>): List<Pair<String, Double>> {
      if (sources.size < 2) return sources.map { it to 0.0 }
      val speeds = java.util.concurrent.ConcurrentHashMap<String, Double>()
      val samples = sources.map { source ->
        Thread({
          val started = SystemClock.elapsedRealtime()
          var got = 0L
          try {
            val connection = open(URL(source), started + SAMPLE_MS) {
              it.connectTimeout = SAMPLE_MS.toInt(); it.readTimeout = SAMPLE_MS.toInt()
              it.setRequestProperty("Range", "bytes=0-${SAMPLE_BYTES - 1}")
            }
            try {
              check(connection.responseCode in 200..299)
              connection.inputStream.use { input ->
                val buffer = ByteArray(64 * 1024)
                while (got < SAMPLE_BYTES && SystemClock.elapsedRealtime() - started < SAMPLE_MS) {
                  val count = input.read(buffer); if (count < 0) break
                  got += count
                  speeds[source] = got.toDouble() / (SystemClock.elapsedRealtime() - started).coerceAtLeast(1)
                }
              }
            } finally { connection.disconnect() }
          } catch (_: Exception) { }
        }, "bilikara-apk-sample").apply { isDaemon = true; start() }
      }
      val end = SystemClock.elapsedRealtime() + SAMPLE_MS
      samples.forEach { it.join((end - SystemClock.elapsedRealtime()).coerceAtLeast(1)) }
      return sources.map { it to (speeds[it] ?: 0.0) }.sortedByDescending { it.second }
    }
    private fun digestHex(bytes: ByteArray) = bytes.joinToString("") { "%02x".format(it.toInt() and 255) }
    private fun download(source: String, destination: File, expectedBytes: Long, expectedHash: String, another: Boolean, quicker: Double, until: Long) {
      val started = SystemClock.elapsedRealtime()
      val connection = open(URL(source), until)
      try {
        check(connection.responseCode == 200)
        val digest = MessageDigest.getInstance("SHA-256")
        var total = 0L
        connection.inputStream.use { input -> destination.outputStream().use { output ->
          val buffer = ByteArray(64 * 1024)
          while (true) {
            val elapsed = SystemClock.elapsedRealtime() - started
            check(started + elapsed < until)
            if (another && !keepsUp(elapsed, total, expectedBytes) || behind(elapsed, total, quicker)) throw SlowSource(total.toDouble() / elapsed)
            val count = input.read(buffer); if (count < 0) break
            total += count; check(total <= expectedBytes && total <= MAX_BYTES)
            digest.update(buffer, 0, count); output.write(buffer, 0, count)
          }
          output.fd.sync()
        } }
        check(total == expectedBytes && digestHex(digest.digest()) == expectedHash)
      } finally { connection.disconnect() }
    }
  }
}
