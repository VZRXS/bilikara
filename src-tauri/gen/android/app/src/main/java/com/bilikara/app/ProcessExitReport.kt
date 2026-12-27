// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.json.JSONObject

/** Why this App's previous main process ended, for the diagnostics export.
 * Only enumerated names and numbers: never the system description, process
 * name or any other text. API 30+ provides ApplicationExitInfo; earlier
 * releases report the record as unavailable. */
internal object ProcessExitReport {
  const val MIN_SDK = 30

  /** The platform facts of one historical exit (ApplicationExitInfo). */
  data class Exit(val processName: String, val reason: Int, val status: Int, val importance: Int, val timestamp: Long)

  /** The recent exits of a package (the system history in the App; a fake in tests). */
  fun interface History {
    fun recent(packageName: String, max: Int): List<Exit>
  }

  /** The report for a diagnostics export. Before API 30 the history is never
   * queried; a refused query is reported as query_failed, not as no history. */
  fun query(sdk: Int, packageName: String, history: History, now: Long): JSONObject {
    if (sdk < MIN_SDK) return unavailable("api_unavailable")
    val exits = try { history.recent(packageName, 8) } catch (_: Exception) { return unavailable("query_failed") }
    return report(sdk, packageName, exits, now)
  }

  private fun unavailable(reason: String) = JSONObject().put("available", false).put("reason", reason)

  // ApplicationExitInfo.REASON_* constants (stable public API values).
  private val reasons = mapOf(
    0 to "unknown", 1 to "exit_self", 2 to "signaled", 3 to "low_memory", 4 to "crash",
    5 to "crash_native", 6 to "anr", 7 to "initialization_failure", 8 to "permission_change",
    9 to "excessive_resource_usage", 10 to "user_requested", 11 to "user_stopped",
    12 to "dependency_died", 13 to "other", 14 to "freezer", 15 to "package_state_change",
    16 to "package_updated",
  )

  // ActivityManager.RunningAppProcessInfo.IMPORTANCE_* at the time of exit.
  private val importances = mapOf(
    100 to "foreground", 125 to "foreground_service", 150 to "top_sleeping_pre_28", 200 to "visible",
    230 to "perceptible", 300 to "service", 325 to "top_sleeping", 350 to "cant_save_state",
    400 to "cached", 1000 to "gone",
  )

  fun report(sdk: Int, packageName: String, exits: List<Exit>, now: Long): JSONObject {
    if (sdk < MIN_SDK) return unavailable("api_unavailable")
    // The Remote handoff trampoline (":restart") and other helpers are separate
    // processes; only the main Host/Remote process explains a vanished session.
    val last = exits.filter { it.processName == packageName }.maxByOrNull { it.timestamp }
      ?: return JSONObject().put("available", true).put("reason", "none")
    return JSONObject().put("available", true)
      .put("reason", reasons[last.reason] ?: "unrecognized")
      .put("reason_code", last.reason)
      .put("status", last.status)
      .put("importance", importances[last.importance] ?: "other")
      .put("ended_ms_before_report", (now - last.timestamp).coerceAtLeast(0))
  }
}
