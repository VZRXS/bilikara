// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.util.UUID

internal object DiagnosticDownload {
  class TooLarge : Exception()
  private val tokenPattern = Regex("[A-Za-z0-9_-]{43}")
  private val namePattern = Regex("""attachment; filename="(bilikara-diagnostics-[0-9]{8}-[0-9]{6}\.(?:txt|zip))"""")

  fun limit(token: String, format: String, copy: Boolean): Int? {
    if (!tokenPattern.matches(token)) return null
    return when {
      format == "txt" && copy -> 512 * 1024
      format == "txt" -> 4 * 1024 * 1024
      format == "zip" && !copy -> 16 * 1024 * 1024
      else -> null
    }
  }

  fun filename(disposition: String?, format: String): String =
    requireNotNull(namePattern.matchEntire(disposition.orEmpty())?.groupValues?.get(1)?.takeIf { it.endsWith(".$format") })

  fun transfer(input: InputStream, output: OutputStream, limit: Int) {
    var total = 0
    val buffer = ByteArray(8192)
    while (true) {
      val count = input.read(buffer)
      if (count < 0) return
      if (count > limit - total) throw TooLarge()
      output.write(buffer, 0, count)
      total += count
    }
  }
}

/** Called only on the Host's serial diagnostics executor. */
internal class DiagnosticFiles(private val directory: File, private val revoke: (File) -> Unit) {
  private fun clear() {
    if (!directory.exists()) return
    directory.walkBottomUp().forEach { file ->
      if (file.isFile) revoke(file)
      if (file != directory) check(file.delete())
    }
  }

  fun replace(filename: String, write: (OutputStream) -> Unit): File {
    clear()
    // Never reuse a grant URI, even if two reports have the same display name.
    val parent = File(directory, UUID.randomUUID().toString())
    check(parent.mkdirs())
    val target = File(parent, filename)
    try {
      target.outputStream().use(write)
      return target
    } catch (failure: Exception) {
      clear()
      throw failure
    }
  }
}
