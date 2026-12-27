// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.location.LocationManager
import android.os.Build
import android.provider.Settings
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.Lifecycle
import org.json.JSONObject

internal data class WifiPermissionState(val granted: Boolean, val locationEnabled: Boolean, val canAskAgain: Boolean) {
  fun json(): JSONObject = JSONObject().put("granted", granted).put("location_enabled", locationEnabled)
    .put("can_ask_again", canAskAgain)
}

internal class WifiPermissionRequest {
  private var pending: ((WifiPermissionState?, String?) -> Unit)? = null

  fun request(state: WifiPermissionState, foreground: Boolean, launch: () -> Unit,
              reply: (WifiPermissionState?, String?) -> Unit) {
    when {
      pending != null -> reply(null, "permission_request_busy")
      state.granted || !state.canAskAgain -> reply(state, null)
      !foreground -> reply(null, "permission_unavailable")
      else -> {
        pending = reply
        try { launch() } catch (_: RuntimeException) { finish(null, "permission_unavailable") }
      }
    }
  }

  fun finish(state: WifiPermissionState?, error: String? = null) {
    val reply = pending
    pending = null
    reply?.invoke(state, error)
  }
}

internal fun Context.wifiDetectionGranted() =
  checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) == PackageManager.PERMISSION_GRANTED

internal fun Context.wifiLocationEnabled(): Boolean = if (Build.VERSION.SDK_INT >= 28)
  getSystemService(LocationManager::class.java).isLocationEnabled
else @Suppress("DEPRECATION")
  (Settings.Secure.getInt(contentResolver, Settings.Secure.LOCATION_MODE, 0) != Settings.Secure.LOCATION_MODE_OFF)

/** Registered before the Host Activity reaches STARTED; only an explicit Host bridge action launches it. */
internal class HostWifiDetection(private val activity: AppCompatActivity) {
  private val request = WifiPermissionRequest()
  private val prefs by lazy { activity.getSharedPreferences("host-wifi-detection", Context.MODE_PRIVATE) }
  private val permissions = arrayOf(Manifest.permission.ACCESS_COARSE_LOCATION, Manifest.permission.ACCESS_FINE_LOCATION)
  private val launcher = activity.registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) {
    prefs.edit().putBoolean("denied", !activity.wifiDetectionGranted()).apply()
    request.finish(state())
  }

  private fun state(): WifiPermissionState {
    val granted = activity.wifiDetectionGranted()
    if (granted && prefs.getBoolean("denied", false)) prefs.edit().remove("denied").apply()
    val canAsk = !granted && (!prefs.getBoolean("denied", false) ||
      activity.shouldShowRequestPermissionRationale(Manifest.permission.ACCESS_FINE_LOCATION))
    return WifiPermissionState(granted, activity.wifiLocationEnabled(), canAsk)
  }

  fun permission(reply: (WifiPermissionState?, String?) -> Unit) {
    request.request(state(), !activity.isFinishing && activity.lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED), {
      launcher.launch(permissions)
    }, reply)
  }
}

internal fun openHostWifiSettings(sdk: Int, open: (String) -> Unit): String {
  val panel = sdk >= 29
  open(if (panel) Settings.Panel.ACTION_INTERNET_CONNECTIVITY else Settings.ACTION_WIFI_SETTINGS)
  return if (panel) "internet_connectivity" else "wifi_settings"
}
