# Selected-stream packet scan contract

`LibavMetadataProbe::scan_packets(path, ScanSelection { stream_index, expected_kind },
&AtomicBool)` reads one stream of a file to its end without decoding. The exact index must exist and
match the kind, also in a muxed MOV/MP4. The application uses the scan to inspect media and to check
both sides of a copy ([copy-remux](COPY_REMUX.md), [FLAC](FLAC_NORMALIZATION.md)). A scan alone never
satisfies the stricter single-track contract of cache normalization.

## Operation

The scan has its own exports (`bm_scan_*_v1`) with an independent schema and size check. Without them
the scan is `Unavailable`, while metadata stays usable; no command-line tool replaces it.

Each call opens a fresh context with the metadata discovery settings and the same MOV/FLAC
limits ([README](README.md#operation-and-ownership-contract)). It continues after
`find_stream_info` without seeking or flushing, so the buffered prefix arrives exactly once, and
then reads to the terminal result. Storage is one bounded aggregate, never packet payloads or a
packet list.

- `PacketScan` counts packets, not frames or samples, and its time bounds are packet timestamps, not a
  decode end or duration. Unknown stays null and negative values are kept. Reordering, key and discard
  flags are not corruption. An overflow is an incomplete backend failure.
- `terminal=Eof` records only the end that the demuxer saw. `clean_eof()` also requires selected
  packets, no error and no corrupt mark on any stream; a corrupt mark persists even when reading
  goes on to EOF.
- An empty selected stream is `InvalidMedia`, a wrong or missing selection `InvalidRequest`. Other
  errors and cancellation stay incomplete, with an explicit error and the partial evidence. There is no
  native deadline.

## Comparison

`--scan-stream` and `--scan-kind` must be given together and cannot be combined with
`--pure-rust`. Everything else follows [COMPARISON](COMPARISON.md):

```bash
cargo run --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata -- \
  compare /absolute/companion/libbilikara_media_libav.so /absolute/test-prefix \
  /absolute/fixtures/av.mp4 synthetic-mux-audio --scan-stream 1 --scan-kind audio \
  --repeat 3 > /tmp/bilikara-scan.jsonl 2>/dev/null
```

It runs two references from the same prefix: an `ffprobe -count_packets` inventory and an
`ffmpeg -c copy -f null -` run, the same kind of check as in the retained Source Host. Streamcopy also
applies output and timestamp policy, so it is not the same operation as demuxing. Neither reference
decodes the file, and all of them share libav: agreement is not independent decoder evidence.

Counts and identities compare exactly; bytes and timestamp bounds are marked as not directly
compared. Reference stderr is counted and discarded, never parsed. Exit zero with diagnostics, two
failures, or incomplete or unknown counts do not establish parity. Explain a difference in output
policy with a fixture, not with a tolerance or a null muxer in the companion.

## Tests

```bash
npm run test:media -- \
  --companion /absolute/companion/libbilikara_media_libav.so \
  --prefix /absolute/test-prefix --fixtures /absolute/fixtures \
  --long-fixture /absolute/fixtures/synthetic_hires_large.mp4 \
  --out /tmp/bilikara-scan --packet-scan \
  --old-companion /absolute/previous-metadata-companion.so \
  --shim-test /absolute/companion/test_shim
```

`--packet-scan` needs Linux, because it records the maximum resident size through `wait4`; no
speed or memory target follows from that number. `--old-companion` is a build with metadata but
without the scan. Keep the truncated and missing-mdat files: an apparent EOF, successful metadata
or a zero reference exit with diagnostics cannot certify that a file is complete or decodable.

The API authority is the pinned 9.0.1 `avformat.h` and `packet.h` with the C files of the same source.
