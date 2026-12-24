# Selected-stream packet scan contract

`LibavMetadataProbe::scan_packets(path, ScanSelection { stream_index, expected_kind },
&AtomicBool)` reads one stream of a file to its end without decoding. `expected_kind` is Audio
or Video; the exact index must exist and match, also in a muxed MOV/MP4. The application uses
the scan to inspect media and to check both sides of a copy
([copy-remux](COPY_REMUX.md), [FLAC](FLAC_NORMALIZATION.md)). A scan alone never satisfies the
stricter single-track contract of cache normalization.

## Operation

The scan has its own exports `bm_scan_info_v1`, `bm_scan_packets_v1` and
`bm_scan_release_v1` with an independent schema and size check. Without them the scan is
`Unavailable`, while metadata stays usable; no command-line tool replaces it. Libav objects stay
in C. Rust copies and validates the result, and the companion that allocated it frees it.

Each call opens a fresh context with the metadata discovery settings and the same MOV/FLAC
limits ([README](README.md#operation-and-ownership-contract)). It continues after
`find_stream_info` without seeking or flushing, so the buffered prefix arrives exactly once, and
then reads to the terminal result. Storage is one bounded aggregate, never packet payloads or a
packet list; FFmpeg may buffer more internally.

`PacketScan` reports the inspection depth, requested and observed identity, demuxed and selected
packet counts, the sum of `AVPacket.size`, corrupt marks on selected and other streams, and
optional minimum and maximum PTS/DTS in stream ticks. These are packets, not frames or samples,
and the bounds are packet timestamps, not a decode end or duration. Unknown stays null and
negative values are kept. Reordering, key and discard flags are not corruption. Additions are
checked; an overflow is an incomplete backend failure.

`terminal=Eof` records only the end that the demuxer saw. `clean_eof()` also requires selected
packets, no error and no corrupt mark on any stream; a corrupt mark persists even when reading
goes on to EOF. An empty selected stream is `InvalidMedia`, a wrong or missing selection
`InvalidRequest`. Other read errors, AVIO errors, cancellation and backend failures stay
incomplete, with an explicit error and the partial evidence. Cancellation is checked before and
after every read, including buffered ones. There is no native deadline.

## Comparison

`--scan-stream` and `--scan-kind` must be given together and cannot be combined with
`--pure-rust`. Labels, paths, repeats, timeouts and exit codes follow
[COMPARISON](COMPARISON.md); the prerequisites are in the [README](README.md#build-and-reproduce).
Native diagnostics are not intercepted, so redirect stderr when saving the report:

```bash
SCAN_PREFIX=/absolute/test-prefix
SCAN_FIXTURES=/absolute/fixtures
SCAN_OUT=/tmp/bilikara-scan
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- libav-companion --prefix "$SCAN_PREFIX" --out "$SCAN_OUT/companion" --test
cargo build --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata
cargo run --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata -- \
  compare "$SCAN_OUT/companion/libbilikara_media_libav.so" "$SCAN_PREFIX" \
  "$SCAN_FIXTURES/av.mp4" synthetic-mux-audio --scan-stream 1 --scan-kind audio \
  --repeat 3 > "$SCAN_OUT/scan.jsonl" 2>/dev/null
```

It runs two references from the same prefix, both checked against the companion's complete 9.0.1
configuration and versions:

- Inventory: `ffprobe -count_packets -select_streams INDEX -show_entries
  stream=index,codec_type,codec_name,time_base,nb_read_packets:error=code -of json`.
- Operational: `ffmpeg -nostdin -v error -xerror -i INPUT -map 0:INDEX -c copy -f null -`, the
  same kind of check as `_validate_demux_file` in the retained Source Host.

Both use the same discovery settings and a seekable `fd:` without a filename hint. The ffmpeg
command leaves the MOV-only options `enable_drefs` and `use_absolute_path` at their 9.0.1 default
of zero, because raw FLAC would reject them as unused. Streamcopy also applies output and
timestamp policy, so it is not the same operation as demuxing. Neither reference decodes the file,
and all of them share libav: agreement is not independent decoder evidence.

Counts and identities compare exactly. Bytes and timestamp bounds are marked as not directly
compared; a bounded AAC spot check and accumulator tests cover them. Reference stderr is counted
and discarded, never parsed. Exit zero with diagnostics, two failures, or incomplete or unknown
counts do not establish parity. Only clean comparable runs exit 0. Explain a difference in output
policy with a fixture, not with a tolerance or a null muxer in the companion.

## Tests

```bash
npm run test:media -- \
  --companion "$SCAN_OUT/companion/libbilikara_media_libav.so" \
  --prefix "$SCAN_PREFIX" --fixtures "$SCAN_FIXTURES" \
  --long-fixture /absolute/fixtures/synthetic_hires_large.mp4 \
  --out "$SCAN_OUT/live" --packet-scan \
  --old-companion /absolute/previous-metadata-companion.so \
  --shim-test "$SCAN_OUT/companion/test_shim"
```

`--packet-scan` needs Linux, because it records the maximum resident size through `wait4`; no
speed or memory target follows from that number. `--old-companion` is a build with metadata but
without the scan. Keep the truncated and missing-mdat files: an apparent EOF, successful metadata
or a zero reference exit with diagnostics cannot certify that a file is complete or decodable.
The C test shim injects errors and corrupt flags after real reads. Generated media and reports
stay outside the repository.

The API authority is the pinned 9.0.1 `avformat.h` and `packet.h` with `demux.c`, `mov.c` and
`fftools/ffprobe.c` of the same source. Background:
[demuxing](https://ffmpeg.org/doxygen/trunk/group__lavf__decoding.html),
[AVPacket](https://ffmpeg.org/doxygen/trunk/structAVPacket.html),
[ffprobe](https://ffmpeg.org/ffprobe.html), [ffmpeg](https://ffmpeg.org/ffmpeg.html).
