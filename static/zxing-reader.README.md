# WebAssembly QR reader

`zxing-reader.js` and `zxing-reader.wasm` are the unmodified files
`dist/iife/reader/index.js` and `dist/reader/zxing_reader.wasm` of
[zxing-wasm 3.1.9](https://github.com/Sec-ant/zxing-wasm) (MIT). The module
contains [zxing-cpp](https://github.com/zxing-cpp/zxing-cpp) at commit
`16f1d281f280700abb73ea14b16f6af197a98a09` (Apache-2.0).
`zxing-reader.LICENSE` holds both licenses and the notices.

Source package: `https://registry.npmjs.org/zxing-wasm/-/zxing-wasm-3.1.9.tgz`.
Verify its npm SHA-512 integrity before extracting the two named files:
`sha512-JcAPYEebzxAg739eg3d3x9CQEFFDL/kjeFExjAT976w2ULqdOz5spxSZhi+QC/Ge8vF6Q8jGHhNsjGtoNSeu/Q==`.

- JavaScript SHA-256: `456a27a109cfc6019695f19de634e8aac9e92b0b984757036de467a3c4f31057`.
- WebAssembly SHA-256: `98354cd653ca45dd875673c34ab4b0e995672f3eda758d6ab79a1ed8b77811f1`.

To update, replace both files from one package, change the version, commit and
sums here and in `tests/ktv_assistance.test.mjs`, and run the scan tests.

Only the worker of `ktv-scanner.js` loads the reader, with its first picture. It
takes the module from the same origin; the package's default address on a CDN is
never used. Pictures stay on the device. The JavaScript parses on Chromium 83.

The reader needs WebAssembly. A page with a content security policy must allow
`'wasm-unsafe-eval'` in `script-src`, which Chromium knows from version 97.
Where it is refused, or a photo has waited three seconds for the files,
`qr-decoder.js` reads as before (see `qr-decoder.README.md`). The camera's first
looks use it as well, until the reader is there.

A photo is read once at its own detail, up to 16 million pixels. If nothing is
found, parts of 700px with an overlap of 200px are enlarged twice, then the eight
busiest three times, those with the most edges first, for at most five seconds.
After a hit only parts at least half as busy are read for a second, different
code. A camera look is the shown part at the camera's own detail, then its middle
700px enlarged twice. Every different text in a picture makes it ambiguous. Texts
come from the raw bytes: strict UTF-8, then strict GBK.
