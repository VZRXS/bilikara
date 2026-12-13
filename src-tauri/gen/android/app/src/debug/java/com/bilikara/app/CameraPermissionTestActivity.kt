package com.bilikara.app

import android.os.Bundle
import androidx.appcompat.app.AppCompatActivity

/** Instrumentation-only window that registers the camera permission as MainActivity does: while constructed. */
class CameraPermissionTestActivity : AppCompatActivity() {
  internal val camera = HostCameraPermission(this)

  override fun onCreate(savedInstanceState: Bundle?) {
    setTheme(androidx.appcompat.R.style.Theme_AppCompat_Light_NoActionBar)
    super.onCreate(savedInstanceState)
  }
}
