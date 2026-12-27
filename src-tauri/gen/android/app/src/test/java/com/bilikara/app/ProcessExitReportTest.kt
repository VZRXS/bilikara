// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

class ProcessExitReportTest {
  private val pkg = "com.bilikara.app.alpha"

  private fun fields(report: org.json.JSONObject) =
    report.keys().asSequence().associateWith { report.get(it) }

  @Test fun releasesBeforeApi30ReportTheRecordUnavailable() {
    val report = ProcessExitReport.report(29, pkg, listOf(ProcessExitReport.Exit(pkg, 3, 0, 400, 1)), 10)
    assertEquals(mapOf("available" to false, "reason" to "api_unavailable"), fields(report))
  }

  @Test fun theLatestMainProcessExitIsReportedWithNamesAndNumbersOnly() {
    val exits = listOf(
      ProcessExitReport.Exit(pkg, 10, 0, 100, 1_000),
      ProcessExitReport.Exit(pkg, 3, 0, 400, 5_000),
      // The Remote handoff trampoline is a separate, later process.
      ProcessExitReport.Exit("$pkg:restart", 1, 0, 100, 9_000),
    )
    val report = ProcessExitReport.report(37, pkg, exits, 65_000)
    assertEquals(setOf("available", "reason", "reason_code", "status", "importance", "ended_ms_before_report"),
      report.keys().asSequence().toSet())
    assertEquals(true, report.getBoolean("available"))
    assertEquals("low_memory", report.getString("reason"))
    assertEquals(3, report.getInt("reason_code"))
    assertEquals("cached", report.getString("importance"))
    assertEquals(60_000L, report.getLong("ended_ms_before_report"))
  }

  @Test fun unknownValuesNoHistoryAndClockSkewStayBounded() {
    val future = ProcessExitReport.report(36, pkg, listOf(ProcessExitReport.Exit(pkg, 99, -9, 777, 5_000)), 1_000)
    assertEquals("unrecognized", future.getString("reason"))
    assertEquals("other", future.getString("importance"))
    assertEquals(-9, future.getInt("status"))
    assertEquals(0L, future.getLong("ended_ms_before_report"))
    for ((code, name) in listOf(14 to "freezer", 9 to "excessive_resource_usage", 11 to "user_stopped")) {
      assertEquals(name, ProcessExitReport.report(36, pkg, listOf(ProcessExitReport.Exit(pkg, code, 0, 125, 1)), 2)
        .getString("reason"))
    }
    assertEquals(mapOf("available" to true, "reason" to "none"),
      fields(ProcessExitReport.report(36, pkg, listOf(ProcessExitReport.Exit("other.app", 4, 0, 100, 1)), 2)))
  }
}
