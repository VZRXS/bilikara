// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

/** A history export request from a page, accepted only with its bounded whitelist
 * (Host and LAN Remote exports alike). */
internal data class ExportRequest(val id: String, val format: String, val source: String, val pageSize: Int) {
  companion object {
    fun validated(id: String, format: String, source: String, pageSize: Int): ExportRequest? =
      if (id.matches(Regex("[A-Za-z0-9_-]{1,64}")) && format in listOf("csv", "image") &&
        (source in listOf("played", "history") || source.matches(Regex("^played-[A-Za-z0-9._-]{1,128}\\.json$"))) && pageSize in listOf(50, 60, 80, 100, 150, 200, 300))
        ExportRequest(id, format, source, pageSize) else null
  }
}
