# Android Host preview

The launcher name is **bilikara beta** and uses the desktop artwork. The test APK retains
`com.bilikara.app.alpha`. Updating an existing installation requires the same
signing certificate and a non-decreasing versionCode. It is **not** a production
signed release. The technical bootstrap names `android-alpha.html` and
`android_alpha_status` remain compatible implementation identifiers.

## Runtime and UI boundaries

- One adaptive Android Host layout follows the WebView window width and system
  auto-rotation, without manual layout/direction selectors. Player fullscreen
  temporarily requests landscape and restores system orientation on exit.
  See [adaptive layout](android-layout.md).
- Compact landscape upcoming-song panel, with scrollable following songs.
- Queue move requests accept the shared Host's `index` field. Cache usage counts
  actual private media bytes (including partial downloads); cached-song counts
  come from committed, ready current/queued artifacts rather than directory names.
- Choosing **new session** atomically archives the previous session's played
  records, clears current singers/queue/session records, and retains global
  history, login and settings. Export's source selector includes every archived
  session, grouped by date, as well as current-session and all-history records.
  Host saves and Remote downloads render CSV and images in the shared Rust
  export service with the bundled font, the same output as desktop and iOS;
  the Android shell only saves the finished file through the document picker.
  Archives remain in the authoritative Rust checkpoint, not a parallel store.
  There is a 1,000 archive / existing checkpoint-size safety limit; reaching it
  reports an error and preserves records, never silently deletes an old session.
- Diagnostic Markdown supplies UTC generation time, Android/API/device/ABI,
  actual package version, WebView package/version and browser facts. Python is
  explicitly not applicable. Connectivity checks target Bilibili, GitHub and the
  release mirror with bounded timeouts, not D1 scans. Existing sanitizers remain.
  On API 30+ it also reports why the previous main process ended
  (`ApplicationExitInfo`: reason name, status, importance at exit and how long
  before the report), from enumerated names and numbers only; the system
  description and process names are never copied. Earlier releases report the
  record as unavailable. Only a diagnostics export asks for it (bridge action
  `previous-exit`, run off the WebView message thread with a 4 s deadline);
  startup capability probes and update checks use the light `environment`
  and never query the history. A refused or slow query is reported as
  `query_failed` / `query_timeout`. Rust accepts only the enumerated reason
  that names its code, a known importance and bounded numbers, on Android only.
- Internet Remote uses the **same frontend, room lifecycle and Rust protocol**
  as desktop. The native adapter connects already-validated commands to native
  queue/player/catalog/Gacha/rating services. Peer identity, replay/generation
  guards and bounded public metadata projections remain mandatory. Room admin,
  old-session export and updater admin remain Host-only. Local and Internet QR
  images are generated locally; credentials are not sent to a QR service.
- Successfully accepted new songs enqueue the existing bounded Cloudflare
  metadata append operation, matching desktop. No new SQL or table write path,
  bulk import upload, full scan or schema migration was introduced.
- Android update checks select **Android ARM64 APKs**, not desktop archives,
  using the shared Rust release/channel policy. Download URLs are reconstructed
  from fixed GitHub/R2 origins. Release metadata must include a SHA-256 digest
  and bounded size. Android independently checks downloaded size/hash, package
  ID, increasing versionCode, non-debug build and exact signer before offering
  the **system installer**; installing is never silent. Unknown-source permission
  is requested through Android settings and requires another explicit attempt.
  Test builds can check versions but cannot install formal signed APKs.

Room lifetimes follow the shared 1–24-hour UI (default 12) and the expiration
returned by the deployed signaling Worker. This work does not deploy a Worker.
The catalog Worker must support the documented cursor-pagination contract.

The APK bundles the shared libav/Signalsmith companion, built with NDK
27.0.12077973 for the selected 64-bit ABI. Startup admits only the installed
`ApplicationInfo.nativeLibraryDir` companion and validates L0/L1 capability
before starting Host workers; missing or incompatible libraries fail explicitly.
The [durl copy profile](../media-libav/COPY_REMUX.md) uses this same installed
companion for single-file FLV and MP4 extraction. An older companion without
the profile reports extraction unavailable for that part.
Local playback continues in WebView. A composited cast (TV picture
*Composited*) decodes, overlays and encodes on the GPU and the platform H.264
encoder (`HostCastCompositor`, MediaCodec with GLES surfaces), including the
held pause frame and the full-screen cards of the continuous stream; the
companion only muxes the encoded video with the L1 audio. Kotlin lists the codecs
this device reports for the actual input and runs the pair Rust names; ranking,
retries and time limits are shared policy. See
[composited casting](purek-media-output.md). Native libraries, licenses and the complete
rebuild kit are assembled by `app/media.gradle.kts`; see the
[media rebuild contract](../media-libav/REBUILD.md#android). This establishes
software availability, not physical receiver qualification.

## Use the Android app as a LAN or Internet Remote

On the Host playback toolbar, tap **Switch to Remote**, scan another Host's LAN or
public room QR code with the camera or import its image, then confirm the displayed address.
The scanner accepts an explicit private, link-local or carrier-grade NAT IPv4
address and port. It rejects this device's own addresses and active room invitation.
The same Host can offer both entrances. A LAN code opens its local Remote. A public code opens
`https://rtc.kevinx96.icu/remote` with the invitation in its URL fragment.
The app also accepts the Host's `/remote.html` QR codes and saved invitations,
and opens the canonical path directly. Both document paths use the same
exact HTTPS origin and accept only the original fragment or no fragment.
The app accepts the Host-generated room ID, join token and unexpired millisecond timestamp
in their canonical order. The confirmation shows only the public site. Android Keystore
protects the invitation stored for task restoration. Returning to Host clears it.
The switch is hidden in legacy mode.

The local Host pauses the current program, waits for an active cast to disconnect,
and closes its public signaling room before handing off. If a step fails, the
dialog names the failed step and the Host stays open. If the local cast has
disconnected but the receiver's Stop or deregistration cannot be confirmed,
reconnect the receiver and retry, or choose **Switch anyway** and confirm the
receiver risk. Pause, local disconnection and room closure still have to
complete. Completed cleanup steps keep their effects. A separate
`:restart` Activity observes the Host process exit before opening the Remote
WebView. Local Remotes and ear monitoring disconnect. The new Activity has
no Tauri bootstrap, native Host listener or cast foreground service.

In Remote mode, **Return to Host** is beside the Remote header menu. Older
pages retain an Android return button. System Back dismisses the active Remote
panel or dialog first, then navigates page history and returns to Host at the
root. Required first-time registration offers a confirmation before leaving,
and its dialog also offers a secondary Return to Host action.
Returning from Remote automatically continues the previous local session,
including the current song, queue and singers. The current song stays paused at
the position confirmed before the handoff: the shell carries that bounded hint
back to the same Host page, and the ordinary automatic-advance countdown is not
armed for it. A reopened checkpoint gives the continued queue item a new
incarnation, so the hint names the stable queue item and its audio variant and
applies to the restarted program only when both still match; otherwise the song
stays paused from its start. Only a launch with an active return (a valid return
ID) holds a song: a launch after Remote was removed from Recents clears any
leftover hint and keeps the ordinary countdown. Until the shell reports whether
the launch is a return, the Host arms no countdown, then arms it once.
Media may need to download again after the Host process restarts. Ordinary
cold launches retain the existing session choice. LAN clients must scan the new QR code.
After Android reclaims the app process, the launcher restores the retained
Remote task. Removing that task from Recents makes the next launch open Host.
If a page fails to load within 12 seconds, **Retry connection** retries the same
target. **Scan again** returns to Host and opens the scanner after the session
has resumed. In an Android emulator, scan the computer’s LAN address; the Host
may reject requests addressed to the emulator alias `10.0.2.2`.
Rotation retains the running WebView. The legacy MainActivity launch component
also routes through this mode decision. The app WebView has no download path.
A LAN Remote saves a history export (CSV or images) through the origin-scoped
`BilikaraRemoteExport` bridge (`RemoteExports.kt`): the page sends only the
validated format, source and page size; the App itself requests the Host's
`/api/playlist/export` with this device's cookie and `Origin` (no redirects,
CSV/PNG/ZIP only, a `bilikara-*` file name matching that type, at most 256 MiB),
keeps the file in its private cache and offers the system save window. Bridge
messages are limited to 2 KiB of UTF-8. One export runs at a time, and its slot
stays taken until its own download or write has stopped and its own save window
has returned. A save window result is applied only to the export that opened it;
any other result (including one restored into a recreated Activity) is ignored,
with nothing written or deleted. The chosen document is opened once, read/write and
without truncation; its size comes from that same descriptor and only an empty
document is written, then cut to the written length. A document with content is
never touched (the page asks to save as a new file), and one whose size the provider
cannot report is refused with its own request to choose another location. Closing
the export dialog cancels the export: the page stops waiting at once, and the App
stops the download or the write at the next 64 KiB chunk. A cancel before the open
opens nothing, one during the open writes nothing, and one during the write cuts the
document back to empty; nothing is ever deleted. A navigation, exit or destroy does
the same without a reply; with the save window open, the prepared file is released
at once. Prepared exports and camera photos carry their Activity instance's tag in
the private cache. A new instance (a recreation or a process restore) removes the
files of instances that are gone, checking each file's owner against the live
instances at the moment of deletion. A public room has no such bridge, and the
Remote page keeps the export button hidden whenever the bridge is absent.

The Remote page itself comes from the app. Remote mode still navigates to the
scanned Host's `/remote` (or the hosted room page), but serves the Remote assets
listed by `scripts/sync_internet_remote_assets.ps1`, `static/pic` and the
app-only `static/remote-builtin.js` from the APK (`assets/remote-builtin`,
generated by `remote-builtin.gradle.kts`). API, events, media and signaling stay
on the network, so the origin, device cookie, bridges, proxy rules and the
hosted page's headers are unchanged. A LAN Host is joined natively first: the
app requests `/remote` (keeping or renewing the device cookie, so no entry page
appears) and checks `/api/state`. The bundled document follows the phone's app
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

Android network security configuration enables cleartext because a QR-selected
IPv4 address and port cannot be expressed statically. Host WebViews admit only
loopback HTTP. In LAN Remote mode both the WebView request client and Chromium's
process-wide proxy rules restrict traffic to the selected origin, including
redirects and requests made outside WebViewClient callbacks. For covers, a
native HTTPS GET accepts image subrequests to the shared Remote image CDNs
(`*.hdslb.com`, `*.bilibili.com`, and `i.ytimg.com`) on port 443. It checks
every redirect, returns raster image types only and caps a cover at 8 MiB.
The WebView keeps its original proxy rules for navigation. This mode requires
WebView proxy override support. Remote receives its origin-scoped mode
bridge. Only the hosted room also receives a TURN policy bridge. Both check the main frame. LAN camera requests are denied. Image
import uses Android's document picker. On a LAN Remote a capture image input (the
scanner's camera button) instead asks for the App's camera permission and opens the
system camera, which writes one photo into the App's private cache; a refused or
unavailable camera falls back to the document picker with a short notice. Each file
chooser request belongs to one page document: a reload or navigation answers it with
nothing, and a later permission, camera or library result for it is dropped. Each
library or camera launch keeps its launcher (under its own request id) until its own
result returns, so a request made meanwhile is answered with nothing instead of
receiving that late result. A public
room keeps its in-page camera and the document picker.
In LAN and public rooms alike, only a main-frame HTTPS link the user activated
leaves the Remote, as an ordinary browsable `ACTION_VIEW`: the system chooses the
handling app (usually the browser, or an app registered for that link); other
navigations away from the Remote stay blocked. A pending camera permission request keeps the scan while the
system dialog hides the page, within the same accepted assistance request only.

Public rooms admit the hosted HTTPS origin and its WSS signaling origin on port 443.
The client connects to `/v1/rooms/<room-id>/socket` and authenticates both ordered
DataChannels using the room password. The App removes the invitation fragment
from the current history entry after reading it. Mixed content is blocked.
Chromium uses default STUN or the ICE configuration authenticated by the current
room signaling socket. UDP needs no HTTP proxy exception. Before ICE negotiation,
the trusted page sends only the TCP TURN URLs from that validated configuration
to Android. The shell trusts this main-frame code for signaling provenance and
independently validates each endpoint. Peer messages, URL parameters and
browser storage cannot supply them.
Android checks the room and accepts up to eight exact public endpoints on ports
443, 3478 or 5349, including the default ports of the TURN schemes.
`turn:` requires `?transport=tcp`; `turns:` permits an omitted transport or TCP.
All DNS answers must be public. Wildcards, local names, private and reserved
addresses, credentials in URLs, and unrelated ports are rejected.

Chromium looks up the proxy for both WebRTC TCP and TLS using an HTTPS URL.
Each bypass is exactly `https://host:port`, preserving the cleartext HTTP boundary.
[Chromium TCP socket implementation](https://github.com/chromium/chromium/blob/main/services/network/p2p/socket_tcp.cc#L88-L107)

WebView ProxyOverride cannot express a TURN-only rule or pin DNS answers. The
exception retains the service's hostname for certificate checks and trusts its
DNS during the peer session. WebViewClient still rejects foreign document and
resource requests. Chromium traffic outside those hooks, including redirect
hops, shares the exact HTTPS exception for the relay.
Peer retirement, retry, navigation and native exit revoke the exception.
The existing cover fetcher retains its raster-only CDN rules. The bundled public document alone
sends `Permissions-Policy: camera=(self)` (microphone and geolocation stay off; the hosted page keeps
its own header) so its Pure K assistance scan can use the camera. Before that request its scanner asks
the App through the mode bridge (`camera-permission`, id-bound reply; `open-app-settings` for a camera
that is turned off). Both answer only that bundled public main document; the WebView request is then
granted video capture only. The Remote never receives the Host bridge. DataChannels require no
microphone or camera grant.

The room form shows connection errors with Retry, Scan again and Return to Host.
Page loading has a 12-second deadline. A foreground join has a 65-second overall
deadline in addition to the transport's stage deadlines. Returning to the
foreground gives a pending join a fresh 65 seconds. Backgrounding the app
retains its document and the existing 180-second presence grace, page proof and Host
approval rules. Explicit return attempts to acknowledge departure before closing
the channels, peer and signaling socket. If the path has already failed, the Host
expires its disconnected lease. Deploy the updated shared Remote assets to enable
the app controls and TCP TURN handoff on the public site. For an older hosted
page the shell hides its loading button when it detects the password form;
Android Back remains available. Test the APK with UDP blocked and a provisioned
TCP/TLS relay on port 443.

## Android System WebView compatibility

Android's `minSdk = 24` describes the native OS API floor, not the installed
WebView's JavaScript, rendering or native-bridge support. The default standard
mode UI capability baseline is **Chromium 111**, derived from the unguarded capabilities
listed in [WebView support and compatibility checks](android-webview-support.md). The former
93-era JavaScript baseline alone does not cover the current UI. This is a
capability floor, not certification of every provider/device at that version.
It does not require users to replace the system provider.

Open **My → Settings → Diagnostics → WebView compatibility check** to see the
actual provider/package/version, native message bridge and webpage capabilities.
The startup document also has this action. A native dialog opens automatically
for an old/unknown provider or missing message bridge, even if the shared
frontend cannot parse. It offers **Copy diagnostics** and **Close**. On the
startup page it also offers **Enter compatibility mode** (进入兼容模式) when the
actual provider is at least Chromium **83**, the native bridge works, and the
required compatibility primitives are present. This is an explicit choice;
a supported provider uses standard mode automatically. Compatibility mode reuses
the same UI and Rust Host with missing-capability adapters. WebView 83–90 uses
generated CSS syntax adapters and simplified CSS motion; compatibility mode on
91 keeps its existing path. The displayed mode names are 标准模式 (standard mode)
and 兼容模式 (compatibility mode); their internal `latest` / `legacy` identifiers
remain unchanged.
It does not open a store or ask users to install another WebView; availability
of component updates varies by ROM/vendor. Actual engine capabilities are
checked at startup. APK `minSdk` cannot constrain the independently installed
WebView's version, so the native OS floor remains 24.

State loading and public-room creation use `AbortController` with bounded timers;
they do not require the newer `AbortSignal.timeout`. The LAN entry and its QR
arrive in Host state and do not require a public signaling room. Public-room
creation is a separate network operation, with its QR generated by the local Host.

If the interface still does not respond, copy the native diagnostic report and
include OS/MIUI and bilikara versions. It contains environment/capability facts,
not room tokens or application records. Android's OS version alone does not
establish [`WEB_MESSAGE_LISTENER`](https://developer.android.com/reference/androidx/webkit/WebViewFeature#WEB_MESSAGE_LISTENER)
availability. Linux Chromium checks cannot certify Android bridges, rendering
or a particular MIUI build.

## Deferred by the user

General external-link integration, developer mode and diagnostic ZIP packages.
Independent Android audience output depends on a device exposing a separate
presentation display; system WiFi/HDMI mirroring is a different capability. Neither real hardware display latency nor long-session
reliability is claimed by desktop browser or emulator tests.

## APK workflow and signing

Manual `Bundle` builds Android ARM64 with `target=android`, `mobile` or the
default `all`. It retains native build/signature/package checks without waiting
for full Desktop/Mobile CI. PR and branch `CI` never builds install packages.
The locked Tauri CLI honors `NDK_HOME`, so Rust and the native media companion
use the selected NDK 27. Android CI debug builds use `line-tables-only` Rust
debug information to fit hosted-runner disk limits while retaining file/line
backtraces; local debug profiles and debug assertions remain unchanged. The
same setting is present during Rust cache restoration to keep profiles distinct.
Manual branch builds produce clearly named **debug test artifacts**; they do not
upload APKs to a Release or R2. Manual Actions builds restore the independent
beta key from `ANDROID_BETA_KEYSTORE_BASE64` (PKCS12, alias `androiddebugkey`,
standard debug passwords `android`). Both the restored certificate and final
APK must match the public pin in `scripts/android_release.mjs`; missing or
mismatched signing material fails the manual build. Keep the private key backed
up outside Git and build caches; do not regenerate it between runs or branches.

PR CI does not produce APK artifacts or receive signing keys. Retained older
`ephemeral-debug` artifacts used temporary runner keys. Local builds retain the
developer's debug signer unless an explicit
`ANDROID_BETA_KEYSTORE_PATH` is supplied. These packages, and older CI packages
signed with a runner's temporary debug key, are not necessarily upgrade-compatible
with manual beta builds. Changing to a fixed key cannot repair an existing
signature mismatch without the old key; preserve data before planning migration.
This does not introduce an automatic uninstall or data reset.

Tags require all four separate release signing secrets,
with no fallback to publishing a debug package:

| Secret | Value |
| --- | --- |
| `ANDROID_KEYSTORE_BASE64` | Base64-encoded release keystore |
| `ANDROID_KEYSTORE_PASSWORD` | Keystore password |
| `ANDROID_KEY_ALIAS` | Signing entry alias |
| `ANDROID_KEY_PASSWORD` | Signing entry password |

If release signing is not configured, the tag Android job fails explicitly and
the combined R2 mirror waits rather than advertising an incomplete bundle.
No new Cloudflare secret is required: R2 continues using `R2_ACCOUNT_ID`,
`R2_ACCESS_KEY_ID`, `R2_SECRET_ACCESS_KEY` and `R2_BUCKET`.

Signed tag assets are `bilikara-vX.Y.Z[-preview.N]-android-arm64.apk`. The mirror
waits for the configured six-target Bundle gate (including unsigned iOS),
uploads all required assets and corresponding-source material, and publishes the release
list plus per-tag/stable metadata. Metadata retains GitHub's SHA-256 digest.
Android's versionCode mapping preserves preview-to-stable upgrades; downgrading
to an older stable base is rejected by Android even if desktop offers that
channel switch. Debug and release package IDs/signers differ: do not uninstall a
test installation expecting its local data to transfer into a new release app.

## Device acceptance

Pure K photo/image recognition runs locally in Rust with the same bounded QR
decoder on Android and desktop. Import accepts one valid room QR, not an
arbitrary URL or a choice among multiple rooms. A successful decode prepares
the official authorization link; it does not establish authorization or connect
to the room.

Android's authorization action targets WeChat explicitly. If WeChat does not
accept external web links, the action copies the official link and opens WeChat
so it can be pasted into a chat and opened there. Missing WeChat is an explicit
error. Desktop follows ChunK-Helper's authorization workflow: copy the official
link, paste it into a WeChat chat (for example File Transfer), and open it within
WeChat. Return to bilikara and check the connection after official authorization;
neither platform opens this link in an ordinary browser or a Host WebView.

1. Install a newer beta APK over a beta signed with the same certificate,
   without uninstalling. Confirm icon/name and
   that login/settings survive. Continue an existing session once, then restart
   and choose new; export both the old session and the new empty/current session.
2. Queue several songs; move to top/bottom and verify ordering. Download, retry,
   clear and change cache size; compare ready counts and storage usage after the
   two-second metadata refresh. Partial downloads correctly occupy space.
3. In landscape, verify countdown, current title and following-song list are
   reachable. Portrait pages, background pause/foreground resume remain intact.
4. Create a public room, scan from a separate network/device, register a singer,
   browse/search, add a real intended song, seek, switch tracks and reconnect.
   Close the room. Validate expiration against the deployed Worker's response.
5. Copy diagnostic Markdown: generation time, Android/device/build/WebView and
   connectivity results should be populated; failed networks report failure,
   not blank success. Do not share an unsanitized native checkpoint.
6. Check app updates. The test build must never offer to overwrite itself with a
   differently signed formal APK. Release installation and R2 publication need
   a future signed tag and remain unverified until that run exists.

Implementation and acceptance here make no production D1 queries or fabricated
song/rating submissions. Hardware and real release-pipeline results must be
recorded separately from local regression results.

### 实验性网络媒体播放的 Android 资源

DLNA 投屏开启自适应下载限速时，Rust 网络监测线程通过 `HostCastPlatform.wifiPacingLink`
读取与投屏源 IPv4 地址匹配的 Wi-Fi。API 29–30 使用 WifiManager 的当前连接，
API 31 起使用对应网络的 WifiInfo。只向 Rust 返回频率与发送链路速率，不读取
SSID 或 BSSID，不发起扫描或申请定位。API 24–28、缺权限或没有匹配网络时，
使用[保守上限](purek-media-output.md#投屏期间的缓存带宽)。

接收端投屏由共享的 Rust 投屏会话（`cast_session`，见 `docs/purek-media-output.md`）执行，无接收端的独立管线由 libav L1 执行。选择输出必须在 Host 明确确认；Android shell 只根据已提交的状态提供媒体播放前台服务、通知与系统资源。同一个私有服务播放时使用 `mediaPlayback`，暂停及等待歌曲时使用 `connectedDevice` 保留用户已建立的接收端连接。Android 14+ 的 `connectedDevice` 运行条件由已有的 `CHANGE_WIFI_MULTICAST_STATE` 满足。首次开始需要前台 Activity；已运行的服务直接接收暂停和恢复，Remote 可在后台继续控制。通知停止、移除任务及系统结束服务分别按其原因释放租约。

播放时持有 PARTIAL_WAKE_LOCK 和 Wi-Fi 锁：API 34+ 使用 LOW_LATENCY（系统在该版本把 HIGH_PERF 也映射为 LOW_LATENCY），API 29–33 使用后台仍有效的 HIGH_PERF（此前 API 29+ 即用 LOW_LATENCY，独立本地 L1 输出同样适用这一变化）。多播锁不再随播放持有，只由 SSDP 发现期间的发现租约持有。暂停时释放 wake/Wi-Fi 锁，恢复时重新获取，保留前台服务以供显式恢复；断开接收端或 Host 关闭时释放服务。低延迟 Wi-Fi 锁仅在连接 Wi-Fi、屏幕亮起且应用前台时由系统启用，不能将持锁视为后台网络保证。通知停止、移除任务、服务失败、热状态 CRITICAL 依次上报停止原因 1–4；每次输出带租约，旧通知和旧回调不能停止新的输出。API 29+ 每 15 秒采样热状态，API 30+ 采样 thermal headroom；未知/NaN 投影为 null。达到 CRITICAL 时停止输出并要求降温后显式重试。热状态不构成设备性能验收。

正常切换应用及配置重建保留同一进程内的 Rust Host。从 Host 根页按返回键退出时，最后一个窗口关闭后，Rust 会停止监听，等待请求和工作线程结束，再释放 AppState 并以 `_exit(0)` 结束进程。若关停阻塞满 6 秒，独立看门狗会强制结束进程。已发布的持久化变更在 AppState 发布前已写入检查点；超时时仍在进行的资源清理可能中断。退出期间重新打开 App，跳板收到旧进程的死亡通知后才启动新的 Host。切换 Remote 也走这条关停路径，跳板在旧进程退出后启动 Remote。Android 强制回收进程时仍可能跳过有序关停。

用户可在 Host 的 `/api/cast/report` 查看会话和前台服务状态、最近停止原因、锁状态、网络类别和接收端事实。媒体 GET 和路由变化见投屏跟踪中的 `http.get` 和路由阶段。

Home、跳往外部扫码 App、锁屏不会由 Activity 回调主动撤销投屏。已启动的服务可以在后台切换资源模式；缺少首次启动资格时显示明确错误。移除任务和通知停止仍明确结束对应投屏租约。拒绝通知不阻止服务启动；Android 13+ 可从系统「正在运行的应用」停止，或回 Host 点断开。服务成功 promotion 前，诊断的 `output_mode`（请求）和 `service_mode`（已应用）可能不同。

L2 的歌曲切换、等待／暂停卡片和合成编码由 Rust 投屏工作线程驱动。新点歌提示、临时操作反馈和卡片翻译由 Host WebView 提供。WebView 冻结时这些动态内容可能延迟或缺失，Rust 按到期时间清除旧提示并按现有默认文案渲染卡片。后台 L2 画面连续性及通知独立验收。

当前 targetSdk 36 使用 INTERNET 获得局域网访问；按照 Android 官方要求，尚不声明或请求 targetSdk 37 的 ACCESS_LOCAL_NETWORK。升级目标 SDK 时必须重新检查局域网权限流程。Android 的 `HostMediaPlaybackTest` instrumentation 验证实际服务声明、前台准入、锁的获取/释放与暂停恢复；需要连接设备执行。没有设备时只能报告 APK/测试编译，不得以桌面或 Kotlin 单元测试替代 G4 后台、网络切换、两小时播放与温升记录。

参考：[前台服务类型](https://developer.android.com/develop/background-work/services/fgs/service-types)、[Wi-Fi 锁](https://developer.android.com/reference/android/net/wifi/WifiManager)、[热状态采样](https://developer.android.com/reference/android/os/PowerManager#getThermalHeadroom(int))、[局域网权限](https://developer.android.com/privacy-and-security/local-network-permission)。
