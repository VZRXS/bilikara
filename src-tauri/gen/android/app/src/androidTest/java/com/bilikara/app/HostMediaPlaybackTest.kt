// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.ComponentName
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.SystemClock
import androidx.test.core.app.ActivityScenario
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class HostMediaPlaybackTest {
  private fun waitFor(read: () -> Boolean) {
    val deadline = SystemClock.elapsedRealtime() + 5000
    while (!read() && SystemClock.elapsedRealtime() < deadline) SystemClock.sleep(20)
    assertTrue(read())
  }
  @Test fun serviceIsPrivateAndForegroundPolicyLocksAndStopAreRealAndroidResources() {
    val context = InstrumentationRegistry.getInstrumentation().targetContext
    val info = context.packageManager.getServiceInfo(ComponentName(context, HostMediaPlaybackService::class.java), 0)
    assertFalse(info.exported)
    if (Build.VERSION.SDK_INT >= 29) assertEquals(ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK or
      ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE, info.foregroundServiceType)
    // R2 A3: multicast belongs to a bounded discovery lease, not playback.
    val wifi = context.applicationContext.getSystemService(android.content.Context.WIFI_SERVICE) as android.net.wifi.WifiManager
    val multicast = wifi.createMulticastLock("bilikara:test-discovery").apply { setReferenceCounted(false) }
    val discoveries = MulticastLeases { object : CastResourceLock {
      override val held get() = multicast.isHeld
      override fun acquire() = multicast.acquire()
      override fun release() = multicast.release()
    } }
    try {
      assertTrue(discoveries.acquire(9002)); assertTrue(multicast.isHeld)
      discoveries.release(9002); assertFalse(multicast.isHeld)
    } finally { discoveries.releaseAll() }
    HostMediaPlayback.foreground = false
    assertEquals(2, HostMediaPlayback.update(context, 2, 9001))
    ActivityScenario.launch<WindowTestActivity>(Intent(context, WindowTestActivity::class.java)).use { scenario ->
      try {
        scenario.onActivity { HostMediaPlayback.foreground = true; assertEquals(0, HostMediaPlayback.update(context, 2, 9001)) }
        waitFor { HostMediaPlayback.service?.heldLocks() == listOf(true, true) }
        val active = HostMediaPlayback.service
        assertEquals(0, HostMediaPlayback.update(context, 1, 9001))
        waitFor { active?.heldLocks() == listOf(false, false) }
        assertSame(active, HostMediaPlayback.service)
        // Existing foreground media service can resume while its Activity is backgrounded.
        HostMediaPlayback.foreground = false
        assertEquals(0, HostMediaPlayback.update(context, 2, 9001))
        waitFor { active?.heldLocks() == listOf(true, true) }
        assertEquals(0, HostMediaPlayback.update(context, 0, 9001))
        waitFor { HostMediaPlayback.service == null }
        // The reference clears at once; the locks go when Android destroys the service.
        waitFor { active?.heldLocks() == listOf(false, false) }
      } finally {
        HostMediaPlayback.foreground = false
        HostMediaPlayback.update(context, 0, 9001)
      }
    }
  }
}
