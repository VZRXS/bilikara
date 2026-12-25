# Native desktop Host

The desktop shell starts one supervised `bilikara-desktop-host` process. It owns
the Rust AppState and the native HTTP/SSE/media services. An installed product
needs no Python, Cargo, source checkout or environment variable. The retained
Python Source Host and its FFI tests are a development path only and are not in
any package; see [Source compatibility](source-compatibility.md).

This guide covers the desktop listener, build, package layout, data, updates,
the queue and cache contracts of the native Host. Other topics have their own
guides: [playback engines](media-backend.md), [casting](cast-media-output.md),
[LAN ear monitoring](ear-monitor.md), [CI and Bundle](ci.md),
[shared Host UI](shared-host-ui.md) and [UI decisions](ui/design-decisions.md),
[automatic volume](automatic-volume.md), [local sources](source-management.md),
[shared catalog](shared-catalog.md), [account sync](user-sync.md). User
instructions are in [quick start](quick-start.md) and [upgrading](upgrading.md).

## Listener, Remote entry and network state

The HTTP runtime has two asynchronous workers. Authorization, Remote admission,
SSE/export admission, static files, media path checks and pins run in the blocking
pool, so waiting for an AppState commit or a slow disk cannot stall unrelated
sockets and deadlines. Media/SSE guards release immediately when the state lock is
free; contended cleanup runs in the blocking pool and drains before shutdown.
Commands are still serialized and durably committed under the AppState lock.

LAN Remote links and QR codes are `http://<LAN address>:<port>/remote`, without an
invitation parameter. Opening `/remote` (also `/remote/` or `/remote.html`) sets a
device cookie and shows name registration. An existing cookie is reused, and a
stale one can rejoin after a Host restart. Singer bindings are stored as token
digests in the private checkpoint and survive "continue previous session",
including for phones that kept the page open. Starting a new session, removing the
singer or resetting runtime data revokes them. The entry grants neither Host
management nor `/media/` access; both need the private loopback Host session.
Public rooms have their own password and signaling.

### Port and preferences

`host-network.json` beside `host-state.json` stores `schema_version` (1), `port`
and `auto_switch_same_ssid` (default false). A missing or malformed file means
defaults. The first launch tries up to eight random ports in 20000–29999, then asks
the OS. Later launches reuse the saved port; if it cannot bind, the Host picks
another one and saves it after Ready. A nonzero `--port` overrides the saved port
for that launch, and a bind failure is reported to the caller. A standalone Host
also accepts a nonzero `BILIKARA_PORT` when there is no CLI port; a shell-managed
Host ignores it.

Small device preferences like this one live in separate files beside the
checkpoint, never inside it, and are not written before startup is Ready. A copy
of the native data directory carries them; legacy conversion neither converts nor
checks them. The casting files (`cast-devices.json`, `cast-profiles.json`,
`cast-session-ends.json`, `cast-download-pacing.json`) are described in the
[casting guide](cast-media-output.md).

### Addresses

Addresses come from the OS interface and routing tables: IP Helper on Windows,
`getifaddrs` with sysfs and `/proc/net/route` on Linux and Android, `PF_ROUTE` on
macOS and iOS. Physical links come first, ordered by default gateway and route
metric, so the QR code follows the LAN or phone-hotspot adapter even when a VPN
owns the Internet route. A Mobile Hotspot of this PC or a Personal Hotspot of this
iPhone comes after the upstream link. Virtual, VPN, VM, container and Bluetooth
adapters are one last resort when no physical link exists. Loopback and cellular
addresses are never offered. The Source Host uses the same Rust policy.

The Host rechecks interfaces on a platform notification or after five seconds,
without Internet probes; notifications within 200 ms share one refresh. Changed
addresses and their QR image are published together. A changed address set, ranked
LAN links, default network type or BSSID hash advances the Host-only
`network.generation`, and a manual refresh always does. Without a LAN address,
entry links and copy actions are disabled until one returns. Requests are accepted
only for loopback and the advertised addresses (including public campus,
link-local and CGNAT IPv4); other hosts and cross-origin requests are rejected.

### Snapshot fields and routes

Host snapshots and SSE carry `network.generation`, `lan_available`, `last_reason`,
`port`, `settings.auto_switch_same_ssid`, `switch_capability`, `same_ssid` and
`switch`. Port status is `new`, `persisted`, `fallback` or `explicit`; only
`fallback` fills `port.previous`. Reasons are `startup`, `poll`, `manual`,
`android_callback`, `windows_notify`, `switch` and `resume` (back from the
background). Only Android and Windows have a Wi-Fi adapter, and only the one of Windows can
switch; every other platform reports `unsupported` as `switch_capability` and a null
`switch`. Rust cast code subscribes through `HostContext::subscribe_network()`.

| Host-only route | Result |
| --- | --- |
| `POST /api/network/refresh` (empty body or `{}`) | `data.network` and `data.remote_access` of one publication. 409 `network_refresh_busy` while another runs, 503 `network_unavailable` without monitoring. |
| `POST /api/network/settings` | Takes the boolean `auto_switch_same_ssid`, returns `data.settings`. 409 `network_switch_unsupported` when enabling it on an unsupported platform. |
| `POST /api/network/same-ssid/detect` (`{}`) | Returns `data.accepted`; read the result from `network.same_ssid`, which is null until a scan ran. 409 `network_detect_busy`, 501 `network_switch_unsupported`. Missing permission and disabled location appear in the scan status. An automatic scan after an empty discovery uses the same adapter. |

Authenticated Remotes receive 403 on these routes.

Diagnostics contain interface types, private IPv4 subnets at /24 granularity and
optional Wi-Fi band, RSSI bucket and same-SSID AP count. A BSSID is hashed with a
per-session salt. Unavailable facts are null.

## Build and development

Use Node.js 24 and the repository Rust toolchain. From the repository root:

```sh
npm ci
npm run dev
```

The Tauri development hook and `npm run prepare:desktop` run the independent Rust
build tool, and the hook waits for it to finish before starting the shell:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- prepare-desktop
```

It builds `bilikara-desktop-host` (feature `native-host`) and `bilikara-updater`
and stages them with the resources in `_internal/` beside the shell output. The
tool runs no Python and does not link the application Runtime or need libav to
compile. It consumes prepared libav inputs and neither builds nor downloads them.
Run `npm run prepare:desktop` before a direct
`cargo run --manifest-path src-tauri/Cargo.toml --locked`; there is no resource
search through the checkout. A development layout may report external tools or
libav as unavailable until they are configured.

- `--target TRIPLE` (also `npm run prepare:desktop -- --target TRIPLE`) selects
  the backend/shell output and takes precedence over `CARGO_BUILD_TARGET`. The
  outer Cargo `--target host-tuple` builds the tool for the current machine, so a
  target override cannot cross-compile the tool itself. Foreign libav targets are
  rejected.
- Cargo metadata resolves output directories, including `CARGO_TARGET_DIR`.
- `TAURI_ENV_DEBUG=false` or `0` selects release-profile preparation and then
  requires the complete libav prefix and the macOS portability checks.
- The Android/iOS development hook returns without staging desktop code.

BBDown is not staged, required or bundled; only a text under its name remains for the
updater of v0.8 (see [Desktop updates](#desktop-updates)). The native Host never
discovers or runs it: a saved `bbdown` download source stays visible as unavailable
until the user selects Rust Native or DownKyi, and selecting it returns 501
`bbdown_unavailable`. Its former code remains as commented `DEPRECATED (v0.9)`
references, and only the Source Host keeps a frozen BBDown path. `xtask prepare-bbdown`
still exists, but no build or CI job calls it.

### Release build

Prepare a matching libav prefix with the `media-libav` recipes, set
`BILIKARA_LIBAV_PREFIX` to its absolute path, then run:

```sh
npm run build
```

This invokes `xtask build-desktop`: release Host and updater, resource and libav
staging, compliance materials, Tauri shell, final assembly. macOS signs nested code
and the backend, embeds it with `ditto` and seals the outer app last. Release
commands always use the release profile and complete inputs. `--target TRIPLE`
supports an explicit matching runner target; foreign libav architectures fail.
`build_windows.bat` and `build_macos.command` run `npm ci` and `npm run build` and
need the same prepared inputs, toolchain and native compiler environment.

CI splits the same steps around its shell build:

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- build-backend
# npm/Tauri shell build and platform checks
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- assemble-desktop
```

Assembly uses the existing release shell output without recompiling it;
`--shell PATH` supplies it explicitly. Output defaults to `dist/`; `--dist-dir PATH`
is limited to `dist/` or a subdirectory of the ignored `.tmp/`. Cleanup replaces
only the named generated product and refuses links, overlap with inputs and
directories that contain user data.

The libav libraries, their signature check, the verified C-only cache
(`xtask libav-cache key|snapshot|restore`), the companion (`xtask libav-companion`)
and the prepared manifests (`xtask libav-finish`, `libav-collect`) are described in
the [rebuild guide](../media-libav/REBUILD.md) and the
[libav README](../media-libav/README.md). Cache keys cover the C recipe, target,
compiler/SDK and flags, not Runtime, companion or UI edits. The compliance source
kit contains the locked `xtask` sources, so the libraries and the companion can be
rebuilt without the application Runtime. `scripts/libav_manifest.py` keeps the
Python manifest interface for the Source adapter (`bilikara.ffmpeg_vendor`).

Only Android and iOS builds generate the QuickJS bindings and need libclang
(`LIBCLANG_PATH` when it is not discoverable).

### Test entries

[CI and Bundle](ci.md) defines which gates run where. The npm entries select the
current Cargo artifacts, use isolated data and local fixtures, and fail when a
declared input is missing. Browser gates need the pinned Playwright browsers
(`npm exec -- playwright install chromium webkit`); reinstall them after a
Playwright update. Some generate their media with a test-only `ffmpeg`.

| Entry | Scope |
| --- | --- |
| `test:desktop-build` | Construction with a PATH without Python: inventories, modes, links, compliance, missing inputs, preserved output. |
| `test:libav-wrapper`, `test:libav-prerequisites` | The library recipes from external source directories; real companion, sanitizer and cache checks. The second needs `BILIKARA_TEST_LIBAV_COMPANION`. |
| `test:media -- …`, `test:media-fixtures` | Media-operation comparison with a same-build test FFmpeg prefix (`BILIKARA_TEST_MEDIA_PREFIX` for the fixtures); see [COMPARISON](../media-libav/COMPARISON.md). |
| `test:native-host`, `test:native-http`, `test:native-catalog`, `test:catalog-maintenance` | Business rules, HTTP and catalog adapters on the actual Host, including that `BB_DOWN_PATH` is ignored. |
| `test:native-import` | First start, legacy conversion, native copies, locking and interruption. |
| `test:native-images`, `test:native-qr`, `test:native-login` | Image exports with fonts, exact QR payloads, login import and storage over local TLS. |
| `test:native-login-window` | A real ephemeral login WebView. Linux with `Xvfb`, `openbox`, `scrot`, `xdotool`. |
| `test:native-transport` | Host HTTP and Chromium WebRTC: queues, acknowledgments, races, reconnects. `node tests/run_native_transport.mjs --output DIR` keeps the evidence. It says nothing about public STUN/TURN/NAT. |
| `test:native-media` | Actual Host and companion with WebKit and Chromium: playback clocks, controls, exports, restart, cache policy. Needs `BILIKARA_TEST_LIBAV_COMPANION`. |
| `test:native-shared -- DIR --shared-ui` | The whole shared UI in a codec-capable browser with real audio. Firefox by default, `BILIKARA_TEST_BROWSER` selects another; `BILIKARA_TEST_ACTIVE_PITCH=1` requires finished Signalsmith processing. An audio failure is a failed check, not a reason to stub the DSP. |
| `test:native-ratings`, `test:native-users`, `test:host-experience`, `test:frontend`, `test:app-updates` | Rendered ratings, session-user editing, shared Host/Remote interactions, frontend contracts, update preferences across restarts and ports. |
| `test:playback-restart`, `test:playback-sheet` | Restart and sheet gestures with real touch input. `BILIKARA_TEST_NATIVE_ALPHA_BINARY` reuses a built Host, `BILIKARA_RESTART_SCREENSHOTS` sets the screenshot directory. |
| `test:native-launcher` | The assembled Linux shell under Xvfb: storage, import, close, Host reaping. Needs `BILIKARA_TEST_TAURI_EXE`; `BILIKARA_REQUIRE_NATIVE_LAUNCHER=1` makes a missing candidate an error. |
| `test:native-smoke` | Process, pipe and deadline fixtures and the Tauri configuration. CI runs `tests/macos_tauri_smoke.test.mjs` against the extracted macOS shell. |
| `test:remote-load` | The SSE load tool: `node tools/load_test_remote_sse.mjs BASE_URL --clients 20 --duration 15`. It sends no credentials. |
| `test:playlist-stress` | Queue invariants; see [queue ordering](#queue-ordering-rules). |

These checks do not establish native windowing, signing, real providers or
accounts, or behavior on physical phones, displays and audio devices.

### Verify a package

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- verify-native-desktop PATH_TO_NATIVE_HOST
BILIKARA_TEST_NATIVE_PACKAGE=/absolute/extracted/PATH_TO_NATIVE_HOST cargo test --manifest-path xtask/Cargo.toml --locked --target host-tuple native_package::installed:: -- --ignored --nocapture
```

The verifier never builds or repairs its input. It copies the installation with
links and modes, without portable user data, to temporary storage and runs the
actual Host with private data, an empty PATH and offline proxies. It checks layout,
window authentication, resources, HTTP/SSE, shutdown with listener closure and
reopening. `BILIKARA_EXPECT_RELEASE_VERSION` requires an exact release label. The
installed tests add legacy import, checkpoint/cache recovery and refusal of invalid
input; they are `ignored` by default, and an omitted test is not a pass.

## Package layout

The Windows archive holds the `bilikara/` directory. Its top level contains
`bilikara-desktop.exe`, `导入旧数据.cmd`, `_internal/` and `license/`. `_internal/`
holds `bilikara-desktop-host.exe`, `bilikara-updater.exe`, `static/`, `vendor/`,
`cast-samples/`, `APP_VERSION` and `native-desktop.json`. `license/` holds licenses,
notices and rebuild sources; this guide is not shipped.

macOS installs `bilikara-desktop.app`. Its
`Contents/Frameworks/bilikara-backend.app` contains the Host and updater under
`Contents/MacOS/`, static files, version and `license/` under
`Contents/Resources/`, and native libraries under `Contents/Frameworks/` with
relative links from the resources. The archive wrapper adds `导入旧数据.command`,
`README-macOS.txt` and a relative `license/` link. See
[macOS acceptance](macos_testing.md).

The Linux layout follows the Windows shape without `.exe`, with `导入旧数据.sh`. It
carries the GStreamer engine; its system requirements are in
[the media backend guide](media-backend.md). Linux is not one of the release
targets and has no installer or in-app update.

`vendor/` is the only third-party directory: Signalsmith, libav and its dependency
inventory, and on Windows and macOS the [text for the updater of v0.8](#desktop-updates).
macOS keeps signed code in `Frameworks/` and exposes it through relative
links in that `vendor/`. The Host serves only Signalsmith's frontend files from
`/vendor/`; native tools and libraries are not HTTP assets. Windows uses the system
API sets and UCRT and ships its private DLL closure in `vendor/`. macOS carries the
pinned aria2c download manifest instead of the tool. Packages contain no Python,
FFI libraries, FFmpeg/ffprobe programs or BBDown. The Host finds libav in the
installed resources before any worker starts, and a broken package fails
explicitly.

Windows creates a writable `runtime/` beside `_internal/` on first use: native
records, cache and managed tools in `runtime/data/`, the shell log in
`runtime/logs/`, WebView storage in `runtime/webview/`, and the shell preferences
(`main-window-geometry-v1.json`, `update-preferences-v1.json`,
`media-engine-v1.json`, `playback-restart-hint-v1.json`) directly in `runtime/`.
It is never part of an archive.

On macOS the shell log is
`~/Library/Application Support/bilikara/logs/desktop-startup.log` and the preferences
are in the application's configuration directory. With `BILIKARA_NATIVE_DATA_DIR` the
shell opens no log file unless `BILIKARA_DESKTOP_STARTUP_LOG` names one. The Linux
layout also writes none by default.

## Windows and displays

- **Main window:** at least 700 × 600 logical pixels. Shorter saved heights are
  raised to the minimum; other preferences stay. On a smaller monitor the height
  floor yields to the work area after frame and DPI conversion.
- **Windows display changes** recheck the live placement. An unreachable window
  returns to an available work area, a reachable one stays, and the minimized or
  maximized state is kept. Fullscreen defers this until exit.
- **macOS title bar:** native and transparent, with its title hidden. AppKit owns
  the traffic lights and title bar dragging, including from an inactive window. Do
  not add a second strip inside the WebView. Spare toolbar content also drags;
  buttons, links, menus and help keep their own input. Windows has its own caption
  row and double-click owner.
- **Theme:** surfaces declare `color-scheme` explicitly (light, or dark for the
  dark and blue themes), so native controls and popups follow the app and not the
  system.

On macOS, audience placement resolves the selected display UUID to its current
`NSScreen` and covers it with an owned borderless window above the menu bar and
Dock, without a native fullscreen Space. The window stays visible when the Host
takes focus and stays on its display across Spaces; no application-wide
presentation option changes. Apply the frame on the AppKit main thread in points,
order the window without taking key focus, then check its actual `screen`. Do not
convert through the previous backing scale or enter native fullscreen afterwards:
AppKit may then choose the active display again. A missing or changed display enters
the activation recovery path. With a native engine the one decoder keeps running and
its picture moves beneath the audience stage; closing the audience returns it to the
Host window first. Check placement on real mixed Retina/external setups, including
displays left of or above the primary one.

The audience page keeps its video inside one `minmax(0, 1fr)` grid track with
`object-fit: contain`, so portrait media cannot enlarge the stage, and a resize never
replaces media. The shell log records `presentation_video_geometry` on mount,
metadata and size changes: generation, sequence, intrinsic and rendered sizes, pixel
ratio and native window sizes, without URLs, titles or credentials. Playback-clock
updates do not log. `node tests/browser/presentation_video_geometry.cjs` checks this
offline.

The restart capsule and the playback sheet are described in
[shared Host UI](shared-host-ui.md); audience feedback cards in
[AGENTS.md §5.10](../AGENTS.md#510-playback-and-selection). The first-use hint for
Restart is a device-local preference without song, user or room data: the shell
keeps `playback-restart-hint-v1.json`, Android a private SharedPreferences flag, and
a Remote a flag in site storage. The two shell commands accept only the main Host
page. If the preference cannot be read, the hint is not shown.

## Build identity and update channels

The displayed version and the updater use the bundled `APP_VERSION`, not the numeric
version of Cargo, npm or Tauri. A clean checkout of a release or preview tag keeps
its label, such as `v0.9.0` or `v0.9.0-preview.1`. Branch builds use
`<branch>-g<12-character commit>`, for example `work/v0.9.0-gabcdef123456`, also when
the branch points at a release tag. Changed, staged or untracked non-ignored files
append `-dirty`, on a tag too. A detached untagged checkout uses `dev-g<commit>`, and
missing Git provenance `dev-gunknown`. Labels have at most 80 ASCII characters;
unsupported characters become `-`, and long branch names are cut before the suffix.
[CI and Bundle](ci.md#build-source-commit) describes `BILIKARA_SOURCE_COMMIT`.

`BILIKARA_VERSION` is a trusted build/launcher override. Setting it to a release
label deliberately changes how the updater classifies the build; leave it unset
otherwise.

Only `v?MAJOR.MINOR.PATCH` and `v?MAJOR.MINOR.PATCH-preview.N` count as release
versions. Every other label is a development version: it offers the latest stable
release, or a preview when that channel is enabled, even if that release is
numerically older. The `development` flag in `native-desktop.json` describes the
debug/incomplete resource layout and is independent of this: a complete
release-profile branch build has `development: false`.

The two update choices (automatic check, preview versions) are kept in
`update-preferences-v1.json` beside the window preferences, independent of the Host
port. A damaged file is reported and not overwritten, and pauses the automatic check
for that launch.

## Data and import

Default writable data roots:

| Platform | Native root |
| --- | --- |
| Windows | `runtime\data` beside `bilikara-desktop.exe` |
| macOS | `~/Library/Application Support/bilikara/data` |
| Linux | `$XDG_DATA_HOME/bilikara/data`, or `~/.local/share/bilikara/data` |

The media cache is `cache/` inside this root. An earlier `native/` root beside
`data/` is reopened while `data/` has no native checkpoint; data is never merged or
discarded silently. With the application closed, `native/` can be renamed to `data/`
if that does not exist. An old `media/` cache is renamed to `cache/` at startup.

The versioned `host-state.json` identifies native data and is validated before
startup. Old `.bilikara-desktop-rust-preview` markers are accepted only for
compatibility. `desktop-import.pending` marks an explicit import into a new root; an
interrupted one is refused. A nonempty directory without a checkpoint or valid old
marker, or with a malformed checkpoint, is refused and never treated as an empty
library. Checkpoint errors name missing fields or the JSON error class, line and
column, never saved values. Shell logs and WebView directories do not count as
initialized data.

Keep a Windows installation in a writable directory and move its whole `runtime`
with it; a read-only installation fails instead of falling back to AppData. Windows
and WebView2 may still keep their own system-level files.

`BILIKARA_NATIVE_DATA_DIR` is an absolute data override for isolated development.
`BILIKARA_DESKTOP_RUST_PREVIEW_DIR` and a trusted `BILIKARA_HOME` are accepted as
aliases, and the backend's `--data-dir` takes precedence. They select data, never a
different backend. With an override, Windows keeps WebView storage in an adjacent
`<native-directory>.desktop`, so it cannot pollute a new import destination.

Windows first load the script-free `desktop-startup.html` and navigate to the
authenticated Host after its ready event. Export fonts are prewarmed, and an
unselected aria2c is probed without installing anything, in background workers that
shutdown joins; a saved DownKyi selection prepares its tool before cache scheduling
starts.

### First-start detection and the import tool

Release assembly adds `导入旧数据.cmd`, `.command` or `.sh` beside the launcher. It
starts the shell with `--import-legacy`, which uses native dialogs only: no WebView,
Host, updater, tool download or media initialization. Keep the macOS command beside
the app; it does not change the signed app.

Before the first Host initialization the shell checks known locations: the
installation's `runtime`, `%LOCALAPPDATA%\bilikara` and `%APPDATA%\bilikara` on
Windows, Application Support and known legacy apps in `/Applications` or
`~/Applications` on macOS, and the XDG/application-home root on Linux. It looks for
fixed record names, never searches recursively and never enumerates the cache. No
candidate means no dialog; an existing native checkpoint or an explicit data override
skips the detection. AppData never replaces the portable default.

Detection reads and validates the records without creating locks or backups. Rejected
candidates stay untouched and are shown with path and reason. Several candidates need
a choice. The dialog always offers 「选择其他路径」 and accepts an old application home,
`runtime`, its `data` or a legacy macOS app. Native-format sources (v0.8.0-preview.2
and later) are copied and validated, not converted.

「暂不导入」, a cancelled folder picker or a failed conversion prepares fresh native
data, startup continues, and the offer is not repeated. A failed, confirmed external
source moves to `legacy-backup/<id>/data` in the new application home; an in-place
source uses the import transaction's backup. A move across volumes verifies the copy
first and keeps another recovery copy beside the old source. If the source cannot be
moved safely, it stays, and the warning says so. An unconfirmed source is never
moved. Failure messages contain the GitHub issues address. None of this bypasses a
malformed native checkpoint.

On Windows a successful import also takes a valid
`%APPDATA%\com.bilikara.app\main-window-geometry-v1.json` over to `runtime\`, unless
the new installation already has window preferences. The original stays.

The packaged Host has offline one-shot entries; the shell bounds each with a 1 MiB
output limit and a 120-second deadline:

| Option | Use |
| --- | --- |
| `--inspect-legacy-import` | Report paths and status without writing. |
| `--inspect-first-start` | The same, but skip discovery for native, unknown or interrupted destinations. |
| `--import-only` | Import the `--import-from` source into `--data-dir`, or the normal root. |
| `--start-without-import` | Keep in-place legacy data as a backup and initialize empty records. With `--import-from`, also isolate that failed source; a backup problem is reported without discarding the fresh checkpoint. |
| `--remove-source`, `--replace-native` | Only with `--import-only`; see below. |

Conversion stages and validates a complete checkpoint before it switches the
directory:

- An in-place conversion moves the old `data` to
  `.bilikara-import-<id>/legacy/data`. An external source stays unless
  `--remove-source` is given. The GUI passes it after the user confirmed the source:
  once the import validates, only the data directory moves to
  `.bilikara-imported-<id>/data` beside its old place, never the installation or
  AppData root. A cleanup failure is reported and keeps the imported data and the
  remaining source.
- Existing native data and unknown nonempty data are protected. After first launch the
  tool can import only with a second confirmation (`--replace-native`): it validates
  and locks the current data, backs up the complete directory and replaces it. Two
  libraries are never merged. The automatic first-start flow never asks for this. A
  running Host or a malformed checkpoint blocks replacement.
- A native source is locked and copied with checkpoint, record pieces, cache, device
  identities and permissions; links and special files are rejected. A legacy source is
  checked again for changes before the switch. Only legacy conversion renews device
  authorization and caches media again.
- A sibling `.<data-name>.bilikara-import.json` guard and lock serialize imports and
  block normal startup during an unfinished switch. Reopening the tool recovers a
  validated result or rolls back an unambiguous backup; conflicting records keep all
  files and fail. Backups and unfinished staging are kept, not deleted. This covers
  interrupted processes, not power loss.

### Explicit import into a separate root

Choose a new, nonexisting destination with an existing parent that does not overlap
the source. From the backend's directory (`_internal/` on Windows, the embedded
backend app on macOS):

```sh
./bilikara-desktop-host --data-dir /absolute/new-native-root \
  --import-from /absolute/legacy-app-home
```

The source is only read. Supported records and settings are kept, media is cached
again, and the Host then starts with the usual session choice. Later launches reopen
the native records without importing again. Import causes no login, catalog upload or
refresh. For a shell launch set `BILIKARA_NATIVE_DATA_DIR` and
`BILIKARA_DESKTOP_RUST_IMPORT_FROM` to the two paths. The import tool is easier for
ordinary use.

An existing native data directory can also be copied to another installation's
`runtime/data` while both applications are closed. Never merge two of them.

The bootstrap capability is delivered only over the private pipe to the supervising
shell. Direct backend execution prints it for a trusted caller and opens no browser.

### Desktop updates

Packaged Windows and macOS applications can check, download and restart into an
update. Linux and development launches only check and link to the release page. Being
offered a version does not mean its package fits: the archive needs a published
SHA-256 and at most 1 GiB, and the matching native layout, version and architecture,
all required resources and libav. macOS also verifies the code signature. Old
Python/PyInstaller packages and archives containing `runtime/` data are refused.
The updater of v0.8 refuses a package without a file under BBDown's name in `vendor/`,
although it never reads or runs it. The Windows and macOS packages therefore hold a
short text under that name (`V08_UPDATE_MARK` in `xtask/src/files.rs`). Keep it as long
as people update from v0.8 inside the app; later versions do not ask for it.

Download and preparation can be cancelled until the main window commits the
replacement through its private shell capability. The audience window, a Remote or an
ordinary cookie cannot start or commit an installation. Release links open in the
system browser.

The external `bilikara-updater` replaces the installation:

1. The Host copies the installed updater into the update workspace, writes `plan.json`
   and starts it detached. On Windows it inherits no handles and leaves the Host's
   kill-on-close job; if that is denied, the update fails instead of starting a helper
   that would die with the Host. On macOS it starts a new session. An installation
   without an updater offers manual updates only.
2. The updater validates the plan, opens its log and pins the Host and shell processes.
   The Host waits at most 10 seconds for this readiness; an error, early exit or
   timeout keeps the application running and is retryable. Without the Host's
   acknowledgment the updater cannot replace files. The shell's activation request
   allows 30 seconds in total.
3. It waits up to 120 seconds for both processes to exit and never terminates one. If
   one does not exit, nothing changes and nothing is reopened.
4. It stages the package and the preserved Windows `runtime/` in a sibling
   `<installation>.incoming-update-*`, moves the old installation to
   `<installation>.previous-update-*`, moves the new one into place and opens it. A file
   still in use is retried for about 30 seconds.
5. A failure before commit restores and reopens the old installation. If restoring also
   fails, both copies stay with their paths in the log.

The log is kept as `update-logs/<operation>.log` under the data root, with
`update-logs/last-result.txt` (`installed`, `failed` or `owners_running`). `installed`
means that files were replaced, not that the new application became ready. The next
Host reports the result once, including a failed automatic restart, and cleans the
finished workspace; recovery workspaces stay. The relaunched application does not
inherit the old shell's private variables. After checking the new installation, the
user may delete the previous one.

Data stays separate from program files. Inside a Windows installation only
`runtime/data` (or an old `runtime/native`) supports automatic updates; another data
root inside the installation needs a manual replacement. In a manual replacement keep
custom data overrides and an adjacent `<native-directory>.desktop` unchanged, never
delete `runtime/`, and keep `.previous-update-*` or `.incoming-update-*` directories of
an interrupted update until the recovered session has been checked. The updater
handles symlinks in macOS bundles and still recognizes the earlier flat and `backend/`
Windows layouts.

GitHub and the Cloudflare mirror both send the first megabyte of the package at the
same time; the quicker one is used and the other stays in reserve. A configured update
proxy keeps its own order and is not sampled. A slow network may take its time: a
source has two hours in all. A connection ends after 30 seconds without data. A piece
whose connection ended or broke, or that got status 429 or 5xx, is asked for again from
where it stopped, up to six times in a row without progress, so a source that falls
silent ends after about four and a half minutes. After a minute a source that would
need over ten more minutes makes way for the other, unless that one did not answer its
sample; if the other then fails, the slow one is asked again and may take its time. The
size and SHA-256 belong to each attempt: other bytes are deleted and the next source has
its turn, and only a verified package reaches the installer. Cancel ends every wait.

Android samples, compares and verifies in the same way, with an hour for all sources
together. It cannot resume: after a broken connection the next source starts from the
beginning. When both are slow, the one with the better rate after a minute gets the rest
of the hour. It has no Cancel for a running download. The page waits 65 minutes for the
App and the Host 70 for the page, so the App's own limit is always the first to end a
download. A page that was loaded during the download asks the App how it ends.

Linux fault-injection tests do not verify Windows Job behavior or macOS signing and
relaunch.

## Shared Catalog pagination

The Rust reader requests `format=paged` for search, category songs and the songs of a
selected name/artist group. Lists of names and artists stay on the unpaged protocol,
because their clients do not use server-side windows and counts yet. The response
contract and older Workers are described in
[the catalog guide](shared-catalog.md#search-pagination).

## Song ratings and request contributions

Session users selected on the Host and identity-bound Remote users can rate a current
or played song. HTTP and Internet Remote commands use the same bounded ledger. A
`queued: true` response means that the Host holds the score until the song is
eligible; only acceptance by the Catalog completes delivery. While an entry is
`waiting`, the same user may replace the score under the AppState lock. Once sending
starts, replacement is rejected; a failure releases the entry for an explicit retry.
The `song_ratings` snapshot carries `score` and `status`, so both clients can reopen
the saved value. The entry stays openable; eligibility only disables saving, and
unrelated snapshots keep unsaved edits. Duplicate protection is session-local, not
exactly-once delivery across crashes or ambiguous network failures.

Each committed explicit request of a Bilibili song may enqueue its seven public
metadata fields through the bounded Catalog append worker. Failed, duplicate or stale
requests do not. A full queue or failed delivery does not undo the request. Login,
startup and library import never publish in bulk.

## Administrator operations

Review, blacklist restore, tag reset, video/UP deletion and maintenance run through
the shared Rust Catalog service. The `catalog_write` and `maintenance` capabilities
describe available operations, not authorization: requests need the local Host
identity and the administrator secret. LAN and Internet Remotes cannot call them, even
with the secret.

`tagger-yomi` starts the Worker job. `monthly-d1-refresh` is a supervised Rust task: it
exports the Catalog once, combines configured and exported UP IDs, probes first pages,
skips UPs above 8000 submissions and uploads only missing karaoke entries in batches of
at most 500. It waits between requests, retries a failed page at most three times and
rejects a second local start. Shutdown stops it after the calls in flight. It never starts by
itself. Outcomes go to `logs/monthly-d1-refresh.log`, without credentials or upstream
bodies.

The separate command `npm run catalog:refresh -- [options]` runs the locked
`bilikara-catalog-refresh` with selectable UID sources, probe mode, batch size, retry
limits (zero is unlimited) and `--dry-run`; `--help` lists them. Put
`BILIKARA_ADMIN_SECRET` in the environment; it is never an argument.

## Cache, sources and login

Each song's cache task writes `logs/<source>/<item_id>.log` under the data directory
(source `native` or `downkyi`), with local timestamps and the song title first. Song
logs stay for the whole Host run, also after the song left the queue, and are removed
at shutdown. Snapshots carry total bytes and per-track progress; an unknown total stays
zero until every track size is known. These fields reset with a new attempt, a terminal
event or a data reopen, and clients never derive them from log text.

**Retry.** A manual retry keeps the observed item incarnation and the caller's `force`
flag on every transport. Ready items need `force`. Only items inside the automatic cache
window are eligible, and this is checked again under the worker/AppState locks. Normal
retries go to the front of the normal queue; only a forced retry of the current song
while another song occupies the primary worker uses the urgent lane. A forced repair
retires the old playback program at once, and a failed repair does not bring it back. An
automatic replacement after a changed preference keeps the readable files until a
validated replacement is published.

**Extra audio of a part.** `POST /api/cache/audio` takes the current item ID, its exact
incarnation and an available page number. It is not a new request and does not change the
requester. One reserved worker runs beside the primary and urgent workers. Repeated
requests for the active page share an attempt; another page, or a request during a full
refresh of the same item, reports busy. The worker reuses the verified files, downloads
only the missing audio and publishes a complete new group; committed groups are not
modified, and variant IDs and labels stay. The playing program does not change until the
user selects the audio. Unselected results last for the live session only.

**Downloaders.** Rust Native may download as a guest, within the upstream limits. DownKyi
needs a login and has ten attempts for transient media validation failures;
authentication and capability errors are final. `yt-dlp` and `ytdlp` are unavailable in
the native Host: status reports them disabled, and selecting them returns 501
`cache_source_unavailable`.

**Source refresh.** A successful manual refresh starts a 60-second cooldown; a failed or
partial one does not, and the next refresh tries the failed UIDs first and still covers
every configured UID and favorite folder. Preview and import do not use the cooldown.
Refresh and import append only new entries, also after a legacy schema rebuild.
Anonymous users can preview and import public favorites. A damaged source configuration
is backed up without overwriting earlier backups, valid entries are kept, and a toast
reports the recovery; an unknown future version fails without touching the file. A newly
verified account starts its first library refresh even during another account's cooldown.

**Upstream limits.** Bilibili JSON reads share four concurrent requests with 250 ms
between starts, and identical requests with the same credentials share a result. Waiting
refresh pages notice cancellation within 50 ms. Submission pages are 5 seconds apart,
favorite pages 3. Startup completion of UP metadata makes at most 32 attempts, retries a
failure after 24 hours at the earliest and stores only hashed URLs with their times. Shared
entries are deleted only after an upstream `-404`, at most eight distinct videos per
minute.

**Login.** Credentials are stored in `BBDown.data`, a legacy file name; no BBDown process
receives them. `bilikara_native` is the local Host/Remote identity cookie, never a Bilibili
credential. `BILIKARA_BILIBILI_COOKIE` is a launch override. It and a manually entered
cookie are verified with Bilibili before use, and an invalid override leaves the saved
login intact. Logout clears the login. Logout or a successful QR login stores only the
digest of the dismissed environment value, so that value does not come back after a
restart; a different value is a new override.

**Open sign-in** opens Bilibili's website in a separate, ephemeral native window. The shell
reads only the required cookies, and the Host verifies them before saving. Closing the
window cancels the attempt. The website gets no application IPC; app launches, downloads
and unrelated top-level navigation are blocked, and the window never uses the shared
WebView store or an external browser's profile. QR login remains available. CAPTCHA
support depends on Bilibili and the platform WebView.

**Playback duration.** A zero or missing duration is a transient observation. Commands keep
working; history and rating thresholds wait for a positive duration, and an earlier value
is never substituted.

**Closing.** Closing the main window or Quit asks before it interrupts an active export,
including a Remote's transfer (「强制退出」 / 「继续导出」). On Windows the Host owns a
kill-on-close Job and watches the shell process; download children inherit the job, and a
five-second watchdog ends the Host if shutdown hangs after the shell died. On Linux,
supervised aria2c processes get a parent-death signal. macOS has no equivalent for
these tools after a Host crash. The detached updater may outlive the Host in every case.

**Diagnostics.** The Host-only diagnostic ZIP and Markdown use one sanitized renderer with
bounded connectivity probes. They include selected configuration files (up to 1 MiB each,
symlinks skipped), tool availability, cache state and log tails (64 KiB each), among them the
shell startup log. OS login names and singer names are redacted; login checkpoints and
credentials are never included.

New data roots start with 1080P high frame rate and Hi-Res preferred. Saved or imported
preferences stay unchanged.

## Checkpoint format and random-pool preferences

`host-state.json` is a manifest that is replaced atomically, at most 32 MiB. History, played
records, session archives, backup records and per-user random-pool preferences live in
immutable, hash-checked pieces of at most 1 MiB in `host-records/`. Copy the whole data
directory, including `host-records/`, to back up or move data.

The schema is 3, or 4 as soon as [account sync](user-sync.md) records exist. Schemas 1 and 2
are converted on the first state write during startup. Before a conversion, and before the
first change from 3 to 4, the old manifest is saved once as
`host-state.v<version>.backup.json`; the pieces it refers to are kept. An older application
refuses a newer schema. To roll back, exit the application, copy the complete data directory to
a separate place, then restore the matching old manifest over `host-state.json`. This restores
the state at that upgrade, not later changes. A new installation has no old manifest.

Resetting runtime data keeps played archives and resets all users' random-pool preferences.

Random-pool weights and exclusions belong to AppState and persist per singer. A Host request may
name a singer of the current session with `requester_name`; a LAN Remote uses its registered
identity and an Internet Remote its session identity. Unregistered devices have temporary
preferences (at most 256), which registration adopts if the singer has none. Singer, device
digest and adopted preferences commit atomically. At most 256 device bindings are kept; an
evicted device can register again. New sources join the available list, and sources that are
temporarily missing keep their exclusions; only an explicit pool reset clears them. An old
`gatcha_pool_config.json` becomes the default once and is renamed to
`gatcha_pool_config.legacy.backup.json`.

## Requests and queue

### YouTube quick-request input

Host, local Remote and public Remote accept `watch?v=…`, `youtu.be/…`, `shorts/…`, `live/…`,
`embed/…` and `v/…` URLs, including mobile, music and privacy-enhanced hosts, links without a
scheme and pasted share text. Timestamps, tracking and playlist parameters are removed. The
text may contain one distinct video; several different ones prompt the user to keep one.
Playlist- or channel-only links and invalid IDs are rejected. `live/` accepts finished
recordings; a running live stream stays unsupported. Rust owns the normalization, and the public
Remote transport extracts the same identity; both parsers run
`tests/fixtures/youtube_inputs.json`.

Signature solving uses the pinned in-process QuickJS/EJS assets; no yt-dlp, Node or Python
helper is started. Limits for users are in the
[quick guide](quick-start.md#youtube-可以怎样点歌).

### Bilibili links and parts without separate audio

Short links are resolved for `b23.tv` and `bili2233.cn` only, and every redirect target must be a
Bilibili domain. Share text without a space before the URL keeps the selected `p`.

When manual binding is required, Rust checks up to four parts before the picker opens and starts
no further check after 1.8 seconds. Unknown results leave the part selectable; Host and Remote
show a conditional note and use the actual cache result for progress and failures.

Parts with separate audio keep the DASH selection. For a combined file the resolver prefers a
single MP4, then a single FLV, and the smaller file within a format; files split into consecutive
pieces are unsupported. The Rust Native downloader and the
[companion](../media-libav/COPY_REMUX.md) extract the requested AAC or AVC track before the normal
validation and publication. A missing companion or unusable track fails the group with the part
number. Offsets between parts are preserved.

### Queue ordering rules

The current program is separate from the waiting queue. Rust AppState owns the order and
serializes it with requests and playback transitions. Sorting moves existing item IDs with their
complete payloads; it never recreates or removes a request.

| Action | Waiting queue | Current program |
| --- | --- | --- |
| Request (`点歌`) | Insert a `cycle` item into the singer rotation; existing items keep their relative order. | Starts the item only when both current and waiting are empty. |
| Play Next (`顶歌`) | Move the selected ID to index 0 as `priority`; the latest one comes first. Everything else keeps its order. Repeating it on a first priority is an exact no-op. | Unchanged. |
| Drag | Move the selected ID to the requested final zero-based index (clamped), mark it `manual`; other IDs keep their order. Moving to its own index changes nothing, including its slot type. | Unchanged. |
| Re-sort (`重新排序`) | Clear every `priority` / `manual` marker, also with one waiting song, and rebuild the rotation. Each singer's songs keep their **current** relative order. | Unchanged. |
| Next (`切歌`) | Consume the committed waiting index 0 without reshuffling. Only a `cycle` item advances the rotation cursor. Stale or repeated playback generations are rejected. | Finishes the previous program. |
| Play now (`立即播放`) | Remove the selected waiting ID. | Finishes and replaces the previous program with it. |

Rotation follows the session seating, starting after the singer of the last ordinary (`cycle`)
selection and skipping singers without a waiting song. `stable_cycle_cursor.last_user_id` stores
that stable singer identity. Priority or manual playback and Play now neither consume nor reset it,
and there is no turn debt, quota or timeout. The cursor cannot be derived from current and waiting
songs: Next to a cycle head and Play now of the same head leave identical queues, but only the
first one consumes a turn.

Only `cycle` items of registered singers rotate. During a rebuild `priority`, `manual` and
unregistered-singer items keep their slots; explicit moves, insertions before them and playback
can still shift their position. A new ordinary request goes after all existing fixed slots, so a
song moved by hand near the end can delay a turn until Re-sort clears its marker.

Removing a singer keeps that singer's songs. Adding the name again creates a new identity that does
not take over the old songs. Renaming keeps identity, devices, queue ownership and cursor; request
and history labels stay as they were. Changing the seating rebuilds cycle slots without releasing
priority/manual markers. Removing the cursor's singer moves the anchor to the first remaining seat.

A checkpoint without a cursor is migrated once from an ordinary current singer, otherwise to the
first seat; saved songs are never reordered. An initialized cursor with a null singer is a
different state, so an explicit Play now cannot gain a turn after a restart. Backup restore keeps
exact order and markers. Restart and restore create fresh media incarnations, and
`last_playback_generation` makes reopened programs newer than the saved process, so its late EOS
cannot match the new program.

Example: with A singing and A1/A2/B1/B2 waiting, Play Next on A2 and then Re-sort yields
B1/A2/B2/A1.

**Concurrency and limits**

- Host, LAN and public Remote bind Play Next, drag, Re-sort, removal, Play now and Next to the
  displayed `queue_version`, which covers item incarnations, seats and slot types. Rust checks it
  under the mutation lock; cache progress, metadata and player settings do not change it. Clients
  send it when the Host advertises `queue_mutation_version >= 1`. Callers without it are still
  accepted, but cannot notice a changed queue. Next also validates the playback generation, and a
  queued Next keeps its original token until delivery.
- Natural EOS completes its exact playback generation and consumes the head committed at that
  moment, without a queue token, so a simultaneous request cannot strand a finished song.
- An ID that is no longer waiting is rejected with `queue_item_missing`.
- Current program plus waiting queue hold at most 10,000 items on every Host. A rejected request
  evicts nothing.
- Removing the current item promotes the waiting head atomically with one new generation. There is
  no empty moment in which a new request could overtake accepted songs.
- Duplicate checks cover active songs and songs started in this session, across all singers. A song
  that was skipped before it started can be requested again and may be missing from the history.
- Public Remote message limits and shortened lists are defined in
  [the protocol](internet-remote-v1-protocol.md#envelope); Host and LAN data stay complete.

Committed departures enter a private ring of 256 events, which survives a restart and is exported
with the diagnostics: item ID/incarnation, from/to, reason, operation, channel, queue token,
generation, started flag and time, never titles, URLs, names or credentials. Songs skipped before
they started use `skipped_unstarted` plus the operation. Failed or conflicting changes write
nothing. The ring is recent evidence, not a full history.

`cargo test --manifest-path rust-runtime/Cargo.toml --locked --test queue_ordering_r7` runs the
ordering cases, `node --test tests/queue_ordering_browser.test.mjs` the rendered ones. The larger
deterministic run is `npm run test:playlist-stress -- --stress`, adjustable with `--seeds`,
`--steps` and `--concurrent-sessions`.

## Legacy interfaces and exports

### Routes kept unavailable

These legacy routes return 501 `native_unavailable`:

| Legacy route | Use instead |
| --- | --- |
| `/api/playlist/move` | `/api/playlist/reorder` |
| `/api/backup/restore` | The session choice at startup |
| `/api/player/av-offset` | `/api/player/av-delay-action` with `type: set_persistent` |
| `/api/mode`, `/api/player/playback-selector` | None; local playback is the only mode |

Registered LAN Remotes may reorder, re-sort, remove, play now and play next, list recent sessions and
export the current or an archived session. Raw export data and clearing the queue are Host-only. The
Internet Remote has no file export.

### Compatibility environment and exports

| Input | Native behavior |
| --- | --- |
| `BILIKARA_HOST` | Bind to this local IPv4 address or IPv4 hostname. A LAN-only bind keeps a separate loopback listener for the shell. Default: all IPv4 interfaces. |
| `BILIKARA_PORT` / `--port` | See [port and preferences](#port-and-preferences). |
| `BILIKARA_MAX_CACHE_ITEMS` | First-run default, clamped to 1–5; 3 when unset. Saved preferences take precedence. |
| `BILIKARA_APP_RELEASE_API_FALLBACKS`, `BILIKARA_APP_RELEASES_API_FALLBACKS` | Additional metadata URLs for stable and preview releases, separated by comma, semicolon or newline; HTTP(S) only. |
| `BILIKARA_UPDATE_DOWNLOAD_PROXY`, `BILIKARA_UPDATE_DOWNLOAD_PROXY_FIRST` | Proxy template for update downloads and whether it is tried first. |
| `ARIA2C_PATH`, `BILIKARA_TOOL_ASSET_BASE_URL` | aria2c executable and tool download source. |
| `BILIKARA_DESKTOP_STARTUP_LOG` | Path of the shell startup log. |
| `BB_DOWN_PATH`, `YT_DLP_PATH` | Read by the Source Host only; the native Host ignores them. |

CSV keeps the raw display title and the header `播放时间`; images carry the title
`bilikara 歌单导出`. File names are `bilikara-{source}-{YYYYmmdd-HHMMSS}` with the real extension. One
image page is a PNG, several are a ZIP, and MIME type and save filters follow. Exports have no row
limit. One export runs at a time, and the desktop download path refuses responses above 512 MiB; very
large exports still depend on memory and disk.

## Current-song deferral

In the Host queue, drag the current song's circular playback badge into the waiting list; a line shows
the position. With A playing and B/C/D waiting, dropping A after C starts B at once and leaves C/A/D.
Dropping at either edge of B leaves A next after B. When A returns, it starts from the beginning. The
gesture skips the countdown between songs.

A click or tap on the badge explains it. Dragging starts after 6px, works with mouse and touch and
scrolls long queues at their edges. Release outside the list, Escape, lost capture, backgrounding or a
changed playback/queue identity cancels it. With an empty waiting list it is disabled, and it stays busy
until the command settles. Every Host has it; Remotes do not.

`POST /api/playlist/defer-current` is Host-only. One AppState mutation validates the item incarnation,
playback generation and captured waiting order, promotes B and inserts A. Progress-only revisions do not
invalidate the gesture; a stale command returns 409, and a failed save keeps the old state. Request,
selected tracks and cache identity survive without a second request or history count. Ordinary cache
eviction and the per-song pitch/volume/delay reset still apply. New playback generations revoke old
seeks and observations.

## LAN ear-monitor playback anchors

The [ear-monitor contract](ear-monitor.md) owns permission, clock sampling, calibration, tracks, errors
and diagnostics. This section defines the anchor that Host and LAN Remote snapshots carry while
`player_settings.ear_monitor_enabled` allows it. The public Internet projection excludes it, and the
Source Host does not implement it.

`player_status.anchor` contains the current `item_id`, `playback_generation`, `status_sequence`,
`host_mono_ms`, `media_time`, `audio_time`, `av_delay_ms`, `paused`, nullable `play_intent`,
`transition_hold`, `rate` (1), `key_shift` and `source` (`web`, `cast` or `native_output`).

- `host_mono_ms` comes from one monotonic origin per Host process, not from the wall clock. Clients
  sample it again after a Host restart. SSE `heartbeat` events carry the same clock beside
  `state_revision`; full `state` frames carry no extra time.
- `audio_time = max(0, media_time - av_delay_ms / 1000)`, as in the Host's split player.
- A changed effective AV delay alone does not refresh the anchor. A client shifts its target by the
  difference between the new delay and `anchor.av_delay_ms`.
- Replaying an accepted sequence neither refreshes the anchor nor conflicts. Snapshots never create
  timestamps. A changed item or generation hides the old anchor, and so does a changed output owner until
  it commits an observation.
- `key_shift` is informational: the guide vocal does not follow Host pitch changes. Remotes play only for
  `source: "web"`; the positions of the other sources are diagnostic.
- Timing metadata is stored apart from the status used for duplicate detection.
