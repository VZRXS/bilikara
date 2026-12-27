// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

class PlatformEnvironmentTest {
  private val pkg = "com.bilikara.app.alpha"

  /** A counting fake of the system exit history. */
  private class History(private val exits: List<ProcessExitReport.Exit> = emptyList(),
    private val refuse: Boolean = false) : ProcessExitReport.History {
    var queries = 0
    var asked: Pair<String, Int>? = null
    override fun recent(packageName: String, max: Int): List<ProcessExitReport.Exit> {
      queries += 1
      asked = packageName to max
      if (refuse) throw SecurityException("refused")
      return exits
    }
  }

  private fun environment(sdk: Int, history: ProcessExitReport.History) =
    PlatformEnvironment(sdk, { pkg }, history, { JSONObject().put("sdk", sdk).put("diagnostics_export", true) }, { 65_000L })

  private fun fields(report: JSONObject) = report.keys().asSequence().associateWith { report.get(it) }

  @Test fun capabilityProbesAndUpdateChecksNeverQueryTheExitHistory() {
    val history = History(listOf(ProcessExitReport.Exit(pkg, 3, 0, 400, 5_000)))
    val platform = environment(36, history)
    repeat(3) {
      val facts = platform.environment()
      assertFalse(facts.has("previous_exit"))
      assertTrue(facts.getBoolean("diagnostics_export"))
    }
    assertEquals(0, history.queries)
    // Only the export asks, for this App's package and a bounded count.
    val exit = platform.previousExit()
    assertEquals(1, history.queries)
    assertEquals(pkg to 8, history.asked)
    assertEquals("low_memory", exit.getString("reason"))
    assertEquals(60_000L, exit.getLong("ended_ms_before_report"))
  }

  @Test fun constructionAndTheLightEnvironmentNeverReadThePackageName() {
    // An unattached Activity throws from packageName (MainActivity field init).
    var reads = 0
    val platform = PlatformEnvironment(36, { reads += 1; throw NullPointerException("unattached") }, History(),
      { JSONObject().put("sdk", 36) })
    platform.environment()
    assertEquals(0, reads)
  }

  @Test fun beforeApi30TheSystemHistoryIsNeverQueried() {
    val history = History(listOf(ProcessExitReport.Exit(pkg, 3, 0, 400, 5_000)))
    assertEquals(mapOf("available" to false, "reason" to "api_unavailable"), fields(environment(29, history).previousExit()))
    assertEquals(0, history.queries)
  }

  @Test fun aRefusedQueryIsReportedRatherThanAnEmptyHistory() {
    val history = History(refuse = true)
    assertEquals(mapOf("available" to false, "reason" to "query_failed"), fields(environment(31, history).previousExit()))
    assertEquals(1, history.queries)
    assertEquals(mapOf("available" to true, "reason" to "none"), fields(environment(31, History()).previousExit()))
  }
}
