# Native libav packages

Windows, macOS and Linux x64/ARM64 bundles use FFmpeg 9.0.1 and the companion
built from the same signed source on a native runner. The normal media route
negotiates libav at the operation boundary. Desktop builds disable FFmpeg
programs (`--disable-programs`) and ship only the companion/library closure.
FFmpeg/ffprobe execution remains disabled in the frozen experiment; BBDown,
yt-dlp and aria2c are allowed. Legacy CLI source helpers remain for compatibility
tests but do not supply a packaged media fallback.

Set an absolute `BILIKARA_LIBAV_PREFIX`, then run `build-posix.sh` or, in the
native MSVC environment, `build-windows.sh` and `prepare-windows.ps1`.
`npm run build` / `xtask build-backend` require that complete prefix, including source, license,
build records, native drivers and the verified private dependency closure.
Windows requires the shared MSVC CRT; MSYS2 supplies build tools only.

CI tests use `ubuntu-latest`, `windows-latest` and `macos-latest`. Distributed
bundles cover Windows and macOS x64/ARM64 only; Linux remains available for
source builds. Branch artifacts and their ZIP archives end with the sanitized
branch name (for example, `bilikara-windows-x64-work-v0.8.0.zip`). Tagged archives
retain the `bilikara-v0.8.0-windows-x64.zip` format.
Application ZIPs are uploaded directly with `archive: false`, without an outer
artifact ZIP. The platform test jobs own native-media behavioral validation;
bundle jobs build, stage, structurally verify, sign, archive and run a frozen
backend smoke check before upload.
They do not publish separate diagnostics artifacts.

Every bundle includes source and license records. Build-only native test drivers,
the fault-injection companion, smoke launchers and smoke result files are never
staged into the application bundle. POSIX dependencies use
`$ORIGIN` or `@loader_path`; macOS signing runs after final native-file staging.
The mandatory Rust libraries do not link to libav at process startup.

CI extracts each archive into a new path containing spaces and Unicode and
performs structural, architecture and signing checks. Native-media tests cover
default routing and retained legacy helper behavior, same-build comparisons, native
cache routing, cancellation and publication collisions before bundle
publication. The source-tree diagnostic drivers and fault companion remain
test-only and are never loaded by normal application calls.

Automated synthetic checks do not establish manual device playback or real
Hi-Res acceptance. Those checks retain their separately recorded status.

The companion includes `ear_audio.c` and the independent ear-monitor ABI
(documented in `EAR_AUDIO.md`), alongside the shared `cast_audio.c`/`cast_mux.c`
implementation. Source/rebuild kits include these files and `probe.h`/`probe.c`
ABI wiring. Existing AAC encoding, MP4 muxing and swresample suffice on desktop
and Android; no libav configure flags or upstream C cache keys change. Rebuild
the companion from current sources after restoring the C-only cache.
