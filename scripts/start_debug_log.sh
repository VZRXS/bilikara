#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

set -eu

export DEBUG_LOG="${DEBUG_LOG:-1}"
script_directory="$(cd "$(dirname "$0")" && pwd)"
exec python3 "$script_directory/../deprecated/run_source.py" -m bilikara "$@"
