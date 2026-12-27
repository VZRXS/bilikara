// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.Intent
import android.content.ActivityNotFoundException
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

@RunWith(AndroidJUnit4::class)
class HostBridgeRoleTest {
  @Test fun sameOriginRemoteAndAudienceCannotUseHostWindowOrPlatformBridges() {
    // A real WebView/message listener regression, with an isolated HTTP page.
    // This fixture does not start or impersonate the Rust application service.
    val server = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
    val origin = "http://127.0.0.1:${server.localPort}"
    val preferenceName = "bilikara-update-role-fixture-${System.nanoTime()}"
    val worker = thread(isDaemon = true) {
      while (!server.isClosed) {
        try {
          server.accept().use { socket ->
            socket.soTimeout = 5000
            val reader = socket.getInputStream().bufferedReader()
            while (!reader.readLine().isNullOrEmpty()) { }
            val body = "<!doctype html><title>Bridge role fixture</title>".toByteArray()
            socket.getOutputStream().apply {
              write("HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n".toByteArray())
              write(body)
              flush()
            }
          }
        } catch (error: Exception) {
          if (!server.isClosed) throw error
        }
      }
    }
    try {
      val context = InstrumentationRegistry.getInstrumentation().targetContext
      ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
        lateinit var view: WebView
        lateinit var controls: HostWindowControls
        lateinit var presentation: HostPresentation
        val videoIntents = mutableListOf<Intent>()
        scenario.onActivity { activity ->
          view = WebView(activity)
          view.settings.javaScriptEnabled = true
          activity.setContentView(view)
          controls = HostWindowControls(activity)
          assertTrue(controls.install(view, origin))
          assertTrue(HostPlatform(activity, preferenceName, openVideo = { intent ->
            videoIntents.add(intent)
            if (intent.dataString?.endsWith("?p=2") == true) throw ActivityNotFoundException("synthetic handler absence")
          }).install(view, origin))
          presentation = HostPresentation(activity)
          assertTrue(presentation.install(view, origin))
          assertTrue(activity.exports.install(view, origin))
        }
        try {
          for (path in listOf("/", "/remote", "/remote.html", "/controller.html", "/audience", "/index.html")) {
            videoIntents.clear()
            val loaded = CountDownLatch(1)
            scenario.onActivity {
              view.webViewClient = object : WebViewClient() {
                override fun onPageFinished(view: WebView, url: String) { loaded.countDown() }
              }
              view.loadUrl(origin + path)
            }
            assertTrue("Page loaded: $path", loaded.await(10, TimeUnit.SECONDS))
            val received = CountDownLatch(1)
            var result = ""
            var orientation = 0
            scenario.onActivity { activity ->
              orientation = activity.requestedOrientation
              view.evaluateJavascript("""
                window.bridgeReplies = {sent: true};
                BilikaraHostWindow.onmessage = e => bridgeReplies.window = e.data;
                BilikaraHostPlatform.onmessage = e => {
                  const reply = JSON.parse(e.data);
                  if (reply.id === 'role-test') bridgeReplies.platform = reply.ok;
                  else bridgeReplies[reply.id] = reply;
                };
                BilikaraHostPresentation.onmessage = e => {
                  const reply = JSON.parse(e.data);
                  bridgeReplies.presentation = reply.ok && typeof reply.data === 'boolean';
                };
                BilikaraHostExport.onmessage = e => bridgeReplies.exports = JSON.parse(e.data).status;
                // An invalid request is answered without preparing or saving anything.
                BilikaraHostExport.postMessage(JSON.stringify({id:'exportRole',format:'exe',source:'history',pageSize:50}));
                BilikaraHostWindow.postMessage('enter');
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'role-test',action:'environment'}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'wifiPermission',action:'request-wifi-detection-permission'}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'cameraPermission',action:'camera-permission'}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'appSettings',action:'open-app-settings'}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'videoSuccess',action:'open-bilibili-video',url:'https://www.bilibili.com/video/BV1yyjzzCEQn'}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'videoFailure',action:'open-bilibili-video',url:'https://www.bilibili.com/video/BV1yyjzzCEQn?p=2'}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'videoDenied',action:'open-bilibili-video',url:'https://account.bilibili.com/login'}));
                if (!['/', '/index.html'].includes(location.pathname)) {
                  BilikaraHostPlatform.postMessage(JSON.stringify({id:'diagnosticsDenied',action:'webview-diagnostics'}));
                }
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'preferencesRead',action:'get-update-preferences'}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'preferencesSave',action:'save-update-preferences',preferences:{automatic:false,preview:true}}));
                BilikaraHostPlatform.postMessage(JSON.stringify({id:'preferencesInvalid',action:'save-update-preferences',preferences:{automatic:'false',preview:true}}));
                BilikaraHostPresentation.postMessage(JSON.stringify({id:'hint-role-test',command:'get_playback_restart_hint_seen',args:{}}));
              """.trimIndent(), null)
              view.postDelayed({
                view.evaluateJavascript("JSON.stringify(bridgeReplies)") { value ->
                  result = value
                  received.countDown()
                }
              }, 800)
            }
            assertTrue("Bridge result: $path", received.await(5, TimeUnit.SECONDS))
            val replies = JSONObject(org.json.JSONTokener(result).nextValue() as String)
            assertTrue(replies.getBoolean("sent"))
            if (path in listOf("/", "/index.html")) {
              assertEquals("entered", replies.getString("window"))
              assertTrue(replies.getBoolean("platform"))
              assertEquals("failed", replies.getString("exports"))
              // This Activity has no permission launcher. A Host page gets the
              // typed error without ever opening a real device permission dialog.
              val permission = replies.getJSONObject("wifiPermission")
              assertFalse(permission.getBoolean("ok"))
              assertEquals("permission_unavailable", permission.getString("code"))
              // Likewise without a camera permission owner: typed errors, no dialog or settings page.
              val camera = replies.getJSONObject("cameraPermission")
              assertFalse(camera.getBoolean("ok"))
              assertEquals("permission_unavailable", camera.getString("code"))
              val settings = replies.getJSONObject("appSettings")
              assertFalse(settings.getBoolean("ok"))
              assertEquals("app_settings_unavailable", settings.getString("code"))
              assertTrue(replies.getJSONObject("videoSuccess").getBoolean("ok"))
              assertFalse(replies.getJSONObject("videoFailure").getBoolean("ok"))
              assertFalse(replies.getJSONObject("videoDenied").getBoolean("ok"))
              assertEquals(2, videoIntents.size)
              assertTrue(videoIntents.all { it.action == Intent.ACTION_VIEW && it.hasCategory(Intent.CATEGORY_BROWSABLE) })
              assertTrue(replies.getBoolean("presentation"))
              assertTrue(replies.getJSONObject("preferencesRead").getBoolean("ok"))
              if (path == "/") assertTrue(replies.getJSONObject("preferencesRead").isNull("data"))
              else {
                val saved = replies.getJSONObject("preferencesRead").getJSONObject("data")
                assertFalse(saved.getBoolean("automatic"))
                assertTrue(saved.getBoolean("preview"))
              }
              assertTrue(replies.getJSONObject("preferencesSave").getBoolean("ok"))
              assertFalse(replies.getJSONObject("preferencesInvalid").getBoolean("ok"))
            } else {
              assertFalse("Window authority on $path", replies.has("window"))
              assertFalse("Platform authority on $path", replies.has("platform"))
              assertFalse("Export authority on $path", replies.has("exports"))
              assertFalse("Wi-Fi permission authority on $path", replies.has("wifiPermission"))
              assertFalse("Camera permission authority on $path", replies.has("cameraPermission"))
              assertFalse("App settings authority on $path", replies.has("appSettings"))
              assertFalse(replies.has("videoSuccess")); assertFalse(replies.has("videoFailure")); assertFalse(replies.has("videoDenied"))
              assertTrue(videoIntents.isEmpty())
              assertFalse("WebView diagnostic authority on $path", replies.has("diagnosticsDenied"))
              assertFalse("UI preference authority on $path", replies.has("presentation"))
              assertFalse("Update preference read authority on $path", replies.has("preferencesRead"))
              assertFalse("Update preference write authority on $path", replies.has("preferencesSave"))
              scenario.onActivity { assertEquals(orientation, it.requestedOrientation) }
            }
            scenario.onActivity { controls.setFullscreen(false) }
          }
        } finally {
          scenario.onActivity { activity ->
            controls.setFullscreen(false); presentation.destroy(); view.destroy()
            activity.getSharedPreferences(preferenceName, 0).edit().clear().commit()
          }
        }
      }
    } finally {
      server.close()
      worker.join(2000)
    }
  }
}
