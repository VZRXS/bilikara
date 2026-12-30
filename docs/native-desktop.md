# Native desktop Host

The desktop shell starts one supervised `bilikara-desktop-host` process. It owns the Rust AppState
and the native HTTP/SSE/media services. An installed product needs no Python, Cargo, checkout or
environment variable. The retained Python Host is a development path only; see [Source
compatibility](source-compatibility.md).

This guide covers the listener, building, packages, data, updates and the queue and cache rules of
the native Host. Other topics: [playback engines](media-backend.md),
[casting](cast-media-output.md), [ear monitoring](ear-monitor.md), [CI and Bundle](ci.md), [shared
Host UI](shared-host-ui.md), [automatic volume](automatic-volume.md), [local
sources](source-management.md), [shared catalog](shared-catalog.md), [account sync](user-sync.md).
For users: [quick start](quick-start.md), [upgrading](upgrading.md).

## Listener, Remote entry and network state

Blocking work (authorization, static files, media path checks, waiting for an AppState commit) runs
in the blocking pool, never on the two asynchronous workers: one slow disk must not stall unrelated
sockets and deadlines.

LAN links and QR codes are `http://<LAN address>:<port>/remote`, without an invitation parameter.
Opening the page sets a device cookie and shows name registration. The cookie grants neither Host
management nor `/media/` access; both need the private loopback Host session. Singer bindings are
stored as token digests in the private checkpoint and survive "continue previous session". A new
session, removing the singer or resetting runtime data revokes them. Requests are accepted only for
loopback and the advertised addresses; other hosts and cross-origin requests are rejected.

### Port and preferences

`host-network.json` beside `host-state.json` keeps the port, so that links and the origin-bound
browser storage survive a restart. If the port is taken, the Host picks another one and saves it
after Ready. A nonzero `--port` overrides it for one launch and reports a failed bind; a standalone
Host also accepts `BILIKARA_PORT`, a shell-managed one ignores it.

Small device preferences live in separate files beside the checkpoint, never inside it, and are not
written before startup is Ready. A copy of the native data directory carries them; legacy conversion
neither converts nor checks them. The casting files are described in the [casting
guide](cast-media-output.md).

### Addresses

Addresses come from the interface and routing tables of the OS. Physical links come first, by
default gateway and route metric, so that the QR code follows the LAN or hotspot adapter even when a
VPN owns the Internet route; a hotspot of this device comes after its upstream link. Virtual, VPN,
container and Bluetooth adapters are a last resort. Loopback and cellular addresses are never
offered. Without a LAN address the entry links are disabled until one returns.

The Host rechecks interfaces on a platform notification or after five seconds and never probes the
Internet for it. Addresses and their QR image are published together, and a real change advances the
Host-only `network.generation`. Same-SSID detection exists on Android and Windows, switching only on
Windows. The `/api/network/*` routes are Host-only.

Diagnostics may contain interface types, private subnets at /24 granularity, Wi-Fi band, signal
bucket and access point count. A BSSID is hashed with a per-session salt; unavailable facts are
null.

## Build and development

Use Node.js 24 and the repository Rust toolchain:

```sh
npm ci
npm run dev
```

The development hook runs `npm run prepare:desktop` (`xtask prepare-desktop`), which builds the Host
and the updater and stages them with the resources in `_internal/` beside the shell output. Run it
yourself before a direct `cargo run --manifest-path src-tauri/Cargo.toml --locked`: the shell does
not search the checkout for resources. A development layout may report tools or libav as
unavailable.

`--target TRIPLE` after the npm command selects the product and takes precedence over
`CARGO_BUILD_TARGET`; the outer `--target host-tuple` builds `xtask` itself for this machine.
Foreign libav targets are rejected. The desktop steps run no Python, do not link the Runtime, and
neither build nor download libav.

### Release build

Prepare a libav prefix with the [rebuild guide](../media-libav/REBUILD.md) and run

```sh
BILIKARA_LIBAV_PREFIX=/absolute/prefix npm run build
```

`xtask build-desktop` builds the release Host and updater, stages resources, libav and compliance
materials, builds the shell and assembles the package. macOS signs nested code and the backend,
embeds it with `ditto` and seals the outer app last. CI runs `xtask build-backend`, its own shell
build and `xtask assemble-desktop` instead. `build_windows.bat` and `build_macos.command` wrap
`npm ci` and `npm run build` and need the same prepared inputs.

The prefix must be complete: manifest, every listed library and the companion, the signed source
archive, license and build information for the same target. There is no fallback to system
libraries, and packaging refuses a Host that links libav at process startup. Output goes to `dist/`
or, with `--dist-dir`, below the ignored `.tmp/`. Cleanup replaces only the named product and
refuses links, overlap with inputs and directories that contain user data.

Only Android and iOS builds generate the QuickJS bindings and need libclang (`LIBCLANG_PATH`).

### Tests

[CI and Bundle](ci.md) says what runs where. The npm entries select the current Cargo artifacts, use
isolated data and local fixtures, and fail when a declared input is missing. Browser tests need
`npm exec -- playwright install chromium webkit`, repeated after a Playwright update. Entries that
need more:

| Entry | Needs |
| --- | --- |
| `test:libav-prerequisites`, `test:native-media` | `BILIKARA_TEST_LIBAV_COMPANION` |
| `test:media -- …`, `test:media-fixtures` | A test FFmpeg prefix of the same build; see [COMPARISON](../media-libav/COMPARISON.md) |
| `test:native-login-window` | Linux with `Xvfb`, `openbox`, `scrot` and `xdotool` |
| `test:native-launcher` | An assembled Linux shell in `BILIKARA_TEST_TAURI_EXE`; `BILIKARA_REQUIRE_NATIVE_LAUNCHER=1` makes a missing one an error |
| `test:native-shared -- DIR --shared-ui` | A browser with codecs, Firefox by default (`BILIKARA_TEST_BROWSER`). An audio failure is a failed check, no reason to stub the DSP |

`node tools/load_test_remote_sse.mjs BASE_URL --clients 20 --duration 15` loads the event stream
without credentials. None of these establishes native windows, signing, real accounts or behavior on
physical phones, displays and audio devices.

On macOS `lo0` has only `127.0.0.1`, but some DLNA tests of `rust-runtime` bind
`127.0.0.2`–`127.0.0.13` and route through `127.1.0.1`. Add the aliases first (they last until a
restart):

```sh
for address in 127.0.0.{2..13} 127.1.0.1; do sudo ifconfig lo0 alias "$address" up; done
```

Without them these tests say why they skip; `BILIKARA_REQUIRE_LOOPBACK_ALIAS=1`, as in CI, makes
that a failure.

## Package layout

The Windows archive holds `bilikara/` with `bilikara-desktop.exe`, `导入旧数据.cmd`, `_internal/`
(Host, updater, `static/`, `vendor/`, `cast-samples/`, `APP_VERSION`, `native-desktop.json`) and
`license/`. The Linux layout has the same shape and carries the GStreamer engine; it is no release
target and has neither installer nor in-app update.

macOS installs `bilikara-desktop.app`. The Host and updater are in its
`Contents/Frameworks/bilikara-backend.app`, native libraries in that app's `Contents/Frameworks/`,
reached through relative links from `vendor/`. The archive adds `导入旧数据.command`,
`README-macOS.txt` and `license/`.

- `vendor/` is the only third-party directory. The Host serves only Signalsmith's frontend files
  from `/vendor/`; native tools and libraries are never HTTP assets.
- Only the companion and its private libraries are packaged. Test companions, verification drivers
  and their results are rejected. Windows adds the MSVC runtime files of the selected
  redistributable, with their license records; MSYS2 supplies build tools only. macOS carries the
  pinned aria2c download manifest instead of the tool.
- `license/` holds the licenses. The signed FFmpeg source, the companion sources, the recipes and the
  locked `xtask`, with which a user can rebuild and replace the libraries, stand beside the packages of
  every release as `bilikara-third-party-sources.zip`, once for all platforms. This guide is not shipped.
- Settings → Advanced Settings → Open-source licenses shows the texts from the Host itself
  (`native_host/licenses.rs`), because nobody can open the files of a package on a phone.
- Packages contain no Python, FFI library, FFmpeg/ffprobe program or BBDown.
- The Host finds libav in the installed resources before any worker starts. A broken package fails
  explicitly.

Windows creates a writable `runtime/` beside `_internal/` on first use: `runtime/data/` (records,
cache, managed tools), `runtime/logs/`, `runtime/webview/` and the shell's preference files. It is
never part of an archive. On macOS the shell log is
`~/Library/Application Support/bilikara/logs/desktop-startup.log`. With `BILIKARA_NATIVE_DATA_DIR`
the shell writes no log unless `BILIKARA_DESKTOP_STARTUP_LOG` names a file.

### Verify a package

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- verify-native-desktop PATH_TO_NATIVE_HOST
BILIKARA_TEST_NATIVE_PACKAGE=/absolute/extracted/PATH_TO_NATIVE_HOST cargo test --manifest-path xtask/Cargo.toml --locked --target host-tuple native_package::installed:: -- --ignored --nocapture
```

The verifier never builds or repairs its input. It copies the installation without user data and
runs the actual Host with private data, an empty PATH and offline proxies. The second command adds
import, recovery and refusal of invalid input; an omitted ignored test is no pass.
`BILIKARA_EXPECT_RELEASE_VERSION` requires an exact release label.

### Check a macOS package by hand

Bundle signs the app ad hoc: there is no Developer ID and no notarization, and a passing `codesign`
check does not mean that Gatekeeper trusts it. Extract the complete ZIP for the machine's
architecture and keep its links. The only entry is `bilikara-desktop.app`; the embedded backend is
not started on its own.

```sh
codesign --verify --deep --strict --verbose=4 bilikara-desktop.app/Contents/Frameworks/bilikara-backend.app
codesign --verify --deep --strict --verbose=4 bilikara-desktop.app
```

Then run `verify-native-desktop` on `Contents/MacOS/bilikara-desktop-host` of the embedded backend
app. Open the app and allow it under System Settings → Privacy & Security. Remove the quarantine
attribute (`xattr -dr com.apple.quarantine`) only from your own build with a complete signature,
never from an unrelated directory. Use isolated data and a log for the first test:

```sh
BILIKARA_NATIVE_DATA_DIR=/absolute/isolated/data \
BILIKARA_DESKTOP_STARTUP_LOG=/absolute/isolated/desktop-startup.log \
  /absolute/bilikara-desktop.app/Contents/MacOS/bilikara
```

Check start from Finder, the end of the Host after quitting, a second start with the previous
session, playback, next song and track, Remote, export and window state. Check two screens with real
displays in extended mode. Never publish a data directory, cookies or tokens with a report.

## Windows and displays

- The main window is at least 700 × 600 logical pixels; on a smaller monitor the height floor yields
  to the work area. After a display change on Windows, an unreachable window returns to an available
  work area.
- The macOS title bar is native and transparent. AppKit owns the traffic lights and dragging: do not
  add a second strip inside the WebView. Spare toolbar content drags, controls keep their input.
  Windows has its own caption row.
- Surfaces declare `color-scheme`, so that native controls follow the app's theme and not the
  system.
- The macOS audience is an owned borderless window above the menu bar and Dock, without a native
  fullscreen Space. Apply its frame on the AppKit main thread in points, order it without taking key
  focus, then check its actual `screen`. Do not convert through the previous backing scale and do
  not enter native fullscreen afterwards: AppKit may then choose the active display again. Check it
  on real mixed setups, with displays left of or above the primary one.
- With a native engine the one decoder keeps running and its picture moves beneath the audience
  stage; closing the audience returns it to the Host window first. A resize never replaces media.
- The shell log records audience geometry without URLs, titles or credentials.

## Version label and update channels

The displayed version and the updater use the bundled `APP_VERSION`. A clean checkout of a release
or preview tag keeps its label (`v0.9.0`, `v0.9.0-preview.1`). A branch gives
`<branch>-g<12-character commit>`, also when it points at a release tag; changed or untracked files
append `-dirty`. [CI](ci.md#build-source-commit) describes `BILIKARA_SOURCE_COMMIT`.

Only `v?MAJOR.MINOR.PATCH` with an optional `-preview.N` counts as a release. Every other label is a
development version and is offered the latest release of its channel, even an older one.
`BILIKARA_VERSION` overrides the label and thereby how the updater classifies the build; leave it
unset. `development` in `native-desktop.json` means an incomplete debug layout and has nothing to do
with this.

## Data and import

| Platform | Native data root |
| --- | --- |
| Windows | `runtime\data` beside `bilikara-desktop.exe` |
| macOS | `~/Library/Application Support/bilikara/data` |
| Linux | `$XDG_DATA_HOME/bilikara/data`, or `~/.local/share/bilikara/data` |

The media cache is `cache/` inside this root. An earlier `native/` root beside `data/` is reopened
while `data/` has no native checkpoint. The versioned `host-state.json` identifies native data and
is validated before startup. A nonempty directory without a checkpoint, with a malformed one or with
an interrupted import (`desktop-import.pending`) is refused and never treated as an empty library.
Checkpoint errors name fields or the JSON error position, never saved values. A read-only Windows
installation fails instead of falling back to AppData.

`BILIKARA_NATIVE_DATA_DIR` is an absolute override for isolated development;
`BILIKARA_DESKTOP_RUST_PREVIEW_DIR` and a trusted `BILIKARA_HOME` are aliases, and the backend's
`--data-dir` takes precedence. With an override Windows keeps WebView storage in an adjacent
`<native-directory>.desktop`.

### First start and the import tool

`导入旧数据.cmd`, `.command` or `.sh` beside the launcher starts the shell with `--import-legacy`:
native dialogs only, no WebView, Host, updater, tool download or media. Keep the macOS command
beside the app.

Before the first Host initialization the shell looks for fixed record names in known places: the
installation's `runtime`, bilikara's AppData directories on Windows, Application Support and known
legacy apps on macOS, the application home on Linux. It does not search recursively, and reads
without creating locks or backups. Without a candidate there is no dialog; an existing checkpoint or
an explicit override skips the search. The user confirms the source or chooses another folder.
Native data (v0.8.0-preview.2 and later) is copied and validated, not converted.

- Declining, cancelling or a failed conversion prepares fresh data and starts; the offer does not
  return. None of this bypasses a malformed native checkpoint.
- A failed, confirmed external source moves to `legacy-backup/<id>/data` in the new application
  home; a move across volumes verifies the copy first. If it cannot be moved safely it stays, and
  the warning says so. An unconfirmed source is never moved.
- A complete checkpoint is staged and validated before the directory is switched. In-place data
  moves to `.bilikara-import-<id>/legacy/data`. After a successful GUI import only the confirmed
  source's data directory moves to `.bilikara-imported-<id>/data` beside its old place, never the
  installation or AppData root.
- After the first launch the tool replaces native data only with a second confirmation: it locks and
  validates the current data, backs up the complete directory and replaces it. Two libraries are
  never merged. A running Host or a malformed checkpoint blocks it.
- A native source is copied with checkpoint, record pieces, cache, device identities and
  permissions; links and special files are rejected. Only a legacy conversion renews device
  authorization and caches media again.
- A guard file and lock beside the data directory serialize imports and block normal startup during
  an unfinished switch. Reopening the tool finishes a validated result or rolls back an unambiguous
  backup; conflicting records keep all files and fail. This covers interrupted processes, not power
  loss.

The packaged Host does the work in one-shot commands (`--inspect-legacy-import`,
`--inspect-first-start`, `--import-only`, `--start-without-import`), bounded by the shell to 120
seconds and 1 MiB of output. `--remove-source` and `--replace-native` are explicit choices of
`--import-only`; without the first one a source is only read.

To import into a separate root, choose a new path with an existing parent that does not overlap the
source, and run the backend from its directory (`_internal/` on Windows, the embedded app on macOS):

```sh
./bilikara-desktop-host --data-dir /absolute/new-native-root --import-from /absolute/legacy-app-home
```

For a shell launch set `BILIKARA_NATIVE_DATA_DIR` and `BILIKARA_DESKTOP_RUST_IMPORT_FROM`. Import
causes no login, catalog upload or refresh.

### Checkpoint format

`host-state.json` is a manifest of at most 32 MiB that is replaced atomically. History, played
records, session archives, backups and random-pool preferences live in immutable, hash-checked
pieces in `host-records/`. Back up and move the whole data directory.

Which schema is written, what an upgrade keeps and how to go back is under
[Schemas, upgrades and rollback](#schemas-upgrades-and-rollback).

## Desktop updates

Packaged Windows and macOS applications download and restart into an update; Linux and development
launches only check and link to the release page. A package needs a published SHA-256, at most 1
GiB, the matching native layout, version and architecture, all required resources and, on macOS, a
valid code signature. Packages with Python or `runtime/` data are refused.

The updater of v0.8 refuses a package without a file under BBDown's name in `vendor/`, although it
never runs it. The Windows and macOS packages therefore hold a short text under that name
(`V08_UPDATE_MARK` in `xtask/src/files.rs`). Keep it as long as people update from v0.8 inside the
app.

Only the main window can commit an installation, through its private shell capability; the audience,
a Remote or an ordinary cookie cannot. It can be cancelled until then. The external
`bilikara-updater` replaces the installation:

1. The Host starts a copy of the updater detached, outside its own kill-on-close job. If Windows
   denies that, the update fails instead of starting a helper that would die with the Host.
2. The updater validates the plan, pins the Host and shell processes and reports ready. Without the
   Host's acknowledgment it cannot replace files; an error or timeout here keeps the application
   running.
3. It waits up to 120 seconds for both processes to exit and never ends one. If one stays, nothing
   changes.
4. It stages the package and the preserved Windows `runtime/` beside the installation, moves the old
   one to `<installation>.previous-update-*`, the new one into place, and opens it.
5. A failure before commit restores and reopens the old installation. If that fails too, both copies
   stay, with their paths in the log.

The log is `update-logs/<operation>.log` under the data root, beside `last-result.txt`. `installed`
means that files were replaced, not that the new application became ready. The next Host reports the
result once and keeps recovery workspaces.

Inside a Windows installation only `runtime/data` (or an old `runtime/native`) supports automatic
updates; any other data root inside it needs a manual replacement. In a manual replacement never
delete `runtime/`, and keep `.previous-update-*` and `.incoming-update-*` until the recovered
session has been checked.

**Downloads.** GitHub and the mirror send the first megabyte at the same time; the quicker source is
used, the other stays in reserve. A configured proxy keeps its own order. A slow network may take
its time, silence may not: a broken connection resumes, a source that falls silent ends after a few
minutes, and a much too slow one makes way for the other. Size and SHA-256 belong to each attempt,
so only a verified package reaches the installer. Android does the same but cannot resume or cancel;
the App's limit of one hour ends before the page's and the Host's.

## Ratings, contributions and administration

Session users chosen on the Host and identity-bound Remote users can rate a current or played song;
HTTP and Internet Remote use the same bounded ledger. `queued: true` means that the Host holds the
score; only acceptance by the Catalog completes delivery. A `waiting` score can be replaced by the
same user until sending starts, and a failure releases it for an explicit retry. Duplicate
protection is local to the session, not exactly-once delivery.

A performance counts once even when nobody rates it: LAN Remotes send five stars marked `automatic` two
songs later. The Host takes the first, under the name of the song's requester, and none when anybody
rated the song by hand.

When a Bilibili song request succeeds, the native Host can immediately queue its public
metadata for the Catalog. Adding or refreshing an uploader or a favorite folder, also by itself
after startup and login, can contribute all the new entries. A full queue or a failed delivery does not undo the local operation.

The Host shows a one-time notice with the quick request and offers a default-on switch in Settings. Turning
uploads off cancels unsent song and source contributions and prevents automatic removal of
missing videos (provider code -404). Requests already sent may finish. Turning uploads back
on does not replay skipped work, including source pulls still in the queue. If new favorite
folders from the same uploader join a pending local-only batch after uploads resume, the
whole batch stays local. Catalog browsing, ratings, account sync and administrator actions
are independent of the switch.

The Host stores the switch and notice receipt in `catalog-upload.json` beside the unchanged
checkpoint. A missing file means uploads are on. An unreadable or invalid file turns them
off. If saving fails, turning uploads off still takes effect for this run. The Host warns
that the next start will use the setting on disk. Turning uploads on requires a successful save.

Administrator operations need the local Host identity and the administrator secret; LAN and Internet
Remotes cannot call them, even with the secret. The `catalog_write` and `maintenance` capabilities
describe availability, not authorization. The monthly refresh never starts by itself; its log holds
no credentials or upstream bodies. `npm run catalog:refresh -- --help` lists the options of the
separate command, which reads `BILIKARA_ADMIN_SECRET` from the environment only.

## Cache, sources and login

**Logs.** Each song's cache task writes `logs/<source>/<item_id>.log`, kept for the Host run and
removed at shutdown. Clients take progress from the snapshot, never from log text; an unknown total
stays zero.

**Retry.** A manual retry carries the observed item incarnation and the `force` flag. Ready items
need `force`, and only items inside the automatic cache window are eligible; both are checked again
under the locks. Only a forced retry of the current song while another song occupies the primary
worker uses the urgent lane. A forced repair retires the old playback program at once; an automatic
replacement after a changed preference keeps the readable files until a validated replacement is
published.

**Extra audio of a part.** `POST /api/cache/audio` is not a new request and does not change the
requester. It publishes a complete new group and never modifies a committed one. The playing program
changes only when the user selects the audio.

**Downloaders.** Rust Native may download as a guest, DownKyi needs a login. A saved `bbdown` source
stays visible as unavailable until the user chooses another one; `bbdown` and `yt-dlp` answer 501. A
saved DownKyi selection prepares its tool before cache scheduling; a merely probed aria2c installs
nothing.

**Source refresh.** Only a complete manual refresh starts the 60-second cooldown; after a partial
one the next refresh tries the failed UIDs first and still covers everything. Refresh and import
append only. Anonymous users can import public favorites. A damaged source configuration is backed
up without overwriting earlier backups and valid entries are kept; an unknown future version fails
without touching the file.

**Upstream limits.** Bilibili reads share one gate that bounds parallel requests and paces their
starts; pages of a refresh wait longer. Do not go around it. Shared entries are deleted only after
an upstream `-404`, and only a few per minute.

**Login.** Credentials are stored in `BBDown.data`, a legacy file name. `bilikara_native` is the
identity cookie of Host and Remotes, never a Bilibili credential. `BILIKARA_BILIBILI_COOKIE` and a
cookie entered by hand are verified with Bilibili before use, and an invalid one leaves the saved
login intact. After a logout or a QR login only the digest of the dismissed environment value is
kept, so that it does not come back.

**Open sign-in** shows Bilibili's website in a separate, ephemeral window without application IPC,
the shared WebView store or an external browser profile. App launches, downloads and unrelated
navigation are blocked. The shell reads only the required cookies.

**Playback duration.** A zero or missing duration is a transient observation: history and rating
thresholds wait for a positive one, and an earlier value is never substituted.

**Closing** asks before it interrupts an export, a Remote's transfer included. On Windows the Host's
job object ends its download children, and a watchdog ends a Host whose shell died. Linux uses a
parent-death signal; macOS has no equivalent after a Host crash. The detached updater may outlive
the Host.

**Diagnostics.** The Host-only ZIP and Markdown share one sanitized renderer. They contain selected
configuration, tool and cache state and log tails. OS login names and singer names are redacted;
login checkpoints and credentials are never included.

**Random pool.** Weights and exclusions belong to AppState and persist per singer. Unregistered
devices have temporary preferences, which registration adopts if the singer has none. Temporarily
missing sources keep their exclusions; only an explicit pool reset clears them. Resetting runtime
data keeps played archives and resets all pool preferences.

### Schemas, upgrades and rollback

**Release requirement.** Ship the rollback safeguards below with the
account statistics storage changes in every release, including builds that
cannot upgrade to schema 5. Ordinary schema 1 and 2 upgrades and the first schema 3
to 4 migration already use this backup path.

Ordinary native Hosts write schema 3, or schema 4 when v1
[account sync](user-sync.md) records are present. An older application refuses a
newer schema. The 32 MiB `host-state.json` manifest atomically publishes lists of
immutable SHA-256 pieces of at most 1 MiB each in `host-records/`. Schema 1
stores inline data. Schema 2 splits out six growing records, schema 3 adds
Gacha preferences and schema 4 adds `user_sync`. Legacy migrations retain
`host-state.vN.backup.json` and its referenced pieces. A different checkpoint
with the same version receives an additional digest-qualified backup.
If the original name is unavailable, use
`host-state.vN.<sha256>.backup.json`. If that name is also occupied by
different or unreadable data, append `-1`, `-2`, etc. to the digest. Preserve
the obstructing entries and reuse only an exact byte match. New backups
must sync and pass a byte comparison before and after publication. A failed
required backup stops migration and leaves the old checkpoint usable.
The writer creates its staging file exclusively, using a fresh name if the
usual one is busy. It renames that file on success and attempts to remove
only its own temporary file on error. A forced exit can leave an orphan.

Keep the original and track the two latest additional automatic manifests
per version in `host-state.vN.automatic.json`. Only registered copies with
matching digests are eligible for oldest-first removal. A corrupt index
starts a new list with the newly verified backup, without deleting earlier
copies. If the index is inaccessible, defer rotation. Both cases report
`unreadable_rollback_index` and may leave extra untracked backups.
Retrying the same checkpoint reuses a byte-identical backup even while the
index is unavailable. Once the index is writable, the next newly created
digest-qualified backup resumes registration. The Host never enrolls an
existing untracked file for deletion. Different checkpoints saved during
an outage can therefore leave more than two additional backups.
Manual exports are outside this rotation. A missing or unreadable
referenced piece prevents loading. The Host caches rollback references on
open, skips inline v1 and refreshes changed manifests. If one is unreadable,
it logs the problem and reports it under `checkpoint_storage` in diagnostics.
A checksummed list pins the pieces present at discovery across restarts.
Each unreadable manifest has one active `.pins` file. A successful scan
publishes and verifies the new lists before removing obsolete ones, then
collects newly obsolete pieces. A crash can leave extra lists until the next
scan. If the list cannot be persisted,
collection pauses to protect the original files.

Schema 1 and 2 are converted on startup. To roll back an ordinary upgrade
to schema 3, fully exit the app, copy the whole data directory including
`host-records/` to a separate backup, then copy the matching
`host-state.v1.backup.json` or `host-state.v2.backup.json` over
`host-state.json` before starting the older version. For a later upgrade
or an obstructed original name, choose the corresponding digest-qualified
backup instead and verify its SHA-256 against the digest in the filename.
Later edits stay in your separate backup. A fresh v3
installation has no earlier manifest. Migration preserves loaded preferences
and cannot recover preferences discarded by an earlier build.

### Schema 5: account statistics

Schema 5 adds a ninth record, `stats_v2`
(private format 1), and always includes `user_sync`, even when empty. The
file alone decides the format. The Host, the read-only inspection and the import
tool read schema 5, refuse the same damage and size, and keep it schema 5 on
every save. Schemas 3 and 4 keep their exact bytes. A Host asks for an
upgrade only for the saved login and a service that declared the statistics
(`native_host/user_sync/service.rs`, [rules](user-sync.md#升级到新统计)). The
list holds the official service only. Being on it is not enough: while the
service declares nothing, no start upgrades. Tests can upgrade only
a library in a UUID-named temporary fixture. Reading schema 5 does not admit any
statistics service.

An upgrade runs while the Host opens its library, under the directory lock and
before anything uses the records (`upgrade/at_start.rs`):

1. Make and verify the copy described below.
2. Name that copy in `host-state.upgrade`.
3. Write the new records and replace `host-state.json`. The older records stay.
4. Read the library back from the disk and compare it with what was written.
5. Remove `host-state.upgrade`. The first save afterwards collects the older
   records.

If a step before the replacement fails, the older checkpoint is still in place
and this attempt's copy is removed. If the comparison or step 5 fails, the Host
puts the older checkpoint back from the copy, first the records and then
`host-state.json`, and reads it back. Then it continues in the older format. If
even that fails it does not start, and the next start does it again.

After a power loss `host-state.upgrade` tells the next start that there was a
library, also a start that would not upgrade by itself:

- A complete checkpoint stays, in either format, and the file is removed. This
  includes a schema 5 checkpoint that differs from the copy: somebody may have
  used it, and the file may have come back from another backup. After a power
  loss directly after step 3 the start checks only that the new checkpoint is
  complete. It does not compare its contents with the copy, which stays for its
  30 days.
- If `host-state.json` or one of its records is missing or damaged, the older
  checkpoint comes back from the copy. The copy must pass its full check and
  must not have started its 30 days, which begin with the first complete start
  after it was made. If the file itself is damaged, the last such copy counts.
- Otherwise the Host does not start and changes nothing, `host-state.pending`
  included. This applies without a usable copy, and when an older program saved
  a checkpoint that is damaged now. The Host never begins an empty library
  beside this file.

The desktop launcher, the choice between `data` and `native`, and the import
tool also treat a directory with this file as a native library. The import tool
and the inspection neither finish nor undo an upgrade.

A start attempts one upgrade at most after a failure, and the next start tries
again. The Host reports a failure once per start in `startup_warning`, with one
of four sentences that `static/login-messages.js` words in the language of the
page. Diagnostics contain only `upgrade_failure`: `storage_full`,
`permission_denied`, `busy` or `other`.

Before an upgrade the writer owns the directory lock, validates the source,
checks the free space and stages a copy in `upgrade-backups/` inside the data
directory. It writes nothing above the data directory, which a phone does not
allow. A copy holds `host-state.json` and the pieces it names in
`host-records/`, and nothing else: no login, preferences, media or WebView data.
There is no further schema 4 backup beside the checkpoint. The writer verifies
the copy in full before the upgrade continues. A retry with identical manifest
bytes reuses the verified copy and updates its order. A different manifest gets
a new copy. If an existing copy has changed or is incomplete, the writer leaves
it untouched, reports `preserved_changed_rollback` and creates a verified
replacement under a separate name if needed. Insufficient space reports the
required bytes and leaves the old format usable. So does anything else that
occupies the name `upgrade-backups`.

The `.owner` marker next to a copy records its use sequence, a fingerprint of
relative paths, file sizes and modification times, and since when the upgraded
checkpoint has been in use. A missing marker leaves the copy unclaimed. An
unreadable, oversized (over 320 bytes) or malformed marker also reports
`unreadable_rollback_owner`. Publication uses a fresh temporary name when the
usual one is occupied. Cold opens defer cleanup of busy `host-state.pending` or
`host-records/record.pending` files. Saves still require a writable destination.
Ordinary cold schema 5 opens check that marker, the manifest digest and file
metadata only. An old Host running in a copy may download media into a new root
`cache/`. Its presence excludes that copy without scanning the cache. Metadata
can miss an edit within one filesystem clock tick. Reuse always requires a full
content check. If a full check finds a content digest mismatch, it marks the
owner record as changed. Later opens preserve the directory without rescanning
its contents. A transient read error alone never marks a copy as changed
permanently.

**A copy ends 30 days after the upgraded library was first opened.** The next
start after that removes it, and `upgrade-backups/` with the last one. A singer
who is deleted after the upgrade is therefore still named in the copy for up to
30 days, or until the next start after that. The age does not depend on the file
times, so a moved or imported library loses its copy as well. A copy that an
unsuccessful upgrade left has the same end. A later attempt that reuses it
starts the 30 days again.

A successful cold schema 5 open also retires copies beyond the two most recent.
It verifies the full contents of the two most recently used good copies before
retiring any others, oldest first, and each retirement candidate immediately
before renaming it to the owned staging path for deletion. Interrupted upgrades
can temporarily leave more copies. Copies that somebody edited or ran an older Host
in, and unmarked directories, stay untouched in both cases: remove them by hand.
The next open resumes unfinished staging cleanup, including interrupted
retirement. If the Host cannot clean an owned `.staging` directory, it keeps the
owner marker, reports `rollback_cleanup_deferred` and retries at the next open.
An unfinished copy is never eligible for reuse or rotation. A new upgrade uses a
separate name and subsequent retries can reuse the verified copy.

For each v5 account record concatenate its ordered pieces into a JSON object
with `accounts` and `state`. The latter is the ordinary record with an empty
account map. Each UID in `accounts` has an ordered array of independent
segments. The last segment holds the remaining account metadata and leaves
the extracted fields empty. Loading rejects duplicate payloads there.

- `user_sync` stores the v1 song window, sealed batches and remaining account
  metadata, including previous names.
- `stats_v2` stores confirmed events, drafts, an array containing sealed
  batches, accepted batches awaiting pull and isolated batches, then remaining
  metadata. Private room, previous room and backup state stay in `state`.

Drafts are arrays of pages of at most 64 rows per account. Each event's ID
is the key. Append new IDs to the tail regardless of their sort order.
Removing a row leaves the other pages in place. Empty pages disappear except
for the first, which carries the opening bracket. If the number of pages
would exceed twice the minimum for the remaining rows, repack in ID order
on that save. Zero rows use one empty page. Opening and repairing a checkpoint
preserve the published page order, including gaps left by deletions.

Changing a name or adding a draft does not shift the song window of another
account. The in-memory index refers only to the last published generation.
Every save checks regular-file type, size and modification time, and reads
one of 16 stable groups in full. The writer sets the modification time before
syncing each temporary piece. It rewinds the same handle, compares all bytes
and the digest, and records the size and actual filesystem timestamp. After
close it checks identity and attributes before renaming. A changed identity
aborts publication. A changed timestamp or size requires another complete
read and increments `pending_stamp_rechecks`. New pieces need no second read
after rename. Repairs are also verified at their final path.
Windows denies write and delete sharing while the temporary handle is open.
Unix checks the device and inode without mandatory sharing restrictions.
There is still a race between checking the path and renaming it. Startup,
upgrade, offline backup, history export and clean shutdown verify all pieces.
A same-size edit with a preserved timestamp or within one filesystem clock
tick (including coarse Linux and Android filesystems) can escape detection
until the next sweep or full check.

Any anomaly triggers a full comparison against the last committed state.
Keep up to eight damaged copies for diagnosis when possible. Write correct
bytes to a sibling temporary file, sync and verify them, atomically replace
the damaged file, then verify all repairs before publishing the manifest.
Changed bytes receive a new digest. Sharing conflicts get bounded retries
and leave the mutation uncommitted on failure. Without prior damage, a kill
leaves the old or new checkpoint readable. During repair, completed replacements
survive but any remaining damage may still prevent startup. Restore a verified
backup in that case. Startup discards temporary files and never treats
corruption as an empty library.
A copied directory and an ordinary cold start both disable account sharing
and clear the owner of an unfinished play before login.

### Rolling back schema 5

Older Hosts reject schema 5 and leave it alone. To go back, stop the Host and
copy the entire upgraded data directory to a safe place first. Then copy the
pieces from `host-records/` of the newest directory in `upgrade-backups/` into
the `host-records/` of the data directory, and after that its `host-state.json`
over the current one. Pieces have the digest of their content as their name, so
none of them replaces a different one. Do not run a Host inside the copy.
Without a copy, after 30 days, there is no way back to schema 4. Changes after
the upgrade stay in the directory that was set aside, and the two histories are
never merged automatically.

## Requests and queue

### Links

Rust normalizes the input, and the public Remote's transport extracts the same identity; both
parsers run `tests/fixtures/youtube_inputs.json`. A text may contain one distinct YouTube video;
playlist- or channel-only links are rejected, a running live stream is unsupported. Signatures are
solved by the pinned in-process QuickJS/EJS assets; no yt-dlp, Node or Python helper is started.
Short links are resolved for `b23.tv` and `bili2233.cn` only, and every redirect target must be a
Bilibili domain.

Parts with separate audio keep the DASH selection. For a combined file the resolver prefers a single
MP4, then a single FLV; files split into consecutive pieces are unsupported. The
[companion](../media-libav/COPY_REMUX.md) extracts the requested track before the normal validation,
and a missing companion or unusable track fails the group with the part number. When the user must
choose parts, Rust checks a few of them for a short time first; an unknown result leaves a part
selectable.

### Queue ordering rules

The current program is separate from the waiting queue. Rust AppState owns the order and serializes
it with requests and playback transitions. Sorting moves existing item IDs with their complete
payloads; it never recreates or removes a request.

| Action | Waiting queue | Current program |
| --- | --- | --- |
| Request (`点歌`) | Insert a `cycle` item into the singer rotation; existing items keep their relative order. | Starts the item only when both current and waiting are empty. |
| Play Next (`顶歌`) | Move the selected ID to index 0 as `priority`; the latest one comes first. Repeating it on a first priority changes nothing. | Unchanged. |
| Drag | Move the selected ID to the requested index and mark it `manual`. Its own index changes nothing. | Unchanged. |
| Re-sort (`重新排序`) | Clear every `priority` / `manual` marker and rebuild the rotation. Each singer's songs keep their **current** relative order. | Unchanged. |
| Next (`切歌`) | Consume the committed index 0 without reshuffling. Only a `cycle` item advances the rotation cursor. Stale or repeated playback generations are rejected. | Finishes the previous program. |
| Play now (`立即播放`) | Remove the selected waiting ID. | Finishes and replaces the previous program with it. |

Rotation follows the session seating, starting after the singer of the last ordinary (`cycle`)
selection and skipping singers without a waiting song. Priority, manual and Play now neither consume
nor reset that cursor, and there is no turn debt, quota or timeout. The cursor cannot be derived
from the queue: Next to a cycle head and Play now of the same head leave identical queues, but only
the first one consumes a turn. An initialized cursor with a null singer is a state of its own.

Only `cycle` items of registered singers rotate. In a rebuild all others keep their slots. A new
ordinary request goes after all fixed slots, so a song moved by hand near the end can delay a turn
until Re-sort clears its marker. Example: with A singing and A1/A2/B1/B2 waiting, Play Next on A2
and then Re-sort yields B1/A2/B2/A1.

- Removing a singer keeps the songs; the same name added again is a new identity that does not take
  them over. Renaming keeps identity, devices, queue ownership and cursor, and request and history
  labels stay as they were. Changing the seating rebuilds the cycle slots only.
- A checkpoint without a cursor is migrated once; saved songs are never reordered. Backup restore
  keeps exact order and markers. Restart and restore create fresh media incarnations, and a newer
  playback generation than the saved one, so that a late EOS cannot match.
- Clients bind every order-changing action to the displayed `queue_version` when the Host advertises
  `queue_mutation_version >= 1`. Rust checks it under the mutation lock; cache progress, metadata
  and player settings do not change it. A queued Next keeps its token until delivery.
- A natural EOS completes its exact generation and consumes the head committed at that moment,
  without a queue token, so that a simultaneous request cannot strand a finished song.
- Removing the current item promotes the waiting head atomically with one new generation; there is
  no empty moment in which a new request could overtake accepted songs.
- Current program and queue hold at most 10,000 items. A rejected request evicts nothing.
- Duplicate checks cover active songs and songs started in this session. A song skipped before it
  started can be requested again.
- [The protocol](internet-remote-v1-protocol.md#envelope) defines the message limits of the public
  Remote; Host and LAN data stay complete.

Committed departures enter a private ring of 256 events that is exported with the diagnostics: IDs,
reason, operation, generation and time, never titles, URLs, names or credentials. Failed changes
write nothing. It is recent evidence, not a history.

Checks: `cargo test --manifest-path rust-runtime/Cargo.toml --locked --test queue_ordering_r7`,
`node --test tests/queue_ordering_browser.test.mjs` and, larger,
`npm run test:playlist-stress -- --stress`.

### Current-song deferral

In the Host queue the current song's playback badge can be dragged into the waiting list. With A
playing and B/C/D waiting, dropping A after C starts B at once and leaves C/A/D. When A returns it
starts from the beginning. Every Host has this, Remotes do not.

`POST /api/playlist/defer-current` is Host-only. One mutation checks item incarnation, playback
generation and captured order, promotes B and inserts A; a stale command returns 409 and a failed
save keeps the old state. Request, selected tracks and cache identity survive without a second
request or history count.

## Interfaces and environment

Registered LAN Remotes may reorder, re-sort, remove, play now and play next, and export the current
session, an archived one or the history. Raw export data and clearing the queue are Host-only. The
Internet Remote has no file export. An unknown or retired route answers 501 `native_unavailable`.

Exports have no row limit. One runs at a time, and the desktop download path refuses more than 512
MiB. CSV keeps the raw display title and the header `播放时间`; one image page is a PNG, several are
a ZIP.

| Input | Native behavior |
| --- | --- |
| `BILIKARA_HOST` | Bind to this local IPv4 address. A LAN-only bind keeps a separate loopback listener for the shell. |
| `BILIKARA_MAX_CACHE_ITEMS` | First-run default, 1–5. A saved preference takes precedence. |
| `BILIKARA_APP_RELEASE_API_FALLBACKS`, `BILIKARA_APP_RELEASES_API_FALLBACKS` | Additional metadata URLs for stable and preview releases. |
| `BILIKARA_UPDATE_DOWNLOAD_PROXY`, `BILIKARA_UPDATE_DOWNLOAD_PROXY_FIRST` | Proxy template for update downloads and whether it is tried first. |
| `ARIA2C_PATH`, `BILIKARA_TOOL_ASSET_BASE_URL` | aria2c executable and tool download source. |
| `BB_DOWN_PATH`, `YT_DLP_PATH` | Read by the Source Host only. |

## LAN ear-monitor playback anchors

The [ear-monitor contract](ear-monitor.md) owns permission, clock sampling, tracks and diagnostics.
This is the anchor that Host and LAN Remote snapshots carry as `player_status.anchor` while the
permission is on. The public Internet projection excludes it.

- `host_mono_ms` comes from one monotonic origin per Host process, not from the wall clock. Clients
  sample it again after a Host restart. SSE `heartbeat` events carry the same clock.
- `audio_time = max(0, media_time - av_delay_ms / 1000)`, as in the Host's split player. A changed
  AV delay alone does not refresh the anchor: a client shifts its target by the difference to
  `anchor.av_delay_ms`.
- Replaying an accepted sequence neither refreshes the anchor nor conflicts, and snapshots never
  create timestamps. A changed item, generation or output owner hides the old anchor until a new
  observation is committed.
- Remotes play only for `source: "web"`; the positions of `cast` and `native_output` are diagnostic.
  The guide vocal does not follow Host pitch changes, so `key_shift` is informational.
- Timing metadata is stored apart from the status used for duplicate detection.
