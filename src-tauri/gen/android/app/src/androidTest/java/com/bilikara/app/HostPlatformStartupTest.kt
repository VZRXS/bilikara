// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import androidx.appcompat.app.AppCompatActivity
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class HostPlatformStartupTest {
  /** MainActivity builds HostPlatform as a field initializer, before the
   * Activity is attached to its base context. Construction must not touch the
   * context (for example packageName), or the Host crashes at launch. */
  @Test fun hostPlatformCanBeConstructedBeforeTheActivityIsAttached() {
    var failure: Throwable? = null
    InstrumentationRegistry.getInstrumentation().runOnMainSync {
      try {
        val unattached = object : AppCompatActivity() {}
        HostPlatform(unattached, diagnostics = HostWebViewDiagnostics(unattached)).close()
      } catch (error: Throwable) {
        failure = error
      }
    }
    assertNull("HostPlatform touched an unattached Activity: $failure", failure)
  }
}
