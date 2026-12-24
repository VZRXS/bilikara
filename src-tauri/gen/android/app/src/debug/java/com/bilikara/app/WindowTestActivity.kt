package com.bilikara.app

import android.os.Bundle
import androidx.appcompat.app.AppCompatActivity

/** Instrumentation-only window, without the process-owning Rust Host. */
class WindowTestActivity : AppCompatActivity() {
  // Its save window must be registered before the Activity starts, as in MainActivity.
  internal val exports = HostExports(this)

  override fun onCreate(savedInstanceState: Bundle?) {
    setTheme(androidx.appcompat.R.style.Theme_AppCompat_Light_NoActionBar)
    super.onCreate(savedInstanceState)
  }
}
