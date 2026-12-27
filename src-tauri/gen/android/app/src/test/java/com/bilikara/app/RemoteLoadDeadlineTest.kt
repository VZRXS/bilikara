// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteLoadDeadlineTest {
  @Test fun rendererLossRetriesOnceOnReturnAndDoesNotLoopOnFailure() {
    var now = 0L
    val recovery = RemoteDocumentRecovery { now }
    assertFalse(recovery.takeRetry(true))
    recovery.missing = true
    assertFalse(recovery.takeRetry(false))
    assertTrue(recovery.takeRetry(true))
    assertFalse(recovery.takeRetry(true))
    recovery.missing = true
    now = 59_999L
    assertFalse(recovery.takeRetry(true))
    now++
    assertTrue(recovery.takeRetry(true))
  }
  private class Clock {
    var now = 0L
    val tasks = mutableMapOf<Runnable, Long>()
    val deadline = RemoteLoadDeadline({ task, delay -> tasks[task] = now + delay }, { tasks.remove(it) })

    fun advance(to: Long) {
      while (true) {
        val next = tasks.minByOrNull { it.value } ?: break
        if (next.value > to) break
        now = next.value
        tasks.remove(next.key)
        next.key.run()
      }
      now = to
    }
  }

  @Test fun formsInsertedAfterPageFinishedSurviveTheLoadDeadline() {
    for (delay in listOf(60L, 2_000L, 10_000L)) {
      val clock = Clock()
      clock.deadline.start { fail("interactive form was replaced at ${clock.now}, delay=$delay") }
      clock.advance(211)
      val insertion = clock.now + delay
      var detected = 0
      clock.deadline.watchDocument({ result -> result(clock.now >= insertion) }, { detected++ })
      assertEquals(0, detected)
      clock.advance(12_001)
      assertEquals(1, detected)
      assertTrue(clock.tasks.isEmpty())
    }
  }

  @Test fun neitherAnUnreachableDocumentNorABlankSuccessfulLoadExtendsTheDeadline() {
    for (loaded in listOf(false, true)) {
      val clock = Clock()
      var errors = 0
      clock.deadline.start { assertEquals(12_000L, clock.now); errors++ }
      if (loaded) clock.deadline.watchDocument({ it(false) }, { fail("blank document") })
      clock.advance(11_999)
      assertEquals(0, errors)
      clock.advance(12_000)
      assertEquals(1, errors)
      assertTrue(clock.tasks.isEmpty())
    }
  }

  @Test fun redirectAndHandshakeInvalidateInFlightDomProbes() {
    val clock = Clock()
    clock.deadline.start { fail("authorized room timed out") }
    lateinit var reply: (Boolean) -> Unit
    clock.deadline.watchDocument({ reply = it }, { fail("old document won") })
    clock.deadline.start { fail("redirect extended the original deadline") }
    reply(true)
    assertEquals(listOf(12_000L), clock.tasks.values.toList())
    clock.deadline.watchDocument({ reply = it }, { fail("late probe claimed the header") })
    clock.deadline.cancel()
    reply(false)
    assertTrue(clock.tasks.isEmpty())
  }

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
