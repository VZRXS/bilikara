// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.json.JSONObject

/** The Host page's environment facts. Capability probes and update checks use
 * the light facts only; the previous process exit (a system-service query)
 * runs only for a diagnostics export, off the WebView message thread.
 * Construction reads nothing: MainActivity builds HostPlatform (and this) as a
 * field initializer, before the Activity is attached to its context, so the
 * package name is read only when an export asks. */
internal class PlatformEnvironment(
  private val sdk: Int,
  private val packageName: () -> String,
  private val history: ProcessExitReport.History,
  private val facts: () -> JSONObject,
  private val clock: () -> Long = System::currentTimeMillis,
) {
  /** Never queries the exit history. */
  fun environment(): JSONObject = facts()

  /** Only for an export; HostPlatform runs it on its background executor. */
  fun previousExit(): JSONObject = ProcessExitReport.query(sdk, packageName(), history, clock())
}
