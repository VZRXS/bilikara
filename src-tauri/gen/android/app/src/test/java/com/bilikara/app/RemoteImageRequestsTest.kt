// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test
import java.io.File
import java.nio.file.Files

/** The image inputs' wiring with a fake system: every launcher result is
 * delivered when the test says so, after any navigation it wants. */
class RemoteImageRequestsTest {
  private class FakeIo : RemoteImageRequests.Io<String, String> {
    val dir: File = Files.createTempDirectory("remote-image-requests").toFile()
    val delivered = mutableListOf<Pair<String, String?>>()
    var libraryLaunches = 0
    val cameraLaunches = mutableListOf<String>()
    val captures = mutableListOf<File>()
    val notices = mutableListOf<Boolean>()
    var permission: ((Boolean?) -> Unit)? = null
    var autoGrant: Boolean? = true
    var deferPermission = false

    override fun deliver(callback: String, result: String?) { delivered += callback to result }
    override fun launchLibrary(): Boolean { libraryLaunches++; return true }
    override fun requestCamera(answer: (Boolean?) -> Unit) { if (deferPermission) permission = answer else answer(autoGrant) }
    override fun newCapture(): Pair<File, String> {
      val file = File.createTempFile("capture-", ".jpg", dir).also { captures += it }
      return file to "photo:${file.name}"
    }
    override fun launchCamera(uri: String): Boolean { cameraLaunches += uri; return true }
    override fun notice(refused: Boolean) { notices += refused }
  }

  private val io = FakeIo()
  private val images = RemoteImageRequests(io)

  @Test fun aLateLibraryResultNeverReachesTheNextRequest() {
    images.open("A", capture = false)
    val first = images.library!!.id
    images.documentChanged()
    assertEquals(listOf("A" to null), io.delivered)
    // B asks while A's library window is still out: refused, not given A's result.
    images.open("B", capture = false)
    assertEquals("B" to null, io.delivered.last())
    assertEquals(1, io.libraryLaunches)
    images.libraryResult("uri-A")
    assertEquals(2, io.delivered.size)
    // B tries again and completes normally with its own result.
    images.open("B2", capture = false)
    assertNotEquals(first, images.library!!.id)
    images.libraryResult("uri-B")
    assertEquals("B2" to "uri-B", io.delivered.last())
    assertEquals(3, io.delivered.size)
  }

  @Test fun aLateCameraResultNeverReachesOrEndsTheNextRequest() {
    images.open("A", capture = true)
    val photoA = io.captures.single()
    images.documentChanged()
    assertTrue("the camera still writes its own file", photoA.exists())
    images.open("B", capture = true)
    assertEquals("B" to null, io.delivered.last())
    assertEquals(1, io.cameraLaunches.size)
    photoA.writeBytes(ByteArray(10))
    images.cameraResult(true)
    assertFalse("A's photo is removed, not handed over", photoA.exists())
    assertEquals(listOf("A" to null, "B" to null), io.delivered)
    images.open("B2", capture = true)
    val photoB = io.captures.last()
    photoB.writeBytes(ByteArray(10))
    images.cameraResult(true)
    assertEquals("B2" to "photo:${photoB.name}", io.delivered.last())
    assertTrue(photoB.exists())
  }

  @Test fun aPermissionAnswerAfterAReloadLaunchesNothing() {
    io.deferPermission = true
    images.open("A", capture = true)
    images.documentChanged()
    io.permission!!.invoke(true)
    assertTrue(io.cameraLaunches.isEmpty())
    assertEquals(0, io.libraryLaunches)
    assertEquals(listOf("A" to null), io.delivered)
    // The new page's own request works.
    io.deferPermission = false
    images.open("B", capture = true)
    assertEquals(1, io.cameraLaunches.size)
  }

  @Test fun aRefusedOrMissingCameraFallsBackToTheLibraryWithANotice() {
    io.autoGrant = false
    images.open("A", capture = true)
    assertEquals(listOf(true), io.notices)
    assertEquals(1, io.libraryLaunches)
    images.libraryResult("uri-A")
    io.autoGrant = null
    images.open("B", capture = true)
    assertEquals(listOf(true, false), io.notices)
    assertEquals(2, io.libraryLaunches)
    assertTrue(io.cameraLaunches.isEmpty())
  }

  @Test fun aDismissedCameraRemovesItsFileAndAnswersNothing() {
    images.open("A", capture = true)
    images.cameraResult(false)
    assertEquals(listOf("A" to null), io.delivered)
    assertFalse(io.captures.single().exists())
  }

  @Test fun theActivityEndRemovesAPhotoStillOut() {
    images.open("A", capture = true)
    images.destroyed()
    assertFalse(io.captures.single().exists())
    assertEquals(listOf("A" to null), io.delivered)
  }

  @Test fun everyLaunchHasItsOwnRequestId() {
    images.open("A", capture = false)
    val a = images.library!!.id
    images.libraryResult(null)
    images.open("B", capture = true)
    val b = images.camera!!.id
    assertNotEquals(a, b)
  }
}
