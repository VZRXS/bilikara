package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteLoadDeadlineTest {
  @Test fun stalledLoadTimesOutAndRedirectOrStaleCallbackCannotExtendOrCancelRetry() {
    val timers = mutableListOf<Runnable>()
    val deadline = RemoteLoadDeadline({ task, delay ->
      assertEquals(12_000L, delay)
      timers.add(task)
    }, { timers.remove(it) })
    var errors = 0
    deadline.start { errors++ }
    val first = timers.single()
    deadline.start { fail("redirect restarted deadline") }
    assertEquals(1, timers.size)
    timers.removeAt(0).run()
    assertEquals(1, errors)
    deadline.start { errors++ }
    first.run()
    assertEquals(1, errors)
    val retry = timers.single()
    deadline.cancel()
    assertTrue(timers.isEmpty())
    retry.run()
    assertEquals(1, errors)
  }
}
