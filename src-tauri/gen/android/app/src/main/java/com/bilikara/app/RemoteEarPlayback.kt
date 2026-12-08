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
  val playing get() = signal == "playing"
  val paused get() = signal == "paused"

  fun observe(value: String, foreground: Boolean) {
    if (value != "off" && value != "waiting" && value != "playing" && value != "paused") return
    if (stopping && value != "off") return
    if (value == "off") stopping = false
    val previous = signal
    signal = value
    when {
      value == "off" -> release()
      ticket == null && playing && foreground -> {
        ticket = UUID.randomUUID().toString()
        changed(this)
      }
      ticket != null && value != previous -> changed(this)
    }
  }

  fun foregrounded() = observe(signal, true)

  fun mediaKey(expected: String, play: Boolean) {
    if (expected == ticket) sendToPage(if (play) "play" else "pause")
  }

  fun stop(expected: String?) {
    if (expected == null || ticket != expected) return
    stopping = true
    signal = "waiting"
    release()
    sendToPage("stop")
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
