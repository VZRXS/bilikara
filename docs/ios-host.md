# bilikara iOS Host

The iOS app embeds the shared Rust `AppState` and `NativeHost` in the Tauri process
and shows the same Host page as the other platforms. It is built and checked in CI,
but it has not passed the [device checks](#device-checks). Opening the Host page,
compiling a target, signing an app and hearing a song are separate results. Keep the
evidence of a device run outside the Git checkout, tied to a commit, toolchain,
device, OS version and artifact hash.

This guide covers what is specific to iOS. Shared behavior is described in [shared
Host UI](shared-host-ui.md), [playback engines](media-backend.md),
[casting](cast-media-output.md) and [CI and Bundle](ci.md).

## Build and run

Use macOS with full Xcode, its selected command-line tools, and both the iPhoneOS and
iPhoneSimulator SDKs. Install the pinned Rust toolchain from `rust-toolchain.toml`,
Node 24+, XcodeGen and the locked npm dependencies:

```sh
npm ci
npm run ios:doctor
npm run ios:init
npm run ios:build:sim
npm run ios:dev -- --open
```

`ios:build:sim` builds for an Apple Silicon simulator without signing. On an Intel
Mac, use `node scripts/ios.mjs build --debug --target x86_64 --no-sign --ci`. Build
the simulator and the device in separate invocations.

`npm run ios:build:device` makes a signed ARM64 development build. Configure your own
signing team and provisioning in Xcode or `APPLE_DEVELOPMENT_TEAM` first; the
repository supplies no team or certificate. See [Tauri iOS
signing](https://v2.tauri.app/distribute/sign/ios/). Never publish development
credentials or private provisioning material.

Device builds also construct and embed the libav companion as
`BilikaraMedia.framework`. That needs GnuPG (`gpg` and `gpgv`); see the [iOS companion
recipe](../media-libav/REBUILD.md#ios-cast-companion-artifact-check). Simulator,
`ios:dev` and compile-only builds have no companion, so casting, the iOS native engine
and playback with a locked phone are unavailable there.

`scripts/ios.mjs` fails outside macOS. It passes the Apple sysroots to the QuickJS
bindgen as Cargo configuration, so they also apply when Xcode is opened separately,
and it keeps `--locked`. It does not download an SDK, disable TLS or build the desktop
backend. Development runs disable Tauri's development web server: the startup document
and the Host resources stay packaged and work without a PC.

`src-tauri/gen/apple/` is generated and ignored. Keep lasting configuration in
`src-tauri/tauri.ios.conf.json` and `src-tauri/Info.ios.plist`. The framework list in
the former is needed for the final native link, because a Rust static library's own
requirement does not reach it. Run `ios:init` again after changing it.

The deployment target is iOS 15.0. This is a build floor, not a support claim; see
[WebKit compatibility](#webkit-compatibility).

### App name and icons

`Info.ios.plist` fixes `CFBundleDisplayName` and `CFBundleName` to `bilikara`. The
identifier is `com.bilikara.app`. Do not change it to work around an installation or
storage error: it selects the data container and the signing identity.

`static/pic/icon.png` is the only icon source. Run `npm run ios:icons` after changing
it. The generator runs in a temporary directory and keeps only the iOS PNGs and a
receipt with source hashes in `src-tauri/icons/ios/`; desktop and Android icons are
not touched.

Tauri creates a default AppIcon catalog. The wrapper copies and verifies the branded
icons after initialization and before each development or build run, and fails when a
slot is missing or does not match. If you call the Tauri CLI directly, run
`node scripts/ios-branding.mjs prepare` after init and before building.

## CI, Bundle and signing

Full CI runs an iOS job on the `xcode-27` ARM64 runner. It tests the native Host,
checks the application crate against the iPhoneOS SDK with
`node scripts/ios.mjs check`, and runs the startup, build-entry and signing tests. It
does not link, export an IPA or load signing credentials.

Bundle builds the unsigned ARM64 device IPA (`--debug --no-sign`) with Xcode 27.1 and
a SHA-256-verified XcodeGen 2.46.0. It is part of the targets `All`, `Mobile` and
`iOS`. Before the upload it checks the name, bundle identity and icon pixels, the ATS
setting, the ARM64 device platform, the recorded source commit, the `AVFAudio` link,
the companion framework with its source kit, the cast sample, and that nothing is
signed. The Actions artifact also holds a build record and a checksum and expires
after seven days. The IPA needs a valid signature before it can be
installed. [Installing on iPhone and iPad](ios-install.md) names third-party tools for
that; what the app can do when signed through them is not verified. [CI and
Bundle](ci.md) describes how a Release publishes the same file.

### Optional Ad Hoc distribution

A manual Bundle with an iOS target can enable `ios_adhoc`. It adds a signed release
build for registered devices; the unsigned IPA is still built. Configure these
repository secrets with real Apple assets:

| Secret | Required content |
| --- | --- |
| `IOS_CERTIFICATE` | Base64 Apple Distribution `.p12`, including its private key. |
| `IOS_CERTIFICATE_PASSWORD` | Password for that P12. |
| `IOS_MOBILE_PROVISION` | Base64 iOS Ad Hoc provisioning profile for the bundle identifier and the registered test devices. |

```sh
gh workflow run bundle.yml --ref <branch> -f target=iOS -f ios_adhoc=true
```

The job accepts only manual branch builds in `VZRXS/bilikara` or
`VZRXS/bilikara-next`. Other jobs receive no iOS credentials. Missing, expired or
incompatible inputs fail; a local `codesign -` signature is never substituted. Tauri
imports the certificate into a temporary keychain and removes it. A final cleanup
removes only the provisioning copy of this run and keeps every profile that was
installed before.

`scripts/ios-signing.mjs` checks the profile's app identity, team, expiry,
distribution entitlement and device list before the build. Afterwards it checks the
exported IPA: embedded profile, signing certificate, entitlements, code seals, device
platform, ATS setting and companion. Receipts contain no device IDs and no certificate
or profile contents. The IPA itself contains the provisioning profile, as Apple
requires; its artifact expires after seven days and is not published. See [Apple's
profile
requirements](https://developer.apple.com/help/account/provisioning-profiles/create-an-ad-hoc-provisioning-profile/).

## Startup and trust boundary

`native_host::mobile` starts the Host once, during application setup. It opens the
existing checkpoint and one listener. A second attempt in the same process fails; page
reloads, returning to the app and status requests never start another Host.

Data lives in `Library/Application Support/<bundle identifier>` (Tauri's
`app_data_dir`): `host-state.json`, the settings files beside it, the media cache and
the logs. Files prepared for an export are in the app's cache directory. The media
cache is not yet excluded from backups, and no special file protection class is set.

Finished cache directories are published with `renamex_np` and `RENAME_EXCL`.
Publication fails if the destination exists in any form, including an empty directory
or a dangling link, and on file systems without this call. There is no overwrite and
no check-then-rename fallback.

The packaged `ios-startup.html` has one IPC permission, `ios_host_status`. It reports
that the snapshot and listener are ready and always says `unverified` about playback.
The page exchanges the native bootstrap credential for the HttpOnly Host cookie.
Failures show a fixed code, the failing and the last completed stage, and the I/O kind
and OS error number, without paths, messages or credentials. A failed start releases
its listener, workers and storage lock. A corrupt checkpoint is never removed, reset
or replaced by an empty one; keep the original when you investigate.

The main window may open only that document, the exact bootstrap URL, and `/` or
`/index.html` at the loopback origin. HTTP pages receive no Tauri IPC. System
operations use a `WKScriptMessageHandler` that accepts messages only from the
native-created main WKWebView, its main frame, the exact origin and those two paths.
Each document has its own identity: requests are typed and bounded, and replies to a
retired document, including one kept in the BFCache, are dropped.

`Info.ios.plist` allows cleartext HTTP only for loopback and the literal private,
link-local and CGNAT IPv4 ranges that the in-app Remote needs. The global
arbitrary-load options stay off. Up to iOS 16 the system allows IP-address connections
by default; iOS 17 and later honor the listed ranges. See
[NSAllowsLocalNetworking](https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsallowslocalnetworking),
[ATS exception
domains](https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsexceptiondomains)
and [local network
privacy](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy).
The plist states the purposes of local network and camera access. It declares no
Bonjour services, microphone or multicast entitlement.

### WebKit compatibility

`webview-compat.js` runs in the startup page, the Host and the app's own Audience
page. On iOS it fills only what is missing: a few JavaScript primitives, `inert`,
relational selectors, viewport and container measurements, and `color-mix()` tokens.
It keeps WebKit's stylesheets, animations and media paths and never takes the Chromium
83 stylesheet rewrite. It grants no native permission, and it is not injected into the
in-app Remote, whose page belongs to the other Host.

Volume, statistics, account sync and the cast test use the native HTML `<dialog>`, for
which there is no replacement. The startup page therefore stops on iOS 15.0–15.3 with
its own message, before any IPC or navigation. Other missing requirements stop it with
a general one. The adapters aim at 15.4 and later:

| Feature | Native since |
| --- | --- |
| `<dialog>`, `:has()`, dynamic viewport units, `Object.hasOwn`, `Array.at` | [15.4](https://developer.apple.com/documentation/safari-release-notes/safari-15_4-release-notes) |
| `inert` | [15.5](https://developer.apple.com/documentation/safari-release-notes/safari-15_5-release-notes) |
| Container queries and units, `requestSubmit` | [16](https://developer.apple.com/documentation/safari-release-notes/safari-16-release-notes) |
| `color-mix()` | [16.2](https://developer.apple.com/documentation/safari-release-notes/safari-16_2-release-notes) |

`tests/ios_webview_compat_browser.test.mjs` removes these APIs from current Chromium
and Linux WebKit. It tests the fallbacks; it does not emulate the parser,
accessibility tree, media stack or window lifecycle of an old iOS.

### JSON requests

The Host page sends its JSON API requests through the bridge (`request-json`) instead
of WebKit's network process. The Rust client calls the ordinary authenticated HTTP
adapter off the UIKit thread, with a private credential, no redirects, no proxy and
exactly one attempt. It rejects other origins and paths, arbitrary headers, non-object
POST bodies and oversized payloads. Cancelling drops the reply; it cannot undo or
repeat a command that Rust has accepted. Returning to the page replaces only a pending
state read. Media, SSE and all other pages keep their ordinary path.

Requests end after 30 seconds in the client and 35 in the bridge, state reads after
10. Only the first check of the loudness scanner, which has 120 seconds of work, may
take 125 and 130 seconds.

### Links to other apps

The bridge hands four kinds of links to `UIApplication`. Each is validated again
natively, and the Host page never navigates away:

| Link | Admitted |
| --- | --- |
| Bilibili login | HTTPS on `account.bilibili.com` or `passport.bilibili.com` |
| Bilibili video | `https://www.bilibili.com/video/<BV ID>` with an optional `?p=` page |
| Scanned or displayed web link | HTTP or HTTPS without credentials, except the Pure K domains |
| Release page | This project's GitHub release list or one release tag |

A success reply means that the system accepted the link, not that the other app
finished. After a login the page refreshes the Rust login state; the QR worker remains
authoritative. While a link is pending, a second tap does nothing.

## Capability boundaries

| Area | On iOS |
| --- | --- |
| Queue, settings, history | The shared Rust AppState and native checkpoints. |
| Playback | WebKit (Legacy) by default. **iOS native** can be chosen under Settings → Playback & downloads when the companion is present; see [playback engines](media-backend.md). |
| Audio session | The `playback` category is set before the Host starts. Audio is activated by the first playback, not at launch. |
| Screen | The open Host turns the idle timer off, so the phone does not lock itself. The power button and app switches still take the app off the screen. The in-app Remote returns to the system setting. |
| Combined Bilibili parts | The companion extracts one track from a single FLV or MP4 with the [durl copy profile](../media-libav/COPY_REMUX.md). Without that capability the affected part is reported as unavailable. |
| Not available | Picture in Picture as a way to stay alive, casting with a locked phone, same-SSID detection and switching, an update installer. |

### Leaving the app and playing while locked

iOS suspends an app about half a minute after it leaves the screen, unless the app
plays sound. WebKit stops video and Web Audio at once. The Host asks for the extra
time that iOS grants. When the app returns, it checks its port and opens the same one
again if iOS took the socket; it never moves to another port, because the page and
every Remote know only this one.

**Keep playing when locked** (Settings → Playback & downloads, on by default) bridges
this for local playback. The Host takes the song over from the page
(`rust-runtime/src/native_host/native_output/background.rs`): same place, selected
track, key and volume, decoded by the companion and played through its own audio queue
with the `audio` background mode. The output controller owns position, Remote controls
and the change to the next song, as for every native output. The page's media is held
meanwhile and gets the place back through the usual seek command. If a call takes the
audio device, the Host asks for it again every two seconds and the clock waits for the
sound.

While playback is paused, without a song, during the in-app Remote or with a connected
receiver, the app has only the extra time. A cast therefore ends shortly after the
phone is locked. **Dim the screen while casting** (Settings → Casting and headphones,
off by default) makes the open phone bearable: after two minutes without input the
page turns black and the brightness goes down. A tap, the end of the cast or leaving
the app restores both.

When the phone is locked while a lost cast is being recovered or handed back:

- During the first three retries, and whenever a connection to the receiver is under
  way, the phone stays quiet and recovery goes on.
- During the network wait the phone takes over if the page has confirmed the handback,
  is playing the current song and has no command outstanding, even while a periodic
  search runs. This cancels the wait and discards late search results; casting has to
  be started again by hand.
- After recovery, until the page confirms the handback for the current song and
  playback generation, a pause stays paused. A playing handback starts at the published
  seek position, without time from the old display clock. A later command from the user
  takes precedence, even if its ACK arrives before the page reports the result.

On unlock the Host remembers the place of the song and whether it was playing or
paused, including a pause, seek or song change from a Remote. On the next lock it
applies outstanding controls in order before starting sound. A later play can undo
a pause. Changing the playback generation clears these controls.

The iOS page reports the last control it applied with each settled observation, and
separately the last one that its play intent contains: the control it is carrying out
counts, also while a seek settles. The Host applies each control once, whether the ACK
or the report arrives first, so a toggle is never turned round twice.
An ACK alone retires the command from the queue, but a playing observation sampled
before the pause cannot undo the pause. Conversely, a relative seek already reflected
in a report is not applied again while its ACK is in flight. A seek still settling
has no confirmed sequence. With an older page that omits this field, the Host waits
for a matching intent and seek position (within one second). If the page skips that
report, the next lock can retain the last requested pause or position.

On a quick relock the new worker waits up to two seconds for the previous speaker
and the controller to return the song. This wait runs off the main thread and an
unlock cancels it. On timeout the worker stays silent and records `return_timeout`.

While the next song loads, the claimed iOS page can report a pause or play intent
before its first media observation. This does not set a position, record listening
time or advance the song. As with any page update, the Host must receive the choice
before the page is suspended.

A cast or lock return queues a seek that names the play state and a matching play or
pause. Once the page has received that seek, a pause or play that the user presses
there replaces the returned play state: the page keeps only the position when the song
is ready, and its report names both controls as contained, so the next lock follows the
user as well. A report from before the return names neither and changes nothing.

The page keeps both choices in its `localStorage` and repeats the first one to the
Host after every load.

The diagnostics report has the phases, extra time and pauses (`network.lifecycle`,
also of a run that iOS killed), the number of reopened listeners
(`network.listener_reopened`) and the runs, songs, jumps and last failure of
background playback (`network.background_playback`).

### Updates

The app only compares versions. It reads GitHub's `/releases/latest` for stable
updates and a bounded release list for previews ([release
API](https://docs.github.com/en/rest/releases/releases)) and uses the shared channel
policy. The installed version comes from the native shell; an HTTP field cannot
override it. Requests are authorized by the Host, bounded in time and size, and run
outside the AppState lock. Missing or malformed data is a failure, never "up to date".
A newer version offers the project's release page. There is no downloader, installer
or signing service: users sign and install an unsigned IPA themselves.

The choices for automatic checks and previews are in the page's `localStorage`. The
Host normally reuses the port saved in `host-network.json`, so a restart keeps them.
If that port is taken, the listener uses another one and the choices start from their
defaults. Desktop and Android keep them in a native file.

### Files and sharing

History as CSV or images (a ZIP for several images), the cast test report as JSON and
diagnostics as TXT or ZIP are saved through the system Files picker. The cast report
and the diagnostics can also be shared with `UIActivityViewController`.

Rust selects, renders and redacts the content. The shell accepts only a prepared token
or enumerated options, never a path, URL or text from the page. Preparing has a
120-second limit, which ends when the system sheet appears; the user's choice has
none. The controls stay busy until UIKit reports saved, shared, cancelled or failed.
An open sheet is not a success, and cancelling is not an error. The temporary file
lives until that result; a retired document closes its sheet and removes only its own
files. Leftovers are removed at the next start. On iPad the popover points at the
button that opened it, or at the center without an arrow when that button is off
screen.

### In-app Remote and the local Host suspension contract

**Switch to Remote** in the toolbar turns the phone into a Remote of another Host. It
is a different role: the local Host page stays at its loopback origin and pauses. The
action uses the shared QR reader. A LAN invitation must name a canonical private,
link-local or CGNAT IPv4 address, a port and `/remote`, `/remote/` or `/remote.html`.
Native code compares it with all local interface addresses; if those cannot be read, a
LAN target is refused. An Internet invitation must use `https://rtc.kevinx96.icu` with
exact room, join and expiry fields and must not have expired. The page checks the code
once more at the confirmation, before it pauses the song or closes the room: an expired
code, an address that this Host offers to Remotes and its own invitation end there. If a
later step fails, the dialog names it.

The other Host's page runs in a new `WKWebView` with nonpersistent storage and an
empty user-content controller. It gets no Host script, message handler, Tauri
capability, bootstrap token or native client. Its main document may open only the
admitted Remote paths. Host routes, popups, subframes, custom schemes and redirects to
other origins are refused. Closing the view discards its session. iOS always loads the
page from the other Host; there is no bundled Remote as in the Android app.

**Entering.** The page pauses through the normal player command and waits for the
matching observation and an empty command queue. An active cast or managed output must
be disconnected by the user first; a room that is only remembered, or an old error,
does not count. The local Internet room is closed. Rust then grants a Host-only lease
tied to client, document and a fresh attempt ID, which records state epoch, playback
generation, item, audio track and position. While it lasts, player commands, play-now
and output changes fail with `409 host_remote_mode` under the AppState lock. They are
neither dropped nor falsely acknowledged. Queue edits and caching continue. The page
retires its renderer and waits for the real stop receipt before the view opens.
Cancelling stops that wait, not the retirement.

**Returning.** The native Return button ends the lease, suspends the other page's
media, closes the view and then answers the Host page. Playback stays paused until an
explicit Play. The position is restored only when epoch, generation, item and track
still match; otherwise it is discarded and the current item stays paused. Repeating
the same end request is read-only and cannot rewind a new song or a newer Play.
Closing the lease in Rust and closing the view in UIKit are two separate facts: every
new Host document first waits for the native close receipt, even when Rust already
reports `active=false`. A late reply of an old document or attempt cannot end a newer
lease or restore old media. A lost reply is recovered from the authoritative snapshot.
If recovery fails, the same toolbar action retries it. A system panel over the view is
no dismissal; a disconnected scene is.

**The shell around the view.** Return and Reload are native buttons in the safe area,
at least 44pt high, and work while the page loads or fails. Reload is off for an
expired invitation. The colors start from the Host's theme. After loading, the shell
reads the page's theme at most once a second while the view is visible and accepts
only `light`, `dark` or `blue`; that is all it takes from the page. `confirm()`
questions appear as system dialogs that get exactly one answer, Cancel when the view
closes, reloads or fails. A tapped HTTPS link opens in the system browser. The view
cannot save files, so its user agent carries the mark `bilikaraRemoteMode/1`, which
hides the export button. Public HTTPS pages can use the live camera; LAN pages fall
back to photo and file input, as browsers do on HTTP.

### Independent iOS audience display

The scene manifest declares one application scene and the external-display roles. The
Host window is built hidden and attached explicitly to the application scene, so an
external scene that arrives first gets neither a second Host nor controls. This relies
on how the pinned Tauri and tao versions handle scene roles and configurations; check
that before updating them. See [Tauri's scene
integration](https://v2.tauri.app/learn/mobile-multiwindow/) and [Apple's
connected-display
guidance](https://developer.apple.com/documentation/uikit/presenting-content-on-a-connected-display).

Only a connected external `UIWindowScene` on another screen can be selected. AirPlay
audio and mirroring are no evidence for one, and the app never creates a scene to make
a display appear. The list distinguishes unsupported, searching, no target, failure,
mirroring only and selectable displays. It includes the phone as the fixed Host
screen.

On iOS 27 and later the Host registers a scene accessory. It stays disabled during
discovery, so that opening the menu does not replace mirroring; a pending accessory
shows no size or identity. Older systems discover external scenes by themselves. The
selectors are checked at run time, because the pinned bindings do not know this API
yet.

Only an explicit start opens the Audience: a window that never takes the keyboard
focus, with the existing `controller.html`, the Host's website data and muted video.
The Host keeps audio, DSP, controls and state. A second narrow bridge validates view,
main frame, origin, URL, document and generation, and both sides must report ready. An
output ends when its display or document is gone, after 10 seconds without a scene, 15
seconds without readiness, or 5 seconds without a heartbeat in the foreground. Leaving
the app pauses forwarding; on return the Audience asks for a fresh clock.

**Identify** shows numbered native cards for three seconds and waits up to five
seconds for a pending scene. It creates no Audience page or decoder, and starting the
output takes over its connection.

The Host sends scene and clock heartbeats for as long as the output is active, also
while a song is cached or failed to load. If media becomes ready late, the failure
stays until an explicit Play; the Host then checks program, files and seek state again
before it starts both elements in that gesture. The audience clock follows the audible
audio position plus the AV delay, minus the DSP delay. Internal corrections of the
Host video do not become pauses or seeks of the audience.

### Casting

Device builds embed the shared companion, and the app loads it only from its own
bundle. The Rust cast session is the one used on every platform; see
[casting](cast-media-output.md). A missing or incompatible framework disables casting
with a stated cause and leaves playback and startup alone. Composited casting uses
VideoToolbox H.264 at 1080p, with software MPEG-2 at 720p for receivers that accept
it.

The standard app does not request Apple's restricted multicast entitlement, so
automatic discovery can find nothing on a real device. Entering the receiver's
description URL and scanning a Pure K QR code use the same connection path. All of
them need the local network permission.

The compatibility test uses sample B from the signed app's `cast-samples` directory.
The build and the package check compare its length and SHA-256; the app reads it only
inside the bundle and never deletes it.

Host and Audience video elements ask iOS not to hand them to AirPlay
(`disableRemotePlayback` and `x-webkit-airplay="deny"`), before a source is set.
Audio, Web Audio and system mirroring are not affected. To compare, set
`BILIKARA_IOS_VIDEO_HANDOFF_CONTROL=true` before the media is mounted; never recreate
a playing element for it. See the AirPlay comparison in [playback
performance](playback-performance.md).

## iOS presentation

Layout, cards, lists, paging and swipes are shared; see [shared Host
UI](shared-host-ui.md) and the [UI decisions](ui/design-decisions.md). Windows
narrower than 700 CSS pixels use the phone shell, wider iPad windows the shared
desktop shell. The `android-*` names in the DOM belong to both mobile platforms. On
both, the first tap on the signed-in Bilibili account only arms sign-out; any other
tap, a page change or leaving the app disarms it. The adapters below are specific to
iOS.

**Viewport and keyboard** (`static/ios-host.js`). The keyboard height comes from
VisualViewport and excludes pinch zoom. Only content and messages make room; the dock
stays at the bottom. A focused field scrolls only when it is covered, and then only
its nearest scroll owner. Listeners end with the page and return with it.

**Zoom and edges.** The Host and Audience views disable page zoom and, on iOS 26 and
later, hide the system effect at the top edge through public API. System accessibility
zoom, login pages and other Remote browsers are not changed.

**Fullscreen.** The player uses its in-app fullscreen container; the native command
only hides the status bar and home indicator and restores them on exit, cancellation
or a retired document. iPhone pages are portrait; fullscreen allows both landscape
directions. iPad keeps its system policy. Rotation never enters fullscreen. DOM
fullscreen is not required. Entering needs a current item, which may still be caching.

**Video controls.** In single-screen playback a tap reveals the system overlay.
`controlsList=nofullscreen`, `disablepictureinpicture` and WebKit hints ask it to
leave out fullscreen and PiP. The pinned Wry enables PiP in the main view's
configuration, so there these hints are the only means; the Audience view disables PiP
itself. The iOS native engine has no system overlay: a tap toggles the app's
transport, which hides after five seconds, a double tap toggles playback, and a
horizontal swipe seeks by 15 seconds.

**Quality and downloader** are the original HTML selects with the system picker; no
other control covers them.

**Switches.** `static/native-switch.js` marks the page when WebKit knows the `switch`
property (iOS 17.4 and later), also in a Remote browser on iPhone or iPad.
`ui-surfaces.css` then shows the system control and sets only its "on" color; size,
motion and haptics belong to iOS. Older systems keep the drawn switch.

### Native navigation dock (iOS 26+)

On iOS 26 and later the phone layout uses a system `UITabBar` for the five pages. It
forwards the selection to the shared navigation and holds no route of its own. Older
systems and a failed bridge keep the Web dock; a failure is not retried on every
frame. Remote and Audience windows never get the bar.

The page sends labels, theme, the final accent color and whether the bar is visible,
covered by a dialog or blocked, with a sequence number so that an old state cannot
win. The measured height of the bar includes the safe area and is reserved once.
Fullscreen and the phone statistics dialog hide the bar. Other dialogs dim and block
it in place.

My, Settings, Queue, History and the playback controls scroll behind the bar, with
room to bring the last control above it. Their scroll indicator is drawn by
`ios-host.js` above the bar, takes no input and needs
[`scrollbar-width: none`](https://webkit.org/blog/16301/webkit-features-in-safari-18-2/);
UIKit has no documented inset for scrolling elements inside a page. Result pages and
editing footers end above the bar.

With the native bar, a `UIScreenEdgePanGestureRecognizer` drives the way back from
Settings to My. Its progress moves the shared page transition, can be cancelled and
commits the route once. It does not start on visible controls and is off in dialogs,
with a keyboard and in fullscreen. This is native input for a Web transition, not a
`UINavigationController`. The Web touch path is the fallback.

## Captured audio timing

`static/audio-clock.js` times audio on WebKit when Web Audio plays it. The rules hold
for Safari and macOS WebKit too.

Audio goes through Web Audio only when it must: a key shift, a volume above 100%, and
on iOS any volume other than 100%, because iOS does not let a page set an element's
volume. At 100% the native element stays, since its clock is its audible position. A
song that starts with another volume is captured before it plays. The first DSP change
during a song captures the running element and may cause one short gap: the Host
reopens the same source with the graph attached and seeks back, because WebKit can
otherwise keep old samples on the wrong timeline.

A captured element can report decoded input ahead of what is heard and can keep
samples after a pause. The adapter starts each segment from an explicit media
position, advances it with the AudioContext clock, closes the gain while paused or
seeking and lets queued sound play out at the end of a song. A known end of the source
survives start retries.

WebKit can freeze a captured element for about 0.3 seconds after play or seek while
the AudioContext runs on ([WebKit bug
204228](https://bugs.webkit.org/show_bug.cgi?id=204228)). Sound cannot have entered
Web Audio past the element's own time, so a segment more than 60 ms ahead of it is set
back, and the video follows.

A change of the AV delay freezes the video reference before it seeks the audio and
never captures audio by itself. Without capture the video goes on when the audio clock
has passed its target, at the latest after two seconds. With capture, a short delay
line before the gain takes up the measured rest. It starts at zero, holds at most one
second and resets on seek and pause; a larger error aligns again instead of changing
the user's setting. Once aligned, only a drift above 140 ms, or above 45 ms three
times in a row, starts a new alignment, so measurement noise cannot move the offset.
No fixed device latency is assumed.

`play()` can stay pending or be rejected with `AbortError` although media runs, for
example after a pause that the synchronizer itself made. Playback counts as started
only with advancing clocks and newly decoded frames, never by a timer. A running
output segment is not paused or sought again to retry the video. Other rejections use
the bounded retry.

When the page becomes visible with a suspended AudioContext, it is resumed even if
both elements report playing. If that fails or hangs, Start Playback appears, and its
tap resumes the context with the same elements and graph.

Rates, media nodes, pitch and the user's play intent survive all of these. Rust
AppState remains the only authority for queue and settings.

## Cached audio and loudness

`portable-loudness` decodes AAC-LC in MP4/M4A and FLAC with a statically linked
Symphonia for [automatic volume](automatic-volume.md). Turning the feature on for the
first time in a process must decode the current song completely before it counts as
available; saved settings and old analysis files do not replace that. The scan holds
the song's read lease and runs outside the AppState lock. Closing the editor does not
cancel it. Cancel, a manual volume change or another song ends it without changing the
saved choice, and late results are dropped. Licenses and source links are under
`static/vendor/symphonia/`.

Older caches contain AAC files whose `SLConfigDescriptor` was written as `06 00 00`,
which Symphonia rejects. New files have the valid `06 01 02`. The scanner corrects
exactly that pattern while reading and never rewrites a cached file.

A cached track is checked as what it is before reuse. Elementary FLAC needs no
companion: Rust checks its frames, channels, sample count and a supplied MD5. Damage,
a missing file or a symbolic link is an error, not a reason to try another backend.
The cache log names the stage and error category, and the track can be fetched again
without the current video or audio choice changing.

## Verification

### Automated checks

These run without a Mac:

```sh
npm run test:ios-bootstrap
npm run test:ios-build
npm run test:ios-signing
npm run test:ios-playback
npm run test:ios-fullscreen
npm run test:portable-loudness
npm run test:mobile-host
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked \
  --test mobile_startup --test ios_bridge_policy --test ios_remote_policy
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib remote_mode
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib mobile_navigation::tests
```

All browser tests for iOS (`tests/ios_*_browser.test.mjs`) also run in the shared
suite of `scripts/ci_tests.mjs`. They use the real Rust Host with Chromium and Linux
WebKit. Platform markers, native replies, touch input and all of UIKit are fixtures.
They show shared logic and cannot qualify Apple codecs, WKWebView, UIKit or speakers.
Run the affected Android and desktop checks from `AGENTS.md` for shared changes.

`test:ios-playback` compares decoded PCM and video frames with the clocks. Do not
accept agreement between two calculated clocks as proof of output, and keep the raw
element time in the diagnostics.

- `BILIKARA_IOS_PLAYBACK_ENGINE=webkit` runs only the iOS case on Linux WebKit.
- `BILIKARA_IOS_PLAYBACK_EVIDENCE=/absolute/ignored/directory` keeps samples, failure
  diagnostics and screenshots.
- `node --test tests/presentation_timing_browser.test.mjs` checks the AV delay with a
  separate Audience; `BILIKARA_PRESENTATION_PROFILE` selects `1280x720:30`,
  `1920x1080:30` or `1920x1080:60`.

### Playback trace

Set `globalThis.BILIKARA_PLAYBACK_TRACE = true` in the Host page to keep the latest
256 playback events in memory. They hold numbers and fixed words: volumes, clocks,
play intent, readiness, seeks, pitch phase and frame counts, but no URLs, names or
paths. An AV-delay change or a seek records for eight seconds without the flag, at
most every 250 ms while it aligns. The diagnostics export includes a copy. Reloading
the page discards the buffer.

### Device checks

None of the following is qualified. Record a missing SDK or device as **blocked**, an
unexecuted test as **not tested** and a failed operation as **failed**. A simulator
run or a green portable test replaces none of them. Test iPhone and iPad separately.

- **Installation:** install over an existing version without losing data; name and
  icons in SpringBoard, Settings and the app switcher; second start, saved records and
  a full or nearly full disk.
- **Old systems:** 15.4, 15.5 and 15.8 with VoiceOver.
- **Playback:** first tap, automatic next song, seek, delay in both directions, track
  change, key shift, volume and mute, and at least one hour without a break. Measure
  sound and picture at the output, on speaker, headphones and Bluetooth, with CPU,
  memory and heat. Do the same for the iOS native engine.
- **Leaving the app:** song changes, Remotes and a call with a locked phone; return to
  the right place; pause longer than the extra time; what Remotes and a receiver do
  after a suspension; restored brightness after dimming.
- **Network:** permission question, another phone as LAN Remote, Internet room,
  network change.
- **In-app Remote:** LAN and Internet pages, live camera and photo input, interrupted
  and cancelled switches, scene changes, Return with a removed song.
- **External display:** AirPlay and wired, connected before and after the start,
  unplugged while starting and playing, repeated cycles, mirroring only, audio only,
  numbered cards, leaving and returning, sound from the phone without a break.
- **Casting:** entered address and Pure K room, picture and sound of a real receiver,
  seek and next song, the compatibility test offline, and long composited casts with
  their heat and power.
- **Files and sharing:** Files and cloud providers, cancellation, share targets, iPad
  popover and rotation, leaving the app with an open sheet.
- **Interface:** native dock, edge gesture and top edge on iOS 26 and later, keyboard,
  rotation, multitasking, VoiceOver, 200% text and all three languages and themes;
  system picker; system switches with long labels at 320px and one change per tap.
- **Links:** Bilibili links with and without its app, login, release page, and
  playback after returning.
- **Loudness analysis:** energy, heat and interruptions.
