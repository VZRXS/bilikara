# Metadata comparison contract

`rust-runtime/examples/libav_metadata.rs` is a developer driver. With two paths it runs only the
metadata probe. Its `compare` subcommand also starts same-build FFmpeg programs as test
references. Neither changes AppState, application routing or cached media. The options for
[packet scans](PACKET_SCAN.md), [copy-remux](COPY_REMUX.md) and
[FLAC](FLAC_NORMALIZATION.md) follow the same rules.

## Run one local sample

Prepare a companion, a same-build test prefix and fixtures as described in the
[README](README.md#build-and-reproduce), then use absolute paths:

```bash
cargo run --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata -- \
  compare /absolute/companion/libbilikara_media_libav.so \
  /absolute/test-prefix \
  /absolute/fixtures/aac.m4a synthetic-aac \
  --pure-rust audio --repeat 3 > /tmp/bilikara-metadata.jsonl 2>/dev/null
```

- The prefix selects exactly its own `ffprobe`; PATH is never searched. Files must be authorized,
  self-contained, unchanging regular local files.
- The label is public in the report. Never put a media title or secret in it.
- Each iteration prints one bounded JSON line. The tool saves nothing.
- `--pure-rust audio|video` adds the read-only `probe_media` operation with its single-track contract.
- `--timeout-ms` limits each reference process. A reference that is cancelled, times out, prints too
  much or cannot be read is killed and reaped. The native probe itself is only cooperatively
  cancellable.

Exit 0 means no unexpected mismatch or execution error; advisory and expected differences may
remain. Exit 1 keeps unavailable, cancelled, failed and mismatched results in the JSON, including
inputs that both sides reject: matching errors are not successful parity. Exit 2 is a usage error.

## What a comparison means

No reference reads media unless its program, library versions and whole configuration match the
companion and the loaded libraries. Reports keep library versions and a fixed allowlist of
configuration flags; the prefix and other option values are omitted. Both sides use the same discovery
settings and a seekable `fd:` without a filename hint. Same-build agreement tests the shim, its
conversions and options; it is not independent decoder proof, and it is not a complete validation.

The rules are in `rust-runtime/src/experimental_libav/comparison.rs`. Those that must not be loosened:

- Known values compare exactly. Only stream duration and start may differ by 1 us from rounding. There
  is no percentage or time-base tolerance.
- Known against unknown is advisory; two unknowns are `not_comparable`, not equal. A real zero stays
  zero. Different bitrate estimates are advisory.
- Only the pinned numeric INVALIDDATA and EOF codes count as invalid media; other reference failures
  stay errors. Stderr is discarded and never parsed.
- Pure Rust's sample end is not the same quantity as the stream's presentation duration, because edit
  lists cannot be resolved from that API. Do not widen a tolerance to hide such a difference.
- Enumeration, the requested stream contract and complete validation are separate facts. An input without
  `mdat` may pass both read-only probes while `normalize_media` returns `InvalidMedia` and publishes
  nothing.

## Tests

Build the driver once, then run the suite. Missing inputs fail; nothing is skipped:

```bash
cargo build --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata
npm run test:media -- \
  --companion /absolute/companion/libbilikara_media_libav.so \
  --prefix /absolute/test-prefix \
  --fixtures /absolute/fixtures \
  --long-fixture /absolute/fixtures/synthetic_hires_large.mp4 \
  --out /tmp/bilikara-metadata
```

`--out` must be outside the repository. The long fixture is a synthetic 96 kHz FLAC-in-MP4 file of
five minutes that the generator does not make. The suite also checks that no raw tag, private
path, signed URL, credential, room string or error text reaches a report. Its timings measure
different work, so no speed claim follows.

Without a companion:

```bash
cargo test --manifest-path rust-runtime/Cargo.toml --locked --lib experimental_libav::comparison
cargo test --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata
```
