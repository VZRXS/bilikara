// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.Intent
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONObject
import org.json.JSONTokener
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.net.InetAddress
import java.net.ServerSocket
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

/**
 * The real Host bridge reports the system camera state. Only states that need no
 * dialog are driven: the permission is granted and the camera app-op uid mode (the
 * one the system checks first) is switched off, then restored to its original mode.
 * The grant itself cannot be revoked in this process (revoking ends it); the
 * connected test run uninstalls the App afterwards, which resets it.
 */
@RunWith(AndroidJUnit4::class)
class HostCameraPermissionTest {
  private fun shell(command: String): String =
    InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(command).use { output ->
      android.os.ParcelFileDescriptor.AutoCloseInputStream(output).use { String(it.readBytes()) }
    }

  @Test fun hostBridgeReportsTheGrantedPermissionAndTheSeparateCameraSwitch() {
    val server = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
    val origin = "http://127.0.0.1:${server.localPort}"
    val worker = thread(isDaemon = true) {
      while (!server.isClosed) {
        try {
          server.accept().use { socket ->
            socket.soTimeout = 5000
            val reader = socket.getInputStream().bufferedReader()
            while (!reader.readLine().isNullOrEmpty()) { }
            val body = "<!doctype html><title>Camera permission fixture</title>".toByteArray()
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
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    val pkg = context.packageName
    // "Uid mode: CAMERA: ignore" and the like; restored exactly afterwards.
    val originalMode = Regex("""CAMERA: (\w+)""").find(shell("appops get --uid $pkg CAMERA"))?.groupValues?.get(1) ?: "default"
    try {
      shell("pm grant $pkg android.permission.CAMERA")
      ActivityScenario.launch<CameraPermissionTestActivity>(Intent(context, CameraPermissionTestActivity::class.java)).use { scenario ->
        lateinit var view: WebView
        val loaded = CountDownLatch(1)
        scenario.onActivity { activity ->
          view = WebView(activity)
          view.settings.javaScriptEnabled = true
          activity.setContentView(view)
          assertTrue(HostPlatform(activity, "bilikara-camera-fixture-${System.nanoTime()}", cameraPermission = activity.camera)
            .install(view, origin))
          view.webViewClient = object : WebViewClient() {
            override fun onPageFinished(view: WebView, url: String) { loaded.countDown() }
          }
          view.loadUrl("$origin/")
        }
        assertTrue(loaded.await(10, TimeUnit.SECONDS))
        fun ask(): JSONObject {
          val received = CountDownLatch(1)
          var raw = ""
          scenario.onActivity {
            view.evaluateJavascript("""
              window.cameraReply = null;
              BilikaraHostPlatform.onmessage = e => { window.cameraReply = e.data; };
              BilikaraHostPlatform.postMessage(JSON.stringify({id:'camera',action:'camera-permission'}));
            """.trimIndent(), null)
            view.postDelayed({ view.evaluateJavascript("window.cameraReply") { raw = it; received.countDown() } }, 800)
          }
          assertTrue(received.await(5, TimeUnit.SECONDS))
          return JSONObject(JSONTokener(raw).nextValue() as String)
        }
        var reply = ask()
        assertTrue(reply.toString(), reply.getBoolean("ok"))
        assertEquals("granted", reply.getJSONObject("data").getString("state"))
        // The separate system camera switch (Flyme's camera toggle) blocks the
        // camera even with the runtime permission granted.
        shell("appops set --uid $pkg CAMERA ignore")
        reply = ask()
        assertTrue(reply.toString(), reply.getBoolean("ok"))
        assertEquals("blocked", reply.getJSONObject("data").getString("state"))
        shell("appops set --uid $pkg CAMERA allow")
        reply = ask()
        assertEquals("granted", reply.getJSONObject("data").getString("state"))
        scenario.onActivity { view.destroy() }
      }
    } finally {
      shell("appops set --uid $pkg CAMERA $originalMode")
      server.close()
      worker.join(2000)
    }
  }
}
