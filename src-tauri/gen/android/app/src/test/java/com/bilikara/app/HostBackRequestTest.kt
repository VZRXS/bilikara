// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class HostBackRequestTest {
  private val timers = mutableListOf<Runnable>()
  private val request = HostBackRequest({ task, delay ->
    assertEquals(1_000L, delay)
    timers.add(task)
  }, { timers.remove(it) })
  private val replies = mutableListOf<(String?) -> Unit>()
  private var navigations = 0

  private fun press() = request.ask({ replies.add(it) }) { navigations++ }

  @Test fun onlyAnExplicitBooleanTrueConsumesBack() {
    for (result in listOf("true", "false", "null", null, "\"true\"", "0")) {
      val before = navigations
      press()
      val timer = timers.single()
      replies.last()(result)
      timer.run()
      replies.last()("false")
      assertEquals(if (result == "true") before else before + 1, navigations)
      assertTrue(timers.isEmpty())
    }
  }

  @Test fun timeoutForwardsOnceAndLateRepliesCannotFinishANewerPress() {
    press()
    press()
    val lateReply = replies.single()
    val expired = timers.single()
    expired.run()
    assertEquals(1, navigations)
    press()
    val nextTimer = timers.single()
    lateReply("false")
    lateReply("true")
    expired.run()
    assertSame(nextTimer, timers.single())
    assertEquals(1, navigations)
    replies.last()("false")
    assertEquals(2, navigations)
    assertTrue(timers.isEmpty())
  }
}
