// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test

// Rendering (CSV and images) belongs to the shared Rust export service and its
// tests; the Android shell only validates the request and saves the file.
class HostExportsTest {
  @Test fun onlyBoundedHistoryExportsAreAccepted() {
    assertNotNull(ExportRequest.validated("export-1", "csv", "played", 200))
    assertNull(ExportRequest.validated("x", "csv", "../secret", 50))
    assertNull(ExportRequest.validated("x", "exe", "history", 50))
    assertNull(ExportRequest.validated("x", "image", "history", 100000))
    assertNull(ExportRequest.validated("x".repeat(65), "image", "history", 50))
  }
}
