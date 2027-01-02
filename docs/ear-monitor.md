# 耳机原唱垫音

耳机原唱垫音把 Host 当前歌曲的独立音轨送到同一局域网的 Remote 浏览器，适合戴耳机听原唱或原调伴奏。界面以外的代码标识、路由、字段和诊断沿用 `ear_monitor`。

使用步骤：手机进入房间并登记歌手身份，打开 Remote 播放抽屉，在「耳机原唱垫音」标题右侧打开开关，再按需要调整「耳机延迟补偿」和「垫音音轨」。

Host 的「设置 → 投屏与耳机 → 允许局域网耳机原唱垫音」是整个房间的许可，默认开启；关闭后 Remote 不再显示这一组。Remote 的开关只控制本机。

Rust AppState 是许可、会话代次、音轨窗口和转码状态的唯一权威。公网 Remote 不提供垫音，也不投影锚点或 `capabilities.ear_monitor`；Python 源码 Host 不实现这些接口。垫音接口不能用作公开媒体地址或任意缓存文件下载接口。

本文写服务和客户端必须守住的约定。数值在 `static/remote-ear-monitor.js` 和 `static/host-observation-clock.js` 开头的 `limits`，以及 `rust-runtime/src/native_host/ear_monitor/`。

## 使用范围与浏览器限制

- 只支持 Host 页面自己播放的歌曲（锚点 `source: "web"`）。投屏、检测本机，或锁屏后的 iPhone Host 自己发声时停止垫音，转码也给投屏让位。
- 垫音始终是原调音轨，不跟随 Host 变调，也不把 Host 的音量或 DSP 复制到手机。Host 变调时 Remote 会提示。
- 垫音音轨独立于 Host 的原唱／伴奏及分 P 选择，优先复用用户明确保存的选择，否则取 Host 当前音轨。同一首歌内 Host 切换音轨或分 P 时保留 Remote 的选择。所选音轨不可用时回退到其他候选，并显示实际使用的音轨。
- 首次开启必须由用户点击来解锁音频，播放在这次点击的调用栈内直接开始。刷新、浏览器重启或系统中断后可能要再次点击。引擎接受开启后，即使解锁或首次对时未完成，也可以立即关闭；作废的开启不再触发回调，媒体元素始终不答复 `play()` 时也会释放等待。
- 支持浏览器允许的后台／锁屏收听，并通过 Media Session 提供本机播放／暂停；它们不控制 Host。系统冻结、省电和自动播放策略仍可能中断声音。
- 安卓 App 的 Remote 模式另用 mediaPlayback 前台服务保持锁屏收听。只有用户停止（「停止垫音」或移除任务）才关闭垫音；标准媒体停止键与暂停一样，只暂停本机。系统拒绝启动或回收该服务时只失去后台保活。
- 浏览器不能可靠地测出蓝牙和设备输出缓冲的延迟。「耳机延迟补偿」是本机提前量，正数使垫音提前；按设备保存，每首歌共用，不改 Host 的音画延迟。
- 原文件也须由浏览器支持。杜比 AC-3／E-AC-3 不转码，能否播放依设备而定。

界面的短状态只反映定位、起播或等待 Host 是否完成，不随小偏差闪动。关闭抽屉不会重建音频元素，也不会重置已保存的补偿和音轨选择。

## 按事件对齐

正常播放时 `playbackRate` 始终为 1，不为小偏差伸缩音频，也不做周期 seek。只有下列事件触发一次定位：开启、换歌、换音轨、Host 暂停或继续、Host 音画延迟变化、Host 跳转、本机补偿变化、重连，以及隐藏期间定位过之后回到前台。目标位置是 Host 锚点外推位置加本机提前量。SSE heartbeat 和普通进度观测不触发对时或定位。

`transition_hold=true`（或旧 Host 的 `ready-paused + play_intent=true`）表示等待实际起播：Remote 只加载并静音定位起点，收到实际播放的锚点后才出声。Rust 只验证并透传这个字段，不改变 Host 的倒计时、意图或起播。

一次定位的规则。原则是宁可不修，不能修错：

- **先起播，再测量。** 等媒体时钟真正跑起来后再做主定位，起播等待不会混入 seek 补偿。暂停时的定位只复测落地位置，不参与延迟估计。
- **低电平验证。** 完全静音的元素在 Chromium 中媒体时钟约慢 40 ms，恢复声音后才跳回，所以验证期间把音量降到约 −80 dB，而不是静音。只有音量只读的平台（iOS）才用 `muted`。事件结束时恢复用户音量；验证期间外部改动的音量以改动值为准。
- **稳定窗口。** seek 落地后要有一段足够长、误差稳定的连续观测才取中位数。单纯经过时间不构成测量。
- **至多修正一次。** 误差明显时修正一次，修正后只记录误差，不再追赶。重复的 `playing`／`seeked` 不会重新获得修正预算。迟到的 seek 继承原事件的预算。
- **补偿的记忆。** 测得的 seek 延迟在本次会话内平滑，供下一次预补偿。它不写入用户的耳机补偿，没有针对某个浏览器的固定偏移。
- **有时限。** 没有有效窗口时以 `unverified` 结束：不修正、不学习，恢复声音。seek 仍未落地时保持静音，晚到后最多重新对齐一次。
- **负提前量。** 目标早于歌曲起点时保持暂停静音，到达起点时由一次性定时启动。

锚点没有独立的 seek 标识。Remote 把相邻锚点外推轨迹中达到 500 ms 的突变识别为跳转；更小且没有状态变化的跳转与观测抖动无法区分，因此不跟随。无事件说明的偏差达到同一阈值时也允许重新定位一次；没有生效时不逐秒重复。
锚点字段、音频时间与音画延迟公式见[原生桌面锚点约定](native-desktop.md#lan-ear-monitor-playback-anchors)。

诊断在 `controller.getState().diagnostics` 和面板根节点的 `data-ear-monitor-diagnostics`。精度没有在真机上验证，实际听感取决于网络抖动、浏览器调度和输出缓冲。

## 对时

Host 页和 Remote 各自标定本页 `performance.now()` 到 Rust 进程单调时钟的偏移，不能共用另一页面的时间原点。标定有效时，位置误差约为两端最小 RTT 的一半之和，加采样精度与漂移；它不包含媒体时间到设备实际出声之间的误差，也不用固定提前量代替。

### Remote

- 开启、重连或 Host epoch 变化时取一组样本，选 RTT 最小者，RTT 太大则整组不合格并退避重试。没有可用钟差时保持静音和「正在对齐」。切换开关或前后台不清除间隔和冷却。
- 没有周期采样。已有合格钟差时，静默复采样的结果只作候选，下一次事件才应用，不在歌中移动目标。
- 隐藏时只为旧钟差起播或 `transition_hold` 采样，同一事件最多一轮。新采样失败时，可以先用同一 Host 会话里几分钟以内的旧钟差起播；跨 epoch、401／403 或许可撤销不能沿用旧值。
- 隐藏时墙钟比单调时钟明显多走视为休眠，旧映射作废，取得新钟差前保持静音。墙钟不用于位置外推，也不影响前台。
- 后台定位不等稳定窗口，因为计时器会被节流；结果记为 `unverified`，不用于学习，回到前台取得合格钟差后再对齐一次。
- 隐藏且正在出声时，SSE 短断保留播放一小段时间，重复断线不续期。暂停、换歌或许可撤销照常处理。

### Host 页

`host-observation-clock.js` 只请求 `/clock`，只读观察 Host 开关：关闭立即停止，开启立即重新标定。它不刷新 Host 状态，不改变播放控制或 SSE；Rust 的许可检查仍是权威。

- 较慢的探针不能覆盖或续期更好的旧标定，旧标定也会过期。客户端的有效期比 Host 的 30 秒总预算短 2 秒，给提交留余量。
- 始终只有一个在途请求。超时只作废结果，不中止请求；长期不返回时使用 receipt 降级，不用并发重试制造负载。429 按指数退避，切换焦点、可见性或开关不清除冷却。
- 隐藏时继续使用未过期的标定。浏览器可以[把后台计时器降到每分钟一次](https://developer.chrome.com/blog/timer-throttling-in-chrome-88)，此时使用明确的 receipt 降级，不提高 30 秒预算，不承诺后台始终精确。

读取 `video.currentTime` 前后各取一次单调时间，用中点标记采样；页面在中间停顿过就重新读取，仍不行则标为 `sampling_gap`。采样时刻随整份待发观测冻结，后续的排队、桥调度和持久化不会把它刷新为发送或接收时刻。`POST /api/player/status` 可附加 `observation_timing`：

```json
{
  "version": 1, "status": "calibrated", "clock_epoch": "opaque-epoch",
  "sampled_host_mono_ms": 123456.7,
  "rtt_ms": 2, "calibration_age_ms": 500, "sample_span_ms": 0.2
}
```

`clock_epoch` 是随机进程标识，不是凭据，重启即变化。`status` 还可为 `uncalibrated`、`disabled` 和 `sampling_gap`，此时测量字段为 `null`。

Rust 只接受已认证、loopback、持有当前 claim（client／item／`playback_generation`）的 Host 观测，并按以下条件分类（`observation_timing`）：

| 分类 | 条件 | 结果 |
| --- | --- | --- |
| 精确采样 | 数字有效，epoch 匹配，RTT 和采样跨度合格，「标定年龄 + 提交等待」≤30 秒 | 按原始采样时刻投影锚点；容差内的未来值取当前时间 |
| receipt 降级 | 未标定、超出预算、采样间隙、低质量、格式／版本错误，或未来值略超容差 | 用原生适配器取得 AppState 锁后的接收时刻投影锚点，计入 `degraded_receipts` |
| 旧客户端 | 完全没有 `observation_timing` | 同样用接收时刻，计入 `legacy_receipts` |
| 不投影锚点 | `clock_epoch` 不匹配，或采样时间明显在未来（15 ms 以上） | 播放状态照常提交，诊断记 `rejected`；不能用 `uncalibrated` 或坏版本绕过 |
| 拒绝请求 | 来源、claim、item 或代次校验失败 | 403／409，不改已有状态和锚点 |

预算内的晚到样本仍按原始采样时刻外推：5 秒前采到 10 秒的媒体位置，现在应在约 15 秒；用接收时刻配对会错在约 10 秒。receipt 保留传输偏差，但保证暂停、长加载或一次坏标定之后仍有可播放的目标，不承诺采样精度。
时间元数据不参与观测的相等比较；同序号重放保留第一次接受的锚点和诊断计数。

## 接口与权限

以下接口由原生 Rust Host 提供。身份使用现有设备 cookie，不在 URL、诊断包或歌曲元数据中携带凭据。

| 方法与路径 | 使用方与行为 |
| --- | --- |
| `GET /api/ear-monitor/clock` | 已认证 Host 或 LAN Remote；返回 `host_mono_ms`、`clock_epoch`。每设备每秒最多 10 次，标签页共用预算。网络诊断开启时回复带 `report_rtt`，后续请求可用 `X-Ear-Rtt-Ms` 报告上一次往返 |
| `GET /api/ear-monitor/tracks` | 当前会话代次中已登记歌手的非 Host LAN Remote；列出缓存就绪的当前歌和等待队首。可用 `item_id` 选择其中一首，`want=<variant_id>` 提示所选音轨并触发按需转换 |
| `GET` / `HEAD /api/ear-monitor/audio/<item>/<artifact>/<variant>?v=1` | 同上；读取普通原音轨或就绪的派生音轨。必须使用 tracks 返回的 `url`，保留参数版本 |
| `GET` / `HEAD /api/ear-monitor/original/<item>/<artifact>/<variant>` | 同上；只用于需转码的音轨，始终绕过派生文件读取原音轨 |
| `POST /api/ear-monitor/settings` | **仅 Host**；`{ "enabled": true }` 或 `false`。许可关闭时仍可用，以便重新开启 |

LAN 判定接受 loopback、私有与 link-local 地址，包括 IPv6 ULA/link-local、IPv4 映射 LAN 地址和 RFC 6598 的 100.64/10。全局 IPv6 不能单靠地址证明在局域网内，因此不开放。仅有可达地址不够：tracks/audio/original 仍检查非 Host 身份、登记状态和当前会话代次。
Host 重启并继续上一场后，仍开着的 Remote 只靠事件流重连，凭本场保存的登记继续收听；开始新一场会清空登记。Host 播放器使用原有 `/media/`，Remote 不得绕过垫音路由访问它。

`player_settings.ear_monitor_enabled` 持久化，缺字段时为 `true`。关闭后快照的 `capabilities.ear_monitor` 为 `false`，后续请求返回 403 `ear_monitor_disabled`；已取得租约的响应正常结束。

音频支持单段字节 Range。tracks/audio/original 使用独立于普通 API 的全局槽位和每设备并发上限。响应完成、失败或断开后释放许可及媒体租约，清缓存不能提前删除正在读取的源文件。

### 交付状态

| `state` | `delivery` | 使用方式 |
| --- | --- | --- |
| `ready` | `original` | 普通音轨，直接播放 `url` |
| `preparing` | `original` | 需转码但尚未就绪；**不能据 `delivery` 直接播放**。按 `retry_after_ms` 重新拉 tracks |
| `ready` | `transcoded` | 派生 AAC 音轨就绪，播放返回的版本化 `url` |
| `failed` | `original_fallback` | 原文件回退，`reason` 为 `ear_transcode_unavailable` 或 `ear_transcode_failed`，显示「未转码，延迟可能不同」。此状态本身不是 HTTP 错误 |

探测不明确的编码或采样率为 `null`，不能假定所有 MP4 都是 AAC-LC。需转码时另有 `original_url`。

### 错误与缓存语义

| HTTP | 代码 | 含义与处理 |
| --- | --- | --- |
| 403 | `ear_monitor_unavailable`、`ear_monitor_disabled` | 非局域网或不符合身份、会话要求；或房间许可已关闭 |
| 429 | `ear_monitor_busy` | 对时预算或并发预算已满，稍后重试 |
| 404 | `not_current`、`not_transcoded_track` | 歌曲不在窗口、缓存未就绪或地址无效；或对普通音轨请求了 original。重新获取 tracks |
| 409 | `ear_track_preparing` | 派生文件尚未就绪 |
| 410 | `stale_artifact`、`stale_parameters` | 源工件集已替换，或参数版本不是当前版本（查询须正好是 `v=1`）。丢弃旧 URL |
| 503 | `ear_clock_unavailable` | 无法建立时钟 epoch；不提供伪造标定值，Host 播放状态仍可上报 |

版本号由 Rust 的 `PARAMETERS_VERSION` 决定；**转码参数改变必须递增**。当前版本的 audio 和 original 可长期缓存（`immutable`）；失败回退的 audio 和不带版本的 audio 为 `no-store`，否则旧 URL 的原文件会被浏览器误当作新 AAC。Remote 不应自行删掉 `?v=1`。

## 转码与原文件回退

所有 Remote 采用同一策略：FLAC、采样率高于 48 kHz、超过双声道，或 AAC 不是已确认的 LC 时需要转码；AC-3/E-AC-3 排除在外。目标固定为 AAC-LC、48 kHz、双声道、192 kbps、faststart `.m4a`，不变调。原生 ABI、格式边界与验证见 [EAR_AUDIO](../media-libav/EAR_AUDIO.md)。

- 本地视频的无损音轨装在 `.m4a` 里：Host 按已核对的音轨记录识别它，在检查文件之前就要求转码，并照样提供 `original_url`。
- 只有垫音请求才触发转换，一条工作线程串行执行，当前歌优先于队首。歌曲离开窗口、许可关闭或长时间无垫音请求会取消工作；投屏占用输出时让位。
- companion 缺失、不兼容、任一步失败、配额不足或超时会回退原文件。**iOS Host 没有这项转换**，需转码的音轨一律用原文件。
- 同一源工件/音轨的失败在本进程内不重试。失败记录达到上限后停止接纳新转换，直到进程重启（`admission_closed`），否则反复轮询会不断重启坏文件的转换。
- Remote 准备等待有上限，之后用 `original_url` 播放当前歌并提示。此后即使派生文件就绪，也不在这首歌的播放中途自动切换。

## `.ear` 存储与诊断

派生文件位于 `<cache_root>/.ear`，与 `.cast` 平级，使用独立的 256 MiB 预算，不计入歌曲缓存大小或 `cache_metrics`。键是 `(artifact_set_id, variant_id, 参数版本)`。

沿用[共享文件存储与恢复合同](../media-libav/CAST_MUX.md#storage)。按最近读取时间淘汰无读者的文件，保护当前歌和队首；没有安全空间时回退，不删除仍受保护或在读的文件。启动和清缓存的恢复只删除无锁孤儿；恢复失败保持隔离，不能扩大到用户缓存文件。Remote 无权操作 `.ear` 或提供路径。

Host 实时 `ear_monitor` 面板可含最近设备名与音轨 ID，仅供本机管理。诊断包的 `diagnostics.ear_monitor` 使用更窄的匿名投影：监听数、字节数、上表各类观测的计数和转码阶段。它**不包含令牌、摘要、设备凭据、设备名、文件路径、歌曲标题、音轨标识或 `clock_epoch`**，也不接收 Remote 传来的任意诊断文本。统计是瞬时观测，不是持久化的收听历史。
