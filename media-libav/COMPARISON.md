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

- The prefix selects exactly its own `ffprobe` with a child-only `LD_LIBRARY_PATH=prefix/lib` on
  Linux. PATH is never searched. Files must be authorized, self-contained, unchanging regular
  local files; they are opened read-only.
- The label is a public identifier of 1 to 64 ASCII letters, digits, `_` or `-`. Never put a media
  title or secret in it.
- `--repeat` accepts 1 to 10. Each iteration prints one bounded JSON line. The tool saves nothing.
- `--pure-rust audio|video` adds the read-only `probe_media` operation with its single-track
  contract; without it `pure_rust` and `secondary` are null.
- `--timeout-ms` (1 to 60000, default 5000) limits each reference process, including its identity
  call. SIGINT, SIGTERM and `--cancelled` set the flag that the probe also checks. A reference that
  is cancelled, times out, prints too much or cannot be read is killed and reaped. The native probe
  itself is only cooperatively cancellable.

Exit 0 means no unexpected mismatch or execution error; advisory and expected differences may
remain. Exit 1 keeps unavailable, cancelled, failed and mismatched results in the JSON, including
inputs that both sides reject: matching errors are not successful parity. Exit 2 is a usage error.

## Reference and fields

Before touching a libav struct, the probe negotiates the actual build and runtime versions and
configurations. The driver reads ffprobe's program and library versions and compares its whole
configuration with the companion and all three loaded libraries in memory. No reference reads media
unless this same-build check succeeds. Reports keep library versions and a fixed allowlist of
configuration flags; the prefix and other option values are omitted.

The reference uses `-v error -of json -show_entries` with only:

- `format`: `format_name,duration,start_time,bit_rate`.
- `stream`: `index,codec_type,codec_name,width,height,sample_rate,channels,`
  `duration,start_time,time_base,bits_per_raw_sample,bit_rate`.
- `error`: numeric `code` only.

Both sides use a format probe of 65536 bytes, a probe of 1048576 bytes, 1000000 media microseconds
of analysis, 256 probe packets, 32 streams and no PTS duration estimate, and read a seekable `fd:`
without a filename hint. The companion rejects every subordinate `io_open`; the program has only the
fd protocol and disabled MOV references. Neither enumerates packets or frames, but
`find_stream_info` may read packets and decode a little. This is metadata discovery, not a complete
validation. Same-build agreement tests the shim, its conversions and options; it is not independent
decoder proof.

The comparison rules are in `rust-runtime/src/experimental_libav/comparison.rs`:

| Fields | Rule |
| --- | --- |
| Container family | The MOV alias list, `mov`, `mp4` and `m4a` map to `mov_mp4`; raw `flac` stays separate. |
| Inventory | Exact count and actual unique index and type. Missing or extra indices are separate findings. Streams of different type at one index are not compared further. |
| Codec, dimensions, rate, channels, raw bits | Exact known values. |
| Container duration and start | Exact integer microseconds. |
| Stream duration and start | At most 1 us from rounding. No percentage or time-base tolerance. |
| Time bases | Reduced positive rationals. Negative starts are kept. |
| Unknown fields | Null. Known against unknown is advisory; two unknowns are `not_comparable`, not equal. A real zero stays zero. |
| Bitrate | Different estimates are advisory, never an integrity failure. |

`matching_comparable_metadata` covers only comparable known fields. A report can also contain
`semantic_mismatch`, `depth_or_contract_difference`, `advisory`, `backend_or_reference_error`,
`potential_safety_mismatch` and `not_comparable`. Each finding keeps both values and a reason. Only
the pinned numeric INVALIDDATA and EOF codes count as invalid media; other reference failures stay
errors. Stderr is discarded and never parsed.

Pure Rust exposes kind, codec and the end of the last sample, but no index, dimensions, rate,
channels, start or time base. It is paired only when exactly one requested track exists. Its sample
end is not the same quantity as the stream's presentation duration, because edit lists cannot be
resolved from that API. Do not widen a tolerance to hide such a difference.

Enumeration, the requested stream contract and complete validation are separate facts, and every
report says that complete validation is not established. Several streams can be enumerated while Pure
Rust rejects the single-track request, and raw FLAC is outside its MP4 contract. An input without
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
five minutes that the generator does not make. The generated corpus has H.264 MP4, AAC M4A, both in
one MP4, raw FLAC, FLAC in MP4, FLAC of unknown duration, a missing `mdat`, and truncated and
malformed headers. The suite runs each sample three times, checks that normalization rejects the
missing `mdat`, that missing artifacts and an active child are handled, and that no raw tag, private
path, signed URL, credential, room string or error text reaches a report. Timings separate companion
setup, native call, reference process and Pure Rust scan; they do different work, so no speed claim
follows.

Without a companion:

```bash
cargo test --manifest-path rust-runtime/Cargo.toml --locked --lib experimental_libav::comparison
cargo test --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata
```

These change codec, streams, times and known or unknown values, and cover malformed numbers, privacy,
deadlines, cancellation, output bounds and reaping. Packaging, playback and complete decoding have
their own checks.
