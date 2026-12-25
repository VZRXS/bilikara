# Playback execution boundary

Rust AppState remains the business authority. A media backend executes one
authorized program; it never owns a playlist, selects Next, admits artifacts,
changes history, or substitutes a renderer clock for a business generation.
The WebView split player ("Legacy" in the code, **Compatibility mode (WebView)** in
Settings) exists on every platform. Each platform can also have one native engine;
only on Linux is it the default. The renderers under `research/` are not imported by
Host, Remote or native product packages; the WebView "audio first" route there missed
the synchronization limit and must not be enabled.

## Ownership

| Responsibility | Owner and boundary |
| --- | --- |
| Intent entry | Host controls in `static/app.js`; Remote HTTP controls; desktop/iOS/Android presentation commands and native media-session callbacks |
| Admission and business commit | `rust-runtime/src/app_state.rs` and its native-session adapters under the serialized AppState authority; queue version and playback generation protect Next/order changes |
| Renderer binding | `createHostPlaybackSession`, exact program claim and `mountHostPlaybackSessionElements` in `static/app.js`; one video/audio pair, one artifact owner |
| Local media execution | Legacy uses HTML video plus independent HTML audio, with `setSplitPlaybackIntent`, `seekHostPlayer`, startup recovery and `syncSplitPlayer`. A native engine uses the same immutable program/claim through `static/native-playback.js`, with confirmed sink retirement before replacement |
| DSP and volume | Legacy: `ensureAudioPitchSource`, `applyKeyShiftToAudio`, `static/pitch-player.js` and pinned Signalsmith; element volume or the Web Audio gain path. Native engines process pitch and volume themselves |
| Local time mapping | Video remains the navigation/readiness reference. Split synchronization relates it to offset-adjusted audio. Captured Web Audio paths additionally use `static/audio-clock.js` output segments and DSP/alignment latency; an element's read-ahead cursor alone is not audible time |
| Readiness and success | Exact session claim, both metadata/readiness checks and `commitHostPlaybackSessionReadyPaused`; actual playing observation is separate from a successful `play()` Promise |
| EOS and failure | Startup watchdog/recovery and `handleSplitAudioEnded`, or the engine's drained `eos`; both enter the generation-checked `handleLocalPlaybackEnded` transition. The backend only observes EOS |
| Independent Audience | With Legacy a separate muted video in `static/controller.js`, following Host clock publications through `static/presentation-sync.js`; with a native engine only a stage rectangle. It cannot choose Next or write history |
| Receiver-free pipeline | `static/native-output.js` consumes the Rust generation/period/lease-bound output timeline using admitted MSE or system HLS. In independent output the Audience may own the stream's audio while the Host preview is muted |
| Casting (L0/L1/L2) | Rust cast session and the admitted receiver transport, see [casting](cast-media-output.md). While a receiver owns playback the Host uses the Legacy preview path. `experimental_libav/live_audio.rs` is the L1 PCM/TS service, not a local audio sink |
| Window/display lifecycle | Desktop presentation WebView; iOS independent WKWebView scene; Android HostPresentation WebView. OS mirroring and independent extended output remain distinct |
| UI and transport | Host/Remote controls, QR, overlay composition, presentation session/heartbeat, native audio-session policy and authorized network protocols remain outside a replaceable media engine |

## LegacyPlaybackAdapter contract

`static/media-backend.js` exposes `createLegacyPlaybackAdapter`. It is a thin,
generation-bound facade over callbacks owned by the playback session.
It creates no media, timer, command queue, artifact claim or AppState mirror.
`createNativePlaybackAdapter` in `static/native-playback.js` puts a native engine
behind the same contract. The page uses the facade to load an already-mounted pair
after the claim; the other ports are available without rerouting the control graph.

Every operation supplies the complete immutable program identity:

```js
{
  playback_generation, item_id, item_incarnation_id,
  selected_audio_variant_id, artifact_set_id
}
```

The session validates it against current AppState and the exact existing pair.
A stale identity or disposed facade throws synchronously before delegation.
Owners of asynchronous operations keep their own checks after awaits.
The facade returns a delegated synchronous value or the exact delegated Promise;
it does not turn an immediate user-gesture operation into an asynchronous queue.
New observation callbacks run after the owner's synchronous commit on a
microtask, with another identity/disposal check; a callback cannot retire a
session halfway through its readiness commit. This does not queue commands.

| Operation | Domain contract |
| --- | --- |
| `load(identity)` | Start binding/loading the authorized, already-owned program; its owner admits artifacts and handles readiness |
| `play(identity, options)`, `pause(identity)` | Intent and autoplay/manual-start behavior; no readiness or playing guarantee from command return alone |
| `seek(identity, seconds)` | Video-program timeline in seconds; asynchronous settlement and cancellation |
| `setVolume(identity, gain, muted, options)` | Normalized gain (1 = 100%) and mute |
| `setKeyShift(identity, semitones)` | Pitch control, processing and settings admission |
| `setAvDelay(identity, milliseconds)` | Signed AV Delay and settings admission; not a guessed IPC latency |
| `selectAudioVariant(identity, variantId)` | Exact-incarnation Host action, Legacy only; Rust decides the resulting generation/artifact selection |
| `snapshot(identity)` | Program navigation `timeSeconds` (same timeline as seek), separate `audioTimeSeconds` with `audioTimeBasis`, phase/readiness/observed-playing/duration/settings; no media element or native pointer. Neither reported media time nor an output segment is physical microphone/photodiode proof |
| `subscribe(callback)` | Unsubscribe function; observers cannot authorize Next or interfere with execution |
| `stop(identity)`, `dispose()` | Stop through the session's retirement; disposal revokes observers once. Session teardown owns nodes, DSP, pending work and lease release |

Capabilities describe the adapter's implemented operations, not a promise that
every engine/device can activate them. Capability probes and explicit
unavailable/manual-start states still apply. `ready`, observed `playing`, generic
playback `error`, phase changes and drained `eos` are distinct observations.
EOS is not acknowledged by the facade; the Host remains responsible for
generation validation, history and exactly-once advancement.

## Start without a press

The Legacy split player starts by itself. Its start button is the last resort:

| What happens | What the Host does |
| --- | --- |
| Media are not ready when the 3 s startup watchdog ends | The page shows its loading panel, with dual-screen output on the audience's screen. The mounted listeners bind the same claimed program again when the media arrive, restore its position and start it. A paused song stays paused and shows the button |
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

The choice belongs to the device; Remote and Audience never change it. It is stored in

- Linux and Windows: `media-engine-v1.json` beside the shell's other UI preferences;
- macOS and iOS: the user default `bilikaraNativePlaybackEnabled`;
- Android: the private preferences `host-local-playback`.

The row shows the configured engine and, separately, the engine that runs the
program (`data-configured-engine` / `data-active-engine`) plus any fallback. An
engine that cannot run is disabled with its reason: `not-qualified-on-platform`,
`runtime-plugins-missing` or `webview-renderer-unsupported` for GStreamer,
`native-companion-unavailable` or `native-stage-unavailable` for the others.

### Switching and fallback

Changing the engine is a deliberate reload: the current execution retires
and the same claimed program remounts on the selected engine at its preserved
logical position, play/pause intent, volume, mute, selected audio variant, key
shift and AV delay. Program ownership is retained, so AppState refuses to
re-admit a generation this client retired and no Next or history entry is
produced. Observations from the retired engine are dropped by identity.

A fatal engine error or a failed load falls back once to Legacy for the same
claimed program at the preserved position. A GStreamer stall is first answered with
a seek to the current position; the second one in a program falls back. The
fallback stays in effect, and is shown in Settings, until the user
selects an engine again; there is no retry loop and no application restart.

### Common rules of the native engines

- Every command and observation carries the complete program identity; a stale
  identity is rejected (`stale-program`). `eos` is reported once, after picture
  and sound have ended, and is only an observation.
- Frames never cross JavaScript IPC. The page reports the stage rectangle and
  makes that part of its own background transparent; the shell shows the picture
  beneath the page, so controls and overlays stay above it.
- In dual-screen output the Host keeps its engine. The Audience page reports only
  its stage rectangle through `set_media_engine_surface`, and the one decoder's picture
  moves there; the Host stage reports itself hidden, so the picture appears once.
  A hidden, reloaded or closed Audience returns the picture to the Host stage;
  losing it never fails the execution.
- `static/native-playback.js` exposes media-element-shaped facades, so status
  reports, presentation publication and Remote progress read
  `currentTime`/`duration`/`paused` unchanged, while writes go to the engine for
  that exact program.

### Retirement and recovery contract

- **Retirement is confirmed, never assumed.** An execution, or the execution
  of a replaced page document, is retired only when its backend reports the
  audio sink gone. Every replacement waits for that: another native load,
  Legacy, the network-output preview and the AppState ownership release
  (`/api/player/retire-program`). Stop is idempotent. A lost reply, a command
  timeout or a pending sink close is re-confirmed through status
  (`retirement_pending`, `active_execution`) or a repeated stop; the wait never
  ends as failed, so a delayed acknowledgement releases it. After three
  seconds the Host shows `playbackEngine.retirementPending`.
- **Unavailable is not pending.** A backend that cannot run (no companion,
  stage or Host; unsupported platform) answers `native-unavailable`. It never
  started an execution and never fences Legacy. `native-retirement-pending` (with
  `retirement_pending:true`) means a sink exists that is not yet confirmed
  retired. Android, Apple and Windows report fatal errors as `native-*` codes;
  GStreamer has its own, such as `preroll-timeout`, `pipeline-error` and
  `missing-stream`.
- **Unconfirmed sink close (Apple, Windows).** A sink whose stop/dispose fails
  (including the partial sink of a failed open) is kept by the worker and retried
  every 250 ms. No new sink opens while one is pending; retirement completes once a
  retry succeeds.
- **Commands and observations.** A load carries its settings atomically; GStreamer
  must accept them before the load. The controller keeps requested and acknowledged
  settings apart; a rejected update stays requested and the Host retries it. Each
  update carries the complete values and updates are serialized. A load reply
  delivered after newer observations does not rewind them. A seek resolves true only
  for its own settlement; a superseded, unsettled (15 s) or disposed seek resolves
  false. The Apple and Windows worker settles seeks that reach the stream end without
  a picture and seeks issued while the stage is suspended, remembers stopped execution
  IDs so that delayed commands for them are `stale-program`, and drops observations
  before command replies when its queue is full. Its poll failing for 4 s is fatal
  (`native-transport-lost`), as is, on every platform, no observation for 15 s during
  playback (`native-observation-timeout`). Both lead to the Legacy fallback.
- **Audio clock and recovery.** Position comes from the device-consumed
  frame count, never from submitted PCM. Device time that passes beyond the
  submitted PCM is underrun silence and does not count as program audio. On Apple and
  Windows a lost device timeline is rebuilt at the last consumed position, keeping
  signed AV delay, key shift, volume, mute and play intent. Causes include an
  invalidated device, a default-output change, an AudioQueue discontinuity and
  an iOS route or media-services reset. The rebuild is reported as a
  non-fatal `native-audio-route-changed` error observation.
- **Page documents.** Desktop Apple/Windows and iOS bridges fence by
  document epoch. Android names the document in every request and retires the
  previous document's execution before serving a new one. Linux retires the
  running program when the main WebView starts loading a new page; its status
  reports `retirement_pending` until the engine confirms.

## Linux GStreamer engine

Requirements (`probe` in `media-engine/src/engine.rs`):

- GStreamer 1.20 or newer from the system; it is not bundled. On Ubuntu the packages
  `gstreamer1.0-plugins-base`, `gstreamer1.0-plugins-good`, `gstreamer1.0-libav` and
  `gstreamer1.0-pulseaudio` supply the needed elements: software decoders for H.264, AAC and
  FLAC, `qtdemux`, `souphttpsrc` and an audio sink. A song in another codec needs
  its decoder, or that song falls back to Legacy.
- WebKitGTK with its default DMA-BUF renderer. Only that renderer clears pixels that
  become transparent. With `WEBKIT_DISABLE_DMABUF_RENDERER` or
  `WEBKIT_DISABLE_COMPOSITING_MODE` set (to a value other than `0`), stale page pixels would
  cover the video, so the engine reports `webview-renderer-unsupported`.
- PulseAudio or a compatible server for `pulsesink`; without that element the engine
  takes `alsasink`, then `autoaudiosink`.

`media-engine/` is a standalone Rust crate. It runs one pipeline per
authorized program: independent `uridecodebin` video and audio branches, a
Signalsmith pitch element with priming and tail drain, signed AV delay through
sink `ts-offset`, and an appsink that hands BGRx frames to a frame sink.
Hardware decoders are ranked out. The shell runs the pipeline on
the monotonic system clock; the audio sink keeps its default skew slaving.

A PulseAudio sink opens its stream only when the program first plays: the
program prerolls on video while the sink's input is held. libpulse
15.99–16.x reports a stream that was created corked as having played since
its creation (fixed in PulseAudio 17), which otherwise delays the first
samples by the whole paused preroll and leaves the
sound behind the picture. Loopback HTTP media never uses a proxy from the
environment.

`eos` is reported exactly once per program segment (seek sequence numbers and a
drain token), so a superseded segment or a retired pipeline can never complete the
current program. Watchdogs bound preroll (20 s), stalls (5 s) and EOS drain (2.5 s).

`src-tauri/src/native_media.rs` hosts the engine inside the shell process,
which owns the windows and the audio device. Its commands
(`media_engine_command`, `get_media_engine_status`, `get_media_engine_snapshot`,
`set_media_engine_preference`, `set_media_engine_surface`) are granted only to
the main window, except the controller's surface registration. Observations are
emitted to the main window as `media-engine://observation`. The shell paints the
latest frame beneath the transparent WebView in its GTK draw handler
(`CAIRO_OPERATOR_DEST_OVER`, contain-fit with black letterbox).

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
companion for the independently cached audio, and a stereo 48 kHz AudioTrack
(`HostLocalPlayback.kt`, `AndroidLocalPlayer.kt`).

The Android main-frame bridge opens only the exact claimed item's cache files
through Rust. Rust pins both inputs until the worker releases the codec, sink
and PCM reader. MediaCodec renders to a TextureView beneath the Host
stage. AudioTrack's consumed-frame counter drives presentation time; PCM queued ahead
of that counter cannot confirm playback or EOS. Positive AV Delay inserts opening
silence; negative delay gives audio its lead with the first video frame held.
Seeking and delay edits discard queued PCM before rebasing the clock. Changing
tracks claims the replacement generation and keeps the logical position.

Android Activity pause stops the sink and resume respects the saved play
intent. In dual-screen the Presentation window holds a second TextureView
beneath its WebView. While the Audience page reports a visible stage the one
MediaCodec switches to that surface with `setOutputSurface`; the AudioTrack,
clock and decoder are untouched (a paused picture is re-decoded at its
position, and a codec that refuses the new surface is reconfigured). Dismissal,
display removal or a destroyed Audience texture switches back to the Host
surface first; only a missing Host surface ends the execution through the
Legacy fallback. The Audience bridge admits the rectangle only from its
own lease generation and never an engine command.

Hardware acceptance should exercise AAC and FLAC tracks, repeated seek and
resume, both signs of delay, track changes during playback and while paused,
EOS/Next with a transition delay, and fallback under codec failure. Check
portrait, landscape, fullscreen overlays, background/foreground, display
handoff (attach, detach, paused and playing moves) and casting on the same build.
Measure output synchronization on speaker and Bluetooth routes.

## Apple native local playback (iOS and macOS)

Both platforms use `native_local_worker.rs` and `apple_native_media.m`: one dedicated
worker, one AVAssetReader decoder, a bounded `AVSampleBufferDisplayLayer` beneath the main
WKWebView, and an AudioQueue with stereo 48 kHz float PCM from the shared libav/Signalsmith
reader as the audio master. Twelve 1024-frame buffers keep about 250 ms ahead of the
device, and decode work per worker tick is bounded. No media pixels or caller paths
cross the WK bridge. The iOS Host runs in-process and opens the claimed program directly;
the macOS shell gets the exact program's pinned artifacts through the private
parent-child boundary described under [Windows](#windows-native-local-playback).

An external Audience receives the same picture: the stage moves its one matte and
layer beneath the Audience WKWebView, then
re-enqueues the last picture so a paused frame survives the move. Only the
Audience document of the current generation may report the rectangle; the
layer returns to the Host before the external window is torn down. Moving the layer
never bumps the stage generation or counts toward failure.

iOS pauses and releases its audio queue when the app becomes
inactive or audio is interrupted. While the phone is locked the Host itself goes on
with the song if the user allows it, see [iOS Host](ios-host.md). An output-route
change rebuilds the queue at the last consumed position. An interruption without permission to resume or a
media-services reset clears play intent and waits for a new Play action.
macOS does not suspend playback on ordinary focus changes.

Frame orientation and color, audio clock behavior, interruptions and route changes, stage
transparency, whether the layer keeps its image across screens, and long sessions need
real devices.

## Windows native local playback

Windows uses the same worker and contract as Apple (`native_local_worker.rs`,
`windows_native_media.cpp`). Windows and macOS share the private desktop lease
transport (`desktop_local_input.rs`). The shell assigns an ID before acquisition, so
a lost reply can be retried for the same claim. Retirement occurs after the decoder and PCM handles close. The Host
pins the files until an exact release and rejects an acquire delayed past
release. Unacknowledged releases are retried and reconciled before another
open. A confirmed invalid lease stops playback. Transient transport failures
have a bounded retry window.

Media Foundation reads the duplicated authorized file handle using one
outstanding asynchronous sample request. The shared worker polls completed
samples, including flush completion on seek, and can continue to service
audio and commands while a read is outstanding. Source opening and position
changes still call Media Foundation synchronously. Shutdown flushes an
outstanding read and waits for completion, at most 2 s, and closes the
authorized file handle explicitly before the lease releases its pins. WASAPI
uses shared-mode stereo 48 kHz PCM, per-stream volume and about 250 ms of
queued PCM. Playback time comes from `IAudioClock` (device position, endpoint
latency included), not from buffer padding. An invalidated endpoint or a
default render device change rebuilds the stream on the current default
device. A stream counts as closed only after `Stop` succeeds or reports a
vanished endpoint.

The stage is a DirectComposition visual in a separate borderless surface
window kept at the stage rectangle directly beneath the transparent main
window; it never activates or takes input and is hidden while the main window
is hidden, minimized or cloaked (another virtual desktop). A visual bound to
the Wry container itself is clipped by its WebView2 child window, so it can
never show there. The WebView's transparent stage exposes the surface, with
DOM controls painted in the WebView above it. The surface follows main-window
moves, resizes and activation synchronously. CSS rectangles are converted
using WebView zoom and window DPI, and updates that arrive out of order are
discarded. At rest the stage is detached. The native renderer tries a
hardware D3D11 device and then WARP, uploads one RGB32 picture for presentation
and letterboxes in the compositor. GOP preroll does not need RGB32 copies in
the shell, though the Media Foundation reader still produces that format.
The reader has no explicit DXVA device binding and presentation still
uploads from CPU memory. Presentation failure enters the Legacy fallback.

In dual-screen output the same surface window is placed beneath the
(transparent) Audience window at its reported stage, converted with that
WebView's zoom and that window's DPI, and follows the Audience window the same
way; no second composition or upload exists. A hidden or destroyed Audience
returns it beneath the main window.

Browser tests can verify the CSS alpha hole, overlay hit testing, geometry updates and
fullscreen layout. WebView2 composition and visible native pixels, monitor
DPI and the OS fullscreen transition, audible output, synchronization and
device changes need real Windows machines.
