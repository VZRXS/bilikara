// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

/** Host page facts for the song paused before Remote mode. Rust keeps no
 * position across the process restart and a reopened checkpoint assigns new
 * item incarnations, so the hint names the stable queue item and its audio
 * variant. The shell only carries this bounded, validated hint back to the same
 * Host page; it never changes AppState. */
internal data class RemoteResume(
  val itemId: String,
  val variantId: String,
  val currentTime: Double?
) {
  companion object {
    private val token = Regex("[A-Za-z0-9_.:-]{1,128}")
    private const val MAX_SECONDS = 86_400.0

    fun validated(itemId: Any?, variantId: Any?, currentTime: Any?): RemoteResume? {
      if (itemId !is String || variantId !is String) return null
      if (!token.matches(itemId) || !token.matches(variantId)) return null
      val time = when (currentTime) {
        null -> null
        is Number -> currentTime.toDouble().takeIf { it.isFinite() && it >= 0.0 && it <= MAX_SECONDS } ?: return null
        else -> return null
      }
      return RemoteResume(itemId, variantId, time)
    }

    /** SharedPreferences keys, cleared together with pausedItem. The retired
     * incarnation key is still cleared for hints written by an earlier build. */
    val keys = listOf("pausedVariant", "pausedTime", "pausedIncarnation")
  }
}
