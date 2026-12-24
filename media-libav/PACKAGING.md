# libav in desktop packages

Desktop packages ship FFmpeg 9.0.1 as shared libraries together with the media companion, both built
on a native runner of the same platform and architecture. They contain no FFmpeg or ffprobe program
and no BBDown. The application negotiates libav when an operation needs it, and the Host does not link
to it at process startup; packaging refuses a Host that does.

Android and iOS build their own variants; see [REBUILD](REBUILD.md#android).

## Preparing the prefix

Set `BILIKARA_LIBAV_PREFIX` to an absolute private directory. Then run `media-libav/build-posix.sh`, or in
the native MSVC environment `media-libav/build-windows.sh` followed by `media-libav/prepare-windows.ps1`.
The [rebuild guide](REBUILD.md) explains the steps and the cache.

`npm run build` and `xtask build-backend` need this complete prefix. They check:

- `bin/ffmpeg-runtime.json` (schema 1, version 9.0.1, a libav-only build) and its target,
- every library it lists, including the companion,
- the signed source archive, the LGPL license and `build-info.json`.

An incomplete or foreign prefix fails; there is no fallback to system libraries.

## Package content

- Only the companion and its private dependency closure are staged. The test companion, the
  verification drivers and their results stay in the prefix, and the package check rejects them.
- Libraries find each other through `$ORIGIN` on Linux and `@loader_path` on macOS. macOS signs after the
  last native file is in place.
- Windows needs the shared MSVC runtime. The collector copies the required DLLs from the selected
  redistributable directory and keeps the MSVC license records with the libav licenses. MSYS2 supplies
  build tools only.
- `license/` contains the FFmpeg and Signalsmith licenses and `THIRD_PARTY_SOURCES/`: the signed FFmpeg
  source, the companion sources, the recipes and the locked `xtask` sources. A user can rebuild and replace
  the libraries and the companion with them.

Package layout, verification and signing are described in
[native desktop](../docs/native-desktop.md#package-layout), and the jobs that build and check packages in
[CI and Bundle](../docs/ci.md). Synthetic checks in CI do not establish playback on a device.
