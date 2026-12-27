// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

/** Android window selection only. Callers supply valid Presentation candidates;
 * an unknown controller association must never enable an audience window. */
internal fun isAudienceDisplay(displayId: Int, controllerDisplayId: Int?): Boolean =
  controllerDisplayId != null && displayId != controllerDisplayId
