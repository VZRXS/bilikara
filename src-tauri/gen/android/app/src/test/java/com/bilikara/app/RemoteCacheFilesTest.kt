// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import org.junit.Assert.*
import org.junit.Test
import java.io.File
import java.nio.file.Files

class RemoteCacheFilesTest {
  private val cache = Files.createTempDirectory("remote-cache").toFile()
  private val exports = File(cache, RemoteCacheFiles.EXPORTS)
  private val captures = File(cache, RemoteCacheFiles.CAPTURES)

  @Test fun aNewInstanceRemovesOnlyFilesOfInstancesThatAreGone() {
    val gone = RemoteCacheFiles.newOwner()
    val alive = RemoteCacheFiles.newOwner()
    RemoteCacheFiles.register(alive)
    try {
      val goneExport = RemoteCacheFiles.exportFile(exports, gone)
      val goneCapture = RemoteCacheFiles.captureFile(captures, gone)
      val aliveExport = RemoteCacheFiles.exportFile(exports, alive)
      val aliveCapture = RemoteCacheFiles.captureFile(captures, alive)
      // A file from the earlier untagged scheme has no live owner either.
      val legacy = File(exports, "bilikara-export-123456.tmp").apply { writeText("x") }
      // Other cache content is not the Remote's to remove.
      val unrelated = File(cache, "other.bin").apply { writeText("x") }
      RemoteCacheFiles.sweep(cache)
      assertFalse(goneExport.exists())
      assertFalse(goneCapture.exists())
      assertFalse(legacy.exists())
      assertTrue(aliveExport.exists())
      assertTrue(aliveCapture.exists())
      assertTrue(unrelated.exists())
    } finally {
      RemoteCacheFiles.unregister(alive)
    }
  }

  @Test fun aDelayedSweepNeverRemovesFilesOfAnInstanceThatStartedMeanwhile() {
    val gone = RemoteCacheFiles.newOwner()
    val staleExport = RemoteCacheFiles.exportFile(exports, gone)
    val staleCapture = RemoteCacheFiles.captureFile(captures, gone)
    val later = RemoteCacheFiles.newOwner()
    lateinit var laterExport: File
    lateinit var laterCapture: File
    try {
      // Instance A's sweep starts; before it lists the directories, A is
      // destroyed and B registers and creates its export and photo.
      RemoteCacheFiles.sweep(cache, beforeList = {
        RemoteCacheFiles.register(later)
        laterExport = RemoteCacheFiles.exportFile(exports, later)
        laterCapture = RemoteCacheFiles.captureFile(captures, later)
      })
      assertTrue("B's export survives A's sweep", laterExport.exists())
      assertTrue("B's photo survives A's sweep", laterCapture.exists())
      assertFalse(staleExport.exists())
      assertFalse(staleCapture.exists())
    } finally {
      RemoteCacheFiles.unregister(later)
    }
  }

  @Test fun ownerTagsAreParsedOnlyFromTheirOwnNames() {
    val owner = RemoteCacheFiles.newOwner()
    assertEquals(16, owner.length)
    assertEquals(owner, RemoteCacheFiles.owner("bilikara-export-$owner-981.tmp"))
    assertEquals(owner, RemoteCacheFiles.owner("capture-$owner-7.jpg"))
    assertNull(RemoteCacheFiles.owner("bilikara-export-981.tmp"))
    assertNull(RemoteCacheFiles.owner("capture-$owner"))
    assertNull(RemoteCacheFiles.owner("other-$owner-1.tmp"))
    assertEquals(listOf("capture-old.jpg"),
      RemoteCacheFiles.orphans(listOf("bilikara-export-$owner-1.tmp", "capture-old.jpg"), setOf(owner)))
  }

  @Test fun liveOwnersFollowRegistration() {
    val owner = RemoteCacheFiles.newOwner()
    RemoteCacheFiles.register(owner)
    assertTrue(owner in RemoteCacheFiles.liveOwners())
    RemoteCacheFiles.unregister(owner)
    assertFalse(owner in RemoteCacheFiles.liveOwners())
  }
}
