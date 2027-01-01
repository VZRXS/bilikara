// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.provider.DocumentsContract.Document
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LocalVideoTest {
  private fun checked(text: String) = LocalVideoRequest.checked(JSONObject(text))

  @Test fun `only the listed operations with exactly their fields are admitted`() {
    for (op in listOf("document", "retire")) {
      assertNotNull(checked("""{"id":"document","op":"$op"}"""))
      assertNull(checked("""{"id":"a","op":"$op"}"""))
    }
    for (kind in listOf("folder", "file")) {
      val request = requireNotNull(checked("""{"id":"video-3","op":"pick","kind":"$kind"}"""))
      assertEquals(kind, request.kind)
      assertNull(checked("""{"id":"a","op":"pick","kind":"$kind","uri":"content://x"}"""))
    }
    for (op in listOf("list", "register", "check_save", "refresh", "reset", "set_allow_lan", "rename", "cancel", "remove")) {
      assertNull(checked("""{"id":"video-1","op":"$op"}"""))
    }
    for (text in listOf("""{"id":"a","op":"pick","kind":"tree"}""", """{"id":"a","op":"pick","kind":"files"}""",
      """{"id":"a","op":"pick","kind":"file","root_id":null}""", """{"id":"a","op":"pick","kind":"all"}""",
      """{"id":"","op":"pick","kind":"file"}""", """{"id":7,"op":"pick","kind":"file"}""")) assertNull(text, checked(text))
  }

  @Test fun anOlderActivityCannotAnswerOrRetireANewerDocument() {
    val pages = LocalVideoPages()
    assertFalse(pages.current(0))
    val first = pages.announce()
    assertTrue(pages.current(first))
    val restored = pages.announce()
    assertFalse(pages.current(first))
    assertFalse(pages.retire(first))
    assertTrue(pages.current(restored))
    assertTrue(pages.retire(restored))
    assertFalse(pages.current(restored))
    assertFalse(pages.retire(restored))
  }

  @Test fun onlyHandingOffOrRetainedSelectionsKeepTheirReadPermission() {
    val file = "selected"
    val other = setOf("already added")
    assertFalse(localVideoRelease(file, other, setOf(file)))
    assertFalse(localVideoRelease(file, other + file, emptySet()))
    assertTrue(localVideoRelease(file, other, emptySet()))
    assertFalse(localVideoRelease("already added", other, emptySet()))
  }

  @Test fun revokedPermissionAndUnavailableProvidersHaveStableCodes() {
    assertEquals("permission", localPickerFailure(LocalVideoFailure.PERMISSION_LOST))
    assertEquals("file_gone", localPickerFailure(LocalVideoFailure.MISSING))
    assertEquals("invalid_file", localPickerFailure(LocalVideoFailure.UNSEEKABLE))
    assertEquals("unavailable", localPickerFailure(LocalVideoFailure.READ_TIMEOUT))
  }

  @Test fun `the room for grants follows the system and never becomes negative`() {
    assertEquals(128, localVideoGrantRoom(29, 0))
    assertEquals(412, localVideoGrantRoom(30, 100))
    assertEquals(0, localVideoGrantRoom(28, 200))
    assertNull(localVideoGrantRefusal(3, 3))
    assertNull("known ones need no room", localVideoGrantRefusal(0, 0))
    assertEquals(LocalVideoFailure.TOO_MANY_PICKED, localVideoGrantRefusal(1, 2))
    assertEquals("a folder does not fit either", LocalVideoFailure.TOO_MANY_SOURCES, localVideoGrantRefusal(0, 1))
  }

  @Test fun `a document tells unknown facts as unknown and names what cannot be read`() {
    fun document(mime: String, flags: Int) = LocalVideoDocument("a.b", "x:1", "晴天.mp4", mime, null, null, flags)
    val plain = document("video/mp4", 0).json()
    assertTrue(plain.isNull("size") && plain.isNull("modified_ms") && plain.isNull("issue"))
    assertFalse(plain.getBoolean("directory"))
    assertEquals("a.b\u0000x:1", plain.getString("identity"))
    assertEquals("unseekable", document("video/mp4", Document.FLAG_VIRTUAL_DOCUMENT).json().getString("issue"))
    assertEquals("not_downloaded", document("video/mp4", 1 shl 13).json().getString("issue"))
    assertTrue(document(Document.MIME_TYPE_DIR, 0).json().getBoolean("directory"))
  }
}
