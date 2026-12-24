# Android Host

The launcher name is **bilikara**. There are two builds with different package
names and signers: signed releases use `com.bilikara.app`; local and manual
Bundle builds are debug **test APKs** with `com.bilikara.app.alpha`. Updating in
place needs the same package, the same signing certificate and a versionCode
that is not lower. Data does not move between the two packages.
`android-alpha.html` and `android_alpha_status` are internal startup names.

## Runtime and UI boundaries

- One adaptive layout follows the window size; there is no layout or direction
  setting. See [adaptive layout](android-layout.md).
- Cache usage counts the media bytes on disk, including partial downloads. The
  number of cached songs counts only complete current and queued songs.
- Starting a **new session** archives the songs played in the previous one in
  the Rust checkpoint and clears its singers, queue and session records. Global
  history, login and settings stay. The export source list offers every archived
  session by date, the current session and all history. Archives are never
  deleted silently.
- The shared Rust service renders CSV and images for Host and Remote exports.
  The Android shell only saves the finished file through the system save window.
- Diagnostics report the App version, Android version, API level, device, ABI
  and WebView provider. The connectivity check asks Bilibili, GitHub and the release
  mirror with a 5-second limit. On API 30+ an export also says why the previous
  main process ended (`ApplicationExitInfo`: reason, status, importance and age,
  as enumerated names and numbers; never the system description or process name).
  Only a diagnostics export asks for it, off the WebView message thread and with
  a 4-second deadline. The report uses `api_unavailable`, `query_failed` or
  `query_timeout` when there is no answer, and Rust checks every value again.
- Internet Remote uses the same page, room lifecycle and Rust protocol as the
  desktop. Room administration, old-session export and updates stay Host-only.
  QR codes are made on the device. Room lifetimes are 1–24 hours (default 12).
- Update checks select the **Android ARM64 APK** with the shared release policy.
  Download addresses are rebuilt from the fixed GitHub and mirror origins, and
  the release must state a SHA-256 digest and size. Android checks the size,
  hash, package name, a higher versionCode, a non-debug build and the exact
  signer before it opens the **system installer**; nothing installs silently. If
  Android asks for the unknown-source permission, start the update again after
  granting it. Test APKs can check versions but cannot install releases.

The APK contains the shared libav/Signalsmith companion for its 64-bit ABI. The
shell loads it only from `ApplicationInfo.nativeLibraryDir`. A missing or
incompatible companion makes casting and libav media functions unavailable; the
Host still starts. See [Android libav](android-libav.md). The
[durl copy profile](../media-libav/COPY_REMUX.md) uses the same companion to
extract one track from a single FLV or MP4.

Local playback uses the WebView by default; the
[Android native engine](media-backend.md#android-native-local-playback) is a choice in
Settings. A composited cast (TV picture **Composited**) decodes, overlays and
encodes with MediaCodec and GLES (`HostCastCompositor`), and the companion only
muxes that video with the L1 audio. See [composited casting](cast-media-output.md).
Availability of this software is not proof that a given TV plays it.

## Use the Android app as a LAN or Internet Remote

On the Host's Playback page, tap **Switch to Remote**, scan another Host's LAN or
public room QR code with the camera or import its image, then confirm the displayed address.
The scanner accepts an explicit private, link-local or carrier-grade NAT IPv4
address and port. It rejects this device's own addresses and its own open room.
A LAN code opens that Host's `/remote`. A public code opens
`https://rtc.kevinx96.icu/remote` with the invitation in its URL fragment.
`/remote.html` codes and saved invitations open the canonical path. Both document
paths accept only the original fragment or no fragment.
The app accepts the Host-generated room ID, join token and unexpired millisecond timestamp
in their canonical order. The confirmation shows only the public site. Android Keystore
protects the invitation stored for task restoration. Returning to Host clears it.
The switch is hidden in compatibility mode.

The local Host pauses the current program, waits for an active cast to disconnect,
and closes its public signaling room before handing off. If a step fails, the
dialog names the failed step and the Host stays open. If the local cast has
disconnected but the receiver's Stop or deregistration cannot be confirmed,
reconnect the receiver and retry, or choose **Switch anyway** and confirm the
receiver risk. Pause, local disconnection and room closure still have to
complete. Completed cleanup steps keep their effects. A separate
`:restart` Activity observes the Host process exit before opening the Remote
WebView. Remotes of this Host disconnect. The new Activity has
no Tauri bootstrap, native Host listener or cast foreground service.

In Remote mode, **Return to Host** is beside the Remote header menu. A page without
that control gets an Android return button. System Back closes the active Remote
panel or dialog first, then goes back in page history and returns to Host at the
root. Required first-time registration asks before leaving,
and its dialog also offers Return to Host.
Returning from Remote continues the previous local session,
including the current song, queue and singers. The current song stays paused at
the position confirmed before the handoff: the shell carries that bounded hint
back to the same Host page, and the automatic-advance countdown is not
armed for it. A reopened checkpoint gives the queue item a new
incarnation, so the hint names the stable queue item and its audio variant and
applies only when both still match; otherwise the song
stays paused from its start. Only a launch with an active return (a valid return
ID) holds a song: a launch after Remote was removed from Recents clears any
leftover hint and keeps the ordinary countdown. Until the shell reports whether
the launch is a return, the Host arms no countdown, then arms it once.
Media may need to download again after the Host process restarts. Ordinary
cold launches keep the question whether to continue the session. LAN Remotes must scan the new QR code.
After Android reclaims the app process, the launcher restores the retained
Remote task. Removing that task from Recents makes the next launch open Host.
If a page fails to load within 12 seconds, **Retry connection** retries the same
target. **Scan again** returns to Host and opens the scanner after the session
has resumed. In an Android emulator, scan the computer's LAN address; the Host
may reject requests addressed to the emulator alias `10.0.2.2`.
Rotation keeps the running WebView. Old shortcuts to `MainActivity` go
through the same mode decision.

### Exports, photos and links in Remote mode

The Remote WebView has no download path.

A LAN Remote saves a history export (CSV or images) through the origin-scoped
`BilikaraRemoteExport` bridge (`RemoteExports.kt`, `RemoteExportJobs.kt`). The
page sends only the validated format, source and page size, in at most 2 KiB. The
App itself requests the Host's `/api/playlist/export` with this device's cookie
and `Origin`: no redirects, CSV/PNG/ZIP only, a matching `bilikara-*` file name
and at most 256 MiB. It keeps the file in its private cache and opens the system
save window. A public room has no such bridge, and the Remote page hides the
export button whenever the bridge is absent.

- One export runs at a time. Its slot stays taken until its download or write has
  stopped and its own save window has returned. The result of a save window counts
  only for the export that opened it; any other result is ignored.
- The chosen document is opened once, read/write and without truncation. Only an
  empty document is written. One with content is never touched, and one whose size
  the provider cannot report is refused. Nothing is ever deleted.
- Closing the export dialog cancels: the page stops waiting at once, and the App
  stops at the next 64 KiB and cuts a partly written document back to empty. A
  navigation, exit or destroy does the same without a reply.
- Prepared exports and camera photos carry the tag of their Activity instance. A
  new instance removes only files of instances that are gone.

On a LAN Remote a capture image input (the scanner's camera button) asks for the
App's camera permission and opens the system camera, which writes one photo into
the App's private cache; a refused or unavailable camera falls back to the
document picker with a short notice. Other image inputs use the document picker,
and a public room uses its in-page camera or the picker. Each file chooser request
belongs to one page document: a reload or navigation answers it with nothing, and
a later permission, camera or library result for it is dropped. A request made
while an earlier library or camera window is still open is answered with nothing,
so it never receives that late result.

Only a main-frame HTTPS link that the user tapped leaves the Remote, as an
ordinary browsable `ACTION_VIEW`: the system chooses the app. Other navigations
away from the Remote stay blocked. A pending camera permission request keeps the
scan while the system dialog hides the page, within the same accepted assistance
request only.

While the Remote plays the original vocals for headphones, `RemoteEarPlaybackService`
(type `mediaPlayback`) keeps it going with the screen off; see its
[guide](ear-monitor.md).

### The bundled Remote page

The Remote page itself comes from the app. Remote mode navigates to the
scanned Host's `/remote` (or the hosted room page), but serves the Remote assets
listed by `scripts/sync_internet_remote_assets.ps1`, `static/pic` and the
app-only `static/remote-builtin.js` from the APK (`assets/remote-builtin`,
generated by `remote-builtin.gradle.kts`). API, events, media and signaling stay
on the network, so the origin, device cookie, bridges and proxy rules are the
same as for the Host's page. A LAN Host is joined natively first: the
app requests `/remote` (keeping or renewing the device cookie, so no entry page
appears) and checks `/api/state`. The bundled document follows the App's
theme and language and paints that theme before its first frame.

There is no version negotiation. `remote-builtin.js` treats a 405 or 501 reply,
a 404 without a business code (for example `not_found`), an Internet rejection
naming an unknown operation, or a success that is not the expected JSON as a
missing feature: an optional read answers empty, an optional action answers
"not available" and background calls stay silent. A 404 with a business code
(such as `not_current`), HEAD probes and media, ear-monitor and export requests
are never classified. Network failures, timeouts, 408/425/429/5xx replies and
Internet channel failures only retry. When the Host itself rejects a core
contract (`/api/state` with its `playlist`, `player_settings` and `revision` or
`state_revision`, the event stream, identity registration or request
submission) and a second reply confirms it, the page asks the app once to
reload the same entry without bundling, behind a still image of the current
page. An Internet handshake whose state or identity sync the Host rejects soon
after accepting the room password, or two consecutive authenticated sync
timeouts, count the same way. A page uses one source: a LAN Host that answers
its entry without a device cookie (such as the Python source Host) serves its
own page, and sub-resources are bundled only for a bundled document. The
Host-provided page keeps the same cookie, Remote identity and singer selection.
A public room keeps the submitted password in page memory; only a fallback
copies it to session storage, and the app fills it into the hosted room page
once (or clears it after 65 seconds). A session falls back at most once and
returns to the bundled page on the next Remote entry.

### Network boundary

Android network security configuration permits cleartext because a QR-selected
IPv4 address and port cannot be expressed statically. The Host WebView admits only
loopback HTTP. In LAN Remote mode both the WebView request client and Chromium's
process-wide proxy rules restrict traffic to the selected origin, including
redirects and requests made outside WebViewClient callbacks. This mode requires
WebView proxy override support. For covers, a
native HTTPS GET accepts image subrequests to the shared Remote image CDNs
(`*.hdslb.com`, `*.bilibili.com`, and `i.ytimg.com`) on port 443. It checks
every redirect, returns raster image types only and caps a cover at 8 MiB.

The Remote never receives a Host bridge. It has an origin-scoped mode bridge; a
LAN Remote also has the export and headphone-playback bridges, and only the public
room has a TURN policy bridge. All check the main frame and its document. LAN
pages get no WebView camera access.

Public rooms admit the hosted HTTPS origin and its WSS signaling origin on port 443.
The client connects to `/v1/rooms/<room-id>/socket` and authenticates both ordered
DataChannels using the room password. It removes the invitation fragment
from the current history entry after reading it. Mixed content is blocked.
Chromium uses default STUN or the ICE configuration authenticated by the current
room signaling socket. Before ICE negotiation,
the trusted page sends only the TCP TURN URLs from that validated configuration
to Android. The shell trusts this main-frame code for signaling provenance and
independently validates each endpoint. Peer messages, URL parameters and
browser storage cannot supply them.
Android checks the room and accepts up to eight exact public endpoints on ports
443, 3478 or 5349, including the default ports of the TURN schemes.
`turn:` requires `?transport=tcp`; `turns:` permits an omitted transport or TCP.
All DNS answers must be public. Wildcards, local names, private and reserved
addresses, credentials in URLs, and unrelated ports are rejected.

Chromium looks up the proxy for both WebRTC TCP and TLS using an HTTPS URL
([source](https://github.com/chromium/chromium/blob/main/services/network/p2p/socket_tcp.cc#L88-L107)),
so each bypass is exactly `https://host:port` and cleartext HTTP stays closed.
WebView ProxyOverride cannot express a TURN-only rule or pin DNS answers. The
exception keeps the service's hostname for certificate checks and trusts its
DNS during the peer session. WebViewClient still rejects foreign document and
resource requests. Chromium traffic outside those hooks, including redirect
hops, shares the exact HTTPS exception for the relay.
Peer retirement, retry, navigation and native exit revoke the exception.

The bundled public document alone sends `Permissions-Policy: camera=(self)`
(microphone and geolocation stay off; the hosted page keeps
its own header) so its Pure K assistance scan can use the camera. Before that request its scanner asks
the App through the mode bridge (`camera-permission`, id-bound reply; `open-app-settings` for a camera
that is turned off). Both answer only that bundled public main document; the WebView request is then
granted video capture only. DataChannels require no microphone or camera grant.

The room form shows connection errors with Retry, Scan again and Return to Host.
A foreground join has a 65-second overall
deadline in addition to the transport's stage deadlines. Returning to the
foreground gives a pending join a fresh 65 seconds. Leaving the app
keeps its document and the 180-second grace of an active
[assistance grant](internet-remote-v1-protocol.md). Explicit return tries to acknowledge departure before closing
the channels, peer and signaling socket. If the path has already failed, the Host
expires its disconnected lease. The hosted page is used only after a fallback, so
it needs [deployed Remote assets](internet-remote-deployment.md) of the same generation
for the app controls and the TCP TURN handoff. For a hosted
page without them the shell hides its loading button when it detects the password form;
Android Back remains available.

## Android System WebView compatibility

`minSdk = 24` describes the Android API, not the installed WebView. Standard mode
needs the capabilities of **Chromium 111**; from **83** the user can choose
compatibility mode, with the same UI and Rust Host. See
[WebView support and compatibility checks](android-webview-support.md) for the
requirements, the report under **Me → Settings → Advanced Settings → Diagnostics →
Check WebView** and how to read it.

## APK workflow and signing

The [Bundle workflow](ci.md) builds the Android ARM64 APK, checks its native libraries,
package and signature, and never uploads a manual build to a Release or the mirror.
CI does not build APKs or receive signing keys.

Manual builds produce **debug test APKs** (`...-android-arm64-debug.apk`). They restore the fixed
test key from `ANDROID_BETA_KEYSTORE_BASE64` (PKCS12, alias `androiddebugkey`,
password `android`). Both the restored certificate and the final
APK must match the public pin in `scripts/android_release.mjs`; missing or
mismatched signing material fails the build. Keep the private key backed
up outside Git and build caches; do not regenerate it between runs or branches.
Local builds use the developer's debug signer unless
`ANDROID_BETA_KEYSTORE_PATH` names a keystore. APKs with different signers cannot
update each other, and uninstalling deletes the local data.

Tags need all four release signing secrets and never fall back to a debug package:

| Secret | Value |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | Base64-encoded release keystore |
| `ANDROID_KEYSTORE_PASSWORD` | Keystore password |
| `ANDROID_KEY_ALIAS` | Signing entry alias |
| `ANDROID_KEY_PASSWORD` | Signing entry password |

Without them the Android job of the tag fails, and the release waits instead of
publishing an incomplete set. The release APK is
`bilikara-vX.Y.Z[-preview.N]-android-arm64.apk`; its libav source kit is published
beside it. The versionCode mapping keeps preview-to-stable upgrades possible.
Android rejects a change to an older version even if the desktop offers that channel.

## Pure K QR codes and WeChat

Rust decodes a photo or image locally with the same bounded QR decoder as on the
desktop. An import accepts one valid room QR, not an arbitrary URL or a choice among
rooms. A decode prepares the official authorization link; it neither authorizes nor
connects. Android opens that link in WeChat. If WeChat does not accept web links, the
action copies the link and opens WeChat, so it can be pasted into a chat and opened
there. Missing WeChat is an explicit error. On the desktop, copy the link and open it
in a WeChat chat (for example File Transfer). Then return to bilikara and check the
connection. Neither platform opens this link in an ordinary browser or a Host WebView.

## Device acceptance

1. Install a newer APK over an older one with the same package and certificate,
   without uninstalling. Login and settings must survive. Continue a session once, then restart
   and choose a new one; export both the old and the current session.
2. Queue several songs, move them to the top and bottom, download, retry,
   clear and change the cache size; compare the ready count and the storage use.
3. Check portrait and landscape, and pause/resume when leaving and reopening the App.
   See also [layout acceptance](android-layout.md#acceptance).
4. Create a public room, join from a separate network and device, register a singer,
   browse, request a real song, seek, switch tracks and reconnect.
   Close the room. Test once with UDP blocked and a TCP/TLS relay on port 443.
5. Generate a diagnostic report: the time, Android, device, build, WebView and
   connectivity results must be filled in; a failed network must read as a failure.
6. Check updates. A test APK must never offer to replace itself with a release.
   Installing an update needs two signed releases.
7. Connect an external display. Audience output needs a device that exposes a
   separate presentation display; system Wi-Fi or HDMI mirroring is something else.
   Browser and emulator tests say nothing about display latency or long sessions.

## 投屏期间的 Android 资源

接收端投屏由共享的 Rust 投屏会话（`cast_session`，见[投屏媒体输出](cast-media-output.md)）执行，没有接收端的独立管线由 libav L1 执行。选择输出必须在 Host 明确确认；Android shell 只根据已提交的状态提供前台服务、通知与系统资源。同一个私有服务（`HostMediaPlaybackService`）播放时使用 `mediaPlayback`，暂停及等待歌曲时使用 `connectedDevice`，保留用户已建立的接收端连接。Android 14+ 的 `connectedDevice` 运行条件由 `CHANGE_WIFI_MULTICAST_STATE` 满足。首次开始需要前台 Activity；已运行的服务直接接收暂停和恢复，Remote 可在后台继续控制。

播放时持有 PARTIAL_WAKE_LOCK 和 Wi-Fi 锁：API 34+ 使用 LOW_LATENCY（系统在该版本把 HIGH_PERF 也映射为 LOW_LATENCY），更早的版本使用后台仍有效的 HIGH_PERF。多播锁不随播放持有，只由 SSDP 发现期间的发现租约持有。暂停时释放 wake/Wi-Fi 锁，恢复时重新获取，保留前台服务以供显式恢复；断开接收端或 Host 关闭时释放服务。低延迟 Wi-Fi 锁仅在连接 Wi-Fi、屏幕亮起且应用前台时由系统启用，不能将持锁视为后台网络保证。

通知停止、移除任务、服务失败、热状态 CRITICAL 依次上报停止原因 1–4；每次输出带租约，旧通知和旧回调不能停止新的输出。配置重建和 Activity 销毁本身不撤销投屏租约；退出 Host 会结束进程，投屏也随之结束。API 29+ 每 15 秒采样热状态，API 30+ 采样 thermal headroom；未知/NaN 投影为 null。达到 CRITICAL 时停止输出并要求降温后显式重试。热状态不构成设备性能验收。

DLNA 投屏开启自适应下载限速时，Rust 通过 `HostCastPlatform.wifiPacingLink` 读取与投屏源 IPv4 地址匹配的 Wi-Fi。API 29–30 使用 WifiManager 的当前连接，API 31 起使用对应网络的 WifiInfo。只返回频率与发送链路速率，不读取 SSID 或 BSSID，不发起扫描或申请定位。API 24–28、缺权限或没有匹配网络时，使用[默认上限](cast-media-output.md#投屏期间的缓存带宽)。

切换应用及配置重建保留同一进程内的 Rust Host。从 Host 根页按返回键退出时，最后一个窗口关闭后，Rust 会停止监听，等待请求和工作线程结束，再释放 AppState 并以 `_exit(0)` 结束进程。若关停阻塞满 6 秒，独立看门狗会强制结束进程。已发布的持久化变更在 AppState 发布前已写入检查点；超时时仍在进行的资源清理可能中断。退出期间重新打开 App，跳板收到旧进程的死亡通知后才启动新的 Host。切换 Remote 也走这条关停路径，跳板在旧进程退出后启动 Remote。Android 强制回收进程时仍可能跳过有序关停。

Host 的 `/api/cast/report` 给出会话和前台服务状态、最近停止原因、锁状态、网络类别和接收端事实。媒体 GET 和路由变化见投屏跟踪中的 `http.get` 和路由阶段。服务成功 promotion 前，诊断的 `output_mode`（请求）和 `service_mode`（已应用）可能不同。

按 Home、跳往外部扫码 App、锁屏都不会主动撤销投屏。已启动的服务可以在后台切换资源模式；缺少首次启动资格时显示明确错误。拒绝通知不阻止服务启动；Android 13+ 可从系统「正在运行的应用」停止，或回 Host 点断开。

合成画面的歌曲切换、等待／暂停卡片和编码由 Rust 投屏工作线程驱动。新点歌提示、操作反馈和卡片翻译由 Host WebView 提供。WebView 冻结时这些动态内容可能延迟或缺失，Rust 按到期时间清除旧提示并按默认文案渲染卡片。后台画面连续性及通知需单独在真机验收。

targetSdk 36 用 INTERNET 获得局域网访问，没有声明 targetSdk 37 的 ACCESS_LOCAL_NETWORK；升级目标 SDK 时必须重新检查局域网权限流程。`HostMediaPlaybackTest` instrumentation 验证实际服务声明、前台准入、锁的获取/释放与暂停恢复，需要连接设备执行。编译 APK 或测试、桌面测试和 Kotlin 单元测试都不能代替真机上的后台、网络切换、长时间播放与温升记录。

参考：[前台服务类型](https://developer.android.com/develop/background-work/services/fgs/service-types)、[Wi-Fi 锁](https://developer.android.com/reference/android/net/wifi/WifiManager)、[热状态采样](https://developer.android.com/reference/android/os/PowerManager#getThermalHeadroom(int))、[局域网权限](https://developer.android.com/privacy-and-security/local-network-permission)。
