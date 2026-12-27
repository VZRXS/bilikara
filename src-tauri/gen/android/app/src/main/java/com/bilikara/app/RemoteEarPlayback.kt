// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.util.UUID

/** Main-thread, document-scoped ownership of background playback. A track change
 * can temporarily mute the element while WebView is already in the background. */
internal class RemoteEarPlayback(
  private val changed: (RemoteEarPlayback) -> Unit,
  private val sendToPage: (String) -> Unit,
) {
  var ticket: String? = null
    private set
  private var signal = "off"
  private var stopping = false
  // Background keep-alive was refused or ended by the system: keep listening in
  // the foreground and try again only when the Activity next resumes.
  private var keepAliveLost = false
  val playing get() = signal == "playing"
  val paused get() = signal == "paused"

  fun observe(value: String, foreground: Boolean) {
    if (value != "off" && value != "waiting" && value != "playing" && value != "paused") return
    if (stopping && value != "off") return
    if (value == "off") {
      stopping = false
      keepAliveLost = false
    }
    val previous = signal
    signal = value
    when {
      value == "off" -> release()
      ticket == null && playing && foreground && !keepAliveLost -> {
        ticket = UUID.randomUUID().toString()
        changed(this)
      }
      ticket != null && value != previous -> changed(this)
    }
  }

  fun foregrounded() {
    keepAliveLost = false
    observe(signal, true)
  }

  fun mediaKey(expected: String, play: Boolean) {
    if (expected == ticket) sendToPage(if (play) "play" else "pause")
  }

  /** A user stop (notification, media session or task removal): the page turns
   * its ear monitor off. */
  fun stop(expected: String?) {
    if (expected == null || ticket != expected) return
    stopping = true
    signal = "waiting"
    release()
    sendToPage("stop")
  }

  /** The keep-alive service could not start or the system ended it. Only the
   * background lease is released; the page keeps listening, as in a browser. */
  fun lost(expected: String?) {
    if (expected == null || ticket != expected) return
    keepAliveLost = true
    release()
  }

  private fun release() {
    if (ticket == null) return
    ticket = null
    changed(this)
  }
}

/** Android implements the deadline with a non-reference-counted partial wake lock. */
internal class RemoteEarWake(private val hold: (Long?) -> Unit, private val release: () -> Unit) {
  private var mode: String? = null
  fun update(page: RemoteEarPlayback) {
    val next = when {
      page.ticket == null || page.paused -> null
      page.playing -> "playing"
      else -> "waiting"
    }
    if (next == mode) return
    mode = next
    when (next) {
      "playing" -> hold(null)
      "waiting" -> hold(10 * 60_000L)
      else -> release()
    }
  }
  fun clear() {
    mode = null
    release()
  }
}
