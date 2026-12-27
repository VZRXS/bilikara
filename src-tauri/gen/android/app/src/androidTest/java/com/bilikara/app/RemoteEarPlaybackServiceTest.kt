// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Notification
import android.app.NotificationManager
import android.content.ComponentName
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.session.MediaController
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.os.SystemClock
import androidx.lifecycle.Lifecycle
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@RunWith(AndroidJUnit4::class)
class RemoteEarPlaybackServiceTest {
  private fun await(condition: () -> Boolean) {
    val deadline = SystemClock.elapsedRealtime() + 5000
    while (!condition() && SystemClock.elapsedRealtime() < deadline) SystemClock.sleep(30)
    assertTrue(condition())
  }

  private fun shell(command: String): String =
    InstrumentationRegistry.getInstrumentation().uiAutomation.executeShellCommand(command).use { output ->
      java.io.FileInputStream(output.fileDescriptor).use { String(it.readBytes()) }
    }

  // The package mode of START_FOREGROUND ("default" when none is set).
  private fun foregroundMode(pkg: String) = Regex("(?m)^START_FOREGROUND: ([a-z_]+)")
    .find(shell("cmd appops get $pkg START_FOREGROUND"))?.groupValues?.get(1) ?: "default"

  @Test fun refusedKeepAliveLeavesForegroundListeningOn() {
    val test = InstrumentationRegistry.getInstrumentation()
    val context = test.targetContext
    val messages = mutableListOf<String>()
    val page = RemoteEarPlayback({ RemoteEarPlaybackService.update(context, it) }, { messages.add(it) })
    // The system refuses this App's foreground services, as some OEM power
    // policies do: startForeground throws and the keep-alive cannot start.
    val previous = foregroundMode(context.packageName)
    shell("cmd appops set ${context.packageName} START_FOREGROUND deny")
    try {
      assertEquals("deny", foregroundMode(context.packageName))
      ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
        try {
          scenario.onActivity { page.observe("playing", true) }
          var released = false
          val deadline = SystemClock.elapsedRealtime() + 5000
          while (!released && SystemClock.elapsedRealtime() < deadline) {
            test.runOnMainSync { released = page.ticket == null }
            if (!released) SystemClock.sleep(30)
          }
          assertTrue("the refused keep-alive lease is released", released)
          SystemClock.sleep(300)
          test.runOnMainSync { assertEquals(emptyList<String>(), messages) }
        } finally {
          test.runOnMainSync { page.observe("off", false) }
        }
      }
    } finally {
      shell("cmd appops set ${context.packageName} START_FOREGROUND $previous")
    }
  }

  @Test fun notificationStopsOnlyLocalPlaybackAndRemovesItsMediaSession() {
    val test = InstrumentationRegistry.getInstrumentation()
    val context = test.targetContext
    val info = context.packageManager.getServiceInfo(ComponentName(context, RemoteEarPlaybackService::class.java), 0)
    assertFalse(info.exported)
    if (Build.VERSION.SDK_INT >= 29) assertEquals(ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK, info.foregroundServiceType)
    val manager = context.getSystemService(NotificationManager::class.java)
    fun note() = manager.activeNotifications.firstOrNull {
      it.notification.extras.getString(Notification.EXTRA_TITLE) == context.getString(R.string.ear_playback)
    }?.notification
    val stopped = CountDownLatch(1)
    lateinit var page: RemoteEarPlayback
    page = RemoteEarPlayback({ RemoteEarPlaybackService.update(context, it) }, { action ->
      when (action) {
        "pause" -> page.observe("paused", false)
        "play" -> page.observe("playing", false)
        "stop" -> stopped.countDown()
      }
    })
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      try {
        scenario.onActivity { page.observe("playing", true) }
        await { note() != null }
        @Suppress("DEPRECATION")
        val token = note()!!.extras.getParcelable<MediaSession.Token>(Notification.EXTRA_MEDIA_SESSION)!!
        val controller = MediaController(context, token)
        await { controller.playbackState?.state == PlaybackState.STATE_PLAYING }
        scenario.moveToState(Lifecycle.State.CREATED)
        test.runOnMainSync { page.observe("waiting", false) }
        await { controller.playbackState?.state == PlaybackState.STATE_BUFFERING }
        test.runOnMainSync { page.observe("playing", false) }
        await { controller.playbackState?.state == PlaybackState.STATE_PLAYING }
        controller.transportControls.pause()
        await { controller.playbackState?.state == PlaybackState.STATE_PAUSED }
        controller.transportControls.play()
        await { controller.playbackState?.state == PlaybackState.STATE_PLAYING }
        note()!!.actions.single().actionIntent.send()
        assertTrue(stopped.await(5, TimeUnit.SECONDS))
        await { note() == null }
      } finally {
        test.runOnMainSync { page.observe("off", false) }
      }
    }
  }
}
