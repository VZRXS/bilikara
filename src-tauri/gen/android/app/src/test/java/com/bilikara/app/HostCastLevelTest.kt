// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.media.MediaCodecInfo.CodecProfileLevel
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class HostCastLevelTest {
  @Test fun levelIsTheLowestThatFits() {
    assertEquals(CodecProfileLevel.AVCLevel31, avcLevel(1280, 720, 30))
    assertEquals(CodecProfileLevel.AVCLevel32, avcLevel(1280, 720, 60))
    assertEquals(CodecProfileLevel.AVCLevel4, avcLevel(1920, 1080, 30))
    assertEquals(CodecProfileLevel.AVCLevel42, avcLevel(1920, 1080, 60))
    assertEquals(CodecProfileLevel.AVCLevel52, avcLevel(3840, 2160, 60))
  }

  /** configure() takes the smaller of this level and the encoder's highest. */
  @Test fun levelsGrowWithTheirNumbers() {
    val levels = listOf(CodecProfileLevel.AVCLevel31, CodecProfileLevel.AVCLevel32, CodecProfileLevel.AVCLevel4,
      CodecProfileLevel.AVCLevel41, CodecProfileLevel.AVCLevel42, CodecProfileLevel.AVCLevel52)
    assertTrue(levels.zipWithNext().all { (low, high) -> low < high })
  }
}
