# Audio conversion for Guide vocal (耳机原唱垫音)

This document owns the audio ABI and its native checks. The
[service contract](../docs/ear-monitor.md) defines permission, HTTP routes, which tracks are
converted, parameter versions, storage and the fallback to the original file. Code, exports
and routes use the names `ear` and `ear_monitor`.

## ABI

`bm_ear_info_v1` and `bm_ear_audio_v1` form an independently negotiated schema 1 and do not
change the metadata or cast ABI. Without these symbols a companion stays usable for its other
operations, and Rust reports `ProbeError::Unavailable`. The Rust wrapper supports Windows,
Linux, macOS and Android; on iOS it is always unavailable.

The synchronous call takes one read-only regular-file descriptor, a cancellation callback, an
absolute private staging path and a positive byte limit (at most `INT64_MAX`). On Windows the
companion duplicates the read-only HANDLE into its own `/MD` CRT.

**Input** is native FLAC or a MOV/MP4 file with exactly one audio stream. The shared cast
decoder accepts FLAC, AAC, E-AC-3, AC-3, MP3 and Opus, as far as the installed decoders and
layout limits allow. Which tracks are converted, including the exception for Dolby, is the
service's decision.

**Output** is always AAC-LC, 48 kHz, stereo, 192 kbps in a faststart MP4, published as `.m4a`.
There is no copy path, video, mixing, pitch change or network access. Input opens refuse
external references; output opens allow only the staging file, including the faststart pass.
Corrupt or encrypted packets, invalid sample layouts, discontinuities and more than six hours
of decoded samples fail. The container duration is advisory: audio is never invented or cut to
match it. Cancellation is checked during input, decoding, encoding, writing and finalization.

**Timing.** Negative AAC priming timestamps are preserved, and `use_editlist=1` maps the first
audible source sample to time zero without shifting the origin. The movie timescale is also
48 kHz, which avoids millisecond rounding in the edit list. Packet durations cut the last
encoder padding. `frames` counts audible 48 kHz frames without priming and padding.

A successful result has nonzero packets, bytes and frames, `complete=1`, 48 kHz stereo, at most
six hours of frames, and a byte count equal to the closed staging file and within the limit.

**Ownership.** The caller creates an empty regular staging file in an exclusive private
directory. The companion never publishes or deletes it, and after an error the caller discards
the partial bytes. The service owns quota, scheduling, source leases, sync, validation and
publication into `.ear`. Call `LibavMetadataProbe::ear_audio` or `ear_audio_with_poll` on a
worker thread outside the AppState lock. The wrapper neither retries nor falls back.

## Cancellation

This holds for every operation in `experimental_libav`, not only this one: a caller's stop flag
is read-only input. An operation keeps its own cancelled state, which a poll result, a poll panic, a rejected
callback or an invalid frame may set. That state is sticky for this operation and never reaches
the caller's flag or another operation. A panic cannot unwind through C; it becomes a
cancellation. Setting the owner's flag still cancels all operations that borrow it. The C ABI
receives only a callback and an opaque context, never a writable flag.

A conversion that is stopped, for example because the song left the window, therefore leaves the
Host serving. The tests of ear audio, probing, scanning, remux, cast mux, live TS, L1 and the
self-test check that the borrowed flag stays false.

## Checks

Build the companion from current source with the prepared prefix. The upstream C libraries and
their cache key do not change:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  libav-companion --prefix "$BILIKARA_LIBAV_PREFIX" --out "$PWD/.tmp/ear-companion" --test
export BILIKARA_TEST_LIBAV_COMPANION=/absolute/path/to/current/companion
cargo test --manifest-path rust-runtime/Cargo.toml --locked --lib ear_audio
npm run test:ear-companion
```

On Windows use the native MSVC environment, absolute native DLL paths, the matching private
libav DLLs and PowerShell assignments instead of `export`.

`test:ear-companion` writes synthetic FLAC files with Node alone (verbatim subframes with CRCs:
24-bit/96 kHz stereo, 16-bit/44.1 kHz stereo, 5.1, a tail that is not a whole millisecond, and
damaged files), exports their directory as `BILIKARA_TEST_EAR_FIXTURES` and runs its ignored
native tests by exact name. Each must report one passed test; a missing or invalid companion
fails, and nothing is skipped. Linux CI runs it in the companion suite. For single manual runs
create the files with `node media-libav/fixture_audio.mjs ABSOLUTE_DIRECTORY` and set the variable
yourself.

The alignment test decodes the source independently with Claxon, resamples its band-limited
markers and correlates them with the decoded AAC after edit-list handling. The offset must be at
most 48 samples (1 ms) and the correlation above 0.97. The C shim checks the negotiated layouts
and the exact six-hour limit without encoding six hours of audio.

These checks do not cover how browsers apply edit lists. Chromium, WebKit and physical devices
have their own tests, and every platform must build its own companion.
