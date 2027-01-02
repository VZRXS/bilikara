// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.res.AssetFileDescriptor
import android.database.Cursor
import android.net.Uri
import android.os.Build
import android.os.CancellationSignal
import android.os.OperationCanceledException
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import androidx.annotation.Keep
import org.json.JSONArray
import org.json.JSONObject
import java.util.concurrent.ExecutionException
import java.util.concurrent.FutureTask
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

/** Fixed words for Rust. Nothing that a provider says crosses this file. */
internal enum class LocalVideoFailure(val code: String) {
  CANCELLED("cancelled"), OFFLINE("offline"), PERMISSION_LOST("permission_lost"), UNSEEKABLE("unseekable"),
  NOT_DOWNLOADED("not_downloaded"), MISSING("missing"), READ("read"),
  // Only for the page. Rust never asks for what ends with these.
  TOO_MANY_PICKED("too_many_picked"), TOO_MANY_SOURCES("too_many_sources"), READ_TIMEOUT("read_timeout")
}

internal class LocalVideoException(val failure: LocalVideoFailure) : Exception()

/** One video or folder as a provider describes it. */
internal data class LocalVideoDocument(val authority: String, val id: String, val name: String, val mime: String,
  val size: Long?, val modified: Long?, val flags: Int) {
  fun issue(): LocalVideoFailure? = when {
    mime == Document.MIME_TYPE_DIR -> null
    flags and Document.FLAG_VIRTUAL_DOCUMENT != 0 -> LocalVideoFailure.UNSEEKABLE
    flags and FLAG_PARTIAL != 0 -> LocalVideoFailure.NOT_DOWNLOADED
    else -> null
  }

  fun json(): JSONObject = JSONObject().put("id", id).put("identity", identity(authority, id)).put("name", name)
    .put("directory", mime == Document.MIME_TYPE_DIR).put("size", size ?: JSONObject.NULL)
    .put("modified_ms", modified ?: JSONObject.NULL).put("issue", issue()?.code ?: JSONObject.NULL)

  companion object {
    // DocumentsContract.Document.FLAG_PARTIAL, a constant since API 29.
    private const val FLAG_PARTIAL = 1 shl 13
    fun identity(authority: String, id: String) = "$authority\u0000$id"
  }
}

/**
 * A provider can hold a call for ever and ignore its cancellation. Such a thread is left
 * behind, two at most, and the person gets an answer. Time in the background does not count.
 */
internal class LocalVideoDeadline(private val milliseconds: Long = 12_000) {
  private val free = Semaphore(2)

  fun <T> run(visible: () -> Boolean = { true }, retired: () -> Boolean = { false }, read: (CancellationSignal) -> T): T {
    if (!free.tryAcquire()) throw LocalVideoException(LocalVideoFailure.READ_TIMEOUT)
    val signal = CancellationSignal()
    val task = FutureTask { try { read(signal) } finally { free.release() } }
    try { Thread(task, "bilikara-local-video-read").apply { isDaemon = true }.start() }
    catch (failure: Throwable) { free.release(); throw failure }
    var left = TimeUnit.MILLISECONDS.toNanos(milliseconds)
    while (left > 0) {
      if (retired()) {
        signal.cancel()
        throw LocalVideoException(LocalVideoFailure.CANCELLED)
      }
      val began = System.nanoTime()
      try {
        return task.get(minOf(left, STEP), TimeUnit.NANOSECONDS)
      } catch (_: TimeoutException) {
        if (visible()) left -= System.nanoTime() - began
      } catch (failure: ExecutionException) {
        throw failure.cause ?: failure
      }
    }
    signal.cancel()
    throw LocalVideoException(LocalVideoFailure.READ_TIMEOUT)
  }
}

private const val STEP = 100_000_000L

/** Below Android 11 the system keeps 128 grants for an app, later 512, and drops the oldest without a word. */
internal fun localVideoGrantRoom(sdk: Int, kept: Int): Int = ((if (sdk < 30) 128 else 512) - kept).coerceAtLeast(0)

/** With room left a folder still fits, which takes one grant for all its videos. Without any, nothing does. */
internal fun localVideoGrantRefusal(room: Int, wanted: Int): LocalVideoFailure? = when {
  wanted <= room -> null
  room == 0 -> LocalVideoFailure.TOO_MANY_SOURCES
  else -> LocalVideoFailure.TOO_MANY_PICKED
}

/** Keep a grant through handoff and while Rust still owns an offer or a library entry. */
internal fun localVideoRelease(token: String, retained: Set<String>, handing: Set<String>) =
  token !in retained && token !in handing

/** Reads only what the person chose, through the grants of the system. Any thread except the main one. */
internal class LocalVideoDocuments(context: Context) {
  private val resolver: ContentResolver = context.contentResolver
  /** Taken for a selection that Rust has not answered yet. */
  private val handing = HashMap<String, Int>()

  private fun granted(token: String) =
    resolver.persistedUriPermissions.any { it.isReadPermission && it.uri.toString() == token }

  /** The storage went away, or the person took the grant back: that decides what they are asked to do. */
  private fun <T> guard(token: String, signal: CancellationSignal,
    denied: LocalVideoFailure = LocalVideoFailure.READ, selecting: Boolean = false, read: (Uri) -> T): T = try {
    read(Uri.parse(token))
  } catch (failure: LocalVideoException) {
    if (failure.failure != LocalVideoFailure.CANCELLED && !selecting && !granted(token)) throw LocalVideoException(LocalVideoFailure.PERMISSION_LOST)
    throw failure
  } catch (_: OperationCanceledException) {
    throw LocalVideoException(LocalVideoFailure.CANCELLED)
  } catch (failure: Exception) {
    throw LocalVideoException(when {
      signal.isCanceled -> LocalVideoFailure.CANCELLED
      !selecting && !granted(token) -> LocalVideoFailure.PERMISSION_LOST
      failure is SecurityException -> denied
      else -> LocalVideoFailure.READ
    })
  }

  private fun query(uri: Uri, signal: CancellationSignal): Cursor? = try {
    resolver.query(uri, COLUMNS, null, null, null, signal)
  } catch (_: IllegalArgumentException) {
    null // The provider no longer knows the document or its storage.
  }

  private fun row(cursor: Cursor, authority: String): LocalVideoDocument? {
    fun column(name: String) = cursor.getColumnIndex(name).takeIf { it >= 0 && !cursor.isNull(it) }
    val id = column(Document.COLUMN_DOCUMENT_ID)?.let(cursor::getString) ?: return null
    return LocalVideoDocument(authority, id,
      column(Document.COLUMN_DISPLAY_NAME)?.let(cursor::getString).orEmpty(),
      column(Document.COLUMN_MIME_TYPE)?.let(cursor::getString).orEmpty(),
      column(Document.COLUMN_SIZE)?.let(cursor::getLong)?.takeIf { it >= 0 },
      column(Document.COLUMN_LAST_MODIFIED)?.let(cursor::getLong)?.takeIf { it > 0 },
      column(Document.COLUMN_FLAGS)?.let(cursor::getInt) ?: 0)
  }

  private fun tree(uri: Uri) = DocumentsContract.isTreeUri(uri)
  private fun rootUri(uri: Uri) =
    if (tree(uri)) DocumentsContract.buildDocumentUriUsingTree(uri, DocumentsContract.getTreeDocumentId(uri)) else uri
  private fun uri(grant: Uri, id: String) =
    if (tree(grant)) DocumentsContract.buildDocumentUriUsingTree(grant, id) else grant

  private fun describe(uri: Uri, signal: CancellationSignal): LocalVideoDocument? =
    query(uri, signal)?.use { cursor -> if (cursor.moveToFirst()) row(cursor, uri.authority.orEmpty()) else null }

  // During selection only the temporary read permission exists. An empty provider
  // response then says nothing about revocation. A SecurityException still does.
  fun root(token: String, signal: CancellationSignal, selecting: Boolean = false): LocalVideoDocument =
    guard(token, signal, LocalVideoFailure.PERMISSION_LOST, selecting) { grant ->
      describe(rootUri(grant), signal) ?: throw LocalVideoException(LocalVideoFailure.OFFLINE)
    }

  fun stat(token: String, id: String, signal: CancellationSignal): LocalVideoDocument = guard(token, signal) { grant ->
    describe(uri(grant, id), signal) ?: gone(grant, signal)
  }

  /** One object is gone only if the folder that was chosen still answers. */
  private fun gone(grant: Uri, signal: CancellationSignal): Nothing = throw LocalVideoException(
    if (tree(grant) && describe(rootUri(grant), signal) != null) LocalVideoFailure.MISSING else LocalVideoFailure.OFFLINE)

  fun children(token: String, directory: String, signal: CancellationSignal): LocalVideoListing = guard(token, signal) { grant ->
    if (!tree(grant)) throw LocalVideoException(LocalVideoFailure.READ)
    val cursor = query(DocumentsContract.buildChildDocumentsUriUsingTree(grant, directory), signal) ?: gone(grant, signal)
    LocalVideoListing({ read -> guard(token, signal) { read() } }, cursor) { row(it, grant.authority.orEmpty()) }
  }

  /** Ownership of the descriptor passes to the caller with the returned number. */
  fun open(token: String, id: String, signal: CancellationSignal): LongArray = guard(token, signal) { grant ->
    val source: AssetFileDescriptor = try {
      resolver.openAssetFileDescriptor(uri(grant, id), "r", signal)
    } catch (_: java.io.FileNotFoundException) {
      if (describe(uri(grant, id), signal) == null) gone(grant, signal)
      null
    } ?: throw LocalVideoException(LocalVideoFailure.READ)
    source.use {
      // A provider may ignore the signal and still answer. That file is closed here.
      signal.throwIfCanceled()
      val offset = it.startOffset
      val length = it.declaredLength
      // Closing the wrapper afterwards leaves the detached number alone.
      longArrayOf(it.parcelFileDescriptor.detachFd().toLong(), offset, length)
    }
  }

  /**
   * Makes the choice last beyond a restart. All or nothing: a source that would
   * be gone the next time is worse than an answer that says so now.
   */
  fun take(uris: List<Uri>, lasting: Boolean): List<String> {
    if (!lasting) throw LocalVideoException(LocalVideoFailure.PERMISSION_LOST)
    synchronized(handing) {
      val known = resolver.persistedUriPermissions.map { it.uri }.toSet()
      localVideoGrantRefusal(localVideoGrantRoom(Build.VERSION.SDK_INT, known.size), uris.count { it !in known })
        ?.let { throw LocalVideoException(it) }
      val taken = ArrayList<String>()
      try {
        for (uri in uris) {
          resolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
          val token = uri.toString()
          handing[token] = (handing[token] ?: 0) + 1
          taken += token
        }
      } catch (_: SecurityException) {
        settled(taken)
        throw LocalVideoException(LocalVideoFailure.PERMISSION_LOST)
      }
      return taken
    }
  }

  fun settled(tokens: List<String>) = synchronized(handing) {
    for (token in tokens) {
      val left = (handing[token] ?: 1) - 1
      if (left > 0) handing[token] = left else handing.remove(token)
    }
  }

  fun retain(tokens: Set<String>) = synchronized(handing) {
    for (permission in resolver.persistedUriPermissions) {
      val token = permission.uri.toString()
      if (!permission.isReadPermission || !localVideoRelease(token, tokens, handing.keys)) continue
      try { resolver.releasePersistableUriPermission(permission.uri, Intent.FLAG_GRANT_READ_URI_PERMISSION) }
      catch (_: SecurityException) { }
    }
  }

  private companion object {
    val COLUMNS = arrayOf(Document.COLUMN_DOCUMENT_ID, Document.COLUMN_DISPLAY_NAME, Document.COLUMN_MIME_TYPE,
      Document.COLUMN_SIZE, Document.COLUMN_LAST_MODIFIED, Document.COLUMN_FLAGS)
  }
}

/** Pages of a folder. An end that the provider calls unfinished is a failure, never an end. */
@Keep
internal class LocalVideoListing(private val guard: ((() -> String?) -> String?), private val cursor: Cursor,
  private val row: (Cursor) -> LocalVideoDocument?) {
  @Keep
  fun next(): String? = guard {
    val page = JSONArray()
    while (page.length() < PAGE && cursor.moveToNext()) row(cursor)?.let { page.put(it.json()) }
    if (page.length() == 0) {
      val extras = cursor.extras
      if (extras?.getBoolean(DocumentsContract.EXTRA_LOADING) == true || extras?.getString(DocumentsContract.EXTRA_ERROR) != null) {
        throw LocalVideoException(LocalVideoFailure.READ)
      }
      null
    } else page.toString()
  }
  @Keep
  fun close() = cursor.close()
  private companion object { const val PAGE = 128 }
}
