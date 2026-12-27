// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.io.File

/**
 * The Remote page's image inputs (photo library and, on LAN, the system camera)
 * without Android types. Every method runs on the main thread.
 *
 * Each library or camera launch takes its launcher's slot under its own request
 * id, and keeps it until that launcher's result has come back: a navigation
 * answers the page at once, but a request made while an earlier window is still
 * out is refused rather than given that window's late result. A result always
 * goes to the request that launched it, and only while that request's page
 * document is still the current one.
 */
internal class RemoteImageRequests<C : Any, U : Any>(private val io: Io<C, U>) {
  interface Io<C, U> {
    /** Answers the page's file chooser callback; null is "nothing chosen". */
    fun deliver(callback: C, result: U?)
    fun launchLibrary(): Boolean
    /** Asks for the camera permission; [answer] receives granted, refused (false)
     * or no usable camera (null). */
    fun requestCamera(answer: (Boolean?) -> Unit)
    /** A new private photo file owned by this Activity, and its shareable uri. */
    fun newCapture(): Pair<File, U>
    fun launchCamera(uri: U): Boolean
    /** A short notice that the library is used instead of the camera. */
    fun notice(refused: Boolean)
  }

  /** One launch of one launcher, for one chooser request. */
  class Launch<C : Any> internal constructor(val id: Long, internal val session: RemoteFileChooser.Session<C>)

  var document = 0L
    private set
  private val chooser = RemoteFileChooser<C>()
  private var nextId = 0L
  var library: Launch<C>? = null
    private set
  var camera: Launch<C>? = null
    private set
  private var capture: Pair<File, U>? = null

  /** The page's file chooser opened; [capture] selects the system camera path. */
  fun open(callback: C, capture: Boolean) {
    // A launcher still owned by an earlier request cannot be shared with this one.
    val session = if (library == null && camera == null) chooser.open(callback, document) else null
    if (session == null) { io.deliver(callback, null); return }
    if (capture) askCamera(session) else launchLibrary(session, notice = null)
  }

  private fun launchLibrary(session: RemoteFileChooser.Session<C>, notice: Boolean?) {
    if (!chooser.isCurrent(session, document)) return
    notice?.let(io::notice)
    val launch = Launch(++nextId, session)
    library = launch
    if (!runCatching { io.launchLibrary() }.getOrDefault(false)) {
      library = null
      chooser.take(session, document)?.let { io.deliver(it, null) }
    }
  }

  private fun askCamera(session: RemoteFileChooser.Session<C>) {
    io.requestCamera { granted ->
      // The permission answer belongs to this request of this page only.
      if (!chooser.isCurrent(session, document) || library != null || camera != null) return@requestCamera
      if (granted != true) { launchLibrary(session, notice = granted == false); return@requestCamera }
      val started = runCatching {
        deleteCapture()
        val created = io.newCapture()
        capture = created
        camera = Launch(++nextId, session)
        io.launchCamera(created.second)
      }.getOrDefault(false)
      if (!started) {
        camera = null
        deleteCapture()
        launchLibrary(session, notice = false)
      }
    }
  }

  /** The photo library returned [result] (already checked to be an image). */
  fun libraryResult(result: U?) {
    val launch = library ?: return
    library = null
    chooser.take(launch.session, document)?.let { io.deliver(it, result) }
  }

  /** The system camera returned; [taken] is whether it saved a photo. */
  fun cameraResult(taken: Boolean) {
    val launch = camera ?: return
    camera = null
    val photo = capture
    val callback = chooser.take(launch.session, document)
    // A photo for a page that has gone is never handed to another page.
    if (callback == null) { deleteCapture(); return }
    if (taken && photo != null && photo.first.length() > 0) io.deliver(callback, photo.second)
    else { deleteCapture(); io.deliver(callback, null) }
  }

  /** The page document changed (navigation, reload or a discarded page). */
  fun documentChanged() {
    document++
    chooser.end()?.let { io.deliver(it, null) }
    // A camera still out keeps its file until its own result removes it.
    if (camera == null) deleteCapture()
  }

  /** The Activity ends: nothing more will be delivered here. */
  fun destroyed() {
    documentChanged()
    deleteCapture()
  }

  private fun deleteCapture() {
    capture?.first?.delete()
    capture = null
  }
}
