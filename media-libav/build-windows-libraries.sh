#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
# Copied, translated or ported code keeps this notice and NOTICE.

# Windows runner only: MSYS2 provides shell/make, MSVC builds all native code.
set -euo pipefail
case "${VSCMD_ARG_TGT_ARCH:-}" in
  x64) ffmpeg_arch=x86_64; rust_arch=x86_64; asm_flag=--disable-x86asm ;;
  arm64) ffmpeg_arch=aarch64; rust_arch=aarch64; asm_flag=--disable-asm ;;
  *) echo 'Expected native x64 or ARM64 MSVC environment' >&2; exit 1 ;;
esac
export BILIKARA_LIBAV_TARGET="$rust_arch-pc-windows-msvc"
repo="$(pwd)"
source "$repo/media-libav/xtask.sh"
prefix="$(cygpath -m "$BILIKARA_LIBAV_PREFIX")"
work="$(cygpath -u "$RUNNER_TEMP")/bilikara-ffmpeg-source"
compiler_dir="$(cygpath -u "$VCToolsInstallDir")/bin/Host${VSCMD_ARG_HOST_ARCH}/${VSCMD_ARG_TGT_ARCH}"
export PATH="$compiler_dir:$PATH"
paths=(libav-cache check-paths "$prefix" "$(cygpath -m "$work")")
if [ -n "${BILIKARA_LIBAV_CACHE:-}" ]; then paths+=("$BILIKARA_LIBAV_CACHE"); fi
bilikara_xtask "${paths[@]}"
version=9.0.1
url="https://ffmpeg.org/releases/ffmpeg-${version}.tar.xz"
if [ "${BILIKARA_LIBAV_CACHE_HIT:-false}" = true ]; then
  bilikara_xtask libav-cache restore "$BILIKARA_LIBAV_CACHE" "$prefix"
else
  mkdir -p "$prefix/source" "$prefix/licenses" "$prefix/records" "$work"
  trap 'test ! -f "$work/ffmpeg-9.0.1/ffbuild/config.log" || cp "$work/ffmpeg-9.0.1/ffbuild/config.log" "$prefix/records/config.log"' EXIT
  if [ -n "${BILIKARA_LIBAV_SOURCE_DIR:-}" ]; then
    for name in "ffmpeg-${version}.tar.xz" "ffmpeg-${version}.tar.xz.asc" ffmpeg-devel.asc; do
      cp "$BILIKARA_LIBAV_SOURCE_DIR/$name" "$prefix/source/$name"
    done
  else
    curl --fail --location --retry 5 --retry-all-errors --retry-max-time 90 --connect-timeout 15 --max-time 120 "$url" -o "$prefix/source/ffmpeg-${version}.tar.xz"
    curl --fail --location --retry 5 --retry-all-errors --retry-max-time 90 --connect-timeout 15 --max-time 120 "$url.asc" -o "$prefix/source/ffmpeg-${version}.tar.xz.asc"
    curl --fail --location --retry 5 --retry-all-errors --retry-max-time 90 --connect-timeout 15 --max-time 120 https://ffmpeg.org/ffmpeg-devel.asc -o "$prefix/source/ffmpeg-devel.asc"
  fi
  # Same pinned official release signer used by the accepted Linux 9.0.1 build.
  mkdir -p "$work/keyring"
  chmod 700 "$work/keyring"
  gpg --homedir "$work/keyring" --no-autostart --batch --import "$prefix/source/ffmpeg-devel.asc"
  gpg --homedir "$work/keyring" --no-autostart --batch --status-fd 1 --verify \
    "$prefix/source/ffmpeg-${version}.tar.xz.asc" "$prefix/source/ffmpeg-${version}.tar.xz" \
    > "$prefix/records/signature.log" 2>&1
  grep -F '[GNUPG:] VALIDSIG FCF986EA15E6E293A5644F10B4322F04D67658D8 ' "$prefix/records/signature.log"
  # GNU tar must treat the Windows drive-letter archive path as a local file.
  tar --force-local -xf "$prefix/source/ffmpeg-${version}.tar.xz" -C "$work"
  cd "$work/ffmpeg-${version}"
  # Preserve the accepted codec/demuxer corpus; no --disable-everything pruning.
  # /MD is required: fd protocol and companion must share the UCRT fd table.
  # Media Foundation gives the composited cast (L2) the system's H.264
  # encoder (h264_mf, hardware MFT first); FFmpeg loads mfplat.dll from
  # System32 at run time, and no codec ships with the package. FFmpeg 9's
  # mfenc.c uses D3D11 types unconditionally, so it needs d3d11va as well
  # (d3d11.dll/dxgi.dll are also loaded at run time, never packaged).
  ./configure --prefix="$prefix" --toolchain=msvc --arch="$ffmpeg_arch" --target-os=win64 \
    --extra-cflags=-MD --extra-cxxflags=-MD --disable-autodetect --disable-debug \
    --disable-doc --disable-programs --disable-static --enable-shared "$asm_flag" \
    --disable-avdevice --disable-swscale --enable-swresample --disable-network \
    --enable-mediafoundation --enable-d3d11va \
    2>&1 | tee "$prefix/records/configure.log"
  make -j4 2>&1 | tee "$prefix/records/build.log"
  make install 2>&1 | tee "$prefix/records/install.log"
  cp COPYING* LICENSE.md "$prefix/licenses/"
  cp config.h config_components.h ffbuild/config.mak "$prefix/records/"
  cp ffbuild/config.log "$prefix/records/config.log"
  if [ -n "${BILIKARA_LIBAV_CACHE:-}" ]; then
    bilikara_xtask libav-cache snapshot "$prefix" "$BILIKARA_LIBAV_CACHE"
  fi
fi
