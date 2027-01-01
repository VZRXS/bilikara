#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

set -euo pipefail
here=$(cd -- "$(dirname -- "$0")" && pwd)
for arg in "$@"; do
    if [[ "$arg" == --dry-run ]]; then
        exec python3 "$here/run.py" "$@"
    fi
done
parent=$(readlink /proc/self/ns/net)
exec unshare -rn -- bash -euc '
    [[ $(readlink /proc/self/ns/net) != "$1" ]] || exit 1
    ip link set dev lo up
    parent=$1
    runner=$2
    shift 2
    exec python3 "$runner" --netns-parent "$parent" "$@"
' download-bench "$parent" "$here/run.py" "$@"
