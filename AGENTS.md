# AGENTS.md - bilikara Agent Development Guide

This document provides operational guidance, architectural rules, and validation standards for automated coding agents working on the bilikara codebase.

The code is licensed under Apache-2.0. Code that is copied, translated or ported from here, by a
person or by a tool, keeps its copyright notices and the attribution in `NOTICE`.

## 1. Scope and Precedence

- **Repository-Wide Default**: This root `AGENTS.md` applies across the entire repository.
- **Nested Instructions**: Before modifying files in a sub-directory, agents must search for any nested `AGENTS.md` files within that subtree.
- **Precedence Rule**: The closest applicable `AGENTS.md` file takes precedence over root guidance.
- **User Instruction Precedence**: The user's explicit task instructions take precedence over general repository guidance.

## 2. Architecture and source map

bilikara has a Host, a Remote (the song-request/controller client), and optional
Audience/receiver outputs. Hosts run on desktop, Android and iOS; a phone is not
necessarily a Remote. A Pure K room is a receiver. Asking a Remote phone to scan
that room's QR assists the Host; it does not reverse those roles.

Read the implementation and the matching durable guide before changing a
platform boundary. A function name, old comment, build target or screenshot
alone does not establish a working capability. Trace the entry, bridge,
authoritative operation, platform registration, resources and terminal result.

| Layer | Owner and entry |
| --- | --- |
| `rust/` | Shared typed, deterministic domain policy (`bilikara_rust`). Native products link its `rlib`; the C ABI remains for the retained source Host and compatibility tests. |
| `rust-runtime/` | The sole mutable `AppState`, native HTTP/SSE Host, authentication, checkpoints, queue/cache services, cast sessions, exports and update services. Native products link Rust directly. |
| `src-tauri/` | Tauri desktop/mobile shell, platform lifecycle, native display/media integration and narrowly scoped bridges. Desktop supervises `bilikara-desktop-host`; mobile embeds the Host in its process. |
| `src-tauri/gen/android/` | Maintained Android Gradle/Kotlin/Java project and platform adapters. Do not overwrite it by indiscriminate regeneration. |
| `src-tauri/gen/apple/` | Generated and ignored Xcode output. Keep durable inputs in `src-tauri/`, `scripts/ios*.mjs` and the existing build recipes, not in generated files. |
| `static/` | Shared vanilla JS/HTML/CSS Host, Remote and Audience. State comes from authorized Rust snapshots/events; UI state, rendering and input remain frontend responsibilities. |
| `media-engine/` | Linux GStreamer execution of an already-authorized program. Other native playback candidates use the shared native-worker contract and their platform sinks. Engines do not own the queue or history. |
| `xtask/`, `media-libav/`, `scripts/` | Independent native preparation, libav/source-kit construction, package verification and CI tooling. Native desktop construction uses xtask without importing the Python app or linking the application Runtime. |
| `deprecated/bilikara/`, `deprecated/run_source.py` | Retained Python Host, transport/FFI adapters and frozen references; the explicit stdlib runner preserves the logical `bilikara` import in its own process tree. No root package shim, native payload or native-build import. Active standalone Python tools stay in `scripts/` by responsibility. |
| `tests/` | Domain, actual native Host, browser, platform, packaging and compatibility tests. Each evidence class has its own prerequisites and acceptance boundary. |

Key guides:

- [Native desktop and storage](docs/native-desktop.md),
  [media execution](docs/media-backend.md),
  [cast authority](docs/cast-media-output.md), and
  [ear monitoring](docs/ear-monitor.md).
- [Android Host](docs/android-host.md), [Android layout](docs/android-layout.md),
  and [iOS Host, trust, compatibility and device gates](docs/ios-host.md).
- [UI decisions and exceptions](docs/ui/design-decisions.md),
  [shared component owners](docs/ui/component-ownership.md), and §5 below.
- [CI, Bundle and source provenance](docs/ci.md), the actual
  `.github/workflows/` / `.github/actions/`, `package.json` and
  `scripts/ci_tests.mjs`. [Media rebuild recipes](media-libav/REBUILD.md) own
  native library/source-kit requirements.

Use manifests and approved behavior at the current branch as the baseline.
Historical release/phase labels do not override current contracts. If code and
a durable guide disagree, inspect the complete behavior and approved decisions,
then update the affected contract with the change; do not silently choose the
less restrictive statement.

## 3. Backend ownership and frozen compatibility

The Rust-core convergence is complete. Existing Python domain references stay
frozen for compatibility and historical equivalence tests. New Rust work does
not require a matching Python implementation.

For all **new backend or business functionality** from this point forward:

- Rust is the authoritative implementation.
- Do not add an equivalent Python business-rule implementation or a new
  `_py_*` mirror of a new Rust capability.
- The retained source Host may adapt objects, transport FFI payloads, validate
  native results, and perform the legacy I/O/orchestration listed in Section 4.
  That glue must not independently recompute the new policy.
- A new Rust-only capability must fail explicitly or report itself unavailable
  when Rust cannot execute it. Do not silently add a Python semantic fallback.
- New stateful backend features must extend the authoritative Rust `AppState`;
  they must not create Python-owned state or a parallel authority.

Pure deterministic policy remains a good small Rust-domain boundary when all
of the following criteria are met:

1. **Immutable Input**: It receives a complete, self-contained, immutable value model.
2. **Deterministic**: Given the same inputs, it always produces the exact same output.
3. **Pure Arithmetic / Policy**: It performs **no** network, filesystem, subprocess, environment variable, system clock, thread, mutex lock, or mutable state access.
4. **Structured Decision**: It returns a structured decision, calculation result, or candidate ranking.
5. **Canonical Policy**: It represents canonical application policy or is useful across multiple host environments.

When adding such a Rust-authoritative rule:
- **Frozen Compatibility Surface**: Leave pre-existing Python references unchanged unless the task explicitly requires modifying them; do not create a new one.
- **Output Validation**: Validate native Rust outputs before applying decisions to application state.
- **Semantic Error Handling**: Distinguish valid domain-level empty/`no_match` decisions from backend, JSON, or FFI execution failures.
- **Separation of Concerns**: Keep pure typed domain logic separate from `serde`, JSON adapters, and FFI wire exports.
- **ABI Compatibility**: Keep additive FFI exports ABI-compatible unless a deliberate FFI ABI migration is requested.

## 4. Rust AppState Authority and Retained Host/UI Responsibilities

The process-wide Rust `AppState` is the only authoritative mutable application
state. Playlist, session, current-item, player-setting, history, and playlist
item cache projections are committed under its single serialized lock. Python
may cache defensive read-only projections and persist Rust snapshots, but it
must not independently mutate or recompute this state.

Rust AppState availability and initialization are startup requirements. There
is no whole-application Python Core fallback. The default desktop launcher uses
one supervised `bilikara-desktop-host` Rust process. Native desktop bundles ship
no Python runtime, PyInstaller payload or temporary Python FFI libraries.
Windows desktop builds keep application data in `runtime/data/`, media cache in
`runtime/data/cache/`, and shell logs, window preferences and WebView storage
inside the installation's `runtime/` by default. Do not rename these user-facing
directories merely to reflect the backend implementation language. Reopening
native data must not scan or automatically reopen unrelated AppData records.
Before the first Host initialization, the shell may inspect only known bilikara
AppData/application-home locations and offer legacy conversion with explicit
source confirmation. No candidate means no dialog. Use native checkpoints, not
the existence of runtime/WebView/log directories, to identify initialized data.
The explicit desktop import tool also works after first launch, with separate
consent and a complete current-data backup before replacement; it never merges
two libraries. It converts legacy records or copies validated native data without
rewriting their format. A failed/declined first-start legacy import must preserve
old records and prepare usable fresh data without repeated import offers; never
bypass corrupt native checkpoint protection. Offer manual runtime/data folder
selection. Failed confirmed legacy sources are isolated as raw data in the new
application home's `legacy-backup`; in-place data uses its transaction backup.
If safe relocation fails, retain the source, report the limitation and continue
with fresh native records. Successful GUI import moves only the source data directory into a
recoverable backup after installation, never deletes an AppData/installation
root. Direct offline CLI keeps sources unless cleanup is explicitly requested.
Keep native validation, active-Host locking, interruption recovery
and malformed-data protection; inspection/conversion must not launch the Host
or download media. Explicit data overrides bypass automatic source discovery.
Explicit data/import overrides remain
available for isolated tests or a deliberate import.
`BILIKARA_NATIVE_DATA_DIR` (and the earlier preview-directory alias) overrides
the native data root; it does not select a different backend. See
`docs/native-desktop.md` for layouts, builds, storage and explicit legacy import.
Packaged Windows/macOS update installation uses the shared Rust installer and
private shell lifecycle boundary. Android and iOS have different update paths
described below; do not route mobile packages through the desktop installer.
Per-platform build, package and device validation remain separate requirements.

The retained Python source Host adapts HTTP/SSE, FFI values, environment/tool
facts and filesystem persistence derived from Rust snapshots. Its existing
source-mode yt-dlp/media-CLI compatibility, legacy BBDown preparation and
trusted login transport remain operational adapters. Rust Native, DownKyi and
the retained Source BBDown cache admission/execution/publication, plus aria2c
preparation, are Rust-owned. Source yt-dlp orchestration retains its existing
adapter boundary. v0.9 native products no longer bundle, discover or execute
BBDown. Do not move these business rules back into Python. Frontend DOM/input/rendering stays
in `static/`; native lifecycle, menus, windows and platform UI stay in the shell.
Packaged FFmpeg/ffprobe executables remain retired; test fixture generators do
not authorize a product fallback to those tools.
For Bilibili parts without separate DASH audio, only the explicit
[durl copy profile](media-libav/COPY_REMUX.md) may extract a track from a
single FLV/MP4. Keep the ordinary single-stream contract, timestamps, cache
attempt ownership and whole-group publication checks intact.

The established playlist-export exception releases only the former
`deprecated/bilikara/playlist_export.py` subsystem freeze (the logical import
remains `bilikara.playlist_export`).
CSV/image interpretation, layout, font discovery/fallback/cache/prewarm, PNG and
multi-page ZIP encoding now belong to Rust. Python retains the public entry
signatures, configured asset-root transport, native output validation and HTTP
responses. The renderer and prewarm share Rust font resources; there is no
Pillow renderer or Python semantic fallback. All other frozen references and
public-interface retention decisions remain unchanged.

Playback execution uses the thin generation-bound `LegacyPlaybackAdapter` in
`static/media-backend.js`; the existing session still owns media, DSP, claims,
synchronization and EOS. See `docs/media-backend.md`. Experimental renderers in
`research/` must stay outside production entry points and package graphs. Never
interpret a backend EOS observation as authority to select Next or write history.

### Network cast authority (DLNA / Pure K)

The shared cast session (`rust-runtime/src/native_host/cast_session/`, state in
`native_session.cast`) is the only authority for receiver discovery, connection,
Pure K registration, delivery, control, diagnostics and the store self-test.
Rust AppState projects the default-on, Host-only DLNA download pacing switch
in player settings. Persist its value and revision separately in
`cast-download-pacing.json` beside the checkpoint, under the same Ready and
corruption-protection boundary as device preferences. Runtime budgets in
`native_session` are ephemeral.
When enabled, only the committed waiting head's necessary native downloads get
a shared priority budget when due or at risk of missing the start. The default cap preserves the previous
ordinary budget or twice the media rate up to 64 Mbps, whichever is higher. On a verified fast Wi-Fi
cast route both ceilings scale with the transmit rate, still subject to
delivery health and backoff. Keep protection through reader gaps and
same-session recovery. Severe stalls pause native reads and new requests.
Ending the output, controller exit or a budget stale for 2 seconds releases
both throttling and pauses.
`media_output`, `player_control_command`, `purek`, `ktv_assistance` and
`diagnostics.purek` are read-only projections of it with next's field names and
vocabulary; never store or recompute them elsewhere. Host management uses
`/api/cast/*`; `/api/purek/prepare`, `/api/purek/decode` and `/api/ktv/*` remain,
and other `/api/purek/*` routes return `410 purek_retired`. A missing or
incompatible companion only makes casting and libav media capabilities
unavailable; Host startup continues. Per-device cast preferences live in the
separate `cast-devices.json` beside `host-state.json`, never in the checkpoint;
they are not written before native startup is Ready, and the desktop import tool
neither converts nor validates them (a native directory copy carries the file
unchanged). The same storage and Ready boundary applies to `host-network.json`,
which holds the preferred listener port and same-SSID switch preference, to
`cast-profiles.json` (what a test found out about each receiver, with its chosen composited
bit rate, picture rate and the `transitions` or `pure` picture, and this machine's measured
compositing speed; no names or addresses, valid for 180 days and one receiver description),
and to the diagnostics-only `cast-session-ends.json` (at most five typed session-end
summaries of exactly classified trace names and typed numbers, exported after a
restart). Its file IO runs on a single writer thread, never under the AppState
lock or on the cast handback path; the export inserts the typed report after
redaction rather than exempting its key from the generic sensitive-key rule.
The self-test first plays pictures of this machine's own composited pipeline, then
a cached song live, and tries files and sample B only when that fails.
`rust/src/cast_capability.rs` turns answers into abilities, and `recommended` makes the automatic picture of them and
of this machine: a computer is measured, a phone is judged by what its system says about the encoder, never by a speed
test. Unknown means pure media. The chip's name is shown and reported, not used to decide. Only media that arrived,
or the receiver's own refusal, counts against it; no request is a network question.
Live is preferred whenever it works. Rust lists what is refused and starts such a
connection with pure media (`receiver_tested`) without changing the saved picture.
Self-test sample B ships in desktop `cast-samples/` resources outside frontend
dist, in Android APK assets unless `bilikara.includeCastSamples=false`, and in
the iOS device app bundle through the checked XcodeGen resource inputs. The
shared loader verifies bounded size and checksum; final-package inspection is
separate from code-level availability. Never delete or rewrite signed sample
resources. See `docs/cast-media-output.md` and `docs/ios-host.md`.
Normal Pure K Disconnect may retain an already Host-authorized room for later
reconnection. A retained room or historical error is not an active output
lease. Preserve actual busy/phase/ownership checks, receiver deregistration,
assistance-grant expiry and late-callback generation checks.
Home Dolphinstar QR codes use the bare official Remote URL and a strict private
IPv4/port credential parser, distinct from KTV wrappers. Scanning only prepares
the room; an explicit connection check registers the Host's own routed IP.
Preserve UTF-8/GBK byte decoding and the existing assistance grant bindings.

### Composited cast pipeline (L2)

Rust owns component choice, retries, watchdogs and failure classes:
`rust/src/codec_selection.rs` is the pure policy, `cast_compositor/select.rs` runs
it over a platform that only lists codecs and executes the named pair. Every wait
is bounded and a failed pair is fully released before the next attempt. A song
that cannot be decoded is passed over; a broken pipeline first resumes the same
song. Only generated program media clears the consecutive-failure count. Segments
of one published URI prefer its encoder and keep its H.264 profile at no higher
level, or fail.
A picture between the stages follows `experimental_libav/live_audio/frame.rs`
(`BmFrame` in the companion). A new hardware path adds a storage kind with its
owner, readable and reusable rules and counts its explicit copies in
`counters.copies`.
The companion's GPU path (`media-libav/composite_gpu.h`) is off unless
`BILIKARA_CAST_GPU` or a test build asks for it; Rust passes the choice and C never
reads the environment. A platform adds one backend file behind that header.
`rust/src/composite_ladder.rs` alone decides which level replaces a failed part:
other GPU arrangements first, the processor last, and never back up within an
output. The companion runs the requested level or names the part that failed. An
output texture stays referenced until its packet is out. Never enable the default
in a release build.
On Android the overlay has its own levels: Skia (Cargo feature `cast-skia`, test
builds only), regional GLES 2 upload, whole upload. `rust/src/overlay_ladder.rs` is
the pure policy, an output only goes down, and the picture in which a level fails is
drawn again by the next one. All levels share one description: draw overlay content
only through `overlay/paint.rs` `Canvas` calls that `overlay/scene.rs` records and
replays. Skia gets texts and icons as the pixel renderer's pixels, never as its own
glyphs, and blurs by the rules of `BmPanel` in `media-libav/probe.h`. It comes only
from the pinned archive of `xtask cast-skia`; never compile it, enable the feature in
a release or skip the GL state restore after its use.
`composite_pipeline` diagnostics are typed, bounded aggregates: unknown stays
`null`, hardware needs a platform flag, and measuring never changes the output.

A song can go through the show undecoded: `cast_session/show/passing.rs` copies its
H.264 pictures and composes only parts of it, from a start between two key pictures to
the next one and, with the composited picture, while something is drawn over the song.
It changes over only where no earlier picture is missing and back only at a key picture
of the song; composed pictures take the song's own reorder delay so that decoding times
go on. The `transitions` picture is the user's choice. The composited picture passes
songs only for a receiver whose test showed that it follows such changes, and only
songs of the screens' size; never assume it for an untested one.
A higher picture rate that fails falls back to the usual one before pure media.

The show's generator never waits for the AppState lock, which a commit holds
until the checkpoint is on disk. It decides from its last copy; its own
start/finish/advance commits go through one bounded, ordered queue
(`cast_session/show/host.rs`) that rechecks output identity and program under the
lock. The right to send is the lock-free `Authority` flag, never a copy. The end
of a show joins that thread and returns every media lease.

### LAN ear-monitor authority

The user-facing name is 耳机原唱垫音 (English and Japanese follow `static/i18n.json`); code identifiers, routes, protocol fields, stored keys and test names keep `ear_monitor`.

Ear monitoring is LAN-only; Rust AppState exclusively owns its permission,
session validation, source window and conversion state. Remote uses the dedicated
ear-monitor interfaces and must never call Host-only APIs or bypass them via
`/media/`. Keep `.ear` separate from `.cast`: an independent 256 MiB budget,
reader leases, LRU eviction protecting current/next and active readers, orphan-only
recovery, and exclusion from ordinary cache metrics. Changes to transcoding
parameters must increment `PARAMETERS_VERSION` so URL `v` changes and old cached
encodings are invalidated. Never export tokens, credentials, device names, paths
or song titles in ear diagnostics. See `docs/ear-monitor.md` for the durable
service contract and `media-libav/EAR_AUDIO.md` for its native audio ABI.
Pair Web media positions with validated Host process-monotonic sampling times;
keep clock metadata outside observation equality and preserve replay anchors.
Keep legitimate observations anchored with explicitly degraded receipts when
calibration is unusable, and distinguish them from legacy receipts in diagnostics.
Retain authorization, cross-epoch and hard-future guards; a receipt fallback must
never be presented as validated sampling precision.

### Queue ordering authority (R7)

Top and manual moves are local selected-ID moves; Next consumes the committed
waiting head. None implicitly rebuilds other waiting items. Only genuine ordinary
cycle selection advances the stable singer-ID cursor; priority/manual and explicit
Play Now do not. Ordinary insertion preserves all existing relative order and
fixed boundaries, with no missed-turn debt. Explicit Resort still clears waiting
markers and rebuilds by seating/current per-singer order. Current removal promotes
the waiting head atomically; all transitions preserve identity, cache ownership,
generation and history rules. Keep cursor/markers across restart and backup;
legacy migration is deterministic and never reorders saved waiting songs.
Order-changing UI requests carry `expected_queue_version`; Rust checks it under
the same commit lock, with playback-generation validation for Next. Keep the
bounded private departure audit out of public snapshots and credential/song data.
The independent stress oracle must check exact local order deltas, stable-cursor
insertion and conservation, not assert a global rebuild after every operation.

### Native platform and trust boundaries

- **Desktop:** Keep the private shell/Host boundary, extracted-package checks,
  native filesystem rules and actual Windows/macOS/Linux behavior. A browser
  marker or Linux fixture cannot qualify another platform's windowing, signing
  or audio implementation.
- **Android:** The shared in-process Host uses its admitted loopback WebView.
  Remote handoff follows its existing pause/disconnect/room-stop and observed
  process-exit/restart path. The Remote Activity has no Host bridge/listener.
  Bundled Remote resources come from the APK's explicit asset list; API/events,
  media and signaling remain on the admitted network origin. Preserve the
  documented single-session fallback to the same peer page, network/proxy
  restrictions, identity/cookie continuity and explicit return semantics.
  Scans ask the App's own CAMERA permission before the WebView camera: the Host
  through its bridge, and only the bundled public Remote document (the one page
  with `camera=(self)`) through its own mode bridge; neither path is exposed to
  other documents.
  The LAN Remote Activity saves history exports only through its own
  origin-scoped save bridge (system save window); it has no general download
  path, and a public room has no export bridge.
- **iOS Host:** Startup and the NativeJson/UIKit bridges admit only the owned
  main Host document at the exact origin/path, with frame/view/document checks.
  Preserve typed request allowlists, bounded requests, retirement and late-reply
  rejection. Do not expose general Tauri IPC to HTTP, Remote, login or Audience
  pages. Platform operations remain narrow, separate capabilities.
- **iOS in-app Remote:** The Playback toolbar switch opens a separate,
  nonpersistent WKWebView with no Host scripts/bridge. Keep native Return and
  Reload outside the peer. The shell may read only the effective theme enum
  from a visible admitted document, with stale replies discarded. Preserve
  the trusted Host theme fallback and safe areas. Revalidate the precise
  LAN/public target and main-frame navigation natively. Rust AppState owns the
  Host suspension lease; pause/FIFO drain and real renderer retirement precede
  presentation. Conflicting controls/output changes return normal errors under
  the same mutation lock. Do not swallow commands or fake acknowledgments.
  Native close confirmation and Runtime release are distinct fences. Return
  remains paused, restoring only a valid current program/track/position;
  changed identities and a newer explicit Play invalidate stale restoration.
  Keep cancellation, lost-reply attempt ownership, new-document recovery and
  retired-document/BFCache guards. Android process restart and APK resource
  interception are not iOS implementations. iOS currently loads the peer's own
  Remote resources; it has no Android-style bundled Remote fallback. The
  page's confirm() questions show as system dialogs that get exactly one answer,
  Cancel when the view closes, reloads or fails. A tapped https link opens in
  the system browser. The view cannot save files, so it carries the App Remote's
  user-agent mark, which hides the export button.
- **iOS compatibility:** `minimumSystemVersion` 15.0 is a deployment/build
  floor, not a support claim. Native HTML dialog remains a real admission
  requirement, excluding 15.0–15.3. The Host/startup/owned Audience adapters
  target missing UI capabilities on 15.4+ without Chromium-83 CSS rewrites or
  bridge permission changes. They do not certify historical WebKit or apply
  automatically to the isolated peer Remote. Preserve strict capability failures
  and the platform-specific standard/legacy selection policies.
- **iOS exports and updates:** History CSV/images (ZIP for multiple images),
  receiver-report JSON and diagnostic TXT/ZIP save through Files. Diagnostics
  and receiver reports also use UIKit system sharing. Rust owns redaction and
  prepared-download authorization, while native temporary files survive until
  the terminal picker/share result. Keep cancellation/document checks and a
  valid iPad popover anchor. Updates only compare public GitHub releases and
  offer this project's release page through the restricted native opener.
  Installed version is supplied by the shell. Update choices currently use
  origin-localStorage, without the desktop/Android native persistence guarantee
  across a changed Host port. There is no iOS update-package downloader,
  installer, signing service or entitlement escalation.
- **Platform limits:** Existing iOS cast/sample, audio-session and independent
  Audience wiring is not proof of receiver output or background continuity.
  SSDP depends on actual multicast entitlement/signing and LAN permission; the
  standard iOS app does not request that restricted entitlement. Manual DLNA
  URLs and authorized Pure K QR still require LAN access. Same-SSID detection
  (Android, Windows), switching between those access points (Windows only) and
  Android's foreground-service/lock leases must not be advertised
  as iOS capabilities. iOS suspends a locked or left Host after a
  short extra time unless it plays sound. Local playback therefore goes on in the
  Host itself (`native_output/background.rs`, the `audio` background mode, an
  option that is on by default) and returns to the page through the output
  controller; paused, without a song or while casting nothing keeps the app.
  There is no PiP. `ios_lifecycle.rs` asks for that time, and on the way back the Host
  opens its own port again if iOS took it (`native_host/listener.rs`, same port
  only, on every platform). `native_host/lifecycle.rs` records phases and seconds
  for diagnostics, in `host-lifecycle.json` until a clean end. The open Host never
  locks itself; an optional setting dims the idle screen while casting. A hidden video, playing silence or a build flag is not an
  acceptance substitute. Preserve existing unavailable/error states.

Platform capability changes require tracing UI visibility, bridge admission,
implementation, compilation/cfg, permissions/resources, lifecycle and errors.
Distinguish implemented software, unavailable platform support, a missing
credential/entitlement and unverified hardware behavior in reports. Update the
relevant platform guide and UI rules when that behavior changes.

## 5. UI Rules

### 5.1 Behavior baseline and shared ownership

The owners of shared components and the checks for them are in
[docs/ui/component-ownership.md](docs/ui/component-ownership.md). Shared toast
appearance and global font tokens have one owner; client stacking and layout
variants remain explicit.

- Design reference order is Apple HIG, Microsoft Fluent/Windows, then Google Material/Android. Apply the current decisions in [docs/ui/design-decisions.md](docs/ui/design-decisions.md); superseded exceptions are inactive. Existing CSS materials, role-specific shapes and the ordinary 44px visual baseline remain; effective touch targets require separate platform measurement. Only the supported native iOS UIKit UITabBar is actual system Liquid Glass; Web surfaces and the fallback dock are ordinary CSS.
- Primary sections (Playback, Queue, Request, Session Users, My) switch only by direct activation of their tabs. Content swipes never switch primary sections. What a page shows decides what a swipe over it does. While it shows cards, or their outlines while they load, a swipe from every free place of the view (gaps, headings, the blank below a short last page) turns the page of cards and never changes the tab, also at the first and last page. A view without cards (Quick Request, Random, nothing searched, no result, an error) has nothing to turn, so the same swipe changes the leaf. The page title, the tab bar and the pager row do not answer swipes. Independent controls retain their own hit areas. `subtab-swipe.js` recursively flattens only the active section's genuine sub-tabs. Host Queue/History has two leaves; Request has nine, including its independent Random workspace. Remote Request has its own eight-leaf scope. Back-stack pages, pagers, scrollers and standalone cards are not tab leaves. A direct parent tap may restore its remembered child; a swipe always selects the immediate eligible neighbor without wrapping. Commit the full route atomically and replace within-section history; preserve primary-click history and complete route restoration.
- Desktop and landscape tablets share measured two-column admission: actual content width must fit the shared stage/workspace minimums plus gap, with enough block space. CSS and JavaScript consume the same `data-host-columns` result and rem-based minima; no iPad-only DOM or 1180px admission threshold. In two columns, prefer `inline-natural` or `inline-scrollable` controls while title, video and track strip stay fixed. Up to 16px that are missing come from the video, so that the last row is never cut by a few pixels. Beyond that only the existing control tray scrolls; actual insufficient width/height retains the shared compact/overlay and popup fallbacks. Android uses the existing phone layout whenever the shared two-column admission fails. iPad and desktop retain their compact fallback. Geometry changes never remount media or recreate DSP.

- Preserve the current approved desktop behavior and its regression contracts. Mobile changes do not redefine desktop workflows; explicitly identify intentional platform differences.
- Reuse shared components, actions, tokens and layout definitions across Host, local Remote and public Remote. Keep platform adaptations narrow; do not copy whole screens.
- Mobile Host should reuse Remote's shared component/action/layout definitions whenever the same workflow fits, beginning with Request. Keep the source UID field, add/fetch and manual-refresh actions on one shared row; the input yields width instead of stacking ordinary phone controls. English Remote UID fields retain at least 128px; at 360px, action labels may wrap to two 18px lines at the ordinary 16px font size within the unchanged 44px height. Compact inline padding preserves single-line labels at wider phone widths; Chinese and Japanese retain their single-line treatment. Native Host's bounded page frame remains distinct from Remote's document scrolling.
- Treat viewport size, input method and platform capabilities separately. Narrow desktop windows retain desktop navigation, tool rail, playback controls and mouse/keyboard operations. Width alone must not select Android workflows or hide supported desktop features.
- The rail has no separate tools destination. Settings alone forms its lower end after flexible space, short rails retain reachable overflow, and DOM, keyboard and visual order match. A remembered `tools` route opens Settings. Phone layout keeps the five existing dock sections. My presents the desktop runtime controls and Bilibili account group first and one full-row Settings entry last; `host-layout.js` alone moves those original nodes and owns focus, visibility and inert state. Casting is in the top bar's Cast devices menu and its preferences are one Settings group, both at one place in every layout. Desktop section headings remain outside their cards; phone sections include their headings in the same group surface as the other phone settings, without an extra inner card.
- The desktop runtime popover and phone My keep cache occupancy/count, cache capacity, advance delay, quality, Hi-Res, default audio track for new requests and Bilibili login. Settings → Playback & downloads contains the original engine, downloader and automatic AV-delay-reset fields. Its quick-settings shortcut always reveals the group, scrolls the whole card into view and focuses the heading, even when compact Settings is already selected. Preserve each field's native control, bindings, capability gates and effective download/song-boundary semantics. Advanced Settings (高级与系统维护) remains one card containing the update, playback-repair, diagnostic and data subgroups; do not split them into extra top-level cards.
- Desktop and landscape Settings place a named search icon beside the bilingual title. It lists visible groups, matches usable settings by their visible labels including auxiliary captions and actions, never indexes values, and locates the original row in place (scroll, focus on the matched label's own control or the group heading, brief mark). It never copies, changes or invokes a setting, and the portrait phone Settings page does not show it.
- Do not expose manual screen-direction selectors in Host settings. Desktop adapts to window dimensions; Android Host locks the window to portrait if its landscape dimensions cannot admit both columns. A window that can fit both follows system rotation. Fullscreen playback can request landscape and restores the current windowed policy on exit. Ignore former manual direction preferences.
- Native player fullscreen must hide the Host toolbar, tool rail and workspace at every desktop width, release narrow-layout stacking isolation, and restore them on exit without recreating media nodes. Test the native fullscreen path separately from browser DOM fullscreen, including high-DPI-sized logical viewports.
- Windows native fullscreen must cover the monitor rather than its taskbar-excluding work area. Keep the fullscreen client area equal to the monitor bounds even when maximized, without an intermediate restore/maximize step. Preserve the original window placement for exit; serialize transitions on the native window thread, suppress system transition animations during the operation and exclude intermediate geometry from saved preferences. Validate both normal-window and maximized entry on Windows; browser layout tests do not verify the system taskbar.
- Ordinary Host/Remote controls share a 44px height. Only the phone layout of Android and iOS adopts Remote's two-row delay layout (four adjustment buttons, then reset/value/lock). Touch targets must not overflow native window chrome.
- Android phone bottom navigation reuses desktop workspace icons, including their selected variants; Playback and My use matching outline/filled variants. Selection highlights the icon and text without an accent background block. Keep all five targets visible on one row, retain focus and pressed feedback, and respect reduced motion. Android uses native overlay scrollbars rather than desktop custom tracks; idle scrollbars should not remain visible. Login guidance follows the desktop surface instead of adding persistent mobile-only prose.
- Phone My presents runtime controls and Bilibili login as independent 14px rounded groups using the shared settings-group fill, 14px inner insets and 12px spacing, without an enclosing page card. Separate visible functions inside each group with theme-aware 1px inset dividers; do not put redundant lines between group cards. Settings uses the same grouped treatment: its section owns the card surface and contains the heading, with 14px page gutters, 14px inner insets/corners and 12px between groups. Collapsed single-row status groups such as Bilibili login use a 44px minimum height with compact vertical padding, retaining 14px side insets and ordinary font sizes; wrapping content may grow, and expanded QR content retains ordinary group padding. Page frames remain transparent against the continuous viewport backdrop, without a rectangular base. During My/Settings navigation, clip the covered part of the underlay at the moving page boundary so it cannot show through transparent groups or lower blank space. Resident My controls stay rendered beneath Settings during forward/back gestures; page visibility and inert state, rather than desktop popover state, control access. Align the compact login status with its heading at the right edge. The Settings entry uses the same 16px bold subheading style, retaining its ordinary full-row action shape, full touch target and 12px clearance from the preceding controls.
- Android dock accent surfaces cap at 68px without reducing the five full-slot touch targets. Phone pages retain 14px outer gutters without first-level panel cards. My/Settings motion moves the original heading, Back control and divider with their page body, preserves measured bounds, focus and My's scroll offset, and leaves the dock stationary. Interactive Back cancellation and interrupted navigation restore the original header nodes and release temporary layers. Android result lists reuse Remote's shared pager and horizontal swipe. Source selection keeps paging available; a subsequent long press captures the gesture for dragging, while a short swipe still changes pages.
- Android phone Request contextual tabs replace the primary tab row above the card; release the former header grid track. Phone Playback keeps its stage and track selector fixed without remounting media; only the inline white controls scroll. The picture is 16:9 and centred in every window: in a low one (at most 45% of the page) its width gives way, measured by `fitPhoneStageFrame` in `app.js`. Only where it would become narrower than two fifths of the page beside one whole control group do title, picture, track strip and controls scroll together (`is-whole-stage-scrollable`); the picture then fits between title and dock. The keyboard never changes the owner of scrolling. Playback retains its page behind the floating dock and its existing trailing scroll space. Android Queue/History and My/Settings scroll owners end at or above the dock's top. Android and the iOS Web-dock fallback keep My/Settings, Queue/History and playback-control scrollports above the dock. With the iOS native Liquid Glass dock active, these content scrollports paint through to the screen bottom, with trailing space so the final control can scroll fully above the dock/keyboard. Keep their transient scroll indicators inside the intersection of the actual viewport and the usable region above the dock; do not merely extend a blank backdrop. Request pagers and Users editing footers retain their bounded tracks. Keep the 14px in-flow trailing spacer, including Queue's whole-list fallback, and resident pager/editing tracks. My/Settings navigation moves the complete usable viewport width, with 14px content gutters inside the moving frame, and respects reduced motion. The soft keyboard overlays the stationary bottom dock; only content and transient messages avoid its inset. Keep equal 14px page side gutters; remove former card-owned padding from first-level content, keep bounded lists and bottom tools, and reserve reachable scroll padding above the dock/keyboard. Do not retain a former heading/list margin above the first visible control. Quick Request starts with the requester control on the shared form axis. Gatcha retains its own heading. Android audience output hides its own corner controls and follows the Host phone-access menu when showing or hiding its corner QR panel.
- Validate shared desktop behavior, including the native 700px minimum width and mixed input, then the affected Android/iOS phone and tablet paths and Remote. Measure viewport size, input capability and platform separately; record intentional differences.
- Presentation changes must preserve media nodes, playback state, pitch graphs, selections, rating drafts and in-flight guards. Do not recreate/reparent media or attach duplicate handlers.
- Landscape tablets retain the shared Host layout and section-local touch/pen swipes. Back/segmented navigation retains its own hit area. §5.1 decides between page and leaf there as well. Sliders, selection/editing tools, modal scopes and horizontal scrollers retain their gestures; mouse drags retain selection and ordinary control behavior. Do not select phone workflows solely to enable touch navigation.
- Ordinary native Host windows use a 700px logical minimum width and 600px logical minimum height. Restore shorter saved heights at the current floor while retaining other preferences; cap the height floor to the selected monitor's usable area, including frame/DPI, so small displays remain usable. This is a native window constraint, not a CSS minimum that adds scrolling or an Android screen requirement.

### 5.2 Asynchronous actions and rendering

For actions that start asynchronous operations or backend side effects:

1. Disable the activated button immediately and set `aria-busy="true"`.
2. Use the existing translated loading label where appropriate (for example, `t("gatcha.adding")` or `t("search.adding")`).
3. Reject duplicate activation while its Promise is pending.
4. In `finally`, restore the original disabled state and text, and remove `aria-busy`.
5. Never re-enable controls with a fixed short timer before the request completes.

Immediate in-memory actions such as expanding a panel or switching tabs need no generic busy mask. A native/remote operation with an asynchronous acknowledgment still retains its transition, ownership and duplicate-activation guards until completion. Do not disable the cancellation path that is meant to end the pending operation.

- Preserve snapshot-order validation and immediate playback/terminal-state updates. Revision/timestamp changes alone must not invalidate workspace rendering.
- Preserve unchanged-content guards, node identity, open menus and pending actions when enhancing queues or other live lists.
- Coalesce progress-only paints to once per second; do not delay terminal states or playback controls.
- Measure layout on content, size and font changes, not on timers or playback ticks. Keep observers scoped and coalesce their work.
- Localize dynamic labels in place without resetting form state or busy guards.
- Session-user edits use stable user IDs and a roster version. Preserve selections and tag nodes across unrelated snapshots; new users start unselected. Reject stale batch edits atomically and cancel interrupted drags without committing them. A rename changes future requests only: existing song/history/export labels remain request-time records, while device bindings, queue rotation and rating guards follow the stable ID.

### 5.3 Component geometry and control roles

Choose a component by role and reuse its shared definition. See the [action, brand and settings rules](docs/ui/design-decisions.md#action-roles-and-appearance) for the choice of emphasis and surface. This table defines role geometry.

Text has one table of styles. Size and line height belong together, always whole pixels, in weight 400 or 700. `static/ui-surfaces.css` defines each style once as `--text-<name>` and `--text-<name>-line`; rules use these names, never the numbers:

| Use | Name | Size / line height |
| :--- | :--- | :--- |
| Captions, tags, pills, compact selects | `caption` | 12 / 16 |
| Help, status, secondary text | `help` | 14 / 20 |
| Long passages (announcements, privacy) | `passage` | 14 / 22 |
| Body, form text, section headings | `body` | 16 / 24 |
| Dialog titles | `title` | 18 / 24 |
| Current song; Remote section headings | `song`; `section` | 20 / 28; 22 / 28 |
| Page titles, desktop; phone | `page`; `page-phone` | 24 / 32; 28 / 34 |
| Song titles that may take two lines, on cards; in lists | `card-title`; `list-title` | 14 / 16; 16 / 20 |

Do not add 11, 13, 15 or 17px or a fractional line height. One-line text in a control of fixed height names only the size (`caption`, `help` or `body`) and is centered by the control. Icons, brand marks, overlays on covers, statistics posters and the scaled transition screens keep their own sizes. Only the posters may use heavier weights for their large figures. `tests/text_style_tokens.test.mjs` rejects a number of the table in a sheet; `tests/text_styles_browser.test.mjs` reads every text of both clients and of the audience page.

Text buttons have two shapes, and the place decides which one:

- **Square** (44px, 14px corners, 16px regular): an action of its own. Forms, dialog footers, page toolbars and anything that fills a row.
- **Pill** (32px, 12px bold, 12px inline padding, 44px touch target): a small action beside the content of a row. Setting and device rows, section headings, dialog titles. `static/ui-surfaces.css` sizes every pill in one rule; add the button there or give it `settings-tool-button`, never a size of its own.

Menu triggers in the top bar are squares with 14px bold text, and so are the actions on the full-screen picture and the audience window. The network check is one of them: one line with everything sent and received, the parts in its bubble. A top trigger without a chip around it takes `top-control-button`. Segments, number steps and the reset beside them stay bold too. `tests/button_shapes_browser.test.mjs` reads every text button of both clients, these triggers, the switches and the dialog fields, and names the other roles. `tests/action_colors_browser.test.mjs` holds the one list of danger buttons and confirmations.

They and the test of the text styles read the pages in the states of `tests/hidden_states_support.mjs`: a network check, a receiver, an error, a dialog. A control that shows only in some other state needs that state there.

| Role | Height / typography | Shape / surface |
| :--- | :--- | :--- |
| Ordinary Host/Remote controls and single-line form fields | 44px; 16px | 14px rounded rectangle |
| Dialog header text actions | The pill: 32px, 12px, weight 700 | Secondary fill, centered on the first title line, 44px touch height |
| Dialog icon close | 32px; shared SVG mark | Circle; ordinary secondary fill |
| Compact settings/device tools, list-row actions, login status | The pill on every platform, with a separate 44px coarse-pointer target | 12px inline padding; content-sized width for the standalone pipeline action |
| Stacked export selects, both clients | 44px; 16px | 14px corners; visible theme-aware outline |
| Compact preference selects | 34px visual; 12px, weight 700, ordinary text color, as on a pill button | Pill; native dropdown in both quick settings and Settings. iOS quality/downloader retain a 34px shell with a 44px native select hit target. |
| Request segmented navigation, both clients | 48px track, including 4px vertical space at each edge; 16px | Shared segmented surface and active fill |
| Pagination editor, both clients | 52px outer slot; 44px control row; 32px input centered inside it | Input 8px corners; four separate 44px square arrow targets. The range and the total end where the cards end, on both clients. At viewport widths below 375px (390px on the Remote, whose panel has its own inset), previous/next and numeric entry remain visible; Home/End retain boundary access. |
| Initial-letter buttons, both clients | 40px; 16px, weight 700; 6px gaps | 12px corners; lightly accented selection |
| Remote seek / next and play / pause | 44px and 48px respectively | Fixed circles on one center line |
| Floating panels | 18px/24px title at one place in every dialog; 20px content inset | 18px corners |
| Section headings of a menu, both clients | 16px, weight 700 (`--menu-heading-font-size`) | Equal in the phone access, cast and Remote menus, after a 36px picture and 12px; one inset on all four sides |
| Compact request entries | 72px; title 14px/16px; metadata 12px/16px | 16px corners |
| Settings group cards | Single-language 16px subheading | 14px corners and outline |
| Info bubbles | 14 / 20, weight 400; maximum width 320px | 12px corners |
| Info triggers | 18px icon in a 32px desktop / 44px coarse-pointer target | Named button in normal layout, no negative margin or overlapping hit overlay; see the placement rule below |
| Setting switches | 48×30px visual track; 24px thumb | Shared `ui-surfaces.css` owner; associated label owns its bounded row, with a 44px CSS minimum on coarse pointers. On iOS 17.4+ the system switch replaces it (`static/native-switch.js`, both clients): add `switch` to every such input, keep its own size and take only the “on” color from `--accent` |
| Session-user editing tools | 44px circular icon targets; select-all uses the pill | Reserve a 52px trash slot, including its 1.15 drag-over enlargement |

- Action order follows the component role. Dialog footer groups place secondary/cancel actions before the primary completion action (left-to-right; preserve DOM and keyboard order). CSV and image export use equal neutral emphasis, with CSV first on both clients. Inline task forms retain their established workflow order (for example, request then queue-next); do not reverse every primary/secondary pair. Matching components share order across Host/local/public Remote.
- Primary actions and solid selected language segments consume the shared `--primary-action-bg` / `--primary-action-color` pair. Keep the same pair through hover and press. Dark uses its existing deep accent (#b24733) with white on solid actions and selected language segments. Its brand accent remains #e06c53. Blue retains its original pair. Light restores `#d05a3f` with white text; this approved original pairing is about 4.03:1 and remains a documented normal-text AA contrast limitation, not a claimed 4.5:1 pass. Dark/Blue and other control roles retain their contrast gates. Do not silently deepen the palette or replace the global brand accent. Do not recolor individual pages or use the deep text accent as every primary background. Routine checks, diagnostics and pipeline tools use their secondary role; an eligible update may use primary emphasis. A pair of adjacent controls does not itself require an outlined secondary. Clearing or removing queue, history, source and account entries, discarding the backup with the restored list, rejecting or resetting shared catalog entries, ending a cast connection, closing the public room, destructive maintenance and their confirmations use `action-destructive`, a restrained danger tint, readable danger text and a transparent resting border. Keep the shared keyboard line, a system boundary under forced colors and the geometry of adjacent controls. Clear history keeps its scope-specific accessible name/confirmation and clearing label. Reset player uses the same warning treatment at entry and confirmation because it reloads playback and restores defaults, including 100% volume and unmuting; the confirmation explains these effects and the retained queue/history/cache.
- A heading row with an info trigger is as high as the trigger's target. On coarse pointers that row already holds the room around its text: the group adds none above or below it (`--info-heading-inset`, `--info-heading-gap` in `static/styles.css`). A row like that at the end of a card gets no card padding below it either. Judge spacing by the distance from the text to the edge, divider and controls, not by the boxes: above and below a row they differ by 4px at most. A row that ends its card only while a later one is hidden follows the same rule. `tests/card_room_browser.test.mjs` measures the cards of both clients in these states and names the exceptions.
- Language choices are 32px circles like the theme choices on both clients, 12px apart on coarse pointers. A longer or enlarged label widens its own button.
- Visible size and touch target are separate. `static/ui-surfaces.css` owns one coarse-pointer layer that extends compact tools, 32px corner actions, theme/language segments and retry icons to 44px without changing their shape. Reuse it instead of enlarging a control or adding a second extension. Give the control a positioned box, keep neighboring targets from overlapping, and check the effective hit area.
- Accent-colored text uses `--accent-text`; `--accent-deep` is a fill and is unreadable as text in Dark and Blue. Selected segments in Dark and Blue use an accent tint with ink text. Danger tokens stay red in every theme.
- Pills use a fully rounded radius (currently 999px). Circles constrain width, height and min/max-width equally so inherited button minima cannot stretch them.
- Desktop queue/history ellipsis controls use 32px circles. Phone and coarse-pointer controls on Host and Remote use a 28px visual circle matching the adjacent 28px requester pill's end radius, with a 44px hit target. Pending/current badges share the same size, column width and title/requester inset; old width-only list rules must not enlarge phone pending badges. Queue/history menus use 8px gaps and 36px action surfaces with 44px non-overlapping hit targets. Host row menus retain their node/anchor through 160ms entry and 120ms exit; rapid reopening cancels the old exit and closing actions are inert. Remote row menus use the shared 160ms CSS entry, preserve their existing immediate close, and keep `no-animate` when restoring an open menu from a snapshot. Both clients apply reduced motion from the first visible frame. Pending and history entries use open rows, thin separators that start where the song starts (`--row-divider-start`; the numbers stand free) with equal room on both sides (`tests/card_room_browser.test.mjs`). The first row has no padding of its own above: the gap below the current song, the tabs or the heading gives its title the same distance. Number badges stand under the play badge of the current song, titles and the menu circle end where its title and buttons end; Remote, which shows that song in its dock, keeps the insets of the phone Host and a stable divider under the existing heading. Preserve queue artwork, order, drag and cache controls, history time/count and the dedicated current-song highlight. Keep the existing mobile heading and scroll owners.
- A way that is rarely needed (typing an address, an existing link) is one `.disclosure-row` at the end of its view: a hairline above it, 14 / 20 secondary text in weight 400, a chevron at the right edge and a 44px row that opens in place. Closed, it reaches 12px into the panel's bottom inset, so that its text stands as far from the edge as the title above. It never uses ink or bold text, so it stays below the list and the actions before it.
- Help button placement: directly behind the text it explains and before any control of that row. The icon is 13px from the text (`--info-gap` 6px plus 7px inside the target) and level with the text's first line, in headings, captions and dialog titles alike. The target grows away from the text, never covers another control and does not make a title taller. Only the target answers: 32px with a mouse (hover, click, keyboard focus), 44px by touch (tap); the text, the row and blank space beside it do nothing. The bubble points at the icon and keeps 14px from it on every client. `tests/info_buttons_browser.test.mjs` measures distance, level and target.
- Help bubbles are short written statements, not conversation. Help on several choices or conditions puts one per line as "Name: what it does"; `static/help-text.js` shows the names in bold. No italics and no accent color inside a bubble. The delay setting has its own help beside its caption.
- A press beside any dialog or menu closes it, like its Close action, except while its own action runs, during a first registration and while a WeChat authorization is under way. `BilikaraExportGuard.bindBackdropDismiss` does it for native dialogs; `tests/dialog_outside_browser.test.mjs` opens every one.
- Short names inside small buttons: where the row or section already names the object, English and Japanese use the verb alone (Connect, Manage, Refresh). A caption in the same row as its control is 12px, weight 700, muted.
- Compact tools include Check for updates and its Cancel action, Copy link, Identify display, Announcements and the Host current-song rating/next actions. Reuse the complete pill definition, not just its radius; a tool hidden by attribute stays hidden.
- Domain actions such as room create/rebuild/close are ordinary controls, not compact tools or dismiss icons: 44px height, 16px text, weight 400, 14px corners and inline padding. Use the primary palette for create/rebuild and `action-destructive` for close, which disconnects every public Remote, with an 8px gap and aligned text centers. Create/rebuild may fill the remaining row; close keeps its content width.
- Volume and delay step/reset controls share the ordinary 16px font, theme-aware 1px outline and interaction states. Inline and floating playback controls retain the same typography and feedback; floating-panel prose does not change their inherited font. Their numeric wrappers retain the shared pill shape (999px), including Android phone layout, and share focus-within treatment.
- The inline volume row has two displays, chosen per client by a switch in its own last section of the volume editor (`bilikara.volume.display` in localStorage): mute, slider and value, without step buttons; or mute, four exact steps (-5, -1, +1, +5) in the slider's place, and value. Remotes and Android and iOS Hosts start with the buttons, desktop Hosts with the slider. Below 360px the four 44px steps take their own row. The editor keeps its own -10/+10, number and reset in both displays.
- Automatic volume uses one row on both clients: label, help and, at the right edge, the Host's switch or the Remote's short state. The Host adds a second line only for what the switch does not say, such as waiting for a reference, analysis, a manual override or a failure.
- Browse back actions share secondary fill, 16px normal text, 14px corners and inline padding, a theme-aware outline and no elevation shadow. Use the client's ordinary height for category, name, artist, UP, favorites and advanced-catalog back actions; contextual navigation remains a separate role.
- Text/password inputs and native selects share fill, border, type and focus tokens within their control role. Ordinary forms retain the 44px/16px rounded-rectangle role; compact inline preferences retain the 34px/12px pill role and full touch target. Requester display uses the compact preference shell with a 34px surface and a 44px native hit target on phones and Remote. Host and Remote group the two choices together: Requester label with Multicolor/switch on the first row, Display style/native pill select on the second, with both muted 12px/700 captions next to their right-aligned controls and the existing local preference owners. Do not impose a single shape on every field or inherit field styling onto switches/range inputs.
- Radio/checkbox controls use explicit native appearance, consistent sizing and visible focus. Never inherit text-field height or padding.
- Without a login QR code its place holds a “Get QR code” button, an ordinary 44px rounded rectangle with 14px corners, after a failed or expired login and an expired code alike. It and the login badge stay busy and disabled together until the code arrives; Log out never waits for that. Desktop still asks for a code when Settings open, a phone only on a press; a code that expires in view is renewed once on both.
- Refresh/regenerate icon actions are circular. Setting help icons sit beside their headings on both clients.
- The Casting switch (DLNA underneath) only changes playback output and never opens Scan/Manage. An explicit standalone pipeline test starts through its own row in Settings → Casting and headphones and does not require Pure K authorization or a receiver: use the real Rust L1 pipeline and local/Audience sink when its companion and local decoder are available; otherwise report unavailable and retain local Web playback. Every successful connection turns the output on once, whatever formats the receiver declares; a subsequent manual off remains off. AirPlay screens do not imply DLNA. Without a device the menu shows one Connect action in the place of the switch; it opens the dialog at the view used last time, and the list starts searching. With a device the switch is there and one row below it holds Manage (Desktop also Disconnect) and the delay setting, which wraps to its own row when space is short. QR dialogs use the shared 20px content axis and 12px header/content gap; manual DLNA address entry is an advanced disclosure with a visible chevron.
- The Cast devices menu holds both ways to a big screen, one section each with the same layout: icon, title with help, one state line, switch at the right edge, tools below. The upper section is casting (the shared output group), the lower one the external screen. Without a device the one action, Connect a device, stands in the place of the switch; with one the switch and Manage devices are there, on Desktop also Disconnect, and the A/V delay mode; a section without support hides its chooser. The state line says one thing: what the output does, or else the connection. The player page has no switch and shows one line only while output waits, recovers, is held or fails. Settings → Casting and headphones holds what is rarely changed: same-SSID switching, download pacing, dimming, the check of this machine and the ear-monitor permission. Never build a second controller for either place. The dialog behind Connect and Manage (`#cast-modal`) has two views under one title, changed by shared segments: Devices and Scan QR code; the manual address and the connection step are in both. It opens in the view used last, and a connection that begins moves to the list. The camera runs only in the scan view. The list holds discovered receivers as stable one-line device rows: icon, name, the chosen delivery and picture, and Connect, a pill of the size of Find devices above it. The name opens the options of one device at a time (delivery, TV picture, bit rate and picture rate, test findings and the compatibility test), each choice with its help; the connected device starts open. Above the rows one line says how the search or the output stands, with Find devices at its right until a device is connected. A row found during discovery is connectable at once; Connect replaces the discovery operation (the scan stops, found rows stay) and keeps its own busy state through later list refreshes. The connected device's pill reads Disconnect; the dialog has neither a second Disconnect nor the menu's switch and delay setting. Device-row actions follow §5.2 busy guards and wait for the authoritative terminal snapshot; a preference revision conflict retries once only after confirming the device and action are still valid. Suspending output keeps the connection, platform lease and Pure K registration and restores local playback; only explicit Disconnect releases them. Clear transient output errors when the group or modal closes or the device/connection changes.
- The compatibility test (store self-test) opens from a device row only while the snapshot has `cast.self_test`, as a large dialog above Manage (desktop undimmed, mobile shared dim backdrop); closing returns focus to the row, or to Manage when the row is gone. It has no second Pure K input: credentials come only from the prepared room on its matching row, and a mismatch is shown, not silently retried. Its start sequence and ordinary Pure K Disconnect may use `retain_room: true` for an already Host-authorized room; retain the normal release/registration semantics. Disconnect discards unconnected assistance candidates, including bounded recovery records, before advancing the room generation; retention never bypasses their grant lifecycle or lets an old candidate clear a newer Host room. Completed assistance handoffs retain ordinary connected-room semantics. Its composited pictures carry large numbers: ask which were seen, omit the sound question when they are silent and leave the sync question to the song. The options of a device are one tinted card (`.cast-device-options`): four labelled selects in two columns, TV picture, transfer, bit rate and frame rate, each with Automatic first and by default, then a compatibility row with the findings and the test's pill. Options that did not play, or that this machine is too slow for, name the reason in the list and can still be picked: the choice in use stays, one line says why and offers “Use anyway”. That line is the only one under the choices; it also carries what a running output had to give up, with “Try again”, because a list sends nothing when its current option is picked again. What always holds, such as live transfer for a composited picture, is a toast on that choice or on a press at the fixed list, not a standing line. The compatibility row names what does not work, or says that everything does. The two rates appear only with a composited picture, both of them: a device with one picture rate shows it fixed, and a press says why. The row's summary shows what is in effect, not “Automatic”. Arrow keys on a closed list settle for a moment before anything is sent, and focus returns to the list. What helps with a bad picture is a `.disclosure-row` at the end of the device view, never a standing button: it explains itself, records the cast in the diagnostics and may offer one simpler choice, and never switches by itself. The receiver-free check (“Check this device”) shows a live checking state, a cached-song prerequisite or a persistent scoped failure. Success uses a toast; the measured compositing speed stays in the same line. The local preview provides its own Stop action. See the design audit for the relationship between Settings, runtime controls and tools.
- While a receiver owns playback without the live L1 pipeline (`media_output.pipeline_level !== "L1"`), Host key-shift and delay controls are disabled, with the reason reachable from their info bubbles through separate `host-*-network-dsp` description nodes; they re-enable for L1, local and standalone native output. Never infer L1 from receiver metadata. L1 changes during casting reach the receiver after the roughly 1.9 s delivery lead; do not present them as immediate. With L1 file delivery an edit regenerates the file: show `media_output.file_regenerating` as pending, explain it in the info bubbles and confirm through the toast owner once the receiver resumes from the current position (see `docs/cast-media-output.md`).

#### Focus Visual Standard

- In every client, editable fields including native selects, search and numeric pills use one **1px solid line and a soft outer 3px halo**. The shared field shadow in `static/ui-surfaces.css` has zero offset, zero blur and 3px spread. Preserve room for the outside paint at scroll edges. Buttons, menu actions, help, icons, pills, tabs and segments use only the **1px action line**, without a halo.
- Use theme-aware colors for Light, Dark and Blue. Check the line against the actual surface, including dialogs and filled states. Use the paired foreground on solid actions. Adjust color for contrast without widening the line. Preserve the resting shadow, size, radius, padding, position, fill, text, hit area and business state. Hover, pressed, selected, expanded, busy and disabled feedback remain independent.
- Exactly one owner paints focus. Use the ordinary field or button itself, the outer search, numeric or select shell for wrapped fields, the visible switch track, or the appropriate checkbox, radio or slider geometry. Suppress duplicate native paint only when its visible replacement is present. Keep the line inside the edge (outline offset −1px). Keep switches, checkboxes and ranges to one visible indicator. Resolve clipping locally without a client-wide inset shadow.
- Keep keyboard and assistive focus visible, including Tab, Shift+Tab and restoration after dismissal. Prefer `:focus-visible` for actions and retain focus while editing fields. Pointer activation alone must not leave a keyboard ring or suppress later keyboard focus. Preserve legacy WebView fallback. Forced colors and system accessibility modes may use a tested high-contrast indicator in place of author paint.

### 5.4 Interaction, focus and motion

- **Remote:** no hover-only styling or pointer-hover help, even with a mouse. Retain click/tap help, keyboard focus and pressed/busy/disabled feedback. Scope shared Host hover rules away from Remote.
- **Host input capabilities:** hover-only appearances and previews require `(hover: hover) and (pointer: fine)`. Keep focus, selected/expanded and pressed rules outside that condition. Touch-generated compatibility mouse events must not trigger hover help or pause banner countdowns; explicit focus still retains its existing behavior.
- A dedicated info button owns its help hover/focus, not the surrounding setting label, heading or blank row. Keep click/tap and keyboard access. A switch's associated label may toggle within its own row, but its hit region must not overlap adjacent controls; retain the fixed visual track. Ear-monitor On/Off captions stay hidden because the switch already expresses that state; preserve its stable accessible label, `aria-checked`, saving live status and existing error feedback.
- **Host ordinary controls:** preserve the component's border/lift feedback on hover-capable fine pointers. Volume, delay, initial-letter and browse-back buttons share 120ms feedback, a 1px hover lift, the shared hover surface and accent outline; pressing restores their position and uses the shared darker surface and focus-border color. Numeric wrappers retain shared focus-within treatment.
- **Top management/menu triggers, Host and Remote:** keep the normal surface and text colors when expanded, strengthen the theme-aware accent outline, and use the shared darker surface when pressed. Retain 120ms color transitions, visible keyboard focus and reduced-motion handling. Keep size, position and elevation shadow fixed so anchored menus do not move. Host alone strengthens the outline on hover; Remote has no hover-only feedback. Full menus open by click/Enter/Space, with the Host phone QR hover preview remaining a separate annotation.
- **Host dismiss icons:** blend 12% ink into the secondary background and use the existing danger icon color. Transition colors over 120ms; never translate or scale on hover or activation. This rule does not apply to labeled domain actions such as Close room.
- **Inline search icons:** white magnifiers and search-collapse X controls have no elevation shadow. Keyboard focus follows §5.3. Host may lift them 2px, including the submit inside an expanded input; Remote has no hover effect. Search-collapse controls are distinct from dialog dismiss icons.
- Retain visible keyboard focus. Keep panel entry/exit motion separate from button feedback; motion is consistent within each component role and respects reduced motion.
- Host tool-tab transitions change content opacity only. Retain the outgoing panel's grid/flex layout, border-box dimensions and position through exit, including rapid switches and remembered scroll positions; do not stretch it into the incoming panel's layout.
- A section-local swipe starts in the noninteractive space of an active leaf that shows no cards (§5.1). Buttons, fields, media, editing tools, Back and segmented navigation own their hit areas. Clickable result cards accept taps and horizontal paging. Independent actions inside a card retain their own input. Pin ownership at the start through release or cancellation, including outward drags and data arrival. Suppress clicks after horizontal drag recognition. OS edge navigation, fullscreen, modal scope, IME composition and actually overflowing strips retain priority. Preview changes presentation only; commit at most one leaf. Cancel on vertical/multitouch/cancel, scope/eligibility changes, rotation, blur, Back or modal open, restore transforms, and honor reduced motion. The shared resolver handles either Touch or Pointer, never both. Fixed exclusions never enable primary-section swipes. Phone previews move the full measured page frame with its content gutters inside; no inner-panel clipping strip.
- Phone song grids retain at least three rows per page, more when measured space allows. A short portrait screen scrolls the same three rows in one viewport; cards do not add nested vertical scrollports. Short landscape Request uses the entire tool panel as its sole scroll owner only when a mobile Host compact/overlay tool sheet cannot fit one complete row after reserving its TopSlot and full footer (including visible 52px tools and Pager). Compact/overlay alone is eligibility. Admission uses a temporary bounded layout at uninset width, restoring styles and scroll offsets before paint; natural whole-panel height cannot influence entry or exit. Overlays with enough height retain their internal scroll owner and fixed Pager bottom anchor. Headers, cards, tools and Pager scroll together, with at least one complete card row per page and reachable trailing clearance. Release internal list/result scrollports in this mode; natural content height must not feed back into page capacity. Portrait, two-column and desktop owners retain their existing policy. Preserve fitted row geometry while paging, remeasure on size/font changes, and prefetch the next two pages for loadable local catalog sources. Render available cards and their cover placeholders immediately during previews and after page turns while covers load in the background. For uncached metadata, immediately paint inert card placeholders at the fitted geometry and publish real titles as soon as the data arrives, without waiting for cover decode; failure restores the prior page. Preview width includes exactly the same scrollbar inset as the committed grid, so landing must not shrink or shift cards. Place the pager above the measured native/fallback dock without duplicate bottom clearance.
- iOS quality/downloader settings use their original visible HTML selects and the WKWebView system picker. Keep their value/change bindings, disabled state, labels, keyboard/assistive behavior and 34px closed pill appearance, with the real select owning the 44px hit target. Do not hide the select or overlay a custom combobox/popover. Single-choice selects share My's downward chevron on the closed field. The OS owns opening, selection and cancellation; platform picker materials may differ. System Picker/VoiceOver acceptance remains device-unverified. Hide only the owned iOS 26+ scroll view's top edge effect through public API; this remains device-unverified until tested on UIKit.
- Retain popup nodes, anchors and geometry until exit motion finishes, and guard rapid reopening. Opening the full phone-access menu replaces its compact hover preview immediately; closing the full menu is instantaneous and must not flash the preview. A later genuine hover may show the preview again.

### 5.5 Surfaces, themes and layering

- Floating surfaces share `static/ui-surfaces.css`: 18px corners, theme-aware translucent fill, shadow and panel-confined backdrop blur. Keep opacity in shared tokens; no per-dialog/client overrides.
- Blur only the outer floating panel, never its header, groups or controls. The collapsed Remote playback dock also blurs once, preserving its fill/progress tint. Removing nested blur must preserve theme colors and opacity.
- A narrow desktop tool sheet is a floating panel and uses that same outer blur/fill. Its workspace content is transparent; resident wide-screen workspace cards retain their normal surface.
- Verify visible blur, not only computed CSS; distinguish screenshot-renderer limitations from real-device behavior.
- Desktop Host dialogs do not dim or blur the surrounding page or source card. Android Host large dialogs share Remote's theme-aware dimmed backdrop and shared panel shadow, without page blur; small anchored menus and help retain shadow only. Android selection cards must fit their container's inner width and keep equal left/right gutters.
- Remote large modals (entry gates, details, ratings, selection/export and playback sheet) use a theme-aware page-wide dimmed backdrop with opacity entry/exit, without page blur. Small anchored menus, help and volume editors use shadow without a second backdrop.
- Remote modals and playback sheet lock background scrolling, including anchoring caused by background updates; the top menu is exempt. Prevent clicks reaching content behind open modals, preserve focus and Escape/close behavior, and retain non-dismissible entry gates.
- The Remote top menu sits above the playback dock and below modals, including short landscape viewports. A help annotation can belong to an active menu or dialog. Keep a single pinned bubble, dismiss it on a second activation, outside activation, Escape, external scroll, blur or loss of its owner, and preserve interaction inside the bubble. Host network detail yields to open dialogs and management popovers in either opening order. Continue monitoring and consume a blocked automatic warning for that poor-network episode.
- Remote duplicate requests use a modal confirmation within the visible viewport above the playback dock. Only explicit confirmation can repeat the request with the original requester and media selections. Backdrop dismissal requires a stationary outside gesture. Ignore backdrop gestures during Host handoff and preserve the platform's explicit cancellation and resource retirement.
- Group the diagnostic heading and help with the wrapping report actions. Follow with a dedicated network label and switch, then a divided performance row only when available. Keep Files and system sharing independently capability-gated. In receiver management the title and the two views stay in place and only the body scrolls. The active assistance session owns cancellation and approval. Output status belongs to the pipeline, including standalone local preview.
- Desktop delay, pitch and volume headings wrap with their own complete controls only when the measured panel cannot fit both. Preserve the tray's density, overflow and platform controls across resize.
- Phone playback statistics use a large top-layer dialog and cover the navigation dock, including UIKit's native tab bar through the closing motion. Desktop statistics stay within the History workspace. Both use the shared dismiss button and segmented surface. The History entry matches the neighboring management actions. Desktop range swipes start in noninteractive statistics content; phone statistics switch ranges only through the segmented control. The poster deck supports swiping, keyboard navigation and explicit progress buttons. A tap on reading space never pages. Keep the modal focus and exit lifecycle through dismissal.
- A Host whose snapshot carries `capabilities.account_history` offers This account beside This device in the statistics sheet; a Remote never does. Signed out, the sheet is the plain device report and only the help behind its title says how to see an account; an expired sign-in is not signed out and keeps the choice with its reason. `static/play-stats.js` owns both. The sheet opens on the account when it can be read, or else on this device with the reason; This account stays selectable and then shows only that reason, without a request and never a zero. An account that could not be read when the sheet opened takes its place by itself once it can be, with a word to screen readers: once per opening, and never after the reader has chosen a scope or range or slid or scrolled the cards. The two scopes overlap and are never added together. On a phone the scope takes one row, the period and the singer pill another, so that the five cards need no scrolling of their own at 360×740. There the note is the help behind the title, and the sheet itself keeps one short line only while records are being restored or deleted, the identity is in conflict or sync fails. The note says that only plays recorded after signing in are included, when the account last synced and what is still to be sent, and names the 10,000-play limit and unfinished deletions. A reply is shown only while both of its revisions equal the snapshot's. A changed `access_revision` removes cards, names and the filter at once; a changed `account_revision` reads again and does the same first while records are being deleted. Other changes keep the cards, the reader's place and focus until the successors are read; a read of more than a second says so. A deletion or clearing sent by this page hides the account at once, before any snapshot tells of it. A refused read clears the cards, fetches the snapshot once and is never repeated with an outdated mark. Sessions cannot be counted for an account and say so. A song without a known name shows its BV id at once; the sheet then asks `/api/stats/song-display` for the names on its cards, one question at a time, never two within a second and no sooner than the Host says, and repeats only what the Host still calls pending. Names, uploader and cover change in place: the cards, focus and scroll position stay. A refused list is never sent again: the records are read once more, only another ranking is asked about, and a second refusal ends the questions. An answer for other revisions, another filter or a closed sheet is dropped, and a cover that does not load gives way to the drawn one.
- Settings group fill is white in the light theme and slightly brighter than the enclosing surface in dark/blue themes, using the unaccented settings-group token. Language/theme segmented controls use the shared segmented background, visibly distinct from that fill.

### 5.6 Panel geometry, positioning and spacing

- The panel container owns outer padding; first/last content blocks add no redundant padding/margins. Hidden status, actions and content must not reserve layout tracks or gaps.
- Gacha scope tabs start `--panel-header-content-gap: 12px` below the dialog header, separately from their following content gap. Keep that spacing with the panel/shared owner. Enabled tabs use the pointer cursor; disabled tabs use the unavailable cursor, retaining selected/focus semantics and the existing list scroll owner.
- On a phone the title, its divider, tabs, fields and cards of a page end at one edge. A large dialog ends 14px from both sides of the screen, the statistics 8px. This holds on both clients: compare where parts end against their neighbours, not only the parts themselves.
- Dialog titles use 18px/24px typography and at least a 32px title row. Retain 20px title/side insets; header actions align with the first-line center, not the center of a wrapped title block.
- Below that row the content starts after `--panel-header-content-gap`, on touch as with a mouse: a help target reaches beyond the title without making the row taller. Body and footer stand at most 24px apart, with no divider and no room left for one, and the last control ends at the panel's inset. The label of a field with help is as high as its text, 12px from the fields above and below it. `tests/card_room_browser.test.mjs` measures the insets, the title's distance and the largest blank of the dialogs; name a new one there.
- A dismissible dialog has one close icon inside its upper-right corner. Close and neighboring header actions share the ordinary secondary background token, not a separate palette.
- Compare rendered top/right action bounds, including border and title-centering offset. The current 20px inset and -4px offset put action backgrounds 16px from both inner edges. Move adjacent actions as one group and preserve their gaps/touch areas; the rule also applies to absolute close icons.
- Host confirmations cap their border-box width at 440px and the viewport. Host export keeps its 420px exception, stacked fields and two actions on one row with compact inline padding. Verify Chinese, English and Japanese at 320px. Avoid fixed aspect ratios for translated prose.
- Host top management menus and hover QR annotations right-align to their trigger, then clamp to a 12px viewport inset. Measure border-box layout size independently of animated transforms and retain coordinates during exit motion.
- Host phone access, Cast devices and runtime-settings menus are mutually exclusive and dismiss on outside click/Escape. Scan/Manage opened from the Cast devices menu replaces it and brings it back on closing, so a new connection and its switch are in view. Phone access has no close button or reserved close-button clearance.
- Only the explicit window button and native drag region own maximize. Topbar menus must leave double-clicks available for ordinary text interaction.
- The full phone access menu has the title rows of the Remote's menu: a 36px picture, accented while somebody is connected or a room is open, the 16px bold title with its help, the state in quiet 14/20 text at the right (danger color for a failure) and, for the public section, the chevron. The picture keeps the menu's inset (`--panel-inset`: 20px, 14px on Android and iOS) on every side and 12px to what follows. The hover preview takes the same rows, so that its QR code does not move. The App hint is static except for its help button. Permit selection of editable fields, real URLs, the applied password value and copyable diagnostics. Preserve the shared read-only cards.
- Opening the Cast devices menu may refresh display discovery, but numbered identifier windows appear only after an explicit Identify display action. Keep its button disabled and busy until the native invocation finishes closing those windows; do not restore it with a separate frontend timer. The numbered map above the list uses actual display geometry, underlines the Host and shares the list's real IDs, disabled guards and selection command. Keep the list alone for missing, mirrored, overlapping, invalid or undersized geometry.
- Info bubbles choose above/below from measured space and stay inside the viewport. Their transition is 120ms opacity plus 3px slide in both directions; retain the anchor/node through exit. Break long translated clauses deliberately, never split URLs or numbers mechanically. Hidden help must not enlarge panels or cause horizontal scrolling on focus.
- Remote top-menu rows are alike: a 36px picture, a 16px bold title, a state only for phone access (how this phone is connected) and casting, and a chevron. The casting picture is accented while a device is connected. Order: phone access, casting, appearance. Offline and failed casting use the danger color; the usual states, connected and reconnecting included, stay muted. A lost connection shows Reconnect under that row, without opening it. Dividers start under the titles. Collapsed-section rows have equal occupied height. Balance visible edge insets around text, icons and corners; do not use negative margins or overlap targets. Expanded sections retain ordinary bottom padding.
- Remote playback sheet slides up. The visible fixed box bounds its panel, so the header and Collapse never leave the screen, including in browsers without `dvh`. Casting status and settings belong to the top menu's casting group; the sheet adds one line only while output is held, pending or failing. Landscape is a complete 18px rounded card inset beyond safe areas on every side. Narrow portrait extends the background into the bottom safe area, with controls above it; retain rounded bottom corners there, or square corners when meeting a screen edge with no bottom inset. Two-column sheets give each column its own vertical scroll and gesture ownership. A fitting song/transport column stays fixed and supports drag-to-collapse; actual overflow retains native scrolling, including at the top edge. Never clip content merely to force a fit.
- Desktop tool rail is 80px wide with 64px square targets and 14px corners. Labels use 12px/14px typography and their actual one/two-line height, fitting four Chinese characters per line. Center the 24px icon and label as a group with a 4px gap and a 1px upward optical bias; selected icons use accent-colored filled silhouettes with transparent cutouts, and the square target uses the shared theme-aware accent-soft fill without an additional outline. Selected fills retain the original outer stroke footprint. The selected queue retains its accent-colored outline and normal stroke weight with a slightly longer first line and shorter second line for staggered ends. History keeps the same 4:00 hands in both states; selection rotates only its outer arrow 30 degrees counterclockwise around the center. Session-user icons align each body apex with its head center in both outline and filled states. Filled silhouettes keep both heads as complete circles; only overlapping bodies use a transparent gap matching the outline width. Keep glyph visual weight balanced, theme contrast and visible keyboard focus.

### 5.7 Dividers, headings and messages

- Dividers separate visible groups/rows only. Hidden platform-specific rows must not leave a rule before the first visible row.
- Semantic title/content separators remain visible and align with the heading's actual responsive text inset. They do not depend on scroll position. Do not add scroll-edge rules to headers/footers.
- Playback-settings dividers align with the content inset, never the enclosing card edge. Remote's settings card owns 14px inline padding; sections add no second inline padding. Preserve control geometry and vertical spacing.
- Bilingual pairs describe the same feature. Chinese/Japanese use its full English title as eyebrow; English uses the corresponding Chinese title. Host/Remote and dynamic headings remain equivalent. Compact navigation labels do not supply full section headings; playback status and individual control labels are not bilingual pairs. On phones, the Host and the Remote alike, the title comes first and the small line below it; the desktop has the small line above. The heads of the three Remote cards are one part: title 22/28, small line 2px below, divider 10px below that, content after 12px.
- Settings groups use single-language 16px subheadings.
- Browse loading, selection hints and empty results use one plain centered muted 14/20 status block with 8px vertical padding and no filled card. Place it directly below relevant controls/content, at the start of the list region, never at the bottom of a tall Host panel or duplicated in a footer. Remote may naturally end below it because its panel shrinks to content.
- A first search page still pending after 320ms shows four card outlines in the results' own grid (shared `BilikaraBrowseSearch.wait`, Host and Remote), beside a pager viewport when one exists. Only the first outline carries short sound bars, which stay still under reduced motion. Replies, errors and cancellation remove the outlines; appended pages and grids that keep earlier results never show them.
- Put explanatory guidance in the shared heading-adjacent info button by default. Keep essential prerequisites, actionable status/errors and short text that does not affect layout visible. Phone Host page titles use one 80px toolbar on Android/iOS: a shared 28px title axis and restored localized 12px/16px subtitles below it; a narrow subtitle may ellipsize without losing its DOM text. The single-line Playback brand centers vertically with its action row; other sections retain the shared title/subtitle axes. First-level panels are transparent and unframed; contextual tabs and list content use the reclaimed page area. Queue/history tabs retain at least 12px before the first song, while song rows meet at their divider with as much room above the title as below the last line of the row before. Toolbar actions match the home dual-screen/phone-access height and vertical alignment only; retain translated text labels, content widths and existing role-specific shapes. Desktop and Remote keep both lines of a heading. Phone Settings has the page title and subtitle on the same axes, 12px after a 44px square Back with an SVG chevron and an accessible name; the square matches the other toolbar buttons. Audit controls by role: compact tools and login status actions retain their compact visual geometry on every platform; touch input uses the separate targets in §5.3.
- Session-user guidance appears only in the empty list state; populated lists do not keep an instructional message or help button. The empty-session prerequisite uses the same bold accent as Request, with regular muted editing guidance directly below.
- Preserve actionable errors through their existing error/toast owner. Empty display-list guidance uses bold accent text without a message-card background.
- `static/login-messages.js` words the Bilibili login and the known start-up warnings of the Host by whole sentences and leaves an unlisted one as the Host wrote it. A new sentence in the Rust login code fails `tests/login_messages.test.mjs` until it is worded there or listed as never shown.
- If an action's busy label already expresses checking/channel changes, do not duplicate that status in a message. Retain failures and completed outcomes.

### 5.8 Request navigation, search and list layout

- Host/Remote request navigation shares `static/request-tabs.css` typography, states, spacing and colors. Wide Host can keep primary/secondary rows; portrait uses the approved compact contextual row and back action.
- Host Quick, Search, Discover and Sources share Quick's responsive panel axis throughout landscape widths. Align the first control below equally sized title/tab tracks; do not stack header bottom padding and content top padding.
- Quick Request starts on the shared control axis. Keep the plain requester, URL and two text actions in their original order.
- Ordinary request contextual TopSlots (the whole bar, including the search toggle) share the query/source form's outer axis and ordinary control height. `static/request-tabs.css` owns `--request-top-content-gap: 12px` from the TopSlot bottom to the first card, including `--request-content-paint-inset: 2px` inside the grid. Apply it across Host/Remote search, contextual discovery, source lists and details. Keep header hover paint room outside this measured gap without shifting the TopSlot; non-scrolling detail wrappers must pass that paint through to the outer inset, while result lists retain their own scroll clipping. Visible status/notice rows may expand the space; empty ones leave no track or gap. Apply Sources' additional top spacing at the TopSlot, preserving its separate 8px list-to-tools gap.
- Category cover strips retain their approved geometry and scrolling cues: Host 74px covers (64px at widths up to 760px), Remote 64px, with existing platform padding/scrollbar behavior. Their total TopSlot height is a content-role exception, but its lower edge to the first card still uses the shared 12px gap. Only the existing phone text-button strip uses the ordinary 44px control track; do not shrink cover strips or hide desktop scrollbars to force equal heights. Entering or switching a category scrolls only the strip, once, to show the selected cover with a fully readable neighbour when both fit (instant under reduced motion); later renders of the same category restore the reader's own horizontal position, and reader input ends a reveal in progress where it stopped.
- Desktop name/artist browsing retains its persistent alphabet filter as independent navigation above the contextual TopSlot; do not hide or collapse it for geometric alignment. Exclude that alphabet block from TopSlot equal-height and cross-page y comparisons. Still measure the full sequence through its following TopSlot: the TopSlot's lower edge to the first card uses the same 12px gap. Native/Remote contextual levels retain the ordinary cross-page x/y/width/height comparisons.
- Host rail hover uses the selected icon's theme color. Random-song covers keep a stable 16:9 geometry independent of title length and artwork dimensions.
- Primary searches use the shared magnifier, busy spinner and translated accessible label. Host submits use the Host control height.
- Contextual search keeps its right-hand toggle stationary: magnifier collapsed, X expanded. Keep a separate submit magnifier inside the input's right edge and support Enter. The input clear action edits the draft; close exits contextual search and restores unfiltered results when necessary. Preserve focus-on-open, guards and accessible labels across Host/local/public Remote.
- A search action beside a horizontal card strip centers on the card track, excluding padding and scrollbar from the center calculation.
- Host song-result grids (search/category/name/artist) and large category covers share a 200px `--request-song-card-min-inline-size` by default. Within an already admitted `data-host-columns="two"` workspace, the minimum may yield toward 178px to admit two cards only when the actual grid width fits both cards plus `--request-song-grid-gap`. Wide grid tracks retain 200px; insufficient width retains one column. Use the shared measured two-column admission and actual grid columns, never a device name or 1180px viewport threshold. Add columns before cards become oversized; scale category-cover titles to the card. Name/artist entry cards instead reuse compact UP/favorites widths, surface, typography and feedback.
- SongGrid (song results and large category covers) defaults to `--request-song-grid-gap: 8px`; CompactGrid (UP/favorites and name/artist entries) defaults to `--request-compact-grid-gap: 10px`. Native Android/iOS Hosts, including tablets, portrait Host and Remote retain these values. `static/ui-surfaces.css` owns both tokens and all scoped values; client sheets only reference them.
- Desktop Host retains its approved spacing through scoped token values: songs use 10px; category covers use 16px, or 12px at widths up to 760px; 220px tag grids use 12px, while the workspace's 104px compact entries retain 10px. This scope excludes portrait Host, Remote and `data-host-platform="android"`/`"ios"`; an unmarked Web Host counts as desktop. Platform markers select the desktop exception, not viewport width. Grid columns and the 200px default admission remain unchanged.
- Remote queue order badges own a 44px square drag/tap target without a separate grip column. A tap opens the shared localized help bubble; movement of at least 6px begins dragging, with no long-press delay. Keep small pointer jitter as a tap, suppress post-drag help clicks, and cancel interrupted gestures without committing a reorder.
- Session-user lists retain their tag sizes and vertical scrolling in normal, selection and rename modes. Keep rename, multi-select and trash tools outside the scroll track; rename and multi-select are mutually exclusive. Selection replaces only number badges with native checkboxes. Batch dragging preserves roster order within the selection; normal-mode touch dragging starts after a 350ms hold anywhere on the tag, so that the list stays scrollable; in selection mode the checkbox only selects and the rest of the tag drags the selected group. The fixed trash slot owns drag hit-testing; its enlarged icon and snapshots must not interrupt drag feedback. Anchored rename editors use shared floating-panel geometry, ordinary fields/actions and keyboard focus management.
- Reserve space inside the user-list scroll region for selection outlines and before/after insertion marks, including the first item. Desktop and touch drag previews retain the source tag's dimensions and editing-mode styles; touch previews follow the pointer with translucent fill. Source selection retains keyboard access without Alt-arrow reorder shortcuts; Session Users retain their existing name-focused Alt-arrow handling in `session-user-editor.js`. Do not infer identical deletion or keyboard behavior from their shared tool visuals. Trash help uses the shared animated tooltip and remains keyboard-accessible when deletion is disabled.
- Visible app-owned page scrollbars stay within the intersection of the actual scrollable content viewport and the area below fixed top controls and above the bottom dock. A resident pager or editing footer further bounds its list viewport. Size ordinary scroll owners at these edges so their system indicators follow the same bounds. iOS native-dock underlap is the explicit exception: real content extends behind the bar while its scoped, noninteractive transient indicator remains in that intersection. The fallback and paged/editing owners keep system indicators and bounded content.
- Scroll regions reserve scrollbar space only when actually scrolling. Native scrollbar width participates in layout; never apply unconditional `scrollbar-gutter: stable`. Use the queue's conditional overflow handling as the pattern. Announcement content uses `overflow-y: auto` with `scrollbar-gutter: auto`, letting native classic scrollbars reserve width only on overflow.
- Bounded name/artist, history and source lists, and bounded request result-page viewports, add a 4px content gap only while scrolling. On phones they add none, because the indicator shows only while the page moves: the cards end where the fields above and the pager below them end. Result pagination's existing ResizeObserver checks overflow at the uninset content width, so aspect-ratio card reflow cannot feed back into the inset decision; the inset must preserve page capacity, pager geometry and hit targets. Name/artist grids retain 2px vertical paint room so first-row Host hover lift is not clipped. Remote request and queue/history lists use document scrolling without bounded nested scrollports or list-owned scrollbar gaps. Queue dragging scrolls the document near the visible list edges above the playback dock; retain the document's trailing space so the last item clears the dock. Observe content/size changes, not playback ticks.
- Phone Queue/History and portrait My/Settings put their 14px side insets inside full-width scrollports, keeping the scroll indicator at the page edge (system by default; the scoped transient indicator for native iOS dock underlap). My/Settings retain moving-boundary underlay clipping, resident My controls, visibility/inert ownership and My's saved scroll offset. Queue keeps the natural-height current song above the pending scrollport while a complete pending card fits. With the current song hidden or absent, the pending list uses the full remaining track without an empty current-song track or inter-track gap. If that card cannot fit on a short or enlarged-text viewport, the bounded list stage scrolls current and pending songs together. Resize/content measurements select the owner, preserve scroll position and restore the split layout when space returns; cards, gaps and hit targets retain their geometry.
- Ordinary song/source lists keep bottom and side insets equal. Host result totals appear only in administrator mode, with a reserved footer track and at least 16px bottom clearance.
- Every visible Host/Remote result pager uses the shared 52px outer slot, including 4px above and below its 44px controls; do not stack list bottom padding onto it. Same-layout Host pagers share their bottom anchor and dock clearance, including category home and pages with optional source tools. Remote retains document scrolling, with the shared result-pagination policy limiting song pages to 6 cards and compact/category pages to 12 entries with responsive columns. These are document-flow budgets, not native panel-height fits. Preserve the page across unrelated updates.
- Bounded Host pagination belongs to the panel frame: keep it at the bottom, outside the internally scrolling content, with no overlap from editing tools. The result pager owns capacity from the first committed page: measure an unpainted real card at the actual grid width, reserve the final footer, and wait while the panel is hidden, inert or inactive. A visible panel with zero or insufficient height still displays one page using its measured columns and configured minimum rows (at least one), rather than waiting indefinitely or using a caller-supplied item count. Empty loading and refresh retain the last fitted capacity. Fit page capacity to complete rows at the actual available width/height, minimizing scrolling while retaining it for a row that cannot fit or temporary editing overlays. Observe content/size/font changes and coalesce layout work; resizing preserves the previous visible anchor and selections. Fit cache keys include the measured card border-box height, available height, grid spacing, minimum rows and scroll-owner policy. Hiding a page releases its observed card and clears fit geometry; re-entry remeasures the current layout through the existing render/observer lifecycle, without polling. Do not apply native panel pagination to Remote's document flow.
- Source actions retain the approved 52px trash slot, including its 1.15 drag-over enlargement. Sources and Session Users share an 8px list-to-tools gap on every platform. The 52px action slot and 52px pager slot have no additional gap: their 4px inner clearances preserve 8px between visible controls. When at least one complete row and the footer fit, hidden tools collapse without moving the pager's bottom anchor; use whole-panel scrolling only when that bounded baseline cannot fit the row. A source page filled by paged content changes source tabs by direct tab activation. The pager owns all allocated space above its footer, including the remainder of a short page. Footer controls retain their own hit areas.

### 5.9 Request-card geometry and text overflow

- Request source/name/artist, category and song cards share 16px inner corners across clients; ordinary form controls use their separate 14px rule. Preserve outer panel radii and spacing. Align nested/peer corner centers along a horizontal or vertical axis when practical; exact shared centers must not make approved shapes nearly square or reduce text clearance. Edge-flush covers use card clipping; circles, pills and detached controls retain their own shapes.
- Text entries share a 72px height, 10px padding, 32px two-line title area (14px/16px, weight 700), 2px title-to-metadata gap and 16px metadata line (12px/16px).
- Avatars are 24px, inset 10px from inner bottom/right edges. The first title line uses full width; the second line and metadata reserve 32px with an avatar, keeping at least 8px clear. Do not shrink the first line to enforce concentric corners.
- Metadata stays on one line and ellipsizes when needed, preserving complete DOM text for accessibility.
- UP text badges use the shared song-detail stylesheet across Host/Remote search, details and playback. Center their boxes without client-specific transforms or margins; wrapped owner names keep the badge aligned with the first line.
- Leave vertical ink room for emoji/diacritics without changing the 16px baseline rhythm, card height or metadata position. Keep horizontal clipping.
- Text longer than two lines scrolls within the second line. Short titles stay still; offscreen/hidden-page titles pause. Measure content/size/font changes, not timers. Reduced motion uses manual horizontal scrolling.
- Scrolling titles with overflow greater than one visible line width loop continuously to the left; smaller overflow retains back-and-forth motion. Reuse the shared motion helper across playback and request cards, hide the visual repeat from accessibility, and keep unchanged measurements from restarting the loop.
- Song covers keep 16:9 media, 10px text insets and a 40px two-line title (14px/20px). Equal-width peers share a nonshrinking cover and a fixed 16px metadata row, including missing-owner entries, so their complete card heights and title positions align. Keep the existing long-title behavior; do not truncate more text to equalize heights. Remote category labels may wrap to two lines within the fixed 16:9 cover. Preserve source-card widths/pagination; floating-panel radius is not an inline-card rule.
- Queued sources absent from the library appear first as equal-sized dashed placeholders, showing “等待拉取” or the fetching spinner until refreshed data replaces them. Confirmation says “已加入拉取队列”, not “增量拉取”.
- Queued favorites use the confirmed folder name from the authoritative shared queue on all clients. Numeric ID is only a fallback when no title exists; browser-local memory is insufficient.

### 5.10 Playback and selection

- Normal iPhone pages may remain portrait; player fullscreen must permit landscape and restore the previous policy. Preserve visible localized mobile page headings. Do not add a second custom video transport overlay; iOS single-screen playback uses the system video overlay after deliberate interaction, including fullscreen; the application transport also serves the opt-in iOS native engine, which has no system video overlay. Its single-screen picture toggles the overlay on tap, toggles playback on double tap, and seeks by 15 seconds on release of a horizontal swipe. The overlay hides after five idle seconds. Fullscreen is available while the selected item caches. Request no fullscreen/PiP via element hints and report WK enforcement limitations.
- Ordinary iOS dialogs retain the native dock's visibility and reserved height while blocking its interaction and covering/dimming its surface. Fullscreen separately hides it. Native selection uses semantic theme tokens and versioned presentation updates, never an animated button's sampled color. Settings back interaction must follow the gesture continuously and support cancellation; a threshold-triggered click alone is insufficient. A native gesture driving DOM presentation must be described accurately, without claiming UIKit navigation-stack transitions.
- Disable page pinch/focus zoom only for the owned native Host/audience WebViews. Preserve system accessibility zoom, external login pages and browser Remote pinch zoom; Remote only drops double-tap zoom. Fixed UI labels suppress selection; inputs, user content, links and diagnostics retain copying.

- Single-screen fullscreen enters without native video controls and ignores incidental focus/hover from layout changes; deliberate pointer movement, touch/click or keyboard interaction can reveal the seekbar afterward. Keep controls and cursor available while scrubbing. The single-screen cursor hides after 1.8 seconds idle and restores on input/exit, independently of dual-screen listeners. Audience playback remains free of native video controls. Fullscreen QR/exit hover expansion requires actual pointer movement over the control and resets on exit, pointer leave, window blur and resize; touch retains explicit tap pinning.
- Right-center fullscreen/audience feedback uses compact vertical cards with an icon above a fully localized label/value, shared 18px floating surfaces and one outer blur per card. Use 32px icons and equal top/bottom content insets; keep icons and labels in the ordinary text color, accenting only the information value. Show confirmed volume/mute, effective audio/video delay/lock, key shift and explicit playback/seek/next operations; no user-edit cards (Host toasts own those). Ignore initial loads, song/session defaults, reorder and progress-only snapshots. Keep at most two recent visible categories in entry order, newer entries below earlier ones; same-category updates retain their slot and refresh expiry, while a new third category evicts the least recently updated category without a waiting queue. Each card expires independently. After the upper card finishes fading, move the lower card into its slot; a single card stays in that first slot. Passive cards retain the shared fill, outline and blur without external shadows that darken a neighboring card. Retain nodes/positions through 120ms opacity/3px entry/exit and movement, cancel exits on rapid reopening, expire two seconds after the latest actual adjustment and respect reduced motion. Keep cards inside the player/audience root, noninteractive and focus-neutral. Audience delivery uses the existing role/generation-checked master-state relay; replay/localization must not extend expiry or remount media.
- Remote transport fills its available column and stays next to the song summary without stretch space. Resizing between one/two columns preserves control nodes and keeps progress inside its column. Drawer sections use a single compact spacing owner while retaining 44px controls/help targets. The Remote listening switch uses the shared pill track and a fixed translated name in the ear-monitor header. Its own target runs the asynchronous engine action and reconciles checked/disabled state; the short live state aligns with the small compensation heading and long notices retain their own feedback. The native track select uses the shared pill shell. Preserve audio-gesture admission, busy/duplicate guards, saved compensation/track values and mounted nodes.
- Remote uses 44px seek/next and 48px play/pause circles on one center line. Part/setting controls are 44px; header actions are 32px.
- Playback-sheet collapse is an unfilled icon, centered when space permits and moving left only to avoid adjacent actions.
- Rating entry remains openable without pending/submitted labels so users can revisit drafts; enforce eligibility and async submission guards inside the dialog. Both clients keep one stable title/close → shared segmented tabs → content → actions/feedback order at every width; `request-tabs.css` owns the tab appearance and states.
- Saving a rating before its submission trigger updates the waiting score; Host and Remote keep it editable until sending/acceptance. Preserve unsaved edits across unrelated snapshots, bind them to the stable user/session/play identity, and show the saved score when submission becomes read-only.
- Remote progress thumbs appear on interaction or keyboard focus, keep their 44px input target, and restore range focus after a seek only while the user is still interacting there. Cancellation and closing must release scrubbing.
- Child dialogs opened from a song detail modal (including part selection) paint above that detail on Android/iOS. Cancel restores the same detail and request context.
- Audience transport heartbeats follow the presentation document/session lease independently of media readiness, cache waits and media events; stop them on inactive output/document retirement. Preserve the existing heartbeat deadline. A failed media-readiness candidate may retry only its current claimed program once real readiness is available, preserving the user gesture and media nodes. The start button is the last resort: see "Start without a press" in [docs/media-backend.md](docs/media-backend.md) for what recovers by itself, the bounded attempts and the cases that keep the press.
- Part pills keep their existing shapes. Overflow adds an expand action; expanded lists wrap natural-width pills, never force two columns. Labels wider than a row scroll, manually under reduced motion. Preserve expand nodes across progress-only updates and popup geometry through exit.
- Song titles fit fully within two lines; longer titles use one scrolling line (manual under reduced motion). Reserve vertical glyph paint room for descenders and exclude that padding when measuring wrapped line count. Cache progress replaces the uploader in its 20px line and restores it when ready; failure/retry affordances must not grow that line.
- Host console and audience transition lists reuse the Remote queue badge surface from `ui-surfaces.css`: gray for pending/downloading, green for ready, and a red SVG X for failure. Cache state belongs to each song's badge, without dashed/warning card or canvas outlines; cache-only updates retain row/media nodes and geometry. The transition primary uses the queue's SVG play glyph. The console uses one localized “Following request list” heading at the shared 24px Host title size, numbers the pending songs from 1 (including its primary row), as many as fit, hides the redundant subtitle and uses 16px outer card padding. Song titles, requester metadata and numbering retain their original container-responsive scale; retain the audience screen's separate viewing-distance scale.
- Keep the full-width following list at every stage size. The shared stage title owns the current song and singer. Omit the duplicate next preview and countdown on the console. Playback ambience adds real 16:9 covers where available on the console and supported Web transitions. Missing or failed artwork reserves no column. Web transitions keep the countdown and optional tinted backdrop. The up-next screen keeps the same share of the picture, 7%, free on every side. It lists as many songs as fit, up to eight, each on a card that grows with a title of two lines; one that does not fit whole is left out. For a sofa in a karaoke room its text is about 4.2% of the picture's height for the next song, 3.3% for the list and 2.8% for names and times. Native L2 cards follow the Audience page's layout and theme without covers; change the page, `cast_session/overlay/` and `tests/fixtures/cast_stage.json` together. Keep media nodes mounted.
- Selection dialogs use “选择分 P”, “视频画面（选一个）” and “音频轨道（至少选一个）”. Verify Chinese, English and Japanese at 360px; shorten/remove parentheses only if needed, retaining the full constraint in accessible help.

### 5.11 Access sharing and audience windows

- The Host sends every audience `master-state` envelope through `publish_presentation_output_state` (main window only); a loaded audience requests replay through `request_presentation_output_state` (controller only). Publish displayed changes even while idle. BroadcastChannel/localStorage are optional fast paths, never requirements for QR, room, theme or language delivery between WebViews.
- All desktop windows share one data store. Tauri ignores a configured window's `dataDirectory`: create Windows `main` in code (`"create": false`) with the same `runtime/webview` directory set on audience/identifier windows. Share `WINDOWS_WEBVIEW_BROWSER_ARGS` (wry defaults plus `--disable-direct-composition-video-overlays`) so hardware video overlays cannot cover audience exit/QR controls.
- Identifier windows initialize theme/language via a native-CSP-compatible external script and follow Host preferences while open.
- New-request notices derive from accepted queue additions and appear on both single-screen fullscreen and audience windows. Audience notices use the native master-state relay, retain an expiry time and deduplicate replay; progress-only updates, initial loads and song transitions must not announce a new request.
- All access QR cards share one 3px white frame; do not add a second SVG frame.
- The idle Host stage retains its local Remote QR on desktop, tablet and phone, with a full clickable URL including protocol through the shared external-link boundary. Phone uses a compact QR with the same room beside it as above and below it in the 16:9 frame. Phone and desktop use the ordinary rounded phone-access button to open the existing full menu; it briefly emphasizes the visible windowed or fullscreen trigger using motion preferences, places keyboard focus in the menu and restores its caller on Escape. It synchronizes expanded state with that menu and never creates a second QR/controller. Show this invitation only with no current/cache item and an empty queue. Reuse the existing QR/image nodes, address eligibility and retry lifecycle; unavailable addresses keep the idle guidance. Scope the spacious invitation grid to `.empty-state.is-idle` so non-fullscreen cache preparation keeps its summary and track/byte log compact. Stage-context grid rules must not override the dual-screen console header.
- In the full Host phone-access menu only, show the Playback connection icon and mobile app instructions as static text with a separate shared help button. The row stands last in the text column beside the QR code, below the two actions, each on one line. On a narrow phone the code gives up to 32px of its 160px to the column for that; only what is too long even beside 128px takes a row of its own below, the two actions together (`syncRemoteAccessRows`). Public password and lifetime use shared label and input tracks. The help of the public section also explains the lifetime: a button beside that field would share its touch target with the heading.
- Show the applied public-room password even while an unsaved replacement is edited. Full management menus alone use bold Local/Public scan instructions; their password label stays normal and muted.
- Compact dual-entry Host/fullscreen/audience cards and all Remote share cards omit scan/network/expansion help below QR codes. Local shows the complete clickable URL including protocol with the shared underline on every surface. Public shows muted normal “Room password” and bold accent password on one 12px line. Long passwords scroll horizontally without growing/clipping the panel. Preserve help in the full menu and Host local-only preview.
- Connection counts represent connected Remote devices, merge multiple tabs and exclude Host/audience windows. Full menus use translated labels, compact cards a people icon/count. The full menu's Local count aligns with the Public disclosure chevron's right edge, without reserving a nonexistent Local chevron. Compact counts align with each column's right content edge. Fullscreen headers must not inherit management-menu close-button clearance.

### 5.12 Export, announcements and updates

- Playlist export dialogs center in the usable viewport above the mobile dock, respect safe areas and keyboard bounds, and scroll internally in short windows. Mobile export uses the shared dim backdrop without page blur, locks background input/scroll and retains the visible inert dock; desktop retains its undimmed background. Keep small confirmations anchored to their actions.
- Stacked export selects have a visible shared theme-aware outline on both clients. Use one column at narrow widths; two only when translated labels/values fit. Export footer actions stay on one row at 320px; Remote uses equal columns, an 8px gap and 6px inline button padding. If the field already identifies image pagination, use compact options such as `200 per page` / `1ページ 200 曲`.
- Export dialogs on both clients show a range check directly below the range field: the song count and first two titles in Rust export order (chronological, equal times in snapshot order, missing times last), from the client snapshot. Archived sessions, absent from the snapshot, show none. CSV and image actions carry their glyphs from 400px on.
- Small icons beside action labels and headings use the shared `.ui-icon` mask definition in `ui-surfaces.css`, so busy labels and localization replacing the text cannot remove them; the glyph takes the control text color.
- The Cast devices button has no status dot and the size of its neighbors: its icon is one television whose picture is the state (`castOutputState()` in `app.js`). An outline is off, a dashed outline on its way, a filled screen in use; waves mean casting, the play sign an external screen, an exclamation mark a failure. Show one sign at a time; two do not read at 19px. The button's name says the state in words. The waves keep equal room to the left, below and above.
- One meaning has one drawing: back and disclosure chevrons, refresh, close, phone and history each reuse the same path on every page. A link chain means copying a link, not a screen. Switching to Remote shows a remote control with two arrows.
- In that menu title and text keep 4px in every language and on every input, also under a title of two lines: the help button reaches beyond its line without making it taller, and icon and switch stay with the first two lines.
- Announcements sit immediately before the update action in its action group, using the neutral Settings tool pill, including narrow wrapping and the touch target defined in §5.3.
- Update confirmation uses the shared 18px title, 14/20 body and 12px gap. Include a translated manual-download fallback with an actual GitHub Releases link opened through the Host external-browser boundary.
- Announcement windows separate the 18px window title from the article with an inset rule and 12px on either side. Article title is 16px; secondary type/date/version/deadline metadata is 12px, with 6px title-to-metadata and 12px before body. Do not stack body margins onto these gaps.
- Retain supplied deadlines independently of body text. Publication dates omit seconds; deadlines include minutes/timezone. Refresh/cache status follows article content in small accent text; empty status reserves no space. Keep multi-entry separation inside content, without extra padding after the last entry.

## 6. Change Discipline

- **Context Inspection**: Inspect the actual branch HEAD, remotes, `git status` and applicable nested instructions before editing. Preserve unrelated user/agent changes; do not assume an open PR, local comment or exported snapshot names the current source.
- **Minimal Changes**: Make the smallest coherent change necessary to accomplish the user request.
- **Repository Documentation**: Commit development guidelines, user instructions, and necessary established architecture, interface, behavior and maintenance contracts. Keep exploratory plans, investigation notes, implementation diaries, one-off validation results, screenshots, traces and engineering receipts in ignored `.tmp/` or another noncommitted evidence location. Extract durable decisions into the relevant guideline or usage document instead of committing the development narrative; retain reproducible verification instructions, but report run-specific outcomes separately.
- **README Screenshots**: Take them from a real Host with a real song; no test pictures, collages, arrows or retouching. Use Chinese and the light theme, one song, one set of requesters and one paused position in all pictures, and wait until every visible cover is decoded. Desktop, console and audience are 1920×1080 at scale 1, the Remote 440×956 CSS px at scale 3 (1320×2868), Android an ADB capture of 1080×2400 with its status bar; menus keep their real bounds. Show no login data, public address, room password or usable code. Check the page at 1440, 390 and 320px. An emulator or a simulated receiver is not device evidence; say so where it matters.
- **Synchronize Instructions With Code**: Changes to directories or entry commands, state ownership, platform capabilities/limits, persistence or permission boundaries, component ownership, or build/CI gates must update this `AGENTS.md` and the corresponding active guides in the same logical change. Verify their paths and commands against the implementation. Preserve clearly historical release/research references as history; do not overwrite them with current behavior or place temporary branch SHAs and test receipts in permanent guidance.
- **Product Name**: Use lowercase `bilikara` in user-facing text, window titles and documentation. Preserve established protocol headers, environment variables, public symbols and historical compatibility fixtures when their spelling is part of a contract.
- **Casting Names**: Name generic casting code (files, functions, ids, classes, tests, npm scripts, translation keys) `cast` or after what it does. Pure K is one receiver brand: use `purek` only for its QR codes, rooms, registration and authorization. Routes, snapshot and diagnostics fields, error codes and stored fields that already contain `purek` keep their names, because other versions read them.
- **Domain Boundaries**: Do not begin work on an unrelated business domain or migration area.
- **Behavior Preservation**: Preserve existing fallback behaviors and user-visible functionality unless explicitly directed to alter them.
- **Test Quality**: Never weaken, disable, or delete assertions to force a passing build.
- **Python Retirement**: Identify repository, CI, release-script and test consumers before removing legacy code. Keep useful source entry points, frozen references and compatibility coverage. Native build tooling must run without importing the Python application package; keep package layout, provenance/metadata validation and artifact verification unchanged.
- **Explicit UTF-8 for Repository Text**: Python code and tests reading repository JavaScript (especially files containing Chinese text), HTML, CSS, JSON, Markdown, or other UTF-8 source/assets must explicitly pass `encoding="utf-8"` to `Path.read_text()`, `Path.write_text()`, and text-mode `open()`. Text subprocess pipes carrying this content, including Node.js test harnesses, must also specify `encoding="utf-8"` in `subprocess.run()` / `Popen()`; `text=True` alone is insufficient. Never rely on the OS locale, Linux defaults, `PYTHONUTF8`, or a CI environment switch to make these operations portable: Windows may default to CP1252/GBK. Apply this rule to new and modified scripts/tests; do not fix decode failures by ignoring/replacing invalid bytes or weakening assertions.
- **Reviewability**: Each business-rule domain change should remain independently reviewable and revertible.
- **Git Hygiene**: Work within the existing user authorization. Isolated branches/worktrees and reversible local validation may support that work; do not reset or delete unrelated changes. Keep tags, release publication, merges and remote/history mutations within the authorized scope. Follow §6.2 for authorized branch updates; do not add repeated confirmation steps to an already authorized workflow.

### 6.1 Cross-platform construction and distribution

- **Native Paths and Manifest Keys**: Keep native filesystem paths separate from portable slash-separated manifest keys. Encode enumerated paths by validated components; do not reject legitimate Windows separators or reinterpret a literal POSIX backslash as a separator. Validate untrusted keys before joining: reject traversal, absolute/rooted paths, drive/UNC/device prefixes, alternate-stream syntax, disallowed roots and excluded payloads. Never sanitize an unsafe key into an accepted path. Apply containment and relative-link checks at copy/restore boundaries. Windows `canonicalize()` produces extended `\\?\` paths that external tools may reject: retain them for filesystem validation, and use relative generated include/output arguments under a validated owned cwd where supported, as the MSVC companion does. Do not globally strip prefixes or weaken containment to repair a tool invocation.
- **Argument Boundaries and Legal Fixtures**: Use native path APIs and subprocess argument arrays. Shell quoting is required at an existing shell boundary; JSON serialization is not shell escaping. Cover spaces, CJK and literal metacharacters without shell evaluation. Windows fixtures must use legal Windows filenames; keep POSIX-only quote/backslash filenames in separate tests. A simulated platform value on Linux is not Windows filesystem evidence.
- **Windows Batch Invocation**: `cmd.exe` uses different quoting from ordinary CRT programs. For a trusted, quoted batch command in Node tests, opt into `windowsVerbatimArguments` only for that invocation; retain default argument encoding for native binaries. Exercise the real batch file with Unicode, spaces and metacharacters from an unrelated cwd, keeping deadlines and owned-process cleanup. Do not fix escaped-quote failures with `shell: true` or by removing special-path coverage.
- **Filesystem Identity in Tests**: Compare existing paths through independent native filesystem canonicalization (for example, Node's `fs.realpathSync.native`). Windows short names such as `RUNNER~1` and extended long paths can identify the same directory; Node's JavaScript `realpathSync` can retain the short spelling. Before passing an existing DLL path from Bash to a Win32 loader, resolve it through native filesystem APIs: `LoadLibraryExW` requires backslashes even when filesystem existence checks accept mixed separators. Do not strip prefixes or lowercase strings to hide a wrong destination. Keep exact file contents, containment and unrelated-directory protection assertions.
- **Text, Binary Data and Newlines**: Use explicit UTF-8 for repository text, JSON, subprocess text and GitHub environment/output files; preserve binary payload bytes. Decode platform-defined streams in their actual encoding (for example, `cmd /u` emits UTF-16). Normalize CRLF/CR only at a documented text boundary, retaining exact expected content and missing/duplicate-marker rejection. Pin LF checkout for shell startup files where required. Do not use replacement decoding, locale overrides or relaxed assertions to conceal corruption.
- **Windows Compiler Selection**: Initialize the requested native MSVC host/target environment before the first Cargo or C build. Git Bash can prepend its GNU `link.exe` after inheriting Visual Studio's PATH; exporting PATH once through `GITHUB_ENV` is insufficient. Preserve `setup_msvc.ps1` and its `BASH_ENV` initializer so each noninteractive Bash process selects the corresponding MSVC tools. Verify actual tool resolution; do not substitute MinGW, change `/MD`, add unrelated flags or use a recording fixture as native-linker acceptance. Windows environment-variable names are case-insensitive even when enumeration preserves `Path` or `PathExt`; snapshots must retain that native lookup rule. POSIX names remain case-sensitive. After publishing a prepared tool through `GITHUB_PATH`, check discovery and execution in a fresh native consumer before expensive downstream builds.
- **Cargo and Rustup Context**: Invoke build/verification tools from the checkout or copied rebuild-kit root. `--manifest-path` does not select the working-directory hierarchy for Cargo configuration or rustup overrides. Shared recipe helpers must use a subshell so the caller retains its source cwd and EXIT-trap access to logs. Preserve explicit `RUSTUP_TOOLCHAIN`, `--locked`, host-native tool targets and product target/profile/feature distinctions. Select current binaries through Cargo metadata/compiler-artifact output, including `CARGO_TARGET_DIR`; do not glob for stale artifacts.
- **Output Ownership and Publication**: Validate generated cleanup destinations and source/cache/output overlap before recursive deletion. Never clean an installation, real `runtime/`, unrelated artifacts, the checkout or the entire Cargo target tree. Stage in small owned directories, invalidate stale completion markers after failed builds and publish metadata only after its binary/dependencies are valid. Preserve an existing valid output on preparation failure where the established contract supports it.
- **Archives, Links and Modes**: Verify pinned downloads before extraction or execution. Bound transfers/extraction and reject missing, ambiguous, linked or unsafe executable entries. Preserve accepted relative symlinks, executable modes and archive roots; a development copy that dereferences links is unsuitable for a signed final bundle. Compare extracted and round-trip inventories, link targets, permissions and static bytes, not just filenames.
- **Dependency Closure and Layout**: Inspect actual machine type, imports/delay imports and loader paths. Keep system/API-set dependencies distinct from declared private libraries and permitted selected-toolchain redistributables; do not collect arbitrary DLLs/libraries from PATH. Preserve executable naming/case, the single vendor tree, Host/updater locations, manifests and source/license/rebuild materials. Exclude user data, Python runtime/FFI payloads and private test executables from native products.
- **macOS Sealing**: Preserve framework loader paths, resource/code separation, plist fields, relative vendor links and the accepted nested-code signing order. Honor existing identity, entitlement, requirement and flag handling; verify signatures and archive round trips natively. Make no bundle mutation after its final seal. Ad-hoc signing is not notarization, and foreign-platform fixtures do not qualify macOS signing.
- **Processes and Error Propagation**: Bound child output and deadlines, preserve nonzero exits and clean owned process trees. Large Node programs should use files/stdin rather than exceed platform command-line limits with `-e`. Shell recipes must propagate configure/compiler/collector failures through pipelines and keep machine-readable `GITHUB_OUTPUT` values separate from logs. Diagnose races, watcher limits and filesystem execution errors with controlled reproductions; do not hide them with blanket retries or longer timeouts.
- **Cache Semantics and Timing**: Inspect the actual key, hit/miss, restore/save timestamps and save result before explaining a slow run. OS/architecture, compiler/SDK, flags, recipe and profile/feature distinctions legitimately separate caches; concurrent cold runs may both start before the first successful save. History-only SHA changes must not invalidate the C-library cache. Keep that cache upstream-only and independent of application/Runtime/companion edits; rebuild downstream outputs after restore. Validate hashes, modes, links, schema, target and key before mutating a restore destination. Do not rotate keys or broaden cache contents merely to obtain a hit.
- **Android Corresponding Source**: A Release containing Android libav requires the six platform packages plus the same-run, same-commit Android source-kit artifact. Publish its original ZIP beside the APK, verify the source filename in `libav-source.txt` and SHA-256 in `build-info.json`, and include it in release checksums, metadata and R2 readback gates.
- **CI Inputs and Evidence**: Install pinned host tools and native compiler prerequisites before their first consumer; place required real-library checks after the prefix is prepared/exported. Explicitly required missing or invalid inputs must fail, while an optional local skip must state its reason. Keep strict Source/native gates and supported platform matrices. Separate fixture, local native, remote CI, extracted-package/signature and physical GUI/device evidence; none substitutes for the others, and a pushed commit is not release acceptance.
- **Dependency Updates**: Prefer recent stable dependencies and commit reproducible lockfiles. Validate changed development, browser and packaging paths with their matching tools; reinstall Playwright browsers after updating its test client. Diagnose automation-client defects separately from product WebViews. Keep media/tool integrity pins until an explicitly validated update; do not use unbounded `latest` acquisition in product preparation.

### 6.2 Commit organization and repository flow

Group changes with the same purpose into one commit. Amend fixes to that work
instead of accumulating follow-up fix commits; keep independent features in
separate commits. When the user has authorized rewriting the published work
branch, preserve unrelated history and use `--force-with-lease` with the exact
previous branch SHA. After rewriting or exporting a snapshot, run the required
CI and Bundle gates against the resulting commit, and report that exact SHA.

Keep private development in `VZRXS/bilikara-next` on the authorized source
branch; keep private CI disabled. When rebuilding approved work on current
main, retain the previous branch as a recovery reference and validate the
rebuild in an isolated branch before updating main. Export the
reviewed source to the authorized temporary branch in public `VZRXS/bilikara`
for Full CI and Bundle, preserving unrelated public history and changes.
Verify product source equivalence between the source tree and exported tree;
do not rely only on a commit message. Public-only workflow wrappers are an
explicit exception, not product changes to copy back into private.

Inspect the actual public workflows before dispatch. If that snapshot has
`ci-bundle.yml`, it is a public-only convenience wrapper; private does not need
it. The canonical CI/Bundle workflows and `docs/ci.md` remain the gate owners.
Declare `BILIKARA_SOURCE_COMMIT` as the final private source's full lowercase
40-character SHA in each wrapping build job, including optional iOS signing;
retain the public checkout/run SHA separately. Refresh the declaration when
source changes, verify its packaged value, and never carry a stale wrapper SHA
forward. Temporary branches, run IDs and their SHAs belong in evidence rather
than this long-lived guide.

For an authorized rewrite, record the prior remote tip and retain a recoverable
backup/reference, then use the exact expected SHA form
`--force-with-lease=refs/heads/<branch>:<previous-remote-sha>` for that branch.
If the remote moved, inspect/reconcile the intervening work instead of weakening
the lease or forcing blindly. Never rewrite unrelated user history. If a
restricted environment only permits intermediate web commits, record them and
supply the concrete Linux handoff to consolidate each logical change; do not
claim the desired history is already achieved. Rerun the required gates on the
final resulting/exported commit after history cleanup.

## 7. Validation standards and environment boundaries

Use targeted checks while developing. Cross-layer or release readiness requires
the applicable full platform, package and device gates; a narrow green command
is not their replacement. Documentation-only work can validate its references
and documentation lane without manufacturing unrelated runtime results.
Keep exact commands, failures, skips, logs, artifact hashes and tested SHAs in
noncommitted evidence. A required input that is missing is blocked, an
unexecuted check is not tested, and a failed check remains failed.

### 7.1 Local environment and reproducible tools

Before builds/tests, read and source `.tmp/local-build-env.sh` when present.
Use `.tmp/local-build-run.sh` when provided to retain CPU/priority limits.
Honor the user's storage choice for sources, caches, temporary files and
subprocesses; do not move work to another disk for speed or relocate shared
credentials/tool settings. These machine-specific files stay ignored.

Use Node 24+, `npm ci`, the checked-in Rust toolchain, lockfiles and matching
Playwright browsers. Native browser tests require the actual Host fixture and
relevant FFmpeg/media/system libraries. Preparation can happen on Linux;
FFmpeg used to generate fixture media is not a product dependency. Resolve
current Cargo compiler artifacts or the exact prepared fixture manifest,
including target, profile and feature set. Do not silently reuse a prior
binary after source changes. Keep `CARGO_TARGET_DIR` and fixture overrides
explicit in evidence; do not overwrite another concurrent run's artifacts.

Linux may be the only local environment. Use the configured public Actions
Apple runner for full iOS/macOS SDK checks and packaging; do not make a local
Mac a prerequisite for completing Linux-editable work. A Linux Rust cross-target
check or partial UIKit harness is useful evidence but is not an Apple SDK link,
archive, signature, simulator run or iPhone/iPad test. The iOS wrapper
`scripts/ios.mjs` deliberately fails outside macOS; preserve that check.

### 7.2 Select the real gate for the changed surface

`package.json`, `scripts/ci_tests.mjs`, `.github/actions/desktop-checks/`,
`.github/actions/mobile-checks/` and `docs/ci.md` own the executable selection
and prerequisites. The following are entry points, not permission to omit
another affected gate:

| Changed surface | Checks / required inputs |
| --- | --- |
| Rust domain / Runtime | `cargo fmt`, `cargo clippy --all-targets --locked -- -D warnings`, `cargo test --locked` for the affected crate; also Runtime `--features native-host` and the affected `portable-loudness` graph. Preserve default-feature, native and release distinctions. |
| Native construction / shell | xtask and `src-tauri` fmt/clippy/tests on their actual OS, `node scripts/ci_tests.mjs tooling`, native import/smoke and extracted-package checks. `npm run build` constructs the current desktop, not mobile. |
| Shared frontend / responsive UI | `npm run test:frontend`, affected real-Host browser tests on Chromium and WebKit, `test:host-experience`, `test:mobile-host`, Remote and media-output tests. CI de-duplicates these through its frontend/shared selectors. |
| Android Remote / WebView | `test:android-builtin-remote`, `test:android-webview`, JVM/Gradle checks and actual selected-NDK build/APK validation. Generated APK assets come from the maintained Remote asset list. Native instrumentation/device gates remain distinct. |
| iOS bridge / Remote / compatibility | `test:ios-bootstrap`, `test:ios-build`, `test:ios-signing`, `test:ios-fullscreen`, affected `ios_remote_mode_browser` / `ios_webview_compat_browser` / export/update tests and actual Rust bridge/target policy tests. Apple Actions runs `node scripts/ios.mjs check`; Bundle owns final framework/resource/plist/IPA checks. |
| Playback / timing | `test:media-core`, `test:ios-playback`, actual GStreamer/native/portable-loudness checks for the changed engine and the documented captured-output gates. A ready flag, element time or synthesized platform marker does not establish audible output or device sync. |
| Cast / ear monitoring | `test:cast-room`, `test:media-output`, `test:cast-ui`, `test:ear-companion`, `test:cast-output`, `test:cast-l1`, `test:cast-controller`, `test:cast-scan`, ear/transcode tests and affected real-companion Rust cases. Supply verified production/test companions and actual network prerequisites. Long composited casts and repeated operations: `node tests/run_cast_l2_endurance.mjs`, run by hand and never in CI. |
| Retained Python / FFI | Build both current release FFI libraries, then run `python deprecated/run_source.py -m unittest discover -s tests -v` with `BILIKARA_REQUIRE_RUST_LIB=1` and `BILIKARA_RUST_STRICT_EQUIVALENCE=1`; compile `deprecated/bilikara/` and its runner. Do not execute stale libraries or add new Python semantics to satisfy equivalence. |
| CSS/shared assets | `npm run prepare:webview83` when its source inputs change, `node scripts/build_webview83.mjs --check`, shared-owner/appearance tests and `test:remote-sync`. Do not hand-edit generated compatibility output. |
| Workflows / release tooling | `npm run test:auxiliary`, tooling selection and actionlint, then the real affected platform/package gates. Preserve plan/matrix, failure/skip accounting, artifact integrity and source-kit checks. |

Examples from the repository root after environment preparation:

```sh
cargo fmt --manifest-path rust/Cargo.toml --check
cargo clippy --manifest-path rust/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path rust/Cargo.toml --locked
cargo fmt --manifest-path rust-runtime/Cargo.toml --check
cargo clippy --manifest-path rust-runtime/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path rust-runtime/Cargo.toml --locked
cargo clippy --manifest-path rust-runtime/Cargo.toml --features native-host --all-targets --locked -- -D warnings
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked
cargo fmt --manifest-path xtask/Cargo.toml --check
cargo clippy --manifest-path xtask/Cargo.toml --all-targets --locked --target host-tuple -- -D warnings
cargo test --manifest-path xtask/Cargo.toml --locked --target host-tuple
node scripts/ci_tests.mjs tooling
npm run test:auxiliary
node scripts/build_webview83.mjs --check
git diff --check
```

For real libav/cast gates, use the verified prefix/companions through
`BILIKARA_TEST_LIBAV_COMPANION` and `BILIKARA_TEST_CAST_COMPANION`.
Keep ignored companion cases serial and validate the complete ignored-case
inventory through `scripts/ci_cast_session.sh`; an unexecuted ignored test is
not a pass. Android media tests also need the selected real NDK/cache through
`BILIKARA_TEST_ANDROID_NDK` and `BILIKARA_TEST_ANDROID_LIBAV_CACHE`.
Linux GStreamer live checks need real GStreamer/PulseAudio and their documented
opt-in environment; fixtures or recordings do not qualify native output.
Use the actual recipe and action, rather than copying a placeholder path.

The four shared CI shards are selected with
`node scripts/ci_tests.mjs shared --list --shard i/4`; enumerate all four and
verify their union when selection changes. Prepare each shard's exact variants
with the existing fixture helper. Do not remove an expensive test, ignore a
missing variant, relax geometry/ownership assertions, raise a deadline blindly
or turn a private-network failure into a loopback-only pass. Fix obsolete
fixtures to assert the approved actual behavior and keep a regression for the
underlying contract. Environment limitations and test assumptions must be
reported separately from product defects.

### 7.3 Full CI, Bundle, signing and physical acceptance

Full CI tests Linux, Windows, macOS, Android and iOS plus independent Linux
suites. CI Gate must validate the intended matrix and terminal job outcomes;
a cancelled or missing required job cannot count as success. Automatic docs or
eligible frontend plans do not qualify a source/platform change as Full CI.
Manual CI is Full. A temporary public branch may require explicit dispatch
because automatic push filters do not cover every branch name.

Bundle independently constructs/verifies the six configured packages:
Windows x64/ARM64, macOS ARM64/Intel, Android ARM64 and unsigned iOS ARM64.
Manual Bundle does not publish a release. Release retains its Full CI, six-target
artifact, Android corresponding-source and GitHub/R2 integrity gates. Read the
actual workflow when selecting target names or optional lanes.

Apple Actions provides the selected Xcode/SDK and pinned XcodeGen. iOS check,
unsigned device IPA, optional Ad Hoc signing, installation and device playback
are separate results. Keep the unsigned IPA available; an optional signed lane
uses only the real configured credentials/profile and retains validation and
cleanup. Do not substitute ad-hoc code signing for distribution credentials,
claim a simulator IPA is installable on an iPhone, or alter entitlements to
silence a missing capability. Native gestures, camera/pickers, actual receiver
output, network/route changes, background/lock-screen continuity, thermal and
long-session behavior require their documented device matrix.

## 8. Final-Report Requirements

When completing a task, agents must report:

1. **Files Changed**: Complete list of modified, added, or removed files.
2. **Architectural Classification**: Classification of any newly added or modified Python/Rust logic.
3. **Validation Commands Run**: Exact commands executed and their pass/fail status.
4. **Skipped / Unavailable Validation**: Any checks that were skipped along with exact technical reasons.
5. **Commit Details**: Commit SHA and message if a git commit was created.
6. **Push Status**: Whether any authorized push, merge or history rewrite occurred; identify the source branch/SHA and public validation branch/run SHA separately.
7. **Qualification Boundary**: Distinguish source/unit/browser, actual native SDK, package/signature and physical-device results. Report incomplete CI/Bundle or device gates explicitly, plus a concrete next action when the current environment cannot run them.

## 9. Frequently changed boundaries

Use `rg`/`rg --files` to find the actual caller and implementation; this map
identifies owners, not a complete inventory or a capability certificate.

| Boundary | Entry / owner |
| --- | --- |
| Rust state, snapshots and admission | `rust-runtime/src/app_state.rs`, `app_state/native_session.rs`, native Host API dispatch; mutation and generation/queue-version checks belong under AppState's serialized lock. |
| In-app Remote suspension | `app_state/native_session/remote_mode.rs`; Host-only lease/checkpoint/return hold. `static/ios-remote-mode.js` owns UI orchestration, not a parallel state authority. |
| Native HTTP/JSON and authentication | `rust-runtime/src/native_host/`, especially `api.rs` and `client.rs`; the shell supplies its private client and installed version. |
| Native media execution | `static/media-backend.js`, `static/native-playback.js`, `src-tauri/src/native_local_worker.rs`, platform sinks and Linux `media-engine/`; preserve exact program/artifact leases and retirement. |
| Cast and receiver transport | `native_host/cast_session/`, `dlna/`, `native_output/`, `cast_platform.rs`; device preferences live separately from `host-state.json`. |
| Cache / source media / DSP | Runtime cache/downloader/media services, platform companion recipes and pinned Signalsmith assets; no renderer-owned cache admission or product media-CLI fallback. |
| Playback statistics | `native_host/stats.rs` ranks this device's history; `stats/account.rs` and `app_state/account_history.rs` rank the account records that sync already keeps, for the Host's own page only. A read starts no sync request and writes nothing. `stats/account/titles.rs` looks up missing song names, only when that page asks, one video at a time. The contract is in `docs/user-sync.md` and `tests/fixtures/account_history.json`. |
| Exports / redaction | Runtime `playlist_export/`, `diagnostics.rs` and prepared native-client downloads; native Android/iOS document/share adapters only present/save the authorized output. |
| Updates | Runtime release policy / desktop installer / Android package verifier / `native_host/updates/ios_check.rs`; each platform retains its own installation capability boundary. |
| iOS setup and scene UI | `scripts/ios.mjs`, `scripts/ios-branding.mjs`, `Info.ios.plist`, `tauri.ios.conf.json`, `src-tauri/src/ios*.rs`; generated Xcode outputs are not durable inputs. |
| iOS trusted/isolated views | `ios_platform.rs`, `ios_bridge_policy.rs`, `ios_remote.rs`, `ios_remote_policy.rs`, `mobile_navigation.rs`; Host, peer Remote, login and Audience have separate rights. |
| Android setup and Remote | `gen/android/app/` Gradle/Kotlin/Java, `HostPlatform.kt`, `RemoteModeActivity.kt`, `RemoteTarget.kt`, `RemoteResume.kt`, `RemoteBuiltin.kt`, and `remote-builtin.gradle.kts`; keep process/lifecycle and network/resource isolation. |
| Shared layout / controls | `static/app.js`, `host-layout.js/.css`, `ui-surfaces.css`, `request-tabs.css`, `media-list.js`, `part-selector.js`; use the component ownership document for scoped exceptions. |
| Host/Remote/audience pages | `index.html`, `remote.html`, `controller.html` and their modules; shared public Remote assets use `scripts/sync_internet_remote_assets.ps1`. Tests/sync do not authorize production Worker deployment. |
| Compatibility selection | `ios-startup.js`, `webview-compat.js`, `webview-legacy.css`, Android admission and `scripts/build_webview83.mjs`; rendering adapters cannot grant native rights. |
| Build, CI and provenance | `xtask/`, native recipes, `scripts/ci_tests.mjs`, fixture preparation, `.github/actions/`, workflows and `scripts/source_commit.mjs`. |

The retained Source entry from the repository root is
`python deprecated/run_source.py -m bilikara`; `start_bilikara.sh` and the debug
wrappers forward to that runner. It accepts `-m unittest` and explicit Source
scripts such as `scripts/dev_smoke_test.py` without global `PYTHONPATH` setup.
It preserves the working directory and sets module discovery only for its own
process and children. The old modules live in `deprecated/bilikara/`: `server.py`
owns HTTP/SSE, `store.py` adapts Rust snapshots/persistence, `rust_backend.py`
owns FFI validation, and `cache.py` / `bilibili.py` retain Source adapters.
`ffmpeg_vendor.py` forwards its legacy import to the tooling verifier. Resource,
default data and FFI-library roots stay at the actual repository, not under
`deprecated/`. Keep standalone build/IPA/publication tools in their maintained
locations; do not revive a root package shim, retired launcher aliases,
PyInstaller/native Python payloads or former Python build/reference scripts.
