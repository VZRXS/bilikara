# 耳机原唱垫音

耳机原唱垫音把 Host 当前歌曲的独立音轨送到同一局域网的 Remote 浏览器，适合戴耳机听原唱或原调伴奏。界面以外的代码标识、路由、字段和诊断沿用 `ear_monitor`。

使用步骤：

1. 手机进入正在使用的房间，并登记歌手身份。
2. 打开 Remote 播放抽屉，在「耳机原唱垫音」标题右侧打开开关。
3. 按需要调整「耳机延迟补偿」，选择「垫音音轨」。

Host 的「设置 → 投屏与耳机 → 允许局域网耳机原唱垫音」是整个房间的许可，默认开启；关闭后 Remote 不再显示这一组。Remote 的开关只控制本机。Host 的开关本身就表示许可状态，不另写「开启／关闭」，只在保存时显示「保存中…」。

Remote 的短状态（如「正在对齐…」「已对齐」）显示在「耳机延迟补偿」右侧，只反映定位、起播或等待 Host 是否完成，不随小偏差闪动；未转码、音轨替换、后台限制和 Host 变调的说明在控件下方，没有提示时不占位置。关闭抽屉不会重建音频元素，也不会重置已保存的补偿和音轨选择。

Rust AppState 是许可、会话代次、音轨窗口和转码状态的唯一权威。公网 Remote 不提供垫音，也不投影锚点或 `capabilities.ear_monitor`；Python 源码 Host 不实现这些接口。垫音接口不能用作公开媒体地址或任意缓存文件下载接口。

## 使用范围与浏览器限制

- 只支持 Host 本地 Web 播放（锚点 `source: "web"`）。投屏或原生输出接管后停止垫音，转码也给投屏让位。输出所有权见[投屏媒体输出](cast-media-output.md)。
- 垫音始终是原调音轨，不跟随 Host 变调，也不把 Host 的音量或 DSP 复制到手机。Host 变调时 Remote 会提示。
- 垫音音轨独立于 Host 的原唱／伴奏及分 P 选择。首次开启依次取：已保存的选择、Host 当前音轨、首条可播放音轨。同一首歌内 Host 切换音轨或分 P 时保留 Remote 的选择，并按新节目和位置对齐。换歌时清除临时默认，优先复用用户明确保存的选择。所选音轨不可用时回退到其他候选，并显示实际使用的音轨；提示保留到用户重选或下一首，与「未转码，延迟可能不同」分别显示。
- 首次开启必须由用户点击来解锁音频，播放在这次点击的调用栈内直接开始。刷新、浏览器重启或系统中断后可能要再次点击。解锁最多等 10 秒，超时后显示「点一下继续」。引擎接受开启后，即使解锁或首次对时未完成，也可以立即关闭；期间其他修改仍被挡住。作废的开启不再触发回调，并在媒体元素始终不答复 `play()` 时也会释放等待。关闭保留音轨和补偿选择。
- 支持浏览器允许的后台／锁屏收听，并通过 Media Session 提供本机播放／暂停；它们不控制 Host。系统冻结、省电和自动播放策略仍可能中断声音。后台 `play()` 被拒后，回到页面会立即重试一次，并提示保持此页可见；仍受限时点击「点一下继续」。这不是原生后台音频服务，具体手机与浏览器须实测。
- 安卓 App 的 Remote 模式另用 mediaPlayback 前台服务（通知与 Media Session）保持锁屏收听。只有用户停止（通知或媒体会话中的「停止垫音」、移除任务）才关闭垫音；标准媒体停止键与暂停一样，只暂停本机。系统拒绝启动或回收该服务时只失去后台保活，前台照常收听，Activity 回到前台时再尝试一次。
- 蓝牙和设备输出缓冲会产生额外延迟，浏览器不能可靠地测出。「耳机延迟补偿」是本机提前量：默认 200 ms，范围 -5000～5000 ms，正数使垫音提前；按设备保存，每首歌共用，不改 Host 的音画延迟。标题旁的说明建议有线耳机从约 200 ms、蓝牙耳机从约 400 ms 开始微调，不改变默认值。调整后立即定位一次。
- 原文件也须由浏览器支持。杜比 AC-3／E-AC-3 不转码，能否播放依设备而定；不能播放时显示「本歌无可用音轨」，可换同首其他音轨。

### 按事件对齐

正常播放时 `playbackRate` 始终为 1，不为小偏差伸缩音频，也不做周期 seek。只有下列事件触发一次定位：开启、换歌、换音轨、Host 暂停或继续、Host 音画延迟变化、Host 跳转、本机补偿变化、重连，以及隐藏期间定位过之后回到前台。目标位置是 Host 锚点外推位置加本机提前量。SSE heartbeat 和普通进度观测不触发对时或定位。

Host 观测可携带只读布尔字段 `transition_hold`。Rust 验证类型后透传到锚点，不改变 Host 的倒计时、淡出、意图或起播。`transition_hold=true`，以及旧 Host 的 `ready-paused + play_intent=true`，都表示等待实际起播：Remote 只加载并静音定位起点，收到实际播放的锚点后才出声。

一次定位的规则：

- **先起播，再测量。** 起播后等媒体时钟跑过最初的渲染块（至少两次不同媒体时刻的 `timeupdate`），再做一次播放中的主定位。这样主定位和修正测量同一播放状态，起播等待不会混入 seek 补偿。暂停时的定位只复测落地位置，不参与延迟估计。
- **低电平验证。** 完全静音的元素在 Chromium 中媒体时钟约慢 40 ms，恢复声音后才跳回，所以验证期间把音量降到 0.0001（约 −80 dB，不是严格无声）。只有音量只读的平台（iOS）或原音量不高于该值时才改用 `muted`。事件结束时恢复用户音量（含 0）；验证期间外部改动的音量以改动值为准。
- **稳定窗口。** seek 落地并出现至少两次不同媒体时刻的 `timeupdate` 之后才采样：最近 256 ms 内至少 8 个观测、覆盖至少 192 ms、误差范围不超过 30 ms，取中位数。单纯经过时间不构成测量。时钟比落地基线慢 20 ms 以上的窗口不用。截距超出 [−100, 2000] ms 的样本无效，误差与截距只取同一组有效样本。
- **至多修正一次。** 误差中位数绝对值大于 15 ms 才修正，修正后只记录误差，不再追赶。窗口的最小／最大值只用于判断稳定和诊断。
- **补偿的记忆。** `seekDelayEstimateMs` 是请求到落地的耗时；`seekCompensationMs` 是定位以来墙钟经过时间减去媒体位置推进的截距，正值表示媒体落后，负值表示超前。截距以系数 0.25 在本次会话内平滑，供下一次预补偿。本次窗口与此前估计相差不超过 15 ms 时用平滑值，否则视为设备延迟真的变了，用本次窗口。它不写入用户的耳机补偿，没有针对某个浏览器的固定偏移。
- **有时限。** 落地后 2.5 秒内没有有效窗口，以 `unverified` 结束：不修正、不学习，恢复声音。起播阶段 2.5 秒内没有两次有效 `timeupdate` 时，仍按会话估计定位一次，该 seek 另有 2.5 秒上限。进行中的 seek 的期限再加会话内已测得的 seek 耗时。
- **迟到的 seek。** 到期时 seek 仍未落地，事件以 `unverified` 结束，但保持静音并显示对齐中。晚到的 `seeked` 若偏离目标，按这次实测耗时预补偿，重新对齐一次（最多一次）。它继承原事件的修正预算：同一 Host 事件全程至多一次额外修正。
- **负提前量。** 目标早于歌曲起点时保持暂停静音，到达起点时由一次性定时启动，不周期 seek。

原则是宁可不修，不能修错：重复的 `playing`／`seeked` 不会重新获得修正预算，修正后的变化只记录。每次 seek 落地的时钟截距本身约有 ±10 ms 的变化，因此首个需要修正的事件可能残留约 10～20 ms。

锚点没有独立的 seek 标识。Remote 把相邻锚点外推轨迹中达到 500 ms（`limits.discontinuityThreshold = 0.500` 秒）的突变识别为跳转；更小且没有状态变化的跳转与观测抖动无法区分，因此不跟随。无事件说明的偏差达到 500 ms 时也允许重新定位一次，并记入 `largeRealignments`／`lastLargeRealignment`；没有生效时不逐秒重复，回到阈值以内或收到新的明确事件后才再次允许。锚点字段、音频时间与音画延迟公式见[原生桌面锚点约定](native-desktop.md#lan-ear-monitor-playback-anchors)。

诊断在 `controller.getState().diagnostics` 和面板根节点的 `data-ear-monitor-diagnostics`：`events`（最近 12 次）与 `lastEvent` 含起播误差、主定位／最终误差、落地耗时、截距、修正次数和钟差质量；`measurements` 含窗口的样本数、跨度、中位数和误差范围。以上精度均未在真机上验证，实际听感取决于网络抖动、浏览器调度和输出缓冲。

### Remote 对时

Remote 对的是 Host 单调时钟。开启、重连或 Host epoch 变化时，先丢弃一次唤醒交换，再以至少 100 ms 间隔取 8 个样本；至少 3 个 RTT ≤30 ms 才合格，选 RTT 最小者。不合格时按 5/10/20/40/60 秒退避重试；没有可用钟差时保持静音和「正在对齐」。每轮起点至少相隔 2 秒；切换开关或前后台不清除间隔和冷却。`pagehide`、停用或销毁会中止进行中的请求并作废本轮，不重试也不回调；`pageshow` 恢复往返缓存页面后再采样。

首次开启后和回到前台时，各有一次 5 秒后的静默复采样；回到前台还立即请求一轮。没有周期采样。已有合格钟差时，静默结果只作候选，下一次事件才应用，不在歌中移动目标。钟差年龄超过 60 秒时，在切歌保持阶段重新采样，最迟在新音源起播前检查。诊断 `clock.active/pending` 含 RTT、样本数、采样／应用时刻和触发原因，`lastClockAttempt` 含失败原因，`clockFailures` 含连续失败次数。

30 ms 的 RTT 门槛把单个样本的网络非对称偏差限制在约 ±15 ms 内，不代表整条音频链的精度。

### 页面隐藏时

- 隐藏时只为 `start_stale`（旧钟差起播）或 `transition_hold` 采样：丢弃一次唤醒交换，连续取 4 次，不用样本间计时器；合格条件不变。同一事件／音源最多一轮，没有周期或失败重试计时器。
- 新采样失败或挂起时，可以先用同一 Host 会话里 5 分钟以内的旧钟差起播，记入 `lastBackgroundClockStart`。5 分钟是限制漂移的折中（按 100 ppm 约 30 ms），不是设备实测上限。跨 epoch、401／403 或许可撤销不能沿用旧值。
- 采样时配对 `Date.now()` 与 `performance.now()`，只在隐藏时检查：墙钟比单调时钟多走超过 5 秒视为休眠，旧映射和跨越该跳变的采样轮作废，取得新钟差前保持静音。较小或负向的步进是普通校时，不触发。墙钟不用于位置外推，也不影响前台。
- 后台定位不等稳定窗口（计时器会被节流）：按会话估计定位，`seeked`／`playing` 或 `play()` 完成后恢复音量；起播延迟超过 15 ms 时可再定位一次，仍受一次修正的上限约束。结果记为 `background=true / result=unverified`，不用于学习。回到前台取得合格钟差后，触发一次 `foreground` 对齐。
- 隐藏且正在出声时，SSE 短断保留播放 30 秒（`limits.connectionGraceMs`），重复断线不续期。同节目在宽限内重连不重新起播；暂停、换歌或许可撤销照常处理。浏览器冻结计时器时，停止会晚到。
- 系统冻结或卸载页面、后台阻止起播时不能保证连续播放。

### 观测采样时刻与标定

原生 Host 页用 `host-observation-clock.js` 标定本页 `performance.now()` 到 Rust 进程单调时钟的偏移。Host 与 Remote 各自标定，不能共用另一页面的时间原点。

- 前台首次或恢复标定最多 4 个探针，请求起点至少相隔 250 ms；该间隔跨轮次、焦点、可见性和许可变化保留，给服务端每设备每秒 10 次的预算留余量。首个合格回复立即可用。
- 只接受 RTT ≤20 ms 的样本，在最近 28 秒、最多 16 个合格探针中选 RTT 最小者，相同时取最近一次。28 秒给 Host 的 30 秒总预算留 2 秒余量。较慢的探针不能覆盖或续期旧的最优值；过期后重选，跨 epoch 或失效时清空。
- 许可开启且页面可见时，即使没有媒体观测，也每 15 秒发一个保温请求；最优映射满 20 秒，或探针因 RTT 超限／超过 1 秒而丢弃时，按 5 秒最小轮次间隔提前刷新，最多 4 个样本。隐藏时每 20 秒一个探针，不补发错过的轮次。
- 429 终止当前轮次并保留已有样本，按 5、10、20、40、60 秒退避，成功回复后重置；切换焦点、可见性或开关不清除冷却。403／404 清除标定并停止保温，许可开启的后续观测可在 5 秒后重试。
- 1 秒截止只作废结果，不中止请求；下一探针等旧请求和 JSON 解析完成。始终只有一个在途请求，长期不返回时使用 receipt 降级，不用并发重试制造负载。
- 隐藏时废弃在途结果，继续使用未过期的标定；`pagehide` 后不再发起探针。回到前台、重新聚焦或 `pageshow` 会重新标定。
- helper 只请求 `/clock`，只读观察 Host 开关的 `aria-checked`：关闭立即停止，开启立即重新标定。它不刷新 Host 状态，不改变播放控制或 SSE；Rust 的许可检查仍是权威。

`observedHostPlayerStatus` 在读取 `video.currentTime` 前后各取一次单调时间，用中点标记采样。两次相差超过 5 ms 说明页面在中间停顿过，会重新读取，最多读三次；仍超过时标为 `sampling_gap`。采样时刻随整份待发观测冻结，后续的排队、桥调度和持久化不会把它刷新为发送或接收时刻。`POST /api/player/status` 可附加：

```json
{
  "observation_timing": {
    "version": 1, "status": "calibrated", "clock_epoch": "opaque-epoch",
    "sampled_host_mono_ms": 123456.7,
    "rtt_ms": 2, "calibration_age_ms": 500, "sample_span_ms": 0.2
  }
}
```

`clock_epoch` 是 `/clock` 返回的随机进程标识，不是凭据，重启即变化。标定未就绪时 `status` 为 `uncalibrated`，许可关闭时为 `disabled`；除 `calibrated` 外，测量字段都为 `null`，只有可测的 `sample_span_ms` 保留。

隐藏保温是尽力而为：浏览器可以[把后台计时器降到每分钟一次](https://developer.chrome.com/blog/timer-throttling-in-chrome-88)，页面冻结或睡眠会完全暂停。此时使用明确的 receipt 降级，不提高 30 秒预算，不承诺后台始终精确。

Rust 只接受已认证、loopback、持有当前 claim（client／item／`playback_generation`）的 Host 观测，并按以下条件分类：

| 分类 | 条件 | 结果 |
| --- | --- | --- |
| 精确采样 | 时间有限且非负，epoch 匹配，RTT ≤20 ms，采样跨度 ≤5 ms，「标定年龄 + 提交等待」≤30 秒，未来值在 `min(15, max(5, RTT/2 + sample_span/2 + 1))` ms 内 | 按原始采样时刻投影锚点；容差内的未来值取当前时间 |
| receipt 降级 | 未标定、超出预算、采样间隙、低质量、格式／版本／数字错误、缺少 epoch，或未来值超出容差但不超过 15 ms | 用原生适配器取得 AppState 锁后的接收时刻投影锚点，计入 `degraded_receipts` |
| 旧客户端 | 完全没有 `observation_timing` | 同样用接收时刻，计入 `legacy_receipts` |
| 不投影锚点 | `clock_epoch` 非空且不匹配，或采样时间超过当前 15 ms 以上 | 播放状态照常提交，诊断记 `rejected / epoch` 或 `rejected / future`；不能用 `uncalibrated` 或坏版本绕过 |
| 拒绝请求 | 来源、claim、item 或代次校验失败 | 403／409，不改已有状态和锚点 |

传输或排队超过 2 秒本身不降低精度：预算内的晚到样本仍按原始采样时刻外推。5 秒前采到 10 秒的媒体位置，现在应在约 15 秒；用接收时刻配对会错在约 10 秒。receipt 保留传输偏差，但保证暂停、长加载或一次坏标定之后仍有可播放的目标，不承诺采样精度。

时间元数据不参与观测的相等比较；同序号重放保留第一次接受的锚点和诊断计数。投屏与原生输出的锚点来源不变，公网不投影锚点。标定有效时，位置误差约为两端最小 RTT 的一半之和，加采样精度与漂移；它不包含媒体时间到设备实际出声之间的误差，也不用固定提前量代替。

## 接口与权限

以下接口由原生 Rust Host 提供，成功的 JSON 响应是 `{ "ok": true, "data": ... }`。音频路由直接返回媒体字节。身份使用现有设备 cookie，不在 URL、诊断包或歌曲元数据中携带凭据。

| 方法与路径 | 使用方与行为 |
| --- | --- |
| `GET /api/ear-monitor/clock` | 已认证 Host 或 LAN Remote；返回 `data.host_mono_ms`、`data.clock_epoch`。每设备滚动一秒最多 10 次，标签页共用预算。网络诊断开启时，给 Remote 的回复带 `report_rtt: true`，后续请求可用 `X-Ear-Rtt-Ms` 报告上一次往返毫秒数。 |
| `GET /api/ear-monitor/tracks` | 当前会话代次中已登记歌手的非 Host LAN Remote；列出缓存就绪的当前歌和等待队首。可用 `item_id=<id>` 选择其中一首，`want=<variant_id>` 提示所选音轨并触发按需调度。 |
| `GET` / `HEAD /api/ear-monitor/audio/<item>/<artifact>/<variant>?v=1` | 同上；读取普通原音轨或就绪派生音轨；准备中返回 409。必须使用 tracks 返回的 `url`，保留参数版本。 |
| `GET` / `HEAD /api/ear-monitor/original/<item>/<artifact>/<variant>` | 同上；仅需转码的音轨提供 `original_url`，始终绕过派生文件读取原音轨，不因准备中返回 409。 |
| `POST /api/ear-monitor/settings` | **仅 Host**；JSON `{ "enabled": true }` 或 `false`，提交 AppState 命令后返回普通原生快照。Remote 不得调用此接口或其他 Host-only API。 |

LAN 判定接受 loopback、私有与 link-local 地址，包括 IPv6 ULA/link-local、IPv4 映射 LAN 地址和 RFC 6598 的 100.64/10。全局 IPv6 不能单靠地址证明在局域网内，因此不开放。仅有可达地址不够：tracks/audio/original 仍检查非 Host 身份、登记状态和当前会话代次。登记状态与 `/api/remote-identity` 显示的一致：本会话代次的设备记录，或本会话保存的登记（名字须仍在本场用户中）。Host 重启并继续上一场后，仍开着的 Remote 只靠事件流重连、不再进入 `/remote`，凭保存的登记继续收听；开始新一场会清空登记，需重新登记。Host 播放器使用原有 `/media/`，Remote 不应绕过垫音路由访问它。

`player_settings.ear_monitor_enabled` 持久化且默认 `true`，旧数据缺字段时也为 `true`。关闭许可使快照的 `capabilities.ear_monitor` 为 `false`，Remote 据此隐藏入口；后续 clock/tracks/audio/original 请求返回 403 `ear_monitor_disabled`。已取得租约的响应正常结束。Host 设置接口关闭时仍可用，以便重新开启。

音频支持单段字节 Range（206）、HEAD 和不可满足的范围（416）。tracks/audio/original 使用独立的 16 个全局服务槽位；audio/original 另有每设备最多 3 个并发响应的限制。响应完成、失败或断开后释放许可及媒体租约，清缓存不能提前删除正在读取的源文件。

### Tracks 数据与交付状态

`data.items[]` 包含 `item_id`、`artifact_set_id`、`role`（`current` / `next`）、`host_selected_variant_id` 和 `tracks[]`。每条音轨包含 `id`、`label`、`page`、`mime`、可空的 `codec`、`source_codec`、`source_rate`、`delivery`、`state`、`url`；需转码时还有 `original_url`。探测不明确的编码或采样率为 `null`，不能假定所有 MP4 都是 AAC-LC。

| `state` | `delivery` | 使用方式 |
| --- | --- | --- |
| `ready` | `original` | 普通音轨，直接播放 `url`。 |
| `preparing` | `original` | 需转码但尚未就绪；`delivery` 仍保留初始化值，不能据此直接播放。按 `retry_after_ms`（2000）重新拉 tracks，audio 返回 `ear_track_preparing`。 |
| `ready` | `transcoded` | 派生 AAC 音轨就绪，`mime: "audio/mp4"`、`codec: "mp4a.40.2"`，播放返回的版本化 `url`。 |
| `failed` | `original_fallback` | 原文件回退，`reason` 为 `ear_transcode_unavailable` 或 `ear_transcode_failed`，显示「未转码，延迟可能不同」。audio 也可返回原文件；此状态本身不是 HTTP 错误。 |

### 错误与缓存语义

| HTTP | 代码 | 含义与处理 |
| --- | --- | --- |
| 403 | `ear_monitor_unavailable` | 非局域网、不符合垫音的身份或会话要求；不能绕过检查重试。无效/过期凭据还可能由公共授权层返回其现有 403 错误。 |
| 403 | `ear_monitor_disabled` | Host 关闭房间许可。 |
| 429 | `ear_monitor_busy` | 对时预算或垫音并发预算已满；稍后重试。 |
| 404 | `not_current` | 歌曲不在当前歌/队首窗口、缓存未就绪、音轨缺失或地址无效；重新获取 tracks。 |
| 404 | `not_transcoded_track` | 对不需转码的普通音轨请求 original；使用 tracks 的 `url`。 |
| 409 | `ear_track_preparing` | audio 的派生文件尚未就绪；错误附带 `retry_after_ms`。original 不返回此错误。 |
| 410 | `stale_artifact` | 源工件集已替换；丢弃旧 URL，重新获取 tracks。 |
| 410 | `stale_parameters` | audio 参数版本不支持，或查询不是单独的当前 `v=1`（包括重复、空值、其他参数）；重新获取 tracks。 |
| 503 | `ear_clock_unavailable` | 原生进程无法建立时钟 epoch；不提供伪造标定值，Host 播放状态仍可上报。 |

版本号由 Rust 的 `PARAMETERS_VERSION` 决定；转码参数改变必须递增。当前版本的 audio 和独立 original 使用 `private, max-age=31536000, immutable`；**失败回退的 audio 即使带当前版本也使用 `private, no-store`**。兼容的无参数 audio 也为 `private, no-store`，避免旧 URL 的 FLAC 缓存被误当作新 AAC；Remote 不应自行删掉 `?v=1`。original 路由不需要版本参数。

## 转码与原文件回退

所有 Remote 采用同一策略：所有 FLAC、采样率高于 48 kHz、超过双声道，或 AAC 不是已确认的 LC（Audio Object Type 2）时需要转码；AC-3/E-AC-3 排除在外。目标固定为 **AAC-LC、48 kHz、双声道、192 kbps、faststart `.m4a`**，不执行变调。原生编解码 ABI、格式边界、priming/edit-list 与可复现验证见 [EAR_AUDIO](../media-libav/EAR_AUDIO.md)，本页只定义服务和客户端合同。

只有垫音请求才触发按需转换，一条工作线程串行执行，当前歌优先于队首。歌曲离开当前/队首窗口、许可关闭或十分钟无垫音请求会取消工作；投屏占用输出时让位。超时按源时长的两倍加 30 秒计算，最多 30 分钟；时长未知时为 10 分钟。

companion 缺失、不兼容、探测/解码/编码/存储失败、配额不足或超时会回退原文件。同一源工件/音轨的失败在本进程内不重试；最多保留 1024 条失败记录，达到上限后停止接纳新转换，直到进程重启，`admission_closed` 反映该状态。成功项的淘汰不会解除这个失败保护。

Remote 准备等待最多 60 秒，然后用该音轨的 `original_url` 播放当前歌并提示「未转码，延迟可能不同」。此后即使派生文件就绪，也不在这首歌的播放中途自动切换；下一首或用户重选音轨时再拉取 tracks。后端继续转换，不记录某个设备是否选择了原文件。原文件也不能播放时提示本歌无可用音轨，保留切换同首其他音轨的机会。

## `.ear` 存储与诊断

派生文件位于 `<cache_root>/.ear`，与 `.cast` 平级。它使用独立的 **256 MiB（268435456 字节）**预算，不计入歌曲缓存大小、`cache_metrics` 或普通缓存容量统计。键是 `(artifact_set_id, variant_id, 参数版本)`；源工件替换或退役后不再列出相应派生音轨。

沿用[共享文件存储与恢复合同](../media-libav/CAST_MUX.md#storage)：随机独占目录、独占 `.part`、失败删除临时文件、成功同步并校验大小后不覆盖发布。文件读者持有租约直到响应关闭，最后一个租约释放后才可实际删除。按最近读取时间 LRU 淘汰无读者的文件，保护当前歌和队首；没有安全空间时回退，不删除仍受保护或在读的文件。启动和清缓存的恢复只删除无锁孤儿，保留活跃会话及读者；恢复失败保持隔离，不能扩大到用户缓存文件。具体存储实现由 Rust 共用，Remote 无权操作 `.ear` 或提供路径。

Host 实时 `ear_monitor` 面板可含最近设备名与音轨 ID，仅供本机管理。诊断包的 `runtime-state.json → diagnostics.ear_monitor` 使用更窄的匿名投影：

- `enabled`、`lan_connected_devices`（LAN SSE 设备数）、`lan_connections`（LAN SSE 连接数）。
- `timing.sampled/legacy_receipts/degraded_receipts/rejected`：已接受新序号 Web 观测的采样锚点、旧客户端 receipt、新客户端 receipt 降级和可疑时间拒绝计数；`last` 仅含固定 `source/reason` 及精确模式的 `age_ms/rtt_ms/calibration_age_ms/sample_span_ms` 质量数值。普通坏标定仍有 receipt 锚点；诊断不导出 `clock_epoch` 或任意客户端文本。
- `audio.listeners`（当前会话代次最近 60 秒请求过音频的设备数）、`audio.active_connections`（当前会话设备占用的音频响应许可数，含同设备尚未退完的旧代次响应），及最多 16 条匿名 `audio.recent`（`last_seen_ago_s`、`bytes`）。字节在响应完成、失败或取消时一次性提交，进行中的读取量尚未计入；旧代次完成不会记入新代次。
- `transcode.queued/running/ready/failed`、`admission_closed`、累计 `attempts/completed/cancelled`，以及最后 20 条 `recent`：固定阶段 `stage`、`elapsed_ms`、`source_codec`、`source_rate`。未知阶段归为 `unknown`，白名单外编码为 `null`。

垫音诊断不包含令牌、摘要、设备凭据、设备名、文件路径、歌曲标题或音轨标识，也不接收 Remote 传来的任意诊断文本。统计是瞬时观测，不是持久化的收听历史；不为了统计另增 SSE 状态修订。投屏的设备诊断和实际接收端资格仍由[投屏文档](cast-media-output.md)定义。
