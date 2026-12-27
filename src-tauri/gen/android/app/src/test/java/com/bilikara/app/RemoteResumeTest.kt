// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class RemoteResumeTest {
  @Test fun acceptsTheStableQueueItemAndVariantWithAnOptionalBoundedPosition() {
    assertEquals(RemoteResume("55659489f213", "p1_original", 83.25),
      RemoteResume.validated("55659489f213", "p1_original", 83.25))
    // JSON numbers may arrive as Integer or Long.
    assertEquals(83.0, RemoteResume.validated("a", "b", 83)!!.currentTime!!, 0.0)
    assertEquals(0.0, RemoteResume.validated("a", "b", 0L)!!.currentTime!!, 0.0)
    assertNull(RemoteResume.validated("a", "b", null)!!.currentTime)
    assertNotNull(RemoteResume.validated("a", "b", 86_400.0))
  }

  @Test fun rejectsMissingUnsafeUnboundedOrMistypedFacts() {
    for (time in listOf(-0.5, 86_400.5, Double.NaN, Double.POSITIVE_INFINITY)) {
      assertNull(time.toString(), RemoteResume.validated("a", "b", time))
    }
    for (bad in listOf("", "a b", "a/../b", "a\nb", "x".repeat(129), "曲")) {
      assertNull(bad, RemoteResume.validated(bad, "b", 1.0))
      assertNull(bad, RemoteResume.validated("a", bad, 1.0))
    }
    // Strict JSON types: a numeric identity or a string time is not coerced.
    assertNull(RemoteResume.validated(7, "b", 1.0))
    assertNull(RemoteResume.validated("a", true, 1.0))
    assertNull(RemoteResume.validated("a", "b", "83.25"))
    assertNull(RemoteResume.validated(null, "b", 1.0))
    assertNull(RemoteResume.validated("a", null, 1.0))
  }

  @Test fun storageKeysClearTheCurrentAndRetiredHintFields() {
    assertEquals(listOf("pausedVariant", "pausedTime", "pausedIncarnation"), RemoteResume.keys)
  }
}
