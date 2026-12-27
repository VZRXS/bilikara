// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.core.graphics.Insets
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

/** Own system/keyboard insets once, outside the bootstrap, Host and Remote WebViews. */
internal object HostWindowInsets {
  /**
   * The Host page keeps its dock in place, so the keyboard overlays it and the page is told its height.
   * [resizeForKeyboard] ends the content above the keyboard instead: Remote documents, including one an
   * older Host serves, then follow the smaller viewport and its focus scrolling as in an ordinary browser.
   */
  fun install(content: View, resizeForKeyboard: Boolean = false) {
    val safeTypes = WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
    val handled = safeTypes or WindowInsetsCompat.Type.ime()
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, windowInsets ->
      val safe = windowInsets.getInsets(safeTypes)
      val keyboard = (windowInsets.getInsets(WindowInsetsCompat.Type.ime()).bottom - safe.bottom).coerceAtLeast(0)
      if (resizeForKeyboard) {
        view.setPadding(safe.left, safe.top, safe.right, safe.bottom + keyboard)
      } else {
        // IME overlays the fixed native window. Only content and transient
        // messages avoid it; the bottom navigation retains its physical position.
        view.setPadding(safe.left, safe.top, safe.right, safe.bottom)
        publishKeyboard(view, keyboard)
      }
      // Let unhandled insets propagate. Returning CONSUMED can leave stale
      // CSS safe-area values in newer WebViews after rotation/keyboard changes.
      WindowInsetsCompat.Builder(windowInsets)
        .setInsets(handled, Insets.NONE)
        .build()
    }
    ViewCompat.requestApplyInsets(content)
  }

  private fun publishKeyboard(view: View, bottom: Int) {
    if (view is WebView) {
      view.evaluateJavascript("window.dispatchEvent(new CustomEvent('bilikara:ime',{detail:{bottom:$bottom}}))", null)
    } else if (view is ViewGroup) {
      for (index in 0 until view.childCount) publishKeyboard(view.getChildAt(index), bottom)
    }
  }
}
