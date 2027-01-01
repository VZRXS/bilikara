// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.net.Uri
import android.os.Bundle
import android.os.CancellationSignal
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.system.Os
import android.system.OsConstants
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.json.JSONArray
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.io.FileInputStream

/** The real resolver, grants and descriptors against a provider of another App. */
@RunWith(AndroidJUnit4::class)
class LocalVideoDocumentsTest {
  private val context = InstrumentationRegistry.getInstrumentation().targetContext
  private val documents = LocalVideoDocuments(context)
  private val tree = DocumentsContract.buildTreeDocumentUri("com.bilikara.test.videos", "root")
  private val signal get() = CancellationSignal()

  private fun control(method: String, arg: String? = null, extras: Bundle? = null): Bundle =
    requireNotNull(context.contentResolver.call(Uri.parse("content://com.bilikara.test.control"), method, arg, extras))
  private fun grant(uri: Uri, tree: Boolean) =
    control("grant", uri.toString(), Bundle().apply { putString("to", context.packageName); putBoolean("tree", tree) })
  private fun expect(failure: LocalVideoFailure, run: () -> Unit) {
    try { run(); fail("expected ${failure.code}") } catch (caught: LocalVideoException) { assertEquals(failure, caught.failure) }
  }
  private fun kept() = context.contentResolver.persistedUriPermissions.map { it.uri.toString() }
    .filter { "com.bilikara.test.videos" in it }.toSet()
  private fun others() = context.contentResolver.persistedUriPermissions.map { it.uri.toString() }
    .filterNot { "com.bilikara.test.videos" in it }.toSet()

  @Before fun start() {
    control("state")
    grant(tree, true)
    documents.settled(documents.take(listOf(tree), true))
  }
  // The App's own grants stay: these tests run inside the App of a person's phone too.
  @After fun end() {
    control("state")
    documents.retain(others())
  }

  private fun pages(directory: String): List<String> {
    val listing = documents.children(tree.toString(), directory, signal)
    val ids = ArrayList<String>()
    try {
      while (true) {
        val page = JSONArray(listing.next() ?: break)
        for (index in 0 until page.length()) ids += page.getJSONObject(index).getString("id")
      }
    } finally { listing.close() }
    return ids
  }

  @Test fun foldersAreListedInPagesAndAnUnfinishedListingIsAFailure() {
    assertEquals(listOf("folder", "offset", "short", "pipe", "virtual"), pages("root"))
    assertEquals(300, pages("folder").size)
    control("state", "loading")
    expect(LocalVideoFailure.READ) { pages("folder") }
  }

  @Test fun aDescriptorKeepsItsOffsetIsReadOnlyAndIsClosedByItsOneOwner() {
    val open = { File("/proc/self/fd").list().orEmpty().size }
    val before = open()
    repeat(20) {
      val (fd, offset, length) = documents.open(tree.toString(), "offset", signal)
      assertEquals(4L to 4L, offset to length)
      ParcelFileDescriptor.adoptFd(fd.toInt()).use { file ->
        assertEquals(OsConstants.O_RDONLY, Os.fcntlInt(file.fileDescriptor, OsConstants.F_GETFL, 0) and OsConstants.O_ACCMODE)
        Os.lseek(file.fileDescriptor, offset, OsConstants.SEEK_SET)
        assertEquals("song", String(FileInputStream(file.fileDescriptor).readBytes()))
      }
    }
    assertTrue("descriptors leak", open() <= before + 4)
    assertEquals(400L, documents.open(tree.toString(), "short", signal).also { ParcelFileDescriptor.adoptFd(it[0].toInt()).close() }[2])
    val pipe = documents.open(tree.toString(), "pipe", signal)
    ParcelFileDescriptor.adoptFd(pipe[0].toInt()).use {
      assertTrue(OsConstants.S_ISFIFO(Os.fstat(it.fileDescriptor).st_mode))
      assertTrue(pipe[2] < 0)
    }
    assertEquals("unseekable", documents.stat(tree.toString(), "virtual", signal).issue()?.code)
  }

  @Test fun lostGrantsMissingStorageAndDeletedVideosAreToldApart() {
    expect(LocalVideoFailure.MISSING) { documents.stat(tree.toString(), "gone", signal) }
    expect(LocalVideoFailure.MISSING) { documents.open(tree.toString(), "gone", signal) }
    control("state", "offline")
    expect(LocalVideoFailure.OFFLINE) { documents.root(tree.toString(), signal) }
    expect(LocalVideoFailure.OFFLINE) { documents.stat(tree.toString(), "offset", signal) }
    control("state")
    documents.root(tree.toString(), signal)
    documents.retain(others())
    control("revoke", tree.toString())
    expect(LocalVideoFailure.PERMISSION_LOST) { documents.root(tree.toString(), signal) }
  }

  @Test fun aCancelledCallEndsAtTheProviderToo() {
    control("state", "hang")
    val stop = signal
    Thread { Thread.sleep(300); stop.cancel() }.start()
    val began = System.nanoTime()
    expect(LocalVideoFailure.CANCELLED) { documents.open(tree.toString(), "offset", stop) }
    assertTrue(System.nanoTime() - began < 5_000_000_000)
    control("state")
  }

  @Test fun aFileThatArrivesAfterTheCancellationIsNotHandedOver() {
    control("state", "deaf")
    val stop = signal
    Thread { Thread.sleep(300); stop.cancel() }.start()
    expect(LocalVideoFailure.CANCELLED) { documents.open(tree.toString(), "offset", stop) }
    control("state")
  }

  @Test fun aFailedOpenCrossesToRustAsItsWord() {
    HostLocalVideoSource.read(context)
    fun open(id: String) = HostLocalVideoSource.open(1, tree.toString(), id).also { HostLocalVideoSource.done(1) }
    control("state", "broken")
    assertEquals("read", open("offset"))
    control("state")
    assertEquals("missing", open("gone"))
    val opened = open("offset") as LongArray
    ParcelFileDescriptor.adoptFd(opened[0].toInt()).close()
    control("revoke", tree.toString())
    documents.retain(others())
    assertEquals("permission_lost", open("offset"))
  }

  @Test fun aProviderThatNeverAnswersHoldsNoSelection() {
    val deadline = LocalVideoDeadline(200)
    assertEquals("资料夹", deadline.run { documents.root(tree.toString(), it) }.name)
    control("state", "stuck")
    val began = System.nanoTime()
    repeat(3) { expect(LocalVideoFailure.READ_TIMEOUT) { deadline.run { documents.root(tree.toString(), it) } } }
    assertTrue(System.nanoTime() - began < 1_200_000_000)
    control("state")
    // The two threads that were left behind end with their calls and make room again.
    Thread.sleep(2_000)
    deadline.run { documents.root(tree.toString(), it) }
    // The same provider is waited for while the App is away.
    control("state", "stuck")
    deadline.run({ false }) { documents.root(tree.toString(), it) }
    control("state")
    // An ordinary failure keeps its word.
    expect(LocalVideoFailure.MISSING) { deadline.run { documents.stat(tree.toString(), "gone", it) } }
  }

  @Test fun severalVideosAreTakenTogetherAndOnlyUnusedGrantsAreGivenBack() {
    val videos = listOf("offset", "short").map { DocumentsContract.buildDocumentUri("com.bilikara.test.videos", it) }
    videos.forEach { grant(it, false) }
    expect(LocalVideoFailure.PERMISSION_LOST) { documents.take(videos, false) }
    val elsewhere = DocumentsContract.buildDocumentUri("com.bilikara.test.videos", "elsewhere")
    expect(LocalVideoFailure.PERMISSION_LOST) { documents.take(videos + elsewhere, true) }
    val taken = documents.take(videos, true)
    // Another removal must not end a selection that Rust has not answered.
    documents.retain(others() + tree.toString())
    assertEquals(taken.toSet() + tree.toString(), kept())
    assertEquals("offset.mp4", documents.root(taken[0], signal).name)
    documents.settled(taken)
    documents.retain(others() + taken[0])
    assertEquals(setOf(taken[0]), kept())
  }
}
