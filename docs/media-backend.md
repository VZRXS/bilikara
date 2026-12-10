# Playback execution boundary

Rust AppState remains the business authority. A media backend executes one
authorized program; it never owns a playlist, selects Next, admits artifacts,
changes history, or substitutes a renderer clock for a business generation.
The WebView split player remains available as Legacy / Compatibility Mode. The
Linux desktop preview adds GStreamer; other platforms have explicitly admitted
experimental native candidates described below, with Legacy defaults. Experimental
renderers under `research/` are not imported by Host, Remote or native product
packages.

## Current ownership

| Responsibility | Current owner and boundary |
| --- | --- |
| Intent entry | Host controls in `static/app.js`; Remote HTTP controls; desktop/iOS/Android presentation commands and native media-session callbacks |
| Admission and business commit | `rust-runtime/src/app_state.rs` and its native-session adapters under the serialized AppState authority; queue version and playback generation protect Next/order changes |
| Renderer binding | `createHostPlaybackSession`, exact program claim and `mountHostPlaybackSessionElements` in `static/app.js`; one existing video/audio pair, one artifact owner |
| Local media execution | Legacy uses HTML video plus independent HTML audio in the existing pair, with `setSplitPlaybackIntent`, `seekHostPlayer`, startup recovery and `syncSplitPlayer`. An admitted native candidate uses the same immutable program/claim and native-playback facade, with confirmed sink retirement before replacement. |
| DSP and volume | `ensureAudioPitchSource`, `applyKeyShiftToAudio`, `static/pitch-player.js` and pinned Signalsmith; native element volume or the existing Web Audio gain path |
| Local time mapping | Video remains the navigation/readiness reference. Split synchronization relates it to offset-adjusted audio. Captured Web Audio paths additionally use `static/audio-clock.js` output segments and DSP/alignment latency; an element's read-ahead cursor alone is not audible time |
| Readiness and success | Exact session claim, both metadata/readiness checks and `commitHostPlaybackSessionReadyPaused`; actual playing observation is separate from a successful `play()` Promise |
| EOS and failure | Existing startup watchdog/recovery and `handleSplitAudioEnded`; capture, pitch and alignment tails drain before the existing Host generation-checked transition. The backend only observes EOS |
| Ordinary independent Audience | Separate muted video in `static/controller.js`, following Host clock publications through `static/presentation-sync.js`; it cannot choose Next or write history |
| Native HLS preview | `static/native-output.js` consumes the Rust generation/period/lease-bound output timeline using admitted MSE or system HLS. In independent output the Audience may own the stream's audio while Host preview is muted; this differs from ordinary split output |
| DLNA L0/L1 | Rust Native Host Pure K/output services and the admitted receiver transport. L0 packet delivery and L1 audio processing/TS timestamps are not equivalent to local WebView execution. `experimental_libav/live_audio.rs` is an existing L1 PCM/TS service, not a local platform audio sink |
| Window/display lifecycle | Desktop presentation WebView; iOS independent WKWebView scene; Android HostPresentation WebView. OS mirroring and independent extended output remain distinct |
| UI and transport | Host/Remote controls, QR, overlay composition, presentation session/heartbeat, native audio-session policy and authorized network protocols remain outside a replaceable media engine |

The reusable pieces are immutable program identity, exact artifact lifetime
claims, application settings, backend observations, the shared clock-correction
policy and pinned DSP assets. Existing WebKit startup/seek/readiness execution is
implementation-specific and is not a portable media engine.

## Minimal LegacyPlaybackAdapter contract (MEDIA-ARCH-01/02/07)

`static/media-backend.js` exposes `createLegacyPlaybackAdapter`. It is a thin,
generation-bound facade over callbacks owned by the existing playback session.
It creates no media, timer, command queue, artifact claim or AppState mirror.
Production uses it for loading an already-mounted pair after the original claim;
other ports are available without rerouting the entire existing control graph.

Every operation supplies the complete immutable program identity:

```js
{
  playback_generation, item_id, item_incarnation_id,
  selected_audio_variant_id, artifact_set_id
}
```

The session validates it against current AppState and the exact existing pair.
A stale identity or disposed facade throws synchronously before delegation.
Owners of asynchronous operations retain their existing checks after awaits.
The facade returns a delegated synchronous value or the exact delegated Promise;
it does not turn an immediate user-gesture operation into an asynchronous queue.
New observation callbacks run after the owner's synchronous commit on a
microtask, with another identity/disposal check; a callback cannot retire a
session halfway through its readiness commit. This does not queue commands.

| Operation | Domain contract |
| --- | --- |
| `load(identity)` | Start binding/loading the authorized, already-owned program; existing owner admits artifacts and handles readiness |
| `play(identity, options)`, `pause(identity)` | Existing intent and autoplay/manual-start behavior; no readiness or playing guarantee from command return alone |
| `seek(identity, seconds)` | Video-program timeline in seconds; existing asynchronous settlement/cancellation semantics |
| `setVolume(identity, gain, muted, options)` | Existing normalized gain (1 = 100%) and mute/settings orchestration |
| `setKeyShift(identity, semitones)` | Existing pitch control, processing and settings admission |
| `setAvDelay(identity, milliseconds)` | Existing signed AV Delay and settings admission; not a guessed IPC latency |
| `selectAudioVariant(identity, variantId)` | Existing exact-incarnation Host action; Rust decides the resulting generation/artifact selection |
| `snapshot(identity)` | Program navigation `timeSeconds` (same timeline as seek), separate `audioTimeSeconds` with `audioTimeBasis`, phase/readiness/observed-playing/duration/settings; no media element or native pointer. Neither reported media time nor an output segment is physical microphone/photodiode proof |
| `subscribe(callback)` | Unsubscribe function; observers cannot authorize Next or interfere with execution |
| `stop(identity)`, `dispose()` | Stop through the existing session's retirement; disposal revokes observers once. Existing session teardown owns nodes, DSP, pending work and lease release |

Capabilities describe the adapter's implemented operations, not a promise that
every engine/device can activate them. Existing capability probes and explicit
unavailable/manual-start states still apply. `ready`, observed `playing`, generic
playback `error`, phase changes and drained `eos` are distinct observations.
EOS is not acknowledged by the facade; the existing Host remains responsible for
generation validation, history and exactly-once advancement.

## Playback engine selection

Settings → *Playback & downloads* → *Playback engine* exposes **Legacy / Compatibility Mode**
and the native candidate admitted for the current platform. GStreamer was
introduced in the Linux v0.9 Preview 1 artifact; the Android/Apple/Windows
candidates below have separate capability and device-validation boundaries.
The desktop runtime popover and phone My retain quality/Hi-Res quick controls
and a shortcut to this Settings group; moving the engine selector does not
change its admission or persistence owner.
The preference is persisted by the desktop shell in `media-engine-v1.json`
beside the Host UI preferences; Remote and Audience never change it. The row
shows the configured preference and, separately, the engine that currently runs
the program (`data-configured-engine` / `data-active-engine`) plus any fallback.
An engine the build or device cannot run is shown disabled with its reason
(`not-qualified-on-platform`, `runtime-plugins-missing` or
`webview-renderer-unsupported`) and never selected.

| Platform | Native candidate / admission | Default |
| --- | --- | --- |
| Linux x86_64 desktop preview | GStreamer, when system GStreamer 1.20+ and base/good/libav plugins exist and WebKitGTK uses its default DMA-BUF renderer | GStreamer |
| Android | Android native (experimental), with the compatible companion and actual native stage/codec capability | Legacy |
| iOS | iOS native (experimental), with the bundled companion and attached UIKit stage; compile-only/simulator builds without the companion retain Legacy | Legacy |
| macOS / Windows | Platform-native experimental candidate under the private shell program/artifact lease and actual native capability checks | Legacy |

GStreamer itself is not the Android/Apple/Windows candidate. A visible option
or successful software check does not establish physical output, hardware
decoding or device qualification; see each platform section below.

### Architecture

- `media-engine/` is a standalone Rust crate. It runs one pipeline per
  authorized program: independent `uridecodebin` video and audio branches, a
  Signalsmith pitch element with priming and tail drain, signed AV delay through
  sink `ts-offset`, and an appsink that hands BGRx frames to a frame sink.
  Hardware decoders are ranked out by default. The shell runs the pipeline on
  the monotonic system clock; the audio sink keeps its default skew slaving.
- A PulseAudio sink opens its stream only when the program first plays: the
  program prerolls on video while the sink's input is held. libpulse
  15.99–16.x reports a stream that was created corked as having played since
  its creation (fixed in PulseAudio 17), which otherwise delays the first
  samples by the whole paused preroll — the Host countdown — and leaves the
  sound behind the picture. Loopback HTTP media never uses a proxy from the
  environment.
- Every command and observation carries the complete program identity. The
  engine rejects stale identities (`stale-program`) and reports `eos` exactly
  once per program segment (seek sequence numbers and a drain token), so a
  superseded segment or a retired pipeline can never complete the current
  program. Watchdogs bound preroll (20 s), stalls (5 s) and EOS drain (2.5 s).
- `src-tauri/src/native_media.rs` hosts the engine inside the shell process,
  which owns the windows and the audio device. Tauri commands
  (`media_engine_command`, `get_media_engine_status`, `get_media_engine_snapshot`,
  `set_media_engine_preference`, `set_media_engine_surface`) are granted only to
  the main window, except the controller's surface registration. Observations are
  emitted to the main window as `media-engine://observation`.
- Frames never cross JavaScript IPC. The shell paints the latest frame beneath
  the transparent WebView in its GTK draw handler (`CAIRO_OPERATOR_DEST_OVER`,
  contain-fit with black letterbox). Only WebKitGTK's DMA-BUF renderer clears
  pixels that become transparent; with `WEBKIT_DISABLE_DMABUF_RENDERER` or
  `WEBKIT_DISABLE_COMPOSITING_MODE` set, stale page pixels would cover the
  video, so the engine reports `webview-renderer-unsupported` instead. The page only reports the stage rectangle
  and punches a transparent hole into its own stage background, so DOM controls
  and overlays stay above the video. Moving the video between the Host stage and
  the Audience window changes only the paint target; it never creates another
  decoder. Every native engine (GStreamer, Windows, macOS, Android, iOS)
  follows this rule in dual-screen stage-only composition: the Host keeps its
  selected engine, the Audience scene carries `nativeSurface`, the Audience page
  reports only its stage rectangle through `set_media_engine_surface`, and the
  Host stage reports itself hidden so the picture appears once. A hidden,
  reloaded or closed Audience returns the picture to the Host stage; losing it
  never fails the execution.
- `static/native-playback.js` exposes media-element-shaped facades over one
  native controller, so existing status reports, presentation publication and
  Remote progress read `currentTime`/`duration`/`paused` unchanged, while writes
  are routed to the engine for that exact program.

### Ownership

Rust AppState remains the only business authority. The Host page claims the
program exactly as for Legacy and binds the claimed program to the engine. The
engine executes it; `eos` is only an observation that enters the existing
generation-checked `handleLocalPlaybackEnded` transition. The engine never
selects Next, reorders the queue, writes history or admits media. Network output
(DLNA/Pure K) keeps its own authority: while a receiver owns playback the Host
uses the existing Legacy preview path.

### Switching and fallback

Changing the preference is a deliberate reload: the current execution retires
and the same claimed program remounts on the selected engine at its preserved
logical position, play/pause intent, volume, mute, selected audio variant, key
shift and AV delay. Program ownership is retained, so AppState refuses to
re-admit a generation this client retired and no Next or history entry is
produced. Observations from the retired engine are dropped by identity.

A fatal engine error, a failed load or a second stall within one program falls
back once to Legacy for the same claimed program at the preserved position. The
fallback stays in effect, and is shown in Settings, until the user explicitly
selects the native engine again; there is no retry loop and no application restart.

### Retirement and recovery contract (every native engine)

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
  stage or Host; unsupported platform) answers `native-unavailable` with a
  `reason` and `retirement_pending:false`. It never started an execution and
  never fences Legacy. `native-retirement-pending` (with
  `retirement_pending:true`) means a sink exists that is not yet confirmed
  retired. Fatal execution errors use `native-*` codes on every platform.
- **Unconfirmed sink close.** A sink whose stop/dispose fails (including the
  partial sink of a failed open) is kept by the worker and retried every
  250 ms. No new sink opens while one is pending; retirement completes once a
  retry succeeds.
- **Commands and observations.** Load carries its settings atomically. The
  controller keeps requested and acknowledged settings apart; a rejected
  update stays requested and the Host retries it. Each update carries the
  complete values and updates are serialized. A load reply delivered after
  newer observations does not rewind them. A seek resolves true only for its
  own settlement; a superseded, unsettled (15 s) or disposed seek resolves
  false. Workers settle seeks that reach the stream end without a picture and
  seeks issued while the stage is suspended. Stopped execution IDs are
  tombstoned, so delayed load, settings, play, pause and seek commands for
  them are `stale-program`. Bounded event queues drop observations before
  command replies. Poll failures for 4 s or no observation for 15 s during
  playback become fatal `native-transport-lost` /
  `native-observation-timeout`, followed by the same fenced Legacy fallback.
- **Audio clock and recovery.** Position comes from the device-consumed
  frame count, never from submitted PCM. Device time that passes beyond the
  submitted PCM is underrun silence and does not count as program audio. A
  lost device timeline is rebuilt at the last consumed position, keeping
  signed AV delay, key shift, volume, mute and play intent. Causes include an
  invalidated device, a default-output change, an AudioQueue discontinuity and
  an iOS route or media-services reset. The rebuild is reported as a
  non-fatal `native-audio-route-changed` error observation. EOS still needs
  both video end and audio drain.
- **Page documents.** Desktop Apple/Windows and iOS bridges fence by
  document epoch. Android names the document in every request and retires the
  previous document's execution before serving a new one. Linux retires the
  running program when the main WebView starts loading a new page; its status
  reports `retirement_pending` until the engine confirms.

### Rollback

Selecting Legacy / Compatibility Mode restores the WebView split player; the
Legacy path itself is unchanged. The Audio-First test harness from Round A
remains research-only and is not a product path. Physical display, audio device,
hot-plug and long-session acceptance on real hardware are separate from the
virtual-output tests (see the platform qualification in the
[v0.9 Preview 1 release notes](releases/v0.9.0-preview.1.md)). [Round A validation](round-a-validation.md) records the earlier
prototype results that this engine replaces.

### Android native local playback (experimental)

Choose **Android native (experimental)** under *Playback engine* on an
eligible Android Host. New installations use Legacy. Android uses
MediaExtractor and MediaCodec for video, the APK's libav/Signalsmith component
for independently cached audio, and a stereo 48 kHz AudioTrack. The Linux
GStreamer implementation depends on a different plugin, sink and compositor
chain. Both implementations use the same native controller and AppState
program claim in the Host page.

The Android main-frame bridge opens only the exact claimed item's cache files
through Rust. Rust pins both inputs until the worker releases the codec, sink
and PCM reader. Android MediaCodec renders to a TextureView beneath the Host
stage. The WebView supplies geometry, controls and overlays. AudioTrack's
consumed-frame counter drives presentation time; PCM queued ahead of that
counter cannot confirm playback or EOS. Positive AV Delay inserts opening
silence; negative delay gives audio its lead with the first video frame held.
Seeking and delay edits discard queued PCM before rebasing the clock. Changing
tracks claims the replacement generation and keeps the existing logical
position. The native worker reports EOS after decoder completion and sink
drain; the normal Host transition checks the generation and submits Next.

Android Activity pause stops the sink and resume respects the saved play
intent. In dual-screen the Presentation window holds a second TextureView
beneath its WebView. While the Audience page reports a visible stage the one
MediaCodec switches to that surface with `setOutputSurface`; the AudioTrack,
clock and decoder are untouched (a paused picture is re-decoded at its
position, and a codec that refuses the new surface is reconfigured). Dismissal,
display removal or a destroyed Audience texture switches back to the Host
surface first; only a missing Host surface ends the execution through the
fenced Legacy fallback. The Audience bridge admits the rectangle only from its
own lease generation and never an engine command.
A native execution stops and acknowledges retirement before the same program
can start in Legacy. If teardown cannot be confirmed, the Host keeps playback
stopped rather than starting a competing sink, and keeps confirming (see the
retirement contract). Network output keeps its existing Rust session and service.

Hardware acceptance should exercise AAC and FLAC tracks, repeated seek and
resume, both signs of delay, track changes during playback and while paused,
EOS/Next with a transition delay, and fallback under codec failure. Check
portrait, landscape, fullscreen overlays, background/foreground, display
handoff and DLNA/Pure K on the same build. Measure output synchronization on
speaker and Bluetooth routes. Native rendering on a separate Audience display
also needs physical presentation-display acceptance (attach, detach, paused
and playing moves).


### iOS native local playback (experimental candidate)

The ARM64 device build contains the same LocalProgram claim, immutable cache
pins, companion ABI and libav/Signalsmith PCM processing as Android. The Host
can select **iOS native (experimental)** in Playback engine; Legacy remains
the default. The embedded companion must negotiate successfully and the
owned UIKit stage must be attached. Simulator/compile-only builds without
the companion keep Legacy.

The iOS shell owns a single dedicated media worker. AVFoundation's
AVAssetReader decodes the authorized cached video; the bounded
AVSampleBufferDisplayLayer stage sits beneath the main WKWebView. AudioQueue
consumes stereo 48 kHz float PCM from the shared reader, with a fixed four
buffer queue and sample-time audio master. Signed offsets, pitch changes,
seek, pause, volume and drained EOS follow the existing Native Playback
contract. UIKit work stays on main; no media pixels or caller paths cross
the WK bridge. A document epoch and execution identity fence replies,
observations and teardown. The Host waits for native audio disposal before mounting Legacy, another
native execution, or a local network preview. A new Apple or Windows Host
document also waits for the previous document's worker to confirm retirement.
A missing or timed-out stop acknowledgement keeps replacement playback
fenced while the bridge re-confirms through status. A failed AudioQueue
disposal is retried by the worker; new audio stays fenced until it succeeds.
An AudioQueue timeline discontinuity after rendering starts rebuilds the
queue at the last consumed position. Decode work per worker tick is bounded,
and twelve 1024-frame buffers keep about 250 ms ahead of the device.

An independent external Audience receives the same picture without a second
decoder: its page reports its stage rectangle, and the stage moves its one
matte and `AVSampleBufferDisplayLayer` beneath the Audience WKWebView, then
re-enqueues the last picture so a paused frame survives the move. Only the
Audience document of the current generation may report it; `stop` returns the
layer to the Host before the external window is torn down. Moving the layer
never bumps the stage generation or counts toward failure. Whether the layer
keeps its image across screens still needs device acceptance. System mirroring
is different.
The iOS adapter pauses and releases its audio queue when the app becomes
inactive or audio is interrupted. An output-route change rebuilds the queue at
the last consumed position. An interruption without permission to resume or a
media-services reset clears play intent and waits for a new Play action.
Background playback is not promised.

Apple SDK compilation, output-frame orientation/color, audio clock behavior,
interruption/route changes, stage transparency and thermal/long-session
performance remain unqualified until real device and receiver tests.


### Shared Apple Native candidate (macOS/iOS)

Both Apple platforms use `native_local_worker.rs` and
`apple_native_media.m`: one AVAssetReader decoder, sample-buffer display
layer, bounded AudioQueue output and audio-master timeline. The separate
iOS Host remains in-process; the macOS shell obtains the exact current
program's pinned artifacts through the existing private parent-child
shutdown-token boundary. The same libav PCM ABI processes audio locally.
macOS uses AppKit and WKWebView transparency instead of UIKit, and does
not suspend playback on ordinary application focus changes. Both platforms
use the shared libav VideoToolbox L2 path where the bundled encoder admits
it. Legacy remains default for these unqualified Native candidates.
macOS dual-screen moves the same matte and layer beneath the Audience
WKWebView (made transparent only while it owns the picture); a closing
Audience window hands the picture back before its views go. Apple SDK,
packaging, audio-clock, physical frame delivery and receiver acceptance remain
outstanding.

### Windows Native candidate

Windows uses the same document/command worker, exact program claim,
libav/Signalsmith PCM, signed delay, settings and drained EOS contract as
Apple. Windows and macOS share the private desktop lease transport. The shell
assigns an ID before acquisition, so a lost reply can be retried for the same
claim. Retirement occurs after the decoder and PCM handles close. The Host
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
using WebView zoom and window DPI. The desktop bridge discards geometry updates that arrive out of
order. At rest the stage is detached. The native renderer tries a
hardware D3D11 device and then WARP, uploads one RGB32 picture for presentation
and letterboxes in the compositor. GOP preroll does not need RGB32 copies in
the shell, though the Media Foundation reader still produces that format.
The reader has no explicit DXVA device binding and presentation still
uploads from CPU memory. Presentation failure enters the existing fenced Legacy fallback. Legacy remains the
default. In dual-screen the same surface window is placed beneath the
(transparent) Audience window at its reported stage, converted with that
WebView's zoom and that window's DPI, and follows the Audience window the same
way; no second composition or upload exists. A hidden or destroyed Audience
returns it beneath the main window.

The Windows GNU Rust check and standalone x64 PE media-adapter link are
cross-toolchain checks. Browser tests can verify the Windows CSS alpha hole,
overlay hit testing, geometry updates and fullscreen layout. Product link on
MSVC x64 and ARM64, WebView2 composition and visible native pixels, monitor
DPI and the OS fullscreen transition, audible output, synchronization and
device changes still require Windows validation.
