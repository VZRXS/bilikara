# LAN ear-monitor audio companion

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

The tracks response's audio `url` includes `?v=PARAMETERS_VERSION` (currently
`v=1`). Remote consumes this returned URL directly. It cannot reuse E2's
previously cached FLAC at the unversioned audio URL. Only the current version
or the separate immutable `original_url` receives year-long private caching;
unversioned audio and failed-conversion fallbacks use `private, no-store`.
An explicit unsupported version returns 410, preventing old parameter URLs
from being populated with new encodings. Bump the version when encoding
parameters change.

The process retains at most 1,024 failed conversion records. Upon reaching that
limit it stops admitting new conversions and serves original-file fallbacks
until restart, rather than forgetting failures and retrying broken artifacts.
Retired source artifacts lose all other scheduling/ready entries; active file
readers retain their leases until the response closes. Host-only diagnostics
expose `admission_closed` when the failure limit has been reached.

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
`real_companion_rejects_corruption_no_audio_quota_and_cancellation` and
`real_companion_transcode_read_and_evict` by exact full name with `--ignored`.
Each must report one executed passing test. Missing/invalid companion inputs
fail; there is no optional skip. Desktop/Linux CI runs this gate immediately
after the required libav prerequisite checks. For individual manual Rust runs,
generate fixtures with `node media-libav/fixture_audio.mjs ABSOLUTE_DIRECTORY`
and set `BILIKARA_TEST_EAR_FIXTURES` to that directory yourself.

The suite also checks a non-millisecond tail (96,037 output frames), cancellation
after actual writes, byte quotas, corruption, no-audio inputs and existing-file
protection. The C test shim checks negotiated layouts and the exact six-hour
decoded-sample boundary at supported rates, without encoding six hours of audio.

Also run the existing cast mux/session companion suites (including the Linux
cast-session inventory), `npm run test:desktop-build` and
`npm run test:libav-wrapper`. Each platform must rebuild its companion;
Windows evidence does not qualify Linux, macOS or Android. No FFmpeg/ffprobe
program is introduced as a product or fixture-generation dependency.
