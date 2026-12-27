// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

/** Runs on the UI thread. The renderer can consume Back, but cannot block native navigation indefinitely. */
internal class HostBackRequest(
  private val schedule: (Runnable, Long) -> Unit,
  private val remove: (Runnable) -> Unit
) {
  private var sequence = 0L
  private var timeout: Runnable? = null

  fun ask(evaluate: ((String?) -> Unit) -> Unit, onUnhandled: () -> Unit) {
    if (timeout != null) return
    val request = ++sequence
    fun finish(result: String?) {
      val timer = timeout ?: return
      if (request != sequence) return
      timeout = null
      remove(timer)
      if (result != "true") onUnhandled()
    }
    val timer = Runnable { finish(null) }
    timeout = timer
    schedule(timer, 1_000L)
    evaluate(::finish)
  }
}
