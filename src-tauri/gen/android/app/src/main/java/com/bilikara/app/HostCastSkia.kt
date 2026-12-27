// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import androidx.annotation.Keep

/**
 * The overlay drawn by Skia, over the video and with it blurred behind panels
 * (Rust: `android_skia.rs`). Only test builds with the Cargo feature
 * `cast-skia` contain these functions, and only they hand out boards.
 * Everything but the last three belongs to the thread that called [open] with
 * its GL context current.
 */
@Keep
object HostCastSkia {
  /** [system] is the API level. A refusal leaves [patch] to be used. */
  @JvmStatic external fun open(board: Long, width: Int, height: Int, system: Int)

  /**
   * Before the video is drawn; true when [draw] has to follow it. [sinceUs] is
   * the time of this picture since the segment began. [texture] is 0 without
   * video, otherwise drawn with [transform] at x, y from the top left.
   */
  @JvmStatic external fun prepare(
    sinceUs: Long, texture: Int, transform: FloatArray?, x: Int, y: Int, width: Int, height: Int,
  ): Boolean

  /** False when this picture has to be drawn again, with [patch]. */
  @JvmStatic external fun draw(sinceUs: Long): Boolean

  /** What to upload for the prepared picture: rects, pixels, visible; null for nothing new. */
  @JvmStatic external fun patch(sinceUs: Long): Array<Any>?

  /** True when [patch] has another way to bring the same picture. */
  @JvmStatic external fun uploadFailed(): Boolean

  @JvmStatic external fun close()

  /** For device tests: a board with a sample picture whose drawing fails after [failAfter] more. */
  @JvmStatic external fun sample(width: Int, height: Int, failAfter: Int): Long

  @JvmStatic external fun level(board: Long): String

  @JvmStatic external fun release(board: Long)
}
