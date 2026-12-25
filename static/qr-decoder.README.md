# Local QR reader

The fallback of `zxing-reader.wasm`, for engines and pages without WebAssembly.

`qr-decoder.js` is the unmodified browser distribution `dist/jsQR.js` from
[jsQR 1.4.0](https://github.com/cozmo/jsQR), distributed under Apache-2.0;
`qr-decoder.LICENSE` contains the complete upstream license, omitting only its
redundant final empty line to meet repository whitespace rules. It runs locally,
without a runtime CDN, network requests, image upload or persistent storage.

Source package: `https://registry.npmjs.org/jsqr/-/jsqr-1.4.0.tgz`.
Verify its npm SHA-512 integrity before extracting the two named files:
`sha512-dxLob7q65Xg2DvstYkRpkYtmKm2sPJ9oFhrhmudT1dZvNFFTlroai3AWSpLey/w5vMcLBXRgOJsbXpdN9HzU/A==`.

- JavaScript SHA-256: `bc40c8a15196236b2314db0856f72ca0b49980cd5413b8c852a7349f5fee0859`.
- Upstream license SHA-256: `c6596eb7be8581c18be736c846fb9173b69eccf6ef94c5135893ec56bd92ba08`.
- Repository license SHA-256 after removing one final LF byte:
  `b40930bbcf80744c86c46a12bc9da056641d722716c378f5659b9e555ef833e1`.

`ktv-scanner.js` bounds image size and decode dimensions, checks for ambiguous
multiple codes, retires pending reads/camera acquisition, and stops tracks on
exit. Imports accept at most 25 MB and 50 MP. The source is decoded once, to at
most 2048px (`createImageBitmap` resizing; without it only sources up to 24 MP
are drawn at full size), giving a 1600px working frame and a finer view. One
8 s deadline covers loading, the bitmap, native detection and decoding, and no
result is accepted at or after it (other decodes get 4 s). Without a worker,
each synchronous decoder step starts only if a conservative estimate still
fits: at least 250 ms; about 1 s per megapixel until a step has been
measured, then 1.5 times the slowest measured rate and the longest step. A
step that still overruns is not interrupted; its result is refused. When the
source is larger than the finer view, up to four small isolated clusters of
luma steps above that view's own noise level (five times the median
neighbour step, at least 24, so low-contrast codes count and sensor noise
does not) are cropped from the source at full resolution (256–768px) and
read in both finding and verification. Further candidates beyond four are
not read; this is a known limit for photos with many small high-detail
regions. Each import paints on its own canvas; closing or a newer import settles
its pending steps (AbortError) and discards late results. Decoding runs in a
same-origin worker that loads this file and is terminated at the deadline;
without a worker the page runs the same steps and yields between them. Every
found code is masked and the view read again; the primary view, its
overlapping quadrants, the working frame (as overlapping tiles when helper
workers read in parallel) and native-scale tiles of the finer view are
checked the same way, so only a second code with a different payload counts
as ambiguous. Imported photos read every view, including weak-contrast ones;
only live camera frames skip views without strong edges outside known codes. Too large, unreadable, not found, multiple and timeout each have
their own message. The script needs no syntax beyond Chromium 83. Browser/native camera behavior and real KTV photographs require separate
device verification; a successful synthetic QR decode does not qualify them.
