# Playback performance measurements

Measure the whole route, and keep product qualification separate from component
profiles. Single-screen playback normally includes one local video decoder and the
separate audio/DSP graph. An independent Audience adds a muted video decoder and
compositor (with a native engine it adds no decoder). DLNA L0 copies compatible packets
into MPEG-TS; L1 keeps the video packets while processing and encoding audio; L2 composes
and encodes video in real time. Include the local preview and receiver buffers when
comparing configurations.

## Recording in the desktop App

Settings → *Advanced & system maintenance* → **开始性能记录** (start performance
recording) records video frame gaps, main-thread time and stage layout while a song plays,
for stutter such as after moving the window to another monitor. It counts the video of the
page, so it needs the engine *Compatibility mode (WebView)*. Nothing is uploaded: the result
is `frontend.playback_performance` in the `runtime-state.json` of a diagnostic ZIP and in the
copied report. Only the last recording is kept, and reopening the Host clears it.

1. Cache a song, play it, record about a minute and export after every recording.
2. To compare two cases, play the same part of the same song and change one condition only.
   Keep window size and state equal between monitors.
3. **冻结舞台布局（对照）** (freeze the stage layout) stops stage measurements, to see
   whether layout matters. Switch it off afterwards.
4. Note when the stutter occurred and the settings for VRR, G-Sync or FreeSync; the
   refresh rate in the report is only the display mode's nominal value.

Reading it: a busy main thread also lengthens the gaps between frame callbacks, so compare
`frames` with the `dropped` and `total` counts. `layout.measurements` can be aligned with a
stall (`at_ms - gap_ms` to `at_ms`). Unavailable system facts are `null`.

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

- **Same input:** for comparisons across runs use the same explicit
  `--fixture-cache` outside the checkout. The tool verifies the SHA-256 of the kept files;
  matching encoder settings alone do not prove matching input.
- **Duration:** 60 seconds is the ordinary comparison window, 10 is only a diagnostic.
  `--repeats 3` repeats each mode with fresh Host and browser processes.
- **Old frontend:** `--static-dir /baseline-checkout/static` serves a preserved
  frontend through the current Rust fixture. Make sure the Runtime trees in the report match
  before comparing UI changes.
- **Fixtures:** the tool builds the native fixture through Cargo unless
  `BILIKARA_TEST_NATIVE_ALPHA_BINARY` names one. The DLNA and native modes need the
  full companion in `BILIKARA_TEST_LIBAV_COMPANION`. A release measurement needs a packaged
  product launch.

The `native-*` modes select the receiver-free Rust L1 output; without a decoder they are
recorded as `UNSUPPORTED`. The DLNA modes run the Rust cast session with a synthetic
receiver: `dlna-l0` as a file, `dlna-l1` live. An L0 file can finish transferring before
steady sampling starts. A local video that casting paused is recorded as paused; do not
call that an active local preview.

### Diagnostic switches

These change only the measurement page, never the shipped player.

- `--audible` removes Chromium headless's audio mute for an explicitly configured
  laboratory sink. Use the same setting for every compared case.
- `--key-shift N` keeps the DSP active; at zero the Web path can bypass it.
- `--dual-experiment baseline|pause|retire|static` pauses or removes one of the two videos.
  Readiness, seek/EOS and restoration can fail then: use `--actions` and inspect
  each outcome, and never call a paused video an optimization.
- `--overlay`, `--qr-bytes`, `--effects` and `--hls-worker` isolate the cost of a countdown,
  of serialization, of CSS effects and of the HLS worker. `--worker-policy allow-blob` changes
  only the test document; it does not prove worker support in a packaged App.
- `--actions` records pause/resume, seek, Next, actual EOS and the return
  to single-screen after steady sampling.
- `--frame-observer counters` measures without continuous frame callbacks, to check the cost
  of observing. Zero callback samples then mean "not observed", not "no frames".
- `--cpu-profile` samples the main threads of Chromium's Host and Audience. It covers no
  native decoder or Rust thread; keep it apart from resource comparisons.

### Reading the report

- CPU 100% means one logical core. PSS counts shared pages proportionally; summing RSS
  overestimates memory. The synthetic receiver and the measurement driver are excluded.
- `decoded` is the browser's `totalVideoFrames`, not a decoder thread count. Seek and
  source changes may reset it.
- The Node relay's round trip and message age are fixture IPC, not OS bridge latency.
- Physical presentation, audible output, hardware decoding, audio underruns and native
  CPU flamegraphs are not measured. An empty error list never proves them.
- No CPU threshold is a CI gate. `tests/presentation_timing_browser.test.mjs` owns the
  mandatory clock/PCM assertions.

## Research comparisons on virtual output

`scripts/compare-media-round-a.mjs` compares a preserved production frontend (`a0`),
the isolated WebView audio-first harness (`a1`) and the standalone GStreamer renderer
(`a2`) from `research/`. The scopes differ: `a1` has a stripped page and `a2` no Host,
Audience or IPC, so their totals cannot become a product-wide saving. The cost of one extra
hidden video (`a1-shadow`) does not prove that a hidden production video can be removed safely.

`scripts/validate-media-timing.mjs` correlates picture and sound:

```bash
node scripts/validate-media-timing.mjs --sdk /absolute/sdk --output /absolute/evidence \
  --seconds 180 --repeats 3 --engines chromium,webkit,native --binary /absolute/renderer
```

`a0-chromium` and `a0-webkit` select the production page. The fixture contains a frame
barcode and PCM pulses identified by frequency. Browser clocks are calibrated to Node's
monotonic clock with their round-trip uncertainty; an unknown fixed latency of audio server
and pipe remains. Never use separate `Date.now()` values as a shared clock or subtract an
unmeasured latency to obtain a pass.

Report fixed offset, drift over the run and temporary recovery separately. The 80 ms limit is
a diagnostic gate on virtual output, not lip-sync acceptance. Callback stalls, missing pulses,
uncertainty and failed gates must stay visible.

## Android and desktop product measurements

On Android, record APK commit/hash, ABI, signature mode, Android version,
WebView package/version, display dimensions and thermal/power state. Include
the Host app and its isolated WebView renderers, native runtime, Audience and
media components. Distinguish UI frame times from presented video frames. An emulator can
expose WebView CPU/heap, decoder stalls and relative costs. It cannot model ARM hardware
decoding, GPU/codec power, temperature or physical external displays.

For Windows, profile the extracted native app, its Host and all WebView2 child
processes, including the video and 3D GPU engines. For macOS, include the
native shell, Host and WebKit processes. Keep single/dual output, 720p30/1080p30/1080p60,
DSP bypass/on, and concurrent download/automatic analysis as separate scenarios, with idle
and warm-cache baselines. Repeat sustained tests for at least 30 minutes on
the actual candidate hardware and operating system.

Do not translate a Linux CPU percentage, emulator vCPU count or DevTools CPU
throttling factor into a named ARM/Intel/AMD minimum. A minimum recommendation
needs sustained acceptable playback/interaction with memory and thermal
headroom on actual low-end devices.

## iOS AirPlay comparison

Physical iPhone/iPad transmission is required. Linux WebKit and Simulator
cannot certify the AirPlay encoder, AVAudioSession route, radio/network, receiver decode or
end-to-end AV delay. Use the same cached, time-coded sample and OS/app version across
single-screen local playback, system screen mirroring, independent UIKit Audience output,
video-element handoff (separately from DLNA), the Windows AirPlay server and a second known
receiver/network.

Bind symptoms to repeated Next, Seek, audio-track/output switches and foreground
return. External time-coded observation is needed for physical display/audio
latency; software clock equality alone does not measure lip sync. Do not infer an app root
cause solely from a Windows receiver stutter report.
