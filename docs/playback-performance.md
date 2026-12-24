# Playback performance measurements

Measure the whole route, and keep product qualification separate from component
profiles. Single-screen playback normally includes one local video decoder and the
separate audio/DSP graph. An independent Audience adds a muted video decoder and
compositor (with a native engine it adds no decoder). DLNA L0 copies compatible H.264/AAC
packets into MPEG-TS; L1 keeps the video packets while decoding, adjusting and encoding
AAC audio; L2 composes and encodes video in real time. Include the local
preview and receiver buffers when comparing configurations.

To record stutter in the desktop App itself, use the built-in
[performance recording](playback-performance-recording.md) (Chinese).

## Reproducible Linux software profile

`scripts/profile-playback.mjs` runs the actual Rust Host and the shipped page in
software-only browsers. It is neither a packaged Tauri launch nor an Android APK, and
it does not cover the L2 cast (`tests/run_cast_l2_endurance.mjs` does). Use the
configured build wrapper/environment and keep outputs, browser caches and temporary
media on the chosen build volume. For example:

```bash
CUDA_VISIBLE_DEVICES='' .tmp/local-build-run.sh node scripts/profile-playback.mjs \
  --profile 1280x720:30 --engine chromium --seconds 60 \
  --modes idle,single,dual,dlna-l0,dlna-l1,native-single,native-dual \
  --output /absolute/path/outside-the-checkout/profile-720p-chromium
```

Compare old and new sources under identical conditions, disclose
differences and never relabel old measurements. Do not run builds or tests during
steady samples; run one profile at a time and record the load of a shared machine.

- **Profiles and engines:** `--profile 1280x720:30`, `1920x1080:30` or
  `1920x1080:60`; `--engine chromium` or `webkit`. WebKit's hardware H.264 plugin
  ranks and Chromium's acceleration are disabled.
- **Duration:** `--seconds` accepts 10–1800; 60 is the ordinary comparison window,
  10 is only a diagnostic. Generation, builds, startup and a 3-second warmup are
  outside the window. `--repeats 3` repeats each mode with fresh Host and browser processes.
- **Same input:** for comparisons across runs use the same explicit
  `--fixture-cache` outside the checkout. The tool keeps the
  synthetic H.264/AAC files and verifies their SHA-256 before reuse; matching
  encoder settings alone do not prove matching input. An incomplete or modified cache
  is rejected. The video targets 2/5/8 Mbit/s for the three profiles, AAC 192 kbit/s.
- **Old frontend:** `--static-dir /baseline-checkout/static` serves a preserved
  frontend through the current Rust fixture. The report records its commit, dirty state and
  tree separately from the tool and Runtime; make sure the Runtime trees match
  before comparing UI changes.
- **Viewports:** `--host-viewport 1280x800` and `--audience-viewport 1920x1080`. Host
  and Audience have separate browser processes so their CPU and memory can be told apart.
- **Fixtures:** the tool builds the native fixture through Cargo unless
  `BILIKARA_TEST_NATIVE_ALPHA_BINARY` names one. The DLNA and native modes need the
  full companion in `BILIKARA_TEST_LIBAV_COMPANION`. `--build-mode` accepts only
  `dev`; a release measurement needs a packaged product launch.

The `native-*` modes select the receiver-free Rust L1 output, fetch its authenticated HLS
and decode it in the shipped sink; without a decoder they are recorded as `UNSUPPORTED`.
The DLNA modes run the Rust cast session with a synthetic
receiver: `dlna-l0` as a file, `dlna-l1` live. The profiler verifies the pipeline
level and that the receiver gets TS bytes in the requested way. An L0 file can
finish transferring before steady sampling starts. A local video that casting paused is
recorded as paused; do not call that an active local preview.

### Diagnostic switches

These change only the measurement page, never the shipped player.

- `--audible` removes Chromium headless's audio mute for an explicitly configured
  laboratory sink. Use the same setting for every compared case. A PulseAudio null
  sink is virtual output.
- `--key-shift N` (−6 to 6) keeps the DSP active; at zero the Web path can bypass it.
- `--dual-experiment baseline|pause|retire|static`: normal dual output; pause only the
  Host video; also release its source; or keep the Audience bridge/overlay without its
  video. Readiness, seek/EOS and restoration can fail then: use `--actions` and inspect
  each outcome, and never call a paused video an optimization.
- `--overlay on|off` adds a synthetic five-row countdown; `--qr-bytes N`
  adds a synthetic data image to attribute serialization cost.
- `--effects baseline|flat` removes CSS blur, shadow and animation.
- `--hls-worker off|on` changes the decoder configuration of the loaded test page. With
  `--worker-policy production` the Host's own CSP applies and blocked workers are
  recorded; `allow-blob` changes only the test document's `worker-src`. Neither proves
  worker support in a packaged App.
- `--actions` records pause/resume, seek, Next, actual EOS and the return
  to single-screen after steady sampling.
- `--frame-observer counters` measures without continuous `requestVideoFrameCallback`
  loops, to check the cost of observing. Zero callback samples then mean "not
  observed", not "no frames".
- `--cpu-profile` captures separate Chromium Host/Audience main-thread samples, with
  script names reduced to known files. It covers no native decoder or Rust thread; keep
  it apart from resource comparisons.

### Reading the report

Reports hold per-process CPU and PSS/RSS, average and p95 CPU, frame callback
intervals, media state, clock drift, JS function samples, DOM mutations, long tasks,
HLS/SourceBuffer activity, Chromium layout counters and delivered TS bytes. They keep
lengths and timings only, no QR, password, authorization or media URLs.

- CPU 100% means one logical core. PSS counts shared pages proportionally; summing RSS
  overestimates memory. CPU of a very short-lived child between samples may be missing.
  The synthetic receiver and the measurement driver are excluded.
- `decoded` is the browser's `totalVideoFrames`, not a decoder thread count. Seek and
  source changes may reset it, so a zero or negative difference is not evidence.
- The Node relay's round trip and message age are fixture IPC, not OS bridge latency.
- Physical presentation, audible output, hardware decoding, audio underruns and native
  CPU flamegraphs are not measured. An empty error list never proves them.
- No CPU threshold is a CI gate. `tests/presentation_timing_browser.test.mjs` owns the
  mandatory clock/PCM assertions; a performance sample does not replace it.

## Research comparisons on virtual output

`scripts/compare-media-round-a.mjs` compares a preserved production frontend (`a0`),
the isolated WebView audio-first harness (`a1`) and the standalone GStreamer renderer
(`a2`) from `research/`. It needs `--output`, `--sdk`, `--binary`, `--fixture-cache`
(filled by the 720p30 profile above), `--baseline` and `--baseline-static`. The scopes
differ: `a1` has a stripped page and `a2` no Host, Audience or IPC, so their totals
cannot become a product-wide saving. `--approaches a1,a1-shadow` isolates the cost of
one extra hidden video inside the same harness; that cost is real, but it does not
prove that a hidden production video can be removed safely.

`scripts/validate-media-timing.mjs` correlates picture and sound:

```bash
node scripts/validate-media-timing.mjs --sdk /absolute/sdk --output /absolute/evidence \
  --seconds 180 --repeats 3 --engines chromium,webkit,native --binary /absolute/renderer
```

`a0-chromium` and `a0-webkit` select the production page. `--delay-ms` sets the initial
signed offset, `--key-shift` the pitch, `--clock sink|system` the native clock (check the
reported one). `--seconds` accepts up to 7200 for a software soak.

The fixture contains a frame barcode and PCM pulses identified by frequency.
Browser clocks are calibrated to Node's monotonic clock with their round-trip
uncertainty; X11 observations keep their request/response interval; PCM is mapped from
sample indices through the audio-server pipe. An unknown fixed server/pipe
latency remains. Never use separate `Date.now()` values as a shared clock or subtract an
unmeasured latency to obtain a pass.

Report separately: barcode versus media timestamp, PCM onset, compositor callback or
X11 pixel, expected-display time, fixed offset, drift over the run (its value depends on the
fitting method) and temporary recovery. Native steady sampling begins after actual sink PCM
plus warmup. The 80 ms limit is a diagnostic gate on virtual output, not lip-sync
acceptance. Callback stalls, missing pulses, uncertainty and failed gates must stay visible.

## Android and desktop product measurements

On Android, record APK commit/hash, ABI, signature mode, Android version,
WebView package/version, display dimensions and thermal/power state. Include
the Host app and its isolated WebView renderers, native runtime, Audience and
media components. Use owned-process CPU/PSS samples and process-targeted
Perfetto/Android Studio traces; distinguish UI frame times from presented video
frames. A headless software-rendered emulator can expose WebView CPU/heap,
decoder stalls and relative costs. It cannot model ARM hardware decoding,
GPU/codec power, temperature, physical external displays or complete native
product overhead when only the current Web UI is under test.

For Windows, profile the extracted native app, its Host and all WebView2 child
processes, including Video Decode/Encode/3D GPU engines. For macOS, include the
native shell, Host and WebKit processes with Time Profiler/VM measurements.
Keep single/dual output, 720p30/1080p30/1080p60, DSP bypass/on, and concurrent
download/automatic analysis as separate scenarios. Measure CPU core-ms/s,
private/PSS memory, presented/dropped frames, drift, stall/recovery p50/p95,
audio underruns, output queue/backpressure, power and temperature. Include idle
and warm-cache baselines; repeat sustained tests for at least 30 minutes on
the actual candidate hardware and operating system.

Do not translate a Linux CPU percentage, emulator vCPU count or DevTools CPU
throttling factor into a named ARM/Intel/AMD minimum. A minimum recommendation
needs sustained acceptable playback/interaction with memory and thermal
headroom on actual low-end devices. Hardware H.264/AAC support, available RAM
after OS/background processes, two-decoder admission and receiver/network
capacity are independent constraints. State provisional assumptions and avoid
claiming that a successful compile or a short software profile qualifies them.

## iOS AirPlay comparison

Physical iPhone/iPad transmission is required. Linux WebKit and Simulator can
exercise the shared media/state logic but cannot certify the AirPlay encoder,
AVAudioSession route, radio/network, receiver decode or end-to-end AV delay.
Use the same cached, time-coded sample and OS/app version across:

- single-screen local playback;
- system screen mirroring;
- independent UIKit Audience output;
- video-element handoff control/default arms, separately from DLNA;
- the Windows AirPlay server and a second known receiver/network, preferably
  with a wired comparison where supported.

Collect the bounded application playback trace, sender device CPU/memory,
receiver process CPU/memory and actual presented timestamps. Bind symptom
occurrence to repeated Next, Seek, audio-track/output switches and foreground
return. External time-coded observation is needed for physical display/audio
latency; software clock equality alone does not measure lip sync. Keep video
handoff, system mirror/independent display and native DLNA as separate routes.
Do not infer an app root cause solely from a Windows receiver stutter report.
