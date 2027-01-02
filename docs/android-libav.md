# Android libav construction

`xtask android-libav` builds FFmpeg 9.0.1 and the C/C++ media companion for Android
API 24, using NDK **27.0.12077973**. Supported APK ABIs are `arm64-v8a` and
`x86_64`. This is a host-native construction tool, independent of the application
Runtime and desktop preparation. The [rebuild guide](../media-libav/REBUILD.md#android) is
the version that ships in the source kit.

Install the repository's pinned Rust toolchain, Node version from `.nvmrc`, the
NDK, and `bash`, `make`, `gcc`, `tar`, `curl`, `gpg` and `gpgv`. On Windows use
MSYS2 for the POSIX tools and initialize the native MSVC environment before
building xtask; put MSYS2 `usr/bin` on PATH after the MSVC tool directories.
Run Cargo from the checkout root with absolute, non-overlapping paths:

```text
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- android-libav --ndk <absolute-ndk> --abi arm64-v8a --out <absolute-output> --cache <absolute-cache>
```

- On Windows give the NDK as an ordinary drive or UNC path: the compiler finds its sysroot
  from the path it was started with, so an extended `\\?\` path is rejected.
- FFmpeg is configured with the fixed logical prefix `/bilikara-android-libav`, so no
  temporary directory becomes part of the library or of the companion's configuration
  handshake.
- `--source-dir <absolute-source-directory>` builds offline from the original archive, its
  signature and the key. The pinned digest and signer are checked before extraction in
  both cases.
- A failed build preserves the previous validated output; unrelated or modified output
  directories are refused rather than overwritten.
- `--verify-only` repeats the inspection of an existing output.

The output has `jniLibs/<abi>/` (four FFmpeg libraries, the companion and the NDK's
`libc++_shared.so`), `assets/bilikara-media/<abi>/` (licenses and build facts) and
`sources/` (the source kit). Verification checks the machine, 16 KB LOAD alignment, 16 KB
aligned GNU_RELRO end for our five built libraries, exact unversioned SONAME, closed
dependencies and the companion exports (`media-libav/cast-exports.txt`). A
[Skia test build](ci.md#skia-test-builds) adds `libEGL.so` and `libGLESv2.so` to the application
library's dependencies, together with Skia's licenses; no other build may have them.

### Pinned NDK C++ runtime RELRO exception

Only the original, unstripped `libc++_shared.so` of the pinned NDK may
use a RELRO end that is not a multiple of 16 KB. Both verifiers
(`xtask/src/android_libav.rs`, `scripts/android_media_check.mjs`) require its exact
SHA-256 per ABI, all LOAD alignments at least 16 KB, and the safe segment layout: RELRO ends
at its containing LOAD's end, and the next writable LOAD starts at or beyond that end rounded
up to 16 KB. This follows [Android's 16 KB page-size
guidance](https://developer.android.com/guide/practices/page-sizes#check-relro) (step 2,
condition 3 and Example 4): the linker can then protect the page without covering writable
data. It is a verified exception for Google's precompiled runtime, not a general bypass.

NDK upgrades require independently verified new pins in both verifiers; never
strip or patch this runtime to make a mismatch pass. Gradle keeps debug symbols
only for this filename so that APK packaging preserves the pinned bytes. Our own
libraries keep the strict rule.

## Cache and Gradle

`--cache-key` prints the key of the upstream C cache without building. Its inputs are the
source digest, NDK version, ABI, API level, FFmpeg configure list, page size and
compiler version. Changing application, Runtime or companion code does not rotate it.
Compiler output can differ between host installations; use the emitted key, never a guessed
one.

Local video adds the Matroska demuxer, HEVC/AV1 parsers and HEVC decoder to
the shared mobile profile. The HEVC parser alone omits the reorder depth
needed for B pictures in Matroska. This changes the configure-derived cache
key. The source kit records actual availability in `records/config_components.h`.
H.264 and HEVC can supply thumbnails. Platform playback remains separate.

The cache contains only upstream C libraries, headers, signed source, licenses and build
records. The companion, licenses and source kit are rebuilt after a hit. Never cache
`jniLibs` or an application binary as part of it.

`src-tauri/gen/android/app/media.gradle.kts` runs xtask for the ABI that Tauri selected. It
pins the NDK and sets `packaging.jniLibs.useLegacyPackaging = true`, so the trusted Android
loader can access regular files in `ApplicationInfo.nativeLibraryDir`.
`BILIKARA_ANDROID_LIBAV_CACHE` and `BILIKARA_LIBAV_SOURCE_DIR` name an absolute cache and an
offline source directory.

Only the generated `jniLibs` and `assets` enter the APK. `bilikara-third-party-sources.zip` is
the source kit of all six packages: publish it **beside them at the same download location**. CI
uploads it as an unarchived artifact, and the release collection (`scripts/ci_release.mjs`)
publishes it with that exact filename and lists it in `SHA256SUMS`. Releases up to v0.8.0 carry
the kit in their desktop packages and lack one for the APK; it must be supplied on request from
the retained build artifacts.

The APK metadata binds the kit by filename and SHA-256. Validate both files together; the
verifier rejects embedded or mismatched kits, missing licenses, corrupt FFmpeg sources and
altered DSP sources:

```text
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- verify-android-apk --ndk <absolute-ndk> --abi arm64-v8a --apk <absolute-apk> --source-kit <absolute-source-kit>
```

The pinned Signalsmith files have exact-path LF rules in `.gitattributes`, so that Windows
source kits preserve the upstream bytes.

### Cast self-test samples

`src-tauri/gen/android/app/cast-samples.gradle.kts` packages sample B as an uncompressed APK
asset. `-Pbilikara.includeCastSamples=false` omits it; such a build reports the sample as
unavailable instead of substituting other media. The asset is copied into the app's private
cache only while a self-test or pipeline check holds the sample lease. A copy left by process
death is removed when the shell initializes.

## Android runtime capability

Before starting the Host, the shell reads `ApplicationInfo.nativeLibraryDir`
through JNI and selects the companion in that directory. **No JavaScript,
HTTP request, application-data directory or PATH lookup selects executable code.**
The startup negotiation checks the same ABI/build contract used on desktop.
Casting and the receiver-free pipeline test require both the cast mux and
the L1 exports.

Cache normalization, media inspection, automatic volume, the native
playback engine and casting share this companion. A missing library or a failed load or
negotiation does not block Host startup; it only makes casting and libav media capabilities
unavailable. Normalization and inspection then use their Rust compatibility route and
record the reason. Automatic volume has no Rust decoder on Android and stays unavailable.
`android-media-capability` records startup capabilities and a bounded reason code without
loader paths.

The process remembers failed companion loads until the installed file changes. Media errors
are not remembered.

### Media start offsets

libav normalization keeps the source's presentation offsets and AAC priming edits.
The Rust compatibility route does not: in the test files the picture starts 67 ms
late with B-frames and 146 ms late in a fragmented file, and AAC keeps 1024 priming
samples (21 ms at 48 kHz). Cached songs stay valid whichever route made them, so two
songs can differ by some tens of milliseconds, and somebody who calibrated the
audio/video delay may have to adjust it. `media_routing_android_tests.rs` pins these
starts, so that a change is deliberate.

The foreground service, locks and stop reasons of a running cast are described in
[Android Host](android-host.md#投屏期间的-android-资源).

## Verification

```text
cargo test --manifest-path xtask/Cargo.toml --locked --target host-tuple
npm run test:android-libav
npm run android:build:debug
```

- `npm run test:android-libav` includes a real NDK cold and warm build and a
  source-kit rebuild: set `BILIKARA_TEST_ANDROID_NDK` and
  `BILIKARA_TEST_ANDROID_LIBAV_CACHE`. Without real build prerequisites run only
  `node --test tests/android_libav_contract.test.mjs tests/android_media_check.test.mjs`
  and report the missing real build.
- `BILIKARA_TEST_ANDROID_LIBAV_DIR` (a real `jniLibs/<abi>` directory) enables the binary-string
  test, which rejects build-directory and home paths and the builder's username in the six
  libraries. Synthetic ELF tests alone do not qualify this check.
- `npm run test:android-apk` requires `BILIKARA_TEST_ANDROID_APK`,
  `BILIKARA_TEST_ANDROID_NDK` and `BILIKARA_TEST_ANDROID_SOURCE_KIT`.
- For a final APK also run the Android build-tools: `apksigner verify`
  and `zipalign -c -P 16 -v 4 <apk>`.

Fixture tests do not qualify an APK, Android loading, or physical DLNA operation.

### Runtime regression checks

Build a same-source native **test** companion with
`xtask libav-companion --test` (see [casting](cast-media-output.md#验证)) and set
`BILIKARA_TEST_CAST_COMPANION` to it. On Windows copy the prefix's FFmpeg DLLs beside the test
DLL. Then run:

```text
cargo test --manifest-path rust-runtime/Cargo.toml --lib --features native-host --locked media_routing::android_tests:: -- --include-ignored --nocapture
cargo test --manifest-path rust-runtime/Cargo.toml --lib --features native-host --locked android_media_startup_cache_and_failure_matrix -- --ignored --nocapture
cargo test --manifest-path rust-runtime/Cargo.toml --lib --features native-host --locked experimental_libav::cast_mux:: -- --include-ignored --test-threads=1
cargo clippy --manifest-path src-tauri/Cargo.toml --lib --target aarch64-linux-android --locked -- -D warnings
```

Keep the native cast tests serial: the test companion's fault injection
uses process-global counters. Clippy needs the selected NDK compiler and a process-local
`LIBCLANG_PATH` for bindgen.

Run the Kotlin JVM tests in `src-tauri/gen/android` with `./gradlew
:app:testArm64DebugUnitTest -PabiList=arm64-v8a -x :app:rustBuildArm64Debug`.
`HostMediaPlaybackTest` is an instrumentation test that needs a device. Loading the
libraries on Android, the JNI directory lookup, foreground-service behavior and
casting still need the packaged App on a device.
