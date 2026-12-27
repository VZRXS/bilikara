// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.OutputStream
import java.nio.file.Files

/** The export state machine against a fake system: workers run only when the
 * test says so, so every interleaving the review named can be ordered exactly. */
class RemoteExportJobsTest {
  /** A chosen document: its bytes, what happened to its one open descriptor. */
  private class FakeDocument(var content: ByteArray = ByteArray(0), val sizeKnown: Boolean = true,
    val reportedSize: Long? = null, val closeFails: Boolean = false) {
    val truncations = mutableListOf<Long>()
    var outputs = 0
    var closed = 0
    /** Every byte that reached the document, not reset by a truncation. */
    var written = 0L
    var onChunk: ((Int) -> Unit)? = null
  }

  private class FakeIo : RemoteExportJobs.Io<String> {
    val dir: File = Files.createTempDirectory("remote-export-jobs").toFile()
    val workers = ArrayDeque<() -> Unit>()
    val windows = mutableListOf<String>()
    val opened = mutableListOf<String>()
    val documents = mutableMapOf<String, FakeDocument>()
    val temps = mutableListOf<File>()
    var aborted = 0
    var refusal: String? = null
    var windowOpens = true
    var openFails = false
    var openUnsupported = false
    var onOpen: (() -> Unit)? = null
    var content = ByteArray(200 * 1024) { 7 }
    var onDownloadCheck: ((Int) -> Unit)? = null
    var downloaded = 0L

    fun document(target: String) = documents.getOrPut(target) { FakeDocument() }
    override fun worker(body: () -> Unit) { workers.add(body) }
    override fun main(body: () -> Unit) = body()
    override fun createTemp(): File = File.createTempFile("job-", ".tmp", dir).also { temps += it }
    override fun download(request: ExportRequest, file: File, cancelled: () -> Boolean): Pair<String, String> {
      refusal?.let { throw RemoteExportRefusal(it) }
      var checks = 0
      val complete = file.outputStream().use {
        copyUnlessCancelled(content.inputStream(), it, Long.MAX_VALUE) { onDownloadCheck?.invoke(++checks); cancelled() }
      }
      downloaded = file.length()
      check(complete) { "cancelled" }
      return "text/csv" to "bilikara-${request.id}.csv"
    }
    override fun abortDownload() { aborted++ }
    override fun openSaveWindow(mime: String, name: String): Boolean = windowOpens.also { if (it) windows += name }
    override fun openTarget(target: String): RemoteExportJobs.Target? {
      opened += target
      onOpen?.invoke()
      if (openUnsupported) throw RemoteExportUnverifiable()
      if (openFails) return null
      val doc = document(target)
      return object : RemoteExportJobs.Target {
        var position = 0
        override fun size(): Long? = doc.reportedSize ?: if (doc.sizeKnown) doc.content.size.toLong() else null
        override fun output(): OutputStream {
          doc.outputs++
          return object : OutputStream() {
            var chunks = 0
            override fun write(b: Int) = write(byteArrayOf(b.toByte()), 0, 1)
            override fun write(b: ByteArray, off: Int, len: Int) {
              val grown = maxOf(doc.content.size, position + len)
              val next = doc.content.copyOf(grown)
              System.arraycopy(b, off, next, position, len)
              doc.content = next
              doc.written += len
              position += len
              doc.onChunk?.invoke(++chunks)
            }
          }
        }
        override fun truncate(length: Long) { doc.truncations += length; doc.content = doc.content.copyOf(length.toInt()) }
        override fun close() {
          doc.closed++
          if (doc.closeFails) throw java.io.IOException("close failed")
        }
      }
    }
    fun runWorkers() { while (workers.isNotEmpty()) workers.removeFirst()() }
  }

  private val io = FakeIo()
  private val jobs = RemoteExportJobs(io)
  private val replies = mutableListOf<JSONObject>()
  private fun request(id: String) = ExportRequest(id, "csv", "played", 200)
  private fun start(id: String, document: Long = 1, into: RemoteExportJobs<String> = jobs) =
    into.start(request(id), document) { replies += JSONObject(it) }
  private fun reply(id: String) = replies.filter { it.getString("id") == id }.map { it.getString("status") + "/" + it.getString("code") }
  private fun assertNoTempFiles() = assertTrue("temporary files are removed", io.temps.none { it.exists() })
  private fun saveInto(id: String, target: String) {
    start(id)
    io.runWorkers()
    jobs.saveWindowResult(target)
    io.runWorkers()
  }

  @Test fun aNewEmptyDocumentIsWrittenThroughItsOneOpenAndCutToLength() {
    saveInto("A", "uri-A")
    val doc = io.document("uri-A")
    assertEquals(listOf("saved/"), reply("A"))
    assertArrayEquals(io.content, doc.content)
    assertEquals(listOf(io.content.size.toLong()), doc.truncations)
    assertEquals("checked and written through one open", 1, io.opened.size)
    assertEquals(1, doc.closed)
    assertNoTempFiles()
  }

  @Test fun aDocumentWithContentIsNeverWrittenOrCut() {
    val original = "the user's own file".toByteArray()
    io.documents["uri-old"] = FakeDocument(original.copyOf())
    saveInto("A", "uri-old")
    val doc = io.document("uri-old")
    assertEquals(listOf("failed/target"), reply("A"))
    assertArrayEquals(original, doc.content)
    assertEquals(0, doc.outputs)
    assertTrue(doc.truncations.isEmpty())
    assertEquals(1, doc.closed)
    assertNoTempFiles()
  }

  @Test fun aDocumentWhoseSizeCannotBeKnownIsRefusedWithItsOwnCode() {
    io.documents["uri-unknown"] = FakeDocument(sizeKnown = false)
    saveInto("A", "uri-unknown")
    val doc = io.document("uri-unknown")
    assertEquals(listOf("failed/unverifiable"), reply("A"))
    assertEquals(0, doc.outputs)
    assertTrue(doc.truncations.isEmpty())
    assertEquals(1, doc.closed)
    assertNoTempFiles()
  }

  @Test fun aNegativeSizeIsUnverifiableNotEmpty() {
    io.documents["uri-negative"] = FakeDocument(reportedSize = -1L)
    saveInto("A", "uri-negative")
    val doc = io.document("uri-negative")
    assertEquals(listOf("failed/unverifiable"), reply("A"))
    assertEquals(0, doc.outputs)
    assertTrue(doc.truncations.isEmpty())
    assertEquals(0L, doc.written)
    assertNoTempFiles()
  }

  @Test fun aFailedCloseStillEndsTheExportOnceAndNeverClaimsASave() {
    io.documents["uri-A"] = FakeDocument(closeFails = true)
    saveInto("A", "uri-A")
    assertEquals(listOf("failed/save"), reply("A"))
    assertNull(jobs.active)
    assertNoTempFiles()
    // The next export runs normally.
    saveInto("B", "uri-B")
    assertEquals(listOf("saved/"), reply("B"))
  }

  @Test fun aFailedCloseAfterADiscardStaysSilentAndStillEnds() {
    io.documents["uri-A"] = FakeDocument(closeFails = true)
    start("A")
    io.runWorkers()
    jobs.saveWindowResult("uri-A")
    io.onOpen = { jobs.discard() }
    io.runWorkers()
    assertTrue(replies.isEmpty())
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun aProviderThatRefusesACheckedOpenIsUnverifiableNotAFailedSave() {
    io.openUnsupported = true
    saveInto("A", "uri-cloud")
    assertEquals(listOf("failed/unverifiable"), reply("A"))
    assertTrue(io.documents["uri-cloud"] == null || io.document("uri-cloud").outputs == 0)
    assertNoTempFiles()
  }

  @Test fun aCancelWhileTheDocumentOpensWritesNothing() {
    start("A")
    io.runWorkers()
    jobs.saveWindowResult("uri-A")
    io.onOpen = { jobs.cancel("A", 1) }
    io.runWorkers()
    val doc = io.document("uri-A")
    assertEquals(0, doc.outputs)
    assertTrue(doc.truncations.isEmpty())
    assertEquals(0, doc.content.size)
    assertEquals(1, doc.closed)
    assertEquals("one cancel reply", listOf("cancelled/"), reply("A"))
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun aDiscardWhileTheDocumentOpensWritesNothingAndStaysSilent() {
    start("A")
    io.runWorkers()
    jobs.saveWindowResult("uri-A")
    io.onOpen = { jobs.discard() }
    io.runWorkers()
    val doc = io.document("uri-A")
    assertEquals(0, doc.outputs)
    assertEquals(1, doc.closed)
    assertTrue(replies.isEmpty())
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun cancellingWhileSavingStopsTheWriteAndReturnsTheDocumentToEmpty() {
    start("A")
    io.runWorkers()
    jobs.saveWindowResult("uri-A")
    val doc = io.document("uri-A")
    doc.onChunk = { chunk ->
      if (chunk == 1) {
        jobs.cancel("A", 1)
        start("B")
      }
    }
    io.runWorkers()
    // One 64 KiB chunk was in flight when the cancel came, and nothing after
    // it; then the document is cut back to the empty state it was found in.
    assertEquals(64L * 1024, doc.written)
    assertEquals(listOf(0L), doc.truncations)
    assertEquals(0, doc.content.size)
    assertEquals(listOf("failed/busy"), reply("B"))
    assertEquals(listOf("cancelled/"), reply("A"))
    assertTrue("the cancel reply follows the stopped write", replies.indexOfFirst { it.getString("id") == "A" } >
      replies.indexOfFirst { it.getString("id") == "B" })
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun aLateSaveWindowOfACancelledExportNeverWritesAndNeverTouchesTheNext() {
    start("A")
    io.runWorkers()
    assertEquals(listOf("bilikara-A.csv"), io.windows)
    jobs.cancel("A", 1)
    // A's window has not returned: the slot is still A's, B must wait.
    start("B")
    assertEquals(listOf("failed/busy"), reply("B"))
    assertEquals(1, io.windows.size)
    // A's confirmation arrives late: nothing is opened.
    jobs.saveWindowResult("uri-A")
    assertTrue(io.opened.isEmpty())
    assertEquals(listOf("cancelled/"), reply("A"))
    assertNull(jobs.active)
    // B now runs on its own and lands only at B's document.
    start("B")
    io.runWorkers()
    jobs.saveWindowResult("uri-B")
    io.runWorkers()
    assertEquals(listOf("uri-B"), io.opened)
    assertArrayEquals(io.content, io.document("uri-B").content)
    assertEquals(listOf("failed/busy", "saved/"), reply("B"))
    assertNoTempFiles()
  }

  @Test fun cancellingWithTheWindowOpenReleasesThePreparedFileAtOnce() {
    start("A")
    io.runWorkers()
    assertTrue(io.temps.single().exists())
    jobs.cancel("A", 1)
    assertFalse(io.temps.single().exists())
    assertEquals("A", jobs.active?.request?.id)
    assertTrue(replies.isEmpty())
  }

  @Test fun aDestroyedActivityLeavesNoPreparedFileAndNoReply() {
    start("A")
    io.runWorkers()
    jobs.discard()
    assertNoTempFiles()
    assertTrue(replies.isEmpty())
  }

  @Test fun aResultRestoredIntoANewInstanceIsNotClaimed() {
    val fresh = RemoteExportJobs(io)
    fresh.saveWindowResult("uri-old")
    assertTrue(io.opened.isEmpty())
    assertTrue(replies.isEmpty())
    start("B", into = fresh)
    fresh.saveWindowResult("uri-stray")
    assertEquals(RemoteExportJobs.Phase.PREPARING, fresh.active?.phase)
    io.runWorkers()
    fresh.saveWindowResult("uri-B")
    io.runWorkers()
    assertEquals(listOf("uri-B"), io.opened)
    assertEquals(listOf("saved/"), reply("B"))
  }

  @Test fun aDismissedLateWindowOfACancelledExportEndsOnlyThatExport() {
    start("A")
    io.runWorkers()
    jobs.cancel("A", 1)
    jobs.saveWindowResult(null)
    assertEquals(listOf("cancelled/"), reply("A"))
    start("B")
    assertEquals(RemoteExportJobs.Phase.PREPARING, jobs.active?.phase)
    assertEquals("B", jobs.active?.request?.id)
    assertNoTempFiles()
  }

  @Test fun aWindowResultWithoutItsOwnWindowChangesNothing() {
    start("B")
    jobs.saveWindowResult("uri-stray")
    assertTrue(io.opened.isEmpty())
    assertEquals("B", jobs.active?.request?.id)
    assertEquals(RemoteExportJobs.Phase.PREPARING, jobs.active?.phase)
    assertTrue(replies.isEmpty())
  }

  @Test fun aCancelAfterTheWindowReturnsButBeforeTheWriteOpensNothing() {
    start("A")
    io.runWorkers()
    jobs.saveWindowResult("uri-A")
    jobs.cancel("A", 1)
    io.runWorkers()
    assertTrue("a cancelled export opens nothing", io.opened.isEmpty())
    assertEquals(listOf("cancelled/"), reply("A"))
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun anOpenFailureChangesNothing() {
    io.openFails = true
    saveInto("A", "uri-A")
    assertEquals(listOf("failed/save"), reply("A"))
    assertNoTempFiles()
  }

  @Test fun aCancelBeforeTheWorkerRunsDownloadsNothing() {
    start("A")
    jobs.cancel("A", 1)
    assertEquals(1, io.aborted)
    assertEquals("A", jobs.active?.request?.id)
    io.runWorkers()
    assertTrue(io.temps.isEmpty())
    assertTrue(io.windows.isEmpty())
    assertEquals(listOf("cancelled/"), reply("A"))
    assertNull(jobs.active)
  }

  @Test fun aCancelDuringTheDownloadStopsItAtTheNextChunk() {
    io.content = ByteArray(1024 * 1024) { 1 }
    start("A")
    io.onDownloadCheck = { check -> if (check == 2) jobs.cancel("A", 1) }
    io.runWorkers()
    assertEquals(64L * 1024, io.downloaded)
    assertEquals(1, io.aborted)
    assertTrue(io.windows.isEmpty())
    assertEquals(listOf("cancelled/"), reply("A"))
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun aCancelFromAnotherDocumentOrForAnotherIdIsIgnored() {
    start("A", document = 1)
    jobs.cancel("A", 2)
    jobs.cancel("other", 1)
    io.runWorkers()
    assertEquals(listOf("bilikara-A.csv"), io.windows)
    assertTrue(replies.isEmpty())
  }

  @Test fun aDiscardedPageGetsNoReplyAndItsWriteNeverStarts() {
    start("A")
    io.runWorkers()
    jobs.saveWindowResult("uri-A")
    jobs.discard()
    assertEquals("A", jobs.active?.request?.id)
    io.runWorkers()
    assertTrue(io.opened.isEmpty())
    assertTrue(replies.isEmpty())
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun hostRefusalsAndAMissingSaveWindowFailWithTheirCodes() {
    io.refusal = "请先登记点歌人"
    start("A")
    io.runWorkers()
    assertEquals("host", replies.single().getString("code"))
    assertEquals("请先登记点歌人", replies.single().getString("errorMessage"))
    io.refusal = null
    io.windowOpens = false
    start("B")
    io.runWorkers()
    assertEquals(listOf("failed/picker"), reply("B"))
    assertNull(jobs.active)
    assertNoTempFiles()
  }

  @Test fun theCopyStopsWhenCancelledAndRejectsMoreThanTheLimit() {
    val sink = ByteArrayOutputStream()
    assertFalse(copyUnlessCancelled(ByteArray(10).inputStream(), sink, 100) { true })
    assertEquals(0, sink.size())
    assertTrue(copyUnlessCancelled(ByteArray(100).inputStream(), sink, 100) { false })
    assertThrows(IllegalArgumentException::class.java) {
      copyUnlessCancelled(ByteArray(101).inputStream(), ByteArrayOutputStream(), 100) { false }
    }
  }
}
