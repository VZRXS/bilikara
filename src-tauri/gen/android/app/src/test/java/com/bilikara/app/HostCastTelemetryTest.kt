// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import com.bilikara.app.HostCastCompositor.Telemetry
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.Semaphore
import java.util.concurrent.atomic.AtomicInteger

class HostCastTelemetryTest {
  private var now = 0L
  private val telemetry = Telemetry { now }

  private fun samples(facts: LongArray) = facts.drop(Telemetry.TOTALS + 1)

  @Test fun samplesAreHandedOverOnceAndTotalsStay() {
    now = 5_000_000
    telemetry.mark(Telemetry.CONFIGURED)
    telemetry.sample(Telemetry.STAGE_COMPOSE, 2_000_000)
    telemetry.add(Telemetry.HELD)
    val facts = telemetry.take()
    assertEquals(5_000, facts[Telemetry.CONFIGURED])
    assertEquals(1, facts[Telemetry.HELD])
    // Stage, the startup bit, then microseconds: the layout Rust unpacks.
    assertEquals(listOf(5L shl 40 or (1L shl 32) or 3_000L), samples(facts))
    val again = telemetry.take()
    assertTrue(samples(again).isEmpty())
    assertEquals(1, again[Telemetry.HELD])
  }

  @Test fun encodingRunsFromSubmissionToOutputAndCountsTheQueue() {
    for (frame in 0 until 3) {
      now = frame * 1_000_000L
      telemetry.submitted(frame * 33_333L)
    }
    now = 10_000_000
    // The codec returned the second picture's time rounded by a microsecond.
    telemetry.encoded(33_334)
    telemetry.encoded(999_999)
    val facts = telemetry.take()
    assertEquals(3, facts[Telemetry.FRAMES])
    assertEquals(2, facts[Telemetry.PACKETS])
    assertEquals(3, facts[Telemetry.QUEUE_MAX])
    assertEquals(listOf(9_000L), samples(facts).map { it and 0xffff_ffffL })
  }

  @Test fun startupEndsAfterTheFirstSecondAndTheBufferIsBounded() {
    repeat(Telemetry.STARTUP_FRAMES + 1) { telemetry.submitted(it.toLong()) }
    repeat(5_000) { telemetry.sample(Telemetry.STAGE_SUBMIT, now) }
    val facts = telemetry.take()
    assertEquals(0L, samples(facts).first() shr 32 and 1)
    assertEquals(5_000L, facts[Telemetry.TOTALS] + samples(facts).size)
    assertTrue(facts[Telemetry.TOTALS] > 0)
  }

  @Test fun copiesAndNewestTimesAreCumulative() {
    telemetry.copied(100)
    telemetry.copied(117)
    telemetry.set(Telemetry.DECODED_PTS, 66_666)
    telemetry.submitted(33_333)
    telemetry.submitted(66_666)
    repeat(2) {
      val facts = telemetry.take()
      assertEquals(2, facts[Telemetry.ENCODED_COPIES])
      assertEquals(217, facts[Telemetry.ENCODED_BYTES])
      assertEquals(66_666, facts[Telemetry.DECODED_PTS])
      assertEquals(66_666, facts[Telemetry.SENT_PTS])
      assertEquals(0, facts[Telemetry.UPLOADS])
    }
  }

  @Test fun failuresNameTheSideAndKeepAnExistingReason() {
    val refused = HostCastCompositor.codecFailure(IllegalArgumentException("size"), "encoder", "c2.vendor", false)
    assertEquals("codec-failure|initialization|encoder|c2.vendor|size", refused.message)
    val running = HostCastCompositor.codecFailure(IllegalStateException(), "decoder", "c2.vendor", true)
    assertEquals("codec-failure|backend|decoder|c2.vendor|IllegalStateException", running.message)
    assertSame(running, HostCastCompositor.codecFailure(running, "encoder", "other", false))
  }

  @Test fun aThreadStuckOnACodecEndsOnceItsCodecsAreReleased() {
    fun parked(on: Semaphore) = Thread { on.acquireUninterruptibly() }.apply { isDaemon = true; start() }
    val picture = Semaphore(0)
    val hangs = { Semaphore(0).acquireUninterruptibly() }
    // One hanging release keeps neither the others nor the caller.
    assertTrue(HostCastCompositor.end(parked(picture), listOf(hangs, { picture.release() }), 50, 5_000))
    val began = System.nanoTime()
    assertFalse(HostCastCompositor.end(parked(Semaphore(0)), listOf(hangs), 50, 200))
    assertTrue(System.nanoTime() - began < 5_000_000_000)
    // An ordinary end, or a card that never started, releases nothing from outside.
    val released = AtomicInteger()
    val touch = listOf({ released.incrementAndGet(); Unit })
    assertTrue(HostCastCompositor.end(Thread { }.apply { start() }, touch))
    assertTrue(HostCastCompositor.end(Thread { }, touch))
    assertEquals(0, released.get())
  }
}
