// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

/**
 * The file chooser request of one Remote document. A navigation, a new page or
 * the Activity's end ends it, and every asynchronous step (camera permission,
 * system camera, photo library) carries its session: a step whose session is no
 * longer current, or that belongs to an earlier document, delivers nothing.
 */
internal class RemoteFileChooser<C : Any> {
  class Session<C : Any> internal constructor(internal val callback: C, val document: Long)

  private var current: Session<C>? = null

  /** A new request, or null while another one is still open. */
  fun open(callback: C, document: Long): Session<C>? =
    if (current != null) null else Session(callback, document).also { current = it }

  fun isCurrent(session: Session<C>, document: Long) = current === session && session.document == document

  /** Ends [session] and returns its callback for its single delivery, or null
   * when that session already ended or belongs to another document. */
  fun take(session: Session<C>, document: Long): C? {
    if (!isCurrent(session, document)) return null
    current = null
    return session.callback
  }

  /** The document changed or the Activity ends: returns the open callback, if
   * any, so it can be answered with nothing. */
  fun end(): C? = current?.also { current = null }?.callback
}
