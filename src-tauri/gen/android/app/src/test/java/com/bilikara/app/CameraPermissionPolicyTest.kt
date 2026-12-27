// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class CameraPermissionPolicyTest {
  @Test fun withoutThePermissionTheSystemRequestIsAlwaysLaunched() {
    // Android decides whether it still shows a dialog; no App-side record can go stale.
    assertEquals(CameraPermissionPolicy.PROMPT, CameraPermissionPolicy.state(true, false, true))
    assertEquals(CameraPermissionPolicy.PROMPT, CameraPermissionPolicy.state(true, false, false))
  }

  @Test fun grantedNeedsBothThePermissionAndTheSeparateCameraSwitch() {
    assertEquals(CameraPermissionPolicy.GRANTED, CameraPermissionPolicy.state(true, true, true))
    // A granted permission with the separate camera app-op switched off cannot open the camera.
    assertEquals(CameraPermissionPolicy.BLOCKED, CameraPermissionPolicy.state(true, true, false))
  }

  @Test fun noCameraIsUnavailableWhateverThePermission() {
    for (granted in listOf(false, true)) for (operation in listOf(false, true)) {
      assertEquals(CameraPermissionPolicy.UNAVAILABLE, CameraPermissionPolicy.state(false, granted, operation))
      assertEquals(CameraPermissionPolicy.UNAVAILABLE, CameraPermissionPolicy.afterRequest(false, granted, operation, true))
    }
  }

  @Test fun theRequestResultIsRecomputedFromTheSystem() {
    assertEquals(CameraPermissionPolicy.GRANTED, CameraPermissionPolicy.afterRequest(true, true, true, false))
    assertEquals(CameraPermissionPolicy.BLOCKED, CameraPermissionPolicy.afterRequest(true, true, false, false))
    // Declined; Android still lets the App ask again.
    assertEquals(CameraPermissionPolicy.DENIED, CameraPermissionPolicy.afterRequest(true, false, true, true))
    // "Don't ask again", or a refusal answered by the system without a dialog.
    assertEquals(CameraPermissionPolicy.BLOCKED, CameraPermissionPolicy.afterRequest(true, false, true, false))
    // A request the system interrupted (empty result) can simply be asked again.
    assertEquals(CameraPermissionPolicy.DENIED,
      CameraPermissionPolicy.afterRequest(true, false, true, false, cancelled = true))
    assertEquals(CameraPermissionPolicy.GRANTED,
      CameraPermissionPolicy.afterRequest(true, true, true, false, cancelled = true))
  }
}
