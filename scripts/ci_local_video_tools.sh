#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

# Ubuntu 24.04's encoders are sufficient, but its FLV muxer and probe are
# too old. Build only the two test programs against the prepared shared
# libraries. Never install either program or write into the product prefix.
set -euo pipefail
prefix=${1:?prepared Linux prefix required}
work=${2:?new work directory required}
test "$(uname -s)" = Linux
test "${prefix:0:1}" = /
test "${work:0:1}" = /
archive="$prefix/source/ffmpeg-9.0.1.tar.xz"
sha=cf38e0e28c7e5605942c4a77755349b0145804a397af37eb1fb4c77cb237f635
test "$(sha256sum < "$archive" | cut -d' ' -f1)" = "$sha"
mkdir "$work"
cd "$work"
tar -xJf "$archive" --strip-components=1
# FFmpeg splits extra flags on whitespace. Keep the prefix in a compiler
# response file as in the POSIX library recipe.
linker_flag="-Wl,-rpath,$prefix/lib"
linker_flag="${linker_flag//\\/\\\\}"
linker_flag="${linker_flag//\"/\\\"}"
printf '"%s"\n' "$linker_flag" > libav-linker-flags.rsp
./configure --disable-autodetect --disable-debug --disable-doc --disable-programs \
  --enable-ffmpeg --enable-ffprobe --disable-static --enable-shared --disable-x86asm \
  --disable-avdevice --disable-swscale --enable-swresample --disable-network \
  --extra-ldflags=@libav-linker-flags.rsp
existing=()
for name in avutil avcodec avformat avfilter swresample; do
  file="lib$name/lib$name.so"
  cp -L "$prefix/lib/lib$name.so" "$file"
  existing+=(-o "$file")
done
make -j2 "${existing[@]}" ffmpeg ffprobe
mkdir probe
mv ffprobe probe/
./ffmpeg -version
./probe/ffprobe -version
