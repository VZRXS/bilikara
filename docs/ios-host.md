# bilikara iOS Host

The iOS app embeds the shared Rust `AppState` and `NativeHost` in the Tauri process and shows the
same Host page as the other platforms. It is built and checked in CI, but it has not passed the
[device checks](#device-checks). Opening the Host page, compiling a target, signing an app and
hearing a song are separate results. Keep the evidence of a device run outside the Git checkout,
tied to a commit, toolchain, device, OS version and artifact hash.

This guide covers what is specific to iOS. Shared behavior is in [shared Host
UI](shared-host-ui.md), [playback engines](media-backend.md), [casting](cast-media-output.md) and
[CI and Bundle](ci.md).

## Build and run

Use macOS with full Xcode, the iPhoneOS and iPhoneSimulator SDKs, the pinned Rust toolchain, Node
24+, XcodeGen and the locked npm dependencies:

```sh
npm ci
npm run ios:doctor
npm run ios:init
npm run ios:build:sim
npm run ios:dev -- --open
```

`ios:build:sim` builds for an Apple Silicon simulator without signing; on an Intel Mac use
`node scripts/ios.mjs build --debug --target x86_64 --no-sign --ci`. `npm run ios:build:device`
makes a signed ARM64 development build with your own team (`APPLE_DEVELOPMENT_TEAM`). Never publish
development credentials or private provisioning material.

Device builds also construct the libav companion as `BilikaraMedia.framework` and need GnuPG; see
the [recipe](../media-libav/REBUILD.md#ios-cast-companion-artifact-check). Simulator, `ios:dev` and
compile-only builds have no companion: casting, the iOS native engine and playback with a locked
phone are unavailable there.

The device companion also provides [local video inspection, splitting and
thumbnails](../media-libav/LOCAL_VIDEO.md) for a Host-authorized, read-only file
range. The mobile build includes the Matroska demuxer, HEVC and AV1 parsers,
and a software HEVC decoder for reorder information and thumbnails. Picture
packets are copied. iOS playback still depends on the platform decoder and
container support. HEVC stays local and the cast compositor accepts AVC only.
The caller can request AAC for FLAC when the playback path cannot consume
FLAC in MP4.

On iOS the thumbnail path accepts up to 4096 × 2160 in either orientation,
estimates reference-buffer memory against a 256 MiB budget and limits decoding
after seeking to 300 packets and 300 frames. A longer GOP can use the
decoded key picture preceding the midpoint. An over-budget allocation yields
no thumbnail and the file can still be split. Verify the device framework exports and the
source kit's enabled components on macOS CI. Check rotated 10-bit HLG MOV,
audio onset, seek to zero and replay with AVFoundation on a device.

`scripts/ios.mjs` fails outside macOS and keeps `--locked`. Development runs do not use Tauri's web
server: startup document and Host resources stay packaged and work without a PC.

`src-tauri/gen/apple/` is generated and ignored. Lasting configuration belongs in
`src-tauri/tauri.ios.conf.json` and `src-tauri/Info.ios.plist`; run `ios:init` again after changing
the framework list, which the final native link needs. The deployment target iOS 15.0 is a build
floor, not a support claim; see [WebKit compatibility](#webkit-compatibility).

The identifier is `com.bilikara.app`. Do not change it to work around an installation or storage
error: it selects the data container and the signing identity. `static/pic/icon.png` is the only
icon source; run `npm run ios:icons` after changing it. The wrapper replaces Tauri's default icons
before each run and fails when a slot does not match. If you call the Tauri CLI directly, run
`node scripts/ios-branding.mjs prepare` after init.

## CI, Bundle and signing

Full CI tests the native Host on an ARM64 runner, checks the application crate against the iPhoneOS
SDK (`node scripts/ios.mjs check`) and runs the startup, build-entry and signing tests. A separate
XCTest bundle runs the Files adapter on an iPhone simulator. These checks do not link the product,
export an IPA or load signing credentials.

Bundle builds the unsigned ARM64 device IPA and checks identity, icons, ATS setting, platform,
source commit, companion with its licenses and cast sample, and that nothing is signed. The IPA needs
a valid signature before it can be installed. [Installing on iPhone and iPad](ios-install.md) names
third-party tools for that; what the app can do when signed through them is not verified.

### Optional Ad Hoc distribution

A manual Bundle with an iOS target can enable `ios_adhoc` for registered devices; the unsigned IPA
is still built.

```sh
gh workflow run bundle.yml --ref <branch> -f target=iOS -f ios_adhoc=true
```

| Secret | Required content |
| --- | --- |
| `IOS_CERTIFICATE` | Base64 Apple Distribution `.p12`, including its private key. |
| `IOS_CERTIFICATE_PASSWORD` | Password for that P12. |
| `IOS_MOBILE_PROVISION` | Base64 iOS Ad Hoc provisioning profile for the bundle identifier and the registered devices. |

The job accepts only manual branch builds in `VZRXS/bilikara` or `VZRXS/bilikara-next`, and no other
job receives iOS credentials. Missing, expired or incompatible inputs fail; a local `codesign -`
signature is never substituted. The certificate lives in a temporary keychain, and the final cleanup
removes only the provisioning copy of this run, never a profile that was installed before.
`scripts/ios-signing.mjs` checks the profile before the build and the exported IPA after it.
Receipts contain no device IDs and no certificate or profile contents. The IPA itself contains the
provisioning profile, so its artifact expires after seven days and is not published.

## Startup and trust boundary

`native_host::mobile` starts the Host once per process. Page reloads, returning to the app and
status requests never start another one.

Data lives in Tauri's `app_data_dir` (`Library/Application Support/<bundle identifier>`), prepared
exports in the app's cache directory. The media cache is excluded from iCloud and computer backups
(`keep_out_of_backups` in `ios_export.rs`); it cannot stay in `Library/Caches`, which the system may
empty while songs wait. The part that opens local videos marks it too, once the Host holds its storage
lock, and retries a failed exclusion before it opens a local original or writes a private record. iOS
does not tell a suspended app that it is ended, so a start removes the songs left by the previous run.
No special file protection class is set. Finished cache directories are published with `renamex_np` and
`RENAME_EXCL`: publication fails if the destination exists in any form or the file system lacks the
call. There is no overwrite and no check-then-rename fallback.

The packaged `ios-startup.html` has one IPC permission, `ios_host_status`, and exchanges the native
bootstrap credential for the HttpOnly Host cookie. Failures show fixed codes and OS error numbers,
without paths, messages or credentials. A failed start releases its listener, workers and storage
lock. A corrupt checkpoint is never removed, reset or replaced by an empty one.

The main window may open only that document, the exact bootstrap URL, and `/` or `/index.html` at
the loopback origin. HTTP pages receive no Tauri IPC. System operations use a
`WKScriptMessageHandler` that accepts messages only from the native-created main WKWebView, its main
frame, the exact origin and those two paths. Each document has its own identity: requests are typed
and bounded, and replies to a retired document, including one kept in the BFCache, are dropped.

While the App is suspended for long, iOS may end the process of the page, and the one that holds its
session cookies too. The Host itself goes on and keeps its credential, but refuses `/` without the
cookie. The shell therefore opens the packaged start again instead of reloading the page, and a page
that lives on and is refused does the same, once a minute at most (`renewIosEntry` in `app.js`).
Whoever still opens the Host's page without its cookie, on any platform, reads a page in words
(`native_host/refused_page.rs`); scripts keep the JSON answer. Browser tests cannot show the loss of
the cookie on a device.

`Info.ios.plist` allows cleartext HTTP only for loopback and the literal private, link-local and
CGNAT IPv4 ranges that the in-app Remote needs; the global arbitrary-load options stay off. It
states the purposes of local network and camera access and declares no Bonjour service, microphone
or multicast entitlement. See Apple on [ATS exception
domains](https://developer.apple.com/documentation/bundleresources/information-property-list/nsapptransportsecurity/nsexceptiondomains)
and [local network
privacy](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy).

### WebKit compatibility

`webview-compat.js` runs in the startup page, the Host and the app's own Audience page and fills
only what is missing. It keeps WebKit's stylesheets, animations and media paths, never takes the
Chromium 83 stylesheet rewrite and grants no native permission. It is not injected into the in-app
Remote, whose page belongs to the other Host.

Several dialogs use the native HTML `<dialog>`, for which there is no replacement. The startup page
therefore stops on iOS 15.0–15.3 with its own message, before any IPC or navigation. The adapters
aim at 15.4 and later, where `<dialog>`, `:has()` and dynamic viewport units exist; `inert` came
with 15.5, container queries with 16, `color-mix()` with 16.2.
`tests/ios_webview_compat_browser.test.mjs` removes these APIs from current browsers: it tests the
fallbacks, not an old iOS.

### JSON requests

The Host page sends its JSON requests through the bridge (`request-json`) instead of WebKit's
network process. The Rust client calls the ordinary authenticated HTTP adapter off the UIKit thread,
with a private credential, no redirects, no proxy and exactly one attempt. It rejects other origins
and paths, arbitrary headers, non-object POST bodies and oversized payloads. Cancelling drops the
reply; it cannot undo or repeat a command that Rust has accepted. Returning to the page replaces
only a pending state read. Media, SSE and all other pages keep their ordinary path.

### Links to other apps

The bridge hands four kinds of links to `UIApplication`. Each is validated again natively, and the
Host page never navigates away:

| Link | Admitted |
| --- | --- |
| Bilibili login | HTTPS on `account.bilibili.com` or `passport.bilibili.com` |
| Bilibili video | `https://www.bilibili.com/video/<BV ID>` with an optional `?p=` page |
| Scanned or displayed web link | HTTP or HTTPS without credentials, except the Pure K domains |
| Release page | This project's GitHub release list or one release tag |

A success reply means that the system accepted the link, not that the other app finished. After a
login the page refreshes the Rust login state; the QR worker remains authoritative.

## Capability boundaries

| Area | On iOS |
| --- | --- |
| Playback | WebKit (Legacy) by default; **iOS native** can be chosen when the companion is present. The `playback` audio category is set before the Host starts, but audio is activated by the first playback. |
| Screen | The open Host turns the idle timer off. The power button and app switches still take the app off the screen. |
| Not available | Picture in Picture as a way to stay alive, casting with a locked phone before iOS 26, same-SSID detection and switching, an update installer. |

### Leaving the app and playing while locked

iOS suspends an app about half a minute after it leaves the screen, unless the app plays sound or has a task;
WebKit stops video and Web Audio at once. The Host asks for the extra time that iOS grants. When the
app returns, it opens the same port again if iOS took the socket. It never moves to another port,
because the page and every Remote know only this one.

**Keep playing when locked** (on by default) bridges this for local playback: the Host takes the
song over from the page (`rust-runtime/src/native_host/native_output/background.rs`) and plays it
through its own audio queue with the `audio` background mode. The output controller owns position,
Remote controls and the change to the next song, as for every native output. The page's media is
held meanwhile and gets the place back through the usual seek command. While playback is paused,
without a song or during the in-app Remote, the app has only the extra time; so it has with a connected
receiver unless the task described below runs. **Dim the screen while casting** (off by default)
makes the open phone bearable.

**A cast in the background** (iOS 26 and later). While the output is on, the Host asks for a continued
processing task (`rust-runtime/src/native_host/cast_session/continued.rs`, `src-tauri/src/ios_continued.rs`):

- It is asked for from the screen only: when the output begins, a song starts or goes on, or the App comes
  back. Turning the output off ends it.
- The system shows a card with the receiver, the song and the progress: the seconds played, of those played
  and still in the queue. The system ends a task that gets on no more, in a long pause for example, and may
  end it whenever it needs to, as may the person. The App then has what is left of its extra time.
- The name is the App's own identifier with `.cast`. `Info.ios.plist` permits it also below an identifier that
  a signing tool extended. A tool that replaces the identifier leaves the App without the task.
- It gives network and processor, not the GPU. A picture that has to be composed therefore gives way to
  video only (`composite_off_screen`) as soon as the App is away, and a paused receiver keeps its picture. A song
  that is sent undecoded stays; the screen after it is left out. The composed picture comes back with the
  first song that begins after the return, so that nothing interrupts the present one.
- Diagnostics have the numbers under `network.continued_cast`: asked, begun, expired and the system's last
  refusal. No device has confirmed yet how long a locked iPhone keeps it.

Where the cast still ended, one message after the return names this reason instead of a TV that went away.

When the phone is locked while a lost cast is being recovered or handed back:

- During the first three retries, and whenever a connection to the receiver is under way, the phone
  stays quiet and recovery goes on.
- During the later network wait the phone takes over if the page has confirmed the handback, is
  playing the current song and has no command outstanding, even while a periodic search runs. This
  cancels the wait; casting has to be started again by hand.
- Until the page has confirmed the handback for the current song and playback generation, a pause
  stays paused, and a playing handback starts at the published position without time from the old
  display clock. A later command from the user takes precedence.

On unlock the Host remembers the place of the song and whether it was playing, including changes
made by a Remote. On the next lock it applies outstanding commands in order before any sound starts;
a later play can undo a pause. A change of the playback generation clears them.

- With each settled observation the page reports the last command it applied, and separately the last
  one that its play intent contains; the one it is carrying out counts, also while a seek settles. The
  Host applies each command once, whether the ACK or the report arrives first, so a toggle is never
  turned round twice. An ACK alone only takes the command out of the queue: a report from before a
  pause cannot undo it, and a relative seek that a report already shows is not applied again.
- A seek still settling has no confirmed sequence. With an older page that names none, the Host waits
  for a matching intent and a position within one second. If that report never comes, the next lock
  can keep the last requested pause or position.
- On a quick relock the new worker waits up to two seconds, off the main thread, for the previous
  speaker and for the controller to return the song; an unlock cancels it. After that it stays silent
  and records `return_timeout`.
- While the next song loads, the page can report a play or pause before its first observation. This
  sets no position, records no listening time and does not advance the song.
- A cast or lock return queues a seek that names the play state, and a matching play or pause. Once
  the page has that seek, what the user presses there replaces the returned state: the page keeps only
  the position, and its report names both commands. A report from before the return names neither and
  changes nothing.

### Updates

The app only compares versions, with the shared channel policy, and offers the project's release
page. The installed version comes from the native shell; an HTTP field cannot override it. Missing
or malformed data is a failure, never "up to date". There is no downloader, installer or signing
service: users sign and install an unsigned IPA themselves.

The choices for automatic checks and previews are in the page's `localStorage`. They are lost when
the saved port is taken and the Host has to use another one; desktop and Android keep them in a
native file.

### Local videos from Files

The [phone Host contract](local-video-mobile.md) applies. The iOS shell registers `LocalSource`
before starting the Host. The page requires `capabilities.local_videos: 1`. This requires the source records
open and a companion that can prepare local songs. Simulator and development builds without that
companion cannot qualify playback. An empty library does not trigger a picker or a scan of the
phone. This feature adds no file sharing permission or public Documents directory.

Only the owned Host view installs `bilikaraLocalVideo`. It uses the same WK frame, view, controller
and origin checks as the platform bridge. The shared page calls
`BilikaraLocalVideoPicker.pick("file"|"folder")`. Files opens one video or one folder in place.
Only one request may be live. A second tap gets `busy`. The shell sends one checked document
to Rust and returns its short-lived offer. The page exchanges the grant through the Host JSON
client. Navigation, including a page-cache restore, retires the picker, any unexchanged offers
and outstanding replies. A committed source keeps its grant. WebKit fetches prepared covers and
media with its ordinary cookie.

People can take as long as they need in Files. The picker deliberately disables swipe-to-dismiss.
Use Cancel to close it without selecting anything. The document picker delegate handles both
selection and cancellation.
If UIKit removes the picker without a callback, the shell checks for its absence on reactivation,
and before presenting another sheet. It leaves a presentation
or dismissal in progress alone. Cancellation frees the slot immediately. A choice arriving after
that cancellation is ignored, so a delayed provider may require selecting the item again.

Once Files returns a selection, the shell has 12 seconds of visible Host time for bookmark
creation, resolution and coordinated metadata. A timeout returns `unavailable` to the page.
The person can select again immediately. Only the live request can submit the offer. Up to two
preflight workers may still be returning from providers and releasing their own scopes. When
both slots are occupied, another selection gets the same error without opening a picker.
The Runtime times its own trial reads separately.

In `src-tauri/src/ios_local_video/` the shell rebuilds an in-app location relative to the current
Documents directory. Elsewhere it resolves a security-scoped bookmark and gives a stale bookmark's
replacement back to Rust during a scan. If the system cannot renew it, reauthorize the source
in Files. Only Rust stores grants, in `local-videos.json`. It asks
the shell to exclude each new private file and the cover directory from backup before writing
content. A failed exclusion prevents publication. Never expose tokens or document paths through
the bridge, logs, diagnostics, history or public requests.

Each read starts at the granted object and walks relative components without following symbolic
links. A volume UUID and file number identify the file across overlapping selections, with the
device number as a fallback on volumes without a UUID. Undownloaded iCloud items remain unavailable
until downloaded in Files. A non-seekable item needs a copy saved locally by the user. Directory
enumeration releases its coordination and scope before returning rows to the scanner. An open
original retains both until the reader closes its descriptor. Loss of permission or an offline
provider preserves records.

The Runtime allows up to two workers per class of original reads. A split holding a file open
does not block another thread's trial, registration or reauthorization. When the same worker
rechecks the same path during a read, it resolves the grant again, checks the metadata and
opens a fresh descriptor under the existing content coordination. This avoids queuing a second
accessor behind a writer that already needs the first reader to finish. The last descriptor
closes before that coordination ends. Other requests acquire their own access.

The shell keeps the Runtime's `local_source::admission()` with each access. Its purpose and
permission to cross a departure are fixed at entry. A lock or switch to another app retires
scans, covers and trials even if they first reach Files after unlock. On return the shell
rechecks the whole unfinished picker selection while its page is still live. After handoff
the Runtime retries an interrupted trial without saving a partial selection or reopening Files.

While preparing a song without a receiver, the Runtime pauses between reads. It closes the
descriptor, ends file coordination and releases the security scope. It keeps the split's work,
temporary files and worker slot. On return it opens the original through the same grant, checks
file identity, size and modification time and resumes at the saved position. A failed or changed
source cannot be spliced into the old work. A new attempt starts from the beginning and reports
any remaining error. Removing the song or its grant cancels the wait. If the Runtime is still
in the background when it observes 30 minutes away, it discards the partial work. If iOS
suspends the process and the next check is already in the foreground, an unchanged, newly
authorized original can still resume. A killed process starts over.

Only an active cast can keep preparing the current and next song while the app is in the
background, and only while iOS allows execution. Ending the cast pauses preparation. The
in-app Remote keeps the Host alive but suspends all local original access, even if the phone
was already locked. It must return to the Host before reads can resume. UIKit never waits for
a provider or closes a descriptor in use. Each stalled call can retain its own coordination
and scope until it returns. iOS may end the process if a call outlasts the available time.
There is no extra background entitlement. A prepared song uses only the cache and follows the
[existing audio handoff](#leaving-the-app-and-playing-while-locked).

### Files and sharing

History and the cast test report are saved through the system Files picker. The report and the
diagnostics go to the share sheet, which offers Files as well. Rust selects, renders and redacts the content. The shell accepts only a
prepared token or enumerated options, never a path, URL or text from the page. The controls stay
busy until UIKit reports saved, shared, cancelled or failed: an open sheet is not a success, and
cancelling is not an error. The temporary file lives until that result; a retired document closes
its sheet and removes only its own files. On iPad the popover needs a valid anchor.

### In-app Remote and the local Host suspension contract

**Switch to Remote** turns the phone into a Remote of another Host, while the local Host page stays
at its loopback origin and pauses. A LAN invitation must name a canonical private, link-local or
CGNAT IPv4 address, a port and a `/remote` path. Native code compares it with all local interface
addresses; if those cannot be read, a LAN target is refused. An Internet invitation must use
`https://rtc.kevinx96.icu` with exact room, join and expiry fields and must not have expired. The
page checks the code once more before it pauses the song or closes the room.

The other Host's page runs in a new `WKWebView` with nonpersistent storage and an empty user-content
controller: no Host script, message handler, Tauri capability, bootstrap token or native client. Its
main document may open only the admitted Remote paths; Host routes, popups, subframes, custom
schemes and redirects to other origins are refused. iOS always loads the page from the other Host;
there is no bundled Remote as in the Android app.

**Entering.** The page pauses through the normal player command and waits for the matching
observation and an empty command queue. The user must disconnect an active cast first; a remembered
room or an old error does not count. A check of this phone or of a receiver is no cast: the page ends
it by itself and waits, up to 20 seconds, until the song is back and paused. The local Internet room is closed. Rust
then grants a Host-only lease tied to client, document and a fresh attempt ID, which records epoch,
generation, item, track and position. While it lasts, player commands, play-now and output changes
fail with `409 host_remote_mode` under the AppState lock; they are neither dropped nor falsely
acknowledged. Queue edits and caching continue. The page retires its renderer and waits for the real
stop receipt before the view opens. Cancelling stops that wait, not the retirement.

**Returning.** The native Return button ends the lease, suspends the other page's media, closes the
view and then answers the Host page. Playback stays paused until an explicit Play. The position is
restored only when epoch, generation, item and track still match. Repeating the same end request is
read-only and cannot rewind a new song or a newer Play. Closing the lease in Rust and closing the
view in UIKit are two separate facts: every new Host document first waits for the native close
receipt, even when Rust already reports `active=false`. A late reply of an old document or attempt
cannot end a newer lease or restore old media. A lost reply is recovered from the authoritative
snapshot; if that fails, the same toolbar action retries it.

**The shell around the view.** The page has the whole screen, as in a browser without bars: its
background reaches every edge, and what must stay clear follows the safe area. Return and Reload are
native buttons above it. They count into the safe area of the page (`additionalSafeAreaInsets`), so
its content starts below them; a blurred bar appears behind them once the page is scrolled. They work
while the page loads or fails. The shell reads only the theme of a visible page and accepts only `light`,
`dark` or `blue`. `confirm()` questions appear as system dialogs that get exactly one answer, Cancel
when the view closes, reloads or fails. A tapped HTTPS link opens in the system browser. The view
cannot save files, so its user agent carries the mark `bilikaraRemoteMode/1`, which hides the export
button. Public HTTPS pages can use the live camera; LAN pages fall back to photo and file input.

### Independent iOS audience display

The Host window is built hidden and attached explicitly to the application scene, so an external
scene that arrives first gets neither a second Host nor controls. This relies on how the pinned
Tauri and tao versions handle scene roles; check that before updating them.

Only a connected external `UIWindowScene` on another screen can be selected. AirPlay audio and
mirroring are no evidence for one, and the app never creates a scene to make a display appear. On
iOS 27 and later the Host registers a scene accessory, which stays disabled during discovery so that
opening the menu does not replace mirroring. The selectors are checked at run time, because the
pinned bindings do not know this API yet.

Only an explicit start opens the Audience: a window that never takes the keyboard focus, with the
existing `controller.html`, the Host's website data and muted video. The Host keeps audio, DSP,
controls and state. A second narrow bridge validates view, main frame, origin, URL, document and
generation, and both sides must report ready. An output ends when its display, document or heartbeat
is gone. **Identify** shows numbered native cards and creates no Audience page or decoder.

If media becomes ready late, the failure stays until an explicit Play; the Host then checks program,
files and seek state again before it starts both elements in that gesture. The audience clock
follows the audible audio position plus the AV delay, minus the DSP delay. Internal corrections of
the Host video do not become pauses or seeks of the audience.

### Casting

The app loads the companion only from its own bundle. A missing or incompatible framework disables
casting with a stated cause and leaves playback and startup alone. The compatibility test reads
sample B only from the signed app and never deletes it.

The standard app does not request Apple's restricted multicast entitlement, so automatic discovery
can find nothing on a real device. Entering the receiver's description URL and scanning a Pure K QR
code use the same connection path. All of them need the local network permission.

A receiver that this network does not reach is [tried again](cast-media-output.md#试连与换网络后重试) once the
network changes. iOS tells the app no Wi-Fi name and calls nobody back, so the Host compares its own addresses and its
way out each second while it waits, and at once when the app returns from the system's settings.

Host and Audience video elements ask iOS not to hand them to AirPlay, before a source is set; audio
and system mirroring are not affected. To compare, set `BILIKARA_IOS_VIDEO_HANDOFF_CONTROL=true`
before the media is mounted; never recreate a playing element for it. See [playback
performance](playback-performance.md).

## iOS presentation

Layout, cards, lists, paging and swipes are shared. Windows narrower than 700 CSS pixels use the
phone shell, wider iPad windows the desktop shell; the `android-*` names in the DOM belong to both
mobile platforms. Specific to iOS:

- **Keyboard** (`static/ios-host.js`): its height comes from VisualViewport and excludes pinch zoom.
  Only content and messages make room; the dock stays at the bottom. A focused field scrolls only
  when it is covered, and then only its nearest scroll owner.
- **Zoom:** the Host and Audience views disable page zoom and, on iOS 26 and later, hide the system
  effect at the top edge through public API. System accessibility zoom, login pages and other Remote
  browsers are not changed.
- **Fullscreen** is the in-app container; the native command only hides the status bar and home
  indicator and restores them on exit, cancellation or a retired document. Rotation never enters
  fullscreen. Entering needs a current item, which may still be caching.
- **Video controls:** WebKit's own overlay appears after a tap. Element hints ask it to leave out
  fullscreen and PiP; the pinned Wry enables PiP in the main view's configuration, so there these
  hints are the only means. The iOS native engine uses the app's transport instead.
- **Quality and downloader** are the original HTML selects with the system picker; no other control
  covers them.
- **Settings** move over My with the timing of a UIKit push: 450 ms with a long, soft stop; My follows
  by 30% of the way in a light shade (`pageMotion` in `static/host-layout.js`). The edge gesture drives
  the same places, and after the release the page goes on at the speed of the finger. Both pages live
  in one web view, so this is no navigation controller.

### Native navigation dock (iOS 26+)

On iOS 26 and later the phone layout uses a system `UITabBar` for the five pages. It forwards the
selection to the shared navigation and holds no route of its own. Older systems and a failed bridge
keep the Web dock; Remote and Audience windows never get the bar. Sequence numbers keep an old state
from winning. Fullscreen and the phone statistics dialog hide the bar, other dialogs dim and block
it in place.

My, Settings, Queue, History and the playback controls scroll behind the bar, with room to bring the
last control above it. Their scroll indicator is drawn by `ios-host.js`, because UIKit has no
documented inset for scrolling elements inside a page. Result pages and editing footers end above
the bar.

With the native bar a `UIScreenEdgePanGestureRecognizer` drives the way back from Settings to My:
native input for a Web transition, not a `UINavigationController`. It can be cancelled, commits the
route once, does not start on visible controls and is off in dialogs, with a keyboard and in
fullscreen.

## Captured audio timing

`static/audio-clock.js` times audio on WebKit when Web Audio plays it. The rules hold for Safari and
macOS WebKit too.

- Audio goes through Web Audio only when it must: a key shift, a volume above 100%, and on iOS any
  volume other than 100%, because a page cannot set an element's volume there. Otherwise the native
  element stays, since its clock is its audible position.
- A captured element can report decoded input ahead of what is heard and can keep samples after a
  pause. So each segment starts from an explicit media position and advances with the AudioContext
  clock, and the gain is closed while paused or seeking. The first DSP change during a song reopens
  the source; a short gap is accepted.
- WebKit can freeze a captured element after play or seek while the AudioContext runs on ([bug
  204228](https://bugs.webkit.org/show_bug.cgi?id=204228)). A segment ahead of the element's own
  time is set back, and the video follows.
- A change of the AV delay never captures audio by itself. A larger error aligns again instead of
  changing the user's setting; small measured drift is ignored, so that noise cannot move the
  offset. No fixed device latency is assumed.
- Playback counts as started only with advancing clocks and newly decoded frames, never by a timer:
  `play()` can stay pending or be rejected although media runs. A running output segment is not
  paused or sought again to retry the video.
- A suspended AudioContext is resumed when the page becomes visible, even if both elements report
  playing. If that fails, Start Playback resumes it with the same elements and graph.

Rates, media nodes, pitch and the user's play intent survive all of these. Rust AppState remains the
only authority for queue and settings.

## Cached audio and loudness

`portable-loudness` decodes AAC-LC in MP4/M4A and FLAC with a statically linked Symphonia for
[automatic volume](automatic-volume.md). It is part of the program, so the feature turns on at once and
stays on after a restart, as on the other platforms; a song that cannot be measured says why and
affects no other. The scan holds the song's read lease and runs outside the AppState lock. Late
results are dropped. Time in which the system had suspended the App does not count against its limit.
Licenses and source links are under `static/vendor/symphonia/`.

Older caches contain AAC files whose `SLConfigDescriptor` was written as `06 00 00`, which Symphonia
rejects. The scanner corrects exactly that pattern while reading and never rewrites a cached file. A
damaged or missing cached track or a symbolic link is an error, not a reason to try another backend.

## Verification

These run without a Mac: `test:ios-bootstrap`, `test:ios-build`, `test:ios-signing`,
`test:ios-playback`, `test:ios-fullscreen`, `test:portable-loudness`, `test:mobile-host`, all
`tests/ios_*_browser.test.mjs` in the shared CI suite, and

```sh
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked \
  --test mobile_startup --test ios_bridge_policy --test ios_remote_policy --test ios_local_video
cargo test --manifest-path src-tauri/Cargo.toml --locked --lib mobile_navigation::tests
```

They use the real Rust Host with Chromium and Linux WebKit. Platform markers, native replies, touch
input and all of UIKit are fixtures: they show shared logic and cannot qualify Apple codecs,
WKWebView, UIKit or speakers. `test:ios-playback` compares decoded PCM and video frames with the
clocks. Do not accept agreement between two calculated clocks as proof of output.
`BILIKARA_IOS_PLAYBACK_ENGINE=webkit` runs only the iOS case, `BILIKARA_IOS_PLAYBACK_EVIDENCE` names
an ignored directory for samples and screenshots.

`ios_local_video` runs the production bridge policy, grant lifetime and lifecycle with a fixture
provider. It also checks each Foundation status against the page reply, suspended preflight time,
late results, reselection and the worker limit. Unix builders test descriptor-relative walks. Supplying both
`BILIKARA_TEST_LOCAL_VIDEO` (the synthetic fixture directory) and `BILIKARA_TEST_LIBAV_COMPANION`
adds a mobile Host trial interrupted by Remote and lock, then a scan, cover, request, split and
cached range reads to the debug test. Locking during a coordinated open checks release before
the first media read and a fresh open after unlock. Changing the source during the pause checks
that the retry also opens it anew and no mixed result is published. Windows and macOS builders
also decode both prepared tracks at two positions while access to originals is suspended. Audio
session transitions and speaker output still need a device.
On macOS with the selected Xcode and XcodeGen, run
`RUNNER_TEMP="$TMPDIR" bash tests/ios_local_video_simulator/run.sh` to exercise the Objective-C
adapter against Foundation and UIKit. The same test app loads the page's bridge in WKWebView
with a fixture provider to test retirement, cancellation, timeout and a fresh offer. The runner
uses an available iPhone simulator. If only a compatible runtime is installed, it creates a temporary
iPhone and removes only that instance on exit. Failures print the installed runtimes and devices.
No runtime is downloaded. A simulator cannot
establish an external provider's behavior.

`globalThis.BILIKARA_PLAYBACK_TRACE = true` in the Host page keeps the latest playback events in
memory: numbers and fixed words, no URLs, names or paths. The diagnostics export includes a copy.

### Device checks

None of the following is qualified. Record a missing SDK or device as **blocked**, an unexecuted
test as **not tested** and a failed operation as **failed**. A simulator run or a green portable
test replaces none of them. Test iPhone and iPad separately.

- **Installation:** install over an existing version without losing data; name and icons in
  SpringBoard, Settings and the app switcher; second start, saved records and a full or nearly full
  disk.
- **Old systems:** 15.4, 15.5 and 15.8 with VoiceOver.
- **Playback:** first tap, automatic next song, seek, delay in both directions, track change, key
  shift, volume and mute, and at least one hour without a break. Measure sound and picture at the
  output, on speaker, headphones and Bluetooth, with CPU, memory and heat. Do the same for the iOS
  native engine.
- **Leaving the app:** song changes, Remotes and a call with a locked phone; return to the right
  place; pause longer than the extra time; what Remotes and a receiver do after a suspension;
  restored brightness after dimming.
- **Network:** permission question, another phone as LAN Remote, Internet room, network change.
- **In-app Remote:** LAN and Internet pages, live camera and photo input, interrupted and cancelled
  switches, scene changes, Return with a removed song.
- **External display:** AirPlay and wired, connected before and after the start, unplugged while
  starting and playing, repeated cycles, mirroring only, audio only, numbered cards, leaving and
  returning, sound from the phone without a break.
- **Casting:** entered address and Pure K room, picture and sound of a real receiver, seek and next
  song, the compatibility test offline, and long composited casts with their heat and power.
- **Files and sharing:** Files and cloud providers, cancellation, share targets, iPad popover and
  rotation, leaving the app with an open sheet.
- For local songs, check overlapping folder and video choices, relaunch, revoked and stale grants,
  unplugging a volume, an undownloaded iCloud item and exclusion from backup. Lock and unlock
  during a scan, a split and playback. Switch to Remote with a slow provider, then return while
  backgrounded. Verify scope release, the resumed job, the cached song and the unchanged original.
  Check that swiping down leaves Files open. Try Cancel, switching apps, an incoming call and
  locking the phone. If the picker remains open on return, tap Cancel. In each case check that
  one tap opens a new picker. If it disappears without a callback or reactivation, leave the local video dialog
  and reopen it. One tap should open a new picker and a late answer must leave it unchanged.
  Trigger a list refresh just as the picker opens and check that it stays up.
  Separately, choose a file during app reactivation. Record any choice that appears to have no
  effect and needs a second attempt after the sheet has disappeared.
  Leave the picker open for over 12 seconds, then select a slow item.
  After a timeout, verify nothing was added, select a local video and let the late
  provider return. Check the single registration and the translated error in each language.
  While a large file is being prepared or a network share is unresponsive, request songs from
  another source, add a local folder and renew its grant. Check that these operations can finish
  independently. Try moving or renaming a disposable video in Files during preparation. Check
  that neither app hangs and that only a verified cache group can appear. Lock or switch to
  Remote during multiple reads, then let each provider return separately. Verify every scope is
  released once, no stale work publishes, and note any system termination and restart.
  Stall two independent providers together. Record the occupied workers and scopes, whether
  controls and prepared playback still respond, and what a third request does when a reader
  budget is full. Check that retries stay bounded and that access recovers when one returns.
  Without a receiver, lock for two seconds and two minutes during preparation. Check progress
  resumes without resetting, the original is closed while paused and the output matches an
  uninterrupted run. After 40 minutes suspended, return directly to the Host. An unchanged file
  can resume. Replacing it while away must end the old attempt. Separately, if the process runs
  in the background through 30 minutes, verify that it discards the partial work.
  With a receiver, check the current and next song while iOS still allows execution, then
  disconnect and check that preparation pauses.
  Record system suspension separately from any error opening the file on return.
- **Interface:** native dock, edge gesture and top edge on iOS 26 and later, keyboard, rotation,
  multitasking, VoiceOver, 200% text and all three languages and themes; system picker; system
  switches with long labels at 320px and one change per tap.
- **Links:** Bilibili links with and without its app, login, release page, and playback after
  returning.
- **Loudness analysis:** energy, heat and interruptions.
