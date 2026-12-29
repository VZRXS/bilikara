// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Service
import android.content.Context
import android.content.Intent
import android.os.Handler
import android.os.IBinder
import android.os.Looper

/**
 * Gives the Host the moment it needs to end when its task is swiped away. Android would
 * otherwise kill the process at once, and the songs it had loaded would stay on the phone
 * until the next start. It has no work of its own: the destroyed activity ends the Host as
 * Back does, and that exits the process. A best effort only: Android stops the service of an
 * App that has been in the background for a while, and some vendors end every process.
 */
class HostEndingService : Service() {
  companion object {
    // Longer than the drain limit of android_exit.rs, which ends the process by itself.
    private const val LONGEST_MS = 10_000L

    fun watch(context: Context) {
      try {
        context.startService(Intent(context, HostEndingService::class.java))
      } catch (_: IllegalStateException) {
        // The activity lost the foreground meanwhile; the next start cleans up.
      }
    }
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int) = START_NOT_STICKY

  override fun onTaskRemoved(rootIntent: Intent?) {
    Handler(Looper.getMainLooper()).postDelayed({ stopSelf() }, LONGEST_MS)
  }

  override fun onBind(intent: Intent?): IBinder? = null
}
