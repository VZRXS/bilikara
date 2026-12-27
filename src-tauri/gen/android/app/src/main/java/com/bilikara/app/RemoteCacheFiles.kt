// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import java.io.File

/**
 * Ownership of the Remote Activity's private cache files (prepared exports and
 * camera photos). Each Activity instance registers an owner tag that is part of
 * every file name it creates. A new instance (after a recreation or a process
 * restore) removes only files whose owner is no longer a live instance of this
 * process; a live instance's files are never touched.
 */
internal object RemoteCacheFiles {
  const val EXPORTS = "remote-exports"
  const val CAPTURES = "remote-capture"
  private const val EXPORT_PREFIX = "bilikara-export-"
  private const val CAPTURE_PREFIX = "capture-"
  private val tag = Regex("[0-9a-f]{16}")
  private val live = mutableSetOf<String>()

  fun newOwner(): String = java.util.UUID.randomUUID().toString().replace("-", "").take(16)

  @Synchronized fun register(owner: String) { live += owner }
  @Synchronized fun unregister(owner: String) { live -= owner }
  @Synchronized fun liveOwners(): Set<String> = live.toSet()

  fun exportFile(directory: File, owner: String): File =
    File.createTempFile("$EXPORT_PREFIX$owner-", ".tmp", directory.apply { mkdirs() })

  fun captureFile(directory: File, owner: String): File =
    File.createTempFile("$CAPTURE_PREFIX$owner-", ".jpg", directory.apply { mkdirs() })

  /** The owner tag in a cache file name, or null for a name this scheme did not
   * create (such as a file left by an earlier version). */
  fun owner(name: String): String? {
    val rest = when {
      name.startsWith(EXPORT_PREFIX) -> name.removePrefix(EXPORT_PREFIX)
      name.startsWith(CAPTURE_PREFIX) -> name.removePrefix(CAPTURE_PREFIX)
      else -> return null
    }
    return rest.substringBefore('-').takeIf { tag.matches(it) && rest.length > it.length }
  }

  /** The files of [directory] that no live instance owns. */
  fun orphans(names: List<String>, live: Set<String>): List<String> = names.filter { owner(it) !in live }

  /** Removes the orphans of the Remote cache directories under [cacheDir].
   * Candidates are listed first and each owner is checked against the live
   * registry, under its lock, at the moment of deletion: an instance registers
   * before it creates any file, so a file of an instance that started during
   * the sweep is never judged orphaned. [beforeList] exists for tests. */
  fun sweep(cacheDir: File, beforeList: () -> Unit = {}) {
    beforeList()
    for (name in listOf(EXPORTS, CAPTURES)) {
      val files = File(cacheDir, name).listFiles()?.filter { it.isFile } ?: continue
      for (file in files) deleteIfOrphaned(file)
    }
  }

  @Synchronized private fun deleteIfOrphaned(file: File) {
    if (owner(file.name) !in live) file.delete()
  }
}
