# 局域网 Remote 耳返

耳返把 Host 当前歌曲的独立音轨送到同一局域网的 Remote 浏览器，适合戴耳机听原调伴奏或原唱。先进入正在使用的房间、登记歌手身份，再在 Remote 的“耳返”面板点击“开启耳返”。Host 设置中的“局域网耳返 → 允许局域网耳返”是整个房间的许可；Remote 的开启按钮只控制本机播放。

Rust AppState 是许可、会话代次、音轨窗口和转码状态的唯一权威。公网 Remote 不提供耳返，也不投影锚点或 `capabilities.ear_monitor`；Python 源码 Host 不实现这些接口。耳返不能用作公开媒体地址或任意缓存文件下载接口。

## 使用范围与浏览器限制

- 只支持 Host 本地 Web 播放（锚点 `source: "web"`）。投屏或 native output 接管后停止耳返；转码工作也给投屏让位。输出所有权见[纯 K 媒体输出](purek-media-output.md)。
- 耳返不跟随 Host 变调，始终是原调音轨；不把 Host 的音量、DSP 或变调图复制到手机。
- 首次开启必须由用户点击解锁音频。刷新、浏览器重启、系统中断后可能要再次点击；复用同一音频元素不能消除浏览器的自动播放限制。
- 锁屏耳返不可用。iOS Safari 在后台或锁屏时可能暂停音频或中断 AudioContext；Android 后台定时器节流也无法保证同步。保持页面在前台、屏幕亮着。这不是原生后台音频服务。
- 蓝牙和设备输出缓冲会产生额外延迟，浏览器不能可靠地测出蓝牙延迟。用耳返的本机提前量手动调整（默认 200 ms）；这是设备偏好，不改 Host 的 AV 延迟。暂停、换歌、seek 或恢复前台后会重新对齐。
- 原文件也须由浏览器支持。杜比 AC-3/E-AC-3 暂不转码，能否播放依设备而定；无法播放时显示本歌无可用音轨，可换同首其他音轨。

对时使用 Host 单调时钟；Host 重启后必须重新采样。Remote 取多次往返中最小 RTT 的样本，使用 SSE heartbeat 检测漂移。锚点字段、音频时间与 AV 延迟公式见[原生桌面锚点约定](native-desktop.md#lan-ear-monitor-playback-anchors)。网络抖动、浏览器调度和不同设备的输出缓冲仍会影响实际听感。

## 接口与权限

以下均由原生 Rust Host 提供，成功的 JSON 响应是 `{ "ok": true, "data": ... }`。音频路由直接返回媒体字节。身份使用现有设备 cookie，不在 URL、诊断包或歌曲元数据中携带凭据。

| 方法与路径 | 使用方与行为 |
| --- | --- |
| `GET /api/ear-monitor/clock` | 已认证 Host 或 LAN Remote；返回 `data.host_mono_ms`。每设备滚动一秒最多 10 次，标签页共用预算。 |
| `GET /api/ear-monitor/tracks` | 当前会话代次中已登记歌手的非 Host LAN Remote；列出缓存就绪的当前歌和等待队首。可用 `item_id=<id>` 选择其中一首，`want=<variant_id>` 提示所选音轨并触发按需调度。 |
| `GET` / `HEAD /api/ear-monitor/audio/<item>/<artifact>/<variant>?v=1` | 同上；读取普通原音轨或就绪派生音轨；准备中返回 409。必须使用 tracks 返回的 `url`，保留参数版本。 |
| `GET` / `HEAD /api/ear-monitor/original/<item>/<artifact>/<variant>` | 同上；仅需转码的音轨提供 `original_url`，始终绕过派生文件读取原音轨，不因准备中返回 409。 |
| `POST /api/ear-monitor/settings` | **仅 Host**；JSON `{ "enabled": true }` 或 `false`，提交 AppState 命令后返回普通原生快照。Remote 不得调用此接口或其他 Host-only API。 |

LAN 判定接受 loopback、私有与 link-local 地址，包括 IPv6 ULA/link-local、IPv4 映射 LAN 地址和 RFC 6598 的 100.64/10。全局 IPv6 不能单靠地址证明在局域网内，因此不开放。仅有可达地址不够：tracks/audio/original 仍检查非 Host 身份、登记状态和当前会话代次。Host 播放器使用原有 `/media/`，Remote 不应绕过耳返路由访问它。

`player_settings.ear_monitor_enabled` 持久化且默认 `true`，旧数据缺字段时也为 `true`。关闭许可使快照的 `capabilities.ear_monitor` 为 `false`，Remote 据此隐藏入口；后续 clock/tracks/audio/original 请求返回 403 `ear_monitor_disabled`。已取得租约的响应正常结束。Host 设置接口关闭时仍可用，以便重新开启。

音频支持单段字节 Range（206）、HEAD 和不可满足的范围（416）。tracks/audio/original 使用独立的 16 个全局服务槽位；audio/original 另有每设备最多 3 个并发响应的限制。响应完成、失败或断开后释放许可及媒体租约，清缓存不能提前删除正在读取的源文件。

### Tracks 数据与交付状态

`data.items[]` 包含 `item_id`、`artifact_set_id`、`role`（`current` / `next`）、`host_selected_variant_id` 和 `tracks[]`。每条音轨包含 `id`、`label`、`page`、`mime`、可空的 `codec`、`source_codec`、`source_rate`、`delivery`、`state`、`url`；需转码时还有 `original_url`。探测不明确的编码或采样率为 `null`，不能假定所有 MP4 都是 AAC-LC。

| `state` | `delivery` | 使用方式 |
| --- | --- | --- |
| `ready` | `original` | 普通音轨，直接播放 `url`。 |
| `preparing` | `original` | 需转码但尚未就绪；`delivery` 仍保留初始化值，不能据此直接播放。按 `retry_after_ms`（当前 2000）重新拉 tracks，audio 返回 `ear_track_preparing`。 |
| `ready` | `transcoded` | 派生 AAC 音轨就绪，`mime: "audio/mp4"`、`codec: "mp4a.40.2"`，播放返回的版本化 `url`。 |
| `failed` | `original_fallback` | 原文件回退，`reason` 为 `ear_transcode_unavailable` 或 `ear_transcode_failed`，显示“未转码，延迟可能不同”。audio 也可返回原文件；此状态本身不是 HTTP 错误。 |

### 错误与缓存语义

| HTTP | 代码 | 含义与处理 |
| --- | --- | --- |
| 403 | `ear_monitor_unavailable` | 非局域网、不符合耳返身份或会话要求；不能绕过检查重试。无效/过期凭据还可能由公共授权层返回其现有 403 错误。 |
| 403 | `ear_monitor_disabled` | Host 关闭房间许可。 |
| 429 | `ear_monitor_busy` | 对时预算或耳返并发预算已满；稍后重试。 |
| 404 | `not_current` | 歌曲不在当前歌/队首窗口、缓存未就绪、音轨缺失或地址无效；重新获取 tracks。 |
| 404 | `not_transcoded_track` | 对不需转码的普通音轨请求 original；使用 tracks 的 `url`。 |
| 409 | `ear_track_preparing` | audio 的派生文件尚未就绪；错误附带 `retry_after_ms`。original 不返回此错误。 |
| 410 | `stale_artifact` | 源工件集已替换；丢弃旧 URL，重新获取 tracks。 |
| 410 | `stale_parameters` | audio 参数版本不支持，或查询不是单独的当前 `v=1`（包括重复、空值、其他参数）；重新获取 tracks。 |

版本号由 Rust 的 `PARAMETERS_VERSION` 决定；转码参数改变必须递增。当前版本的 audio 和独立 original 使用 `private, max-age=31536000, immutable`；**失败回退的 audio 即使带当前版本也使用 `private, no-store`**。兼容的无参数 audio 也为 `private, no-store`，避免旧 URL 的 FLAC 缓存被误当作新 AAC；Remote 不应自行删掉 `?v=1`。original 路由不需要版本参数。

## 转码与原文件回退

所有 Remote 采用同一策略：所有 FLAC、采样率高于 48 kHz、超过双声道，或 AAC 不是已确认的 LC（Audio Object Type 2）时需要转码；AC-3/E-AC-3 排除在外。目标固定为 **AAC-LC、48 kHz、双声道、192 kbps、faststart `.m4a`**，不执行变调。原生编解码 ABI、格式边界、priming/edit-list 与可复现验证见 [EAR_AUDIO](../media-libav/EAR_AUDIO.md)，本页只定义服务和客户端合同。

只有耳返请求才触发按需转换，一条工作线程串行执行，当前歌优先于队首。歌曲离开当前/队首窗口、许可关闭或十分钟无耳返请求会取消工作；投屏占用输出时让位。超时按源时长的两倍加 30 秒计算，最多 30 分钟；时长未知时为 10 分钟。

companion 缺失、不兼容、探测/解码/编码/存储失败、配额不足或超时会回退原文件。同一源工件/音轨的失败在本进程内不重试；最多保留 1024 条失败记录，达到上限后停止接纳新转换，直到进程重启，`admission_closed` 反映该状态。成功项的淘汰不会解除这个失败保护。

Remote 准备等待最多 60 秒，然后用该音轨的 `original_url` 播放当前歌并提示“未转码，延迟可能不同”。此后即使派生文件就绪，也不在这首歌的播放中途自动切换；下一首或用户重选音轨时再拉取 tracks。后端继续转换，不记录某个设备是否选择了原文件。原文件也不能播放时提示本歌无可用音轨，保留切换同首其他音轨的机会。

## `.ear` 存储与诊断

派生文件位于 `<cache_root>/.ear`，与 `.cast` 平级。它使用独立的 **256 MiB（268435456 字节）**预算，不计入歌曲缓存大小、`cache_metrics` 或普通缓存容量统计。键是 `(artifact_set_id, variant_id, 参数版本)`；源工件替换或退役后不再列出相应派生音轨。

沿用[共享文件存储与恢复合同](../media-libav/CAST_MUX.md#storage)：随机独占目录、独占 `.part`、失败删除临时文件、成功同步并校验大小后不覆盖发布。文件读者持有租约直到响应关闭，最后一个租约释放后才可实际删除。按最近读取时间 LRU 淘汰无读者的文件，保护当前歌和队首；没有安全空间时回退，不删除仍受保护或在读的文件。启动和清缓存的恢复只删除无锁孤儿，保留活跃会话及读者；恢复失败保持隔离，不能扩大到用户缓存文件。具体存储实现由 Rust 共用，Remote 无权操作 `.ear` 或提供路径。

Host 实时 `ear_monitor` 面板可含最近设备名与音轨 ID，仅供本机管理。诊断包的 `runtime-state.json → diagnostics.ear_monitor` 使用更窄的匿名投影：

- `enabled`、`lan_connected_devices`（LAN SSE 设备数）、`lan_connections`（LAN SSE 连接数）。
- `audio.listeners`（当前会话代次最近 60 秒请求过音频的设备数）、`audio.active_connections`（当前会话设备占用的音频响应许可数，含同设备尚未退完的旧代次响应），及最多 16 条匿名 `audio.recent`（`last_seen_ago_s`、`bytes`）。字节在响应完成、失败或取消时一次性提交，进行中的读取量尚未计入；旧代次完成不会记入新代次。
- `transcode.queued/running/ready/failed`、`admission_closed`、累计 `attempts/completed/cancelled`，以及最后 20 条 `recent`：固定阶段 `stage`、`elapsed_ms`、`source_codec`、`source_rate`。未知阶段归为 `unknown`，白名单外编码为 `null`。

耳返诊断不包含令牌、摘要、设备凭据、设备名、文件路径、歌曲标题或音轨标识，也不接收 Remote 传来的任意诊断文本。统计是瞬时观测，不是持久化的收听历史；不为了统计另增 SSE 状态修订。投屏的设备诊断和实际接收端资格仍由[投屏文档](purek-media-output.md)定义。
