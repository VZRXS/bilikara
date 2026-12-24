package com.bilikara.app

import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import android.webkit.WebView
import androidx.appcompat.app.AppCompatActivity
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import org.json.JSONObject

/** Origin-scoped Android I/O only. Remote pages and subframes never get this bridge. */
internal class HostPlatform(private val activity: AppCompatActivity,
  private val updatePreferenceName: String = "bilikara-update-preferences-v1",
  private val diagnostics: HostWebViewDiagnostics = HostWebViewDiagnostics(activity),
  private val wifiDetection: HostWifiDetection? = null,
  private val cameraPermission: CameraPermission? = null,
  private val openVideo: (Intent) -> Unit = activity::startActivity,
  exitHistory: ProcessExitReport.History = systemExitHistory(activity)) {
  private var installed = false
  private val updater = HostUpdate(activity)
  private val diagnosticExports = HostExports.Diagnostics(activity)
  private val platformEnvironment =
    PlatformEnvironment(Build.VERSION.SDK_INT, { activity.packageName }, exitHistory, ::environment)
  /** The exit history query never runs on the WebView message thread. */
  private val exitQueries = java.util.concurrent.Executors.newSingleThreadExecutor()

  fun close() {
    diagnosticExports.close()
    exitQueries.shutdownNow()
  }

  fun install(webView: WebView, origin: String): Boolean {
    if (installed) return true
    val expected = Uri.parse(origin)
    if (expected.scheme != "http" || expected.host != "127.0.0.1" || expected.port <= 0 ||
      !WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) return false
    WebViewCompat.addWebMessageListener(webView, "BilikaraHostPlatform", setOf(origin)) {
        _, message, sourceOrigin, isMainFrame, reply ->
      if (!isMainFrame || sourceOrigin != expected || message.type != WebMessageCompat.TYPE_STRING) return@addWebMessageListener
      val page = Uri.parse(webView.url ?: "")
      if (page.scheme != expected.scheme || page.authority != expected.authority ||
        page.path !in listOf("/", "/index.html")) return@addWebMessageListener
      val raw = message.data ?: return@addWebMessageListener
      if (raw.length > 8192) return@addWebMessageListener
      val input = try { JSONObject(raw) } catch (_: Exception) { return@addWebMessageListener }
      val id = input.optString("id")
      if (!id.matches(Regex("[A-Za-z0-9_-]{1,64}"))) return@addWebMessageListener
      val result = JSONObject().put("id", id)
      val action = input.optString("action")
      if (action == "request-wifi-detection-permission") {
        fun respond(state: WifiPermissionState?, failure: String?) {
          if (state != null) result.put("ok", true).put("data", state.json())
          else result.put("ok", false).put("code", failure).put("error", failure)
          runCatching { reply.postMessage(result.toString()) }
        }
        if (wifiDetection == null) respond(null, "permission_unavailable") else wifiDetection.permission(::respond)
        return@addWebMessageListener
      }
      if (action == "camera-permission") {
        fun respond(state: String?, failure: String?) {
          if (state != null) result.put("ok", true).put("data", CameraPermissionPolicy.json(state))
          else result.put("ok", false).put("code", failure).put("error", failure)
          runCatching { reply.postMessage(result.toString()) }
        }
        if (cameraPermission == null) respond(null, "permission_unavailable") else cameraPermission.request(::respond)
        return@addWebMessageListener
      }
      if (action == "previous-exit") {
        exitQueries.execute {
          val data = runCatching { platformEnvironment.previousExit() }
            .getOrElse { JSONObject().put("available", false).put("reason", "query_failed") }
          activity.runOnUiThread {
            // Reply only to the Host document that asked, while it is still loaded.
            val current = Uri.parse(webView.url ?: "")
            if (activity.isFinishing || activity.isDestroyed || current.scheme != expected.scheme ||
              current.authority != expected.authority || current.path !in listOf("/", "/index.html")) return@runOnUiThread
            result.put("ok", true).put("data", data)
            runCatching { reply.postMessage(result.toString()) }
          }
        }
        return@addWebMessageListener
      }
      if (action == "update-outcome") {
        updater.outcome { outcome ->
          result.put("ok", true).put("data", JSONObject().put("result", outcome))
          runCatching { reply.postMessage(result.toString()) }
        }
        return@addWebMessageListener
      }
      if (input.optString("action") == "install-update") {
        updater.install(input.optJSONObject("package") ?: JSONObject()) { data, error ->
          if (error == null) result.put("ok", true).put("data", data)
          else result.put("ok", false).put("error", error)
          try { reply.postMessage(result.toString()) } catch (_: Exception) { }
        }
        return@addWebMessageListener
      }
      if (action == "share-diagnostics" || action == "copy-diagnostics") {
        val copy = action == "copy-diagnostics"
        diagnosticExports.export(origin, input.optString("token"), if (copy) "txt" else input.optString("format"), copy) { data, error ->
          if (error == null) result.put("ok", true).put("data", data)
          else result.put("ok", false).put("code", error).put("error", error)
          runCatching { reply.postMessage(result.toString()) }
        }
        return@addWebMessageListener
      }
      if (input.optString("action") == "share-cast-report") {
        HostExports.shareCastReport(activity, origin) { data, error ->
          if (error == null) result.put("ok", true).put("data", data)
          else result.put("ok", false).put("error", error)
          try { reply.postMessage(result.toString()) } catch (_: Exception) { }
        }
        return@addWebMessageListener
      }
      try {
        val data = when (input.optString("action")) {
          "open-wifi-settings" -> JSONObject().put("opened", true).put("panel",
            openHostWifiSettings(Build.VERSION.SDK_INT) { setting -> activity.startActivity(Intent(setting)) })
          "open-location-settings" -> {
            activity.startActivity(Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS))
            JSONObject().put("opened", true)
          }
          "open-app-settings" -> {
            (cameraPermission ?: error("app_settings_unavailable")).openSettings()
            JSONObject().put("opened", true)
          }
          "open-room-authorization" -> {
            HostRoomAuthorization(activity).open(input.optString("url"))
          }
          "open-bilibili-login" -> {
            val url = HostLoginLink.validated(input.optString("url")) ?: error("invalid_login_url")
            activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE))
            JSONObject().put("opened", true)
          }
          "open-bilibili-video" -> {
            val url = HostBilibiliVideo.validated(input.optString("url")) ?: error("invalid_video_url")
            openVideo(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE))
            JSONObject().put("opened", true)
          }
          "open-qr-web-link" -> {
            val url = HostQrWebLink.validated(input.optString("url")) ?: error("invalid_qr_link")
            activity.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)).addCategory(Intent.CATEGORY_BROWSABLE))
            JSONObject().put("opened", true)
          }
          "validate-remote-target" -> JSONObject().put("valid", RemoteTarget.onDevice(input.optString("target")) != null)
          "enter-remote-mode" -> {
            val target = RemoteTarget.onDevice(input.optString("target")) ?: error("Invalid Remote target")
            val pausedItem = input.getString("pausedItem")
            require(pausedItem.length <= 256)
            // An invalid position hint is dropped: pausedItem alone still keeps
            // the returning song paused, so it never blocks the handoff.
            // Strict JSON types: string identities and a number or null time.
            val resume = input.optJSONObject("resume")?.let { hint ->
              RemoteResume.validated(hint.opt("itemId"), hint.opt("variantId"),
                hint.opt("currentTime").takeUnless { it == JSONObject.NULL })
            }?.takeIf { it.itemId == pausedItem }
            // Appearance is a closed set; anything else keeps the Remote's own setting.
            val appearance = input.optJSONObject("appearance")
            val theme = RemoteBuiltin.theme(appearance?.opt("theme") as? String)
            val language = RemoteBuiltin.language(appearance?.opt("language") as? String)
            RemoteModeRestart.enter(activity as MainActivity, target, pausedItem, resume, theme, language) { started ->
              result.put("ok", started)
              if (!started) result.put("error", "remote_mode_handoff_timeout")
              runCatching { reply.postMessage(result.toString()) }
            }
            return@addWebMessageListener
          }
          "remote-mode-startup" -> {
            val prefs = ModeRoute.preferences(activity)
            val requested = prefs.getBoolean("rescan", false)
            val returnId = prefs.getString("returnId", null)
            // A paused item belongs only to an active return. A launch without
            // one (for example after Remote was removed from Recents) clears the
            // residue and reports nothing, so the ordinary countdown applies.
            val pausedItem = if (returnId == null) "" else prefs.getString("pausedItem", "").orEmpty()
            val resume = if (pausedItem.isEmpty()) null else RemoteResume.validated(pausedItem,
              prefs.getString("pausedVariant", null), prefs.getString("pausedTime", null)?.toDoubleOrNull())
            if (returnId == null && (prefs.contains("pausedItem") || RemoteResume.keys.any(prefs::contains))) {
              check(prefs.edit().remove("pausedItem").apply { RemoteResume.keys.forEach { remove(it) } }.commit())
            }
            JSONObject().put("returnId", returnId).put("rescan", requested).put("pausedItem", pausedItem)
              .put("resume", resume?.let {
                JSONObject().put("itemId", it.itemId).put("variantId", it.variantId)
                  .put("currentTime", it.currentTime ?: JSONObject.NULL)
              } ?: JSONObject.NULL)
          }
          "complete-remote-return" -> {
            val prefs = ModeRoute.preferences(activity)
            val pending = prefs.getString("returnId", null)
            if (pending != null) {
              require(input.getString("returnId") == pending)
              check(prefs.edit().remove("returnId").remove("rescan").remove("pausedItem")
                .apply { RemoteResume.keys.forEach { remove(it) } }.commit())
            }
            JSONObject()
          }
          "environment" -> platformEnvironment.environment()
          "webview-diagnostics" -> { diagnostics.show(webView); JSONObject().put("shown", true) }
          "get-update-preferences" -> updatePreferences()
          "save-update-preferences" -> saveUpdatePreferences(input.getJSONObject("preferences"))
          else -> error("Unsupported platform action")
        }
        result.put("ok", true).put("data", data)
      } catch (_: HostRoomAuthorization.WeChatUnavailable) {
        result.put("ok", false).put("code", "purek_wechat_unavailable").put("error", "WeChat unavailable")
      } catch (_: Exception) {
        val code = when (action) {
          "open-wifi-settings" -> "wifi_settings_unavailable"
          "open-location-settings" -> "location_settings_unavailable"
          "open-app-settings" -> "app_settings_unavailable"
          else -> null
        }
        result.put("ok", false).put("code", code).put("error", code ?: "Android 系统操作失败，请确认有可用的浏览器或系统组件")
      }
      reply.postMessage(result.toString())
    }
    installed = true
    return true
  }

  private fun environment(): JSONObject {
    val webView = WebViewCompat.getCurrentWebViewPackage(activity)
    return JSONObject().put("release", Build.VERSION.RELEASE).put("sdk", Build.VERSION.SDK_INT)
      .put("manufacturer", Build.MANUFACTURER).put("model", Build.MODEL)
      .put("version_name", BuildConfig.VERSION_NAME).put("version_code", BuildConfig.VERSION_CODE)
      .put("webview_package", webView?.packageName ?: "unknown")
      .put("webview_version", webView?.versionName ?: "unknown")
      .put("debug_build", BuildConfig.DEBUG).put("diagnostics_export", true)
  }

  companion object {
    /** ApplicationExitInfo history (API 30+; ProcessExitReport.query never asks earlier). */
    fun systemExitHistory(activity: AppCompatActivity) = ProcessExitReport.History { packageName, max ->
      if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) emptyList()
      else activity.getSystemService(android.app.ActivityManager::class.java)
        .getHistoricalProcessExitReasons(packageName, 0, max)
        .map { ProcessExitReport.Exit(it.processName, it.reason, it.status, it.importance, it.timestamp) }
    }
  }

  private fun updatePreferences(): Any {
    val stored = activity.getSharedPreferences(updatePreferenceName, 0)
    if (!stored.contains("automatic") && !stored.contains("preview")) return JSONObject.NULL
    check(stored.contains("automatic") && stored.contains("preview"))
    return JSONObject().put("automatic", stored.getBoolean("automatic", true))
      .put("preview", stored.getBoolean("preview", false))
  }

  private fun saveUpdatePreferences(input: JSONObject): JSONObject {
    check(input.length() == 2 && input.get("automatic") is Boolean && input.get("preview") is Boolean)
    val stored = activity.getSharedPreferences(updatePreferenceName, 0)
    check(stored.edit().putBoolean("automatic", input.getBoolean("automatic"))
      .putBoolean("preview", input.getBoolean("preview")).commit())
    return input
  }

}
