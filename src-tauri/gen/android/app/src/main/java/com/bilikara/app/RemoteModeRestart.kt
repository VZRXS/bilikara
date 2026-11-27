package com.bilikara.app

import android.app.Activity
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.Process
import android.os.RemoteException

internal class HandoffGate {
  private var launched = false

  // The old process can die between observing it and sending STOP. Arm the
  // death observer first; both the observer and the timeout use the same gate.
  fun request(observeDeath: () -> Unit, requestStop: () -> Unit) {
    observeDeath()
    requestStop()
  }
  fun take(hostAlive: Boolean, closing: Boolean): Boolean {
    if (launched || hostAlive || closing) return false
    launched = true
    return true
  }
}

/** A foreground trampoline in :restart. Only the old Host kills itself, after
 * this Activity has installed a death recipient. No PID polling or fixed delay. */
class RemoteModeRestart : Activity() {
  private val gate = HandoffGate()
  private val handler = Handler(Looper.getMainLooper())
  private var peer: IBinder? = null
  private val death = IBinder.DeathRecipient { runOnUiThread { launchRemote() } }

  override fun onCreate(savedInstanceState: Bundle?) {
    super.onCreate(savedInstanceState)
    peer = intent.extras?.getBinder("host")
    val binder = peer
    if (binder == null) { finish(); return }
    try {
      gate.request({ binder.linkToDeath(death, 0) }, { Messenger(binder).send(Message.obtain(null, STOP)) })
      handler.postDelayed({ if (binder.isBinderAlive) finishAndRemoveTask() else launchRemote() }, HANDOFF_TIMEOUT)
    } catch (_: RemoteException) {
      if (!binder.isBinderAlive) launchRemote() else finish()
    }
  }

  private fun launchRemote() {
    if (!gate.take(peer?.isBinderAlive != false, isFinishing || isDestroyed)) return
    startActivity(Intent(this, RemoteModeActivity::class.java)
      .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TASK))
    finishAndRemoveTask()
  }

  override fun onDestroy() {
    handler.removeCallbacksAndMessages(null)
    runCatching { peer?.unlinkToDeath(death, 0) }
    super.onDestroy()
  }

  companion object {
    private const val STOP = 1
    private const val HANDOFF_TIMEOUT = 12000L
    private var stopHandler: Handler? = null
    internal val awaitingStop get() = stopHandler != null
    internal fun enter(activity: MainActivity, target: RemoteTarget, pausedItem: String, resume: RemoteResume?,
                       complete: (Boolean) -> Unit) {
      check(stopHandler == null)
      val prefs = ModeRoute.preferences(activity)
      check(prefs.edit().putString("target", RemoteTargetStorage.encode(target)).putString("pausedItem", pausedItem)
        .apply {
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
          complete(true)
          try {
            activity.closeHostPresentation()
            activity.finishAndRemoveTask()
          } finally { Process.killProcess(Process.myPid()) }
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
