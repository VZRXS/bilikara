package com.bilikara.app

/** Redirects share the original load deadline. A cancelled callback cannot
 * tear down the replacement page, even if it was already queued. */
internal class RemoteLoadDeadline(
  private val schedule: (Runnable, Long) -> Unit,
  private val remove: (Runnable) -> Unit
) {
  private var pending: Runnable? = null

  fun start(timeout: () -> Unit) {
    if (pending != null) return
    val task = object : Runnable {
      override fun run() {
        if (pending !== this) return
        pending = null
        timeout()
      }
    }
    pending = task
    schedule(task, 12_000L)
  }

  fun cancel() {
    pending?.let(remove)
    pending = null
  }
}
