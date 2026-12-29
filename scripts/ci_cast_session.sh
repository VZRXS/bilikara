#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

set -euo pipefail
[[ ${1:-} =~ ^([1-9][0-9]{0,3})/([1-9][0-9]{0,3})$ ]] || exit 2
shard=${BASH_REMATCH[1]}
parts=${BASH_REMATCH[2]}
(( shard <= parts )) || exit 2
test -f "$BILIKARA_TEST_CAST_COMPANION"
work=$(mktemp -d "$RUNNER_TEMP/cast-cases.XXXXXX")
trap 'rm -rf "$work"' EXIT
manifest=.github/actions/desktop-checks/cast-session-companion-tests.txt
cargo_test=(cargo test --manifest-path rust-runtime/Cargo.toml --locked --target host-tuple --lib --features native-host --)
"${cargo_test[@]}" native_host::cast_session:: --ignored --list | sed -n 's/: test$//p' | LC_ALL=C sort > "$work/actual"
diff -u "$manifest" "$work/actual"
# Every n-th sorted name: the long cases of one topic are neighbours and land on
# different runners.
chunks=()
for ((part=1; part<=parts; part++)); do
  awk -v part="$part" -v parts="$parts" '(NR - 1) % parts + 1 == part' "$manifest" > "$work/$part"
  test -s "$work/$part"
  chunks+=("$work/$part")
done
LC_ALL=C sort "${chunks[@]}" > "$work/union"
diff -u "$manifest" "$work/union"
mapfile -t cases < "$work/$shard"
"${cargo_test[@]}" --ignored --exact --test-threads=1 "${cases[@]}" 2>&1 | tee "$work/results"
grep -Eq "^test result: ok\. ${#cases[@]} passed; 0 failed; 0 ignored;" "$work/results"
printf 'shard=%s\n' "$1" >> "$GITHUB_OUTPUT"
