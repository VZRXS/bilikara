// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

/** Navigation away from the Remote document, for both LAN and public rooms: only
 * a main-frame HTTPS link the user activated opens in the system browser. Other
 * schemes, subframes and script-initiated navigations stay blocked. */
internal object RemoteLinks {
  fun opensExternally(isMainFrame: Boolean, hasGesture: Boolean, scheme: String?): Boolean =
    isMainFrame && hasGesture && scheme == "https"
}

/** A file input asking for capture (the LAN scanner's camera button) gets the
 * system camera when it accepts only images; every other input keeps the photo
 * library. */
internal object RemoteCapture {
  fun wantsCamera(captureEnabled: Boolean, acceptTypes: Array<String>?): Boolean {
    if (!captureEnabled) return false
    val types = acceptTypes.orEmpty().map { it.trim().lowercase() }.filter { it.isNotEmpty() }
    return types.isNotEmpty() && types.all { it == "image/*" || it.startsWith("image/") }
  }
}
