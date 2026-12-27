// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

/** A missing document can be retried on return, or immediately after a foreground renderer loss. */
internal class RemoteDocumentRecovery(private val now: () -> Long) {
  var missing = false
  private var nextAttemptAt = 0L

  fun takeRetry(foreground: Boolean): Boolean {
    val time = now()
    if (!foreground || !missing || time < nextAttemptAt) return false
    missing = false
    nextAttemptAt = time + 60_000L
    return true
  }
}

/** Redirects share the original load deadline. A cancelled callback cannot
 * tear down the replacement page, even if it was already queued. */
internal class RemoteLoadDeadline(
  private val schedule: (Runnable, Long) -> Unit,
  private val remove: (Runnable) -> Unit
) {
  private var pending: Runnable? = null
  private var probe: Runnable? = null

  fun start(timeout: () -> Unit) {
    stopProbing() // A new document can share the deadline, never its predecessor's DOM result.
    if (pending != null) return
    val task = object : Runnable {
      override fun run() {
        if (pending !== this) return
        pending = null
        stopProbing()
        timeout()
      }
    }
    pending = task
    schedule(task, 12_000L)
  }

  fun watchDocument(check: ((Boolean) -> Unit) -> Unit, ready: () -> Unit) {
    stopProbing()
    if (pending == null) return
    val task = object : Runnable {
      override fun run() {
        if (probe !== this) return
        check { present ->
          if (probe === this) {
            if (present) {
              cancel()
              ready()
            } else schedule(this, 200L)
          }
        }
      }
    }
    probe = task
    task.run()
  }

  private fun stopProbing() {
    probe?.let(remove)
    probe = null
  }

  fun cancel() {
    stopProbing()
    pending?.let(remove)
    pending = null
  }
}
