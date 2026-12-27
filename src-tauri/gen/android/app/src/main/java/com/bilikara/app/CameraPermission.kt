// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.Manifest
import android.app.AppOpsManager
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Process
import android.provider.Settings
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import org.json.JSONObject

/** The camera access a Host scan can rely on, decided before the WebView opens the camera. */
internal object CameraPermissionPolicy {
  const val GRANTED = "granted"
  /** Not granted, and the system will still show its request. */
  const val PROMPT = "prompt"
  /** The user declined the request just shown; asking again is allowed. */
  const val DENIED = "denied"
  /** Declined permanently, turned off in settings, or blocked by a separate system switch. */
  const val BLOCKED = "blocked"
  const val UNAVAILABLE = "unavailable"

  /**
   * Before a scan. [granted] is the runtime permission; [operationAllowed] the camera
   * app-op, which some systems keep as a separate switch. Without the permission the
   * system request is always launched: Android shows it when it still may, and
   * answers at once without any dialog when the refusal is permanent, so no App-side
   * record of earlier refusals can go stale (for example after the system resets
   * unused permissions).
   */
  fun state(hasCamera: Boolean, granted: Boolean, operationAllowed: Boolean): String =
    when {
      !hasCamera -> UNAVAILABLE
      granted && operationAllowed -> GRANTED
      granted -> BLOCKED
      else -> PROMPT
    }

  /**
   * After the request returned, recomputed from the system rather than taken from the
   * callback. [cancelled] is a request the system interrupted without an answer (an
   * empty result): it can simply be asked again. A refusal that still allows a
   * rationale may be asked again too; otherwise (don't ask again, or a refusal the
   * system answered without a dialog) only the system settings page can turn it on,
   * and the next scan asks the system again anyway.
   */
  fun afterRequest(hasCamera: Boolean, granted: Boolean, operationAllowed: Boolean, rationale: Boolean,
    cancelled: Boolean = false): String =
    when {
      !hasCamera -> UNAVAILABLE
      granted && operationAllowed -> GRANTED
      granted -> BLOCKED
      cancelled || rationale -> DENIED
      else -> BLOCKED
    }

  fun json(state: String): JSONObject = JSONObject().put("state", state)
}

/**
 * Checks and, on an explicit scan, requests the App's camera permission: for the Host
 * page (MainActivity) and for the Remote Activity's bundled public page. Registered
 * while the Activity is constructed: construction must not touch the Context (the
 * Activity is not attached yet); package facts are read on use.
 */
internal class CameraPermission(private val activity: AppCompatActivity) {
  private var pending: ((String?, String?) -> Unit)? = null
  // The multiple-permission contract keeps an interrupted request (an empty result)
  // apart from a refusal; the single-permission contract reports both as false.
  private val launcher = activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
    val state = CameraPermissionPolicy.afterRequest(hasCamera(), granted(), operationAllowed(),
      activity.shouldShowRequestPermissionRationale(Manifest.permission.CAMERA),
      cancelled = Manifest.permission.CAMERA !in it)
    finish(state, null)
  }

  private fun hasCamera() = activity.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
  private fun granted() =
    activity.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED

  private fun operationAllowed(): Boolean {
    val ops = activity.getSystemService(AppOpsManager::class.java) ?: return true
    val mode = if (Build.VERSION.SDK_INT >= 29) {
      ops.unsafeCheckOpNoThrow(AppOpsManager.OPSTR_CAMERA, Process.myUid(), activity.packageName)
    } else @Suppress("DEPRECATION") {
      ops.checkOpNoThrow(AppOpsManager.OPSTR_CAMERA, Process.myUid(), activity.packageName)
    }
    return mode != AppOpsManager.MODE_IGNORED && mode != AppOpsManager.MODE_ERRORED
  }

  fun state(): String = CameraPermissionPolicy.state(hasCamera(), granted(), operationAllowed())

  /** Replies with the resulting state; only a [CameraPermissionPolicy.PROMPT] state shows the system request. */
  fun request(reply: (String?, String?) -> Unit) {
    val state = state()
    when {
      pending != null -> reply(null, "permission_request_busy")
      state != CameraPermissionPolicy.PROMPT -> reply(state, null)
      activity.isFinishing || !activity.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) ->
        reply(null, "permission_unavailable")
      else -> {
        pending = reply
        try { launcher.launch(arrayOf(Manifest.permission.CAMERA)) } catch (_: RuntimeException) {
          finish(null, "permission_unavailable")
        }
      }
    }
  }

  private fun finish(state: String?, error: String?) {
    val reply = pending
    pending = null
    reply?.invoke(state, error)
  }

  /** This App's own system settings page, where its camera permission is turned on. */
  fun openSettings() {
    activity.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
      Uri.fromParts("package", activity.packageName, null)))
  }
}
