// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.os.Binder
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.RemoteException

internal class HandoffGate {
  private var launched = false
  private var stopAccepted = false

  fun acknowledgeStop() { stopAccepted = true }
  fun timedOut(hostAlive: Boolean) = hostAlive && !stopAccepted

  // The old process can die between observing it and sending STOP. Arm the
  // death observer first; both the observer and the timeout use the same gate.
  fun request(observeDeath: () -> Unit, afterObservation: () -> Unit) {
    observeDeath()
    afterObservation()
  }
  fun take(hostAlive: Boolean, closing: Boolean): Boolean {
    if (launched || hostAlive || closing) return false
    launched = true
    return true
  }
}

/** A foreground trampoline in :restart. Only the old Host terminates itself,
 * after its native listener and workers have drained. */
class RemoteModeRestart : Activity() {
  private val gate = HandoffGate()
  private val handler = Handler(Looper.getMainLooper())
  private var peer: IBinder? = null
  private val death = IBinder.DeathRecipient { runOnUiThread { launchAfterDeath() } }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    // While the Host drains, this window shows the App theme colour the Remote
    // page will use. It arrives with the Intent: this :restart process may hold
    // a stale cached copy of the default process's preferences.
    window.setBackgroundDrawable(android.graphics.drawable.ColorDrawable(
      RemoteBuiltin.background(RemoteBuiltin.theme(intent.getStringExtra("theme")))))
    peer = intent.extras?.getBinder("host")
    val binder = peer
    if (binder == null) { finish(); return }
    try {
      gate.request({ binder.linkToDeath(death, 0) }, {
        // Host is already finishing. Do not send Remote's STOP or alter mode preferences.
        if (intent.action == REOPEN_HOST) launchAfterDeath() else requestRemoteStop(binder)
      })
    } catch (_: RemoteException) {
      if (!binder.isBinderAlive) launchAfterDeath() else finish()
    }
  }

  private fun requestRemoteStop(binder: IBinder) {
    val receipt = Messenger(Handler(Looper.getMainLooper()) { message ->
      if (message.what == STOP_ACCEPTED) gate.acknowledgeStop()
      true
    })
    Messenger(binder).send(Message.obtain(null, STOP).apply { replyTo = receipt })
    handler.postDelayed({
      if (gate.timedOut(binder.isBinderAlive)) finishAndRemoveTask() else launchAfterDeath()
    }, HANDOFF_TIMEOUT)
  }

  private fun launchAfterDeath() {
    if (!gate.take(peer?.isBinderAlive != false, isFinishing || isDestroyed)) return
    val next = if (intent.action == REOPEN_HOST) NativeHostActivity::class.java else RemoteModeActivity::class.java
    // Cross-fade between the two windows; the system scales or removes the
    // animation when the user reduces motion.
    startActivity(Intent(this, next)
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK),
      android.app.ActivityOptions.makeCustomAnimation(this, android.R.anim.fade_in, android.R.anim.fade_out).toBundle())
    finishAndRemoveTask()
  }

  override fun onDestroy() {
    handler.removeCallbacksAndMessages(null)
    runCatching { peer?.unlinkToDeath(death, 0) }
    super.onDestroy()
  }

  companion object {
    private const val STOP = 1
    private const val REOPEN_HOST = "com.bilikara.app.REOPEN_HOST"
    private const val STOP_ACCEPTED = 2
    private const val HANDOFF_TIMEOUT = 12000L
    private var stopHandler: Handler? = null
    internal val awaitingStop get() = stopHandler != null

    internal fun reopenHostAfterDeath(activity: Activity) {
      activity.startActivity(Intent(activity, RemoteModeRestart::class.java).setAction(REOPEN_HOST)
        .putExtras(Bundle().apply { putBinder("host", Binder()) })
        .putExtra("theme", RemoteBuiltin.theme(ModeRoute.preferences(activity).getString("theme", null)))
        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP))
    }
    internal fun enter(activity: MainActivity, target: RemoteTarget, pausedItem: String, resume: RemoteResume?,
                       theme: String?, language: String?, complete: (Boolean) -> Unit) {
      check(stopHandler == null)
      val prefs = ModeRoute.preferences(activity)
      check(prefs.edit().putString("target", RemoteTargetStorage.encode(target)).putString("pausedItem", pausedItem)
        .apply {
          if (theme != null) putString("theme", theme) else remove("theme")
          if (language != null) putString("language", language) else remove("language")
          RemoteResume.keys.forEach { remove(it) }
          if (resume != null) {
            putString("pausedVariant", resume.variantId)
            resume.currentTime?.let { putString("pausedTime", it.toString()) }
          }
        }
        .putInt("task", ModeRoute.PENDING).commit())
      lateinit var handler: Handler
      handler = Handler(Looper.getMainLooper()) { message ->
        if (message.what == STOP && stopHandler === handler) {
          handler.removeCallbacksAndMessages(null)
          // From here the death recipient owns the handoff, even if an
          // in-flight Host operation takes longer than the handshake timeout.
          try { message.replyTo?.send(Message.obtain(null, STOP_ACCEPTED)) } catch (_: RemoteException) {}
          complete(true)
          try {
            activity.closeHostPresentation()
          } finally {
            // The last Tauri window drives the same native drain as root Back.
            activity.finishAndRemoveTask()
          }
        }
        true
      }
      stopHandler = handler
      handler.postDelayed({
        if (stopHandler === handler) {
          stopHandler = null
          prefs.edit().clear().commit()
          complete(false)
        }
      }, HANDOFF_TIMEOUT)
      val host = Messenger(handler)
      try {
        activity.startActivity(Intent(activity, RemoteModeRestart::class.java)
          .putExtras(Bundle().apply { putBinder("host", host.binder) })
          .putExtra("theme", theme)
          .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
      } catch (e: RuntimeException) {
        handler.removeCallbacksAndMessages(null)
        stopHandler = null
        prefs.edit().clear().commit()
        throw e
      }
    }
  }
}
