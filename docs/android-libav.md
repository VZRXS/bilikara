# Android libav construction

`xtask android-libav` builds FFmpeg 9.0.1 and the C/C++ media companion for Android
API 24, using NDK **27.0.12077973**. Supported APK ABIs are `arm64-v8a` and
`x86_64`. This is a host-native construction tool, independent of the application
Runtime and desktop preparation.

Install the repository's pinned Rust toolchain, Node version from `.nvmrc`, the
NDK, and `bash`, `make`, `gcc`, `tar`, `curl`, `gpg` and `gpgv`. On Windows use
MSYS2 for the POSIX tools and initialize the native MSVC environment before
building xtask. Put MSYS2 `usr/bin` on PATH after the MSVC tool directories.
Run Cargo from the checkout root. Pass absolute, non-overlapping NDK, output,
cache and optional source paths. On Windows give the NDK as an ordinary drive or
UNC path: the compiler finds its sysroot from the path it was started with, so an
extended `\\?\` path is rejected. The tool keeps canonical paths for validation and
uses relative compiler inputs and outputs under its owned build directory.
FFmpeg's embedded configure string uses the fixed logical prefix
`/bilikara-android-libav`; installation uses a separate temporary `DESTDIR`.
The temporary directory therefore does not become part of the library's
configuration or the companion's configuration handshake.

```text
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- android-libav --ndk <absolute-ndk> --abi arm64-v8a --out <absolute-output> --cache <absolute-cache>
```

For offline builds append `--source-dir <absolute-source-directory>` containing
all three original files: `ffmpeg-9.0.1.tar.xz`, `ffmpeg-9.0.1.tar.xz.asc`, and
`ffmpeg-devel.asc`. The archive must match SHA-256
`cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635` and its signature
must match fingerprint `FCF986EA15E6E293A5644F10B4322F04D67658D8` before extraction.
Without the option the tool downloads these pinned inputs from ffmpeg.org.

The default output is:

```text
<output>/
  build-info.json
  jniLibs/<abi>/
    libavformat.so
    libavcodec.so
    libavutil.so
    libswresample.so
    libbilikara_media_libav.so
    libc++_shared.so
  assets/bilikara-media/<abi>/
    build-info.json
    licenses/libav-source.txt
    licenses/libav/...
    licenses/THIRD_PARTY_NOTICES.md
  sources/bilikara-android-libav-9.0.1-<abi>-source-kit.zip
```

ELF verification checks the selected machine, LOAD alignment of at least 16 KB,
16 KB aligned GNU_RELRO end for our five built libraries, exact unversioned SONAME, declared dependencies
(these six libraries plus `libc.so`, `libm.so`, `libdl.so`), and companion
exports. `--verify-only` repeats these inspections and verifies the complete
output inventory. A failed build preserves the previous validated output;
unrelated or modified output directories are refused rather than overwritten.

The L1 pipeline needs Signalsmith, so it is always built; `--with-signalsmith`
is accepted and changes nothing. The NDK's `libc++_shared.so` is copied from the selected
ABI sysroot and inspected for 16 KB LOAD alignment, SONAME and closed dependencies. It is exempt only from the FFmpeg-prefix requirement,
never the build-path scan. The required companion exports cover inspection, copy,
local PCM, cast (`media-libav/cast-exports.txt`) and L2 entry points. A
[Skia test build](ci.md#skia-test-builds) adds `libEGL.so` and `libGLESv2.so` to the application
library's dependencies, together with Skia's licenses; no other build may have them.

### Pinned NDK C++ runtime RELRO exception

Only the original, unstripped `libc++_shared.so` from NDK **27.0.12077973** may
use a RELRO end that is not a multiple of 16 KB. Both verifiers require the
exact ABI-specific SHA-256, the exact SONAME, all LOAD alignments at least
16 KB, and the actual safe segment layout. RELRO must end at its containing
LOAD's end; any following writable LOAD must start at or beyond that end
rounded up to 16 KB. Wrong identity, changed bytes or unsafe layout fails.

| ABI | Original runtime SHA-256 |
| --- | --- |
| arm64-v8a | `46b51d661454b9cfaf42c1dc90893b5ad601b7a7ffc2e09d44bb3cc9d20e7ae2` |
| x86_64 | `936e1150309bdae86216f14e493f478d39e588095f1577105856da6d0f24f149` |

This follows [Android's 16 KB page-size guidance](https://developer.android.com/guide/practices/page-sizes#check-relro),
step 2, condition 3 and Example 4:
RELRO may fill an unaligned LOAD tail when later writable data occupies a
different 16 KB page. The linker can protect that page without covering writable
data. For example, the pinned arm64 runtime's RELRO and containing LOAD both
end at `0x143000`; its next writable LOAD starts at `0x146e40`, beyond `0x144000`.
This is a verified layout exception for Google's precompiled runtime, not a
general bypass or a claim that less memory protection is acceptable.

The emitted library facts explicitly mark `libc++_shared.so: RELRO alignment
accepted by pinned NDK runtime exception`, along with NDK version and hash.
NDK upgrades require independently verified new pins in both verifiers; never
strip or patch this runtime to make a mismatch pass. Gradle keeps debug symbols
only for this filename so APK packaging preserves the pinned bytes. Our other five media
libraries retain the strict 16 KB RELRO-end rule and all privacy checks remain.

## Cache and Gradle

Append `--cache-key` to the same command to print only
`key=android-libav-v1-<abi>-<sha256>`. This validates the selected NDK and reads
its compiler version but performs no download or build. Inputs are the pinned
source digest, NDK version, ABI, API 24, FFmpeg configure list, 16 KB page size
and compiler-version output. Changing application, Runtime or companion code
does not rotate this key. Compiler output can differ between host installations;
use the actual emitted key, not a guessed cross-host key.

Cache `<cache>/<key>/` contains only upstream C libraries, headers, signed
source, licenses and build records plus `cache-manifest.json`. Cache hits check
inventory, hashes, source identity and configuration and skip FFmpeg compilation.
The fixed-prefix and binary-path checks also run on cache hits. Older caches
with a machine-specific prefix are rejected with their path and instructions
to select a fresh `--cache` directory; they are never silently reused or
overwritten.
The companion, licenses and source kit are rebuilt after a hit. Never cache
`jniLibs` or an application binary as part of this C cache.

`src-tauri/gen/android/app/media.gradle.kts` runs the host-native xtask before
`merge*JniLibFolders` and `merge*Assets`, with Tauri's `abiList`. It pins the NDK
and sets `packaging.jniLibs.useLegacyPackaging = true`, so the trusted Android
loader can access regular files in `ApplicationInfo.nativeLibraryDir`.

- Gradle output: `src-tauri/gen/android/app/build/generated/bilikara-media/<abi>/`.
- Default C cache: `src-tauri/gen/android/.gradle/bilikara-libav-cache`.
- `BILIKARA_ANDROID_LIBAV_CACHE`: optional absolute C cache directory.
- `BILIKARA_LIBAV_SOURCE_DIR`: optional absolute offline source directory.

Only the generated `jniLibs` and `assets` subdirectories enter the APK. Publish
the generated source-kit ZIP **separately beside the corresponding APK at the
same download location**. CI uploads it as the unarchived artifact
`bilikara-android-libav-9.0.1-arm64-v8a-source-kit.zip`, and the release
collection (`scripts/ci_release.mjs`, `ANDROID_SOURCE_KIT`) publishes it with
that exact filename beside the APK and lists it in `SHA256SUMS`. Releases up to
v0.8.0 lack this asset; their kits must be supplied on request from the
retained build artifacts. The APK's license notice identifies the exact ZIP,
upstream source, version, hash, signer and configure string. The ZIP includes
the original signed archive, licenses, configuration records, companion source,
xtask sources and lockfile, and `REBUILD-ANDROID.md`. Rebuild from the extracted
kit root with its `source/` directory and a fresh output/cache.
The 22 pinned Signalsmith files have exact-path LF rules in `.gitattributes`,
so Windows source kits preserve the upstream bytes recorded in `sources.json`.
Both the checkout and real source-kit tests verify all 22 file hashes.

The APK metadata binds the separate kit by filename and SHA-256. Validate both
files together; the verifier rejects embedded kits, a mismatched kit, missing
licenses, corrupt FFmpeg sources and altered DSP source inventory:

```text
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- verify-android-apk --ndk <absolute-ndk> --abi arm64-v8a --apk <absolute-apk> --source-kit <absolute-source-kit>
```

### Cast self-test samples

`src-tauri/gen/android/app/cast-samples.gradle.kts` packages
`resources/cast-samples/sample-b.ts` and its `SOURCE.md` as uncompressed APK
assets under `cast-samples/`. They are included by default; build with
`-Pbilikara.includeCastSamples=false` (or the equivalent
`ORG_GRADLE_PROJECT_bilikara.includeCastSamples`) to omit them, which also
removes a previously generated copy. `HostCastSamples`/`CastSampleFiles` copy
the asset into the app's private cache only while a self-test or pipeline
check holds the sample lease and delete it afterwards. A build without samples
reports the sample as unavailable in S0/S5 and the pipeline check instead of
substituting other media. `scripts/android_media_check.mjs` checks the asset
against the same Gradle property and its pinned size and SHA-256 (the values
recorded in `SOURCE.md`). A copy left by process death is removed when the shell initializes,
without extracting the sample at startup.

## Android runtime capability

Before starting the Host, the shell reads `ApplicationInfo.nativeLibraryDir`
through JNI and selects `libbilikara_media_libav.so` in that directory.
`useLegacyPackaging=true` makes this an installed regular file. No JavaScript,
HTTP request, application-data directory or PATH lookup selects executable code.
The startup negotiation checks the same ABI/build contract used on desktop.
Casting and the receiver-free pipeline test require both the cast mux and
the L1 exports.

Android cache normalization, media inspection, automatic volume, the Android native
playback engine and casting share this companion configuration. Missing libraries, loader errors, ABI or
layout/build negotiation failures and JNI path failures do not block Host
startup; they only make casting and libav media capabilities unavailable.
Normalization and inspection then use their Rust compatibility route and
record the fallback reason. Automatic volume has no Rust decoder on Android: when
the companion PCM capability is unavailable, the scanner remains unavailable,
with an `automatic-volume-unavailable` event. `android-media-capability`
records startup capabilities and a bounded reason code (for example
`companion_missing`, `companion_negotiation_failed` or
`native_library_dir_unavailable`) without loader paths.
Self-test S0 independently checks the shared cast probe; unavailable casting
returns `cast_backend_unavailable`.

The process caches failed companion loads until the installed file's size,
modification/creation time or availability changes. Repeated normalization,
inspection and casting attempts reuse that failure; automatic volume reports
unavailability once per file identity, including its startup report. A changed
file permits another load and another failure report. Media errors are not
cached, and successful handles keep their normal lifetime.

### Media start offsets

libav normalization keeps the source's presentation offsets and AAC priming edits.
The Rust compatibility route does not: in the test files the picture starts 67 ms
late with B-frames and 146 ms late in a fragmented file, and AAC keeps 1024 priming
samples (21 ms at 48 kHz). Cached songs stay valid whichever route made them, so two
songs can differ by some tens of milliseconds, and somebody who calibrated the
audio/video delay may have to adjust it. `media_routing_android_tests.rs` pins these
starts, so that a change is deliberate.

The foreground service, locks and stop reasons of a running cast are described in
[Android Host](android-host-beta.md#投屏期间的-android-资源).

## Verification

```text
cargo test --manifest-path xtask/Cargo.toml --locked --target host-tuple
npm run test:android-libav
npm run android:build:debug
```

`npm run test:android-libav` includes a real NDK cold and warm build and a
source-kit rebuild: set `BILIKARA_TEST_ANDROID_NDK` to the pinned NDK and
`BILIKARA_TEST_ANDROID_LIBAV_CACHE` to an absolute private cache; set
`BILIKARA_LIBAV_SOURCE_DIR` for offline inputs. Without real build prerequisites,
run only `node --test tests/android_libav_contract.test.mjs tests/android_media_check.test.mjs`
and report the missing real build explicitly.

`npm run test:android-apk` requires `BILIKARA_TEST_ANDROID_APK`,
`BILIKARA_TEST_ANDROID_NDK` and `BILIKARA_TEST_ANDROID_SOURCE_KIT` (the separate
matching ZIP). It checks final binary facts, source contents and corrupt inputs, and
that verification never changes APK bytes.

Set `BILIKARA_TEST_ANDROID_LIBAV_DIR` to the absolute real-built
`<output>/jniLibs/<abi>` directory when running `npm run test:android-libav`.
This enables the binary-string acceptance test for the six real libraries:
it rejects build-directory/home paths and the current builder's username,
and requires the fixed FFmpeg prefix in FFmpeg and companion libraries. Without that input the real-library
test explicitly skips; synthetic ELF tests alone do not qualify this check.

After a real NDK build, repeat the xtask command with `--verify-only`; rerun
without that flag and confirm `Android libav C cache hit` with no FFmpeg rebuild.
For the resulting APK run the selected Android build-tools `apksigner verify`
and `zipalign -c -P 16 -v 4 <apk>`. Inspect the extracted six media libraries
with the selected NDK's `llvm-readelf -W -h -l -d`, and verify the APK's licenses
and absence of a source-kit ZIP in assets. The Rust application `.so` is an
additional APK library outside the six-library media output. Fixture tests
do not qualify an APK, Android loading, or physical DLNA operation.

### Runtime regression checks

Build a same-source native **test** companion with
`xtask libav-companion --test` (see `docs/cast-media-output.md`), keeping shared
library prefixes read-only, and set `BILIKARA_TEST_CAST_COMPANION` to it. On
Windows copy the prefix's FFmpeg DLLs beside the test DLL. The startup matrix
compiles `tests/fixtures/libav_incompatible.c` (ABI version 0, including the
Windows file-descriptor bridge) into an owned temporary directory with the
native `cl.exe` or `cc`, so it tests actual ABI rejection rather than a missing
symbol. Then run:

```text
cargo test --manifest-path rust-runtime/Cargo.toml --lib --features native-host --locked media_routing::android_tests:: -- --include-ignored --nocapture
cargo test --manifest-path rust-runtime/Cargo.toml --lib --features native-host --locked android_media_startup_cache_and_failure_matrix -- --ignored --nocapture
cargo test --manifest-path rust-runtime/Cargo.toml --lib --features native-host --locked experimental_libav::cast_mux:: -- --include-ignored --test-threads=1
cargo test --manifest-path rust-runtime/Cargo.toml --lib --features native-host --locked native_host::cast_session:: -- --include-ignored --test-threads=1
```

Keep the native cast tests serial: the test companion's I/O fault injection
uses process-global counters. Compile-check the Android shell with the selected
NDK compiler and a process-local `LIBCLANG_PATH` for bindgen:

```text
cargo clippy --manifest-path src-tauri/Cargo.toml --lib --target aarch64-linux-android --locked -- -D warnings
```

Run the Kotlin JVM tests in `src-tauri/gen/android` with `./gradlew
:app:testArm64DebugUnitTest -PabiList=arm64-v8a -x :app:rustBuildArm64Debug`.
`HostMediaPlaybackTest` is an instrumentation test that needs a device. Loading the
libraries on Android, the JNI directory lookup, foreground-service behavior and
casting still need the packaged App on a device.
