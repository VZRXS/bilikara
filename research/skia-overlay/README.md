# Skia overlay experiment (R49)

Draws one real overlay state (a request notice and an operation card, project
font, theme colors, 18px corners) with official Skia through
[rust-skia](https://github.com/rust-skia/rust-skia), into a transparent GPU
texture that the platform owns and into CPU memory. This crate is outside every
production Cargo graph and package. Do not add it, or Skia, to a product as part
of an experiment.

## Decision

**Adopt rust-skia, on Android first, off by default.** Android is the only
platform whose cast pictures are already on the GPU, so it is the only one where
a GPU overlay removes work instead of adding a copy.

- Use the `gl` feature only. Keep `cosmic-text` for shaping and give Skia glyph
  ids: `textlayout` would add HarfBuzz and ICU for nothing we need.
- Use the same painter on the CPU as the fallback, and on platforms without a GPU
  compositor (R45, R46). It gives them the same picture without any interop.
- The reason to adopt is the picture (blurred video under the panels, animation,
  one painter everywhere: R50), not speed. Where we measured it, uploading only the
  changed regions cost the same as Skia on the GPU and needs no dependency.
- Cost on Android arm64: +5.3 MB installed, about +2.3 MB to download.

It has run on one real GPU, a Linux/NVIDIA desktop. No phone, Apple or Windows GPU
has run it, and nothing here justifies a default.

## 1. The binding

`skia-safe` 0.159.0 (2026-12-13), MIT; Skia chrome/m159, BSD-3-Clause; Rust 1.87+.
[Prebuilt archives](https://github.com/rust-skia/skia-binaries/releases/tag/0.159.0)
exist for every target we ship. The version is below 1.0 and follows Skia about
monthly, so pin it exactly.

| Target | GPU API in the binding | Prebuilt is built for | Against our product |
|---|---|---|---|
| Android arm64 | GLES, Vulkan | API 26 | `minSdk` is 24. Links at API 24 with our NDK r27 and no missing symbol; not run there. Enable from API 26 |
| iOS arm64 | Metal, GL | iOS 14.0 | Fits 15.0 |
| macOS arm64 / x64 | Metal, GL, Vulkan | macOS 11.0 | We declare no minimum; Skia would make it 11.0 |
| Windows x64 / ARM64 | **Direct3D 12**, GL, Vulkan | `/MD` | Same CRT. ARM64 archives need the Visual Studio 2026 linker |
| Linux x64 | GL, Vulkan | glibc 2.31 | Also needs system FreeType and Fontconfig |

- There is no Direct3D 11 backend: the context takes an `ID3D12Device` and an
  `ID3D12CommandQueue` (`GrD3DBackendContext.h`).
- The build script downloads its archive with `curl` and **does not verify it**
  (`download.rs`: "TODO: verify key"). If no archive matches the features, it
  silently starts to build Skia from source. For a product: check our own SHA-256
  first, pass `SKIA_BINARIES_URL=file:///dir/skia-binaries-{key}.tar.gz`, and set
  `SKIA_NINJA_COMMAND=false` so that a source build fails at once.
- Archives always contain `pdf` and `jpeg`; leave those features on or nothing
  matches. The linker drops them.
- Notices to add for the Android variant: Skia, rust-skia, FreeType, libpng, zlib
  and Expat are linked in.

## 2. What the prototype shows

`src/host.rs` plays the part of `HostCastCompositor.kt`: it owns the EGL context
(client version 2), samples the video from an external texture and blends the
overlay with `ONE, ONE_MINUS_SRC_ALPHA` into the encoder's picture. It counts the
GL calls Skia makes. All of this holds on software Mesa and on an RTX 3080.

- **No readback**: no `glReadPixels`, no buffer mapped for reading, no `glFinish`,
  no client wait, in the transparent texture and in the blurred variant.
- Per content change at 1080p, Skia sends about 7 KB (29 KB the first time, plus
  small mapped buffers that are not counted). Android now uploads 8.3 MB; the
  changed regions alone would be 0.24 MB.
- GPU and CPU agree within 2/255 on text and icons. Rounded corners differ by up to
  32/255, by more than 8/255 on 45–62 pixels per panel. Panels must sit on whole pixels, and
  Skia's internal multisampling must be 0; otherwise edges and icons differ more.
- The video is blurred under the panels straight from the external texture.
- After `abandon()` (lost context) Skia makes no further counted GL call.
- It works on an ES 2.0 context (forced in Mesa). Mesa and NVIDIA both return
  ES 3.2 for the compositor's request of version 2.

### Linux/NVIDIA only

RTX 3080, driver 535, headless EGL, 1080p, new content in every frame, 600 frames.
Milliseconds until the GPU is done; the CPU was shared with other work. These say
nothing about phones.

| Way to a finished overlay texture | P50 | P95 |
|---|---|---|
| CPU raster, whole frame + upload of 8.3 MB (as Android does now) | 0.73 + 9.40 | 1.02 + 12.65 |
| CPU raster of the two panels + upload of 0.24 MB | 0.22 + 0.27 | 0.30 + 0.36 |
| Skia on the GPU, transparent texture | 0.51 | 0.76 |
| Skia on the GPU, over the video with blur | 0.56 | 0.76 |

- The first Skia draw took 50 ms (font, shaders, glyphs), longer than a frame at
  30 fps. Warm it up before the first notice.
- **Transparent texture to encoder, without the CPU**: Skia, composition and NVENC
  share one GLES context, and NVENC takes the composed GL texture itself. 605 frames,
  2.8 ms per frame (P95 3.4), of which NVENC 2.5. Each sampled frame carried its own
  value, and the last one matched the composed picture at 44.5 dB. The encoder
  converted to the BT.709 it was told to declare.

## 3. Size

Stripped release `cdylib`, against the same library with only layout and
`cosmic-text`. Android: NDK r27, API 24, 16 KB pages.

| Added code | Android arm64 | gzip | Linux x64 | gzip |
|---|---|---|---|---|
| CPU raster only | +3.42 MB | +1.51 MB | +2.38 MB | +1.02 MB |
| **GL and CPU raster** | **+5.31 MB** | **+2.34 MB** | +4.35 MB | +1.87 MB |
| GL, CPU raster, `textlayout` | +16.77 MB | +6.33 MB | +9.98 MB | +4.91 MB |

Windows, macOS and iOS are **not measured by us**; the Metal and D3D12 code only
type-checks for them. Their archives hold 6.3 MB (iOS and macOS arm64, Metal),
8.9 MB (macOS x64), 11.5 MB (Windows x64, D3D12) and 9.7 MB (Windows ARM64) of
loadable sections. The Android and Linux archives keep 54–67% of theirs after
linking, which would give roughly 3.5–4.5, 5–6, 6–8 and 5–6.5 MB.

## 4. Interop facts that decide the design

**Android GLES.**
- Skia may share the compositor's context, but only on its thread: `updateTexImage()`
  is limited to [the thread with the context](https://developer.android.com/reference/android/graphics/SurfaceTexture),
  and `DirectContext` is not `Send`. No second context, no fence between them.
- Skia changes GL state and does not restore it. With multisampling on, it left an
  attribute divisor of 1 on the default vertex array, and the compositor's next
  picture was **entirely black**, on Mesa and on NVIDIA. `GLES20` has no call to undo that. Restore after
  every Skia flush: array buffer 0, divisor 0 for both attributes, sampler 0 on
  unit 0 (`GLES30`, only if `GL_VERSION` is 3 or later), active texture 0, no
  scissor, stencil or blend, unpack alignment 4, framebuffer 0. Call
  `context.reset(None)` before every Skia use.
- A `SurfaceTexture` can only be sampled, as `GL_TEXTURE_EXTERNAL_OES`. On an ES 3
  context Skia additionally needs `GL_OES_EGL_image_external_essl3`. Skia does not
  know the `getTransformMatrix()` crop and flip; apply it when drawing the image.
- `eglSwapBuffers` hands the picture to the encoder. Flush Skia before it, on the
  same context; a `glFinish` is not needed.

**Apple Metal.** Skia draws into an RGBA or BGRA `MTLTexture` of the same device,
not into NV12 planes, so the platform's shader still composes and converts.
[`CVMetalTextureCacheCreateTextureFromImage`](https://developer.apple.com/documentation/corevideo/cvmetaltexturecachecreatetexturefromimage(_:_:_:_:_:_:_:_:_:))
gives the texture; its `CVMetalTexture` must live until the GPU is done, and the
buffer needs `kCVPixelBufferMetalCompatibilityKey`. Give Skia the platform's own
`MTLCommandQueue`, commit the composition after Skia's flush, and pass the pixel
buffer to VideoToolbox only from the last command buffer's completion handler.

**Windows.** Our native media code uses D3D11 and Skia needs D3D12. The ways across:

| Way | Cost |
|---|---|
| CPU raster, `UpdateSubresource` of the changed regions | One small upload per change. No second device, no blur |
| Shared texture (`SHARED_NTHANDLE`) and [shared fence](https://learn.microsoft.com/en-us/windows/win32/api/d3d11_3/nn-d3d11_3-id3d11fence) | Second device on the same adapter, two fence waits per change; blur needs the video shared as well |
| [D3D11On12](https://learn.microsoft.com/en-us/windows/win32/direct3d12/direct3d-11-on-12) | Moves the whole media path; Microsoft: "not been optimized for performance", "significant memory overhead" |

Start with the first. None of the three has been tried.

**Everywhere.** One context belongs to one thread. On device loss call `abandon()`
before releasing anything; on a normal close `release_resources_and_abandon()`
while the context is still current. Skia cached 9 MB of GPU memory at 1080p with
the blur: call `set_resource_cache_limit`. The bundled font is 36 MB; share its bytes with Skia
instead of `Data::new_copy` as here.

## Implementing it on Android

1. `rust-runtime`: let `overlay.rs` produce a list like `stage::Op` (no Skia
   types). The current RGBA picture becomes one consumer of that list and stays
   the fallback.
2. `src-tauri` (Android only): the painter of `src/skia.rs` with
   `internal_multisample_count = 0`, and JNI entries `create`, `draw(handle,
   texture, width, height)`, `drawOverVideo`, `abandon`, `release`. They run on the
   `cast-compositor` thread while its context is current.
3. `HostCastCompositor.kt`, class `Gl`: allocate `overlayTexture` once with
   `glTexImage2D(null)`; `overlay()` calls `draw` instead of uploading, then
   restores the state listed above. `quad()` passes client memory, so an array
   buffer left bound breaks it. The overlay shader and its orientation stay.
4. Create and warm the painter right after `eglMakeCurrent`: the first draw loads
   the font and links 2 programs, the blurred one 6.
5. `BILIKARA_CAST_SKIA=on` enables it, from API 26. Any failure falls back to the
   upload path for the rest of the session and is reported in
   `composite_pipeline`.
6. Only then add the blur: `drawOverVideo` between the video quad and
   `eglSwapBuffers`, into framebuffer 0.
7. Packaging: pinned archive hashes in `xtask`, and the notices.

## Proof needed before it can be a default

On at least one Adreno and one Mali phone, same song, upload path against Skia:

- The encoded picture shows video and overlay in every case; compare one frame
  with the CPU picture.
- 30 minutes at 1080p30 without more unexpected drops, a lower generation rate or
  a shrinking lead; no growth of GPU or process memory over 200 notices.
- The first notice does not delay a frame beyond its slot.
- Lost context, 20 song changes, pause, screen lock: recovery or a typed failure.
- Temperature and battery use no worse. With blur, measure again.

## When to stop

- Any mainstream GPU needs more than the state restore above to draw correctly.
- Generation gets slower or drops more frames than the upload path. If only the
  blur does, keep Skia without it.
- A readback or a per-frame wait turns out to be necessary.
- The growth exceeds 6 MB per ABI, or `textlayout` becomes necessary.
- Skia security fixes stop reaching rust-skia releases with prebuilt archives.

In each case the CPU painter remains usable by itself (+3.4 MB on Android).

## Running it

```bash
# Verified archives; {key} is filled in by the build script.
export SKIA_BINARIES_URL='file:///absolute/dir/skia-binaries-{key}.tar.gz' SKIA_NINJA_COMMAND=false
cargo build --release --locked --manifest-path research/skia-overlay/Cargo.toml
EGL_PLATFORM=surfaceless LIBGL_ALWAYS_SOFTWARE=1 skia-overlay compare \
  --font static/fonts/SourceHanSans-VF.ttf --out /tmp/out   # JSON and PNGs
```

`MESA_GLES_VERSION_OVERRIDE=2.0` forces ES 2, `--samples 4` shows the black
picture (`composition_after_skia`), `--gpu GPU-<uuid> --require NAME` selects one
NVIDIA GPU and refuses any other. `bench` times both backends with new content in
every frame. `encode` (feature `nvenc`, `NV_CODEC_HEADERS` set) registers the
composed texture with NVENC and writes H.264. Headless NVIDIA needs no display
manager and no access to `/dev/dri`, only `/dev/nvidia*`.
