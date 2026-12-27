// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.io.File
import java.io.InputStream
import java.io.OutputStream

/**
 * The one LAN Remote history export of a Remote Activity, as a state machine
 * without Android types. Every method runs on the main thread; [Io.worker]
 * bodies run elsewhere and report back through [Io.main].
 *
 * - The export slot stays held until the job's own worker has exited and its
 *   own system save window has returned, so a cancelled job can never overlap
 *   the next one.
 * - A save window result belongs only to the job that opened that window. Any
 *   other result (including one restored into a recreated Activity) is ignored:
 *   nothing is written to it and nothing is deleted.
 * - The document is checked and written through one open, non-truncating
 *   descriptor: its size comes from that descriptor, and only an empty document
 *   is written. A document with content, or one whose size cannot be confirmed,
 *   is left untouched; nothing is ever deleted.
 * - Cancelling stops the download or the write at the next chunk and replies
 *   once the work has stopped. A cancel before the open opens nothing; one that
 *   arrives during the open writes nothing; one during the write truncates the
 *   document back to the empty state it was found in.
 * - Cancelling with the save window open releases the prepared file at once: an
 *   Activity destroyed meanwhile may never receive the window's result.
 */
internal class RemoteExportJobs<T : Any>(private val io: Io<T>) {
  interface Io<T> {
    fun worker(body: () -> Unit)
    fun main(body: () -> Unit)
    /** A new private temporary file, owned by exactly one job. */
    fun createTemp(): File
    /** Writes the Host's export into [file], checking [cancelled] between
     * chunks; returns the checked (mime, file name). Throws [RemoteExportRefusal]
     * for a Host refusal and anything else for other failures. */
    fun download(request: ExportRequest, file: File, cancelled: () -> Boolean): Pair<String, String>
    /** Interrupts a download that may be blocked in a read. */
    fun abortDownload()
    /** Opens the system save window; false when it cannot be opened. */
    fun openSaveWindow(mime: String, name: String): Boolean
    /** Opens [target] for reading and writing without truncating it, or null.
     * Throws [RemoteExportUnverifiable] when the provider refuses such an open,
     * so the document cannot be checked before writing. */
    fun openTarget(target: T): Target?
  }

  /** One open, non-truncating descriptor of the chosen document. */
  interface Target : java.io.Closeable {
    /** The size of this open document, or null when it cannot be known. */
    fun size(): Long?
    /** Writes from the start of the document; closing the target closes it. */
    fun output(): OutputStream
    fun truncate(length: Long)
  }

  enum class Phase { PREPARING, SAVE_WINDOW, SAVING }

  class Job internal constructor(val request: ExportRequest, val document: Long, internal val reply: (String) -> Unit) {
    @Volatile var cancelled = false
      internal set
    var phase = Phase.PREPARING
      internal set
    internal var silent = false
    internal var file: File? = null
  }

  var active: Job? = null
    private set
  private var window: Job? = null

  fun start(request: ExportRequest, document: Long, reply: (String) -> Unit) {
    if (active != null) { reply(RemoteExportPolicy.reply(request.id, "failed", "busy")); return }
    val job = Job(request, document, reply)
    active = job
    io.worker {
      var file: File? = null
      var result: Pair<String, String>? = null
      var code = "failed"
      var message = ""
      try {
        if (!job.cancelled) {
          file = io.createTemp()
          result = io.download(request, file) { job.cancelled }
        }
      } catch (refusal: RemoteExportRefusal) {
        code = "host"
        message = refusal.message.orEmpty()
      } catch (_: Exception) {
      }
      if (result == null || job.cancelled) {
        file?.delete()
        file = null
      }
      val prepared = file
      val meta = result
      io.main { prepared(job, prepared, meta, code, message) }
    }
  }

  private fun prepared(job: Job, file: File?, meta: Pair<String, String>?, code: String, message: String) {
    if (active !== job) { file?.delete(); return }
    if (job.cancelled) { file?.delete(); end(job, "cancelled"); return }
    if (file == null || meta == null) { end(job, "failed", code, message); return }
    job.file = file
    job.phase = Phase.SAVE_WINDOW
    window = job
    if (!io.openSaveWindow(meta.first, meta.second)) {
      window = null
      end(job, "failed", "picker")
    }
  }

  /** The system save window returned; [target] is null when it was dismissed. */
  fun saveWindowResult(target: T?) {
    val job = window
    window = null
    // Not a window this machine opened: claim nothing, touch nothing.
    if (job == null || active !== job) return
    val file = job.file
    if (job.cancelled || job.phase != Phase.SAVE_WINDOW || file == null || target == null) { end(job, "cancelled"); return }
    job.phase = Phase.SAVING
    io.worker {
      // Any failure of the save, including closing the document, still ends the
      // export exactly once; a failed close never counts as a save.
      val (status, code) = try {
        save(job, file, target)
      } catch (_: Exception) {
        if (job.cancelled) "cancelled" to "" else "failed" to "save"
      }
      io.main { end(job, status, code) }
    }
  }

  private fun save(job: Job, file: File, target: T): Pair<String, String> {
    if (job.cancelled) return "cancelled" to ""
    if (!file.canRead()) return "failed" to "save"
    val document = try {
      io.openTarget(target)
    } catch (_: RemoteExportUnverifiable) {
      return if (job.cancelled) "cancelled" to "" else "failed" to "unverifiable"
    } catch (_: Exception) {
      null
    } ?: return (if (job.cancelled) "cancelled" else "failed") to (if (job.cancelled) "" else "save")
    document.use { open ->
      // A cancel that arrived while the document was being opened writes nothing.
      if (job.cancelled) return "cancelled" to ""
      val size = runCatching { open.size() }.getOrNull()
      // Never an existing document's content, and never a guess: only a size
      // of exactly 0 is written.
      if (size == null || size < 0L) return "failed" to "unverifiable"
      if (size > 0L) return "failed" to "target"
      val output = CountingOutputStream(open.output())
      return try {
        val complete = file.inputStream().use { copyUnlessCancelled(it, output, Long.MAX_VALUE) { job.cancelled } }
        output.flush()
        if (complete) {
          open.truncate(output.count)
          "saved" to ""
        } else {
          // Back to the empty document it was found as.
          runCatching { open.truncate(0) }
          "cancelled" to ""
        }
      } catch (_: Exception) {
        runCatching { open.truncate(0) }
        (if (job.cancelled) "cancelled" else "failed") to (if (job.cancelled) "" else "save")
      }
    }
  }

  /** The page cancelled its export. The reply follows once its work has stopped. */
  fun cancel(id: String, document: Long) {
    val job = active ?: return
    if (job.request.id != id || job.document != document || job.cancelled) return
    stop(job)
  }

  /** The page is gone (navigation, error page, exit or destroy): stop without a reply. */
  fun discard() {
    val job = active ?: return
    job.silent = true
    if (!job.cancelled) stop(job)
  }

  private fun stop(job: Job) {
    job.cancelled = true
    when (job.phase) {
      Phase.PREPARING -> io.abortDownload()
      // The window stays this job's until its result returns, but its file is
      // released now: a destroyed Activity may never receive that result.
      Phase.SAVE_WINDOW -> { job.file?.delete(); job.file = null }
      Phase.SAVING -> {}
    }
  }

  private fun end(job: Job, status: String, code: String = "", message: String = "") {
    if (active !== job) return
    active = null
    job.file?.delete()
    job.file = null
    if (!job.silent) job.reply(RemoteExportPolicy.reply(job.request.id, status, code, message))
  }
}

/** Counts the bytes that actually reached the document. */
internal class CountingOutputStream(private val out: OutputStream) : OutputStream() {
  @Volatile var count = 0L
    private set
  override fun write(b: Int) { out.write(b); count++ }
  override fun write(b: ByteArray, off: Int, len: Int) { out.write(b, off, len); count += len }
  override fun flush() = out.flush()
  override fun close() = out.close()
}

/** The provider cannot open the chosen document for a checked, non-truncating write. */
internal class RemoteExportUnverifiable : Exception()

/** A Host refusal of the export; its message is the Host's own bounded text. */
internal class RemoteExportRefusal(message: String) : Exception(message)

/** Copies in 64 KiB chunks, checking [cancelled] before each one. Returns false
 * when cancelled; throws when more than [limit] bytes arrive. */
internal fun copyUnlessCancelled(input: InputStream, output: OutputStream, limit: Long, cancelled: () -> Boolean): Boolean {
  val buffer = ByteArray(64 * 1024)
  var total = 0L
  while (true) {
    if (cancelled()) return false
    val count = input.read(buffer)
    if (count < 0) return true
    total += count
    require(total <= limit) { "Export too large" }
    output.write(buffer, 0, count)
  }
}
