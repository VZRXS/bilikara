# Cast mux contract (schema 2)

This companion operation turns one cached H.264 track and one audio track into MPEG-TS or
MP4 for a receiver. It runs synchronously on a Runtime worker thread. It has no AppState,
HTTP, buffer, subprocess, video encoder, pitch or delay processing and no fallback. L1 and
L2 (`live_audio.c`, `composite.c`) are separate capabilities in the same library.

HTTP delivery is described in the
[cast HTTP README](../rust-runtime/src/dlna/cast_http/README.md), the session that uses both
in [cast media output](../docs/cast-media-output.md).

## Provenance

`cast_mux.c`, `cast_audio.c` and the Rust wrapper are adapted from bilikara-next, a sibling
project of the same authors: `live_ts.c` (stream selection, backward keyframe seek, DTS
merge, bitstream filter, CBR), `live_audio.c` (decoder, resampler, bounded sample cache, AAC
encoder) and `live_ts.rs` (callback boundary). Copyright (c) 2026 bilikara contributors,
MIT. The complete permission and warranty notice is in `third_party/bilikara-MIT-LICENSE.txt`.

## ABI

Negotiate `bm_cast_info_v1(sizeof(BmCastInfo), &info)` before use. Rust requires schema 2
and the exact request, result and start sizes. Missing exports or different sizes make the
capability `ProbeError::Unavailable`; the other operations of the library stay usable. The
capability needs matching pinned libav and swresample builds, the TS and MP4 muxers,
`h264_mp4toannexb` and the built-in AAC encoder.

`bm_cast_preflight_v1(BmRequest*, BmCastResult*)` reads all video packets without decoding.
It reports the H.264 `profile_idc` and `level_idc` from avcC (-1 if unknown), dimensions,
B-frame evidence, source start, duration and `gop_us`, the longest decode-time span since a
keyframe including the last GOP. Zero means that no packet followed a keyframe; Rust reports
`None`. B-frame evidence uses the codec delay and reordered PTS/DTS. This does not certify
that a TV can decode the file.

`bm_cast_mux_v1(BmCastRequest*, BmCastResult*)` is synchronous. The caller owns the
fixed-size result, so there is no release export. A nonzero return value means that the call
itself failed; otherwise inspect `result.status`. Success also requires `complete=1`.
Descriptors, paths, callbacks, result memory and the library must live until it returns. C
frees every libav object, and no libav type crosses the ABI. Rust validates the result and
catches a panicking callback instead of unwinding into C.

## Inputs

Each input is a read-only regular descriptor with one stream: H.264 MP4 for the video, and
MP4/M4A or native FLAC for the audio. Subordinate files, external references and network
access are denied. HEVC and AV1 return `BM_UNSUPPORTED_CODEC` (5); the caller reports that
the song cannot be cast.

- H.264 is copied, through `h264_mp4toannexb` for TS and as AVC for MP4. Long GOPs are
  reported and never re-encoded.
- AAC-LC with one or two channels at 44.1 or 48 kHz is copied with its configuration.
- Other AAC, FLAC, E-AC-3, AC-3, MP3 and Opus are decoded, resampled to 48 kHz stereo and
  encoded as AAC-LC at 192 kbps. Sources may have 8 to 192 kHz and one to eight channels. A
  missing decoder is an explicit error.
- Corrupt or encrypted packets, malformed timestamps and a changing codec configuration fail
  instead of producing uncertain media. This is not a general timestamp repair.

`start_us` (at most six hours) selects the preceding video keyframe, and the result reports
its actual presentation start. All DTS are rebased to one common origin, so relative
audio/video timing and B-frame offsets stay. Copied audio before the presentation start is
skipped. Converted audio keeps its preceding 1024-sample AAC priming packet, also after a
seek. A TS always begins with the first video IDR picture, even when that priming packet has
an earlier DTS; the timestamps do not change.

Both tracks run to their own end: short audio is not extended and long audio is not cut. The
last AAC frame adds at most 1024 samples of padding. Conversion ends at the decoded EOF,
whatever the container duration or the FLAC sample count says, and is limited to six hours of
decoded samples. A start beyond the usable audio fails instead of producing video without
sound.

## Outputs

**TS (`output_kind=0`)** arrives through a callback in borrowed chunks of at most 188 × 128
bytes. Each chunk is TS aligned and carries a monotonic decode-time watermark in microseconds
relative to `timestamp_origin_us`. `key=1` marks the first chunk of an IDR group, with PAT and
PMT before the video PES. Other chunk boundaries are not places to join.

- Stream types are H.264 `0x1B` and AAC ADTS `0x0F`. PCR is on the video PID with a requested
  period of 20 ms; PAT and PMT follow every 50 ms and at video frames.
- `ts_cbr=1` (live) pads to twice the known input bitrates plus 1 Mbps, which allows PCR
  between video frames. An input above 256 Mbps is refused. CBR does not turn a copied
  high-profile or long-GOP input into an evenly encoded one.
- `ts_cbr=0` (file) has no null packets, so PCR appears only at video frames.
- Audio PES are not aggregated, which keeps the duration of unequal tracks readable.

**MP4 (`output_kind=1`)** is written to an empty private staging file as faststart MP4 with
unsigned composition offsets and edit lists. Only that exact path may be reopened, read-only,
for the faststart pass. MP4 is file-only; there is no fragmented live MP4. Write, seek,
trailer, flush and close errors are reported.

`cast_ts_with_events` reports `CastEvent::Start` once before any data: source start, common
timestamp origin, AVC profile and level, dimensions, B-frame evidence and whether audio was
converted. Consumers map positions with it instead of waiting for the end. `cast_ts` is the
variant with data only. Returning false or panicking in either callback cancels the whole
generation, so do not return false because one HTTP reader left. `max_bytes` limits the whole
generation.

Rust paces with `FullSpeed` or `Realtime { burst }`, five seconds by default, and checks
cancellation at least every 10 ms. Pacing and mux rate are independent.

## Storage

`CastSession::new(cache_root, max_bytes)` takes the Host's media cache root and creates an
exclusive directory with a random 128-bit name under `.cast` (mode 0700 on POSIX).
`CastSession::new_ear` does the same under `.ear` with its own quota. Inputs stay read-only.

- Generators of one session run one after another, and retained files share its byte quota.
- Output goes to a `.part` file, which is synced, size-checked and renamed to a unique final
  name inside the directory. Cancelled and failed files are removed. No hard link is used, and
  Android renames with `renameat2(RENAME_NOREPLACE)`. A caller cannot choose a destination, so
  cached media is never overwritten.
- `growing_ts` is the exception: it creates the final name at once, because readers open the
  file while it is rendered. Its declared length is charged immediately. It does not take the
  generator lock.
- A `CastFile` is a lease. Keep it until the last reader has closed the file, which matters
  most on Windows. Dropping it removes the file and frees its quota; a failed deletion does not
  free quota early. The directory goes away with the session and the last lease.

Each directory holds an exclusive OS lock on `.lease` until its last lease ends. The stable
`.lock` in the root serializes creation and recovery and is never removed.

Starting the Host and creating a session both recover the root: only direct 32-hex directories
without a live lock are removed, including those of a crash before `.lease` existed. Linked roots, locks and
directories are refused, and links inside are not followed. Recovery is best effort per entry:
a busy or unreadable orphan stays while others are removed. `CastRecovery` counts collected,
live and skipped entries by fixed reasons without paths. A damaged root never fails Host
startup or the cache, but a new session needs a safe root and its lock.

## Tests

`npm run test:libav-wrapper` needs no libraries. With a prepared native prefix, set
`BILIKARA_TEST_LIBAV_COMPANION=<prefix>/bin/<companion>` and run
`npm run test:libav-prerequisites`: it rebuilds the companion in an isolated directory, runs
the C shim and all ignored `cast_mux::tests`, and never changes the prefix. For a direct run
set `BILIKARA_TEST_CAST_COMPANION` to a **test** companion and filter
`experimental_libav::cast_mux::tests::` with `-- --ignored --test-threads=1`; its fault
injection is process-wide.

The ordinary test `incompatible_project_abi_is_rejected_before_cast_negotiation` compiles
`tests/fixtures/libav_incompatible.c` with the native C compiler. HTTP delivery has its own
tests. Conversion of real AAC Main or HE-AAC files is not covered, because no fixture or
encoder for these profiles is available. Results on one platform do not qualify another one or
a real receiver.
