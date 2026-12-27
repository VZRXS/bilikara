// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteFileChooserTest {
  private val chooser = RemoteFileChooser<String>()

  @Test fun onlyOneRequestIsOpenAndItDeliversOnce() {
    val first = chooser.open("first", 1)!!
    assertNull("a second chooser waits for the first", chooser.open("second", 1))
    assertEquals("first", chooser.take(first, 1))
    assertNull("one delivery only", chooser.take(first, 1))
    assertNotNull(chooser.open("next", 1))
  }

  @Test fun aPermissionAnswerAfterAReloadOpensNothingForTheNewPage() {
    val asked = chooser.open("old page", 1)!!
    // The page reloads while the camera permission dialog is showing.
    assertEquals("old page", chooser.end())
    assertFalse(chooser.isCurrent(asked, 2))
    // The new page opens its own chooser; the old permission answer must not reach it.
    val fresh = chooser.open("new page", 2)!!
    assertFalse(chooser.isCurrent(asked, 2))
    assertNull(chooser.take(asked, 2))
    assertTrue(chooser.isCurrent(fresh, 2))
    assertEquals("new page", chooser.take(fresh, 2))
  }

  @Test fun aPhotoReturningAfterANavigationIsDropped() {
    val capture = chooser.open("capture", 1)!!
    // The document changes while the camera is open, without a new chooser yet.
    assertNull(chooser.take(capture, 2))
    chooser.end()
    assertNull(chooser.take(capture, 1))
    assertNull(chooser.end())
  }
}
