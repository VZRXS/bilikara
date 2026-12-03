#!/usr/bin/env bash
# Build one iPhoneOS ARM64 framework from the signed FFmpeg source kit.
set -euo pipefail
if [[ $# != 2 || $2 != /*/BilikaraMedia.framework || -e $2 || -L $2 ]]; then
  echo 'Usage: bash media-libav/build-ios-cast.sh SIGNED_SOURCE_DIR /absolute/new/BilikaraMedia.framework' >&2
  exit 2
fi
if [[ $(uname -s) != Darwin ]]; then
  echo 'The cast companion requires the iPhoneOS SDK and Apple linker.' >&2
  exit 1
fi

source_dir=$(cd "$1" && pwd -P)
destination="$(cd "$(dirname "$2")" && pwd -P)/BilikaraMedia.framework"
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
sdk=$(xcrun --sdk iphoneos --show-sdk-path)
target=arm64-apple-ios15.0
archive=ffmpeg-9.0.1.tar.xz
work=$(mktemp -d "${TMPDIR:-/tmp}/bilikara-ios-cast.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT
mkdir -m 700 "$work/keyring"
cp "$source_dir/$archive" "$source_dir/$archive.asc" "$source_dir/ffmpeg-devel.asc" "$work/"
(
  cd "$work"
  printf '%s  %s\n' 'cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635' "$archive" | shasum -a 256 --check
  gpg --batch --no-autostart --homedir "$work/keyring" --import ffmpeg-devel.asc
  gpg --batch --homedir "$work/keyring" --status-fd 1 --verify "$archive.asc" "$archive" >signature.log
  grep -F '[GNUPG:] VALIDSIG FCF986EA15E6E293A5644F10B4322F04D67658D8 ' signature.log
  tar -xf "$archive"
  cd ffmpeg-9.0.1
  SDKROOT="$sdk" ./configure --prefix=/bilikara-ios-libav --target-os=darwin --arch=aarch64 \
    --enable-cross-compile --disable-autodetect --disable-everything --disable-asm \
    --disable-programs --disable-doc --disable-debug --disable-network --disable-shared \
    --enable-static --enable-pic --disable-avdevice --disable-avfilter --disable-swscale \
    --enable-swresample --cc='xcrun --sdk iphoneos clang' \
    --ar='xcrun --sdk iphoneos ar' --ranlib='xcrun --sdk iphoneos ranlib' \
    "--extra-cflags=-target $target" "--extra-ldflags=-target $target" \
    --enable-decoder=aac,flac,h264,eac3,ac3,mp3,opus --enable-encoder=aac \
    --enable-demuxer=mov,flac,mpegts --enable-muxer=mp4,flac,mpegts,adts \
    --enable-parser=aac,flac,h264,eac3,ac3,mpegaudio,opus --enable-protocol=file,fd \
    --enable-bsf=h264_mp4toannexb,extract_extradata,aac_adtstoasc
  SDKROOT="$sdk" make -j4
  SDKROOT="$sdk" make install DESTDIR="$work"
  sed -n 's/^#define FFMPEG_CONFIGURATION /#define BM_BUILD_CONFIG /p' config.h >"$work/build_config.h"
  test -s "$work/build_config.h"
)

prefix="$work/bilikara-ios-libav"
flags=(-target "$target" -isysroot "$sdk" -O2 -fPIC -fvisibility=hidden "-ffile-prefix-map=$repo=/bilikara")
framework="$work/BilikaraMedia.framework"
mkdir -p "$framework/Licenses"
xcrun --sdk iphoneos clang "${flags[@]}" -std=c11 -I"$prefix/include" -I"$work" -c "$repo/probe.c" -o "$work/probe.o"
xcrun --sdk iphoneos clang++ "${flags[@]}" -std=c++17 -c "$repo/stretch.cpp" -o "$work/stretch.o"
xcrun --sdk iphoneos clang++ "${flags[@]}" -dynamiclib -Wl,-no_adhoc_codesign \
  -Wl,-install_name,@rpath/BilikaraMedia.framework/BilikaraMedia '-Wl,-exported_symbol,_bm_*' \
  "$work/probe.o" "$work/stretch.o" "$prefix/lib/libavformat.a" "$prefix/lib/libavcodec.a" \
  "$prefix/lib/libswresample.a" "$prefix/lib/libavutil.a" -o "$framework/BilikaraMedia"
cat >"$framework/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.bilikara.media</string>
  <key>CFBundleName</key><string>BilikaraMedia</string>
  <key>CFBundleExecutable</key><string>BilikaraMedia</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>9.0.1</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
  <key>MinimumOSVersion</key><string>15.0</string>
</dict></plist>
PLIST
cp "$work/ffmpeg-9.0.1/COPYING.LGPLv2.1" "$work/ffmpeg-9.0.1/LICENSE.md" "$framework/Licenses/"
cp "$repo/signalsmith/LICENSE.txt" "$framework/Licenses/Signalsmith-Stretch.txt"
cp "$repo/signalsmith/signalsmith-linear/LICENSE.txt" "$framework/Licenses/Signalsmith-Linear.txt"
plutil -lint "$framework/Info.plist"
xcrun vtool -show-build "$framework/BilikaraMedia"
# Refuse an existing destination even if another build created it meanwhile.
mkdir "$destination"
cp -R "$framework/." "$destination/"
printf '%s\n' "$destination"
