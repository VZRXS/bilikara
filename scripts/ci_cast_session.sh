#!/usr/bin/env bash
set -euo pipefail
case "${1:-}" in 1|2) shard=$1 ;; *) exit 2 ;; esac
test -f "$BILIKARA_TEST_CAST_COMPANION"
work=$(mktemp -d "$RUNNER_TEMP/cast-cases.XXXXXX")
trap 'rm -rf "$work"' EXIT
manifest=.github/actions/desktop-checks/cast-session-companion-tests.txt
cargo_test=(cargo test --manifest-path rust-runtime/Cargo.toml --locked --target host-tuple --lib --features native-host --)
"${cargo_test[@]}" native_host::cast_session:: --ignored --list | sed -n 's/: test$//p' | LC_ALL=C sort > "$work/actual"
diff -u "$manifest" "$work/actual"
# Alternating sorted names leave the two longest cases on different runners.
for part in 1 2; do
  awk -v part="$part" '(NR - 1) % 2 + 1 == part' "$manifest" > "$work/$part"
  test -s "$work/$part"
done
LC_ALL=C sort "$work/1" "$work/2" > "$work/union"
diff -u "$manifest" "$work/union"
mapfile -t cases < "$work/$shard"
"${cargo_test[@]}" --ignored --exact --test-threads=1 "${cases[@]}" 2>&1 | tee "$work/results"
grep -Eq "^test result: ok\. ${#cases[@]} passed; 0 failed; 0 ignored;" "$work/results"
printf 'shard=%s\n' "$shard" >> "$GITHUB_OUTPUT"
