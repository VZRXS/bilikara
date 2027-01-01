# Android Host

The launcher name is **bilikara**. There are two builds with different package names and signers:
signed releases use `com.bilikara.app`; every other build is a **test APK** with
`com.bilikara.app.alpha`, compiled like a release in every Bundle. Updating in place needs the same package, the same signing certificate and
a versionCode that is not lower. Data does not move between the two packages.

Related guides: [adaptive layout](android-layout.md), [Android libav](android-libav.md), [playback
engines](media-backend.md#android-native-local-playback), [casting](cast-media-output.md), [local
videos](local-video-mobile.md).

## Runtime boundaries

- The Rust Host runs in the App process; the page is the shared Host UI in the system WebView at the
  admitted loopback origin. Internet Remote uses the same page, room lifecycle and Rust protocol as
  the desktop, and QR codes are made on the device.
- The shell loads the libav companion only from `ApplicationInfo.nativeLibraryDir`. A missing or
  incompatible one makes casting and libav functions unavailable; the Host still starts. That the
  software is there is no proof that a given TV plays its picture.
- A **new session** archives the songs played in the previous one and clears its singers, queue and
  session records. Archives are never deleted silently; the export list offers each of them. Rust
  renders the exports, the shell only saves the finished file through the system save window.
- The media cache is emptied when the Host ends, and again by the next start. `HostEndingService`
  keeps the process for a few seconds after the task is swiped from Recents, so that the Host can end as
  it does on Back. It is a best effort: Android stops it once the App has been in the background for a
  while, and some vendors end every process at once.
- Diagnostics report App, Android, device, ABI and WebView. On API 30+ an export also says why the
  previous main process ended, as enumerated names and numbers, never the system description or
  process name. Only an export asks for it, and Rust checks every value again.
- Updates rebuild the download address from the fixed GitHub and mirror origins and need a published
  SHA-256 and size. Android checks size, hash, package name, a higher versionCode, a non-debug build
  and the exact signer before it opens the **system installer**; nothing installs silently. Test
  APKs can check versions but cannot install releases.

## The App as a LAN or Internet Remote

**Switch to Remote** on the Playback page scans another Host's LAN or public room QR code and shows
the address for confirmation. The scanner accepts an explicit private, link-local or carrier-grade
NAT IPv4 address with a port, or `https://rtc.kevinx96.icu` with the Host-generated room ID, join
token and unexpired timestamp in canonical order. It rejects this device's own addresses and its own
open room. Android Keystore protects the invitation stored for task restoration; returning to Host
clears it. The switch is hidden in compatibility mode.

**Handoff.** The Host pauses the current program, waits for an active cast to disconnect and closes
its public room. If a step fails, the dialog names it and the Host stays open; completed cleanup
keeps its effect. If only the receiver's Stop or deregistration cannot be confirmed, the user may
choose **Switch anyway**. A separate `:restart` Activity observes the exit of the Host process
before it opens the Remote WebView, so Remotes of this Host disconnect. The new Activity has no
Tauri bootstrap, Host listener or cast service.

**Return.** **Return to Host** is beside the Remote's header menu; a page without that control gets
a native button. System Back closes the open panel first, then goes back in history, and returns to
Host at the root. Returning continues the previous session. The current song stays paused at the
position confirmed before the handoff: the shell carries a bounded hint that names the stable queue
item and audio variant and applies only when both still match. Only a launch with a valid return ID
holds a song, and the Host arms no countdown until the shell has said whether the launch is a
return. LAN Remotes must scan the new QR code.

After Android reclaims the process, the launcher restores the Remote task; removing the task from
Recents makes the next launch open Host. A page that fails to load can be retried or scanned again.
In an emulator scan the computer's LAN address, not `10.0.2.2`. Rotation keeps the WebView.

What the App draws around the page (the strips and icons of the system bars, the return button, the
error page and dialogs) uses the App's theme and language, not the phone's. A change made inside the
bundled Remote reaches it through the `appearance` message, which carries only those two values. A
native dialog calls `paintPanel` after it is shown, for the page's panel and action roles. The
WebView diagnosis has no page to ask and follows the system's light or dark.

The soft keyboard shortens the Remote page instead of covering it, also in a page that an older Host
serves: dialogs, the playback sheet and the focused field stay above it. The Host page keeps its
fixed dock and avoids the keyboard itself.

### Exports, photos and links

The Remote WebView has no download path. A LAN Remote saves a history export through the
origin-scoped `BilikaraRemoteExport` bridge: the page sends only the validated format, source and
page size, and the App requests the export itself with this device's cookie, without redirects, with
a checked type, file name and size. A public room has no such bridge, and the page hides the export
button whenever the bridge is absent.

- One export runs at a time. Its slot stays taken until its transfer has stopped and its own save
  window has returned; the result of a window counts only for the export that opened it.
- The chosen document is opened once and without truncation. Only an empty document is written. One
  with content is never touched, one whose size the provider cannot report is refused, and nothing
  is ever deleted.
- Cancelling, a navigation or an exit stops the transfer and cuts a partly written document back to
  empty.
- Prepared exports and camera photos carry the tag of their Activity instance; a new instance
  removes only files of instances that are gone.

On a LAN Remote the scanner's camera button uses the App's camera permission and the system camera,
and falls back to the document picker. LAN pages get no WebView camera access. Each file chooser
request belongs to one page document: a reload or navigation answers it with nothing, and a late
result is dropped. Only a main-frame HTTPS link that the user tapped leaves the Remote, as an
ordinary `ACTION_VIEW`.

While the Remote plays the original vocals for headphones, `RemoteEarPlaybackService` keeps it going
with the screen off; see [ear monitoring](ear-monitor.md).

### Local videos

The Host reads videos through the system picker with persistable read grants; Remote mode has no such
entry. See [local videos on a phone](local-video-mobile.md).

### The bundled Remote page

Remote mode navigates to the scanned Host's `/remote` (or the hosted room page) but serves the
assets listed by `scripts/sync_internet_remote_assets.ps1`, `static/pic` and
`static/remote-builtin.js` from the APK (`remote-builtin.gradle.kts`). API, events, media and
signaling stay on the network, so origin, device cookie, bridges and proxy rules are those of the
Host's page. The App joins a LAN Host natively first and checks `/api/state`.

There is no version negotiation. `remote-builtin.js` treats a 405 or 501, a 404 without a business
code, an unknown Internet operation or a success that is not the expected JSON as a missing feature:
an optional read answers empty, an optional action says "not available". A 404 with a business code,
HEAD probes, media, ear-monitor and export requests are never classified, and network failures only
retry.

When the Host itself rejects a core contract (state, event stream, identity registration, request
submission) and a second reply confirms it, the page asks the App once to reload the same entry
without bundling; an Internet handshake that fails right after the room password counts the same
way. A page uses one source: a Host that answers its entry without a device cookie, such as the
Python source Host, serves its own page. A session falls back at most once and returns to the
bundled page on the next entry. The fallback keeps cookie, identity and singer selection. A public
room keeps the submitted password in page memory; only a fallback copies it to session storage, for
one use. It needs [deployed Remote assets](internet-remote-deployment.md) of the same generation.

### Network boundary

The network security configuration permits cleartext because a scanned IPv4 address cannot be
expressed statically. The boundary is therefore in the code: the Host WebView admits only loopback
HTTP, and in LAN Remote mode both the request client and Chromium's process-wide proxy rules
restrict traffic to the selected origin, redirects included. This mode requires WebView proxy
override support. Covers come through a native HTTPS GET that accepts only the shared image CDNs,
checks every redirect and returns raster images of bounded size.

The Remote never receives a Host bridge. It has an origin-scoped mode bridge; a LAN Remote also has
the export and headphone bridges, and only the public room has a TURN policy bridge. All check the
main frame and its document.

Public rooms admit the hosted HTTPS origin and its WSS signaling on port 443. The page removes the
invitation fragment from the history entry after reading it. TURN addresses may come only from the
configuration that the current room's signaling socket authenticated, never from peer messages, URL
parameters or browser storage. Android validates each one independently: at most eight exact public
endpoints on ports 443, 3478 or 5349, TCP or TLS only, all DNS answers public, no wildcards, local
names, private or reserved addresses, or credentials in URLs.

Chromium looks up the proxy for WebRTC TCP and TLS with an HTTPS URL
([source](https://github.com/chromium/chromium/blob/main/services/network/p2p/socket_tcp.cc#L88-L107)),
so each bypass is exactly `https://host:port` and cleartext HTTP stays closed. ProxyOverride cannot
express a TURN-only rule or pin DNS answers; the exception trusts the service's DNS during the peer
session and is revoked with it. WebViewClient still rejects foreign documents and resources.

The bundled public document sends the policies of the hosted page: covers from Bilibili and
`i.ytimg.com`, and for its Pure K assistance scan `Permissions-Policy: camera=(self)`, `blob:`
pictures for a chosen photo and `'wasm-unsafe-eval'` for the bundled QR reader. Its
scanner asks the App through the mode bridge first; both answer only that document, and the WebView
request is granted video capture only. DataChannels need no microphone or camera grant.

A join has a deadline, renewed when the App returns to the foreground. Leaving the app keeps the
document and the grace of an active [assistance
grant](internet-remote-v1-protocol.md#ktv-assistance-extension). An explicit return tries to
acknowledge the departure first; if the path has failed, the Host expires the lease.

## WebView support

The Host uses the system's **selected WebView provider**; installing a browser does not change it.
`minSdk = 24` is an Android API level and says nothing about the WebView, whose version cannot be
demanded in the APK. So the startup page measures the engine before it loads the shared UI, whatever
version number the provider shows.

**标准模式** (standard, internal `latest`) needs the capabilities of **Chromium 111**, the highest
version among the features used without a fallback; `static/android-alpha.js` checks them. A new
shared feature that needs a newer engine needs a fallback or raises this baseline. For example,
Popover has a fallback, and `AbortSignal.timeout` must not be called without a check: a missing
method throws before the request starts.

**兼容模式** (compatibility, internal `legacy`) uses the same frontend, Rust Host and data.
`HostWebViewAdmission.java` offers it only when the native bridge, the secure context and the basic
APIs work and the user agent names Chromium 83 or later, or nothing usable. The package version of a
vendor's provider is not a Chromium version. The mode never starts silently, is not stored and
applies to that start only. bilikara never changes the user agent.

`static/webview-compat.js` adds only what is missing. Below Chromium 91, or when the version is
unknown, `static/webview83.js` also loads stylesheets compiled into `static/compat83/` and makes CSS
motion immediate. After changes to shared CSS run `npm run prepare:webview83`;
`node scripts/build_webview83.mjs --check` rejects stale files. The mode covers JavaScript and
layout. It does not replace WebRTC or change network permissions.

**Report.** Me → Settings → Advanced Settings → Diagnostics → Check WebView, or the button on the
startup page, opens a native dialog that works even if the shared scripts cannot be parsed. It names
provider, versions, missing capabilities and mode, and contains no room tokens, cookies or records.
A pass means only that the basic capabilities are present. It offers no store, download or provider
switch: production devices accept only [configured
providers](https://chromium.googlesource.com/chromium/src/+/main/android_webview/docs/webview-providers.md)
of their vendor. Remote pages have no access to it.

`npm run test:android-webview` checks admission, both modes and the generated files. With
`BILIKARA_TEST_CHROMIUM83` it also runs the shared Host in a real Chromium 83, with
`BILIKARA_TEST_LEGACY_CHROMIUM` the startup message in an older one; without them both cases are
skipped. That is evidence about the engine, not about a vendor's WebView, its camera, playback or
bridges.

## APK workflow and signing

[Bundle](ci.md) builds the ARM64 APK and checks its native libraries, package and signature. CI
builds no APK and receives no signing keys.

Manual builds are test APKs: the release build type with optimized Rust and R8, and only the package
name, the key and the version name differ. They restore the fixed test key from
`ANDROID_BETA_KEYSTORE_BASE64`; the certificate and the final APK must match the public pin in
`scripts/android_release.mjs`, and missing or mismatched material fails the build. Keep the private
key backed up outside Git and build caches, and do not regenerate it between runs or branches: APKs
with different signers cannot update each other, and uninstalling deletes the local data. Local
builds use the developer's debug signer unless `ANDROID_BETA_KEYSTORE_PATH` names a keystore.

Tags need all four release secrets (`ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`,
`ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`) and never fall back to a test package: without them
the Android job fails and the release waits instead of publishing an incomplete set. The source
kit of the libraries is published beside the packages. The versionCode mapping keeps preview-to-stable upgrades
possible.

## Pure K QR codes and WeChat

Rust decodes a photo or image locally. A decode prepares the official authorization link; it neither
authorizes nor connects. The page offers to copy that link: open it in a WeChat chat, then return
and check the connection. No Host opens it in WeChat, in a browser or in its own WebView.

## Device acceptance

1. Install a newer APK over an older one with the same package and certificate. Login and settings
   must survive. Continue a session once, then choose a new one; export both.
2. Queue several songs, move, download, retry and clear them and change the cache size; compare the
   ready count and the storage use.
3. Check portrait and landscape and leaving and reopening the App; see [layout
   acceptance](android-layout.md#acceptance).
4. Join a public room from a separate network and device: register, request a real song, seek,
   switch tracks, reconnect, close the room. Test once with UDP blocked and a TCP/TLS relay on port 443.
5. Generate a diagnostic report; a failed network must read as a failure.
6. Check updates. A test APK must never offer to replace itself with a release. Installing an update
   needs two signed releases.
7. Connect an external display that Android exposes as a separate presentation display; Wi-Fi or
   HDMI mirroring is something else. Browser and emulator tests say nothing about latency or long
   sessions.

## 投屏期间的 Android 资源

投屏由共享的 Rust 投屏会话执行，见[投屏媒体输出](cast-media-output.md)。Android shell 只根据已提交的状态提供前台服务、通知与系统资源。同一个私有服务（`HostMediaPlaybackService`）播放时使用 `mediaPlayback`，暂停及等待歌曲时使用 `connectedDevice`，保留用户已建立的连接；后者的运行条件由 `CHANGE_WIFI_MULTICAST_STATE` 满足。首次开始需要前台 Activity，已运行的服务可以在后台切换模式，Remote 可在后台继续控制。

播放时持有 PARTIAL_WAKE_LOCK 和 Wi-Fi 锁（API 34 起为 LOW_LATENCY，更早为后台仍有效的 HIGH_PERF），暂停时释放，恢复时重新获取。LOW_LATENCY 只在亮屏且应用在前台时生效，不能将持锁视为后台网络保证。多播锁只由 SSDP 发现租约持有。

通知停止、移除任务、服务失败、热状态 CRITICAL 依次上报停止原因 1–4；每次输出带租约，旧通知和旧回调不能停止新的输出。配置重建、Activity 销毁、按 Home、跳往外部 App 和锁屏都不撤销投屏；退出 Host 会结束进程，投屏也随之结束。达到 CRITICAL 时停止输出，降温后须显式重试。拒绝通知不阻止服务启动。

DLNA 投屏的自适应限速通过 `HostCastPlatform.wifiPacingLink` 读取与投屏源地址匹配的 Wi-Fi 频率与发送速率，不读取 SSID 或 BSSID，不发起扫描或申请定位；读不到时使用[默认上限](cast-media-output.md#投屏期间的缓存带宽)。

从 Host 根页按返回键退出时，Rust 停止监听，等待请求和工作线程结束，再释放 AppState 并以 `_exit(0)` 结束进程；阻塞满 6 秒时由看门狗强制结束。已发布的持久化变更此前已写入检查点。切换 Remote 也走这条路径。Android 强制回收进程时仍可能跳过有序关停。

合成画面由 Rust 线程驱动；新点歌提示、操作反馈和卡片翻译由 Host WebView 提供，WebView 冻结时可能延迟或缺失。

升级 targetSdk 到 37 时必须重新检查局域网权限流程（ACCESS_LOCAL_NETWORK）。`HostMediaPlaybackTest` 需要连接设备执行；编译 APK、桌面测试和 Kotlin 单元测试都不能代替真机上的后台、网络切换、长时间播放与温升记录。

参考：[前台服务类型](https://developer.android.com/develop/background-work/services/fgs/service-types)、[Wi-Fi 锁](https://developer.android.com/reference/android/net/wifi/WifiManager)、[局域网权限](https://developer.android.com/privacy-and-security/local-network-permission)。
