// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.Activity
import android.content.Context
import android.net.Uri
import android.os.CancellationSignal
import android.provider.DocumentsContract
import androidx.annotation.Keep
import org.json.JSONObject
import java.util.concurrent.ConcurrentHashMap

/** Fixed JNI entry points of `android_local_video.rs`. Holds the application, never an Activity. */
@Keep
internal object HostLocalVideoSource {
  @Volatile private var documents: LocalVideoDocuments? = null
  private val signals = ConcurrentHashMap<Long, CancellationSignal>()

  @JvmStatic fun initialize(activity: Activity) = read(activity.applicationContext)
  fun read(context: Context) { documents = LocalVideoDocuments(context) }
  fun documents(): LocalVideoDocuments? = documents

  private fun <T> run(call: Long, read: LocalVideoDocuments.(CancellationSignal) -> T): T {
    val source = documents ?: throw LocalVideoException(LocalVideoFailure.READ)
    val signal = signals.getOrPut(call) { CancellationSignal() }
    return source.read(signal)
  }
  private fun answer(call: Long, read: LocalVideoDocuments.(CancellationSignal) -> LocalVideoDocument): String = try {
    run(call, read).json().toString()
  } catch (failure: LocalVideoException) {
    JSONObject().put("failure", failure.failure.code).toString()
  }

  /** Rust gives every call a number, so that another thread can end it. */
  @JvmStatic fun cancel(call: Long) { signals.getOrPut(call) { CancellationSignal() }.cancel() }
  @JvmStatic fun done(call: Long) { signals.remove(call) }

  @JvmStatic fun root(call: Long, token: String): String = answer(call) { root(token, it) }
  @JvmStatic fun stat(call: Long, token: String, id: String): String = answer(call) { stat(token, id, it) }

  /** A listing, or the word for why there is none. */
  @JvmStatic fun children(call: Long, token: String, directory: String): Any = try {
    run(call) { children(token, directory, it) }
  } catch (failure: LocalVideoException) { failure.failure.code }

  @JvmStatic fun next(listing: Any): String = try {
    (listing as LocalVideoListing).next().orEmpty()
  } catch (failure: LocalVideoException) { failure.failure.code }

  @JvmStatic fun close(listing: Any) = (listing as LocalVideoListing).close()

  /** Descriptor, offset and length, or the word for why there is none. */
  @JvmStatic fun open(call: Long, token: String, id: String): Any = try {
    run(call) { open(token, id, it) }
  } catch (failure: LocalVideoException) { failure.failure.code }

  /** Only the Runtime's exchange of a live offer can request lasting access. */
  @JvmStatic fun persist(token: String): Boolean {
    val source = documents ?: return false
    return try {
      source.settled(source.take(listOf(Uri.parse(token)), true))
      true
    } catch (_: LocalVideoException) { false }
  }

  @JvmStatic fun retain(tokens: Array<String>) { documents?.retain(tokens.toSet()) }

  /** Whether a file the person chose to overwrite is one of their videos. */
  fun original(context: Context, uri: Uri): Boolean {
    // A new document has nothing to lose. Diagnostics can be saved also while the records are damaged.
    val empty = try { context.contentResolver.openFileDescriptor(uri, "r")?.use { it.statSize == 0L } == true }
      catch (_: Exception) { false }
    if (empty) return false
    val id = try { DocumentsContract.getDocumentId(uri) } catch (_: IllegalArgumentException) { return false }
    return nativeOriginal(LocalVideoDocument.identity(uri.authority.orEmpty(), id))
  }

  /** The picker answers `{"ok":true,"data":…}` or `{"ok":false,"code":…}` and blocks. */
  @JvmStatic external fun nativePick(tree: Boolean, picked: String): String
  @JvmStatic external fun nativeRetireOffers()
  @JvmStatic external fun nativeSettle()
  @JvmStatic external fun nativeForeground(on: Boolean)
  @JvmStatic external fun nativeOriginal(identity: String): Boolean
}
