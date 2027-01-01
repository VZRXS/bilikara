# libav media integration

This directory holds the media companion: a small C and C++ library around pinned FFmpeg 9.0.1
libraries, loaded by the Rust Runtime at run time. It inspects and copies cached media, decodes PCM,
and produces the audio and video of casting and the audio of Guide vocal (耳机原唱垫音). It never
replaces a missing capability with an FFmpeg program.

| Document | Content |
| --- | --- |
| [REBUILD](REBUILD.md) | Building the libraries, the companion and the mobile variants |
| [LOCAL_VIDEO](LOCAL_VIDEO.md) | Inspecting a private input slice, staging separate MP4 tracks and taking a midpoint frame |
| [COPY_REMUX](COPY_REMUX.md), [FLAC_NORMALIZATION](FLAC_NORMALIZATION.md) | Copying a track into MP4 or native FLAC |
| [PACKET_SCAN](PACKET_SCAN.md) | Reading one stream to its end |
| [CAST_MUX](CAST_MUX.md) | TS and MP4 for receivers, and the file storage of casting |
| [EAR_AUDIO](EAR_AUDIO.md) | Audio conversion for Guide vocal (`ear_monitor` in code) |
| [COMPARISON](COMPARISON.md) | The developer driver and its checks against FFmpeg programs |

Casting itself (live TS, L1 audio processing with Signalsmith Stretch, L2 compositing) is described
in [cast media output](../docs/cast-media-output.md), the desktop application in
[native desktop](../docs/native-desktop.md), and the retained Python Source Host in
[Source compatibility](../docs/source-compatibility.md).

`probe.h` is the complete ABI. The metadata ABI v1 is negotiated when the library is loaded. Later
capabilities are separate exports that are looked up and checked on their own, so an older library
stays usable for the operations it has. The Rust side is `rust-runtime/src/experimental_libav/`; which
backend the application uses, and when Pure Rust takes over, is decided in
`rust-runtime/src/media_routing.rs`.

## Build and reproduce

The companion accepts only the pinned FFmpeg 9.0.1 headers and libraries. [REBUILD](REBUILD.md)
prepares a prefix and checks the signature of the source. The comparison tools and the fixture
generator also need `ffmpeg` and `ffprobe` of the same build. Product prefixes disable programs and
must not gain them, so use a separate test prefix.

From the repository root, with absolute paths and a private output directory. The H.264 source is
any synthetic local sample; `test:media-fixtures` uses `media-libav/fixtures/synthetic.h264`:

```bash
LIBAV_PREFIX=/absolute/test-prefix
LIBAV_OUT="$PWD/.tmp/libav-verification"
H264_SOURCE=/absolute/fixtures/synthetic_video.mp4
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- libav-companion --prefix "$LIBAV_PREFIX" --out "$LIBAV_OUT/companion" --test
node media-libav/generate_fixtures.mjs --prefix "$LIBAV_PREFIX" \
  --h264-source "$H264_SOURCE" --out "$LIBAV_OUT/fixtures"
cargo build --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata
cargo run --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata -- \
  "$LIBAV_OUT/companion/libbilikara_media_libav.so" "$LIBAV_OUT/fixtures/av.mp4"
```

`xtask libav-companion` uses only the given prefix, without pkg-config, and runs outside the
application's Cargo graphs. The vendored Signalsmith headers and their MIT licenses are
pinned in `signalsmith/sources.json`. `--test` also builds and runs the private C shim and a test
companion with fault injection; neither is packaged. The upstream C cache never contains the
companion, which is rebuilt after every restore. Generated media, binaries and reports stay outside
Git.

## Operation and ownership contract

- **Depth.** A probe is `stream_metadata`: it may read packets and decode a little. It is neither
  header-only I/O nor a scan, decode or integrity check. Listing several streams never selects a track.
- **Input.** Rust opens an absolute path read-only and checks that the opened object is a regular file.
  URLs, relative paths, devices, directories and FIFOs are rejected. C reads it through libav's `fd`
  protocol. MOV `enable_drefs=0` and `use_absolute_path=0` are fixed, `io_open` rejects every
  subordinate file, and the build has no network support.
- **Formats.** Metadata, scan and normalization accept MOV/MP4 and raw FLAC; only the
  [durl profile](COPY_REMUX.md) accepts FLV. Another recognized format is `UnsupportedFormat`, which
  does not say that the file is valid. The descriptor gives no file name or MIME hint, so an HLS
  playlist is `InvalidMedia` and is never opened.
- **Limits** on probe size, analysis time, packets and streams control discovery; they are not
  hard bounds on time, memory or file reads.
- **Values.** Unknown facts are `None` or null, never a default. Times are microseconds, converted with
  checked arithmetic; negative starts are kept and `AV_NOPTS_VALUE` never becomes a time. Codecs are
  names; tags and titles never appear.
- **Memory.** The module that allocates a result frees it: Rust copies the values, and a guard releases
  them while the library is still loaded. C closes its contexts, options and the duplicated descriptor
  on every path.
- **Cancellation** is cooperative. Not every CPU section can be interrupted. A caller's stop flag is only
  read; see [cancellation](EAR_AUDIO.md#cancellation). No global log callback is installed.
- **Loading.** The caller must trust the library: loading runs native code, and negotiation offers no
  containment of a crash or a malicious file. A failed load is remembered until size, times or
  presence of the file change.
- **Errors.** A missing library or dependency is `Unavailable`; an incompatible ABI, layout or build is
  `NegotiationFailed`. INVALIDDATA and EOF map to invalid media, known I/O errors to I/O, and a missing
  decoder to an unsupported codec. Unknown codes stay backend failures. The wrapper itself neither
  retries nor falls back.

## Compatibility and dependency checks

Negotiation compares the ABI and struct sizes, the exact header and runtime versions, the source
version and the build configuration of the loaded libraries before any libav struct is touched. The C
side repeats this at every entry. This checks trusted files for compatibility; it is not a sandbox.

The Linux companion built by `libav-companion` uses a transitive **DT_RPATH**, because the prepared
libraries have no RUNPATH of their own. `libav-finish` and `libav-collect` later make the packaged copy
relocatable. Check with `readelf -d` and `ldd` that all libav libraries, including libswresample,
resolve inside the prefix.

The Host must not link libav at process startup; packaging refuses a Host that does. Loading,
packaging, signing and playback need checks on each target platform.

## Explicit acceptance tests

Tests that need real files are ignored. Run them explicitly; missing inputs must fail:

```bash
BILIKARA_LIBAV_COMPANION="$LIBAV_OUT/companion/libbilikara_media_libav.so" \
BILIKARA_LIBAV_FIXTURES="$LIBAV_OUT/fixtures" \
BILIKARA_LIBAV_FFMPEG_PREFIX="$LIBAV_PREFIX" \
BILIKARA_LIBAV_EXAMPLE="$PWD/rust-runtime/target/debug/examples/libav_metadata" \
cargo test --manifest-path rust-runtime/Cargo.toml --locked --lib \
  experimental_libav::tests::live_ -- --ignored --test-threads=1 --nocapture
```

They compare metadata with the same-build ffprobe and cover path, playlist and device restrictions,
malformed inputs, cancellation, descriptor cleanup, and child processes that must reject missing
dependencies, a wrong ABI and a wrong build. Fake libraries cannot prove success.

With GCC on Linux, the shim and the companion can run under ASan and UBSan. `cargo test --no-run
--manifest-path rust-runtime/Cargo.toml --locked --lib` prints the test binary; set
`LIBAV_TEST_BINARY` to its path:

```bash
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- libav-companion --prefix "$LIBAV_PREFIX" --out "$LIBAV_OUT/asan" --sanitize --test
LD_PRELOAD="$(gcc -print-file-name=libasan.so)" \
ASAN_OPTIONS=detect_leaks=1:halt_on_error=1 UBSAN_OPTIONS=halt_on_error=1 \
BILIKARA_LIBAV_COMPANION="$LIBAV_OUT/asan/libbilikara_media_libav.so" \
BILIKARA_LIBAV_FIXTURES="$LIBAV_OUT/fixtures" \
"$LIBAV_TEST_BINARY" --exact experimental_libav::tests::live_cancellation_and_repeated_cleanup \
  --ignored --nocapture
```

FFmpeg and Rust are not instrumented, so this does not exclude every native memory error.

The ABI authority is the **installed 9.0.1 headers** with the C files of the same source. Online FFmpeg
documentation describes other versions and is background only.
