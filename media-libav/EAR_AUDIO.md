# LAN ear-monitor audio companion

The [LAN ear-monitor service contract](../docs/ear-monitor.md) defines authorization, versioned HTTP routes, fallback, storage policy and diagnostics. [Pure K media output](../docs/purek-media-output.md) defines the cast owner to which ear conversion yields. This document owns the audio ABI and native encoding validation.

`bm_ear_info_v1` and `bm_ear_audio_v1` form an independently negotiated schema 1.
They do not extend or change cast schema 2. The ordinary metadata ABI and all
cast declarations/exports remain unchanged. An older companion without these
symbols remains usable for its existing operations; Rust reports this optional
capability as `ProbeError::Unavailable`.

The synchronous operation accepts one read-only regular-file descriptor, a
cancellation callback, an absolute private staging path and a positive byte
limit (at most `INT64_MAX`). Rust opens the source read-only; Windows duplicates
its HANDLE with `GENERIC_READ` into the companion's shared `/MD` CRT. Input
format detection is restricted to native FLAC or a single-audio-stream MOV/MP4.
The shared cast decoder accepts FLAC, AAC, E-AC-3, AC-3, MP3 and Opus, subject to
the installed decoder and layout limits. This mechanism does not decide which
tracks should be transcoded: the ear-monitor service owns that policy, including
the separate Dolby decision.

Output is always native AAC-LC, 48 kHz, stereo, 192 kbps, inside faststart MP4
(`.m4a` on publication). There is no audio-copy path, video input, mixing,
Signalsmith processing, pitch change or network access. It reuses cast's strict
decode/resample/encode path and bounded seekable file writer. Input opens deny
external references; output opens permit only the exact private staging file,
including the muxer's faststart readback. Corrupt/encrypted packets, invalid
sample layouts, discontinuities and more than six hours of actually decoded
samples fail. Container duration is advisory, never a license to synthesize or
truncate decoded audio. Cancellation is checked during input, decoding, encoding,
writing and finalization.

AAC negative priming timestamps are preserved. `use_editlist=1` maps the first
audible source sample to presentation time zero; no origin shift is applied.
The movie timescale is also 48 kHz, avoiding millisecond rounding in the edit
list. Packet durations clip the final encoder padding. `frames` reports audible
48 kHz frames, excluding priming and padding. A successful result requires
nonzero packets/bytes/frames, `complete=1`, 48 kHz stereo, a six-hour frame bound
and byte count equal to the closed staging file and within the requested limit.

The caller owns an existing empty regular staging file in an exclusive private
directory. The companion never publishes or deletes it. Errors may leave partial
bytes; the caller must discard them. The service separately owns quota,
cancellation scheduling, source leases, sync, final validation and publication
into `.ear`. Run `LibavMetadataProbe::ear_audio` (or `ear_audio_with_poll`) on a
worker thread outside AppState locks. Poll panics cannot unwind across C; they
cancel the call. The wrapper does not retry or implement an original-file
fallback; the service chooses its documented fallback after receiving an error.

See the [LAN ear-monitor service contract](../docs/ear-monitor.md) for parameter-version caching, the bounded failure ledger and original-file fallback.

## Reproducible validation

Build the companion from the current source with the existing pinned prefix;
do not rebuild the upstream C libraries or change their cache identity:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  libav-companion --prefix "$BILIKARA_LIBAV_PREFIX" --out "$PWD/.tmp/ear-companion" --test
export BILIKARA_TEST_LIBAV_COMPANION=/absolute/path/to/current/companion
cargo test --manifest-path rust-runtime/Cargo.toml --locked --lib ear_audio
npm run test:ear-companion
```

Initialize native MSVC on Windows and use native absolute DLL paths and the
matching private libav dependencies. Use PowerShell environment assignments in
place of `export`. The synthetic FLAC generator needs only Node 24: it writes
verbatim FLAC subframes with CRCs, including stereo 24-bit/96 kHz, stereo
16-bit/44.1 kHz, 5.1 and separated pulse markers. Tests independently decode the
source with Claxon and resample the band-limited markers, then correlate against
the actual AAC decode after edit-list/priming handling. Require absolute offset
at most 48 samples (1 ms) and correlation above 0.97. These native checks do not
qualify browser edit-list behavior; Chromium/WebKit and physical devices have
separate acceptance gates.

`test:ear-companion` creates and cleans its own fixtures, exports their absolute
directory as `BILIKARA_TEST_EAR_FIXTURES`, and uses Cargo's native-host test
artifact. It runs `real_companion_formats_and_edit_list_alignment`,
`real_companion_rejects_corruption_no_audio_quota_and_cancellation`,
`real_companion_transcode_read_and_evict`,
`real_companion_cancel_keeps_host_http_alive`,
`real_companion_routing_cancellation_does_not_mutate_shared_stop` and
`real_companion_remux_poll_cancellation_keeps_shared_stop` by exact full
name with `--ignored`.
Each must report one executed passing test. Missing/invalid companion inputs
fail; there is no optional skip. Desktop/Linux CI runs this gate immediately
after the required libav prerequisite checks. For individual manual Rust runs,
generate fixtures with `node media-libav/fixture_audio.mjs ABSOLUTE_DIRECTORY`
and set `BILIKARA_TEST_EAR_FIXTURES` to that directory yourself.

The suite also checks a non-millisecond tail (96,037 output frames), cancellation
after actual writes, byte quotas, corruption, no-audio inputs and existing-file
protection. The C test shim checks negotiated layouts and the exact six-hour
decoded-sample boundary at supported rates, without encoding six hours of audio.

### Cancellation ownership audit

The shared Rust `Callback` treats its borrowed atomic flag as read-only input.
Poll cancellation, poll panics and test-injected C cancellation latch only its
private atomic flag. Cancellation remains sticky for that operation, while a
new operation sharing the owner's flag is unaffected. Owner shutdown still
cancels all operations borrowing that flag.

| Call sites | Flag ownership and regression coverage |
| --- | --- |
| Ear scheduler `transcode::render_task` / `ear_audio` | A fresh task flag; Host shutdown is read-only in the combined poll. Real cancellation after encoder writes leaves `/api/health` and `/api/state` serving, permits a subsequent conversion, and releases staging bytes. H1 checks cancellation and poll panic leave the borrowed flag false. |
| Metadata probe, packet scan, copy remux and `media_routing::{inspect_libav, normalize_libav}` | Shared `Callback` never writes caller state. Probe/scan injection and both real routing entry points assert isolation. Real remux cancellation after C output/validation prevents publication and preserves the caller flag. Remux checks the same callback before/after C execution and before publication; its layout reader only reads the owner's flag. |
| Cast mux preflight and copy/audio-transcode visitors | Preflight uses the read-only shared callback. Visitors keep stop/failure locally; callback rejection/panic cannot change the caller flag. Unit and real audio-transcode cases check this. Native cast workers supply a per-generation `mux_stop`, with a separate prefetch flag. |
| Live TS copy and L1 live audio | TS visitors keep rejection/failure locally. L1 combines caller stop with its own failure flag; controls/visitor cancellation and panic never write caller stop. Unit and real L1 cases cover both owner cancellation and internal cancellation. Cast L1 uses the stream-owned cancellation flag. |
| PCM decode/loudness | Uses the read-only shared callback plus a local invalid-frame flag. Malformed-frame rejection asserts the owner flag stays false. |
| Cast self-test preparation/remux and pipeline | Preparation/remux create private task flags; their watcher writes only those flags. Pipeline and self-test watchers read Host stop and cancel their own token. The real self-test cancellation scenario asserts Host stop remains false. |

The companion ABI receives only a callback plus opaque context, not a writable
Host shutdown flag. No C ABI or cast schema change is needed for this fix.

Also run the existing cast mux/session companion suites (including the Linux
cast-session inventory), `npm run test:desktop-build` and
`npm run test:libav-wrapper`. Each platform must rebuild its companion;
Windows evidence does not qualify Linux, macOS or Android. No FFmpeg/ffprobe
program is introduced as a product or fixture-generation dependency.
