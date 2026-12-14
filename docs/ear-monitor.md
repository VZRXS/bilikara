# 局域网 Remote 耳返

耳返把 Host 当前歌曲的独立音轨送到同一局域网的 Remote 浏览器，适合戴耳机听原调伴奏或原唱。先进入正在使用的房间、登记歌手身份，再打开 Remote 播放抽屉，在“耳返”标题右侧打开开关。Host 的“局域网耳返 → 允许局域网耳返”是整个房间的许可：桌面在侧栏“工具设备”，手机 Host 在“我的”账号组下方。Remote 的耳返开关只控制本机播放。

Host 开关直接表示许可状态，不重复显示“开启／关闭”副文本；保存中的状态和错误仍会显示，键盘与读屏使用同一许可控件。

Remote 播放抽屉中的开启／关闭按钮位于“耳返”标题右侧，保留实际 44px 触控目标及异步操作保护。开启后，短对齐状态显示在“耳机延迟补偿”小标题右侧，音轨使用原生药丸下拉菜单。较长的回退说明、后台限制和操作错误仍在各自的反馈区域显示；没有提示时不保留空行。关闭详情不会重建音频元素，也不会重置已保存的补偿和音轨选择。

Rust AppState 是许可、会话代次、音轨窗口和转码状态的唯一权威。公网 Remote 不提供耳返，也不投影锚点或 `capabilities.ear_monitor`；Python 源码 Host 不实现这些接口。耳返不能用作公开媒体地址或任意缓存文件下载接口。

## 使用范围与浏览器限制

- 只支持 Host 本地 Web 播放（锚点 `source: "web"`）。投屏或 native output 接管后停止耳返；转码工作也给投屏让位。输出所有权见[纯 K 媒体输出](purek-media-output.md)。
- 耳返不跟随 Host 变调，始终是原调音轨；不把 Host 的音量、DSP 或变调图复制到手机。
- 耳返音轨独立于 Host 的原唱/伴奏及分 P 选择。首次开启按已保存的耳返选择、Host 当前音轨、首条可播放音轨的顺序取默认；同一首歌内即使 Host 切换音轨或分 P 导致播放代次变化，也保留 Remote 当前选择，并照常按新节目/位置对齐。真正换歌时保持原行为：清除上一首的临时默认，优先复用用户明确保存的选择，否则重新取新歌的 Host 默认/首条可播放音轨。所选音轨不可用时沿用现有候选回退，并显示实际切换到的音轨；提示保留到用户重选或下一首，和“未转码，延迟可能不同”分别显示。
- 首次开启必须由用户点击解锁音频。刷新、浏览器重启、系统中断后可能要再次点击；复用同一音频元素不能消除浏览器的自动播放限制。
- 支持浏览器允许的后台/锁屏收听，并尝试通过 Media Session 提供本机播放/暂停控件；它们不控制 Host。系统冻结、浏览器省电和自动播放策略仍可能中断声音，尤其是 Firefox 把后台新起播延后到前台的情况。检测到后台 `play()` 被拒后，回到页面立即重试一次，并以中英日提示建议保持页面可见；若仍受限，点击“点一下继续”。这不是原生后台音频服务，具体手机与浏览器仍须实测。
- 安卓 App 的 Remote 模式另用 mediaPlayback 前台服务（通知与 Media Session）保持锁屏收听。只有用户停止（通知或媒体会话中的“停止耳返”操作、移除任务）才关闭耳返，标准媒体停止键与暂停一样只暂停本机耳返；系统拒绝启动或回收该服务时只失去后台保活，前台照常收听，Activity 回到前台时再尝试一次。
- 蓝牙和设备输出缓冲会产生额外延迟，浏览器不能可靠地测出蓝牙延迟。以本机提前量的手动调整为主（默认 200 ms，范围 -5000..5000 ms）；按设备持久化，每首歌共用，不改 Host 的 AV 延迟。调整后立即进行一次定位，后续播放不会自行追赶这个值。
- “耳机延迟补偿”标题旁的信息按钮可点击或用键盘打开，提供中英日三语的手动调节起点：有线耳机约 200 ms，无线（蓝牙）耳机约 400 ms。它仅提供建议，不改变补偿默认值或设备偏好的存储。
- 原文件也须由浏览器支持。杜比 AC-3/E-AC-3 暂不转码，能否播放依设备而定；无法播放时显示本歌无可用音轨，可换同首其他音轨。

### Remote 的事件触发同步（D3）

Host 观测可携带只读 `transition_hold` 布尔字段，Rust 验证类型后透传到播放锚点；该字段不改变 Host 原有倒计时、淡出、意图或起播行为。`transition_hold=true`，以及旧 Host 的 `ready-paused + play_intent=true`，均表示等待实际起播：Remote 仅加载并定位起点，保持静音和暂停，不再以 tentative 意图提前外推播放。收到实际播放锚点后才启动耳返。

这是按用户实测反馈调整的播放策略。开启、换歌/音轨、Host 暂停或继续及 AV 延迟变化时，以 Host 锚点外推位置加本机提前量做事件定位。等待 Host 起播时只做静音预定位；Host 实际播放后先以低电平验证输出起播，等媒体时钟跑过最初的渲染块（至少两次不同媒体时刻的 `timeupdate`），再进行一次播放中的主定位。主定位和唯一的额外修正因此测量同一播放状态，不把起播等待与播放中 seek 的补偿叠加。暂停定位只复测落地位置，不污染播放中的延迟估计。

`seeked`/`playing` 当下的 `currentTime` 不能直接当作稳定位置，完全静音时的读数也不能。W1 的 Chromium + AudioContext 实测：元素完全静音（`muted` 或音量 0）时媒体时钟比可闻时慢约 40.6 ms，恢复输出后 15–25 ms 内前移回来；起播后最初的渲染块还会让时钟偏前 10–30 ms。因此播放中的事件验证在平台允许时把音量降到 0.0001（线性幅度约 −80 dB 的低电平验证输出，不是严格无声，尚无真机声学验证），只有音量只读的平台（iOS）才退回 `muted`。元素原音量为 0 或不高于该值时不会被抬高，改用真正静音回退。事件结束（含停止、关闭）时恢复用户原音量（含 0）；验证期间外部改动的音量以改动值为准，结束时生效，且不会被旧缓存覆盖。测量只在 seek 已结束（不在 seeking、已出现 `playing`、未暂停）且落地后出现至少两次不同媒体时刻的 `timeupdate` 之后开始，只用这之后的采样：最近 256 ms 内至少 8 个观测、覆盖至少 192 ms、误差范围不超过 30 ms，才采用窗口中位数。单纯经过时间不能构成测量。若窗口显示时钟比落地基线慢 20 ms 以上，一律不用于修正（W1 Chromium 静音时 −40 ms、W1 WebKit −100 ms 持续 1.5 s 以上后又前移 +80 ms）；请求至落地的物理 seek 延迟已在截距中补偿。截距超出 [−100, 2000] ms 的样本无效，误差与截距只取同一组有效样本；有效样本不足不构成窗口。落地后 2.5 s 内没有有效窗口时以 `unverified` 结束：不修正、不学习，恢复输出。启动阶段若 2.5 s 内没有两次有效 `timeupdate`，仍按会话估计做一次主定位（不算修正，不学习），该 seek 另有 2.5 s 上限，事件总会结束。进行中的 seek 的期限另加会话内已测得的物理 seek 延迟。若到期时原生 seek 仍未落地（例如超过 2.5 s 的慢 seek），事件以 `unverified` 结束但保持静音、状态显示为对齐中；晚到的 `seeked` 记录物理 seek 延迟，若落点偏离目标，则按这次实测的物理延迟（而不是会话中较早的截距）预补偿、并以该延迟加上限作为期限，重新进行一次对齐事件（最多一次）；该事件继承原事件的修正预算，原事件若已用掉唯一修正（例如迟到的正是修正 seek），重试只测不修，同一 Host 事件全程至多一次额外修正。否则直接恢复用户音量。负提前量使耳返位置早于歌曲起点时，位置 0 并不代表可以播放：此时保持暂停静音，到达起点时由一次性定时启动事件起播，不做周期 seek。宁可不修，不能修错。采样只存在于当前事件，定时探测有上限，正常播放不继续采样纠偏。

事件至多额外修正一次，且只有有效运行窗口的误差中位数绝对值严格大于 15 ms 才触发；窗口的最小/最大值只用于稳定性判定和诊断，不再触发修正（暂停落地仍按单点判断）。修正后之后同样等稳定窗口，只记录误差，不再追赶。区分 `seekDelayEstimateMs`（请求至落地的耗时）和 `seekCompensationMs`（有效窗口中“定位以来墙钟经过时间”减去“媒体位置推进”的截距，可为负值）：截距为正表示媒体落后，需要向前多定位；为负表示媒体超前，向后定位。截距以系数 0.25 在设备会话内平滑记忆，供下一次事件预补偿。唯一修正在本次窗口与此前的会话估计（未计入本窗口）相差不超过 15 ms 时用平滑后的会话估计（每次 seek 的读数中心约有 ±6 ms 随机偏移，单个窗口噪声更大），相差更大视为设备延迟真实变化，用本次窗口。不写入用户的固定耳机提前量，没有 Chromium 专用分支或固定偏移。重复 `playing`/`seeked` 不会重新获得修正预算。

已知限制：在 WSL headless Chromium、AudioContext 路由和人工注入 seek 延迟的条件下，逐次 seek 落地后的媒体时钟截距会变化约 ±10 ms，且主定位与修正 seek 的差值（d2 − d1）随场景改变方向：W1 D3 的 200 ms 首事件 n=9 均值约 +9 ms，探针首事件 n=13 约 −5 ms。因此不学习统一的修正偏移，首个需要修正的事件可能残留约 ±10–20 ms。真机未验证，留待用户实机验收。

正常播放的 `playbackRate` 始终为 1，不为 20–80 ms 等小偏差伸缩音频，也不做周期 seek。“正在对齐”只用于事件定位、起播和等待 Host 观测等尚未完成的状态，不随小偏差闪动。每次事件的起播误差、主定位/最终误差、落地耗时、时钟截距与前移量、修正次数及钟差质量可从 `controller.getState().diagnostics.events`（最近12次）及 `lastEvent` 读取；`measurements` 记录窗口的样本数、跨度、经过时间、timeupdate 数、中位数及误差范围，便于核对验收时机。面板根节点的 `data-ear-monitor-diagnostics` 同步提供相同诊断，不改变面板布局。一次额外修正后若解码或媒体时钟行为又发生变化，只记录最终误差，不因此获得无限重试预算。

Remote 对时使用 Host 单调时钟。前台开启、重连或 Host epoch 变化时，先丢弃一次唤醒交换，再以至少 100 ms 的间隔取 8 个样本；至少 3 个 RTT ≤30 ms 的有效样本才合格，选其中 RTT 最小者。首轮不合格时保持静音和“正在对齐”，按 5/10/20/40/60 秒退避重试；前后台和开关切换保留请求间隔与冷却预算。每轮起点至少相隔 2 秒。页面离开（`pagehide`）、停用或销毁时，Remote 中止进行中的对时请求（`AbortController`），作废本轮且不再重试、追加或回调；被中止或失败的请求都在本轮内捕获，连续失败按退避重试并在诊断中记录 `clockFailures`。`pageshow` 恢复往返缓存页面后再采样。Host 观测时钟在 `pagehide` 后不再发起新探测（进行中的请求不中止，仍由原有错误处理吸收），`pageshow` 恢复。

首次开启后和恢复前台时，各允许一次 5 秒后的静默复采样；恢复前台还会立即请求一轮。隐藏会使未完成的前台轮次失效，不恢复周期采样。已有合格钟差时，静默结果只存为候选，下一次播放/手动事件才应用，不能在歌中改变目标或触发 seek。换歌以最近**成功合格采样**的时刻计算年龄：过 60 秒时，尽量在切歌保持阶段采样，最迟在实际启动新音源的路径重新检查；前台等待采样，后台使用下述连续采样与旧钟差兜底。快速切歌复用近期结果，不能只依赖旧的 program-key 变化回调来保证重采样。诊断 `clock.active/pending` 提供 RTT、合格样本数、采样/应用时刻、应用时年龄、触发原因；`lastClockAttempt` 还记录失败原因与被 RTT 门槛拒绝的情况。

隐藏时只为 `start_stale` 或 `transition_hold` 事件取样：丢弃一次唤醒交换，连续 `await fetch` 4 次，不等待样本间计时器；仍须至少 3 个 RTT ≤30 ms 的样本。同一播放事件/音源最多发起一轮，不因维护检查重复；每轮仍受 2 秒最小间隔及失败冷却预算限制，后台不设周期或失败重试计时器。没有合格钟差时不伪造偏移；已有同一 Host 会话的合格钟差时，可在新采样失败或一直挂起时先用旧值启动，记录 `lastBackgroundClockStart.reason=stale_clock` 与年龄。跨 epoch、401/403 或许可撤销不能沿用旧值。及时返回的新钟差可并入同一次实际起播，起播后才到的结果只存为候选；不在后台播放中追加纠偏。

旧钟差兜底只允许采样后 **5 分钟以内**（含边界），复用不刷新采样年龄。取 5 分钟是限制长期漂移的保守折中：以 100 ppm 为示例，5 分钟约 30 ms、10 分钟约 60 ms；这不是实测设备上限，也不保证后台 D3 精度。采样时在内部配对 `Date.now()` 与 `performance.now()`，**仅页面隐藏时**在候选应用、采样轮结束及事件定位/起播前检查：墙钟比单调时钟多经过 **超过 5 秒**才视为疑似休眠，旧映射不可用，即使单调时钟显示它不足 60 秒。5 秒是保守的后台复用门槛，避开 WSL 实测约 1.2–3 秒的普通系统校时；小于或等于 5 秒的正向步进以及所有负向步进均不触发，不保证检出短休眠。墙钟只作后台安全判断，不用于音频位置外推。跨越此类跳变的后台采样轮也作废。前台候选应用、采样合格判定、事件定位及起播不受墙钟步进影响，沿用原有单调时钟、60 秒新鲜度与有效窗口规则，避免因校时延迟暂停后的恢复。后台年龄超限或发现上述正向差值时走 A1 取得新钟差，否则保持静音等前台；已有冷却预算不清除，不新增周期检测或 seek，也不因正常播放中的采样年龄增长而自动停播。

后台定位不等待会被节流的稳定窗口计时器：先按会话估计定位，收到原生 `seeked`/`playing` 或 `play()` 完成后恢复用户音量。实际起播延迟超过 15 ms 时可在该事件内额外定位一次，继承已有修正预算，全链仍至多一次额外修正。该路径记为 `background=true / result=unverified`，不把静音或尚未稳定的媒体时钟用于学习；回到前台取得合格新钟差后，只触发一次 `foreground` 对齐事件，沿用前述有效窗口、15 ms 门槛与唯一修正规则，此后的静默结果仍仅作候选。后台精度取决于旧钟差与会话估计，不保证 D3 的前台精度；前台验收与断言不变。

仅页面隐藏且正在正常出声时，SSE 短断保留当前播放，逻辑宽限为 `limits.connectionGraceMs=30000`。重复断线通知不能续期；同节目在宽限内重连不重新起播，收到真正的换歌/暂停等快照仍照常处理。超过宽限、收到暂停或许可撤销即停止；若浏览器连截止计时器也冻结，停止要等下一次 JavaScript 调度，断线中 Host 的暂停也可能晚到。Media Session 的暂停仅暂停本机耳返，播放调用本机恢复；关闭耳返或销毁时清除处理函数和元数据。系统直接冻结/卸载页面、后台阻止起播、负提前量所需的一次性延迟启动等仍受浏览器调度限制，不能承诺所有锁屏场景连续播放。

这些轮次由生命周期或播放事件触发，不是周期对时；SSE heartbeat 不触发采样或纠偏。已有本地状态检查仍处理许可、失联、准备超时和明显跳变。普通进度观测的新锚点时间/序号不是对齐事件。30 ms RTT 门槛将单个合格 Remote 样本的网络非对称偏差界定在约 ±15 ms 内，不能把它视为整条音频输出链的精度保证；Host 标定、媒体时钟与实际耳机输出仍须独立验证。

明显失步的兜底常量为 `limits.discontinuityThreshold = 0.500` 秒：偏差达到 500 ms 才允许一个重新定位事件（同样至多一次落地复测修正），并在 `controller.getState().diagnostics` 的 `largeRealignments`/`lastLargeRealignment` 记录次数、原因、偏差毫秒和本机单调时刻。一次定位若没有生效，不逐秒重复；回到阈值以内或收到新的明确播放/手动事件后才重新允许恢复。

当前锚点没有独立的 seek 事件标识，Remote 通过相邻 Host 锚点外推轨迹中达到 500 ms 的突变立即识别跳转；小于 500 ms 且没有暂停/继续等状态变化的跳转无法与观测抖动无歧义区分，因此不跟随、不靠小阈值追赶。用户调整本机提前量没有这个限制，再小的调整也立即生效。可选后续：如果需要精确跟随亚 500 ms 的 Host 跳转，应由 Host 在锚点中增加独立的 seek 事件标识，再由 Remote 消费该事件；本轮不扩展后端协议。锚点字段、音频时间与 AV 延迟公式见[原生桌面锚点约定](native-desktop.md#lan-ear-monitor-playback-anchors)。网络抖动、浏览器调度和不同设备的输出缓冲仍会影响实际听感，实际耳机听感须由真机复测。

### 观测采样时刻与标定

原生 Host 页用独立的 `host-observation-clock.js` 标定本页 `performance.now()` 到 Rust 进程单调时钟的偏移；Host 与 Remote 各自标定，不能共用另一页面的时间原点。前台首次或恢复标定最多 4 个探针，相邻请求起点至少间隔 250 ms；该间隔跨轮次、focus/可见性和许可变化保留，单个 helper 每滚动一秒最多约 4 次，给服务端每设备 10/s 的共享预算留余量。首个合格回复立即可用，其余探针继续择优；只接受 RTT ≤20 ms 的样本。页面只在最近 **28 秒**、最多 16 个合格探针中选 RTT 最小者，给 Host 的 30 秒“标定年龄 + 交付等待”总预算留 **2 秒**余量；这不是对更长网络阻塞的保证。RTT 相同时优先最近一次真实测量，较慢探针不能覆盖或续期旧最优；旧最优过期后重选，跨 epoch 或生命周期失效时清空窗口。

许可开启且 Host 页面可见时，即使暂停、长加载而没有媒体观测，年轻映射也每 15 秒发一个保温请求（约每分钟 4 次）；最优映射年龄达到 **20 秒**，或探针因 RTT 超限/超过 1 秒截止而丢弃时，提前按 5 秒最小轮次间隔刷新，前台最多取 4 个间隔 250 ms 的样本。不会为刷新假装续期旧最优。隐藏时保持每 20 秒单次探针（名义每分钟 3 次），即使冷启动也不发多探针轮次。不补发错过的轮次，所有探针共用同一间隔与在途许可。未取得有效标定时，媒体观测可按 5 秒退避重试。429 终止当前轮次，保留已取得的合格样本，按至少 5 秒、10 秒、20 秒递增退避，封顶 60 秒；成功回复重置退避。冷却期不因 focus、可见性或开关切换而消失；多页面共用设备预算时仍以服务端为准。403/404 清除标定并停止保温。

探针的 1 秒截止只将结果作废；回复/JSON 解析到达后丢弃，不主动 abort。在途探针跨 focus、可见性、许可变化或销毁时同样只失效，不取消网络；下一探针必须等旧请求及 JSON 解析完成。若网络或原生桥长期不返回，helper 保持单个在途请求并使用 receipt 降级，不通过并发重试制造负载。helper 只请求 `/clock`，不派发共享可见性/登录事件、不刷新 Host 状态，不改变播放控制或 SSE；它使用现有 Host HTTP/iOS 原生桥。

`observedHostPlayerStatus` 在读取 `video.currentTime` 前后采单调时间，用中点标记采样，随整份待发观测冻结。请求缓存、fetch/原生桥调度、原生排队和持久化不会把这个时间刷新为发送或接收时刻。`POST /api/player/status` 可附加：

```json
{
  "observation_timing": {
    "version": 1, "status": "calibrated", "clock_epoch": "opaque-epoch",
    "sampled_host_mono_ms": 123456.7,
    "rtt_ms": 2, "calibration_age_ms": 500, "sample_span_ms": 0.2
  }
}
```

`clock_epoch` 是 `/clock` 返回的独立随机进程标识，不是凭据、Host token 或摘要；重启即变化。标定未就绪时 `status: "uncalibrated"`，Q5 关闭时为 `disabled`，采样跨度异常时为 `sampling_gap`；未就绪字段为 `null`。隐藏/后台时废弃在途结果并改用低频保温，仍只沿用尚未过期的标定；恢复前台、窗口重新聚焦或 `pageshow` 会重新标定。helper 只读观察现有 Host 开关的 `aria-checked` 快照：关闭立即停止新探针并废弃在途结果，开启可在没有新媒体事件时重启，不新增 app.js 回调；Rust `/clock` 的许可检查仍是权威。403/404 停止保温，后续许可开启的观测可在 5 秒退避后重试，避免快速关/开被永久卡住。

隐藏保温是尽力而为：实际唤醒频率由浏览器决定，[Chrome 在特定后台条件下只每分钟检查定时器](https://developer.chrome.com/blog/timer-throttling-in-chrome-88)，页面冻结或系统睡眠还可能完全暂停执行。双屏或最小化时，只要调度允许，就继续取得新标定，避免主动停探针造成的降级；若迟到探针 RTT 超限，或已超过页面 28 秒有效期，仍用明确的 receipt 降级并等待下一次合格探针。没有跨平台隐藏/睡眠时钟漂移的实测上限，因此不提高 Host 的 30 秒总预算，不绕过浏览器节流，也不承诺后台始终精确。此处是 Host 页可见性策略；Remote 后台收听的事件采样与限制见上文。

Rust 只接受已认证、loopback、持有当前 claim client/item/playback_generation 的 Host 观测。精确采样时间必须有限且非负、epoch 匹配、RTT ≤20 ms、采样跨度 ≤5 ms，“采样时标定年龄 + 提交等待时间”不超过 30000 ms。精确模式的未来容差为 `min(15, max(5, RTT/2 + sample_span/2 + 1))` ms；容差内的轻微未来值仍夹到当前单调时间。5 ms 下限是给低 RTT 未覆盖的计时量化与短期速差留出的小额工程预算，不是新的精度承诺；它远低于不变的 15 ms 硬拒绝界，也不放宽 RTT、采样跨度、30 秒总预算或跨 epoch 检查。此改动只影响采样分类，不触发 Remote 的周期纠偏；D3 的事件定位、rate=1 与带符号中位数 ±15 ms 验收保持不变。

传输/排队超过 2 秒本身不会降低采样精度：只要当前 epoch、RTT、采样跨度及上述总标定预算仍有效，晚到样本继续使用其原始采样时刻，保留完整年龄供 Remote 外推，不改标为 receipt。比如媒体在 5 秒前采到 10 秒，当前应外推到约 15 秒；用接收时刻配对会错误停在约 10 秒。沿用上一锚点还可能漏掉本次暂停、seek 或换歌，所以优先使用这次合法新序号观测。有效窗口仍由原有 30 秒总漂移预算封顶，来源/claim/代次、重放、跨 epoch 与未来硬上限均不放宽；控制 Host 页的主体本来就能上报媒体位置，此改动不增加写入身份。超过总预算的标定仍不声称精确，继续按下述 receipt 降级。

合法 Host 观测的标定未就绪、超过总标定预算、采样间隙、低质量、格式/版本/数字错误（包括整个元数据为 `null`）、缺少可用 epoch，均退回 **adapter-entry receipt**，即原生适配器取得 AppState 锁后、校验与持久化前采集的接收时刻。超出精确模式未来容差、但不超过 15 ms 硬上限的小偏差也退回 receipt。它仍投影完整锚点，诊断标为 `source: "receipt"` 并按原因增加 `degraded_receipts`；不承诺采样精度，也不把坏客户端时间硬夹成精确时间。因此暂停/加载超过 40 秒后的第一次恢复观测、播放中卡顿或一次坏标定，都不必再等约 5 秒心跳才能有可播放目标；即使保温失败，也保持原有接收锚点行为。

以下仍不投影锚点：元数据明确携带非空且不匹配的 `clock_epoch`，或可解析的采样时间超过当前单调时间 **15 ms 硬上限**；这些检查优先于普通降级，不能用 `uncalibrated` 或坏版本包装来掩盖可疑输入。请求的播放状态可正常提交，但诊断记 `rejected / epoch` 或 `rejected / future`。来源、loopback、claim、item 或代次校验失败则维持既有 403/409，拒绝整个请求且不改已有状态/锚点。

旧客户端**缺少整个** `observation_timing` 时，receipt 诊断仍为 `legacy_missing` 并单独增加 `legacy_receipts`；有字段但不可用的现代客户端计入 `degraded_receipts`。时间元数据不参与既有 observation 相等比较，同序号重放保留第一次接受的锚点和诊断计数；换歌/代次/claim 的既有拒绝规则不变。cast/native_output 的锚点来源和 Remote 可用范围不变，公网不投影锚点。

当标定质量有效、期间时钟速率稳定时，位置误差预算约为“Host 标定最小 RTT/2 + Remote 标定最小 RTT/2 + 采样精度与漂移”。状态传输晚到的时间可正确成为观测年龄；它仍会延后暂停/seek 等消息到达，不能消除 DOM 媒体时间与设备实际出声之间的误差。receipt 降级保留原有传输/排队偏差，以收听连续性优先；保持 V 阶段真机验证，不以固定提前量代替修正。

## 接口与权限

以下均由原生 Rust Host 提供，成功的 JSON 响应是 `{ "ok": true, "data": ... }`。音频路由直接返回媒体字节。身份使用现有设备 cookie，不在 URL、诊断包或歌曲元数据中携带凭据。

| 方法与路径 | 使用方与行为 |
| --- | --- |
| `GET /api/ear-monitor/clock` | 已认证 Host 或 LAN Remote；返回 `data.host_mono_ms`、`data.clock_epoch`。每设备滚动一秒最多 10 次，标签页共用预算。 |
| `GET /api/ear-monitor/tracks` | 当前会话代次中已登记歌手的非 Host LAN Remote；列出缓存就绪的当前歌和等待队首。可用 `item_id=<id>` 选择其中一首，`want=<variant_id>` 提示所选音轨并触发按需调度。 |
| `GET` / `HEAD /api/ear-monitor/audio/<item>/<artifact>/<variant>?v=1` | 同上；读取普通原音轨或就绪派生音轨；准备中返回 409。必须使用 tracks 返回的 `url`，保留参数版本。 |
| `GET` / `HEAD /api/ear-monitor/original/<item>/<artifact>/<variant>` | 同上；仅需转码的音轨提供 `original_url`，始终绕过派生文件读取原音轨，不因准备中返回 409。 |
| `POST /api/ear-monitor/settings` | **仅 Host**；JSON `{ "enabled": true }` 或 `false`，提交 AppState 命令后返回普通原生快照。Remote 不得调用此接口或其他 Host-only API。 |

LAN 判定接受 loopback、私有与 link-local 地址，包括 IPv6 ULA/link-local、IPv4 映射 LAN 地址和 RFC 6598 的 100.64/10。全局 IPv6 不能单靠地址证明在局域网内，因此不开放。仅有可达地址不够：tracks/audio/original 仍检查非 Host 身份、登记状态和当前会话代次。登记状态与 `/api/remote-identity` 显示的一致：本会话代次的设备记录，或本会话保存的登记（名字须仍在本场用户中）。Host 重启后“继续上一场”时内存中的设备记录已不存在，仍开着的 Remote 只靠事件流重连、不再进入 `/remote`，凭保存的登记继续收听；“开启新一场”会清空保存的登记，需重新登记。Host 播放器使用原有 `/media/`，Remote 不应绕过耳返路由访问它。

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
| 503 | `ear_clock_unavailable` | 原生进程无法建立时钟 epoch；不提供伪造标定值，Host 播放状态仍可上报。 |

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
- `timing.sampled/legacy_receipts/degraded_receipts/rejected`：已接受新序号 Web 观测的采样锚点、旧客户端 receipt、新客户端 receipt 降级和可疑时间拒绝计数；`last` 仅含固定 `source/reason` 及精确模式的 `age_ms/rtt_ms/calibration_age_ms/sample_span_ms` 质量数值。普通坏标定仍有 receipt 锚点；诊断不导出 `clock_epoch` 或任意客户端文本。
- `audio.listeners`（当前会话代次最近 60 秒请求过音频的设备数）、`audio.active_connections`（当前会话设备占用的音频响应许可数，含同设备尚未退完的旧代次响应），及最多 16 条匿名 `audio.recent`（`last_seen_ago_s`、`bytes`）。字节在响应完成、失败或取消时一次性提交，进行中的读取量尚未计入；旧代次完成不会记入新代次。
- `transcode.queued/running/ready/failed`、`admission_closed`、累计 `attempts/completed/cancelled`，以及最后 20 条 `recent`：固定阶段 `stage`、`elapsed_ms`、`source_codec`、`source_rate`。未知阶段归为 `unknown`，白名单外编码为 `null`。

耳返诊断不包含令牌、摘要、设备凭据、设备名、文件路径、歌曲标题或音轨标识，也不接收 Remote 传来的任意诊断文本。统计是瞬时观测，不是持久化的收听历史；不为了统计另增 SSE 状态修订。投屏的设备诊断和实际接收端资格仍由[投屏文档](purek-media-output.md)定义。

Remote starts audio directly in the activating gesture. Once the engine accepts
On, the switch can stop it even while the unlock or initial sampling is pending.
Other edits remain guarded. A ten-second audio unlock deadline offers Resume.
Retiring an activation invalidates its callbacks and releases the wait even if
the media element never resolves play(). Off preserves track and delay choices.
