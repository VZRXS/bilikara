# Playback execution boundary

Rust AppState remains the business authority. A media backend executes one
authorized program; it never owns a playlist, selects Next, admits artifacts,
changes history, or substitutes a renderer clock for a business generation.
The WebView split player ("Legacy" in the code, **Compatibility mode (WebView)** in
Settings) exists on every platform. Each platform can also have one native engine;
only on Linux is it the default. The renderers under `research/` must not be imported by
Host, Remote or native product packages; the WebView "audio first" route there missed
the synchronization limit and must not be enabled.

## Ownership

| Responsibility | Owner and boundary |
| --- | --- |
| Admission and business commit | `rust-runtime/src/app_state.rs` and its native-session adapters under the serialized AppState authority; queue version and playback generation protect Next/order changes |
| Renderer binding | `createHostPlaybackSession`, the exact program claim and `mountHostPlaybackSessionElements` in `static/app.js`; one video/audio pair, one artifact owner |
| Local media execution | Legacy uses HTML video plus independent HTML audio. A native engine uses the same immutable program/claim through `static/native-playback.js`, with confirmed sink retirement before replacement |
| DSP and volume | Legacy: `static/pitch-player.js`, pinned Signalsmith and element volume or the Web Audio gain path. Native engines process pitch and volume themselves |
| Local time mapping | Video remains the navigation/readiness reference. Captured Web Audio paths additionally use `static/audio-clock.js`; an element's read-ahead cursor alone is not audible time |
| EOS and failure | `handleSplitAudioEnded` or the engine's drained `eos`; both enter the generation-checked `handleLocalPlaybackEnded` transition. The backend only observes EOS |
| Independent Audience | With Legacy a separate muted video following Host clock publications through `static/presentation-sync.js`; with a native engine only a stage rectangle. It cannot choose Next or write history |
| Receiver-free pipeline | `static/native-output.js` consumes the Rust generation- and lease-bound output timeline. In independent output the Audience may own the stream's audio while the Host preview is muted |
| Casting (L0/L1/L2) | Rust cast session, see [casting](cast-media-output.md). While a receiver owns playback the Host uses the Legacy preview path |

## LegacyPlaybackAdapter contract

`static/media-backend.js` exposes `createLegacyPlaybackAdapter`, a thin,
generation-bound facade over callbacks owned by the playback session.
It creates no media, timer, command queue, artifact claim or AppState mirror.
`createNativePlaybackAdapter` in `static/native-playback.js` puts a native engine
behind the same contract.

- Every operation supplies the complete immutable program identity
  (`playback_generation`, `item_id`, `item_incarnation_id`,
  `selected_audio_variant_id`, `artifact_set_id`). A stale identity or a disposed facade
  throws synchronously before delegation. Owners of asynchronous operations keep their
  own checks after awaits.
- The facade returns the delegated value or the exact delegated Promise. It must not turn
  an immediate user-gesture operation into an asynchronous queue.
- Observation callbacks run on a microtask after the owner's synchronous commit, so a
  callback cannot retire a session halfway through its readiness commit.
- `play()` and `pause()` express intent; their return guarantees neither readiness nor
  sound. `ready`, observed `playing`, `error` and drained `eos` are distinct observations.
- `snapshot()` contains no media element or native pointer. Neither reported media time nor
  an output segment proves physical sound or light.
- `setAvDelay` is the signed setting, not a guessed IPC latency.
- Observers cannot authorize Next. EOS is not acknowledged by the facade; the Host remains
  responsible for generation validation, history and exactly-once advancement.

## Start without a press

The Legacy split player starts by itself. Its start button is the last resort:

| What happens | What the Host does |
| --- | --- |
| Media are not ready when the startup watchdog ends | The page shows its loading panel, with dual-screen output on the audience's screen. The mounted listeners bind the same claimed program again when the media arrive, restore its position and start it. A paused song stays paused and shows the button |
| `play()` fails or stays pending without a policy refusal | At most `splitPlaybackAutomaticRetryLimit` further attempts, each only with data to go on. Waiting for data uses up no attempt |
| The audio output resumes slowly after the return to the foreground | The button appears after `foregroundAudioResumePatienceMs`; the resume goes on |
| The browser refuses `play()` (`NotAllowedError`) | The button, and any press or key on the page |
| A media error, a suspended audio output or the last attempt | The button |

This holds on every platform and with dual-screen output. In the background the
Android Host starts nothing; the wait goes on when it returns. Only a Host that returned
from the Remote mode and was asked to play before its media arrived keeps the press.

## Playback engine selection

Settings → *Playback & downloads* → *Playback engine* offers **Compatibility mode
(WebView)** and the native engine of the platform:

| Platform | Native engine | Needs | Default |
| --- | --- | --- | --- |
| Linux desktop | GStreamer | see [Linux requirements](#linux-gstreamer-engine) | GStreamer when they are met |
| Android | Android native | companion, attached stage | Compatibility mode |
| iOS | iOS native | bundled companion, attached UIKit stage; simulator builds have no companion | Compatibility mode |
| macOS, Windows | macOS native, Windows native | companion of the Host process, attached stage | Compatibility mode |

The native engines of Android, iOS, macOS and Windows stay opt-in because their
picture, audible output, synchronization, device changes and long sessions have not
been qualified on real devices. GStreamer has been checked on virtual displays and
audio sinks only.

The choice belongs to the device and lives outside AppState; Remote and Audience never
change it. The row shows the configured engine and, separately, the engine that runs the
program plus any fallback. An engine that cannot run is disabled, and the row says in words
what is missing; the code stays in `data-engine-reason`.

### Switching and fallback

Changing the engine is a deliberate reload: the current execution retires
and the same claimed program remounts on the selected engine at its preserved
position, intent and settings. Program ownership is retained, so AppState refuses to
re-admit a generation this client retired and no Next or history entry is
produced. Observations from the retired engine are dropped by identity.

A fatal engine error or a failed load falls back once to Legacy for the same
claimed program at the preserved position. The fallback stays in effect, and is shown in
Settings, until the user selects an engine again; there is no retry loop and no
application restart.

A local video that the native engine cannot decode falls back for that song alone, because
its format says nothing about the engine. If the WebView cannot decode it either, the stage
says so and waits ([local videos](local-videos.md)).

### Common rules of the native engines

- Every command and observation carries the complete program identity. `eos` is reported
  once, after picture and sound have ended.
- Frames never cross JavaScript IPC. The page reports the stage rectangle and
  makes that part of its own background transparent; the shell shows the picture
  beneath the page, so controls and overlays stay above it.
- In dual-screen output the Host keeps its engine. The Audience page reports only
  its stage rectangle, and the one decoder's picture moves there. A hidden, reloaded or
  closed Audience returns the picture to the Host stage; losing it never fails the
  execution.

### Retirement and recovery contract

- **Retirement is confirmed, never assumed.** An execution, or the execution
  of a replaced page document, is retired only when its backend reports the
  audio sink gone. Every replacement waits for that: another native load,
  Legacy, the network-output preview and the AppState ownership release
  (`/api/player/retire-program`). A lost reply, a command timeout or a pending sink close
  is re-confirmed through status or a repeated idempotent stop; the wait never
  ends as failed, so a delayed acknowledgement releases it.
- **Unavailable is not pending.** A backend that cannot run answers `native-unavailable`.
  It never started an execution and never fences Legacy. `native-retirement-pending`
  means a sink exists that is not yet confirmed retired.
- **Unconfirmed sink close (Apple, Windows).** A sink whose stop/dispose fails
  (including the partial sink of a failed open) is kept by the worker and retried.
  No new sink opens while one is pending.
- **Commands and observations.** The controller keeps requested and acknowledged
  settings apart; a rejected update stays requested and the Host retries it. A load reply
  delivered after newer observations does not rewind them. A seek resolves true only
  for its own settlement; a superseded, unsettled or disposed seek resolves
  false. A lost transport or silence during playback is fatal and leads to the fallback.
- **Audio clock.** Position comes from the device-consumed frame count, never from
  submitted PCM. Device time beyond the submitted PCM is underrun silence and does not
  count as program audio. On Apple and Windows a lost device timeline is rebuilt at the
  last consumed position with the same settings and play intent, and reported as a
  non-fatal `native-audio-route-changed`.
- **Page documents.** Every bridge fences by document: the execution of a previous page is
  retired before a new page is served.
- **Screen.** WebView keeps the screen on only for its own video. The Windows and macOS engines ask
  the system for the same while a song plays, and give it back with pause, stop or the end.

## Linux GStreamer engine

Requirements (`probe` in `media-engine/src/engine.rs`):

- GStreamer 1.20 or newer from the system; it is not bundled. On Ubuntu the packages
  `gstreamer1.0-plugins-base`, `gstreamer1.0-plugins-good`, `gstreamer1.0-libav` and
  `gstreamer1.0-pulseaudio` supply the needed elements. A song in a codec without a
  decoder falls back to Legacy.
- WebKitGTK with its default DMA-BUF renderer. Only that renderer clears pixels that
  become transparent. With `WEBKIT_DISABLE_DMABUF_RENDERER` or
  `WEBKIT_DISABLE_COMPOSITING_MODE` set, stale page pixels would
  cover the video, so the engine reports `webview-renderer-unsupported`.
- PulseAudio or a compatible server for `pulsesink`; without that element the engine
  takes `alsasink`, then `autoaudiosink`.

`media-engine/` is a standalone Rust crate that runs one pipeline per authorized program,
with independent video and audio branches. Hardware decoders are ranked out.
`src-tauri/src/native_media.rs` hosts it inside the shell process, which owns the windows
and the audio device, and paints the latest frame beneath the transparent WebView. Its
commands are granted only to the main window, except the controller's surface registration.

A PulseAudio sink opens its stream only when the program first plays: the
program prerolls on video while the sink's input is held. libpulse
15.99–16.x reports a stream that was created corked as having played since
its creation (fixed in PulseAudio 17), which otherwise leaves the
sound behind the picture. Loopback HTTP media never uses a proxy from the
environment.

`eos` carries seek sequence numbers and a drain token, so a superseded segment or a retired
pipeline can never complete the current program. Watchdogs bound preroll, stalls and drain.

The live tests are run by hand on CPU decoders with `ffmpeg` and a private
PulseAudio server that has a null sink. The second command drives an assembled shell
on its own Xvfb and also needs `openbox`, `xdotool`, `scrot` and `parec`; its null sink
is `bilikara_lab` unless `BILIKARA_TEST_PULSE_SINK` names another. Neither
qualifies a physical display or audio device.

```sh
CUDA_VISIBLE_DEVICES= BILIKARA_TEST_GSTREAMER_ENGINE=1 BILIKARA_TEST_PULSE_SERVER=unix:/path/to/native \
  cargo test --manifest-path media-engine/Cargo.toml --locked --test live -- --ignored --test-threads=1

CUDA_VISIBLE_DEVICES= BILIKARA_TEST_GSTREAMER_DESKTOP=1 BILIKARA_TEST_TAURI_EXE=/absolute/dist/bilikara/bilikara-desktop \
  BILIKARA_TEST_PULSE_SERVER=unix:/path/to/native npm run test:native-gstreamer-desktop
```

## Android native local playback

Android uses MediaExtractor and MediaCodec for video, the APK's libav/Signalsmith
companion for the independently cached audio, and an AudioTrack
(`HostLocalPlayback.kt`, `AndroidLocalPlayer.kt`).

- The main-frame bridge opens only the exact claimed item's cache files through Rust, which
  pins both inputs until the worker releases the codec, sink and PCM reader.
- AudioTrack's consumed-frame counter drives presentation time; PCM queued ahead
  of that counter cannot confirm playback or EOS. Positive AV Delay inserts opening
  silence; negative delay gives audio its lead with the first video frame held.
  Seeking and delay edits discard queued PCM before rebasing the clock.
- Activity pause stops the sink and resume respects the saved play intent.
- In dual-screen the one MediaCodec switches to the Audience's TextureView; AudioTrack,
  clock and decoder are untouched. Dismissal, display removal or a destroyed Audience
  texture switches back first; only a missing Host surface ends the execution through the
  fallback. The Audience bridge admits the rectangle only from its own lease generation and
  never an engine command.

Hardware acceptance should exercise AAC and FLAC tracks, repeated seek and
resume, both signs of delay, track changes during playback and while paused,
EOS/Next with a transition delay, and fallback under codec failure. Check
fullscreen overlays, background/foreground, display handoff and casting on the same build.
Measure output synchronization on speaker and Bluetooth routes.

## Apple native local playback (iOS and macOS)

Both platforms use `native_local_worker.rs` and `apple_native_media.m`: one dedicated
worker, one AVAssetReader decoder, a bounded `AVSampleBufferDisplayLayer` beneath the main
WKWebView, and an AudioQueue as the audio master. No media pixels or caller paths
cross the WK bridge. The iOS Host runs in-process and opens the claimed program directly;
the macOS shell gets the exact program's pinned artifacts through the private
parent-child boundary described under [Windows](#windows-native-local-playback).

- An external Audience receives the same layer; only the Audience document of the current
  generation may report the rectangle. The layer returns to the Host before the external
  window is torn down. Moving it never counts toward failure.
- iOS pauses and releases its audio queue when the app becomes inactive or audio is
  interrupted. While the phone is locked the Host itself goes on with the song if the user
  allows it, see [iOS Host](ios-host.md). An interruption without permission to resume or a
  media-services reset clears play intent and waits for a new Play action.
  macOS does not suspend playback on ordinary focus changes.
- iOS fails the picture's layer while the app may not decode, and freezes the page with it.
  Neither is a failure of the player: the worker looks at the layer only while the app is on
  the screen, after the reset that flushes it, and the page's deadlines count only the time in
  which it ran (`deadline` in `static/native-playback.js`). The code of a real fallback is in
  the diagnostics as `native_fallback`.

Frame orientation and color, audio clock behavior, interruptions and route changes, stage
transparency, whether the layer keeps its image across screens, and long sessions need
real devices.

## Windows native local playback

Windows uses the same worker and contract as Apple (`native_local_worker.rs`,
`windows_native_media.cpp`). Windows and macOS share the private desktop lease
transport (`desktop_local_input.rs`):

- The shell assigns an ID before acquisition, so a lost reply can be retried for the same
  claim. The Host pins the files until an exact release and rejects an acquire delayed past
  release. Unacknowledged releases are retried and reconciled before another open. A
  confirmed invalid lease stops playback; transient transport failures are retried for a
  bounded time.
- Retirement occurs after the decoder and PCM handles close. Shutdown flushes an
  outstanding Media Foundation read and closes the authorized file handle before the lease
  releases its pins.
- Playback time comes from `IAudioClock` (endpoint latency included), not from buffer
  padding. A stream counts as closed only after `Stop` succeeds or reports a vanished
  endpoint.
- The stage is a DirectComposition visual in a separate borderless surface window directly
  beneath the transparent main window; it never activates or takes input. A visual bound to
  the Wry container itself is clipped by its WebView2 child window, so it can never show
  there. In dual-screen output the same window is placed beneath the Audience window.
  CSS rectangles are converted using WebView zoom and window DPI, and updates that arrive
  out of order are discarded.
- Both windows over the stage have no redirection surface (`WS_EX_NOREDIRECTIONBITMAP`).
  Windows paints the title bar of an undecorated window, and its first white, into that
  surface, and an open stage shows them over the picture.
- A decoder stores whole blocks: 1080 lines arrive as 1088, and the others are green. Only the
  aperture of the media type is shown, or the size in the file where the type names none.
  Pixels that are not square keep their shape.
- The stage is black while a page keeps it open without a song, because the desktop is behind
  it. A lost graphics device is replaced once, with the same picture; a second loss within two
  seconds enters the fallback.
- Decoding has no explicit DXVA device binding, and presentation uploads from CPU memory.

Browser tests can verify the CSS alpha hole, overlay hit testing, geometry updates and
fullscreen layout. WebView2 composition and visible native pixels, monitor
DPI and the OS fullscreen transition, audible output, synchronization and
device changes need real Windows machines.
