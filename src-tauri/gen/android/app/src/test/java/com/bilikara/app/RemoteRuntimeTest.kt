// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.io.File
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URL
import java.security.KeyStore
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import javax.net.ssl.*
import kotlin.concurrent.thread
import org.junit.Assert.*
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

/** A process, a listener, and real TLS responses exercise the handoff and cover
 * transports offline. Android instrumentation separately exercises Chromium. */
class RemoteRuntimeTest {
  @get:Rule val temporary = TemporaryFolder()
  private fun tool(name: String) = File(System.getProperty("java.home"), "bin/$name").path

  @Test fun launcherWaitsThroughRootExitButNeverStealsARemoteHandoff() {
    val route = HostExitRoute()
    assertEquals(HostExitRoute.Launch.NORMAL, route.launch(finishing = false, remoteHandoff = false))
    route.windowDestroyed(changingConfigurations = true)
    assertEquals(HostExitRoute.Launch.NORMAL, route.launch(false, false))
    assertEquals(HostExitRoute.Launch.WAIT_FOR_DEATH, route.launch(true, false))
    // After onDestroy there is no Activity left to answer isFinishing.
    route.windowDestroyed(changingConfigurations = false)
    assertEquals(HostExitRoute.Launch.WAIT_FOR_DEATH, route.launch(false, false))
    assertEquals(HostExitRoute.Launch.REMOTE_HANDOFF, route.launch(false, true))
    assertEquals(HostExitRoute.Launch.NORMAL, HostExitRoute().launch(false, false))
  }

  @Test(timeout = 20000) fun oldListenerRetiresBeforeSuccessorBindsTheSamePort() = retireThenBind(false)
  @Test(timeout = 20000) fun relaunchDuringExitTransitionWaitsForOldHostToRetireItself() = retireThenBind(true)

  private fun retireThenBind(reopening: Boolean) {
    val fixture = ListenerFixture::class.java
    val classpath = listOf(fixture, Unit::class.java).joinToString(File.pathSeparator) {
      File(requireNotNull(it.protectionDomain).codeSource.location.toURI()).path
    }
    fun start(port: Int) = ProcessBuilder(tool("java"), "-cp", classpath, fixture.name, port.toString())
      .redirectError(ProcessBuilder.Redirect.INHERIT).start()
    val old = start(0)
    var successor: Process? = null
    try {
      val port = old.inputStream.bufferedReader().readLine().toInt()
      val gate = HandoffGate()
      val observed = CountDownLatch(1)
      gate.request({ thread(isDaemon = true) { old.waitFor(); observed.countDown() } }, {
        assertEquals(1L, observed.count)
        assertFalse(gate.take(old.isAlive, false))
        Socket("127.0.0.1", port).use { }
        if (!reopening) old.outputStream.close()
      })
      if (reopening) {
        val route = HostExitRoute()
        route.finishRequested()
        assertEquals(HostExitRoute.Launch.WAIT_FOR_DEATH, route.launch(false, false))
        assertTrue(old.isAlive)
        assertEquals(1L, observed.count)
        old.outputStream.close() // simulate completion of the already-running Host drain
      }
      assertTrue(observed.await(5, TimeUnit.SECONDS))
      assertEquals(0, old.exitValue())
      assertTrue(gate.take(old.isAlive, false))
      val next = start(port)
      successor = next
      assertEquals(port, next.inputStream.bufferedReader().readLine().toInt())
      Socket("127.0.0.1", port).use { }
      assertFalse(gate.take(old.isAlive, false))
    } finally {
      old.destroyForcibly().waitFor()
      successor?.destroyForcibly()?.waitFor()
    }
  }

  @Test(timeout = 30000) fun tlsCoverFetchChecksEachRedirectMethodOriginAndMime() {
    val store = temporary.newFile("tls.p12")
    store.delete()
    val keytool = ProcessBuilder(tool("keytool"), "-genkeypair", "-alias", "server", "-keyalg", "RSA",
      "-keystore", store.path, "-storetype", "PKCS12", "-storepass", "fixture", "-dname", "CN=localhost",
      "-ext", "SAN=DNS:localhost", "-validity", "1", "-noprompt").redirectErrorStream(true).start()
    val diagnostic = keytool.inputStream.bufferedReader().readText()
    assertEquals(diagnostic, 0, keytool.waitFor())
    val password = "fixture".toCharArray()
    val keys = KeyStore.getInstance("PKCS12").apply { store.inputStream().use { load(it, password) } }
    val km = KeyManagerFactory.getInstance(KeyManagerFactory.getDefaultAlgorithm()).apply { init(keys, password) }
    val tm = TrustManagerFactory.getInstance(TrustManagerFactory.getDefaultAlgorithm()).apply { init(keys) }
    val tls = SSLContext.getInstance("TLS").apply { init(km.keyManagers, tm.trustManagers, null) }
    val server = tls.serverSocketFactory.createServerSocket(0, 4, InetAddress.getByName("localhost"))
    val requests = AtomicInteger()
    val worker = thread(isDaemon = true) {
      try {
        while (!server.isClosed) server.accept().use { socket ->
          socket.soTimeout = 4000
          val input = socket.getInputStream().bufferedReader()
          val path = input.readLine().split(' ')[1]
          while (!input.readLine().isNullOrEmpty()) { }
          requests.incrementAndGet()
          val head = when (path) {
            "/redirect", "/escape" -> {
              val to = if (path == "/redirect") "https://i.ytimg.com/image" else "http://10.1.2.3:8080/private"
              "302 Found\r\nLocation: $to\r\nContent-Length: 0"
            }
            else -> {
              val type = if (path == "/image") "image/png" else "text/html"
              "200 OK\r\nContent-Type: $type\r\nContent-Length: 3"
            }
          }
          socket.getOutputStream().apply {
            write("HTTP/1.1 $head\r\nConnection: close\r\n\r\n".toByteArray())
            if (head.startsWith("200")) write(byteArrayOf(1, 2, 3))
          }
        }
      } catch (e: java.net.SocketException) { if (!server.isClosed) throw e }
    }
    try {
      fun fetch(url: String, method: String = "GET", main: Boolean = false, accept: String = "image/webp,*/*") =
        RemoteCover.fetch(url, method, main, accept) { uri ->
          (URL("https://localhost:${server.localPort}${uri.rawPath}").openConnection() as HttpsURLConnection)
            .apply { sslSocketFactory = tls.socketFactory }
        }
      val origin = "https://i0.hdslb.com"
      assertArrayEquals(byteArrayOf(1, 2, 3), fetch("$origin/redirect")?.bytes)
      assertNull(fetch("$origin/html"))
      assertNull(fetch("$origin/escape"))
      assertEquals(4, requests.get())
      for (url in listOf("http://i0.hdslb.com/image", "https://i0.hdslb.com:81/image",
          "https://i.ytimg.com.evil/image", "https://user@i.ytimg.com/image")) assertNull(fetch(url))
      assertNull(fetch("$origin/image", method = "POST"))
      assertNull(fetch("$origin/image", main = true))
      assertNull(fetch("$origin/image", accept = "text/html"))
      assertEquals(4, requests.get())
    } finally { server.close(); worker.join(2000) }
  }
}

object ListenerFixture {
  @JvmStatic fun main(args: Array<String>) {
    ServerSocket(args.single().toInt(), 1, InetAddress.getByName("127.0.0.1")).use {
      println(it.localPort)
      it.accept().close()
      System.`in`.read()
    }
  }
}
