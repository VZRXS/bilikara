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

@RunWith(AndroidJUnit4::class)
class HostPlatformExitBridgeTest {
  /** A counting stand-in for the system exit history. */
  private class History : ProcessExitReport.History {
    @Volatile var queries = 0
    override fun recent(packageName: String, max: Int): List<ProcessExitReport.Exit> {
      queries += 1
      return listOf(ProcessExitReport.Exit(packageName, 3, 0, 400, System.currentTimeMillis() - 60_000))
    }
  }

  /** The real registered Host bridge: the light environment never queries the
   * exit history; only previous-exit does, and its report reaches the page. */
  @Test fun environmentStaysLightAndPreviousExitAnswersThroughTheBridge() {
    val server = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
    val origin = "http://127.0.0.1:${server.localPort}"
    val worker = thread(isDaemon = true) {
      while (!server.isClosed) {
        try {
          server.accept().use { socket ->
            socket.soTimeout = 5000
            val reader = socket.getInputStream().bufferedReader()
            while (!reader.readLine().isNullOrEmpty()) { }
            val body = "<!doctype html><title>Exit bridge fixture</title>".toByteArray()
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
    val preferenceName = "bilikara-update-exit-fixture-${System.nanoTime()}"
    val history = History()
    try {
      val context = InstrumentationRegistry.getInstrumentation().targetContext
      ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
        lateinit var view: WebView
        lateinit var platform: HostPlatform
        scenario.onActivity { activity ->
          view = WebView(activity)
          view.settings.javaScriptEnabled = true
          activity.setContentView(view)
          platform = HostPlatform(activity, preferenceName, exitHistory = history)
          assertTrue(platform.install(view, origin))
        }
        try {
          val loaded = CountDownLatch(1)
          scenario.onActivity {
            view.webViewClient = object : WebViewClient() {
              override fun onPageFinished(view: WebView, url: String) { loaded.countDown() }
            }
            view.loadUrl("$origin/")
          }
          assertTrue(loaded.await(10, TimeUnit.SECONDS))
          fun replies(id: String): JSONObject? {
            val done = CountDownLatch(1)
            var value = "null"
            scenario.onActivity {
              view.evaluateJavascript("JSON.stringify((window.exitReplies || {})['$id'] || null)") { value = it; done.countDown() }
            }
            assertTrue(done.await(5, TimeUnit.SECONDS))
            val decoded = JSONTokener(value).nextValue()
            return if (decoded is String && decoded != "null") JSONObject(decoded) else null
          }
          fun waitFor(id: String): JSONObject {
            repeat(25) {
              replies(id)?.let { return it }
              Thread.sleep(200)
            }
            fail("No bridge reply for $id")
            throw AssertionError()
          }
          scenario.onActivity {
            view.evaluateJavascript("""
              window.exitReplies = {};
              BilikaraHostPlatform.onmessage = e => { const reply = JSON.parse(e.data); exitReplies[reply.id] = reply; };
              BilikaraHostPlatform.postMessage(JSON.stringify({id:'environment', action:'environment'}));
            """.trimIndent(), null)
          }
          val environment = waitFor("environment")
          assertTrue(environment.getBoolean("ok"))
          assertFalse(environment.getJSONObject("data").has("previous_exit"))
          assertEquals("The capability environment must not query the exit history", 0, history.queries)
          scenario.onActivity {
            view.evaluateJavascript("BilikaraHostPlatform.postMessage(JSON.stringify({id:'exit', action:'previous-exit'}));", null)
          }
          val exit = waitFor("exit")
          assertTrue(exit.toString(), exit.getBoolean("ok"))
          val data = exit.getJSONObject("data")
          if (android.os.Build.VERSION.SDK_INT >= 30) {
            assertEquals("low_memory", data.getString("reason"))
            assertEquals("cached", data.getString("importance"))
            assertEquals(1, history.queries)
          } else {
            assertEquals("api_unavailable", data.getString("reason"))
            assertEquals(0, history.queries)
          }
        } finally {
          scenario.onActivity { activity ->
            platform.close(); view.destroy()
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
