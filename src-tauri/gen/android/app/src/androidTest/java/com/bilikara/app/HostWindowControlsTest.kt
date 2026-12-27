// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.pm.ActivityInfo
import android.content.Context
import android.content.Intent
import android.webkit.ValueCallback
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.OnBackPressedCallback
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(AndroidJUnit4::class)
class HostWindowControlsTest {
  @Test fun unresponsiveRendererTimesOutAndLateReplyCannotConsumeTheNextBack() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      val origin = "http://127.0.0.1:8765"
      val replies = mutableListOf<ValueCallback<String>>()
      val timeout = CountDownLatch(1)
      var navigations = 0
      lateinit var view: WebView
      scenario.onActivity { activity ->
        activity.onBackPressedDispatcher.addCallback(activity, object : OnBackPressedCallback(true) {
          override fun handleOnBackPressed() { navigations++; timeout.countDown() }
        })
        // Hold only the renderer replies. Exercise the real dispatcher and main-looper timer.
        view = object : WebView(activity) {
          override fun getUrl() = "$origin/"
          override fun evaluateJavascript(script: String, callback: ValueCallback<String>?) {
            replies.add(requireNotNull(callback))
          }
        }
        assertTrue(HostWindowControls(activity).install(view, origin))
        activity.onBackPressedDispatcher.onBackPressed()
      }
      try {
        assertTrue(timeout.await(5, TimeUnit.SECONDS))
        scenario.onActivity { activity ->
          activity.onBackPressedDispatcher.onBackPressed()
          assertEquals(2, replies.size)
          replies.first().onReceiveValue("false")
          assertEquals(1, navigations)
          replies.last().onReceiveValue("null")
          assertEquals(2, navigations)
        }
      } finally { scenario.onActivity { view.destroy() } }
    }
  }

  @Test fun backAsksTheHostPageBeforeForwardingToNavigation() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      lateinit var view: WebView
      val ready = CountDownLatch(1)
      val navigated = CountDownLatch(1)
      scenario.onActivity { activity ->
        val dispatcher = activity.onBackPressedDispatcher
        dispatcher.addCallback(activity, object : OnBackPressedCallback(true) {
          override fun handleOnBackPressed() { navigated.countDown() }
        })
        view = WebView(activity)
        view.settings.javaScriptEnabled = true
        view.webViewClient = object : WebViewClient() {
          override fun onPageFinished(view: WebView, url: String) { ready.countDown() }
        }
        val origin = "http://127.0.0.1:8765"
        assertTrue(HostWindowControls(activity).install(view, origin))
        view.loadDataWithBaseURL("$origin/", "<script>let calls=0; window.bilikaraHostBack=()=>++calls===1;</script>", "text/html", "UTF-8", "$origin/")
      }
      try {
        assertTrue(ready.await(10, TimeUnit.SECONDS))
        val replied = CountDownLatch(1)
        var calls = ""
        scenario.onActivity { activity ->
          activity.onBackPressedDispatcher.onBackPressed()
          activity.onBackPressedDispatcher.onBackPressed() // Still awaiting the first reply.
          view.evaluateJavascript("calls") { calls = it; replied.countDown() }
        }
        assertTrue(replied.await(10, TimeUnit.SECONDS))
        assertEquals("1", calls)
        assertEquals(1L, navigated.count)
        scenario.onActivity { activity -> activity.onBackPressedDispatcher.onBackPressed() }
        assertTrue(navigated.await(10, TimeUnit.SECONDS))
      } finally { scenario.onActivity { view.destroy() } }
    }
  }

  @Test fun ordinaryStartupIgnoresLegacyDirectionAndFullscreenReturnsToSystem() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      scenario.onActivity { activity ->
        val storage = activity.getSharedPreferences("host-window", Context.MODE_PRIVATE)
        val saved = storage.getString("orientation", null)
        val view = WebView(activity)
        try {
          // This Activity is isolated from the Host/bootstrap and real user data.
          storage.edit().putString("orientation", "portrait").commit()
          activity.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
          val controls = HostWindowControls(activity)
          assertEquals(true, controls.install(view, "http://127.0.0.1:8765"))
          assertEquals(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED, activity.requestedOrientation)
          controls.setFullscreen(true)
          assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE, activity.requestedOrientation)
          controls.setFullscreen(false)
          assertEquals(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED, activity.requestedOrientation)
          assertEquals("portrait", storage.getString("orientation", null))
        } finally {
          storage.edit().putString("orientation", saved).commit()
          view.destroy()
        }
      }
    }
  }

  @Test fun phoneOrientationRestoresAfterFullscreenAndAllowsTabletHandoff() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      scenario.onActivity { activity ->
        val controls = HostWindowControls(activity)
        controls.setLayoutDirection("portrait")
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT, activity.requestedOrientation)
        controls.setFullscreen(true)
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE, activity.requestedOrientation)
        controls.setFullscreen(false)
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT, activity.requestedOrientation)
        controls.setFullscreen(true)
        controls.setLayoutDirection("system")
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE, activity.requestedOrientation)
        controls.setFullscreen(false)
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED, activity.requestedOrientation)
      }
    }
  }

  @Test fun fullscreenRestoresOriginalOrientationAndRejectsForeignOrigins() {
    // Exercise the Android window adapter without launching the Rust/WebView
    // bootstrap concurrently with instrumented Activity lifecycle changes.
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      scenario.onActivity { activity ->
        val controls = HostWindowControls(activity)
        val view = WebView(activity)
        for (origin in listOf("https://example.com", "http://192.168.1.2:8000", "http://127.0.0.1")) {
          assertFalse(controls.install(view, origin))
        }
        val original = activity.requestedOrientation
        controls.setFullscreen(true)
        assertEquals(ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE, activity.requestedOrientation)
        controls.setFullscreen(true)
        controls.setFullscreen(false)
        assertEquals(original, activity.requestedOrientation)
        controls.setFullscreen(false)
        assertEquals(original, activity.requestedOrientation)
        view.destroy()
      }
    }
  }
}
