// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.Intent
import android.webkit.WebChromeClient
import android.webkit.WebView
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.ServerSocket
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

@RunWith(AndroidJUnit4::class)
class RemoteNetworkPolicyTest {
  @Test fun oldRoomBecomesInteractiveAfterWebViewFinishesLoading() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    val origin = "https://rtc.kevinx96.icu/remote"
    // Exercise both signals from old hosted pages with an actual WebView.
    for (insert in listOf("document.body.appendChild(document.createElement('input')).id='internet-join-password'",
        "document.documentElement.dataset.remoteTransport='internet'")) {
      ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
        val ready = CountDownLatch(1)
        lateinit var view: WebView
        lateinit var deadline: RemoteLoadDeadline
        scenario.onActivity { activity ->
          view = WebView(activity)
          activity.setContentView(view)
          deadline = RemoteLoadDeadline({ task, ms -> view.postDelayed(task, ms) }, { view.removeCallbacks(it) })
          view.settings.javaScriptEnabled = true
          view.webViewClient = object : android.webkit.WebViewClient() {
            override fun onPageFinished(v: WebView, url: String) {
              deadline.start {}
              watchPublicRoom(v, deadline, { v.url == origin }) { ready.countDown() }
              v.evaluateJavascript("setTimeout(function(){ $insert }, 60)", null)
            }
          }
          view.loadDataWithBaseURL(origin, "<html><body></body></html>", "text/html", "UTF-8", origin)
        }
        try { assertTrue("late room UI was never detected", ready.await(6, TimeUnit.SECONDS)) }
        finally { scenario.onActivity { activity ->
          deadline.cancel()
          activity.setContentView(android.view.View(activity))
          view.destroy()
        } }
      }
    }
  }

  @Test fun publicPolicyAllowsADataChannelWithoutMediaCaptureOrExternalIceServers() {
    val entry = "https://rtc.kevinx96.icu/remote.html#room=" + "R".repeat(27) + "&join=" + "J".repeat(43) +
      "&expires=" + (System.currentTimeMillis() + 60000)
    val target = RemoteTarget.onDevice(entry)!!
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    val received = CountDownLatch(1)
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      lateinit var view: WebView
      scenario.onActivity { activity ->
        view = WebView(activity)
        activity.setContentView(view)
        view.settings.javaScriptEnabled = true
        view.settings.mixedContentMode = android.webkit.WebSettings.MIXED_CONTENT_NEVER_ALLOW
        view.webChromeClient = object : WebChromeClient() {
          override fun onReceivedTitle(v: WebView, title: String?) { if (title == "delivered") received.countDown() }
        }
        assertTrue(ModeNetworkPolicy.install(target) { activity.runOnUiThread {
          view.loadDataWithBaseURL(target.entry, """<script>
            const a=new RTCPeerConnection({iceServers:[]}), b=new RTCPeerConnection({iceServers:[]});
            async function description(p, s) {
              await p.setLocalDescription(s);
              if(p.iceGatheringState!=='complete') await new Promise(r=>p.onicegatheringstatechange=()=>{
                if(p.iceGatheringState==='complete')r()
              });
              return p.localDescription;
            }
            b.ondatachannel=e=>{e.channel.onmessage=m=>document.title=m.data};
            const dc=a.createDataChannel('bilikara-control'); dc.onopen=()=>dc.send('delivered');
            (async()=>{await b.setRemoteDescription(await description(a,await a.createOffer()));
              await a.setRemoteDescription(await description(b,await b.createAnswer()))})();
          </script>""","text/html","UTF-8",null)
        } })
      }
      try { assertTrue(received.await(25,TimeUnit.SECONDS)) }
      finally {
        val restored = CountDownLatch(1)
        scenario.onActivity { activity ->
          activity.setContentView(android.view.View(activity)); view.destroy()
          ModeNetworkPolicy.install(null) { restored.countDown() }
        }
        assertTrue(restored.await(5, TimeUnit.SECONDS))
      }
    }
  }

  @Test fun persistedPublicRouteRequiresAnIntactEncryptedInvitation() {
    val entry = "https://rtc.kevinx96.icu/remote.html#room=" + "R".repeat(27) + "&join=" + "J".repeat(43) +
      "&expires=" + (System.currentTimeMillis() + 60000)
    val target = RemoteTarget.onDevice(entry)!!
    val stored = RemoteTargetStorage.encode(target)
    assertFalse(stored.contains("J".repeat(43)))
    assertNotEquals(stored, RemoteTargetStorage.encode(target))
    assertNull(RemoteTargetStorage.read(entry))
    assertNull(RemoteTargetStorage.read(stored.dropLast(8)))
    assertEquals(entry.replace("/remote.html#", "/remote#"), RemoteTargetStorage.read(stored)?.entry)
  }

  @Test fun legacyExplicitLaunchRoutesAndRotationIsHandledByTheRemoteActivity() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    val manager = context.packageManager
    fun info(name: String) = manager.getActivityInfo(android.content.ComponentName(context, "com.bilikara.app.$name"), 0)
    assertEquals(LaunchRouterActivity::class.java.name, info("MainActivity").targetActivity)
    assertTrue(info("MainActivity").exported)
    assertFalse(info("NativeHostActivity").exported)
    val remote = info("RemoteModeActivity")
    assertFalse(remote.exported)
    val rotation = android.content.pm.ActivityInfo.CONFIG_ORIENTATION or android.content.pm.ActivityInfo.CONFIG_SCREEN_SIZE
    assertEquals(rotation, remote.configChanges and rotation)
    assertEquals(android.content.pm.ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED, remote.screenOrientation)
  }

  @Test fun chromiumRejectsCrossPortRedirectBeforeSendingTheSecondRequest() {
    // Use a real LAN interface for this transport fixture. Production admission
    // separately rejects every address on the device, including this one.
    val ip = Collections.list(NetworkInterface.getNetworkInterfaces())
      .flatMap { Collections.list(it.inetAddresses) }.filterIsInstance<Inet4Address>()
      .first { it.isSiteLocalAddress }.hostAddress!!
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    ServerSocket(0).use { allowed -> ServerSocket(0).use { forbidden ->
      val target = RemoteTarget.parse("http://$ip:${allowed.localPort}/remote", emptySet())!!
      val redirected = AtomicInteger()
      val hello = CountDownLatch(1)
      val exits = AtomicInteger()
      val server = thread(isDaemon = true) {
        try {
          while (!allowed.isClosed) allowed.accept().use serve@{ socket ->
            socket.soTimeout = 5000
            val input = socket.getInputStream().bufferedReader()
            val first = input.readLine() ?: return@serve
            while (!input.readLine().isNullOrEmpty()) { }
            val response = if (first.startsWith("GET /bounce ")) {
              redirected.incrementAndGet()
              "HTTP/1.1 302 Found\r\nLocation: http://$ip:${forbidden.localPort}/leak\r\nContent-Length: 0\r\n"
            } else {
              val body = """<iframe srcdoc="<script>BilikaraRemoteMode.postMessage(JSON.stringify({action:'exit-remote-mode'}))</script>"></iframe>
                <script>onload=()=>{
                  if (typeof BilikaraHostPlatform !== 'undefined') return;
                  BilikaraRemoteMode.postMessage(JSON.stringify({action:'hello'}));
                  fetch('/bounce').then(()=>document.title='unexpected',()=>document.title='blocked');
                }</script>"""
              "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: ${body.length}\r\n\r\n$body"
            }
            socket.getOutputStream().write((response + "\r\n").toByteArray())
          }
        } catch (e: java.net.SocketException) { if (!allowed.isClosed) throw e }
      }
      try {
        ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
          val done = CountDownLatch(1)
          val hostBlocked = CountDownLatch(1)
          lateinit var view: WebView
          scenario.onActivity { activity ->
            view = WebView(activity)
            activity.setContentView(view)
            view.settings.javaScriptEnabled = true
            installRemoteBridge(view, target) { if (it == "hello") hello.countDown() else exits.incrementAndGet() }
            view.webChromeClient = object : WebChromeClient() {
              override fun onReceivedTitle(v: WebView, title: String?) {
                if (title == "blocked") done.countDown()
                if (title == "host-blocked") hostBlocked.countDown()
              }
            }
            assertTrue(ModeNetworkPolicy.install(target) { activity.runOnUiThread { view.loadUrl(target.entry) } })
          }
          try {
            assertTrue(done.await(10, TimeUnit.SECONDS))
            assertTrue(hello.await(2, TimeUnit.SECONDS))
            assertEquals(0, exits.get())
            assertEquals(1, redirected.get())
            forbidden.soTimeout = 500
            assertThrows(java.net.SocketTimeoutException::class.java) { forbidden.accept().use { } }
            scenario.onActivity { activity ->
              assertTrue(ModeNetworkPolicy.install(null) { activity.runOnUiThread {
                // Same-origin fetch from an in-memory document. A CORS error
                // alone cannot satisfy the socket assertion below.
                val html = """<script>
                  if (typeof BilikaraRemoteMode === 'undefined' && typeof BilikaraHostPlatform === 'undefined')
                    fetch('/outside').catch(()=>document.title='host-blocked');
                  </script>"""
                view.loadDataWithBaseURL("http://$ip:${forbidden.localPort}/", html, "text/html", "UTF-8", null)
              } })
            }
            assertTrue(hostBlocked.await(10, TimeUnit.SECONDS))
            assertThrows(java.net.SocketTimeoutException::class.java) { forbidden.accept().use { } }
          } finally {
            val restored = CountDownLatch(1)
            scenario.onActivity { activity ->
              activity.setContentView(android.view.View(activity))
              view.destroy()
              ModeNetworkPolicy.install(null) { restored.countDown() }
            }
            assertTrue(restored.await(5, TimeUnit.SECONDS))
          }
        }
      } finally {
        allowed.close()
        server.join(2000)
      }
    } }
  }
}
