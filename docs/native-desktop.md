# Native desktop launch and bundles

The desktop shell starts one `bilikara-desktop-host` process by default. The
backend owns the Rust AppState and native HTTP/SSE/media services. No Python,
Cargo, source checkout or preview environment variable is needed by an installed
product. Python remains in supported Source/FFI development and its tests; the legacy source
Host remains available for compatibility tests; neither is included in the native bundle.

v0.8.0-preview.2 has been released with this architecture. Stabilization uses
that desktop behavior baseline, including approved Preview 1 behavior and later
changes. Remaining Python maintenance does not reopen the runtime migration or
alter published Preview 2 tags/assets, storage paths or update contracts.

The HTTP listener has two asynchronous I/O workers. Entry authorization, Remote
admission, SSE/export admission and static-asset filesystem reads run in Tokio's
blocking pool: waiting behind an AppState commit or slow disk must not occupy
both network workers and stall otherwise independent sockets and deadlines.
Media path checks and pin admission use the same blocking boundary. Media/SSE
guards release immediately when the state lock is free; contended cancellation
cleanup runs in the blocking pool and drains before Host shutdown.
AppState still serializes and durably commits commands under its existing lock;
this transport isolation does not shorten the underlying disk or upstream wait.

LAN Remote links and QR codes use `http://<LAN address>:<port>/remote` without
an invitation parameter. Opening `/remote` (also `/remote/` or `/remote.html`)
establishes a Remote device cookie and then shows username registration, matching
the Python Host's direct-entry flow. An existing device cookie is reused; a stale
cookie can rejoin after a Host restart. Registered singer bindings are stored as
token digests in the private AppState checkpoint and survive “continue previous
session”, including reconnecting phones that keep the page open. Starting a new
session, removing a singer or resetting runtime data revokes those bindings.
Historical visitors do not consume a ten-device admission quota. SSE streams
receive commit notifications and do not share a twelve-stream admission quota;
slow/disconnected streams still time out. This does not grant Host management or
media access: those still require the private loopback Host session. Public-room
passwords and signaling are separate and unchanged.

The Host-wide DLNA download pacing preference and revision live in
`cast-download-pacing.json` beside the checkpoint. Startup defers writes until
Ready. If this file is absent, startup migrates any legacy checkpoint values.
The Ready commit publishes the legacy preference before clearing its checkpoint
fields. A failed write retains the fields for retry. If both copies exist,
the separate file takes precedence.
A missing preference or corrupt file defaults to enabled at revision zero.
A corrupt file is preserved and cannot prevent startup.

The native Host stores its listener preference in `host-network.json` beside
`host-state.json`. Version 1 stores `schema_version`, `port` and
`auto_switch_same_ssid` (default false). Native directory imports carry this file
with the directory. Legacy conversion and checkpoint validation do not interpret it.
Missing or malformed preferences allow startup with defaults. The first automatic
bind tries up to eight random ports in 20000–29999, then asks the OS for a port.
Subsequent launches reuse the saved port. If it cannot bind, the Host chooses
another port and atomically saves it after Ready. A nonzero `--port` overrides
the saved port. A standalone Host also accepts a nonzero `BILIKARA_PORT` when
there is no nonzero CLI override. A shell-managed Host ignores inherited
`BILIKARA_PORT`. An explicit override lasts for the launch and a bind failure
is reported to the caller.

The native Host checks local interfaces on platform notification or after five
seconds of inactivity, without Internet probes. Notifications within a 200 ms
window share a refresh. Changed LAN addresses and their QR image are published
together through AppState. Changes to the address set, ranked LAN links,
default network type or available BSSID hash advance the Host-only
`network.generation`. A manual refresh always advances it. The Host reuses the
QR image while the entry URLs are unchanged. With no
LAN address, entry links and copy actions are disabled until one returns.
The HTTP Host check accepts the advertised addresses, including public campus,
link-local and CGNAT IPv4 addresses, and loopback. Other addresses, hostnames and
cross-origin requests remain rejected.

Host snapshots and SSE include `network.generation`, `lan_available`,
`last_reason`, `port`, `settings.auto_switch_same_ssid`,
`switch_capability`, `same_ssid` and `switch`. Port status is `new`, `persisted`,
`fallback` or `explicit`. Only `fallback` supplies the old port in
`port.previous`. Reasons are `startup`, `poll`, `manual`,
`android_callback`, `windows_notify` and `switch`. Platforms without an
AP switch implementation report `unsupported` and a null switch operation.
Rust cast consumers subscribe through `HostContext::subscribe_network()` for
the latest generation, LAN availability and reason.

Host-only `POST /api/network/refresh` accepts an empty body or `{}` and
returns `data.network` and `data.remote_access` from the same publication.
Concurrent refresh returns HTTP 409 (`network_refresh_busy`), and unavailable
monitoring returns 503 (`network_unavailable`). Host-only
`POST /api/network/settings` accepts the boolean `auto_switch_same_ssid`
and returns `data.settings`. Enabling it on an unsupported platform returns
409 (`network_switch_unsupported`). Until detection runs, `same_ssid` is null.
Host-only `POST /api/network/same-ssid/detect {}` returns `data.accepted`.
Read the result from `network.same_ssid`. Concurrent detection returns 409
(`network_detect_busy`), and an unavailable detection adapter returns 501
(`network_switch_unsupported`). Permission and location failures appear in
the scan status. An automatic scan after empty discovery uses the same adapter.
Authenticated Remotes receive 403 on both routes.

The Markdown and ZIP diagnostics include interface types, private IPv4 subnets
at /24 granularity, and optional Wi-Fi band, RSSI bucket and same-SSID AP count.
A BSSID is hashed with a per-Host-session salt. Unavailable facts are null.

Addresses come from the OS interface and routing tables: IP Helper on Windows,
`getifaddrs` with sysfs and `/proc/net/route` on Linux and Android, and
`PF_ROUTE` on macOS and iOS. Physical links come first, ordered by default
gateway and route metric, so the QR code follows the phone-hotspot or LAN
adapter as v0.7.2 did even when a VPN owns the Internet route. Virtual, VPN, VM,
container and Bluetooth adapters are a single last resort when no physical link
exists. Loopback and cellular addresses are never offered. A PC's Mobile Hotspot
or an iPhone's Personal Hotspot is listed after the upstream link. The legacy
Python Host ranks addresses with the same Rust policy.

## Build and development

Use the repository's Node.js 24 and Rust toolchains. From the repository root:

```sh
npm ci
npm run dev
```

Tauri's development hook and `npm run prepare:desktop` run the independent Rust
build tool:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- prepare-desktop
```

This builds both `bilikara-desktop-host` (with `native-host`) and
`bilikara-updater`, then stages them with the existing resources in `_internal/`
beside the shell output. The tool does not link the application Runtime or need
libav to compile. The preparation path, including the hook used by `npm run dev`
and `dev:rust`, invokes no Python. It consumes prepared tool/libav inputs; it
does not rebuild or download them.
The development hook explicitly waits for preparation to finish before starting
the shell, including on a first build or with a shared Cargo output directory.
For direct `cargo run --manifest-path src-tauri/Cargo.toml --locked`, run
`npm run prepare:desktop` first. There is no runtime search through the checkout
or fallback to Python. A development layout may report external tools/libav as
unavailable until explicitly configured.

`--target TRIPLE` (also `npm run prepare:desktop -- --target TRIPLE`) takes
precedence over `CARGO_BUILD_TARGET`; foreign tool/libav targets are rejected.
Cargo metadata resolves output directories, including `CARGO_TARGET_DIR`.
The outer Cargo `--target host-tuple` builds the tool for the current machine,
so a backend target override cannot cross-compile the tool itself; the tool's
`--target` follows `prepare-desktop` and selects the backend/shell output.
The Tauri target hint keeps its existing native-target behavior.
`TAURI_ENV_DEBUG=false` or `0` selects release-profile adjacent preparation and
requires the same complete prefix and macOS portability checks as before; the
former BBDown execution/version check is retired with BBDown (see below). Other values retain debug preparation. The
Android/iOS development hook returns without building or staging desktop code.
Source macOS development retains the adjacent `_internal` layout; final macOS
bundle assembly/signing is a separate release step.

**BBDown is deprecated (v0.9).** Product builds no longer stage, require or
version-check a BBDown executable, and their license directory no longer carries
BBDown records. A BBDown found on the build PATH is ignored. The native Host never
discovers or executes BBDown: a saved `bbdown` download source stays visible as
unavailable/deprecated until the user explicitly selects Rust Native or DownKyi,
and selecting `bbdown` returns 501 `bbdown_unavailable`. Installed v0.8.x update
installers still require `vendor/BBDown(.exe)` inside a Windows/macOS update
package, so moving from v0.8.x to a package without BBDown needs a manual
installation. The retired code paths remain in the source as commented,
`DEPRECATED (v0.9)` references. The legacy Python source Host keeps its frozen
BBDown compatibility surface for development only.

The deprecated `prepare-bbdown` tool remains for existing CI callers; packaging
ignores its output:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- prepare-bbdown /absolute/generated/bbdown-vendor
```

For a product build, prepare a matching libav-only prefix with the documented
`media-libav` scripts.

The optional `--platform` / `--arch` retain the existing target aliases. The tool
verifies the unchanged six archive pins before selecting one safe executable,
then checks `--help` in private staging with a 30-second bound. GitHub is tried
before the existing mirror only on transport failure; an integrity mismatch
fails immediately.
`bin/BBDown[.exe]` and the six-field `metadata.env` retain their existing meanings.
Metadata is published last; failed preparation preserves existing output where
possible and never recursively clears the vendor tree. CI sets up the pinned
Rust toolchain and native MSVC environment before this command. It requires no
product build, libav prefix, Python or application Runtime.

Set `BILIKARA_LIBAV_PREFIX` to its absolute path, then run:

```sh
npm run build
```

`npm run build` invokes `xtask build-desktop`: release Host and updater, shared
resource/libav staging, compliance materials, Tauri, then final assembly.
macOS signs nested code and the backend, embeds it with `ditto`, preserves
signature metadata and seals the outer app last. No project Python is executed
in this construction path. Release commands always select the release profile
and complete prepared inputs, independent of Tauri's debug/mobile environment.
`--target TRIPLE` supports an explicit matching runner target; foreign tool/libav
architectures fail closed. Cargo metadata resolves `CARGO_TARGET_DIR` and targets.

CI preserves its split backend/tool checks and shell compilation:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- build-backend
# Existing npm/Tauri shell build and platform checks.
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- assemble-desktop
```

Assembly consumes the existing release shell output without recompiling it;
`--shell PATH` can supply that compiled executable/app explicitly. All three
release entries share the same rules. Generated outputs default to `dist/`;
`--dist-dir PATH` is limited to repository `dist/` or an isolated subdirectory
of ignored `.tmp/`. Cleanup replaces only the named generated product and
rejects links, input overlap and user-data directories.

The libav prerequisite chain is also Rust-owned. The retained
`media-libav/build-{posix,windows}-libraries.sh` recipes verify the signed pinned
FFmpeg 9.0.1 source, then run the existing configure/make/native compiler recipe.
They use `xtask libav-cache key/snapshot/restore`; schema 3 rotates the former
Python cache identity once. Keys cover the selected C recipe, native target,
compiler/SDK, flags and prefix, without depending on Runtime/companion/UI edits
or the entire xtask executable/lockfile. Only upstream C libraries/headers and
source/license/recipe records enter that cache. Restore validates hashes, paths,
relative links, permissions, provenance and actual library facts before use.

`xtask libav-companion --prefix PATH --out PATH [--test] [--sanitize]` probes the
selected libraries directly and compiles the existing C shim. Windows rejects
sanitizers; POSIX retains ASan/UBSan. `libav-finish --prefix PATH` builds fresh
release `libav_metadata` and Runtime test executables from Cargo compiler-artifact
records, collects native dependencies and writes the prepared manifests. Windows
also supplies the selected `--redist PATH --system PATH` and retains its installed
MSVC licence collection in PowerShell. `libav-collect` shares that collector.
The full POSIX/Windows wrappers compose these stages; Linux CI keeps its lighter
library-plus-companion prerequisite. No project Python runs in either cold or
warm-cache production path. A local `BILIKARA_LIBAV_SOURCE_DIR` may supply the
three pinned archive/signature/key files; signature verification is still required.

The Python BBDown vendor preparer and its dedicated Python tests are retired;
independent pin, archive, HTTP failure and native executable coverage belongs to
xtask, with CI bootstrap/caller coverage in Node. Python remains required by
standalone verification/test drivers in CI, plus independent publication tooling
and legacy/source-mode compatibility adapters.
The replaced Python desktop construction, embedding, libav companion,
cache and collector references and their dedicated tests are retired.
`build_windows.bat` and `build_macos.command` install the locked npm tooling
and invoke `npm run build`; they require the already prepared native inputs,
repository Rust toolchain and native compiler/linker environment.
`scripts/libav_manifest.py` retains the Python
manifest/closure interface for legacy diagnostics and compatibility consumers;
`bilikara.ffmpeg_vendor` forwards to it. Prepared same-build libav provenance,
and native release artifact gates remain required (the BBDown checks are retired).

On Linux, the third-party Tauri CLI optionally probes the system's
`lsb_release` before invoking the hook; some distributions implement that command
in Python. This is separate from project-owned preparation. A complete Tauri
development startup also works with Python and that optional utility excluded
from PATH; the system utility and the upstream CLI remain unmodified.

The Rust tool preserves the development preparation contract: version
provenance, `native-desktop.json`, the single vendor tree, Signalsmith notices,
prepared libav manifest/closure/provenance checks, binary import inspection and
rebuild materials. Python source files included as compliance materials are
copied, not executed. `npm run test:desktop-build` runs the Node entry and
construction contracts, using the current Cargo compiler-artifact-selected xtask
and compiled native command fixtures. Complete independent expected inventories
check preparation/full and split release paths, resource bytes, metadata, modes,
links, compliance, failure and preservation cases; the superseded Python drivers
and construction-expectation module are retired. `xtask` also tests foreign
descriptors and macOS tool/signature order. These fixtures do not constitute
native Windows/macOS acceptance. Real Linux release construction and backend
execution are locally exercised; Windows/macOS binary/signature/startup/archive
qualification remains required on native runners.

Real Linux cold source construction, warm restore, companion/shim sanitizers,
reference output comparisons and release consumption cover this prerequisite
slice. Process traces with Python excluded cover the producing chain. Foreign
command/PE fixtures do not qualify Windows MSVC/DLL loading or macOS signing;
their native CI gates remain required. The compliance source kit includes the
locked independent xtask sources and [rebuild instructions](../media-libav/REBUILD.md)
so migrated library/companion wrappers remain usable without the application Runtime.

Replaced Python construction references and the native desktop package gate
are retired, along with desktop construction and libav prerequisite test drivers.
Media-operation and native business drivers now use Node and native artifacts;
remaining Source Host/FFI consumers stay active until faithful replacements
preserve their coverage. Remaining Python verification and publication
entries stay explicit; these cutovers do not publish a release or retire all CI
Python requirements.

`python deprecated/run_source.py -m bilikara` is the retained Source entry;
`start_bilikara.sh` and the debug-log wrappers forward through that same runner.
The application and frozen compatibility modules live in `deprecated/bilikara/`,
retaining the logical `bilikara` imports without a root shim. The runner changes
module discovery only for that process and its children; it does not change the
working directory or move the resource/data/FFI roots. These adapters retain
Python HTTP/SSE around Rust AppState, yt-dlp orchestration and explicit
media-CLI compatibility routing.
The native Host disables yt-dlp and ships no media CLI, so replacing those Source
entries with the native launcher would change their supported behavior.
`python deprecated/run_source.py scripts/dev_smoke_test.py` exercises these Source routes;
`scripts/libav_manifest.py` still serves `bilikara.ffmpeg_vendor`.
Source HTTP/FFI, loader/result-validation and media-routing tests remain active
Python consumers until their faithful replacements are covered. These are
separate from desktop launch, construction and native package verification.
The retained capability/failure contract is summarized in
[Source compatibility](source-compatibility.md).
The retired package gate is implemented independently in xtask. Native business
regressions use `npm run test:native-host` and the test-only Node HTTP/startup
transport, which performs no package inspection. It executes the current locked
host-native Cargo artifact, or the explicitly supplied native Host, with private
data and local providers. Source/queue/login-cancellation media checks require the
real Linux prepared companion and restricted local TLS trust fixture; missing
declared inputs fail. Foreign platform checks remain separate. Historical PyInstaller/Python-runtime
construction helpers and tests solely for those retired interfaces are removed;
native version metadata is unchanged.

`requirements-packaging.txt` remains in the source/FFI test job:
`certifi`/`truststore` serve retained Python HTTPS adapters/tests. The bundle job
does not set up Python. The unused
`pefile` dependency is removed with the Python collector; xtask reads PE imports.
Their presence in the build environment does not put them in native products.

`test:native-images`, `test:native-qr` and `test:native-login` run current Cargo
test/Host artifacts through Node with isolated data and local TLS providers.
The Rust test-only independent QR decoder verifies exact UTF-8/M-level payloads;
full PNG/ZIP decoding, local time, copied fonts, archived-session isolation and
login generations/credentials remain checked. The former Python image/login
suites and Pillow/ZXing requirements are retired. A few live source-adapter
failure guards remain in the source/FFI suites. Linux SSL_CERT_FILE fixtures do
not qualify Windows/macOS trust or GUI behavior.

Release selection, media-page ordering and audio-binding policy regressions run
directly in the Rust Core test suite, with independent expected decisions and
input-permutation checks. Their duplicate Python policy suites are retired;
the still-used Source adapters retain separate validation/failure tests.

`npm run test:native-ratings` runs the current native Host, typed Internet
dispatch and rendered Host/Remote rating controls against a non-forwarding local
TLS fixture. Install its pinned test-only Chromium with
`npm exec -- playwright install chromium`; Linux CI installs the browser and
its system prerequisites before this required gate. It checks authorization,
eligibility, retries, duplicate guards, bounded Catalog contributions and late
completion after reset/shutdown. Synthetic played records qualify these
contracts, not media playback or foreign native window/signature behavior.

`npm run test:host-experience` checks rendered Host/Remote interactions with
Chromium and WebKit, including editable waiting ratings, shared control geometry,
seek gestures and download status across isolated audience storage. Its shell
relay fixture does not qualify native monitor/fullscreen or device behavior.

On macOS, audience placement resolves the selected display UUID to its current
`NSScreen` and covers that screen with an owned borderless window, without
creating a native fullscreen Space. Its window level covers the menu bar and
Dock, it remains visible when Host takes focus, and its collection behavior
keeps it on the selected display across Spaces. No application-wide presentation
options are changed. Apply the screen frame synchronously on the AppKit main
thread in AppKit points, order the window without taking key focus, then verify
its actual `screen`. Do not convert through the previous backing scale or enter
native fullscreen after placement, which can choose the active display again.
Closing the audience window retires these per-window settings. Missing or
changed displays enter the existing activation recovery path. With a native
engine selected, the Host's one decoder keeps running in dual-screen and its
picture moves beneath the audience window's stage (macOS layer, Windows
surface window beneath the transparent audience window); closing the audience
returns it to the Host window first. Verify placement
with mixed Retina/external scales and displays to the left or above the primary;
cross-target Rust checks and browser fixtures do not qualify OS window behavior.

The macOS Host retains a transparent native titlebar with its title hidden.
AppKit owns its traffic lights and titlebar dragging, including activation and
dragging from an inactive window. Do not add a second 30px strip inside the
WebView. Its native background follows the Host surface color on theme changes.
Spare toolbar content also supports Tauri dragging; buttons, links,
menus and help retain their own pointer interactions. Windows retains its
separate native caption row and double-click owner.
Runtime selects on macOS retain native HTML select popup and keyboard behavior,
while CSS paints the closed 34px/13px field as the shared pill with a
non-interactive arrow. Keep their wrapper unclipped for focus geometry. Other
desktop WebViews retain their existing native painting. Shared surfaces declare `color-scheme`
explicitly: light for the light theme, dark for dark/blue. Native form controls
and popup choices follow the app's selected theme even when the system differs.

`npm run test:playback-restart` separately checks the shared restart affordances
against an actual isolated native Host, Chromium and short synthetic media.
Linux needs the cached native alpha build, the pinned Chromium and a test-only
`ffmpeg` executable; none becomes a product dependency. Set
`BILIKARA_TEST_NATIVE_ALPHA_BINARY` to reuse the native binary and
`BILIKARA_RESTART_SCREENSHOTS` to keep screenshots outside the checkout.
Desktop Host keeps Restart and Next visible in every window shape, including
the 700px minimum-width portrait console and mixed mouse/touch input. The shared
component's trusted Host option enables inline actions independently of viewport
orientation; its grid reserves their actual width. No popup/first-use animation
is needed there. Remote and Android Host retain the responsive behavior below.
Portrait holds the existing Next button for half a second to open a capsule
to its left. Release over Next never skips; a fresh tap chooses restart or Next.
Alternatively, keep holding and drag into Restart to arm it, then release there
to activate; moving away or cancelling does nothing. Both paths dismiss the capsule and suppress the hold's compatibility
click; any fresh tap also dismisses it. The original Next remains painted in
place throughout capsule entry/exit and the first-use demonstration.
Landscape exposes two ordinary circular actions directly in the control row,
without an enclosing capsule. Two-column Remote sheets give progress its own
row when the left column alone has sufficient viewport height; scrolling in
the settings column does not block it. Shorter viewports retain compact controls.
Both use 44px targets and the existing -15s arrow geometry; only the portrait
popup uses equal capsule insets. Opening the capsule does not require media
readiness: Restart can remain disabled while Next reveals the menu. Ordinary
state refreshes retain it; only a ready, current action can arm or submit.
The circular transport SVG buttons also show their current localized label after
a half-second hold, using the shared i-bubble tokens and 120ms opacity/3px motion.
Holding and sliding between circles switches the annotation; release, leaving the
buttons, cancellation, scrolling or a changed song retires it. Ordinary held
explanations do not submit playback commands. Next in usable portrait controls
adds "slide left to restart"; sliding into Restart arms it until release.
Landscape Next omits that instruction because Restart is already
exposed; desktop Host also shows only the ordinary Next label. First-use discovery
remains the passive capsule animation, while these
bubbles require an actual hold. The annotation owns no focus or pointer hit area,
and retains its node/anchor through exit with guarded rapid reopening.
Restart activates without a confirmation dialog. Orientation is
measured from the viewport; no URL/storage override or settings switch is used.
The original Next node, its command guards and all seek controls remain intact.
Both reuse the generation-bound native seek/play FIFO, preserve the media nodes and never
retry uncertain mutations. The test covers cancellation, keyboard focus,
current-song replacement and viewport bounds; it does not qualify physical
Android, native windowing or public Remote deployment. Ordinary frontend tests
run only the focused command regressions and do not launch browsers/build Rust.

The restart capsule demonstrates itself once when usable portrait controls first
become visible. Its extra restart icon is disabled and sends no playback command;
touching that preview cannot seek through to the covered progress control.
The existing Next action remains usable during the preview.
User input interrupts it immediately; landscape does not consume the hint.
Remote stores a versioned seen flag in site storage; denied storage limits it to
the current page. Native desktop Host keeps `playback-restart-hint-v1.json`
beside window preferences, independent of its randomly assigned HTTP port.
Android uses a fixed private SharedPreferences flag. The two no-argument shell
commands are limited to the current main Host origin/path; Remote and audience
windows receive no authority. Missing/failed native preference reads suppress
the optional hint. These are device-local UI preferences, not Runtime state,
and carry no song, user, room or credential data.

`npm run test:playback-sheet` is the rendered gesture gate, with the same cached
native alpha/Chromium and synthetic-media prerequisites as the restart gate. CI
runs it in the Linux frontend and shared groups. It tests the default dock-to-sheet morph and a trusted local
comparison build of the bottom-slide variant; there is no product URL/storage
selector. Both retain click/tap, keyboard, modal focus and document scroll
ownership. The dock, expanded header, surface and ordinary buttons can start
vertical touch/pen gestures. Buttons yield only after 12px of predominantly
vertical intent, preserving taps and suppressing a claimed gesture's click.
Text, range and select inputs retain their gestures; overflowing content owns
its whole scroll gesture, including at the top edge. Movement is painted once
per animation frame without continuous measurements or permanent timers.
The slide variant catches up at twice the initial finger displacement, then
tracks it; the morph interpolates the existing surfaces and fades their content.
Clicks use that same measured interpolation, including reversal during a pending
animation. The persistent top handle crossfades with the content for both
clicks and drags; its expanded hit area yields to rating and refresh controls.
Release projects position by a bounded recent velocity to decide an endpoint.
Cancellation, viewport/current-song changes and overlapping modal operations
discard owned frames/capture and restore the appropriate modal state.
The browser tests exercise real Chromium touch input, first-use persistence,
flicks, reversal, cancellation, reduced motion, node identity and 320/360px
portrait plus landscape geometry. They do not certify physical iOS/Android or
native window behavior. Ordinary frontend verification runs only small policy
and preference contracts; it does not start this browser gate.

Playwright is locked to 1.63.0 with its matching browsers. The older 1.55.1
test client could hang Chromium AudioWorklet loading; upgrading the test client
does not change the packaged WebView or Signalsmith assets. After a test-client
upgrade, reinstall its browsers and run the affected native browser gates.

`npm run test:native-transport` runs actual Host HTTP and Chromium/WebRTC with
isolated data, verified local TLS and synthetic VP8 test media. It covers LAN/
Internet control queues and ACKs, generation/revision races, slow metadata and
catalog reads, AV adjustment, timeout/reconnect without mutation resubmission,
and room rebuilding. CI runs it once after native inputs and Chromium setup.
`node tests/run_native_transport.mjs --output /isolated/evidence` keeps the
browser receipts. Local SDP signaling does not qualify public STUN/TURN/NAT or
phones. The Python transport/browser drivers are retired; the frontend Node
suite separately verifies failed ACK retry without replaying the seek.

`npm run test:native-media` runs the current native Host and real libav companion
with a restricted local TLS fixture, synthetic FFmpeg-generated test media and
WebKit. Set `BILIKARA_TEST_LIBAV_COMPANION` to the actual native prepared library;
missing, malformed or foreign inputs fail. Install the pinned test browser with
`npm exec -- playwright install webkit`. Playback clocks, login/binding,
LAN/Internet controls, PNG/CSV/ZIP, restart and cache policy/cancellation remain
exercised; the compiled BBDown executor case is retired with BBDown (v0.9), and
`npm run test:native-host` instead verifies that the actual Host never discovers
or executes a BBDown named by `BB_DOWN_PATH`. FFmpeg is a test-only generator;
the fixture does not qualify a real provider download. Linux CI runs this gate
after preparing the prefix and installing browser/system prerequisites.

`npm run test:native-shared -- /isolated/evidence --shared-ui` retains the full
shared desktop/Android-profile browser regression, including media/DSP/node
identity, drafts, asynchronous actions and session countdown/restart. A
codec-capable browser and real audio service are required; Firefox is the default,
and `BILIKARA_TEST_BROWSER` can select another installed browser.
`BILIKARA_TEST_ACTIVE_PITCH=1` requires completed real Signalsmith DSP.
This browser profile does not qualify Android devices or native windowing.
An audio/engine failure is a failed validation, not a reason to stub DSP.
The driver's `--bbdown` / `--bbdown-real` options are deprecated with BBDown
(v0.9): the native Host no longer executes BBDown, so they are not a supported
gate. The Python desktop browser orchestrator is
retired; source Host UI/FFI harnesses remain separate consumers.

`BILIKARA_TEST_TAURI_EXE=/absolute/generated/bilikara/bilikara-desktop npm run
test:native-launcher` executes the assembled Linux shell under test-only Xvfb,
Openbox, xdotool and scrot. It relocates a clean candidate with links preserved,
then checks default storage, an explicit data override, import/restart, real WM
close, supervised Host reaping and listener closure. It rejects a candidate
containing `runtime/` user data. `BILIKARA_REQUIRE_NATIVE_LAUNCHER=1` makes absent
inputs an error; an optional local run explicitly skips without a candidate.
The driver writes screenshots/logs with
`node tests/run_desktop_launcher.mjs /isolated/evidence-directory` using the
same declared executable. Linux execution does not qualify foreign windowing.

`npm run test:desktop-build` exercises native construction with a controlled PATH
without Python, including missing dependencies/provenance, ignoring a deprecated
BBDown on PATH and no application Runtime linkage. CI runs that same command once
after pinned host-native xtask checks and Node setup. `npm run test:libav-wrapper`
checks the actual Bash helper from external source directories and independent
rebuild kits using a recording Cargo command. `npm run test:libav-prerequisites`
requires `BILIKARA_TEST_LIBAV_COMPANION` pointing to a real native prepared
prefix's `bin/` companion; missing, invalid or incompatible input fails. It builds
the current host-native xtask from compiler-artifact output and independently
loads actual libraries with a small C probe. Repeated companion/shim construction,
POSIX sanitizers, Linux ELF collection and C-only cache failure/preservation checks
run without Python. CI runs that required suite after preparing/exporting the
Linux prefix, rather than in the earlier desktop fixture entry. Foreign native
execution remains separate. The remaining
`test_native_build_isolation.py` checks only the legacy manifest adapter.
Explicit media-operation comparison uses `npm run test:media -- ...` with the
same-build **test-only** FFmpeg/ffprobe prefix and documented finite corpus in
`media-libav/COMPARISON.md`, `PACKET_SCAN.md`, `COPY_REMUX.md` and
`FLAC_NORMALIZATION.md`. It selects current locked host-native Cargo artifacts,
executes the real companion and Rust lifecycle tests, and fails on missing
declared inputs. `node media-libav/generate_fixtures.mjs` retains the synthetic
fixture formats; `test:media-fixtures` requires `BILIKARA_TEST_MEDIA_PREFIX`.
These Node drivers replace the Python media comparison/generator. The ordinary
prepared product prefix still disables programs and ships no media CLI.

`npm run test:native-users` exercises actual Host HTTP/SSE and two rendered
Remotes, including synchronized rename, stale editing, batch deletion, mouse
and touch dragging, and 700/1024/1440 desktop layouts. CI runs it after installing
its test-only Chromium; it does not qualify physical display/window behavior.

`npm run test:frontend` runs the current Node VM/command fixtures and frontend
source contracts, including split-player synchronization, SSE ordering, export,
update actions, shared layouts and permissions. Their Python drivers are retired;
these checks do not certify native window geometry or real-device rendering.
`npm run test:remote-sync` checks the production Remote workflow and executes its
PowerShell asset copy into a private destination when available. That workflow
requires the real copy check and no longer sets up Python. Push/deployment filters
and dispatch behavior are unchanged.
`npm run test:auxiliary` covers Signalsmith vendoring, aria2 metadata and offline
publication/workflow failures, including native matrices, prerequisite/assembly
ordering and tag-only uploads. Signalsmith's pinned resource bytes are unchanged.
The macOS aria2 recipe and bundle metadata/README gates use Node; native compiler,
signature and public archive round-trip gates remain required on macOS. AWS CLI
still uses third-party Python for the independent R2 publication jobs. The broader
CI Python setup stays while source/FFI and other live verification consumers remain.

`.github/workflows/ci.yml` is the sole PR/branch code-validation entry and also
provides a manual Full check without a scope selector. CI never schedules install-package jobs.
Its `Gate` rejects failed, cancelled, missing or unexpectedly skipped
work. A branch push with an open PR for that same SHA defers to the PR's checks;
old PR checks can be cancelled without cancelling manual bundles or tag releases.
Announcement and Remote deployment validation run under CI; their separate
production publication/sync workflows retain controlled push/manual triggers.

Automatic CI uses Fast for plain documentation and shared HTML/CSS changes,
including rendered layout/fullscreen smoke. Rust, JavaScript logic, iOS/native
sources, icons, build scripts, dependencies and unknown/incomplete diffs select
Full. Manual CI always selects Full; only PR/push comparisons select Fast. Full remains mandatory for
tag releases. Fast retains actual shared Host/state tests, native import/lock
checks, decoded Chromium/WebKit playback and platform construction contracts;
it omits the Python/FFI release suite and the full libav/browser/media matrix.

Test ownership follows execution platform and feature set:

| Checks | Owner | Scope / reason |
| --- | --- | --- |
| Shared `test:frontend` and pure `rust/` fmt/clippy/test | Desktop Linux | Once per CI run; repeated ESM imports inside that process are cached |
| Runtime default-feature tests and Tauri native tests | Linux/Windows/macOS jobs | Native filesystem/process/platform contracts |
| Runtime `native-host` checks | Mobile Linux/macOS | Actual in-process HTTP/startup tests; distinct from desktop default features |
| Decoded playback and shared UI smoke | Desktop Linux | Fast and Full; Chromium/Linux WebKit do not qualify device WebViews |
| libav/Pure K/complete rendered media suites | Desktop Linux | Full; actual prepared companion remains required |
| Python/FFI suite | Linux/Windows/macOS jobs | Full; consumes each OS's release `rust` and Runtime cdylibs |
| Android libav/ABI and signer checks | Mobile Android | Pinned NDK/tools, independently of desktop E2E |
| iOS application target check | Mobile iOS | Actual iOS crate and Apple SDK; no IPA export or signing |
| Architecture/signature/extracted package qualification | Selected Bundle jobs | Every selected target, including manual builds |

The native CI jobs build release cdylibs only for Full's FFI consumers. They do not
build an unused release Tauri shell; actual shell execution uses the qualified
extracted Bundle. Playback evidence uploads only on failure, for three days.
Use job/step timing and account Billing to measure savings; source-level call
counts and warm local builds are not runner-minute or billing measurements.

`.github/workflows/bundle.yml` is the manual build/download entry. `target=all`
builds Windows x64/ARM64, macOS ARM64/Intel, Android ARM64 and unsigned iOS ARM64.
Choose `desktop`, `mobile`, `windows`, `macos`, `android` or `ios` to limit the
native matrix. `scripts/ci_targets.mjs` owns the target map and rejects invalid
targets or signing/target combinations before allocating build runners.
Bundle jobs do not depend on the full Desktop/Mobile test matrices. They retain
tool preparation, native build, extraction, architecture and signature checks;
each successful target uploads its own artifact for seven days even if another
fails. Optional iOS Ad Hoc requires an explicit trusted manual branch build and
valid Apple credentials. Unsigned IPA still requires independent resigning.

Full CI uses one static 14-job platform/suite matrix: Linux, Windows, macOS,
Android and iOS, plus Linux libav, companion, two cast shards, native business
and four shared shards. Docs and frontend plans skip that whole matrix before
expansion. Gate validates the complete matrix definition and its aggregate
result, then reads all attempts through the paginated Jobs API with the existing
`actions: read` permission. Each platform/suite job's latest exact-name execution
must be completed and successful within Gate's workflow-call prefix; a newer
failed, cancelled, skipped or incomplete execution cannot borrow an older success.
Partial reruns may reuse successful jobs that were not rerun. Each dedicated
Linux suite also requires a successful `Verify Linux suite execution` step.
Missing or duplicate executions, incomplete responses and API failures fail
closed. Lightweight plans retain their explicit expected skips without an API
lookup. The matrix uses JSON flow mappings (valid YAML), allowing Gate to verify
the exact target set without another parser dependency. Changes to that
definition must update its completeness tests; [docs/ci.md](ci.md) owns the
detailed execution contract.
Keep `Gate` as the required CI status check: platform checks are intentionally
absent on Docs/Frontend runs. Existing rules requiring individual platform checks
must migrate to Gate; verify repository/ruleset settings before integration. Bundle uses one matrix containing only the
selected package targets and never requires CI. Four local composite actions
reuse the existing native checking and packaging steps. Its **Build target** choice
(default **All**) builds all six packages; Desktop, Mobile or a platform narrows
that set. No text label is required: branch/commit names are automatic and do not
change embedded application versions or publish a release. **Sign iOS for
registered devices** is off by default. Enabling it additionally produces an
Ad Hoc IPA using Apple credentials and a registered-device provisioning profile;
it does not enable App Store distribution. The unsigned IPA is always built.

Release requires Full CI, then all six Bundles, then verification before any
publication. Distributables are four desktop archives, the release-signed Android
APK, the original device ARM64 unsigned IPA and SHA256SUMS. The IPA is a direct
`.ipa` GitHub Release/R2 asset, named `bilikara-v0.9.0-ios-arm64-unsigned.ipa` for
that tag. It normally requires signing before installation; it is not App Store,
TestFlight or Ad Hoc signed. The collector verifies the exact Actions run/commit,
ZIP safety, application identity/version, device architecture, unsigned status
and original-byte checksum before staging the complete asset set. Build evidence
remains available in the iOS Actions artifact.

Draft assets and R2 asset bytes are read
back and verified before publishing. A moved tag or existing published release
fails closed. The R2 latest alias moves after the full mirror verification gate.
Release upload and R2 mirroring remain tag-only. No custom Summary
job or Summary artifact is scheduled. Use the native Actions Artifacts list to
download packages and logs/step timings to inspect caches and runner time.
Rustup uses a job-local home containing the repository-pinned toolchain, leaving
preinstalled runner toolchains untouched and outside the Rust cache identity.
On disposable GitHub-hosted Linux runners, SDK Manager removes unused Android
SDK packages before desktop checks. Android jobs retain NDK 27, API 36 and build
tools 36.0.0. This preparation refuses local/self-hosted machines and unexpected
SDK roots; it does not remove Cargo outputs or application data.

`npm run test:native-http` runs the current Rust HTTP integration binary with
diagnostic requests terminated by a local rejecting proxy. `test:remote-load`
checks the read-only Node SSE load tool, its deadlines/reconnections and native
authorization refusal. Invoke it as `node tools/load_test_remote_sse.mjs BASE_URL
--clients 20 --duration 15`; it sends no credentials and cannot provision access.
The former manual title-cleanup checks are independent Rust unit assertions.

`test:native-catalog` exercises both native catalog adapters and shared caches
with isolated HTTP fixtures. `test:native-smoke` uses compiled native process
fixtures for pipe/deadline/group cleanup and checks the locked Tauri configuration.
Its actual macOS GUI check requires a native app; a foreign runner explicitly
skips it. CI runs `tests/macos_tauri_smoke.test.mjs` as a required gate against
the extracted macOS shell, using private copies and test-owned HOME/data for
both shell and Finder-like launches. Existing signature/architecture/archive
and native backend checks remain separate. The obsolete Python packaged-FFmpeg/
Python-FFI smoke expectations are retired; the native verifier rejects those
payloads instead of requiring them.

Validate an already-produced release package from the pinned repository root:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- verify-native-desktop PATH_TO_NATIVE_HOST
BILIKARA_TEST_NATIVE_PACKAGE=/absolute/extracted/PATH_TO_NATIVE_HOST cargo test --manifest-path xtask/Cargo.toml --locked --target host-tuple native_package::installed:: -- --ignored --nocapture
```

The verifier never builds or repairs its input. `BILIKARA_EXPECT_RELEASE_VERSION`
requires that exact release label. It copies the supplied installation, preserving
relative links/modes and omitting portable user data, into owned temporary storage.
The actual Host runs with private data locations, empty PATH and offline proxies;
bootstrap cookies/tokens stay private. Its JSON success report follows layout,
independent-window authentication, resource/HTTP/SSE, capability, successful
shutdown/listener closure and reopening checks. Installed tests also cover legacy
import preservation, platform discovery policy, checkpoint/cache recovery and
invalid-input refusal. Installed tests are marked `ignored` with the actual-artifact prerequisite by
default. Explicitly running them with `--ignored` requires the supplied artifact
and fails if it is absent; omitted tests are not installed-package acceptance. The mandatory verifier fails on absent or
unexecutable inputs. CI supplies the actual extracted Windows/macOS artifact to
both entries, retaining native architecture/signature/archive gates. Linux actual
execution and native fixtures do not replace target-platform bundle acceptance.

The Windows archive keeps the `bilikara/` directory. Its only top-level executable
is `bilikara-desktop.exe`; `_internal/` contains `bilikara-desktop-host.exe`, `static/`,
`vendor/`, `APP_VERSION` and `native-desktop.json`. Licenses, notices, rebuild
sources and guides are together in `license/`. macOS installs `bilikara-desktop.app`;
its `Contents/Frameworks/bilikara-backend.app` contains the backend under
`Contents/MacOS/`, static/version resources under `Contents/Resources/`, and
native libraries/tools under `Contents/Frameworks/` with relative resource
links. Its documentation lives in the embedded backend's `Contents/Resources/license/`.
The archive exposes that directory through a relative `license/` link and keeps
`README-macOS.txt` outside the app; it has no separate backend app shortcut.
The Linux local development layout follows the Windows directory shape,
without `.exe`. v0.9 Preview 1 distributes this x86_64 layout as a preview
artifact because it carries the GStreamer engine (see
[media backend](media-backend.md) and the
[v0.9 Preview 1 release notes](releases/v0.9.0-preview.1.md)); it is not part of
the release workflow's asset contract and has no installer or in-app update.

The private `vendor/` is the single third-party resource directory: Signalsmith,
libav and its dependency inventory (BBDown is no longer bundled since v0.9). macOS keeps signed executable code
in `Frameworks/` and exposes it through safe relative links in that resource
`vendor/`; there is no second `Frameworks/vendor/` or `static/vendor/`. The
backend serves only Signalsmith's frontend files from `/vendor/`; native tools
and libraries are not HTTP assets. Own frontend files remain under internal
`static/`, which is not a top-level package directory.

Preview 1 already used `_internal/static/` and `_internal/vendor/`. Its
`_internal/rust/bilikara_rust.dll` and `bilikara_runtime.dll` were Python FFI
libraries; the native backend links the Rust crates directly and does not load
those DLLs. The Python/PyInstaller payload and its app-local API-set/UCRT copies
are not restored. Native packaging retains the actual private DLL dependency
closure in `vendor/` and uses Windows system API sets/UCRT. Through v0.8 the
pinned Windows downloader used the published filename `vendor/BBDown.exe`;
v0.9 packages no longer contain it.

`_internal/` groups installed program files with the native Rust backend and no
Python payload. Windows again creates a writable `runtime/` beside it, with
native records/cache/managed tools in `runtime/data/`, shell startup logs
in `runtime/logs/`, WebView browser storage in `runtime/webview/`, and window
preferences in `runtime/main-window-geometry-v1.json`. This directory is created on use, never shipped in an update
archive. macOS retains the system user-data directory outside the signed app.

The ordinary Host window has a 700 × 600 logical-pixel minimum. Shorter saved
heights restore at the current minimum without discarding other preferences;
the height floor yields to a smaller monitor work area after frame/DPI conversion.
On Windows, display/work-area changes also recheck the main window's live placement.
Switching from extended displays to mirroring or a single display returns an
inaccessible window to an available work area. Reachable windows stay in place;
minimized/maximized state is retained. Fullscreen defers normal-window recovery
until exit, without changing playback or audience-window ownership.
Fullscreen and audience screens use their existing display geometry. Passive
right-center feedback briefly shows acknowledged playback, seeking, volume/mute,
effective audio/video delay, delay locking and pitch changes, using the existing
presentation relay for the audience window. It retains at most two recent
categories in entry order, with new categories below earlier ones. Same-category
adjustments update in place and refresh that card's two-second expiry; exceeding
the limit evicts the least recently updated category. Each card expires
independently; after the upper card finishes fading, the lower card moves into
its slot. Feedback never becomes an interactive control. User operations keep
the Host's ordinary toasts.
The passive cards keep the shared fill, outline and blur without external shadows
that would darken a neighboring card. The Host console's numbered list remains
separate from fullscreen/audience transitions with their play glyph and countdown.

Desktop audience video geometry is recorded as `presentation_video_geometry` in
the shell's `desktop-startup.log` (Windows: `runtime/logs/desktop-startup.log`).
Records contain the presentation generation and per-window video sequence,
intrinsic `videoWidth`/`videoHeight`, video/frame DOM bounds in CSS pixels,
WebView inner/outer sizes and device pixel ratio, plus native window inner/outer
physical sizes and scale factor. Media URLs, titles and credentials are excluded.
Mount/metadata, intrinsic-video resize and viewport/element resize trigger
frame-coalesced, deduplicated snapshots; playback-clock updates do not poll or log
geometry. Native writes use the existing bounded, nonblocking diagnostic queue.
The audience Grid has one `minmax(0, 1fr)` track on each axis, and the video has
zero minimum dimensions with `object-fit: contain`, so portrait media cannot
inflate the track beyond the output viewport. Resizing does not replace media.

The offline regression `node tests/browser/presentation_video_geometry.cjs`
uses test-only Playwright and browser-recorded portrait/ultrawide fixtures with
the real audience page. It covers 1280x720, 720x1280 and 1600x600 viewports,
DPR 1.5, source changes, geometry payloads and log failure isolation. The original
portrait failure expanded a 1280x720 stage's video element to about 1280x2276;
the fixed element stays within the stage. Physical multi-display/WebView device
acceptance remains separate from this browser regression.

Bundles contain no Python interpreter, PyInstaller payload, temporary Python
FFI libraries, FFmpeg or ffprobe executables. BBDown is deprecated and not bundled.
aria2c uses the existing Rust preparation and managed-tool policy; macOS carries
the pinned download manifest rather than making aria2c a required bundled file.
Libav is discovered from the installed resources and configured through typed
Rust services before workers start. Broken packages fail explicitly.

## Build identity and update channels

The displayed version and updater both use the bundled `APP_VERSION`, not the
numeric version in Cargo, npm or the Tauri package. Clean release/preview tag
builds retain labels such as `v0.8.0` or `v0.8.0-preview.1`. Local branch builds
and CI branch checkouts use `<branch>-g<12-character commit>`, for example
`work/v0.8.0-gabcdef123456` or `dev-gabcdef123456`. Modified tracked files,
staged changes or untracked non-ignored files append `-dirty`. Even a dirty tag
checkout gets the commit/dirty suffix. A local branch pointing at a release tag
still remains a branch build. Detached untagged checkouts use `dev-g<commit>`;
missing Git provenance uses `dev-gunknown` rather than inventing a release.

`BILIKARA_VERSION` remains an explicit trusted build/launcher override and takes
precedence; setting it to a release label deliberately changes the updater's
classification. Ordinary builds should leave it unset. Build labels are bounded
to 80 ASCII characters; unsupported branch-name characters are replaced by `-`
and long branch names are truncated while preserving the commit/dirty suffix.

The shared Rust release policy accepts only `v?MAJOR.MINOR.PATCH` and
`v?MAJOR.MINOR.PATCH-preview.N` as release versions. Branch names, `dev`, Git
suffixes and dirty suffixes are development versions: they offer switching to
the latest stable release, or to a preview when the preview channel is enabled.
This can select a numerically older published release than the branch's package
version. A numeric `0.8.0` build would instead be treated as stable and suppress
that switch when the latest published stable is `0.7.2`.

OS metadata stays numeric and does not include a commit hash. The staging
manifest's `development` flag still describes the debug/incomplete resource
layout; it is independent of the updater's development-version classification.
A complete release-profile build from `work/…` can therefore have
`development: false` and still correctly report a development version.

## Data and import

For ordinary upgrades and platform-specific data preservation, see
[the user upgrade guide](upgrading.md). Session startup, source-library usage and
archived-session export are explained in [quick start and FAQ](quick-start.md).

Default writable native roots are:

| Platform | Native root |
| --- | --- |
| Windows | `runtime\data` beside `bilikara-desktop.exe` |
| macOS | `~/Library/Application Support/bilikara/data` |
| Linux | `$XDG_DATA_HOME/bilikara/data`, or `~/.local/share/bilikara/data` |

New Windows installations select `runtime/data` beside the launcher and keep media
in `runtime/data/cache`. macOS/Linux keep their existing application-home location
and use its `data/` child. An existing earlier native preview's `native/` root is
still reopened when `data/` has no native checkpoint; data is never silently
merged or discarded. With the application closed, that native-format directory
can be renamed to `data/` if the destination does not exist. Its old `media/`
cache is renamed to `cache/` under the storage lock on desktop startup.

New installations do not create `.bilikara-desktop-rust-preview`. The versioned
`host-state.json` checkpoint identifies native data and is strictly validated
before startup; old preview markers are accepted only for compatibility.
`desktop-import.pending` exists only during explicit import. An interrupted
import is rejected, and successful import removes it. Legacy split-file records
require confirmed conversion. On first initialization the desktop shell checks
known locations before launching the Host and asks if a legacy candidate exists;
neither startup nor the updater silently imports them. Existing native checkpoints
bypass external discovery, and no candidate produces no dialog. Shell logs and
WebView directories do not count as initialized application data.

Detection checks record contents, not just filenames. On Windows it considers
the installation's `runtime` and known `%LOCALAPPDATA%/bilikara` and
`%APPDATA%/bilikara` homes; AppData never replaces the portable data default.
Read-only inspection reuses the native schema/chunk reader and legacy converter
without creating locks or migration backups. Only supported, validated records
are offered for import. Rejected external candidates remain untouched and show
their path and diagnostic; fresh startup continues and subsequent native
reopening does not rediscover them. An invalid current native checkpoint remains
protected rather than being reclassified as legacy or replaced with empty data.
Checkpoint errors identify missing fields or JSON error class/line/column,
without exposing saved values. Ordinary reopening uses a bounded, buffered
envelope check before the Host's full validation, avoiding an extra inspection
process or external-directory scan.

Keep the installation in a writable directory and move its complete `runtime`
directory with it. Read-only installations fail rather than falling back to
AppData. macOS retains its user-data location outside the signed app.
The application controls these data paths; Windows and the installed WebView2
runtime may still maintain their own system-level files.

Use an absolute `BILIKARA_NATIVE_DATA_DIR` for isolated development.
The earlier `BILIKARA_DESKTOP_RUST_PREVIEW_DIR` remains a data override alias;
it no longer switches backends. Trusted `BILIKARA_HOME` is also accepted as a
native root override. The direct backend's `--data-dir` takes precedence. For an
explicit Windows shell override, WebView storage uses an adjacent `<native-directory>.desktop`
directory so it cannot contaminate a new import destination before enrollment.
Existing native checkpoints remain valid; the old preview marker is no longer required.

Desktop windows initially load the script-free `desktop-startup.html`, then
navigate to the authenticated Host once its ready event arrives. The full Host
UI only initializes at that backend origin. Export font discovery/prewarming
runs as a supervised background worker; immediate image exports share its font
cache, while CSV and ordinary Host use do not depend on successful prewarming.
An unselected aria2 downloader is also probed in the background without installing
anything. A saved DownKyi selection still prepares its required tool before cache
scheduling begins. Both background workers are joined during Host shutdown.

Existing native records take precedence. A nonempty directory without a native checkpoint (or an old valid preview marker),
or a malformed checkpoint, is refused, never treated as an empty library. On macOS/Linux,
known legacy data without native records produces an explicit import instruction.
Windows starts independently in its portable directory; importing older records
is optional. The installer does not silently merge, overwrite or delete legacy files.

### First-start detection and separate desktop import tool

Release assembly adds `导入旧数据.cmd` beside the Windows launcher,
`导入旧数据.command` beside the macOS app in the archive wrapper, and
`导入旧数据.sh` beside the local Linux launcher. Each invokes the existing shell
with `--import-legacy`. Keep the macOS command beside the app while using it;
it does not mutate the signed app. The mode uses native dialogs without a
WebView, normal Host, updater, tool acquisition or media initialization.

First-start inspection and the explicitly opened tool detect the current installation's `runtime`,
Windows Local/Roaming AppData `bilikara` roots, macOS Application Support and
known legacy apps in `/Applications` or `~/Applications`, and Linux's existing
XDG/application-home root. It does not search unrelated directories or choose
the newest library silently. Multiple candidates require source confirmation;
the folder picker also accepts an old application home, `runtime`, its `data`
child or a legacy macOS app. The confirmation always offers “选择其他路径” and
explains selecting the old runtime folder. Native-format sources, including
published Preview 2, are copied and validated rather than converted.
First-start discovery checks fixed record names in known roots, without recursive
searches, media initialization or cache enumeration. Explicit data overrides keep
their isolated startup behavior. Selecting “暂不导入”, cancelling the folder
picker or failing legacy conversion prepares fresh native data and continues
normal startup; the old records remain recoverable, and subsequent launches do
not repeat the offer. A failed, confirmed external legacy source moves into the
new application home's `legacy-backup/<id>/data`, outside discovery paths. An
in-place source uses the existing transaction backup. Cross-volume relocation
verifies the raw copy first and keeps an additional recovery copy beside the
old source rather than recursively deleting user files. If safe relocation
fails, the source stays protected, the warning explains it, and fresh native
records still allow startup. No unconfirmed source is moved.
Failures include the GitHub issues address. The separate
tool remains available to choose the correct runtime/data folder later. This
does not bypass malformed native checkpoints or conflicting recovery guards.

The packaged Host exposes offline, one-shot entries:
`--inspect-legacy-import` reports paths/status without writing;
`--inspect-first-start` additionally bypasses candidate discovery for native,
unknown or interrupted destinations. `--import-only`
converts the confirmed `--import-from` source into `--data-dir` (otherwise the
normal native root); native-format sources are copied and validated without
conversion. `--start-without-import` uses the same staged transaction to preserve
in-place legacy data and initialize empty native records after a declined/failed
first-start offer. With a confirmed `--import-from`, fresh-start handling also isolates
the failed raw legacy source; a backup problem is reported separately without
discarding the fresh checkpoint. All operations exit before networking, media
configuration or normal AppState startup. The shell supervises each process with bounded output and a 120-second
deadline. `npm run test:native-import` executes current host-native Cargo output;
CI also runs native-feature reader, locking and interruption regressions.

Conversion stages and validates a complete checkpoint before switching the
directory. An in-place conversion moves the old `data` into a private sibling
`.bilikara-import-<id>/legacy/data` backup; an external source stays untouched by
default. The GUI explicitly requests `--remove-source` after source confirmation:
once installation validates, the source data directory moves into a private
same-volume `.bilikara-imported-<id>/data` backup beside its old location. Only
the data directory moves, not the installation/AppData root. Cleanup failures
are reported separately and preserve the installed data and remaining source.
Existing native checkpoints, unknown nonempty data and a different legacy
destination are protected by default. The separate tool can import after first
launch: a second explicit confirmation permits `--replace-native`, which strictly
validates and locks current native data, backs up the complete directory, then
replaces it with imported records without merging. A native source is locked and
copied with its checkpoint, record chunks, cache, device identities and file
permissions intact; links and special files are rejected. A running Host or
malformed native checkpoint still rejects replacement. The automatic first-start
flow never requests this permission.
Relevant legacy files are checked again for concurrent changes before switching.
A sibling `.<data-name>.bilikara-import.json` guard and lock serialize explicit
imports and block normal startup during an unfinished switch. Reopening the tool
recovers a validated completed checkpoint or rolls back an unambiguous backup;
conflicting/malformed recovery records preserve all files and fail explicitly.
POSIX directory changes are flushed using the existing storage helper. Backups
and unsuccessful private staging are retained for recovery, not recursively
deleted. These are process-interruption guarantees, not foreign-platform or
power-loss qualification. User records/settings and archived sessions reuse the
existing converter; only legacy conversion renews device authorization and
re-caches media. Native-format copying retains those records unchanged.

### Advanced explicit import into a separate root

Choose a **new, nonexisting** destination with an existing parent. It cannot
overlap the legacy source. From the installed backend's directory:

```sh
./bilikara-desktop-host --data-dir /absolute/new-native-root \
  --import-from /absolute/legacy-app-home
```

On Windows run `_internal/bilikara-desktop-host.exe` from the installation root;
on macOS use the executable inside
the embedded backend app. Packaged assets resolve automatically, independent of
the working directory. For shell launch, set `BILIKARA_NATIVE_DATA_DIR` and
`BILIKARA_DESKTOP_RUST_IMPORT_FROM` to those paths. Import reads the old source
only, preserves supported records/settings and uses the existing continue/new
session choice. Media is re-cached through fresh native identities. Subsequent
launches reopen native records without reimporting, even if the old source has
changed or disappeared. No login, catalog upload or automatic refresh is caused
by import. This existing entry still imports read-only into a separate root and
then starts the Host; it does not perform the import tool's in-place switch.

### Optional Windows import from an earlier installation

Normal startup does not require importing AppData. Prefer the separate import
tool for automatic detection and confirmation. The existing advanced override
workflow remains available. For an old
`%LOCALAPPDATA%\bilikara` root, open PowerShell in a **new extracted installation**
whose `runtime/data` does not yet exist:

```powershell
$env:BILIKARA_NATIVE_DATA_DIR = Join-Path (Get-Location) "runtime\data"
$env:BILIKARA_DESKTOP_RUST_IMPORT_FROM = Join-Path $env:LOCALAPPDATA "bilikara"
try {
    Start-Process -FilePath .\bilikara-desktop.exe -Wait
} finally {
    Remove-Item Env:BILIKARA_NATIVE_DATA_DIR -ErrorAction SilentlyContinue
    Remove-Item Env:BILIKARA_DESKTOP_RUST_IMPORT_FROM -ErrorAction SilentlyContinue
}
```

The source is read-only. Afterwards, double-click the launcher to reopen the
portable records without overrides. If the source is another installation's
`runtime`, substitute that absolute source path. Source and destination must
not overlap. Existing native checkpoints can instead be copied, with both
applications closed, into a new installation's `runtime/data`; never merge
them with another native directory.

This engineering guide stays in the source repository. It is not shipped in
`license/`, and startup errors do not direct users to a bundled copy.

The private bootstrap capability is delivered only over the supervised child
pipe. Direct backend execution prints that private readiness message for a
trusted caller; it does not launch a browser. Normal desktop users launch the
Tauri application.

Packaged Windows/macOS applications support explicit update/download/restart
from the existing update controls. Version/channel eligibility is separate from
package compatibility: an archive needs a bounded size and published SHA-256,
the matching native layout/version/architecture, all required resources and
libav dependencies. macOS also verifies the candidate's code signature before
activation. An older Python/PyInstaller package is refused even when the
preview-to-stable policy selects that release. Linux and source-development
launches offer checks and a release-page link for manual updates.

Download and preparation can be cancelled. Once the main desktop window commits
replacement through its private shell capability, cancellation is unavailable.
Replacement is performed by the external updater, `bilikara-updater`, which
every Windows/macOS package ships beside its backend
(`_internal/bilikara-updater.exe`, or `Contents/MacOS/bilikara-updater` inside
the embedded backend app). After validating the downloaded package, the Host
copies the installed updater into the update workspace, writes `plan.json`
there and starts it detached: on Windows it inherits no handles and leaves the
Host's kill-on-close job; a denied breakaway fails the update instead of
starting a helper that would die with the Host. On macOS it starts a new
session. An installation
without an updater offers manual updates only. Already installed releases
predating the updater still execute their own generated CMD/shell helper;
downloading a new package cannot repair that old executable's update logic.
For published Preview 2, see the one-time replacement instructions below.

Before the shell tears down presentation or exits, the updater reads and
validates its plan, opens its workspace log and prepares to wait for the owned
backend and shell (pinning their process handles on Windows). A private,
attempt-bound readiness/acknowledgement exchange in that workspace is bounded
to ten seconds at the Host. A launch error, early exit or readiness timeout
keeps the application running and reports a retryable failure. The Host stops
only the updater it just created on failure. An updater without the Host's
acknowledgement cannot replace files, even if the user later closes the app.
The shell's activation request allows thirty seconds for startup, failure
cleanup and the Host response; other private requests retain their timeouts.
These are private handoff files; the `--plan` entry, plan schema, public APIs,
package layout and release metadata contracts remain unchanged.

After acknowledgement, the updater waits for the owned backend and shell to
exit (without ever terminating one), stages a sibling installation, moves the old one aside
as `.previous-update-*`, moves the new one into place and opens it. A file or
folder still held open is retried for about 30 seconds, including the final
replacement and rollback renames. File changes run only after both owners
exit. A failure before commit restores or retains the old installation and
reopens it when restoration succeeds. If restoration itself fails, both the
previous installation and staged package remain for manual recovery, with
their paths in the log; the missing installation is not launched. Portable
Windows recovery logs stay with the data in the previous installation, and
the workspace remains available; logging does not recreate an empty install
directory that would obstruct restoring the backup. An owner
that never exits leaves everything
unchanged and nothing is reopened. Before reopening, the updater keeps its
timestamped log as `update-logs/<operation>.log` under the data root and writes
`update-logs/last-result.txt` (`installed`, `failed` or `owners_running`).
`installed` means that files were replaced, not that the new application became
ready. If automatic reopening fails, the installed files and backup remain;
the next manual launch reports that restart failure with the kept log path.
The next Host consumes the result once and cleans an owned workspace only
after the updater finishes; recovery workspaces and older workspaces without
completion evidence remain available. The log stays. The relaunched application does not inherit the old
shell's private Host variables. This is not a general crash-rollback guarantee.
After checking the new installation, the user may remove that previous
application directory.
Data remains separate from immutable program resources. On Windows the helper
preserves the existing `runtime/` only after both processes exit; its own
workspace stays outside the installation being replaced. An archive containing
`runtime/` data is rejected. External application-data roots remain in place.
Inside the Windows installation only the documented `runtime/data` root is
supported for automatic updates; other nested data overrides require manual
replacement with explicit data preservation.
The audience window, Remote and ordinary HTTP cookies cannot initiate or commit
a desktop installation. Manual release links open a validated web URL through
the shell, without navigating the player away.

Preview 1's Windows Tauri archive extraction/relaunch names remain compatible
with the native archive; legacy data still requires the explicit import above.
Preview 1's macOS extractor does not preserve bundle symlinks, so that transition
requires manual replacement with the intact native app and explicit data import.
Native-to-native macOS updates preserve safe relative bundle links. The current
native installer recognizes the current `_internal/` layout and the earlier
flat and `backend/` Windows native layouts. Earlier development candidates
whose validator rejects `_internal/` as a Python directory require manual
replacement to reach this layout; they cannot acquire new validation rules
before installing it. Their existing native data can reopen
without importing it again. Preview 2 has been released. Subsequent updater
changes still require real package installation and platform acceptance;
Linux fault-injection tests do not verify Windows Job behavior or macOS signing
and relaunch behavior.

### One-time full-package replacement from published Preview 2

The published `v0.8.0-preview.2` assets come from `3d5a8c6`, before the external
updater. Its Windows helper passes canonical `\\?\C:\...` paths directly to
CMD directory changes and relaunch commands. This old path can fail before
replacement or reopening; a newer package does not retroactively fix it.
Use a full-package replacement for this Windows transition. The macOS first
transition also needs native platform verification; full-package replacement
is available there without changing existing native data.

1. Close bilikara's desktop windows and wait for its Host/updater to exit.
   Keep a backup of the complete old installation and all configured external
   data roots. If a previous attempt left `.previous-update-*` or
   `.incoming-update-*` directories, retain them until the recovered session
   has been checked; do not combine competing data copies.
2. Download the complete package for the same OS and architecture from
   [GitHub Releases](https://github.com/VZRXS/bilikara/releases), then extract
   it into a **new sibling directory**, keeping its packaged directory structure.
   Do not overlay immutable files onto the old installation.
3. **Windows:** copy the entire old `runtime/` into the new installation beside
   `bilikara-desktop.exe`, before the first launch. This includes `runtime/data/`,
   caches, credentials, WebView storage, window preferences and logs. Also carry
   over existing top-level `data/` and `updates/` if present. Keep custom data-root
   overrides and any adjacent `<native-directory>.desktop` storage unchanged;
   an override inside the old installation must point to the corresponding
   preserved directory at its final location. Never delete `runtime/` to upgrade.
4. **macOS:** retain the intact new `bilikara-desktop.app`, including nested
   bundles and relative resource links. With the app closed, keep the old app
   as a backup and put the complete new app in its place using Finder (or
   `ditto`). Leave `~/Library/Application Support/bilikara/` and any configured
   external data root intact. Native Preview 2 data needs no legacy import.
5. Open the new desktop launcher, check its displayed version and confirm the
   intended session, queue, settings and cached media. Keep the backup until
   these checks pass. Update shortcuts to the new location if it changed.

New native data roots default to 1080P high frame rate with Hi-Res preferred;
saved or explicitly imported quality preferences remain unchanged. Settings
also offers a Host-only diagnostic ZIP through the existing native save dialog
(or browser download). It uses the shared sanitized diagnostic renderer and
bounded connectivity probes; it does not include login checkpoints or credentials.

## Shared Catalog pagination

The Rust Catalog reader explicitly requests `format=paged` for search,
category-song windows and songs within a selected name/artist group. A compatible
Worker returns `matched_count`, `offset`, `next_offset` and `has_more`; the existing
Host and Remote views use those fields without requesting a separate count or
downloading the entire library. An older Worker may ignore the opt-in and still
return a capped array; the client retains that limited-result behavior and does
not invent a total or treat repeated first-page data as a subsequent search page.

Unselected name/artist group lists stay on the legacy protocol until their
client data loading supports server-side group windows and counts. Enabling song
pagination does not deploy the Worker or apply its database migrations.

## Song ratings and request contributions

Host-selected session users and identity-bound Remote users can rate a current
or played song through the shared Rust rating service. HTTP and typed Internet
Remote commands use the same bounded pending/completed ledger. A `queued: true`
response acknowledges a score held by the Host until playback eligibility;
only Catalog acceptance completes delivery. While an entry is `waiting`, the
same user may replace its score under the AppState lock. Once sending starts,
replacement is rejected; failures release the reservation for an explicit retry.
The `song_ratings` snapshot includes `score` alongside `status` so Host and Remote
can reopen the saved value. Both keep the rating entry openable; eligibility
disables saving rather than viewing. Saving a waiting score remains editable,
and unrelated snapshots preserve unsaved edits. Sending or accepted entries show
their actual saved score without permitting replacement.
This is session-local duplicate protection, not durable
exactly-once delivery across crashes or ambiguous network failures.

Each successfully committed explicit song request can enqueue its seven public
metadata fields through the existing bounded Catalog append worker. Failed,
duplicate or stale adds do not enqueue. A full queue or delivery failure does
not undo the local request. Neither login, startup nor library import triggers
bulk publication. `song_rating` describes this ordinary action.

## Administrator operations and cache diagnostics

The native Host retains review, blacklist restore, tag reset, video/UP deletion
and explicit maintenance routes through the shared Rust Catalog service.
`catalog_write` and `maintenance` describe available operations, not authorization:
requests require the local Host identity and administrator-secret verification.
LAN and Internet Remote identities cannot invoke them, even with an admin secret.
`tagger-yomi` starts the existing Worker job. `monthly-d1-refresh` is a supervised
Rust task: it exports Catalog once, combines configured and exported UP IDs,
probes first pages, skips UPs above 8000 submissions, and uploads only missing
karaoke entries in authenticated batches of at most 500. It reuses probe pages,
waits between subsequent page/UP requests, retries failed pages at most three
times, and rejects duplicate local starts. Shutdown stops further work after
in-flight bounded network calls return; no Python runner is launched. This job
is never scheduled by startup, login or ordinary local-library refresh.
Summary-only progress and outcomes are recorded in `logs/monthly-d1-refresh.log`;
credentials and upstream bodies are excluded.

The separate administrator CLI is `npm run catalog:refresh -- [options]`.
It builds the current host-native `bilikara-catalog-refresh` with the locked
repository toolchain. It preserves the source maintenance command's local/D1/
union UID selection, latest/page-any probe, filtered-page traversal, bounded
upload batches, dry-run and configurable retry limits (zero is unlimited).
Set `BILIKARA_ADMIN_SECRET` in the environment; the secret is never a CLI argument.
The retained Source Host transports this job to Rust, including its process-wide
duplicate-start guard. The native Host's supervised job above keeps its existing
fixed recipe and shutdown policy. Neither command runs automatically or acquires
credentials. `test:catalog-maintenance` checks the CLI against isolated services.

Cache tasks append to `logs/<source>/<item_id>.log` under the data directory,
where source is `native` or `downkyi` (`bbdown` logs belong to releases before
its v0.9 deprecation). Lines use local timestamps and
start with the song title. Logs are not merged or truncated at 1 MiB. Song logs
remain for the whole Host run, including items that already left the current
song/playlist, so failed or slow downloads stay diagnosable; Host shutdown
removes them. AppState snapshots and
typed Internet Remote projections include aggregate downloaded/total bytes and
ordered per-track progress. An unknown total remains zero until all track sizes
are known. These transient fields are reset with a new attempt, terminal event
or data reopen; Host and Remote do not reconstruct them from diagnostic text.

Manual cache retry preserves the observed item incarnation and the caller's
`force` flag across local and Internet Remote transport. Ready items require
`force`; only pending, queued, downloading, failed or ready items inside the
current automatic cache window are eligible. Admission rechecks these conditions
under the worker/AppState locks before reserving a replacement attempt. Normal
manual retries enter the front of the normal queue. Only a forced retry of the
current song while a different song occupies the primary worker uses the urgent
lane; `force` does not bypass cache-window or backend capability checks.
An explicit forced repair retires the old playback program immediately; a
failed repair does not republish it. Automatic preference replacements keep
the readable artifact until a validated replacement is published, including
when the replacement attempt fails. The native package tests cover both paths.

Part audio supplements use `POST /api/cache/audio` with the current item ID,
exact item incarnation and available page number. Native AppState owns the
operation and its progress; no song admission/requester change occurs. One
reserved supplement worker operates beside the primary and urgent workers.
Repeated requests for the same active page share one attempt. A different
supplement, or a supplement requested during the same item's full refresh,
reports busy. Ordinary force refresh retains its cancellation behavior;
other ordinary and urgent cache work continues independently.

The producer reuses verified existing video/audio bytes through hard links or
copies, downloads only the missing audio and atomically publishes a complete
immutable candidate group. Existing committed groups are not modified. Reuse
preserves existing variant IDs and labels even if page ordering changes. Cache
attempt tokens, item incarnation, publication identity and media validation
remain mandatory. The candidate is retained by the artifact lifetime manager,
while the current playback program stays unchanged. Explicit audio selection
adopts the candidate through the existing versioned audio-selection command.
Unselected candidates are transient to the live session; reopening drops this
projection, while an adopted group follows ordinary checkpoint/cache recovery.

### Audit compatibility decisions

Native checkpoints now use schema 3. `host-state.json` atomically publishes a
manifest; growing history, played records, session archives, backup records and
all saved per-user Gacha preferences live in immutable, hash-checked pieces of
at most 1 MiB in `host-records/`. Schema 1 and 2 are read automatically and
converted on the next state write during startup. The original manifest bytes
are saved once as `host-state.v1.backup.json` or `host-state.v2.backup.json`;
record pieces referenced by the schema-2 backup are retained. Older binaries
cannot read schema 3. To roll back, fully exit the app, copy the complete data
directory to a separate backup, then restore the matching old manifest over
`host-state.json` before starting the older version. This restores the state at
the first upgrade, not subsequent edits. A new schema-3 installation has no old
manifest backup. Migration preserves the loaded configuration; it cannot recover
preferences already discarded by an earlier build.
Copy the whole data directory, including `host-records/`, when backing up or moving data.
The queue retains its admission limit; historical collections no longer share
that queue limit. Resetting runtime data preserves played archives and resets
all users' Gacha preferences to defaults.

Gacha weights and exclusions belong to AppState and persist per singer. Host
requests may name the selected singer with `requester_name`; LAN Remote uses its
registered identity, and Internet Remote uses its validated session identity.
Unregistered LAN devices and Internet peers have isolated, temporary preferences;
LAN registration adopts these into the singer's preferences if none exist yet.
Registered device bindings retain up to 256 devices, reclaiming older bindings
without refusing new visitors. An evicted device can register again. Temporary
preferences retain at most 256 keys and do not enlarge the checkpoint. Saved
user preferences are neither evicted by user count nor limited to 64 KiB; they
use the same split-record storage as history. Host requests may select only a
singer in the current session. Registration commits the singer, device digest
and adoption of temporary preferences atomically; a failed commit changes none
of them. Preferences can change during a refresh: newly discovered sources join
the available list, while saved weights and exclusions remain in effect. Sources
temporarily absent from the list retain their exclusions. An explicit pool reset
clears exclusions. On startup the old `gatcha_pool_config.json` is imported into
AppState defaults if missing, then renamed to `gatcha_pool_config.legacy.backup.json`
without overwriting an existing backup. Future writes use AppState only.


A failed or partial manual refresh releases its cooldown immediately. The next
manual refresh prioritizes failed UIDs and still refreshes every configured UID
and favorite folder incrementally, preserving a complete summary; successful scans use
a 60-second cooldown. Source preview/import does not consume that cooldown.
Favorites refresh reads through the prior folder checkpoint, including more
than one page of additions. Its new entries join the existing incremental UID
append; cloud publication remains the existing bounded, best-effort queue.
Explicit source imports also append only additions. Legacy schema rebuilds compare against the published local cache and append
only newly discovered UID/favorite records, without reuploading existing data.
Anonymous users may preview/import public favorites. Restricted favorites still
use Bilibili's access checks. Corrupt source configuration is backed up without overwriting earlier backups,
valid UID/profile entries are salvaged where possible, defaults are restored when
needed, and a Host toast reports recovery. Unknown future versions fail explicitly
without replacing the source file. A newly verified Bilibili account triggers its
initial library refresh even during the previous account's success cooldown;
repeated login refreshes for the same account respect the normal cooldown.

Cloud reads retain two concurrent upstream requests, coalesce identical reads,
and wait within a bounded deadline instead of immediately rejecting overlap.
Bilibili JSON reads share a process-wide four-request limit and 250 ms start
spacing; identical requests share a result within the same credential/header
scope. Queued distinct reads use FIFO admission; refresh pagination waiters
observe cancellation within 50 ms. A request already performing network I/O
still uses its bounded network timeout. Repository page pacing (5 seconds for submissions, 3 for favorites) and
bounded retries remain in force. DownKyi retries transient media validation
failures within its ten-attempt budget; terminal authentication/capability errors
remain terminal.

Native can attempt guest downloads; upstream access restrictions still apply.
DownKyi retains its login requirement. (Before its v0.9 deprecation, BBDown could
also download as a guest and preserve an EAC3-only audio track; it reported
observed file lengths once per second rather than exact wire bytes.) yt-dlp interfaces remain,
but both `yt-dlp` and `ytdlp` selections are unavailable: status reports disabled,
and prepare/selection return 501 `cache_source_unavailable`. No native yt-dlp
process is launched. Updates have no fixed total download deadline;
read timeouts, cancellation and size checks remain active. Diagnostic exports
redact OS login names from `USERNAME`, `USER` and `LOGNAME`, as well as singer names.
They include bounded configuration snapshots, tool availability, cache item state,
and the shell startup log passed through `BILIKARA_DESKTOP_STARTUP_LOG`. The shell
log includes backend stderr and diagnostic/export stage timings. Log tails are
limited to 64 KiB each, selected configs to 1 MiB, and symlinks are skipped.
Diagnostic filenames include the local timestamp.
Both HTTP and Internet Remote remove cloud entries only after upstream `-404`;
deletions share a limit of eight distinct videos per minute, deduplicated by BV.

`BILIKARA_BILIBILI_COOKIE` is a launch override, validated with Bilibili before
use. An invalid/unverifiable override leaves saved login intact. Manual Cookie
configuration also validates login and replaces the active credential. Logout
clears the active credential and saved login; logout or a successful QR login
records only the dismissed environment value's digest, preventing that same
value from reappearing after restart. A different environment value is a new
override. Desktop QR credentials remain in the legacy-named `BBDown.data` file;
since BBDown's v0.9 deprecation no BBDown process receives them. `bilikara_native` is a separate local
Host/Remote browser identity cookie and is never a Bilibili credential.

Desktop **Open login page** opens Bilibili's normal website in a separate,
ephemeral native window, rather than opening the QR confirmation URL in an
external browser. Complete the official login there; the shell reads only the
required Bilibili cookies, and the Rust Host verifies them before saving the
existing `BBDown.data` format. Closing the window cancels that attempt. QR login
remains available. The website receives no application IPC permissions; app
launches, downloads and unrelated top-level navigation are blocked. This window
is an exception to the shared Host/audience WebView store: it never reads an
external browser's profile. Official verification/CAPTCHA availability still
depends on Bilibili and the platform WebView.

`npm run test:native-login` checks the private import/verification/persistence
boundary against isolated TLS fixtures. `npm run test:native-login-window`
additionally requires Linux X11 tools (`Xvfb`, `openbox`, `scrot`, `xdotool`) and
checks an actual ephemeral Tauri WebView against a local HTTP fixture, including
HttpOnly reads, denied IPC/downloads and store isolation. Neither gate logs into
a real Bilibili account or qualifies Windows/macOS website compatibility.

Zero or missing playback duration is accepted as a transient observation.
Playback commands keep working; history-start and rating-threshold transitions
wait for a positive observed duration. No duration from an earlier observation
is substituted.

Closing the desktop main window or using native menu Quit checks native exports, including Remote export
transfers. While an export is active a native OS dialog offers forced exit or
continuing the export. Forced exit skips the export grace period; normal backend
shutdown still has a bounded cleanup period. On Windows the Host owns a
kill-on-close Job Object and watches the shell process handle. Download children
inherit the job; if shutdown hangs after shell death, a five-second watchdog
exits the Host so the owning Job handle closes. The explicitly detached update
installer can finish after Host exit. Windows process behavior and native dialogs still require platform testing.

On Linux, supervised aria2c processes (and formerly BBDown) receive a kernel parent-death
signal before executing. A parent check closes the startup race, so Host crashes
and forced termination also stop the tools when Rust cleanup cannot run. Normal
cancellation and timeouts still terminate and reap the owned process group. This
protection is limited to these supervised download tools; the detached update
installer retains its separate lifetime. Windows retains the Job Object policy
above; this Linux mechanism does not establish macOS crash-cleanup behavior.

The supported HTTP surface follows this repository's Host/Remote callers.
Registered LAN Remote actions include remove/play-now/move-next in the
queue, recent-session listing, and exporting current or archived sessions. Raw
export-data projections and queue-wide clearing remain Host-only; Internet
Remote still does not expose file export.

### YouTube quick-request input

Host, local Remote and public Remote accept YouTube `watch?v=…`, `youtu.be/…`,
`shorts/…`, `live/…`, `embed/…` and legacy `v/…` video URLs, including mobile,
music and privacy-enhanced embed hosts. Scheme-less YouTube links and pasted
share text are accepted. Timestamps, tracking and playlist parameters are
removed when creating the canonical single-video URL.

Share text may contain one distinct YouTube video; repeated links to the same
video are harmless. Multiple different video links prompt the user to keep one.
Playlist/channel-only links and invalid video IDs are rejected. The `live/`
URL form accepts completed recordings; active live streams retain the existing
unsupported status. URL recognition does not bypass video availability or
playback compatibility checks.

Rust owns input normalization; the public Remote transport extracts the same
catalog identity. Both parsers run `tests/fixtures/youtube_inputs.json`.

Native YouTube signature solving uses the pinned in-process QuickJS/EJS assets;
the product launches no yt-dlp, Node or Python helper. Building the runtime
requires libclang for rquickjs bindings (set `LIBCLANG_PATH` when it is not
discoverable). Compatible independent H.264/AAC tracks use the existing media
normalizer and player; input and service limitations are in the
[quick guide](quick-start.md#youtube-可以怎样点歌).

### Bilibili parts without separate audio

When manual binding is required, Rust checks up to four parts before showing
the picker. It stops starting checks after 1.8 seconds. Unknown results leave
selection available. Host and Remote show a conditional note on selection
and use the actual cache result for progress and failures.

The cache resolver keeps DASH selection for parts with separate audio. For
a combined file it prefers a single MP4, then a single FLV, with the smaller
file preferred within a format. Consecutive pieces are unsupported. The
native HTTP downloader and [companion](../media-libav/COPY_REMUX.md) stage
the requested AAC or AVC track before normal validation and atomic publication.
A missing companion or unusable track fails the group with the part number.
Existing offsets between parts are preserved.

### Queue ordering rules

The current program is separate from the waiting queue. Queue ordering is owned
by Rust AppState and serialized with admissions and playback transitions; a
successful sort moves existing item IDs and their complete payloads, rather than
reconstructing or removing requests.

| Action | Waiting-queue behavior | Current program |
| --- | --- | --- |
| Ordinary request (`点歌`) | Insert a `cycle` item into the singer rotation, leaving existing items in relative order. | Starts the item only when both current and waiting are empty; a previously accepted waiting head takes precedence. |
| Queue next (`顶歌`) | Move the selected ID to index 0 as `priority`. Multiple queue-next actions put the most recently committed action first. All other items retain their exact relative order and payloads. Repeating Top on an already-first priority is an exact no-op. | Unchanged. |
| Drag / move to position | Move the selected ID to the requested final zero-based index (clamped to the current queue bounds), mark it `manual`, and leave all other IDs in relative order. Moving to its existing index leaves its slot type unchanged. | Unchanged. |
| Default sort (`重新排序`) | Clear every `priority` / `manual` marker, including a queue with just one waiting song, and rebuild singer rotation. Within each singer, preserve the songs' **current** relative order, not their original request order. | Unchanged. |
| Next song | Consume committed waiting index 0 without reshuffling any remaining item. Only selection of a `cycle` item advances the ordinary cursor. Stale or repeated playback-generation commands are rejected. | Finishes the previous program. |
| Play now (`立即播放`) | Remove the selected waiting ID and make it the current program immediately. | Finishes and replaces the previous program. This is a different action from queue next. |

Singer rotation follows the session seating order, starting after the last
ordinary (`cycle`) selection and wrapping around. A persisted
`stable_cycle_cursor.last_user_id` stores that stable singer identity independently
of the current song. Priority/manual playback and explicit Play Now never consume
or reset it; no additional fairness counter or turn debt is maintained. For singers A/B/C with A last selected ordinarily,
new ordinary requests follow B/C/A, skipping singers with no waiting song.
Only registered singers' `cycle` items participate. During a cycle rebuild,
`priority`, `manual`, and unregistered-singer items keep their occupied slots;
explicit moves, insertions ahead of them, and playback can still shift their
numeric positions. A new ordinary request is inserted after all existing fixed
slots, so a manually moved song near the end can delay an otherwise earlier
singer turn until default sort clears that marker. Removing a singer does not
remove that singer's queued songs.

Cycle counts use currently waiting cycle songs, not historical plays. A singer
with no waiting songs can return after several empty rounds without accumulating
an old turn count. Readding a deleted name creates a new stable identity: retained songs keep their
old owner and do not silently join the new singer's rotation. Renaming preserves
the identity, bound devices and queue ownership; existing request/history labels
remain the names recorded at request time. Changing seating explicitly rebuilds cycle slots
without releasing existing priority/manual markers. Renaming retains the cursor ID;
removing its singer resets the anchor to the first remaining seat, without credits.
Selecting an orphaned cycle song has the same deterministic empty anchor.

The cursor cannot be reconstructed from current/queue alone: ordinary Next to
a cycle head and explicit Play Now of that same head leave identical current,
waiting items and slot markers, but only the former consumes an ordinary turn.
One saved stable ID (including an initialized-empty sentinel) distinguishes these
states without a play-count ledger, turn debt or a second scheduling authority.

The nullable cursor field is additive to the version-1 seed/checkpoint/backup.
Absent/null means a legacy save: migrate once from an ordinary current singer,
otherwise initialize at the first seat. An initialized object with a null singer
is distinct from legacy absence, so an explicit Play Now cannot acquire a turn
after restart. Native checkpoints and the retained Python file adapter carry the
Rust cursor unchanged. Backup restore preserves exact waiting order and markers;
restart/restore still creates fresh media incarnations and invalidates old playback.
The private additive `last_playback_generation` also makes reopened programs newer
than the saved process, so its late EOS cannot name the replacement program.
A legacy priority save cannot recover its unknown historical ordinary singer;
the deterministic first-seat migration changes only future insertion, never saved order.

For example, with A singing and A1/A2/B1/B2 waiting, topping A2 and then default
sorting yields B1/A2/B2/A1. Default sort restores alternating singers, but keeps
A2 ahead of A1. Repeated priority actions can postpone ordinary requests; there
is no priority quota or automatic timeout.

Concurrency boundaries to keep in mind when interpreting feedback:

- Host, LAN and public Remote bind Top, drag, Resort, removal, Play Now and Next
  to the displayed queue's `queue_version`, including item incarnations, singer seats and slot types. Rust
  checks it under the mutation lock. A changed queue rejects the old destination;
  cache progress, metadata and player settings do not invalidate it. Version-1
  unversioned callers remain accepted for compatibility; they cannot detect a
  queue they did not identify. Updated clients send the observed token when the Host advertises
  `queue_mutation_version >= 1`; older Host parsers retain their original fields.
  Next additionally validates the playback generation; queued player Next controls
  carry their original queue token through delivery, rather than adopting a new one.
  Natural EOS is a trusted completion of its exact playback generation, not a
  user-selected waiting order; it consumes the then-committed head without a
  queue token, so a simultaneous admission or Top cannot strand a finished song. Identical
  ordering policy and item incarnations have the same content token.
- Top, positional moves and Play now reject a no-longer-waiting ID with
  `queue_item_missing`; removing an absent ID also fails. A valid move to the
  existing index remains a successful no-op and preserves its slot type.
- Internet Remote retains the 10,000-item core capacity and original queue
  versions/indices. Its public display may show a byte-limited queue/history
  prefix, with original/displayed totals and a localized notice; Host/LAN data
  stays complete. Oversized dense catalog/source pages continue from the first
  omitted row, preserving totals. Incomplete editable source selections are
  refused rather than saved with hidden entries missing. The transport supports
  up to 512 KiB per UTF-8 logical message, bounded frames and 4 MiB of pending
  receive buffers. Playback/identity information stays complete; a message that
  still cannot fit is refused before sending any frame. An unusable state keeps
  the last usable snapshot and refuses public mutations until recovery.
  A result that grew after a committed action
  explicitly reports completion so the user does not repeat it. Host/LAN HTTP
  limits and archive/session exports are unchanged.
- Finished programs have session-play ledger entries. A program that never
  started can be absent from the eligible history list after Next/Play now, even
  though sorting itself never removed it. Removing the current item atomically
  promotes the waiting head with one new playback generation. There is no empty
  current window in which a new admission can overtake accepted songs. Duplicate-request checks cover active
  songs and started songs in this session's history, across all singers. An
  unstarted skipped song can be requested again; repeating an active/recorded
  song requires the explicit repeat confirmation.

Committed item transitions also enter a private 256-event diagnostic ring,
exported by Host diagnostics and persisted across restart. Each entry contains
item ID/incarnation, from/to, reason, operation, actor channel, queue token,
playback generation, started flag and timestamp; never song titles, URLs,
requester names or credentials. Unstarted skips use `skipped_unstarted` plus the
actual operation; they do not fabricate played history. Delete, Next, Play Now,
deferral, queue clear, backup replacement and session/reset actions remain distinct.
Failed/conflicting mutations publish neither departures nor new state. The ring
is recent evidence, not an unlimited history or proof of a specific field incident.

Regression coverage in `rust-runtime/tests/native_playlist_stress.rs` checks singleton
marker resets, repeated priority actions, per-singer relative order, concurrent
native callers, and conservation across admissions, moves and playback changes.
The same actual AppState suite adds deterministic random user counts,
seating changes, additions/removals/renames, returning singers, concurrent roster
changes and admissions, empty/full rosters, duplicate/repeat rules, invalid
targets and stale playback commands. `tests/native_host_business.test.mjs` checks
the real persisted roster/queue and fresh incarnations across process restart.
In the stress scenarios that start each selected program and perform no explicit
deletions or session replacement, every successful admission must remain active
or have an ended session-play ledger entry. Other intentional departures must
have the exact authorized ID delta and the appropriate private diagnostic reason.
Expected waiting IDs and ended IDs are accounted for from the submitted action,
so an unexpected removal cannot pass merely by being recorded as ended.

The shared AppState bounds the current program plus waiting queue to 10,000
items. Both ordinary and priority admissions enforce this bound under the state
lock, including when the current slot is empty. Desktop Host is exempt from
Native Beta's separate 200-waiting-song HTTP limit. Rejected admissions do not
evict an older song or write an unrestorable oversized backup.

Run `cargo test --manifest-path rust-runtime/Cargo.toml --locked --test queue_ordering_r7`
for the R7 golden/concurrency/departure cases. The same source is exercised through
real Native Host/LAN HTTP by `npm run test:native-host`, retained Python Host HTTP
by `python deprecated/run_source.py -m unittest tests.test_queue_ordering_r7`, and Chromium/WebKit by
`node --test tests/queue_ordering_browser.test.mjs`. These Linux checks do not
qualify physical iOS/Android, AirPlay, DLNA receivers or packaged platform products.

Replay the larger deterministic run (100 random sessions × 500 steps, plus eight
concurrent sessions with eight callers × 96 steps each):

```bash
npm run test:playlist-stress -- --stress
```

`--seeds`, `--steps`, and `--concurrent-sessions` adjust this opt-in run; ordinary
Rust test discovery keeps a smaller regression workload. The Node entry selects
the current locked host-native Cargo test artifact; it needs no Python/FFI adapter.
Successful pressure
tests establish the checked invariants for those runs, not a diagnosis of a
historical user report without its operation trace.

These legacy routes remain unavailable (501 `native_unavailable`):

| Legacy route | Current in-repository workflow |
| --- | --- |
| `/api/playlist/move` | Ordered drag/drop through `/api/playlist/reorder` |
| `/api/backup/restore` | Session-choice continuation; no direct restore caller |
| `/api/player/av-offset` | `/api/player/av-delay-action`, `type: set_persistent` |
| `/api/mode` | Local playback is the supported mode; the old mode button is hidden |
| `/api/player/playback-selector` | Retired playback-selector interface |

Short-link redirects keep complete-domain Bilibili validation. Metadata keeps
`/x/web-interface/wbi/view`; the unsigned request was confirmed to return valid
metadata during this audit, so no speculative endpoint change was made.

### Compatibility environment and exports

| Legacy input | Native behavior |
| --- | --- |
| `BILIKARA_HOST` | Bind to the requested local IPv4 address or IPv4 hostname; an explicit LAN bind retains a separate loopback listener for the shell. Default: all IPv4 interfaces. |
| `BILIKARA_PORT` / `--port` | A nonzero CLI port wins. Only a standalone Host uses a nonzero environment port. With neither override, the Host uses its automatic port policy. |
| `BILIKARA_MAX_CACHE_ITEMS` | First-run default, clamped to 1–5; saved preferences take precedence. Unset defaults to 3. |
| `BILIKARA_APP_RELEASE_API_FALLBACKS` | Additional stable release metadata URLs. |
| `BILIKARA_APP_RELEASES_API_FALLBACKS` | Additional preview release metadata URLs. Both lists accept comma, semicolon or newline separators and HTTP(S) only. |
| `BILIKARA_UPDATE_DOWNLOAD_PROXY` / `_FIRST` | Restore the existing proxy template and proxy-first ordering, with ordinary download fallbacks. |
| `BB_DOWN_PATH`, `ARIA2C_PATH`, `BILIKARA_TOOL_ASSET_BASE_URL` | Existing tool path / asset source overrides remain supported. |
| `YT_DLP_PATH` | Retained legacy adapter interface only; it does not enable native yt-dlp. |

CSV preserves the raw display title and the historical `播放时间` header. Image
exports keep `bilikara 歌单导出`. Filenames use
`bilikara-{source}-{YYYYmmdd-HHMMSS}` and the actual format extension. One image
page is PNG; multiple pages are rendered sequentially and packaged as ZIP. HTTP
MIME, filename and desktop save-dialog filters all follow that result. The
10,000-row / 16 MiB input and 64 MiB native output cutoffs are removed. A single
export slot still bounds simultaneous rendering/transfers; the desktop download
transport retains its separate 512 MiB response guard. Extremely large exports
remain subject to available memory/disk and are not streamed row-by-row.

In v0.7.2, `bilikara/bilibili.py::resolve_video_reference` recognized `b23.tv` and
`bili2233.cn`, opened them through urllib and used the final response URL. It did
not offer arbitrary third-party short-link input. Native keeps these supported
entry domains and validates redirect targets; share text without a space before
the URL preserves the selected `p` value. The historical urllib implementation
had broader downstream redirect behavior, which is not restored.

Startup owner enrichment is limited to 32 attempts, retries failed records no
sooner than 24 hours later, and persists only hashed URL attempt timestamps.
Untried records precede old failures. Host-header validation uses a read-only
projection of actual interface addresses (refreshed every five seconds), and SSE
clients share serialized state frames per revision and role. Checkpoint writes
still serialize and durably publish under AppState's commit lock; the redundant
whole-state JSON tree has been removed, but history cloning/chunk rewriting is
not an append-only persistence engine.

## Experimental current-song deferral

In the Host queue, drag the current song's circular playback badge into the
waiting list. The insertion line shows the selected position. With A playing
and B/C/D waiting, dropping A after C immediately promotes B and leaves C/A/D
waiting. Dropping at either edge of B leaves A next after B. When A returns,
it starts from zero, not its interrupted playhead. This explicit gesture skips
the ordinary next-song countdown; the existing Next button is unchanged.

The badge also opens a translated explanation on click/tap. Dragging starts
after 6px of movement, supports mouse and touch, and scrolls long queues at
their edges. Release outside the list, Escape, capture loss, backgrounding or
a changed playback/queue identity cancels the gesture. An empty waiting list
disables it. The handle stays busy until the command settles. Desktop and
Android Host use the same implementation; Remote gains no new control.

`POST /api/playlist/defer-current` is Host-only in the native server. Its one
Rust AppState mutation validates the current item/incarnation, playback
generation and captured waiting order before promoting B and inserting A.
Progress-only revisions do not invalidate the gesture. A stale command returns
409 without changing state; a persistence failure retains the original state.
The original request, selected tracks and cache identity survive, without a
second request/history count. Playback segments retain existing export-threshold
semantics. Ordinary cache-window eviction still applies. New playback generations
revoke old seeks/status observations, so A cannot resume its previous playhead.
The existing per-song pitch/volume/delay reset policy is reused.

Architecture: this is Rust-owned stateful policy in `rust-runtime`, not a new
pure `rust/` rule. Python changes are only command/HTTP/cache-sync adapters;
there is no Python policy mirror, new FFI symbol or external service operation.
The gesture is vanilla JavaScript and adds no third-party dependency.

## LAN ear-monitor playback anchors

Native Host and LAN Remote snapshots advertise `capabilities.ear_monitor` according
to the persisted `player_settings.ear_monitor_enabled` permission (default true).
For an accepted playback observation, `player_status.anchor` contains the current
`item_id`, `playback_generation`, `status_sequence`, `host_mono_ms`, `media_time`,
`audio_time`, `av_delay_ms`, `paused`, nullable `play_intent`, `transition_hold`, `rate` (currently 1),
`key_shift` and `source` (`web`, `cast` or `native_output`). The timestamp is from
one process-wide monotonic origin, not the system wall clock; reconnecting clients
must resample it after Host restart. Audio position is
`max(0, media_time - av_delay_ms / 1000)`, matching the Host split player.

Timing metadata is stored separately from the status used for duplicate detection.
Web observations with valid B2 timing pair the media position with its frozen
browser sampling instant, translated into the Host process's monotonic clock.
Only the authenticated loopback Host's current claimed generation may submit it.
Queue delays over two seconds retain the original sampling time while the total
calibration-plus-transit age remains within 30 seconds. Unavailable, expired or
malformed new-client timing falls back to the existing
adapter-entry receipt (before validation and durable commit I/O), counted as
`degraded_receipts` with its fixed reason in Host diagnostics. This keeps the
first resumed observation anchored after a long pause or loading interval, even
if calibration is unavailable. Old clients without timing retain a separately
counted `legacy_receipts` fallback. Receipt modes include transport/queue bias;
an explicit foreign clock epoch or a timestamp over the 15 ms hard future limit
still suppresses the anchor. Existing authorization/claim failures still reject
the request without changing playback state or its previous anchor.
Cast receipts retain their existing adapter-entry timing. See the
[sampling and calibration contract](ear-monitor.md#观测采样时刻与标定) for fields,
fixed quality/age bounds and restart/recovery behavior.
Replaying an accepted sequence does not refresh its anchor or produce a conflict.
Snapshots never create timestamps. A changed item or playback generation hides
the old status and anchor; a change of output owner hides a mismatched anchor
until that owner commits an observation. Effective AV-delay changes alone do not
refresh the anchor time: a client can shift the target by subtracting the difference
between the new effective delay and `anchor.av_delay_ms`. Key shift is informational;
ear monitoring does not follow Host pitch changes. Remote playback
is available only for `source: "web"`; TV/native output positions are diagnostic.

### Clock sampling

`GET /api/ear-monitor/clock` returns
`{"ok":true,"data":{"host_mono_ms":123456.7,"clock_epoch":"opaque-epoch"}}`. It accepts an authenticated Host
or LAN Remote cookie from a loopback, private or link-local peer, including IPv6
ULA/link-local, RFC 6598 CGNAT (100.64/10), and IPv4-mapped LAN addresses. Global
IPv6 peers remain unavailable because their address alone cannot establish a LAN
connection. Invalid credentials return 403;
a public peer returns 403 `ear_monitor_unavailable`. Each device cookie has a
rolling limit of ten accepted requests per second, shared across tabs; exceeding
it returns 429 `ear_monitor_busy`. Sampling bypasses ordinary API slots, performs
only a short authorization/limiter operation under AppState's lock, and reads
the clock outside that lock without mutating state revisions or persistence.

Clients can take 6–8 round trips and choose the smallest RTT, estimating
`offset = host_mono_ms - (local_send_ms + local_receive_ms) / 2`. Existing SSE
`heartbeat` events add `host_mono_ms` beside `state_revision`, from the same origin,
for drift detection. Cached full `state` frames gain no per-frame timestamp and
no additional periodic message is sent. Internet Remote's explicit public
projection excludes anchors and the ear-monitor capability. The Python source
Host does not implement these Rust-only interfaces.

### LAN audio service and Host permission

The [LAN Remote ear-monitor contract](ear-monitor.md) defines tracks, versioned
`audio` URLs, `original` fallback, Range/HEAD, concurrency, errors and the persisted
Host permission (`player_settings.ear_monitor_enabled`, default true). It also
covers browser restrictions, demand-driven AAC conversion, the independent
256 MiB `.ear` storage budget and anonymous diagnostic-package fields.

The desktop **Tools & Devices** rail destination shows **LAN ear monitor →
Allow LAN ear monitoring**. Phone Host puts the same section at the top of
**My → Settings**, keeping its five primary dock entries.
Only Host may change the permission through `POST /api/ear-monitor/settings`;
Remote clients consume the dedicated LAN interfaces and the capability flag.
See the service contract for shutdown/lease behavior and current error codes.
The [audio companion contract](../media-libav/EAR_AUDIO.md) owns its ABI and
encoding validation; [Pure K media output](purek-media-output.md) owns casting.
