# Android WebView support and compatibility checks

The Android Host uses the system's **selected WebView provider**. Installing a
browser does not change that provider. `minSdk = 24` is an Android API level and
says nothing about the WebView, whose version cannot be demanded in the APK
([`minSdkVersion`](https://developer.android.com/guide/topics/manifest/uses-sdk-element)).
So the startup page measures the engine before it loads the shared UI. Use a
current, vendor-supported WebView; the old versions below describe compatibility,
not recommended downloads.

## Capability baseline of standard mode

Standard mode needs the capabilities of **Chromium 111**. This is the highest
version among the features that the Host, Remote and startup code use without a
fallback. It is not a certification of every provider or device at that version.

| Required capability | Chromium introduction | Use |
| --- | --- | --- |
| Optional chaining, nullish coalescing, logical assignment | 80 / 85 | Shared scripts; an older parser stops the entire script |
| `Promise.allSettled`, `replaceAll`, `Array.at`, `Object.hasOwn` | 76 / 85 / 92 / 93 | Rendering, transport and state validation |
| `crypto.randomUUID` / Web Crypto | 92 / earlier; secure context | Public transport identities and authenticated room protocol |
| `HTMLElement.inert` | [102](https://developer.chrome.com/blog/new-in-chrome-102/) | Focus and input isolation of pages and dialogs |
| CSS `:has()` | [105](https://developer.chrome.com/blog/has-with-cq-m105) | Shared source controls, pagination and contextual control layouts |
| CSS `dvh` | [108](https://developer.chrome.com/blog/whats-new-css-ui-2023) | Page frame and bounded floating panels |
| CSS `color-mix()` | [111](https://developer.chrome.com/docs/css-ui/css-color-mix) | Shared control colors |
| `WEB_MESSAGE_LISTENER` | Provider feature, detected separately | Origin-scoped Android bridges |
| Fetch + `AbortController`, SSE, WebSocket, WebRTC DataChannel, Canvas, WebAssembly, Web Audio + AudioWorklet | Earlier than 111; context and provider restrictions also apply | State and QR, reconnect, public Remote, export and pitch processing |

Popover (114) is checked in JavaScript and has an ordinary fallback. Popover,
`@starting-style` and discrete animations are therefore not startup requirements;
check their fallback when you change those surfaces.

The Host's loopback document is the secure context that crypto and AudioWorklet
need. Codecs, audio routing, external displays and real peer connections need
separate device tests.

Request deadlines use `AbortController` with a timer (10 seconds for the state, 15
seconds for creating a public room), cleared in `finally`. Do not call
`AbortSignal.timeout` without a check: it arrived in
[Chromium 103](https://developer.chrome.com/blog/new-in-chrome-103), and a missing
method throws before the request starts.

## Standard and compatibility mode

The displayed names are **标准模式** (standard mode) and **兼容模式** (compatibility
mode); the internal identifiers are `latest` and `legacy`. Both use the same
frontend, authenticated Rust Host and data formats.

Standard mode starts automatically when its checks pass, whatever version number
the provider shows. Otherwise the native compatibility report opens. It offers
**进入兼容模式** (enter compatibility mode) on the startup page only if all of this holds
(`HostWebViewAdmission.java`):

- the native message bridge works and the page is a secure context;
- the startup page and its resources are loaded;
- `AbortController`, Web Crypto, `Promise.allSettled`, `ResizeObserver`, `URL` and
  `Number.isSafeInteger` exist;
- the Chromium version in the user agent is at least **83**, or unknown.

The version in the user agent is only a hint, and the package version of a vendor's
provider is not a Chromium version (Huawei's 14.x is not Chromium 14). An unknown
engine gets the conservative 83 profile. Compatibility mode never starts silently,
is not stored and applies to that start only; a reload keeps it. Every cold start
checks again. bilikara never changes the user agent.

The compatibility scripts add only what is missing: `replaceChildren`,
`replaceAll`, `Object.hasOwn`, `Array.at`, cryptographic UUIDs, input/focus
isolation, and adapters for the CSS relations, viewport and container sizes and
colors that this UI uses (`static/webview-compat.js`). From Chromium 91 that is all.
Below 91, or when the version is unknown, `static/webview83.js` also loads
stylesheets compiled by pinned Lightning CSS (`static/compat83/`), supplies flex
spacing and aspect ratios, and makes CSS transitions and animations immediate. The
current-song title keeps its scrolling. JavaScript Web Animations keep real
finish/cancel completion. The pinned Signalsmith wrapper has a syntax-compatible copy
with identical DSP/WASM bytes. After changes to shared CSS run
`npm run prepare:webview83`; `node scripts/build_webview83.mjs --check` rejects stale
files. The iOS Host uses `webview-compat.js` too, with its own selection; see
[iOS Host](ios-host.md).

In compatibility mode the App's **Switch to Remote** is hidden. The mode covers
JavaScript and layout. It does not replace WebRTC or change network permissions: a
public-room QR can be created even where a peer cannot connect, so test WebRTC
separately. LAN Remotes use the local HTTP/SSE Host and need no public room.

## The compatibility report

Open **Me → Settings → Advanced Settings → Diagnostics → Check WebView**
(我的 → 设置 → 高级与系统维护 → 诊断信息 → WebView 兼容性自检) or use the button on the startup
page. The dialog is native, so it works even if the shared scripts cannot be parsed;
its probe uses ES5 syntax. It opens by itself for a missing message bridge or a
known version below 83, and when the startup page misses a standard capability.

The report names the Android version, the actual provider, package and version, the
message bridge, whether a VPN is active, missing capabilities, the mode and its
adapters, the inspected page's origin and secure context, the user agent, and whether
media and RTC interfaces exist. It contains no room tokens, cookies or application records. A pass
means only that the basic capabilities are present, not that playback, network or
every function works. **复制诊断** copies it, **关闭** closes it.

There is no store, download, installation or provider-switch action. Whether a
component update exists depends on the
[active provider](https://developer.android.com/reference/androidx/webkit/WebViewCompat#getCurrentWebViewPackage(android.content.Context))
and on the vendor's system: production devices accept only
[configured providers](https://chromium.googlesource.com/chromium/src/+/main/android_webview/docs/webview-providers.md),
[distributed by the vendor](https://chromium.googlesource.com/chromium/src/+/main/android_webview/docs/aosp-system-integration.md).
If the interface still does not respond, send the copied report with the vendor
system and bilikara version.

Remote pages get no access to this check: the Host action uses the main-frame,
exact-origin Host bridge, and the startup command is limited to the local main window.

## Tests and their limits

`npm run test:android-webview` checks admission, both modes and the generated files.
With `BILIKARA_TEST_CHROMIUM83` it also runs the shared Host in a real Chromium 83, and
with `BILIKARA_TEST_LEGACY_CHROMIUM` the startup message in an engine older than 93.
Without these variables both cases are skipped. That is evidence about the engine, not
about a vendor's WebView, its camera, playback or bridges. Report emulator, provider
and physical-device results separately, and use historic providers only in isolated
emulators.
