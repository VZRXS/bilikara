// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.io.ByteArrayOutputStream
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test

class DiagnosticDownloadTest {
  private val token = "a".repeat(43)

  @Test fun acceptsOnlyFixedRoutesAndFormats() {
    assertEquals(512 * 1024, DiagnosticDownload.limit(token, "txt", true))
    assertEquals(4 * 1024 * 1024, DiagnosticDownload.limit(token, "txt", false))
    assertEquals(16 * 1024 * 1024, DiagnosticDownload.limit(token, "zip", false))
    assertNull(DiagnosticDownload.limit(token, "zip", true))
    assertNull(DiagnosticDownload.limit(token, "pdf", false))
    assertNull(DiagnosticDownload.limit("../" + token, "txt", false))
    val name = "bilikara-diagnostics-20261206-150000.txt"
    val header = "attachment; filename=\"$name\""
    assertEquals(name, DiagnosticDownload.filename(header, "txt"))
    assertThrows(IllegalArgumentException::class.java) { DiagnosticDownload.filename(header, "zip") }
    assertThrows(IllegalArgumentException::class.java) { DiagnosticDownload.filename(header.replace(name, "../$name"), "txt") }
  }

  @Test fun revokesPriorFileBeforeDeletingItAndNeverReusesItsUriPath() {
    val directory = java.nio.file.Files.createTempDirectory("diagnostics").toFile()
    try {
      val revoked = mutableListOf<java.io.File>()
      val cache = DiagnosticFiles(directory) { file -> check(file.exists()); revoked.add(file) }
      val name = "bilikara-diagnostics-20261206-150000.txt"
      val first = cache.replace(name) { it.write(1) }
      val second = cache.replace(name) { it.write(2) }
      assertEquals(listOf(first), revoked)
      assertEquals(false, first == second)
      assertEquals(listOf(second), directory.walk().filter { it.isFile }.toList())
      assertThrows(DiagnosticDownload.TooLarge::class.java) {
        cache.replace(name) { it.write(3); throw DiagnosticDownload.TooLarge() }
      }
      assertEquals(second, revoked[1])
      assertEquals(emptyList<java.io.File>(), directory.listFiles()!!.toList())
    } finally { directory.deleteRecursively() }
  }

  @Test fun sharedFileSurvivesHostRecreationUntilNextShare() {
    val directory = java.nio.file.Files.createTempDirectory("diagnostics-reopen").toFile()
    try {
      val revoked = mutableListOf<java.io.File>()
      val name = "bilikara-diagnostics-20261206-150000.txt"
      val first = DiagnosticFiles(directory) { revoked.add(it) }.replace(name) { it.write(42) }
      val nextHost = DiagnosticFiles(directory) { revoked.add(it) }
      assertEquals(42, first.inputStream().use { it.read() })
      assertEquals(emptyList<java.io.File>(), revoked)
      nextHost.replace(name) { it.write(43) }
      assertEquals(listOf(first), revoked)
      assertEquals(false, first.exists())
    } finally { directory.deleteRecursively() }
  }

  @Test fun boundsTheStreamEvenWithoutContentLength() {
    for ((format, copy) in listOf("txt" to true, "txt" to false, "zip" to false)) {
      val limit = requireNotNull(DiagnosticDownload.limit(token, format, copy))
      val output = object : java.io.OutputStream() {
        var size = 0
        override fun write(value: Int) { size++ }
        override fun write(bytes: ByteArray, off: Int, len: Int) { size += len }
      }
      val bytes = ByteArray(limit + 1)
      DiagnosticDownload.transfer(bytes.inputStream(0, limit), output, limit)
      assertEquals(limit, output.size)
      assertThrows(DiagnosticDownload.TooLarge::class.java) {
        DiagnosticDownload.transfer(bytes.inputStream(), output, limit)
      }
      assertEquals(limit * 2, output.size)
    }
    val utf8 = "诊断 🎤".toByteArray()
    val output = ByteArrayOutputStream()
    DiagnosticDownload.transfer(utf8.inputStream(), output, utf8.size)
    assertEquals("诊断 🎤", output.toString("UTF-8"))
  }
}
