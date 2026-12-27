#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

# iPhoneOS compiler/linker adapter. xtask supplies verified source and the
# shared Android/iOS L0/L1 profile before invoking this recipe.
set -euo pipefail
work=$1
version=$2
shift 2
repo=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)
sdk=$(xcrun --sdk iphoneos --show-sdk-path)
target=arm64-apple-ios15.0
source="$work/ffmpeg-$version"
prefix="$work/bilikara-ios-libav"
records="$work/prefix/records"
(
  cd "$source"
  SDKROOT="$sdk" ./configure --prefix=/bilikara-ios-libav --target-os=darwin --arch=aarch64 \
    --enable-cross-compile --disable-autodetect --disable-asm \
    --disable-programs --disable-doc --disable-debug --disable-network --disable-shared \
    --enable-static --enable-pic --disable-avdevice --disable-avfilter --disable-swscale \
    --enable-swresample --cc='xcrun --sdk iphoneos clang' \
    --ar='xcrun --sdk iphoneos ar' --ranlib='xcrun --sdk iphoneos ranlib' \
    "--extra-cflags=-target $target" "--extra-ldflags=-target $target" "$@"
  SDKROOT="$sdk" make -j4
  SDKROOT="$sdk" make install DESTDIR="$work"
  sed -n 's/^#define FFMPEG_CONFIGURATION /#define BM_BUILD_CONFIG /p' config.h >"$work/build_config.h"
  test -s "$work/build_config.h"
  cp config.h config_components.h "$records/"
)

flags=(-target "$target" -isysroot "$sdk" -O2 -fPIC -fvisibility=hidden "-ffile-prefix-map=$repo=/bilikara")
framework="$work/BilikaraMedia.framework"
mkdir -p "$framework/Licenses"
xcrun --sdk iphoneos clang "${flags[@]}" -std=c11 -I"$prefix/include" -I"$work" -c "$repo/probe.c" -o "$work/probe.o"
xcrun --sdk iphoneos clang "${flags[@]}" -std=gnu11 -fobjc-arc -Wall -Wextra -Werror -I"$prefix/include" -c "$repo/composite_metal.m" -o "$work/composite_metal.o"
xcrun --sdk iphoneos clang++ "${flags[@]}" -std=c++17 -c "$repo/stretch.cpp" -o "$work/stretch.o"
xcrun --sdk iphoneos clang++ "${flags[@]}" -dynamiclib -Wl,-no_adhoc_codesign \
  -Wl,-install_name,@rpath/BilikaraMedia.framework/BilikaraMedia '-Wl,-exported_symbol,_bm_*' \
  "$work/probe.o" "$work/composite_metal.o" "$work/stretch.o" "$prefix/lib/libavformat.a" "$prefix/lib/libavcodec.a" \
  "$prefix/lib/libswresample.a" "$prefix/lib/libavutil.a" \
  -framework CoreFoundation -framework CoreMedia -framework CoreVideo -framework VideoToolbox \
  -framework Foundation -framework Metal \
  -o "$framework/BilikaraMedia"
cat >"$framework/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.bilikara.media</string>
  <key>CFBundleName</key><string>BilikaraMedia</string>
  <key>CFBundleExecutable</key><string>BilikaraMedia</string>
  <key>CFBundlePackageType</key><string>FMWK</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
  <key>MinimumOSVersion</key><string>15.0</string>
</dict>
</plist>
PLIST
cp "$source/COPYING.LGPLv2.1" "$source/LICENSE.md" "$work/prefix/licenses/"
cp "$work/prefix/licenses/"* "$framework/Licenses/"
cp "$repo/signalsmith/LICENSE.txt" "$framework/Licenses/Signalsmith-Stretch.txt"
cp "$repo/signalsmith/signalsmith-linear/LICENSE.txt" "$framework/Licenses/Signalsmith-Linear.txt"
plutil -lint "$framework/Info.plist"
xcrun vtool -show-build "$framework/BilikaraMedia"
