# Rebuilding the pinned libav libraries and companion

The libraries of every package, on every platform, are built from one source kit:
`bilikara-third-party-sources.zip`. It stands beside the packages on the download page of a version and
holds the signed FFmpeg 9.0.1 archive with its signature and key in `source/`, the companion sources and
the platform recipes in `media-libav/`, the native Signalsmith C++ sources with their MIT licenses and the
independent, locked `xtask` source. It contains no application Runtime and no binaries. `records/` shows the
configuration of the Android build; the packages of iOS and Android keep that of their own.

## Desktop

Build on the matching native runner: x64 or ARM64 Windows with MSVC, macOS or Linux. You need the
repository's Rust toolchain, a C11 and a C++17 compiler, a shell, make, GPG and the platform
utilities. Windows uses MSYS2 only for shell and make; everything native is compiled with MSVC, C
with `/MD` and the companion's DSP with `/std:c++17 /MD /EHsc`. POSIX builds honor `CXX` (default
`c++`) and link the system's C++ runtime. All platforms link swresample.

From the kit root (the directory containing `media-libav/` and `xtask/`), choose an absolute prefix
and an independent work directory, both outside the kit:

```sh
export BILIKARA_LIBAV_PREFIX=/absolute/generated/libav-prefix
export RUNNER_TEMP=/absolute/generated/libav-work
# Optional local archive input; signatures are still checked against the pin.
export BILIKARA_LIBAV_SOURCE_DIR="$PWD/source"
bash media-libav/build-posix-libraries.sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  libav-companion --prefix "$BILIKARA_LIBAV_PREFIX" --out "$BILIKARA_LIBAV_PREFIX/bin" --test
```

On Windows first enter the matching native MSVC environment, then run `build-windows-libraries.sh`
inside MSYS2 and the same `libav-companion` command. Without `BILIKARA_LIBAV_SOURCE_DIR` the recipes
download the archive, its signature and the key from ffmpeg.org. The signature must come from
`FCF986EA15E6E293A5644F10B4322F04D67658D8`.

In the full repository, `build-posix.sh`, or `build-windows.sh` followed by `prepare-windows.ps1`,
also build the Runtime test drivers and collect the release dependencies. These stages need the
application source and do not work from a kit.

All builds disable programs and network support. macOS adds VideoToolbox with its H.264 encoder.
Windows adds Media Foundation and D3D11VA; the system DLLs are loaded at run time and no codec is
shipped.

**macOS** (and iOS) also compiles `composite_metal.m`, the Metal half of composited casting, and links
the Metal, CoreVideo and Foundation frameworks. The system compiles its kernels from source at first
use, so no metallib is built or shipped. macOS links CoreGraphics too; without it Metal offers a
command line process no default device.

**Windows** includes `composite_d3d11.c` and needs no further import library: `d3d11.dll`, `dxgi.dll`
and `d3dcompiler_47.dll` are loaded from System32 only when the GPU path is used. `--test` also
compares its shaders with `composite.c` on Microsoft's software adapter.
`BILIKARA_REQUIRE_D3D11=1` makes a missing adapter an error instead of a reported skip.

### Cache

`xtask libav-cache` prints the cache key and saves or restores the upstream C output before any
companion or driver is built. It checks the target and toolchain, hashes, paths, links, sources,
licenses and the libraries themselves. Changes to the companion, DSP or Runtime do not change the key;
rebuild the companion from current sources after a restore.

Desktop FFmpeg already includes the Matroska demuxer, H.264/HEVC/AV1 parsers,
H.264/HEVC decoders, audio decoders and AAC encoder. The desktop configure
recipe and upstream cache key stay unchanged. Both mobile recipes add
`matroska` to demuxers, `hevc,av1` to parsers and `hevc` to decoders,
changing the Android configure-derived key. In 9.0.1, the HEVC parser alone
does not expose the SPS reorder depth needed for Matroska B pictures.
No new external library, program, network protocol or swscale is required.
Check `records/config_components.h` on every platform. An AV1 parser alone
does not supply playback or thumbnails.

### BBDown

`xtask prepare-bbdown OUTPUT_DIR` downloads the pinned BBDown 1.6.3 over HTTPS, checks its SHA-256 and
ZIP and runs its `--help`. No package contains BBDown and no build needs this command. Its MIT license
stays in `third_party/` with the tool's source.

## Android

The Android libraries use the same companion sources with a smaller LGPL-only codec profile, NDK
**27.0.12077973**, API 24 and 16 KiB ELF alignment. Supported ABIs are `arm64-v8a` and `x86_64`. In the
application checkout Gradle runs the tool for the ABI that Tauri selected (`app/media.gradle.kts`).

From the kit root, with Rust, bash, make, gcc, curl, tar, gpg, gpgv and the NDK installed:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  android-libav --ndk /absolute/sdk/ndk/27.0.12077973 --abi arm64-v8a \
  --source-dir "$PWD/source" --cache /absolute/private/android-c-cache \
  --out /absolute/private/android-media
```

Omit `--source-dir` to download the pinned files. The archive digest and the signing fingerprint are
checked before extraction; `gpgv` needs no signing agent. Windows hosts also need MSYS2 for the POSIX
tools, while NDK clang is selected explicitly. `--cache-key` prints the key of the upstream C cache and
`--verify-only` checks an existing output. The cache holds only signed FFmpeg sources, libraries,
headers, licenses and build records.

The output has three parts:

- `jniLibs/<abi>/`: the four FFmpeg libraries, the companion and the NDK's C++ runtime. Gradle packages
  them so that Android extracts them into the application's native library directory. Do not substitute
  host libraries or run FFmpeg programs on the device.
- `assets/bilikara-media/<abi>/`: licenses and public build metadata.
- `sources/bilikara-third-party-sources.zip`: the source kit of all packages. No package holds a copy.
  Publish it beside them at the same download location; the APK's notice and
  `build-info.json` bind it by file name and SHA-256.

Check the final APK together with its kit after signing and `zipalign`:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- verify-android-apk --ndk /absolute/sdk/ndk/27.0.12077973 --abi arm64-v8a --apk /absolute/app.apk --source-kit /absolute/bilikara-third-party-sources.zip
BILIKARA_TEST_ANDROID_NDK=/absolute/sdk/ndk/27.0.12077973 BILIKARA_TEST_ANDROID_APK=/absolute/app.apk \
  BILIKARA_TEST_ANDROID_SOURCE_KIT=/absolute/bilikara-third-party-sources.zip npm run test:android-apk
```

The verifier checks the libraries with their dependencies and alignment, the licenses and build facts, and
the sources in the kit. The APK signature and ZIP alignment are checked separately with the Android
build-tools. None of this shows that the app runs on a phone.

The repository's `docs/android-libav.md` describes the output, the Gradle integration and the runtime
behavior in detail.

## iOS cast companion artifact check

ARM64 iPhoneOS builds through `scripts/ios.mjs build` construct the companion with xtask and embed it in
the app, for unsigned device builds as well as signed Ad Hoc builds. They need Xcode with its iPhoneOS
SDK, GnuPG (`gpg` and `gpgv`) and the pinned Rust toolchain. Simulator and compile-only builds have no
device framework.

```sh
node scripts/ios.mjs build --debug --target aarch64 --no-sign --ci
python3 scripts/verify_ios_unsigned.py cast /absolute/candidate.ipa \
  --objdump "$(xcrun --find llvm-objdump)"
```

To rebuild only the framework, which also works from a kit:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  ios-libav --out /absolute/output/BilikaraMedia.framework \
  --source-dir /absolute/kit/source
```

Omit `--source-dir` to download the pinned files. Device builds of the app also accept
`BILIKARA_LIBAV_SOURCE_DIR`. The source digest, signer and codec profile are the same as for Android. iOS
adds VideoToolbox H.264 decoding and encoding and a software MPEG-2 encoder for composited casting: H.264
is preferred at 1080p, and MPEG-2 is the 720p fallback where the receiver permits it.

The framework links static FFmpeg archives and is loaded dynamically, which keeps signing and dependency
resolution within one framework. It targets ARM64 iPhoneOS 15.0 with the install name
`@rpath/BilikaraMedia.framework/BilikaraMedia`.

Its `Licenses/` directory contains the original notices, the FFmpeg configuration of this build and the name
of the source kit, which has everything needed to rebuild and replace the framework. Re-embedding a rebuilt framework requires signing the app under your own Apple
authorization.

Both Bundle lanes check architecture, platform, dependencies, the exports listed in `cast-exports.txt`
and the licenses. The unsigned lane requires unsigned code, the Ad Hoc lane checks both signatures. At
run time the app negotiates the ABI and the receiver's capabilities independently of packaging. These
checks do not show casting or playback on a device.
