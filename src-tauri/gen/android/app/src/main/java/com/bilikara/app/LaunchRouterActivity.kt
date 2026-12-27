// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Activity
import android.app.ActivityManager
import android.content.Context
import android.content.Intent
import android.os.Bundle
import java.lang.ref.WeakReference

internal class HostExitRoute {
  enum class Launch { NORMAL, WAIT_FOR_DEATH, REMOTE_HANDOFF }
  private var retiring = false

  fun finishRequested() { retiring = true }

  fun windowDestroyed(changingConfigurations: Boolean) {
    if (!changingConfigurations) finishRequested()
  }

  fun launch(finishing: Boolean, remoteHandoff: Boolean) = when {
    remoteHandoff -> Launch.REMOTE_HANDOFF
    retiring || finishing -> Launch.WAIT_FOR_DEATH
    else -> Launch.NORMAL
  }
}

/** Main thread, default process only. A fresh process never inherits a closing marker. */
internal object HostRelaunch {
  private val route = HostExitRoute()
  private var host: WeakReference<MainActivity>? = null
  fun attached(activity: MainActivity) { host = WeakReference(activity) }
  fun finishing(activity: MainActivity) {
    if (host?.get() === activity) route.finishRequested()
  }
  fun destroyed(activity: MainActivity) {
    if (host?.get() === activity) {
      route.windowDestroyed(activity.isChangingConfigurations)
      host = null
    }
  }

  fun defer(activity: Activity): Boolean {
    val finishing = host?.get()?.isFinishing == true
    return when (route.launch(finishing, RemoteModeRestart.awaitingStop)) {
      HostExitRoute.Launch.NORMAL -> false
      HostExitRoute.Launch.REMOTE_HANDOFF -> true
      HostExitRoute.Launch.WAIT_FOR_DEATH -> {
        RemoteModeRestart.reopenHostAfterDeath(activity)
        true
      }
    }
  }
}

internal object ModeRoute {
  const val PENDING = -1
  fun restore(hasTarget: Boolean, recordedTask: Int, remainingTasks: Set<Int>) =
    hasTarget && (recordedTask == PENDING || recordedTask in remainingTasks)

  fun preferences(context: Context) = context.getSharedPreferences("remote-mode", Context.MODE_PRIVATE)

  fun openHost(activity: Activity, rescan: Boolean = false) {
    check(preferences(activity).edit().remove("target").remove("task")
      .putString("returnId", java.util.UUID.randomUUID().toString()).putBoolean("rescan", rescan).commit())
    activity.startActivity(Intent(activity, NativeHostActivity::class.java)
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
    activity.finish()
  }
}

/** The launcher's transient task has its own affinity. Android retains the actual
 * Remote task across process death and removes it when swiped from Recents. */
class LaunchRouterActivity : Activity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    if (HostRelaunch.defer(this)) { finish(); return }
    val prefs = ModeRoute.preferences(this)
    val recorded = prefs.getInt("task", ModeRoute.PENDING)
    val tasks = getSystemService(ActivityManager::class.java).appTasks.map { it.taskInfo }
    @Suppress("DEPRECATION")
    val remoteTasks = tasks.filter { it.baseIntent.component?.className == RemoteModeActivity::class.java.name }
      .map { if (android.os.Build.VERSION.SDK_INT >= 29) it.taskId else it.persistentId }.toSet()
    // RemoteModeActivity validates/decrypts before loading. A lost key in a
    // retained task must still take the deliberate return-to-Host path.
    if (ModeRoute.restore(prefs.contains("target"), recorded, remoteTasks)) {
      startActivity(Intent(this, RemoteModeActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    } else {
      prefs.edit().remove("target").remove("task").apply()
      startActivity(Intent(this, NativeHostActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }
    finish()
  }
}
