# Version roadmap

This roadmap records current product direction and ownership. It is not a build receipt or a release announcement. Releases require their own artifact and device acceptance; no dates are assigned. User instructions belong in [quick start](quick-start.md) and [upgrading](upgrading.md); implementation commands belong in [native desktop](native-desktop.md).

## v0.9 — native playback, mobile Hosts and shared UI

v0.9 Preview 1 adds a GStreamer playback engine (`media-engine/`) to the Linux
x86_64 desktop shell as a user-selectable backend beside Legacy / Compatibility
Mode. It executes only programs that Rust AppState authorized and never selects
Next or writes history. It is qualified on virtual output only. Remaining work:
physical Linux displays and audio devices, PipeWire, Audience-window
acceptance, gapless preloading, Windows/macOS adapters and DLNA/Pure K receiver
hardware. See the [release notes](releases/v0.9.0-preview.1.md).

The current source also includes experimental native playback candidates for
Android, iOS, macOS and Windows, with Legacy defaults and platform-specific
admission. The [playback execution guide](media-backend.md) defines their real
capabilities and retirement requirements; those implementations do not imply
physical-output qualification. Android and iOS run the shared Rust Host in
process. Current iOS work includes packaged self-test samples, Files/system
sharing, read-only GitHub release checks, shared WebKit capability fallbacks
and an isolated in-app Remote with authoritative paused return. APK/IPA
construction, signing and actual device acceptance remain distinct. See the
[Android](android-host-beta.md), [iOS](ios-host.md) and [CI](ci.md) guides.

Preserve the approved shared UI while refining actual component behavior.
Update `AGENTS.md` and the relevant durable specification whenever entry paths,
platform boundaries or component ownership change; keep run-specific audit
receipts outside the roadmap.

## v0.8 — delivered convergence and compatibility constraints

**Stable v0.8.0 has shipped.** The following records delivered migration and compatibility constraints, rather than the current implementation scope. Preserve established behavior and subsequent fixes. A source commit or an Actions development artifact is not a public release.

### Delivered ownership

- Native desktop products use the Rust HTTP/SSE Host, shared services and one authoritative `AppState`. No Python interpreter, PyInstaller payload or Python FFI library is shipped. The runtime migration is complete.
- Independent `xtask` owns development preparation, Host/updater release construction, Tauri assembly, compliance and macOS nested signing. Normal entries are `prepare:desktop`, `npm run build`, and CI's split `build-backend` / `assemble-desktop`.
- Libav prerequisites, C-only verified caches, actual-library probes, C companion construction and dependency collection use Rust plus pinned shell/MSVC recipes. Historical BBDown build preparation used `prepare-bbdown`; v0.9 native products no longer bundle or execute it. Replaced Python producers and construction references are deleted.
- Extracted-package qualification uses `verify-native-desktop` and actual installed Host execution. Construction, media, frontend and native business/HTTP/browser regressions use existing Rust/Node entries; replaced Python drivers and unused policy copies are deleted. Real-library checks run after their required prefix is prepared.
- Windows/macOS bundle jobs retain native architecture, signing, extraction/round-trip, Host and updater checks. Linux local/native fixtures do not substitute for foreign platform execution, physical displays, Android devices or user acceptance.

### Stable release experience and acceptance

- Current additions include native YouTube single-video quick requests and stable-ID session-user editing, with synchronized device names and immutable historical request labels. Shared components serve Host, local Remote and public Remote.
- Preserve queue rotation, priority/manual placement, stale command rejection, archived-session export, authentication and data recovery. Stabilize playback recovery, fullscreen and audience-video geometry against the released desktop baseline; shared user editors retain keyboard focus, bounded geometry and entry/exit motion across navigation and window resizing.
- Updates include the external updater's readiness acknowledgement, recovery and restart-failure reporting. Validate actual installed packages; describe the one-time full-package transition from published older versions honestly.
- Desktop first initialization offers confirmed import from known bilikara data locations, with manual folder selection. Failed confirmed legacy sources are isolated into recoverable backups; declining or failed import allows normal startup without repeated offers, and native reopening bypasses discovery. The separate offline tool remains usable after first launch, converting legacy records or copying validated native data with complete backups, explicit replacement consent, active-Host locking and recovery. Successful GUI import moves source data into a recoverable backup. Storage defaults remain unchanged; native platform/package acceptance still applies.
- Host source management combines persistent ordering and batch removal with selection. Pull completion waits for captured gestures; real edit conflicts still cancel stale work. Remote gains Restart and touch playback-sheet gestures, with native inputs and scrolling retaining priority.
- Startup update/channel preferences persist across native restarts and port changes; a busy update operation defers rather than loses the startup check. Quality and HiRes changes apply to newly created downloads, while cancellation closes an old transfer before replacement.
- Internet Remote reports transport, authentication and synchronization stages. Trusted optional TURN configuration is application-ready; the independent signaling service still needs its companion issuance contract before relay activation. Local relay tests do not establish public deployment or venue reachability.
- Subsequent releases require artifact qualification and explicit publication approval. Passing CI does not establish venue audio/video, physical dual-screen behavior or every network/provider condition.

### Remaining Python and retirement

The retained Python application and frozen references now live in `deprecated/bilikara/`. Explicit compatibility development uses `python deprecated/run_source.py -m bilikara`; the stable shell/debug wrappers forward to the same runner. It preserves logical imports and actual resource/data/FFI roots without exposing a root package shim or requiring global `PYTHONPATH`. HTTP/FFI transport, yt-dlp orchestration and explicit media-CLI smoke/failure coverage remain real consumers, not native product dependencies. Keep their dependencies and strict Rust-backed gates until faithful replacements exist; active Python build/IPA/publication tools are classified by responsibility and remain outside the deprecated app.

Third-party rebuild toolchains and AWS CLI publication may have Python dependencies. Do not hide them inside Actions/containers or claim all CI is Python-free. Continue retirement only when a concrete duplicate or obsolete maintenance path disappears without slower normal feedback, harder diagnosis or lost coverage. Simple Python adapters and tests may remain. Test-language/file counts alone do not establish completeness; a zero-Python test repository is **not** a product-readiness gate.

### Preserved release constraints

Reliable desktop behavior, preserved data and layouts, recoverable upgrades and accurate platform limits remain required. Keep state and new business functionality Rust-owned. Approved v0.9 UI/mobile work is part of the current source; the historical v0.8 stabilization scope does not prohibit it. Mobile acceptance does not replace desktop gates, and a shared implementation does not certify every platform.

## Downloading and media

Rust Native remains the default downloader; shared Rust services own scheduling, retries, cancellation, validation and atomic publication. DownKyi/aria2c remains an explicit alternative with accepted pins. BBDown is deprecated from v0.9: native packages no longer bundle it and the native Host no longer runs it (the code remains commented for reference). Packaged media uses in-process libav, without FFmpeg/ffprobe programs; external test oracles remain test dependencies. Resume/proxy/crash-recovery work follows validated needs rather than a new engine or source-policy rewrite.

## Shared UI, mobile and casting

Desktop, Android and iOS Hosts plus local/public Remote share components, actions and layout definitions, with narrow platform/role adapters. Compact desktop retains desktop navigation; mobile navigation is selected by platform and measured space. Refine component roles, typography, geometry, surfaces, focus, motion and asynchronous guards while preserving media nodes and drafts. Reference Apple HIG, Microsoft Fluent, then Google Material where they fit the existing product; record approved component rules in `AGENTS.md`.

Standalone Android and iOS Hosts and APK/IPA build lanes are implemented. Remote remains a Host-served or public-room webpage. Mobile backends use shared Rust services in process, with native adapters handling their actual permissions and lifecycle; no Python, sidecar or media CLI is required. Android has its own process-switch/bundled-Remote path. iOS keeps an isolated ephemeral peer page and a Rust suspension lease, returns paused and does not inherit Android’s resource fallback. Distribution/installability and device support must follow the platform guides rather than the existence of a build target.

Continue Android/iOS lifecycle, local-network, external-display and receiver validation. iOS 15.0 is a deployment floor; the shared Host/Audience fallback targets known missing capabilities on 15.4+, without qualifying older peer Remote pages. Multicast entitlement, Wi-Fi APIs and background execution retain their actual platform limits; no iOS PiP keep-alive is currently implemented. Existing experimental casting uses Rust-served HTTP media and shared session/target/controller ownership, with actual receiver checks. DLNA playback, system mirroring and an independent audience display are separate capabilities; none is certified by an emulator or a desktop screenshot.

## v1.0 milestone

v1.0 requires a nearly complete intended feature set, coherent UI, stable desktop and mobile Host behavior, mature casting, acceptable migration/compatibility and release-quality reliability. Intermediate releases follow actual progress; these requirements are not lowered by engineering retirement.
