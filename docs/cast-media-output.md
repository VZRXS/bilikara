# 投屏媒体输出

原生 Host 把歌曲投到局域网里的电视、盒子或 KTV 房台（DLNA 和纯 K）。本文是投屏的开发合同：状态、接口、交付方式、音画处理、测试、诊断和安全边界。

使用步骤见[投屏到电视](casting.md)。相关文档：[Android Host](android-host-beta.md)、[Android libav](android-libav.md)、[iOS Host](ios-host.md)、
[桌面 Host 与存储](native-desktop.md)、[耳机原唱垫音](ear-monitor.md)、[媒体执行](media-backend.md)、[CI](ci.md)。

协议声明、模拟接收端、软件检查和安装包构建都不能证明某台电视能播放。授权、协议探测、实际发送和实机结果是不同的事。

## 术语

| 本文用语 | 界面名称 | 取值 | 含义 |
| --- | --- | --- | --- |
| 文件 | 传输方式：整首 | `mode: file` | 有长度、可寻址的 MPEG-TS |
| 直播 | 传输方式：实时 | `mode: live` | 边生成边发送、无长度的 MPEG-TS |
| 纯媒体 | 电视画面：仅视频 | `picture: pure` | 歌曲的 H.264 画面原样发送 |
| 合成过场 | 电视画面：视频和合成过场 | `picture: transitions` | 歌曲原样发送，切歌、暂停和等待时用合成画面 |
| 合成 | 电视画面：完整合成 | `picture: composited` | 整场都是合成的连续流，歌曲上可叠加提示 |

传输方式和电视画面都另有“自动”（`auto`），也是默认值。

管线分三级，见 `media_output.pipeline_level`：

- **L0**：画面和声音只重新封装（`media-libav/cast_mux.c`，会话侧为 `experimental_libav/cast_mux`）。
- **L1**：画面原样发送，声音经过变调、延迟、换轨和音量处理后重新编码。
- **L2**：由 Host 合成的连续流，声音同 L1。

| 状态 | `pipeline_level` |
| --- | --- |
| 拥有播放的合成连续流，含暂停定格和卡片 | `"L2"` |
| 已启动并拥有播放的直播 L1 或其暂停状态；可由 L1 重新生成的文件输出 | `"L1"` |
| 片源或 companion 不能走 L1 的直播或文件输出 | `"L0"` |
| 本地播放、仅连接、输出已关闭、失败后回到本地、断开后 | `null` |

只有实际启动成功才标记 L1。准备新管线时的过渡快照可能暂报 `L0`，不能据此开放 L1 控件。

## 投屏会话与状态投影

接收端投屏只有一个状态权威：Rust `AppState` 原生会话中的投屏会话（`rust-runtime/src/native_host/cast_session/`，状态位于 `native_session.cast`）。
它负责发现、连接、纯 K 登记与健康维护、起播和播放控制、HTTP 发布、诊断和兼容性测试。
下表的快照字段都是从这份状态计算出的只读投影。不得另存第二份，也不得由前端、Python 或平台层自行推算。

| 快照字段 | 来源与语义 |
| --- | --- |
| `media_output` | 目标（`local`／`purek`／`native`）、状态、待播放意图、发送端估计进度、`pipeline_level`、`volume_control`、延迟调节方式、错误与失败阶段。检测本机占用播放时由该管线投影。公网 Remote 收到同一份脱敏投影 |
| `player_control_command` | 投屏接管播放时由会话发布到共用 FIFO 的命令；本地播放器不认领、不发布观测、不 ACK |
| `purek` | Host 专用：连接状态与下表的 `output`，附带父级会话的 `revision`、`state_epoch` |
| `ktv_assistance`、`ktv_room` | Remote 协助，见“扫码与 Remote 协助” |
| `cast` | Host 专用：`phase`、`busy`、设备行与选项、本机能力 `machine`、`pipeline_running`／`pipeline_result`、`self_test`、`handoff_binding`；有活动会话或已保存偏好时才出现 |
| `diagnostics.purek` | 由投屏会话生成的兼容摘要；完整轨迹在 `diagnostics.cast` 与 `diagnostics.cast_self_test` |

`purek.output`（`schema_version` 为 1）：

| 字段 | 语义 |
| --- | --- |
| `target_room_id` | 每次连接生成的随机标识；不是房间名称、设备 UDN 或凭据 |
| `generation` | 房间操作代次；重试、断开和失联使旧结果失效 |
| `status` | `stopped`、`authorized`、`waiting`、`probing`、`unverified`、`unsupported`、`starting`、`streaming`、`pausing`、`paused`、`stopping` 或 `error` |
| `capabilities.has_*`、`sink_formats` | 已校验描述中的服务，以及 GetProtocolInfo 声明的 MIME／profile；不输出原始厂商参数 |
| `capabilities.protocol_info_state`、`protocol_info_error` | `not_checked`、`reported`、`empty` 或 `unavailable`；查询失败保留固定错误码，不改写为空声明 |
| `capabilities.supports_play`、`supports_pause`、`supports_seek` | 始终为 `false`，协议声明或模拟接收端不能把它们改为真 |
| `capabilities` 的其余 `supports_*` | 直播、中途改参数、延迟、换轨和变调。只在直播 L1 正在运行时为 `true` |
| `pipeline_level` | 见“术语” |
| `offset_mode` | `splice`（默认）或 `gradual`，仅 L1 生效 |
| `last_error` | 可本地化的固定错误码，无远端错误正文 |
| `measured_adjust_latency_ms` | `null`，没有实机测量 |

`media_output.qualified` 始终为 `false`。`position_source=sender_estimate` 表示发送端估计，不是接收端实际出声位置。

错误词汇：会话内部用 `cast_*` 原始码（`cast.error_code`、诊断），投影映射为 `purek_*` 码和 `route`／`description`／`authorization`／`revalidation`／`health_check` 阶段。
只影响输出的失败（companion 不可用、准备或发布失败）不写入 `purek.error_code`，而是在 `purek.output` 和 `media_output` 报告 `status=error` 与
`purek_output_backend_unavailable` 或 `purek_output_pipeline`，失败阶段为 `media_preparation` 或 `media_pipeline`。
缺少 AVTransport 投影为 `unsupported / purek_output_no_av_transport`。GetProtocolInfo 为空、失败或未列出兼容 MPEG-TS 时为 `unverified`，仍会试播。
兼容性测试占用播放时投影为 `status=probing`、`busy=true`、`desired_playing=false`，`target` 与 `requested_target` 为 `purek`。

网络 I/O 在 AppState 锁外执行，开始和结束在锁内提交。旧 generation 的回调不能修改新会话，也不能释放新操作的 busy。

## 接口

除注明的以外都是 Host 专用。

| 路径 | 请求与行为 |
| --- | --- |
| `POST /api/cast/discover` | 逐网卡发现。可选 `description_url`：只接受 HTTP，地址可为私有、共享（100.64.0.0/10）或链路本地 IPv4。已连接或会话占用播放时 409 |
| `POST /api/cast/connect` | `device_key`（发现得到的设备行）、`url`／`description_url`、`purek_qr`，或使用 `/api/purek/prepare` 已准备的房间；可选 `address_confirmed`。接受后异步执行，返回操作 ID，结果经快照发布。扫描进行中也可以连接已发现的设备行：连接替换发现操作（`discovery_outcome: cancelled`），已发现的行保留 |
| `POST /api/cast/disconnect` | 撤销纯 K 登记并等待完成后才结束会话。可选布尔 `retain_room`，见“兼容性测试”。仅传 `discovery_operation_id` 时只取消匹配的发现，保留已准备的房间；发现已被替换时返回 `superseded` |
| `POST /api/cast/output` | `{"enabled":bool}`，只切换输出，保留连接和登记 |
| `POST /api/cast/yield`、`/resume` | 让给房台与接回，见“让给房台” |
| `POST /api/cast/probe` | `{}`，对已连接设备重新查询 GetProtocolInfo；不接受客户端提供的地址 |
| `POST /api/cast/retry-now` | `{}`，等待网络时立即重试；不在等待时返回 409 `cast_not_waiting` |
| `POST /api/cast/preferences` | `{"auto_discovery":bool}`，见“设备偏好与测试结果”。页面没有对应开关 |
| `POST /api/cast/classify-qr` | `{origin}`，识别其他 App 的投屏码，返回对应提示 |
| `POST /api/cast/command` | 投屏中的播放控制，带 `item_id`、`playback_generation`，下一首另带 `expected_queue_version`。已登记的 Remote 也可使用。设备选项命令仅 Host，见下 |
| `POST /api/cast/overlay` | 合成画面的覆盖层内容，见“覆盖层接口” |
| `POST /api/cast/mark-problem` | `{}`，在诊断中标记最近一段输出和时间，返回 `accepted`、`output` 和更省力的方式 `safer`。尚无输出时 409 |
| `GET /api/cast/capabilities` | `l0_available`、`l1_available`（同时要求合流与 L1 的 ABI 通过）；`pipeline_available` 等同 `l0_available`，供旧客户端使用。不可用时 `backend_reason` 给出固定原因，不含路径或加载错误 |
| `GET /api/cast/report` | 当前投屏会话的脱敏报告 |
| `/api/cast/self-test/{start,answer,cancel,handoff,report,download}` | 兼容性测试 |
| `POST /api/player/output` | `{"target":"purek","experimental":true}` 打开投屏输出，`native` 启动检测本机，`local` 返回本地。`{"offset_mode":"splice"}` 或 `gradual` 也允许本地 Remote |
| `POST /api/player/cast-recovery` | 恢复期的出路，见“监测、失联与恢复” |
| `POST /api/player/cast-download-pacing` | 见“投屏期间的缓存带宽” |
| `POST /api/purek/prepare`、`/decode`，`/api/ktv/*` | 扫码与 Remote 协助 |

其他 `/api/purek/*` 路由（`connect`、`disconnect`、`probe`、`output/*`、`state`、`preferences` 等）对 Host 返回 `410 purek_retired`，对 Remote 返回 403。

设备选项命令：`cast.set_device_mode`、`cast.set_device_learning`、`cast.set_device_picture`、`cast.set_device_bit_rate`、`cast.set_device_frame_rate` 和 `cast.use_anyway`。
前三个带 `revision`，不符时返回 `cast_revision_conflict`。`anyway: true` 把选择和“仍要使用”一次写入。

`/api/state`、SSE 与公网 Remote 的 `media_output` 不含设备地址、名称、URI 或令牌。公网 Remote 用经过协议权限校验的 `output.set_offset_mode`
切换延迟调节方式，不提供远程登记、探测或目标选择。

连接时如果本机原生输出正在启动或停止，Host 会等它结束，再按需切回本地播放。等待超过 3 秒返回 `cast_native_output_active`。
连接或纯 K 准备进行中时，检测本机返回 busy。

## 界面

### 投屏设备菜单

各平台都从顶栏「投屏设备」进入。上半是「无线投屏」，下半是「外接屏幕」。两段版式相同：图标、标题与帮助、一行状态、右侧开关。

- 没有连接设备时，无线投屏的位置只放「连接设备」（`#cast-open`，标记 `data-media-output-add-device`），开关不可用。它不因缺少 companion 而禁用。
- 连接后出现开关，下面一行是「管理设备」（桌面另有「断开连接」）和延迟调节方式，放不下时后者自成一行。
- 状态行只说一件事：输出正在做什么，否则说连接情况。
- 菜单按钮的图标就是状态：空心为关闭，虚线为连接中，填色为使用中，感叹号为出错。波纹是投屏，播放符号是外接屏幕。
- 播放页没有投屏开关，只在等待、恢复、让出或出错时显示一行说明。
- 少改的选项在「设置 → 投屏与耳机」：同名 Wi-Fi、下载让路、投屏调暗、检测本机和耳机原唱垫音。

每次连接成功后输出自动打开，不要求接收端声明了兼容格式。用户关闭后，刷新和重新检查不会再打开它。
家用码和设备行的连接从一开始就接管播放。手动地址和 KTV 登记先通过接收端准入，期间本机继续播放。

开关只切换输出。关闭（或本地管线出错）时保留连接、平台 lease 和纯 K 登记，并经共用 FIFO 恢复本地的播放位置和意图。只有显式断开才撤销登记。
外接屏幕和投屏互斥：开始投屏前须先关闭外接屏幕。Tauri 的 `presentation` 用带 generation 的网络 renderer 占用防止两者并发，旧代次不能释放新占用。

投屏时播放器区域显示后续歌曲，沿用同一套播放、进度、重唱和下一首控件。网络操作进入 Rust 命令 FIFO，本地媒体节点保留但不认领命令。

缺少真实 companion 时返回明确的不可用原因并保持 Web 播放，不伪造设备或授权。
操作失败由 toast 和组内错误显示。无关快照、进度和语言切换不清除它，重试成功、相关输出状态变化、关闭或离开该组时清理。离开期间返回的失败只进 toast。
后端仍在报告的输出错误继续显示，不随菜单关闭而消失。

Remote 顶部菜单在手机访问和「外观」之间有「投屏设备」，放投屏状态和延迟调节方式。播放抽屉只在这些情况显示一行说明：
音量正在重连、已让出或检测到其他媒体、出错或不支持、正在重新生成文件。

### 设备弹窗与设备行

`#cast-modal` 有两个视图：“设备列表”和“扫描二维码”（含纯 K 授权和协助），两边都有可展开的手动地址输入。
「连接设备」打开上次用过的视图，默认是设备列表并直接开始查找。「管理设备」打开设备列表。开始连接时自动转到列表。相机只在扫码视图里运行。
从菜单打开弹窗时菜单先收起，关闭弹窗后回到菜单。

每台设备占一行：名称、实际使用的传输方式与电视画面、“连接”。点名称展开这台设备的选项，一次一台，已连接的默认展开。
选项是四个下拉框：电视画面、传输方式、画面码率、画面帧率，后两项只在“完整合成”时出现。最后一行是兼容性：“全部可用”，或电视不支持、本机性能不足的选项名称，以及测试按钮。
没有固定标识的设备注明选项仅本次有效。

- 测试中放不了、本机性能不足的选项仍可点选。点选后不生效，下面一行说明原因并给出“仍要使用”。同一行也显示正在投屏时放弃了什么（`composite_reason`、`composite_slower`），能重试的给出“重试”。
- 合成画面固定用实时传输。选中时和点按变灰的传输方式时用 toast 说明，不常驻显示。
- 列表上方一行显示查找进度，可以取消。设备行按稳定 key 渲染。偏好修订冲突只重试一次，重试前确认设备仍存在且操作仍可执行。
- 异步操作立即 `disabled` 并设置 `aria-busy`，等待权威终态。发现不会因超时而在前端自行解锁。关闭弹窗或设备、连接变化时清除瞬时错误。
- 断开后可以从设备行重新连接已准备的纯 K 房间，仅当设备 key 相同且描述地址与该房间一致时才复用。房间信息只在内存里，新连接仍执行完整登记和设备校验。

设备行字段：

| 字段 | 语义 |
| --- | --- |
| `effective_mode` | 正在使用的设备返回会话的实际交付方式；其他设备和断开后选中的设备按偏好和本机能力预估 |
| `delivery_locked` | 合成画面占用直播交付时为画面名 `"composited"` 或 `"transitions"`，否则为 `null` |
| `picture`、`picture_automatic` | 实际画面，以及它是否由“自动”得出 |

选中设备已连接、持有播放权、正在重连或等待网络时，设备行反映本次会话。合成被拒后 `picture` 不变，传输方式解锁，按纯媒体交付。完全断开后，上次的拒绝和回落不再影响预估，下次连接重新尝试。

本机交付能力由投屏线程在 AppState 锁外探测，时机是首次手动扫描、修改设备选项或连接。启动恢复偏好、自动发现和读取设备行不触发加载。
探测完成前按本机有能力预估。成功协商的结果缓存到 Host 结束；加载或协商失败时按无能力显示，只有下次显式连接会重试。
本机缺少直播、L1 或合成方案时，离线设备行不锁定，按纯媒体预估。预估不验证接收端是否接受，也不写入偏好文件。

### “自动”与本机能力

“自动”的电视画面由 `rust/src/cast_capability.rs` 的 `recommended` 决定，不改动保存的选择：

| 接收端测试 | 本机 | 自动使用 |
| --- | --- | --- |
| 显示了合成画面 | 够用或充足 | 完整合成 |
| 显示了合成画面 | 勉强 | 视频和合成过场 |
| 没有测试、没有结论或没有显示 | 任意 | 仅视频 |
| 任意 | 太慢或未知 | 仅视频 |

自动的传输方式优先直播。本次连接里直播失败、测试学到“文件”或本机没有直播管线时使用文件。
自动的帧率总是 30，因为接收端测试不包含 60 帧。自动的码率按帧率取 8 或 12 Mbps：同一码率下 60 帧每幅画面分到的数据只有一半，但相邻画面很相似，约需 1.5 倍码率才能保持画质。

本机能力在快照的 `cast.machine`（`speed`、`chip`、`speed_milli`、`refused`；`refused` 可含 `composited`、`transitions`、`60`）：

- **电脑**用实测速度（检测本机或兼容性测试时合成的数字画面），记录在 `cast-profiles.json` 的 `machine`，保留 180 天。达到 1、1.5、4 倍播放速度分别为勉强、够用、充足，60 帧要求至少 2 倍。
- **手机**不测速，只在启动后读一次系统信息（`Compositor::hardware`）。Android 看首选 H.264 编码器是否为硬件，以及 1080p 30／60 帧的 `PerformancePoint`；没有这项信息时 30 帧看 `areSizeAndRateSupported`，60 帧视为未知。iOS 按机型判断，A12 及以后允许 60 帧。芯片名称只用于显示和报告。兼容性测试在这台手机上合成得太慢时，以测试为准。

设备列表最后一行“电视卡顿、黑屏或没有声音？”在诊断里标记当前投屏和时间，并给出更省力的方式 `safer`：高于 30 帧的合成画面先改 30 帧，合成画面改纯媒体，直播改文件，文件没有。只在这段输出期间提供这个按钮，点了才切换。

## 设备偏好与测试结果

原生数据目录里有三个投屏文件，与 `host-state.json` 同级（Windows 桌面为 `runtime/data/`）。它们不进入主 checkpoint。
损坏的文件不阻止启动。桌面导入工具不转换、不校验它们，复制原生数据目录时原样随行。
下载让路的开关另存于 `cast-download-pacing.json`。“自动发现”默认关闭，保存在 `native-preferences.json` 的 `purek_auto_discovery`。

**`cast-devices.json`**：每台设备的传输方式、测试学到的方式与变体、`live_pause`、厂商类别和最近使用时间。

- 按稳定设备 key（UDN 摘要）索引，有修订校验。上限 256 KiB、256 台：先淘汰没有手动选择也没有学到内容的，再按最久未用。不保存地址、描述、房间凭据或授权链接。
- 首次替换前保留 `cast-devices.v1.backup.json`。启动进入 Ready 之前不写盘，启动失败丢弃未提交的更改。损坏、超限或版本未知的原文件不覆盖，按没有偏好处理。
- 旧版本严格校验设备字段，遇到不认识的内容会放弃整个文件，本次运行按默认偏好处理所有设备，且不覆盖原文件。所以电视画面在这里只写 `composited`，`transitions` 和手动选择的 `pure` 记在 `cast-profiles.json`。两处都没有记录就是自动。存在 `live_pause` 时旧版同样读不了，升级回来后恢复。

**`cast-profiles.json`**：每台设备的测试结果和合成选项，以及本机实测速度。

- 内容：稳定设备 key、五项能力（合成画面、中途换尺寸、直播、文件、MP4；没有结论的不写）、测试时间、接收端自述（厂商、型号、说明和 Server 头）的摘要、手动选择的码率、帧率、画面，以及“仍要使用”。不保存名称或地址。没有 UDN 的设备只在本次运行内有效。
- 结果保留 180 天。接收端自述变化（换了固件或设备）时作废。“仍要使用”在下次测试或自述变化时取消。最多 128 台，最久未用的先淘汰。文件损坏或版本未知时按没有结果处理，下次保存会替换它。
- `refused` 由 Rust 给出，页面据此标注选项。合成画面被测出放不了时，连接直接使用纯媒体，`composite_reason` 为 `receiver_tested`，不改动用户的选择。
- 码率接受 4000、6000、8000、12000、16000、20000 kbit/s 或 `"auto"`。用 720p MPEG-2 时 8 Mbps 对应 7.5 Mbps，最低 5 Mbps，其余相同。
- 帧率接受 30、60 或 `"auto"`，是歌曲每秒画面数的上限。合成画面预计为 H.264 的机器提供两档，其他机器只有 30（`frame_rates`），界面固定显示。1080p60 需要 H.264 级别 4.2，部分电视不支持。选了 60 而合成失败、或电视没有播放时，本次连接先改用 30 帧（`composite_slower`），仍不行才改用纯媒体。保存的选择不变，重新连接或点“重试”时再次使用。
- 正在投合成画面时，改码率、帧率或“仍要使用”立即重建这段输出。写盘失败返回 `persistence_error`，内存不变。

**`cast-session-ends.json`**：会话结束摘要，只用于诊断，重启后仍能导出（`diagnostics.cast_session_ends`）。

- 写入时机：会话因错误结束且没有自动恢复（`ended`）、自动重连用尽进入等待网络（`waiting_network`）、等待网络到期（`wait_expired`）。用户主动断开和恢复成功不写。
- 内容：事件、墙钟时间、结束原因、阶段、结束机制、版本号，最多 12 条阶段摘要（`stage`、`at_ms`、`attempt`、`elapsed_ms`、`transport_error`、`http_status`、`upnp_code`、`disposition`），以及 `context`。最多 5 条、64 KiB，最旧的先淘汰。
- 名称必须在投屏轨迹的分类词表里（`dlna::diagnostics::history::vocabulary`），数字按类型解析，版本号只保存 `主.次.修订` 或 `主.次.修订-dev`，因为预发布标签和构建后缀可以是任意文本。不保存设备地址、URL、曲名、正文或凭据。
- 构造记录时：词表外的原因记为 `unknown`，词表外的阶段丢弃，词表外的 `transport_error`、`disposition` 只省略该字段。写入前移除不合格的 `context`；其余字段不合格时整条不写。读回时任何一条不合格，整个文件按受保护处理，不读入、不覆盖，导出显示 `available: false`。
- `context.connection_path` 区分首次请求、手动复查、协助、播放中、自动重连、等待网络后重连和未知。`reconnect_count` 只计真正排入的自动连接，255 封顶。`first_loss` 冻结恢复链首次失联的原因和结束机制，后续重连被拒时仍能看到首因。
- `context.output` 是最后确认的交付模式、L0/L1/L2 和暂停状态。`transport` 和 `volume` 是最近 30 秒内接受的播放操作和音量意图，`before_ms` 为距故障的毫秒数。接收端音量指令入队不代表设备写入成功。不保存目标位置、音量值、标识或绝对时间。
- 文件格式为第 2 版，兼读第 1 版。Ready 之前只记在内存。读写只在单独的写入线程中进行，不在 AppState 锁内，也不在投屏交还路径上。进程退出时先写完并结束线程，再释放数据目录锁，旧进程不会覆盖下一个拥有者的文件。导出最多等首次读盘 500 ms，仍在读盘时标记 `loading`。
- 类型化摘要在脱敏之后插入 `runtime-state.json`，不给这个键开脱敏例外；其他来源的同名字段仍按通用规则隐藏。

## 扫码与 Remote 协助

### 能识别的二维码

- **KTV 房台**（`room_kind: ktv`）：纯 K 的门店投屏码。地址允许私有、共享（100.64.0.0/10）和链路本地 IPv4，主机名须经 `address_confirmed` 确认，公网 IPv4 一律拒绝。解析容忍大小写、端口、路径、片段和编码变体，描述路径只追加一次。需要先完成微信官方授权，再检查连接。
- **家用海豚星空**（`room_kind: home`）：裸 `conn.dolphinstar.cn/Remote` 码，可以没有协议头。只允许 `url`、`token`、可选 `name`／`appid`，拒绝重复键、夹带门店字段或未知字段。`token` 为 8 位加 4 位十六进制，`appid` 为 32 位十六进制，名称最多 100 字，缺省为 Dolphinstar。目标必须是 HTTP、RFC 1918 IPv4 和显式非零端口，不含路径、查询、片段或凭据。缺少 `url` 时用局域网里唯一发现的海豚星空接收端补齐。没有微信步骤。
- **其他 App 的投屏码**：乐播、柚子和当贝的码经 `POST /api/cast/classify-qr` 识别，提示用对应 App 或系统相机打开，电视连接后再从设备列表查找。
- **普通 HTTP(S) 链接**：只预览目标站点，点击后才交给系统打开。纯 K 专用域名和含用户凭据的链接不经过这个入口。未知自定义协议只提示复制或用对应 App 扫描。

普通 DLNA 没有二维码、微信授权或 `SetDeviceAuthorization`，也可以输入完整的设备描述地址，例如 `http://192.168.1.10:8200/description.xml`。
手动输入或扫描得到的描述地址只接受 RFC 1918 IPv4 的 HTTP(S) 地址，不含查询、片段或凭据，最多 4096 字节。

门店码的检查顺序：读取房台描述，向描述中的 ConnectionManager 发送登记请求，再读一次描述确认 UDN。描述返回 HTTP 204 表示授权门槛，此时尚未发送登记请求，应先完成微信授权再手动重试。
登记被拒后，同一张码在 30 秒内不再提交（`purek_qr_unchanged`）。家用码的旧 token 被设备拒绝时，错误在登记阶段报告并撤销，须重新扫码，不会自动取新 token。
登记、确认和撤销绑定 Host 到房台的路由源地址，SOAP 的 `DeviceIP` 使用同一地址。只有本会话实际发过 SSDP 存活公告时，结束才发送离线公告。

Host 或获准的 Remote 准备房间时，可以结束排队中或正在运行的发现，旧发现的结果不会覆盖新房间。

### 解码、相机和权限

- 图片、文件名和像素留在本机。解码结果不写入日志、浏览器存储或 Remote 状态。支持 BarcodeDetector 时先用它，结果由随包 jsQR 核对；其他环境（包括 Android 内嵌 WebView）只用 jsQR。
- jsQR 文本为空或含替换字符时，从原始字节先严格 UTF-8、再严格 GBK 解码。Rust 对家用码的 `name` 使用相同顺序，其他字段不做 GBK 宽松解释。没有 GBK 支持的环境提示更新 WebView 或粘贴链接，不返回损坏的凭据。页面限制二维码文本 12000 字符，Rust 限制 32768 字节。
- 图片最多 25 MiB、5000 万像素，在 Worker 里缩小解码，整次导入限时 8 秒。超过 2400 万像素的图片需要引擎能边解码边缩小，否则拒绝。
- 实时相机只解码预览里可见的部分。相机只在用户明确扫码后启动。页面进入后台、被遮住或滚出画面时轨道停止，同一扫码画面恢复可用后自动重新取流。关闭弹窗、识别成功、事件流断开、页面退休或打开外部链接后不再自动启动，迟到的回调被丢弃。
- 实时相机需要安全上下文、`getUserMedia` 和系统许可。局域网 HTTP 的 Remote 页面通常不能打开实时相机，改用带 `capture="environment"` 的图片输入，由系统决定是拍照还是选图。拒绝相机时仍可导入图片。
- iOS 声明扫码用途，不申请麦克风。Android 声明 `CAMERA`，相机硬件为非必需。

Android 的权限流程：

- 打开相机前先经桥接 `camera-permission` 由 Activity 检查并申请，再调用 `getUserMedia`。App 不保存拒绝记录，每次按系统实际状态判断。已授权但被系统开关关闭按关闭处理，申请被系统中断按可再问处理。
- 可再问时提示允许或改用图片；不能再问时提供“打开设置”（`open-app-settings`）；没有相机时提示改用图片；上一次申请未结束时提示稍后再试。
- 等待权限结果期间页面短暂隐藏不取消请求，恢复可见后再开相机，最多等 15 秒。结果回来时仍在后台则立即停止新轨道。
- 没有 `getUserMedia` 而改用系统拍照时同样先申请。桥接不可用时退回 WebView 自身的权限请求。
- 两个动作只对 Host 主文档开放。App 内置公网 Remote 的扫码经 Remote 自己的模式桥接走同一流程，见 [Android Host](android-host-beta.md)。

### Remote 协助

桌面 Host 在扫码视图里请已连接的 Remote 扫码。Android 和 iOS Host 用本机相机，也能处理协助请求。Remote 可以主动请求，也可以由 Host 指定连接发出邀请。
Host 发出的邀请已代表许可，手机接受即可扫描；主动请求须由 Host 允许。收到邀请不会开启相机。连接设备后关闭 Remote 扫码入口，后端也拒绝新许可。

设备选择列出已认证、已登记身份且在线的局域网和公网 Remote，不要求创建公网房间。路由使用服务端随机连接 ID，设备行只显示用户名和连接方式，不保存离线邀请，不采集浏览器或机型。

**一次性许可**由 Rust AppState 持有，由 256 位随机请求 ID、准确的认证连接、Host epoch、稳定用户 ID、场次代次、房间代次和单调截止时间共同验证。

- 最多一个活动协助。邀请接受或 Host 批准限时 60 秒，之后扫描与授权限时 5 分钟。
- 关闭邀请等同拒绝。取消、超时、断线、身份删除、场次变化和 Host 重启都撤销许可。
- 连接检查先返回 connecting，再在锁外执行房台 I/O，由私有状态通知结果，所以取消不会排在检查后面。网络结果回锁后重新验证。取消后完成撤销登记才释放 I/O 租约，旧回调不能登记新房间。
- 扫码只暂存候选，候选绑定同一组身份和截止时间。检查必须拥有当前候选。取消、过期和新扫描会清理自己拥有的未连接候选，不影响其他房间或已连接的接收端。

**同一页面暂离。** 手机把 Remote 切到其他 App（如微信授权）时，页面隐藏、事件流常断开，这不算离开。

- 只有承载活动协助的连接保留为暂离，宽限 180 秒，不延长会话或候选自身的期限。期间 Host 看到 `remote_presence: "away"`，该连接不出现在邀请列表。宽限到期为 `disconnected`，`end_reason` 为 `remote_away_timeout`。
- 局域网：同一设备 cookie 且同一 `client_id`（每个文档一份随机数，不持久化）重新打开事件流时重绑原连接 ID。只知道连接 ID 或共用 cookie 的其他标签页不能操作它。没有 Web Crypto 的环境不发送页面 key，断流即撤销。
- 公网：Host 声明 `ktv_page_presence` 时，控制端经加密 DataChannel 发送 `ktv.presence`，带 256 位随机 `page_key`，重绑时另带原 `connection_id`。重绑还要求相同的 peer、页面凭据、用户和场次代次。旧客户端或旧 Host 按断线处理。
- 页面维护只增不减的可见性序号，奇数为前台、偶数为后台，在暂离报告（`seq`）、协助请求（`presence_seq`）和事件流（`ktv_seq`）里带上。Rust 只接受更大的序号，所以任意送达顺序都收敛到最新状态。重复的后台报告不续期。
- 暂离报告（`POST /api/ktv/away`）只改变显示。文档确实卸载时带 `leaving`，这是终态，立即撤销许可。
- Remote 保留对话框并显示正在重连。只有 Rust 对同页查询给出的终态才结束它：`ktv_away_expired`、`ktv_host_cancelled` 或 `ktv_offline`。

**换了页面。** 局域网文档被替换后须重新申请并扫描。公网 Remote 的候选仍在原期限内、绑定有效且没有正在进行的检查时，转为 Host 持有的恢复记录。新文档选择“请求恢复上次授权”，Host 执行 `approve_resume` 后才绑定新的请求和连接，并沿用原期限。同名用户不会自动继承。

| 接口／操作 | 权限与内容 |
| --- | --- |
| `GET`／`POST /api/ktv/host` | Host 专用：在线连接、`invite`、`approve`、`approve_resume`、`decline`、`cancel`、`authorization_link`、`check`。后两项必须携带当前 `request_id` 与 `host_epoch`。替换已连接房间须显式 `replace_connected`，先完成安全断开 |
| `POST /api/ktv/remote` | 局域网协助请求。按 cookie 校验准确的 SSE 连接和登记身份，页面 key 在 `X-Bilikara-Client` 头 |
| `POST /api/ktv/away` | 局域网暂离报告，校验 cookie 与 `client_id` |
| `GET /api/ktv/internet-events` | Host 专用的每 peer 私有事件，只转发到对应的 DataChannel，不进入公共 state 或信令 |
| `ktv.presence` | 公网控制端登记、报告可见性、同页重绑 |
| `ktv.status.get`、`ktv.scan.request` | 读取本连接的许可状态，或请求批准 |
| `ktv.scan.accept`、`decline`、`cancel` | 绑定请求 ID、Host epoch 与连接 |
| `ktv.scan.submit` | 仅已批准的连接提交解码文本，由 `Room::from_input` 校验 |
| `ktv.authorization.check` | 请求 Host 登记、重读接收端身份并查询 GetProtocolInfo；不能调用其他管理或输出接口 |
| `ktv.authorization.resume.request` | 公网连接申请恢复，须经 Host 批准 |
| `ktv.authorization.link.get` | 当前候选所有者获取官方链接，结果不进入事件或公共状态 |

公共 state 的 `ktv_room` 只含固定状态与连接类型，不含接收端地址、UDN、名称、房间令牌、授权链接或许可 ID。公网 Viewer 不进入协助列表，也没有协助权限。

**保密性。** 局域网 HTTP 始终报告 `confidential=false`，客户端安全上下文或 `X-Forwarded-Proto` 不改变它，也不赋予权限。产品接受二维码中的设备授权信息经已认证的局域网 HTTP 明文传输，说明放在扫码弹窗的帮助里。公网 Remote 使用加密 DataChannel。两种 Remote 都不提供通往房台的网络隧道，Host 必须自己能访问房台。

**微信授权。** Pure K 暂存成功后，有效提交者、当前候选所有者或 Host 可主动获取链接，严格限定为 `wx.chunk.cn/projection/login`。

- 微信 WebView 可直接打开。其他浏览器提供复制和分享，不承诺能启动微信，也不创建 bilikara 的 OAuth 或回调。
- 桌面 Host 先点击“获取官方授权链接”，再点击“复制微信授权链接”，可在电脑版微信中完成授权。两步是为了保留剪贴板需要的用户手势。打开弹窗、恢复页面和 SSE 更新都不自动取链。
- 链接只在弹窗内存里，关闭、取消、断线失效、候选变更或开始检查时清空。迟到的响应不回填。取链不更新期限、不执行房台 I/O。
- 授权后由用户点击“我已完成授权 — 检查连接”。协助期间应保持原 Remote 页面连接。没有自动检查、自动重发二维码或自动登记。

iPhone／Android 浏览器的相机、后台恢复、微信页面、真实房台授权和出画都需要设备验收，软件测试不能代替。

## 发现与同名 Wi-Fi

发现在每个网卡上发 M-SEARCH 并听 NOTIFY，主动查找 40 秒，不按厂商过滤。结束后 Host 区分找到设备、没有回应、仅有待授权设备、扫描失败和用户取消。

- 发现为空时，支持扫描的平台可返回同名 AP 的数量及频段。用户开启“自动切换同名 Wi-Fi”且平台支持切换时，按信号强度最多尝试四个候选 AP。找到设备或待授权行即结束，取消或用完候选后尝试回到原 AP。总预算三分钟，包含回原时间。快照只发布进度、结果及错误类别，完成结果显示 60 秒。
- 同名 AP 按物理设备估算：忽略 BSSID 首字节的本地管理位和最后一个字节，其余相同的归为一组。跳过当前组，其他组只试信号最强的频段。厂商的地址分配各异，可能合并两台设备，也可能拆开同一台。
- Windows 用当前网卡已保存的配置文件连接指定 AP，完成后核对实际 BSSID。部分驱动会忽略目标或自行漫游回去。Windows 11 24H2 的定位权限受限时报告 `needs_permission`。Android 不能指定接入点。
- 诊断只含会话内加盐的 BSSID 哈希、频段、信号强度分档和同名 AP 数量。

## 交付模式与拉流

HTTP 端点的完整合同见 [`cast_http/README.md`](../rust-runtime/src/dlna/cast_http/README.md)。

### 文件

合流生成定长 MPEG-TS（兼容性测试的一项为 faststart MP4）。HEAD 返回长度。单段、开放和后缀 Range 返回 206 与 `Content-Range`，不可满足的有效范围 416，其他 Range 忽略并返回 200 全量。
暂停、恢复和跳转使用 SOAP Pause／Play／Seek，保持同一 URI。变调、延迟和音轨写进文件，见“文件模式中的 L1”。

### 直播

无 Content-Length，忽略所有 Range，`Accept-Ranges: none`。每个读者从播放点之前最近的关键帧加入，按读者重写 continuity counter。

**起钟。** 纯媒体直播（L0/L1）的每代流在首次成功写出媒体正文（`http.first_byte`）时才启动播放钟，晚取流的电视不会漏掉开头。此前 L0 最多预生成 5 秒，L1 最多 1.9 秒，都短于 10 秒的保留窗口。HEAD、只取响应头和暂停保活空包都不起钟。起钟前加入的读者都从开头收流，之后加入的从播放点之前最近的关键帧开始。

**暂停。** 纯媒体直播优先用 SOAP Pause 和 Play 保留 URI，接收端遥控器的暂停和继续也同步冻结和恢复媒体时钟。暂停期间生产者、缓冲和读者都停在原位，不累计写超时，缓存下载不限速。暂停中改过变调、延迟或音轨，继续时重建。

- Host 发起暂停时，Pause 被拒、4 秒内未确认 PAUSED、读者断开或暂停达到 120 秒，会 Stop 并释放流，继续后从暂停点重建。
- 遥控器暂停时，接收端进度可靠就以本次 RelTime 换算暂停点。需要回落时只释放流，保留用遥控器继续的机会。
- 保留原流期间接收端退出（STOPPED 或 NO_MEDIA_PRESENT）时，释放流、保留暂停点，不发 Stop，不自动重连，不算异常停止，也不记入设备能力。之后 Host 按继续即重建。接收端报 PLAYING 时，TrackURI 匹配本次输出或其已确认别名才立即重建；无法确认地址时，需要有效 RelTime 前进。外来地址按让给房台处理。
- 继续后 6 秒内需恢复 PLAYING 和媒体写出，有可靠 RelTime 的还需看到进度，否则重建。先 PLAYING 又 PAUSED 则重新冻结。
- 每台有稳定标识的设备在 `live_pause` 记录学到的方式。暂停后静默至少 8 秒才断开读者且下一次仍为 PAUSED，记 `try_keepalive`，下次暂停每秒发送一个不带 PCR 的 TS 空包。成功后记 `keepalive` 或 `in_place`。连续两次明确拒绝 Pause，且都是 UPnP 701 或都是 401，才记 `rebuild`。网络错误、超时、读者断开、120 秒上限和设置变更不会永久禁用原地暂停。手动设置传输方式，或通过地址、扫码重新添加设备会清除它；自动发现和重连保留。

**跳转。** 直播不发 SOAP Seek。播放中在目标位置重建生产者和 URI，从目标之前最近的关键帧开始，位置按新流的实际起点计。暂停中只记录目标，恢复时从该位置重建。

**自动改用文件。** “自动”下，以下情况从原位置用文件重试当前歌曲，本次连接之后的歌曲也用文件，重新连接后重新选择：

- 接收端拒绝直播，或 Play 后 10 秒内没有请求流。
- 接收端把直播地址当作文件分段读取：Play 生效后 6 秒内，有 20 个请求各自带有界 Range、收到数据、1 秒内由接收端断开，并且没有读者持续读取超过 2 秒。达到 20 个时仍有连接在读，再给 2.5 秒。开放式 Range 和收到数据前就断开的请求不计入。

手动选“实时”时不回落，而是报 `cast_live_unsupported`，关闭输出并回到本地播放。连接、房间和选择都保留，改成“整首”后重新打开输出即可。自动重连后才出现时也一样，恢复就此结束，本机在恢复点暂停。

### 起播与送达

- 起播与换歌都先发 Stop。除取消外，Stop 出错也继续，每 100 ms 查询一次状态，最多等 1.5 秒。STOPPED 或 NO_MEDIA_PRESENT 才算停稳，超时记 `stop_unconfirmed`。随后发 SetAVTransportURI 和 Play。DIDL-Lite 元数据被拒时用空元数据重试一次。
- GetProtocolInfo 只作参考。失败、为空或未列出 MPEG-TS 时仍使用 `http-get:*:video/MP2T:*`。
- 从发出 SetAVTransportURI 起接受当前 URI 的首个 GET，截止时间为最后一次实际发出的 Play 加 3 秒。没有收到时对同一 URI 重发一次完整序列，仍没有则报 `cast_receiver_stalled`。送达前的 STOPPED 不参与曲终或停止计数。
- 只在手选直播、播放中拖进度并重建时，首轮 3 秒后再留 500 ms，本轮读者已在读取这一代就不重发。HEAD、已关闭的短读和其他读者的写入不能代替。
- 新 generation 发布后旧 URI 返回 404。

**视频编码。** 纯媒体只转发 H.264。HEVC／AV1 返回 `cast_media_unsupported_codec`，提示重新下载缓存。连接接收端期间新下载只选 AVC；手动重新缓存（`/api/cache/retry` 带 `force:true`）因此得到 AVC 版本。已完成的缓存不会被自动替换。

**L0 文件换轨。** 旧文件仍可播放时，用指定的已缓存音轨准备新文件。发布新 URI、接收端读到新一代的正文，并恢复位置和暂停状态后，才提交所选音轨。选择分 P 音轨会保留当前视频与队列项。

- 候选文件未送达时重发一次，两轮都未送达才重新发布原文件。从第一次 Stop 到收取正文最多 7 秒，重发和 SOAP 耗时共用这一上限，停稳确认最晚在第 5 秒结束。准备文件、送达后的 Seek 和 Pause、以及回滚另行计时。
- 接收端不支持 Seek 时，新文件从自身起点播放，并保留播放或暂停状态。恢复原文件也失败时走失联恢复。
- 期间 Host 与 Remote 显示“音轨切换中…”并禁用重复选择，回滚后说明原因。

### 曲终、停滞与重新打开

**自然结束**要求当前一代已写入媒体、接收端确曾 PLAYING、未暂停、未主动停止且 Seek 已稳定。尾部窗口要求实测位置达到可信时长的 95% 且距末尾最多 6 秒。时长相差超过 5 秒时优先采用 Host 时长，位置已明显越过 Host 末尾时沿用接收端较长的时长。

- 窗口内收到 STOPPED 或 NO_MEDIA_PRESENT 即为自然结束，交付可以尚未完成。停止时位置清零或缺失，可采用 6 秒内最后一次 PLAYING 的尾部位置。
- 仍报告 PLAYING 时，已完整交付、至少 4 次连续轮询位置相同且跨度至少 6 秒才算冻结结束。
- 窗口外的停止：常规容差 3 秒，97% 与轮询宽容最多提前 6 秒。仍被拒绝的停止累计 3 次后进入 4 秒恢复窗口。
- 仅发送完文件、生产者 EOF、发送端估计位置或失联都不能单独触发下一首。每代最多推进一次。

自然结束、手动下一首或移除当前曲后，空队列和未缓存歌曲都保留连接和登记。`media_output.status=waiting` 用 `waiting_reason` 区分等待点歌（`song`）、等待缓存（`cache`）和缓存失败（`cache_failed`，同时 `last_error=cast_cache_failed`）。缓存就绪后只起播当前歌曲和代次。

**停滞。** 首次写出正文后，从首次 PLAYING 起留 2 秒宽限，再检查：

- 同一代、同一 URI 连续两次取得有效且增大的正 RelTime 后，电视连续 10 秒报告同一正位置。零值、缺失和无效位置会打断计时。
- 未送完的直播连续 10 秒没有读者且没有正文写出。文件可长时间靠预读播放，单凭停读不触发。合成流的 URI 时钟不代表歌曲位置，只在送出歌曲时用这一条。

任一满足时报告 `cast_receiver_stalled` 并进入失联恢复。纯媒体直播按下面“失联时的交还位置”取位置，其余按 Host 当前位置恢复。暂停、主动停止、Seek、让出、换代、卡片和定格会清除计时。

**从头重新打开。** 文件已播到 15 秒后，接收端重复从第 0 字节请求至少 64 KiB 时记 `file_reopen=from_zero`。确认仍是同一 URI 且 6 秒内读到片头位置（0 到 5 秒之间），才排入一次回到先前位置的 Seek。每次发布最多一次，已知 Seek 不可靠的设备跳过。用户在电视端主动从头播放若也满足这些条件，同样会被送回原位。

### 监测、失联与恢复

GetTransportInfo 返回不可识别的结果时暂停查询，按 2、4、8 秒退避重试。GetPositionInfo 接受裸秒数，单次格式异常后继续读取；明确拒绝（UPnP 401）或连续三次其他协议错误时，本次输出停读位置，仍监测传输状态。
通信静默 8 秒，再经过 4 秒恢复窗口仍无回复，才确认失联。监测线程等待状态锁的时间不计入，因为那时没有在询问。

**本机监听器关闭**（Host 网络中断）即使电视仍响应 SOAP 也按失联处理，错误为 `cast_receiver_unreachable`，诊断用 `host_endpoint_closed` 区分。已关闭的监听器不能复用，重连重新选路、绑定端口并生成地址。
直播已确认原地暂停，或合成投屏正在发送定格时，先保留暂停最多 8 秒，局域网恢复或用户操作提前结束等待。关闭输出期间不主动重连。端点正常的媒体准备或生产者故障只关闭输出。

**失联时的交还位置。** 只适用于纯媒体（L0/L1）的意外失联。尽量宁可重复，不跳过没听到的内容：HTTP 已发送量和等待失联期间的时间都不算已播放。主动断开和合成投屏（L2）沿用各自的位置。

- 播放中取同一输出、同一歌曲代次最后一次确认时的进度。新输出或刚跳转、还没有确认时，用输出的实际起点或跳转目标。文件起播正在核验 Seek 时，用核验前保存的位置。
- 直播优先用电视的 RelTime。手动连接后的第一条流（首次直播）和之后的流（换流，例如跳转、换歌、自动重连、关掉投屏再打开）规则不同：
  - 首次直播：读数不设上限，不小于起点就采用。
  - 换流：收到 PLAYING 后才采用，最多为首次写出正文后经过的非暂停时长加 1 秒，超出的不用。一直收不到 PLAYING 时，连续两次递增的正读数也可以开始采用。落在旧流钟面范围内的首个正读数可能来自旧流，等它再前进或归零才采用。
- 两次递增的正读数才算确认前进，从 0 变为正数只说明新流已开始。以下对首次直播和换流都适用：
  - 确认前进后读数停住，保留最后的实测位置。
  - 没有确认前进的固定读数（包括 0）超过 10 秒且仍有正文写出时，改用估算。
  - 已有读数、某次读不到位置但仍有正文写出时，从最后的实测值估算到该次回复。没有写出就保留上一次的交还位置。
  - TrackDuration 格式错误但 RelTime 有效时，读数只供交还使用，轮询诊断记 `duration_error=invalid_time`。界面进度、暂停、停滞检测和曲尾判断仍按查询失败处理。
- 从未读到位置时，用收到回复时的估算进度，扣除暂停，这时不要求电视仍在取流。首次直播取开播后和首次写出正文后两段时长中较小的一段，不要求先收到 PLAYING。换流还要从首次 PLAYING 起算，取较小的一段。
- 暂停中失联仍保持暂停。直播优先用本代最后可信的实测位置，暂停期间已经撤流也一样；没有时用 Host 的暂停位置。换流后 10 秒内暂停、电视明确报过 0 且从未前进时，用该流起点。暂停中的跳转以目标为准。
- 符合上述条件的直播失联，诊断中该输出记 `handback_source`：`receiver`（电视实测）、`estimate`（估算）或 `host`（起点、暂停位置或跳转目标）。文件方式不记。`transition.starting_alias` 记录起播核对地址时读到的状态。

已知限制：

- 首次直播中电视报出明显偏大的进度时，交还位置会跟着前跳。换流后偏差在上限以内时也会前跳同样的时长。
- 电视起播要缓冲，从不报位置时估算可能偏前约 1 到 2 秒。
- 同一 URI 断流后，若电视改从 0 报时，可能重复较长一段。
- 刚跳转不久又跳转，新读数落在旧流范围内且还没有前进时，立即暂停再失联会用 Host 的暂停位置。
- 文件播放中电视突然报 0 后立即失联，仍可能从 0 接着播。

**自动重连。** 意外失联、两次起播均无 GET、停滞或持续意外停止时，按保存位置交还本机，并显示重连进度。

- 失联前在播放就由本机继续播放，已暂停就保持暂停。从交还起最多 30 秒、三次尝试，退避 1、2、4 秒。只续接原设备、房间和歌曲代次，每次仍校验地址、设备身份及授权。本机切歌、主动断开或新建连接会取消它。
- 播放中重连成功时，从同一代次最新的本机进度接着播，最晚从元数据时长减 1 秒处开播。没有有效回报或失联前已暂停时用保存位置。
- 断线前已暂停，或手动连接时本机已暂停：纯媒体只建立会话并接管播放权，按继续后才起播，期间不轮询状态，接收端再次离线可能到继续时才发现。合成投屏向新地址发送同曲同位置的静音定格。
- 对支持传输状态查询的设备还要确认已恢复播放或暂停。只拉取媒体、始终返回 STOPPED 的设备会用尽重试。
- 重连期间本机没有可用的源地址（`route_not_local`）也进入重试。`cast.waiting_network.route_status` 区分没有局域网（`no_host_lan`）和没有到接收端的路由（`no_route_to_receiver`），它不能单独证明接收端换了网段。首次手动连接的路由错误直接返回，绑定失败报 `cast_endpoint`。

**等待网络。** 瞬态错误用尽三次重试后进入 `waiting_network`，保留房间、设备、位置和输出租约，最多 600 秒，本地仍可播放。

- 网络代次变化唤醒重试，普通重试间隔至少 10 秒，有局域网时每 30 秒兜底一次。手动刷新网络和 `POST /api/cast/retry-now` 立即重试。缓存下载由活跃转为结束，或在限速暂停且外部下载已退出时，也唤醒一次。普通 DLNA 按稳定 UDN 寻找变更后的地址，纯 K 沿用原凭证和地址校验。
- 用户可主动断开、手动搜索、连接其他设备或重新连接已准备的房间，受理后立即取消等待。打开扫码器和自动发现不影响等待。
- 超时释放租约，报 `cast_network_wait_expired`。

**恢复期的操作。** 快照的 `media_output.recovery` 为 `{id, phase, remaining_ms, retry_available}`，剩余时间只由 Rust 计算。

- 恢复期间的播放控制和下一首返回 `409 cast_recovering`，带 `recovery` 和调用方可见的快照 `data`。前端先按版本守卫接收快照，只为 id 一致且仍在进行的恢复打开说明框。公网 Remote 只收到经校验的 `recovery`，显示只读说明。
- `POST /api/player/cast-recovery {action, recovery_id}`：`local` 断开并把原位置和意图交还本机一次；`retry` 只在等待网络时有效。id 不符时返回 `cast_not_recovering`。每个 Host 进程的 id 从随机起点开始，重启后旧页面的动作基本不会命中新一轮恢复。
- 判断恢复期间的暂停拖动时，先等同代次的暂停回报到达交还点 ±1 秒内，之后偏离超过 1 秒的更新回报才取消重连并保留新位置。这样，交还前采样的旧位置不会误取消。

**交还本机。** 仅 Host 的 `cast.resume_pending` 表示本机仍需领取 `cast.resume`。Host 文档重载时，未确认的位置与意图跟随新代次，旧控制队列清空。期间若接受了新的播放、暂停、跳转或切歌，或重置播放器、切歌、其他输出接管，则失效。
控制 ACK 与本机上报可乱序到达。最后一条命令确认时，若最新上报已体现交还位置和意图（或之后的跳转目标，容差 1 秒），立即结束待确认状态。

暂停时把电视画面从合成切到纯媒体，仍是同一首歌同一代次时，Host 只用 Stop 结束合成流，按继续后才发新地址，避免起播时的 PLAYING 被当作遥控器继续。反向切回合成时沿用投屏的暂停状态和位置，发送静音定格。

### HTTP 边界

- 私有、共享（100.64.0.0/10）、链路本地和回环来源一律接受，与描述地址不同只记 `http.peer_mismatch`。只有公网来源在读完请求头后返回 403。
- 不返回 409：每个端点同时最多 4 个 GET，第五个关闭最旧的。请求头须在 5 秒、8 KiB 内完整到达，否则不回应直接关闭。
- 两种模式都等待 socket 背压，连续 15 秒没有写入进展才断开。取消输出立即结束发送。

## 让给房台

只用于已连接并打开输出的 KTV 房台（`room_kind: ktv`）。房台换成自己的节目时，bilikara 让出播放但保留连接和登记。

- `media_output.room_handoff` 为 `{state, can_yield, can_resume, error_code}`，`state` 是 `active`、`yielding`、`yielded`、`foreign` 或 `resuming`。界面操作是“让给房台”“继续 bilikara”，授权失效时另有“重新扫码”。
- `POST /api/cast/yield`、`/resume` 的请求体正好是快照的 `cast.handoff_binding`（`connection_id`、`operation_id`、`room_generation`、`playback_generation`、`output_generation`、`revision`）。不符返回 `cast_handoff_stale`，正在处理返回 `cast_handoff_busy`。
- 轮询发现 TrackURI 是外来地址时，300 ms 后复查，确认后进入 `foreign`：暂停 bilikara，不发 Stop。
- 让出期间，除断开和标记问题外，投屏操作返回 `409 cast_yielded`。
- 接回前先检查保留的登记和设备身份。失败码为 `purek_authorization`、`purek_identity_changed`、`purek_network`、`cast_no_media` 或 `cast_resume_failed`，播放保持暂停。

## 投屏期间的缓存带宽

电视的推流和新歌下载共用一条网络，因此对外投屏（L0、L1、L2）期间，原生媒体缓存的所有音视频轨和分片共用一份下载预算。
策略在 `rust/src/download_pacing.rs`，不改变缓存窗口、抢占规则或演唱顺序，也不自动重试失败项。
仅连接房间、检测本机、外接屏幕、观众屏、Remote、耳机原唱垫音和让出给房台时不启用。

**开关**是「投屏时下载让路」，属于整台 Host，默认开启。Host 用 `POST /api/player/cast-download-pacing {enabled, expected_version}` 修改，版本过期返回 409。
Remote 只能读取 `player_settings.cast_download_pacing_enabled` 和 `cast_download_pacing_version`。

- 保存在 `cast-download-pacing.json`，Ready 前不写盘。独立文件缺失时从 `host-state.json` 的旧字段迁移：先写独立文件，成功后才清除旧字段。两份同时存在时以独立文件为准。
- 没有偏好或文件损坏时为开启、版本 0，保留损坏文件。写入失败不发布更改。
- 关闭后原生下载和新请求立即放行，重新开启后恢复当前预算。

**普通预算**每 200 ms 根据正文写阻塞和已写出的媒体时间调整，起步 16 Mbps，默认封顶 48 Mbps。

- 直播看领先量：不足 1.5 秒且每秒下降至少 150 ms、低于 1 秒持续 2 秒、实际落后或跳跃时减半，最低 0.5 Mbps。每秒下降超过 300 ms 时停止爬升。领先至少 1.5 秒且无落后时，不因单次写阻塞退避。
- 文件看写阻塞：阻塞达到 500 ms 减半，最低 4 Mbps。
- 两次减半至少间隔 600 ms。连续健康 2 秒后恢复到至少 8 Mbps，之后每秒乘 1.5。空闲时的短暂下降不累积减半。
- 正文写阻塞达到 5 秒或有效落后超过 2 秒时，暂停原生下载读取和新请求，仍响应取消。已发出的请求和在途数据可能继续到达。
- 没有读者且不能确认预读，或同一会话恢复、等待网络时，按 4 Mbps 保护，直到恢复供流、确认预读或结束输出。等渲染或读盘不计作网络阻塞。L2 发送定格画面时继续保护。
- 停投或控制线程退出后解除限制。预算（含暂停）超过 2 秒未刷新自动失效。

**文件预读。** 接收端读满缓冲后会停读，这不是网络变差。估算方法是连续写出的字节占文件长度的比例乘以实际时长，再减去接收端 RelTime；只计正文，排除 HEAD、尾部探测和不连续区间，Seek 作废旧区间。VBR 和系统发送缓冲会影响精度。

- 领先至少 20 秒或已写到文件末尾：读者间隙视为正常，正常爬升。
- 位置连续推进至少 6 秒、仍有读者且领先至少 3 秒：不足 5 秒的写阻塞也算正常，但两项预算都停止爬升，上限分别为 48 和 64 Mbps。位置停滞、回退、换代或 Seek 会重新计时。

**高速 Wi-Fi。** Android 和 Windows 在投屏出口每秒读取 Wi-Fi 频段和发送链路速率，网络事件也触发刷新。5 GHz 或 6 GHz 且至少 400 Mbps 时，两项上限同为发送速率的四分之一，最高 384 Mbps。
切换出口、采样失败、样本满 3 秒、2.4 GHz、低速、未知和有线出口使用默认上限。Windows 11 24H2 起只查询[实时连接质量](https://learn.microsoft.com/en-us/windows/win32/api/wlanapi/ne-wlanapi-wlan_intf_opcode)，
因为其他接口会[显示定位图标](https://learn.microsoft.com/en-us/windows/win32/nativewifi/wi-fi-access-location-changes)。更早的系统、接口不可用或多链路时使用默认上限。

**请求名额。** 普通预算不超过 16 Mbps 时只允许一个原生请求，更高时每 8 Mbps 一个，向上取整，最高 48 个。加急按加急预算计算，任务占满时仍给队首保留两个名额。预算收紧时已发出的请求继续共用预算。
桌面外部进程只限制新启动的并发，不能调整已运行进程的网速。每轨 30 分钟总期限扣除本机限速等待。连续 25 秒未收到字节仍触发空闲超时；等待名额时，同一轨道有字节进展就可以继续等。

**下一首加急。** 当前歌正在播放时，每两秒按真实队首的下载增量和已知总大小估算剩余时间，只采用健康、未退避、普通预算至少 16 Mbps 且实测速率低于该预算 90% 的窗口。

- 预计耗时加 20 秒达到剩余播放时间，或只剩 30 秒时，只给这一首必要的下载加急预算，其他原生下载共用 0.5 Mbps。
- 加急预算取原普通预算（最多 48 Mbps）与两倍推流码率（最多 64 Mbps）中较大者，码率未知时至少 16 Mbps。高速 Wi-Fi 下健康时再逐步爬升。领先量告急时减半，最低 8 Mbps。
- 直播有效落后、文件写阻塞、下载进度明显回退、暂停、换队首或旧尝试失效时撤销，至少连续 2 秒无压力才重新允许。加速后的瞬时速率不会撤销加急。

诊断在 `session_evidence.download_pacing` 保留最多 120 个样本，含开关状态。

| 字段 | 含义 |
| --- | --- |
| `phase` | `paused` 为主动暂停，`recovering` 为读者间隙或恢复保护 |
| `budget_bps`、`urgent_budget_bps` | 当前分配的预算，可低于对应的 `ceiling_bps`、`urgent_ceiling_bps` |
| `band`、`tx_link_mbps` | 链路实测值 |
| `sent_lead_ms` | 估算的文件预读，采样满 6 秒后失效 |
| `downloads_quiet` | 无在跟踪的下载，或已暂停且无运行中的外部进程 |
| `head_waiting`、`head_running`、`head_remaining_ms` | 队首尚未开始、正在下载，以及当前歌的剩余时间 |

速率是本机写入和下载读取的估算值，不能直接测量电视缓冲。这些估计不推进播放时钟。

## L1 音频处理

L1 在同一个 MPEG-TS 里保留 H.264 视频包。音频解码为 48 kHz、f32、立体声，经过原生 Signalsmith Stretch、增益和 AAC-LC（192 kbps）编码。
一次输出只建立一个编码器，时间戳由连续样本计数产生，调整参数不重建编码器或 URI。编码延迟计入共同时间轴起点，结尾只补齐最后一个 AAC 帧。
原生 DSP 库与前端使用相同版本，源码、MIT 许可及校验值在 `media-libav/signalsmith/`，编入 companion。

输入为缓存里的 AAC、FLAC、E-AC-3、AC-3、MP3、Opus（MOV/MP4 或 raw FLAC），8–192 kHz、1–8 声道。解码、采样率转换、配置改变或损坏检查失败即停止，不插入静音掩盖缺口。

- **音画延迟**：正值表示声音滞后，可听源位置为 `videoSource − offset`，与本地播放相同。解码游标另加 DSP 的输入和输出延迟并预热，因此变调不会带来额外偏移。
  - 拼接（`splice`）：在下个 1024 样本边界切换源位置，两个已预热的声部做 40 ms 等功率淡化。
  - 渐进（`gradual`）：向目标移动至少三秒，极端调整延长到源消耗速率处于 0.75–1.25，音高不变。
- **换轨**：预热目标声部，80 ms 等功率淡化。淡化期间的快速请求合并到最新值。
- **变调**：±6 半音，以每秒最多 24 半音接近目标。
- **音量**：0–500% 与静音，逐样本斜坡并限制峰值。

每轨 PCM 历史使用固定 16 秒环形缓冲，覆盖正负 5 秒之间的切换和解码预读，不随歌曲长度增长。参数只从 Rust AppState 读取。取消、回调 panic、解码失败和网络停止都释放读取租约和全部编解码资源。

### 投屏中的 L1

直播时，L1 通过 HTTP 端点的唯一外部生产者（`LiveStream::external`、`LiveProducer`）供流（`cast_session/l1.rs`）。companion 缺少 L1 时使用 L0。
开播前的只读预检（`cast_preflight`）验证片源，结果直接交给 L1。关键帧间隔影响加入和跳转起点，不决定资格。环形缓冲上限 64 MiB，至少保留 10 秒的整 GOP；超过上限时报告失败并恢复本地播放。

- **生效时间**：变调、延迟、音轨和音量的改动约 1.9 秒后才送到接收端，因为发送端保持 `min(突发量, 2 s) − 100 ms` 的提前量。接收端自身的缓冲另外叠加。
- **音轨**：一次打开当前音轨和按歌曲顺序的第一条其他已缓存音轨。切到这两条之外的已缓存音轨时，在当前位置重建生产者和 URI，不从头播放。未缓存的音轨被略过。换轨推进播放代次，不改变输出代次，暂停时换轨保持暂停。
- **控制**：每个 DSP 回调读取变调、有效延迟、音轨、音量、静音和延迟调节方式。状态锁忙时沿用上一次的值，写盘完成后再更新。
- **L0 播放**：变调和延迟控件禁用，信息气泡说明 `media_output.pipeline_reason`。`media_output.audio_track_switch` 说明能否换轨。L0 直播不能换轨，可改用“整首”或返回本地播放。
- `pipeline_reason`：`l1_unavailable`（companion 缺少 L1）、`file_mode`（文件尚在准备）、`h264_encoder_unavailable`（L2 改用 MPEG-2）、`waiting_network`。

**音量**由 `media_output.volume_control` 说明控制方式：

- 直播 L1 和 L2 为 `host_gain`，接收端音量不变。
- L0 和文件 L1 为 `receiver`，通过设备声明的 RenderingControl 调节，范围 0–100%。
- `media_output.receiver_volume` 含连接标识、已确认音量 `level` 和最新请求值 `requested_level`，独立于本地设置。界面用最新请求值显示和步进。
- 手动连接时读取一次音量。切歌和重新交付保留待发音量。自动重连时优先重发最新待发值；断线前的写入结果不明且没有更新的待发值时，先读回。
- 静音是把接收端音量设为 0。解除静音、关闭输出或结束连接时恢复此前音量。
- 读不到音量时先显示“—”并允许直接设定，设定后标记未确认。服务缺失或写入失败时禁用控件并报告 `media_output.volume_error`，投屏继续。

### 文件模式中的 L1

文件没有实时 DSP，所以把变调、有效延迟和所选音轨写进文件。音量和静音仍由接收端决定，不触发重新生成。

- **中性设置**（变调 0、延迟 0）：原样复制所选音轨。下一首的预取也按中性设置生成，开播时设置不一致就按需渲染。
- **非中性设置**：L1 从当前位置之前最近的关键帧开始全速渲染，边生成边发布。先渲染约 3 秒，实测恒定码率，按剩余时长加 2 秒余量声明长度（`CastSession::growing_ts`、`CastEndpoint::publish_growing_file`）。读到尚未渲染的位置时等待，无进展 15 秒即结束该读取。完成后用 TS 空包补齐，超出声明长度时截断。
- **重新生成**：播放中设置与文件不同，并且 1 秒不再变化时，在当前位置重建（新 URI）。连续调整只渲染一次。暂停中不重建，继续时直接按新设置重建。设置回到中性时重新发布原样复制的文件。
- companion 不具备 L1 时保留原样复制与换轨，变调和延迟不可用。

**接着播放的位置。** 重建期间接收端仍在播放旧文件，所以目标位置是“开始重建时的位置 + 准备耗时”。补偿只用于播放中的设置重建，并绑定播放代次。换歌会取消渲染，发布前再核对一次。

- 可寻址的文件在接收端报告 PLAYING 后发 SOAP Seek，再用 RelTime 核验，容差 3 秒，没到位补发一次。
- 6 秒内没有 PLAYING、Seek 失败或两次都没到位，说明这台接收端不能用 Seek 定位（例如 IJK 播放器在 TRANSITIONING 时回 200 但不执行）。本次连接内记住，之后从目标之前的关键帧发布新文件，不再发 Seek。显式重新连接时清除，自动重连保留。
- 从某个位置开始的文件最晚从媒体结束前 1 秒开始，避免整首从 0 秒重播。
- 边生成边供流的文件从渲染起点播放，不发 Seek，也不加补偿。向起点之后跳转用相对时间的 Seek，跳到起点之前则重建。

**起播前读文件末尾的接收端**（例如用末尾时间戳估算时长）会被本次连接记住。判断范围是这一代文件的前 4 个 GET、发布后 15 秒内、已写出不到 4 MiB 且不到文件的四分之一。
之后先整段渲染、按准确长度发布，末尾可以立即读到。这类接收端在刚起播的文件里收到落在 GOP 中间的 Seek 会画面撕裂，所以重建不发 Seek，新文件直接从关键帧开始：

- `keyframe_cut`：L1 整段渲染后，从“当前位置 + 1 秒起播 + 复制耗时估计”最近的关键帧切出新文件。失败时退回整段文件加 Seek。
- `keyframe_start`：设置回到中性时，原样复制直接从预测目标之前的关键帧开始，预测用上一次的准备耗时（没有时按 1 秒）加 1 秒起播。

续播位置因此落在关键帧上，偏差上限 3 秒。所选关键帧离目标更远时改用 Seek 并核验，或按普通方式重新准备一次。

**界面。** `media_output.file_regenerating` 表示正在等新文件，`file_settings`（`av_offset_ms`、`key_shift`）是当前文件写入的值。生效后只看 `file_applied`（`sequence`、`item_id`、`av_offset_ms`、`key_shift`）显示一次 toast：Rust 只在设置重建成功时写入，序号在本进程内单调递增。Remote 不显示这条确认。
每段文件输出的诊断 `file_restart` 记录方式（`seek`、`rebuild`、`growing_origin`、`keyframe_cut`、`keyframe_start`）、目标与起点、补偿、Seek 次数和结果（`not_needed`、`verified`、`unconfirmed`、`ignored`、`not_playing`、`request_failed`）。

接收端重新起播会短暂中断。需要实时生效时使用直播。

## 合成投屏（L2，连续流）

电视画面为“完整合成”或“视频和合成过场”时，接收端整场只收到一个直播地址，之后没有别的控制命令。歌曲、暂停画面和切歌画面都由 Host 生成，拼成一条连续的 MPEG-TS，相当于镜像播放器此刻的画面。
Host 的操作在“生成领先量 2.5 秒加电视缓冲”之后出现在电视上。

### 连续流里的画面

- **歌曲**：按比例缩放进固定的会话画面，加黑边，叠加新点歌提示（左上）和操作反馈卡片（右侧）。
- **暂停**：定格在暂停处，只显示 2 秒的暂停操作卡，声音静音。继续后从定格处接着放。
- **换歌**：先切到下一首的第一帧，“即将播放”画面用 0.5 秒淡入，倒计时按 Host 的换歌间隔进行，到 0 后停留 0.5 秒，然后歌曲开始，画面在歌曲上方用 0.5 秒淡出。两首歌之间共为间隔加 1 秒。淡入期间剩余时间也包含这 0.5 秒，所以 5 秒的间隔先显示 6s。间隔为 0 时直接切歌。
  - 当前歌曲变成另一首都会倒计时，包括手动切歌和空队列后的第一首。投屏开始时已在播放的歌曲、延后当前歌曲后接上的歌曲除外。
  - 下一首还没缓存好时先显示它的缓存画面，就绪后才倒计时。
  - 画面四边各留 7%，按高度列出放得下的后续歌曲，最多 8 首。两行的歌名会把那一行撑高，放不下的整行不显示。
  - 自然结束时，画面之后才推进 Host 的队列，因为 Host 领先电视数秒。下一首在生成首个可播放关键帧后才记为开始。
  - 倒计时到 0 后最多用 1 秒领先量等待换歌写盘。磁盘更慢时停在 0，写盘完成后立即开始。
- **等待**：没有当前歌曲时显示“暂无歌曲”，当前歌曲还在缓存时显示缓存明细和进度，就绪后自动开始。
- **播放失败**：歌曲文件无法读取或解码时画面变黑，底部显示 3 秒“副屏视频加载失败。”，然后切到下一首。HEVC／AV1 返回 `cast_media_unsupported_codec`，投屏不中断。
  视频管线自身失败不代表歌曲有问题：先从中断位置重试同一首，再次失败才跳过。连续播放满 30 秒算已恢复。连续三个片段失败则停止合成，改用纯媒体。只有歌曲或定格真正生成内容才清零计数，所以设备完全不能解码时最多跳过两首。

暂停、跳转、下一首、变调、延迟、音量和换轨都只改变生成内容，不向电视发送 Pause、Seek 或新地址。电视遥控器上的暂停会让 Host 也暂停，随后让电视继续读取定格画面。
换轨仍是同一首歌，在已打开的两条音轨之间切换不切断片段。换歌后，新歌在电视上出现之前位置为 0，此时关闭输出或改用纯媒体都从新歌开头继续。

### 状态、写盘与线程

生成线程从不等待 AppState 锁，因为一次提交在写盘完成前都持有它，而接收端只播放已送出的内容（`cast_session/show/host.rs`）。

- 生成线程依据最近一次读到的状态副本工作，平时约 250 ms 读一次，锁被占用时沿用旧副本。操作在读到包含该改动的副本后生效。
- 开始、结束和自动换歌的提交由每场投屏的一个线程按顺序执行，队列最多三项，拿到锁后重新核对投屏代次和 `program_epoch`。等待写盘期间用户按了下一首，队列只前进一次。提交失败时停止合成并报告存储错误。
- 能否继续发送只看不加锁的 `Authority` 标志。取消、替换、断开、重置和退出后立即停止，已生成但未送出的内容作废。
- 副本带着当前歌曲文件的读者租约。歌曲或缓存已变化时旧副本不能再打开文件。投屏结束时未提交的项作废，等正在写盘的一次提交完成后回收线程和租约。

### 拼接与编码

- 每个片段（歌曲、定格、卡片）是一次 L2 生成。`cast_session/splice.rs` 把片段的 PCR/PTS/DTS 整体平移到会话时钟，下一片段首个 AAC 帧紧接上一片段已送出的音频末端，不送出倒退的 PCR。每个片段以带参数集的关键帧开头，切换只在包之间生效。
- 先发覆盖视频呈现时刻的音频，再发该画面。取消定格或卡片时继续送出静音，直到覆盖最后一帧的显示区间。
- 会话画面的尺寸在整场内固定（“视频和合成过场”除外，见“歌曲原样通过合成流”）。发布后的片段沿用同一编码器，并核对 H.264 档次和级别：档次不同或级别更高时拒绝输出。
- 码率设置只是视频目标，另有 AAC 和 TS 封装开销。交给直播缓冲区前去掉空包，实际带宽随内容变化。

编码器：

| 平台 | 合成路径 |
| --- | --- |
| Android | MediaCodec 解码到纹理，GLES 画视频和覆盖层，MediaCodec 编码，画面不经过 CPU。定格和卡片走同一条管线 |
| Windows | companion 解码与合成，`h264_mf`（先硬件，再系统软件编码器） |
| macOS、iOS | companion 解码与合成，VideoToolbox H.264 |
| Linux | companion，软件 MPEG-2 |

H.264 为 1920×1080，默认 8 Mbps。没有可用的 H.264 编码器且接收端未明确排除 MPEG-2 时，改用 1280×720 的软件 MPEG-2，7.5 Mbps，`pipeline_reason` 为 `h264_encoder_unavailable`。
源视频最大 4096×2304，`BmL2Request.source` 选择 `PLAY`、`HOLD` 或 `BLANK`。

- 帧率上限默认 30，可选 60。歌曲按源帧率，高于上限时减半；定格和卡片始终为 30。上限为 60 时片段级别最高可到 4.2。
- `BILIKARA_CAST_MF_NV12=on` 时 Windows 先以 NV12 打开硬件编码器。FFmpeg 只接受输入格式完全一致的编码器，默认的 I420 会让只列出 NV12 的硬件编码器协商失败，由系统软件编码器接替。默认关闭，因为没有真机结果，而且 FFmpeg 会无期限等待硬件编码器的事件，驱动不再响应时取消和 5 秒期限都不能中断。

### 与 Audience 页面一致

Audience 页面和播放器全屏是 L2 画面的参考。`cast_session/overlay/` 用 CPU 绘制预乘 RGBA：`theme.rs` 是三种主题的颜色，`stage.rs` 是布局，`motion.rs` 是入退场，`paint.rs` 是形状、阴影和文字，`han.rs` 是汉字字形。
布局等于 Audience 页面在 1280×720 视口中的结果，再按输出高度缩放，所以 1080p 和 720p 看起来一样大。

与页面不同的地方：

- 不显示封面。
- Android 正式包没有背景模糊：GLES 2 级别不绘制 `BmPanel`，面板只有半透明底色。
- 字体固定使用随包的思源黑体，缺字时才用系统字体。西文字距和很长的日文标题末尾会有少量偏差。
- Android 的整屏切换不淡入淡出，背后是黑色而不是下一首的第一帧；Skia 级别除外。
- 歌曲无法播放时 3 秒后跳到下一首，页面则停在原处。

汉字字形跟随界面语言：中文和英文界面用中文字形，日文界面用日文字形。动画按输出时间采样，不看墙上时钟，相同输入得到相同字节。Host 设置了减少动态效果时直接切换。`BILIKARA_CAST_MOTION=off` 关闭动画，只用于对照。

背景模糊由合成器绘制：覆盖层交出面板的位置、圆角、模糊半径、饱和度和不透明度（`BmPanel`），系统内存路径在 `media-libav/composite_blur.h`。重叠或伸出画面的面板不模糊。

颜色和尺寸由 `tests/fixtures/cast_stage.json` 约束：`tests/cast_stage_browser.test.mjs` 从真实页面读取，Rust 单测 `the_stage_matches_the_audience_page` 核对渲染端。改动页面后用 `CAST_STAGE_UPDATE=1` 重写该文件，再同步 `theme.rs` 和 `stage.rs`。

重新出对照图时，用忽略的单测 `stage_pictures_for_the_page_comparison` 写出渲染端图像，输入格式见该用例的说明，页面侧用同一份 `publishCastOverlay` 输出和同一节目时间截图。它是手工工具，只在 `--features native-host,stage-pictures` 时编译。模拟环境的对照不能代替真实电视上的观感。

### 覆盖层接口

Host 页面在合成投屏期间 `POST /api/cast/overlay`，只在内容变化时发送。时间为纪元毫秒，最多比当前晚 60 秒。未知字段或取值、控制字符、超长时返回 400。未带的 `labels`、`theme`、`language`、`motion` 保持上次的值。

| 字段 | 内容 |
| --- | --- |
| `status` | 当前未就绪歌曲的 `item`、`detail`（可多行，1200 字）和 `progress`（0–100） |
| `toast` | `key`（200 字）、`label`（40 字）、`title`（300 字）、`expires_at` |
| `feedback` | 最多两项：`key`、`kind`、`label`、`value`（40 字）、`expires_at`。`kind` 与页面的操作类别相同 |
| `labels` | `next`、`later`、`later_empty`、`total`、`countdown`、`untitled`、`empty`、`broken`、`pending`、`caching`、`cache_failed`。`later_empty` 80 字，其余 40 字，`{n}`、`{count}` 为占位符。未下发时用中文默认值 |
| `theme`、`language`、`motion` | `light`／`dark`／`blue`，`zh`／`en`／`ja`，布尔值 |

倒计时在 companion 上逐帧重画圆环所在的小矩形，在 Android 上按时间选用预先发送的矩形。

### 回退与切换

以下情况自动改用纯媒体，原因写入 `composite_reason`，帮助和设备行显示说明，点“重试”或重新连接会再次尝试：

- `composite_unavailable`：本机没有可用的视频编码器；`l1_unavailable`：缺少 L1 音频处理。
- `receiver_rejected`：电视拒绝了直播地址；`receiver_live_unsupported`：20 秒内电视既未播放也未读取数据，或在播放前连续报告停止；`receiver_tested`：上次测试没有显示合成画面。
- `composite_encoder_failed`、`composite_resources`、`composite_timeout`、`composite_gpu`：组件初始化或参数不符、编解码器被占用、限时内没有输出、图形上下文丢失。候选用尽后才出现。
- `composite_overload`：生成进度落后会话时钟 2 秒以上，且 10 秒内没有追近。

帧率上限为 60 时先改用 30 帧。已播放后电视连续三次报告停止时重新下发一次同一地址，仍失败则按接收端不可达处理。

纯媒体与合成可在连接中随时切换，保持同一个连接和纯 K 登记，从当前位置继续。电视拒绝直播启动时暂停输出并保留连接，提示改用“整首”。

**状态**：`media_output` 的 `picture`、`composite_encoder`（`android_mediacodec`、`media_foundation_hardware`、`media_foundation_software`、`videotoolbox`、`mpeg2_software`；首段报告实际编码器前为计划值 `companion_h264`／`companion_mpeg2`）、`composite_reason` 和 `receiver_capabilities`。

**播放位置**：Host 显示电视此刻应当播放到的位置，离开合成投屏时也从这里继续。电视的 RelTime 可信时用它计算落后时间：正在播放同一地址，至少 4 秒内与会话时钟同步推进、偏差不超过 1.5 秒，且落后不超过 10 秒，取最近 8 次中最小的一次。不可信时假定电视缓冲 1 秒，这个假定没有用真实电视核对过。

合成投屏不等首次写出正文就起钟，也不按最后一次回复冻结位置。电视晚取流时可能漏掉开头；整机断网时，判定失联前会话时钟仍会推进，交还位置可能偏前。后者按代码推断，没有实测。

### 歌曲原样通过合成流

连续流里的歌曲可以不解码：H.264 画面按访问单元原样复制，只有声音经过 L1。时钟、暂停、跳转、切歌和诊断与合成相同。规则在 `cast_session/show/passing.rs`，复制来自 companion 的 `bm_copy_*`。

| 电视画面 | 哪些歌原样通过 | 何时合成 |
| --- | --- | --- |
| 视频和合成过场 | 所有能直播的 H.264 歌曲。测试发现电视换尺寸后没有画面时，只有与合成画面同尺寸的歌 | 切歌、暂停和等待；从两个关键帧之间开始时，合成到下一个关键帧 |
| 完整合成 | 只在测试确认电视能跟上中途变化后启用，并且歌曲与合成画面同尺寸、8 位有限范围、没有旋转、档次为 Baseline／Main／High、级别不高于 4.1（上限 60 帧时为 4.2） | 除上述情况外，还有提示或整屏画面在屏幕上时 |

- “视频和合成过场”的卡片采用下一首歌的尺寸，其他形状用平台标准尺寸，所以每两首歌之间最多变一次尺寸。歌曲中间没有提示。没有 H.264 编码器时返回 `composite_unavailable`。
- **复制到合成**：在当前最新画面之前没有缺图的位置切换。先打开合成器并取到第一帧，失败就继续原样播放，20 秒内不再尝试。
- **合成到复制**：只在歌曲的关键帧切回。提示在切回前 1 秒内仍需要时，companion 延长到下一个关键帧，平台合成器到点后重新打开。
- **离开歌曲**时，先送完最新画面之前缺的几帧。合成的画面也减去歌曲自己的重排时间，所以切换前后 DTS 连续递增，PTS 不变。
- 复制的歌曲不受 4 秒关键帧间隔限制，每个关键帧带 SPS／PPS。HEVC 和 AV1 不能播放。
- 诊断 `composite_pipeline` 的 `passed_segments`、`passed_pictures` 是原样发送的部分，`composed_parts`、`composed_pictures` 是其中改为合成的部分。`not_passed` 按原因统计整段合成的歌曲：`codec`、`size`、`format` 和 `broke`（原样复制中途出错，从出错处改为合成）。

Linux 没有随包的 H.264 编码器，两种画面都不会原样通过。测试 `songs pass through a composited stream unchanged` 用测试专用的编码器核对每个原样画面与片源逐字节相同。真实电视能否跟上参数和尺寸变化只能用兼容性测试确认。

### 接收端能力

连接后 `media_output.receiver_capabilities` 汇总 GetProtocolInfo 声明和兼容性测试结论，值为 `yes`、`no` 或 `unknown`。电视未返回协议列表或含通配符时为 `unknown`，不算缺少。

| 键 | 含义 |
| --- | --- |
| `declared.ts` | 声明了 MPEG-TS（`video/mp2t`、`video/vnd.dlna.mpeg-tts`、无档次的 `video/mpeg`，或 `MPEG_TS*`／`AVC_TS*` 档次）；`MPEG_PS*` 不算 |
| `declared.h264`、`declared.mpeg2` | TS 中的 H.264（`AVC_TS*` 或无档次）、MPEG-2（`MPEG_TS*` 或无档次） |
| `declared.mp4` | 声明了 `video/mp4` |
| `declared.live` | 测试学到直播可用、只能文件或未测试 |
| `composited_codec` | 已启动时为当前编码，否则为平台预估（`h264` 或 `mpeg2`） |
| `missing.pure`、`missing.composited` | 声明为 `no` 的必需项（纯媒体需要 `ts`；合成需要 `ts`、`composited_codec` 和 `live`） |

### GPU 合成（companion，默认关闭）

companion 平台（Windows、macOS、iOS）可以让 GPU 解码、合成并直接交给编码器。解码器、合成器和编码器输入分开选择，哪一部分不可用就只换哪一部分，最后才由 CPU 合成。
公共部分在 `composite.c`，每个平台一个后端文件，接口为 `media-libav/composite_gpu.h`：macOS 和 iOS 用 `composite_metal.m`，Windows 用 `composite_d3d11.c`。
Android 已经用 GLES 直接共用纹理，不使用这条路径。Linux 保持软件路径，它也是其他平台的对照基准。

| 级别 | 解码 | 合成 | 编码器输入 | 每帧的整帧传输 |
| --- | --- | --- | --- | --- |
| 1 `gpu_full` | 硬件 | GPU | 纹理 | 无 |
| 2 `gpu_readback` | 硬件 | GPU | 读回内存（NV12），硬件编码器 | 读回一次 |
| 3 `gpu_upload` | 软件 | 上传后 GPU | 纹理 | 上传一次（先交织色度） |
| 4 `gpu_compose` | 软件 | 上传后 GPU | 读回内存，硬件编码器 | 上传和读回各一次 |
| 5 `cpu_hw_encode` | 软件 | CPU | 内存，硬件编码器优先，没有时用系统软件编码器 | 见“帧契约与复制计数” |
| 6 `cpu_sw_encode` | 软件 | CPU | 内存，只用软件编码器 | 同上 |

`rust/src/composite_ladder.rs` 是纯函数，由当前级别、失败原因和已走过的步骤得出下一级。companion 只执行请求的级别并说明哪一部分失败。

| 原因 | 处理 |
| --- | --- |
| `unavailable`：没有可用的图形设备 | 5 |
| `decoder`：硬件解码器或设备不接受片源 | 1 → 3；2 → 5 |
| `encoder_texture`：编码器从未接受纹理 | 1 → 2；3 → 5 |
| `device_lost`、`resources`、`device_timeout`（单帧 500 ms 内没有完成） | 每次输出在原级别重建设备一次，再次发生转 5 |
| `encoder_failed`、`encoder_stalled`：编码器出过错或 5 秒不收画面 | 1 → 2，3 → 5，2、4、5 → 6 |
| `encoder_refused`：没有能打开的硬件编码器 | 2、4 → 5 |
| `parameters`：与已发布的档次不符 | 1 至 4 → 5 |
| `encoder_memory_input`、`no_hardware_encoder` | 5；6 |

- 第 4 级只有在本机测得不慢于第 5 级时才值得使用。没有这项测量，所以跳过它，只能用 `BILIKARA_CAST_GPU_LEVEL` 指定。
- 离开第 1 至 4 级之前，机器上有第二块硬件显卡时先在它上面试一次同一级别，一次输出只试一次。成功时本进程以后的输出也从它开始。
- 已发布的流不换编码器：原定转 6 的情形改为 5。第 5 级再失败时按失败歌曲处理。
- 一次输出内只降不升。之后的输出不高于本进程最近一次成功的级别，直到 Host 重启。
- 每级真正编出第一帧才算成功。一次开始最多 7 次尝试，满 4 秒后不再尝试 GPU 组合。数据送出之后的降级从当前位置继续，不占用这首歌的重试次数。片源错误只由软件解码认定。
- 只处理播放中的 H.264 输出，片源为 8 位 4:2:0。定格和卡片在系统内存合成，所以开启时硬件编码器同时允许接收 NV12。

开关：`BILIKARA_CAST_GPU=on` 开启，`off` 关闭且始终优先。未设置时取编译期默认值，构建时设置 `BILIKARA_CAST_GPU_DEFAULT=on` 才为开启，只供测试包使用，见 [CI](ci.md)。Rust 每次输出读取一次并放进请求，companion 不读环境变量。正式包不得默认开启。

**D3D11**：解码、合成和编码共用一个设备，功能级别 10.0 以上。编码器在另一块显卡上时会拒收纹理，换第二块显卡正是为此。NV12 能否读写以实际建立纹理为准。Microsoft 软件适配器不算 GPU，记为 `hardware_adapter`。缩放、色阶和覆盖层混合用整数计算，与 `composite.c` 逐样本相同；背景模糊用浮点。解码纹理每帧在 GPU 内复制一次。读回和上传由 libav 完成，其中的 `Map` 没有期限，只受 Windows 自身的显卡超时检测约束。没有在真实显卡上运行过。

**Metal**：解码和编码的像素缓冲区直接映射为纹理，`picture_gpu` 为 0。计算核重复 `composite.c` 的整数运算，改动其中一边时必须同时改动另一边。模糊用浮点，面板内最多相差 1 级。计算核由系统在首次使用时编译。没有硬件 H.264 编码的 Mac 改用 MPEG-2，这时不使用 GPU。

**纹理回收**：编码器可能在释放帧引用后仍在读取纹理，所以每帧保留一个引用，直到编码包返回。同时最多 8 张输出纹理，用满时按编码器忙处理。

**测试**：Linux 的测试 companion 用替身后端和不压缩的替身编码器检查每种降级和资源释放。macOS 在有 Metal 设备时逐样本比较两条路径，没有设备时输出 `NOT EXECUTED`，设置 `BILIKARA_TEST_REQUIRE_METAL` 后视为失败。`BILIKARA_TEST_EXPECT_LEVEL` 指定必须实际运行的级别。Windows 在 Microsoft 软件适配器上运行真实着色器，不涉及硬件解码和编码。虚拟机和替身的结果不说明真实驱动、速度或真机。

### Android 组件选择

Kotlin 只列举和执行。选择与重试规则在 `rust/src/codec_selection.rs`，执行与看门狗在 `rust-runtime/src/cast_compositor/select.rs`。

- 用实际输入轨的尺寸、帧率、档次和级别查询 `MediaCodecList`，按名称创建组件。硬件优先，未知其次，软件最后，同类保持系统顺序。声明不支持该格式的组件排在最后而不是排除，因为部分设备会少报能力。
- 去除别名、必须安全播放或隧道播放的解码器，以及不支持 Surface 输入的编码器。每侧最多 4 个候选，每个片段最多启动 6 次。
- Android 10 起读取硬件、软件和厂商标志，更早的系统为未知。名称只用来识别 Google 软件组件，不用来证明硬件。
- 拿到带参数集的真实关键帧才算启动成功：单次 4 秒，全部尝试共 8 秒。运行中 5 秒没有输出按卡死处理。
- 资源不足或上下文丢失先完全释放，再用同一组件重试一次，仍失败时先换解码器。其他失败换掉出错的一侧。出过错的组件在本次输出中排到同类之后。取消立即返回。
- 关闭最多等 3 秒。1 秒后从外部释放本会话的全部编解码器。系统编解码服务已崩溃时线程和画面缓冲留到进程结束，日志记 `cast_compositor_release_incomplete`。

### Android 覆盖层的三个级别

| `overlay_level` | 做法 | 何时使用 |
| --- | --- | --- |
| `skia` | Skia 在编码器的 GLES 上下文里直接画覆盖层，并模糊浮层背后的视频 | 只有带 Cargo 特性 `cast-skia` 的测试包，Android 8.0（API 26）起 |
| `gles2_regional` | CPU 画覆盖层，只上传变化的矩形 | 正式包的默认级别 |
| `gles2_whole` | 每次变化上传整幅，提示没有动画 | 系统拒绝局部上传之后 |

`rust/src/overlay_ladder.rs` 决定失败后的下一级。一次输出内只降不升，进程内后来的输出从降到的级别开始。失败的那一帧由下一级重画，画面不闪。`gles2_whole` 也失败时换下一组编解码器，再不行退回纯媒体。
原因有 `system_version`、`initialization`（`lacks` 写明缺少的功能）、`draw`、`gpu_context_lost` 和 `upload`。Skia 第一次丢失上下文时重建一次，第二次降级。

- 各级别共用一份画面描述：`overlay/scene.rs` 记录 `overlay/paint.rs` 的 `Canvas` 调用，每份描述都是完整的，漏掉几份也不丢内容。
- 文字、图标、圆环和整屏背景在 Skia 级别也使用 CPU 画法的像素，不能用 Skia 自己的字形：它不把笔画对齐到像素行，还按文字亮度改变覆盖率。圆角、描边、渐变、投影、位移和透明度由 Skia 绘制。
- 背景模糊遵守 `probe.h` 中 `BmPanel` 的规则，只读浮层方框内的视频像素。
- 没有提示和卡片时 Skia 不绘制。每次用完都恢复 GL 状态，否则下一帧普通绘制全黑。

`BILIKARA_CAST_SKIA=off` 在测试包里关闭 Skia，没有该特性的包设为 `on` 也无效。`BILIKARA_CAST_GPU_LEVEL=<级别>` 指定起始级别，只用于测试。构建见 [Skia test builds](ci.md#skia-test-builds)。

### 合成管线诊断

`composite_timing` 和 `composite_pipeline` 在 `diagnostics.cast.output` 与 `recent_outputs`，启动失败的输出也保留。内容有界，不逐帧记录，也不为采样等待或读回 GPU。

`composite_timing`：

| 字段 | 含义 |
| --- | --- |
| `lead_ms`、`min_lead_ms` | 已生成音频末端相对会话时钟的领先量，以及约每 500 ms 采样的最小值。不含电视缓冲，跳过起步的 2.5 秒，没有样本时为 `null` |
| `segments_finished` | 已送出音频的结束片段 |
| `last_audio_gap_us`、`total_audio_gap_us` | 最近片段和累计的 AAC 缺口，以及末帧未被音频覆盖的时长 |
| `silent_cuts`、`last_silence_fill_us`、`total_silence_fill_us` | 取消定格和卡片的次数，以及之后多送的静音 |

`composite_pipeline`：

| 字段 | 含义 |
| --- | --- |
| `decoder`、`encoder` | 实际组件名、`acceleration`（`hardware`、`software`、`unknown`）和 `evidence`。平台名称和配置成功不算硬件证据 |
| `level`、`level_steps`、`gpu_adapter` | companion 的级别、每一步的起点、终点和原因，以及显卡的 PCI 编号。没有设备时 `lacks` 写明缺少 `backend`、`device`、`hardware_adapter`、`nv12` 或 `shaders` |
| `overlay_level`、`overlay_steps` | Android 覆盖层级别和降级记录（最多 8 条），其他平台为 `null` 和空 |
| `gpu_api`、`input`、`output` | 图形接口，片源和输出的可见尺寸、帧率、像素格式、矩阵与范围、尚未应用的旋转。`stored` 只在底层资源比可见画面大时出现 |
| `frame_storage`、`frame_readable`、`frame_reusable` | 见下节 |
| `frame_faults` | 违反帧契约的次数，正常为空：`stale`、`time_reversed`、`geometry`、`not_upright`。只计数，不中断播放 |
| `newest_decoded_us`、`newest_sent_us` | 最新解码画面和最新送编码画面的片源时间 |
| `milestones` | 相对规划时刻的毫秒数：配置、首个解码帧、首个合成帧、首个关键帧、地址发布、请求停止、释放完成。电视首次拉流见 `first_get_ms`，用户确认见 `user_answers`，三者互不替代 |
| `timings` | 各阶段的样本数、P50、P95、P99 和最大值（微秒）。前 30 帧计入 `startup`，其余为 `steady`。分位数最多偏高 25% |
| `encoded_fps_milli`、`audio_minus_video_*` | 实际编码帧率，以及音画时间差的范围 |
| `counters`、`counters.copies` | 输出帧、降帧、丢帧、重复帧、定格帧、编码队列峰值和像素数；复制见下节 |
| `system_copies` | 只有随包软件碰过画面时为 `none`，用到系统编解码器时为 `unknown`，不能据此称为零拷贝 |
| `attempts`、`failures` | 各次启动的组件、结果和释放耗时，以及片段失败的类别、出错一侧和处理方式（`retry`、`skip`、`stop`）。各保留 12 条 |

未测量的值为 `null`。`submit` 在 Android 是把画面交给编码器时 CPU 被阻塞的时间，在 companion 是转成 NV12 的时间。编码耗时包含编码器自身延迟。`BILIKARA_CAST_PIPELINE_TIMING=off` 停止计时，只用于对照。

### 帧契约与复制计数

画面在解码、合成、编码之间的约定在 `rust-runtime/src/experimental_libav/live_audio/frame.rs`，companion 的对应结构是 `probe.h` 的 `BmFrame`。它包含片段代次、时间、存储位置、像素格式、矩阵、范围、尺寸、可见区域和旋转。未知就是未知，不填默认值。

| 存储 | 拥有者 | 何时可读 | 何时可再写 |
| --- | --- | --- | --- |
| `cpu_planes`（companion） | `AVFrame` 的缓冲引用 | 产生它的调用返回 | 最后一个引用释放；等不到就先整帧复制 |
| `surface_texture`（Android） | Surface 的缓冲队列 | `updateTexImage` 之后 | 下一次 `updateTexImage` |
| `cv_pixel_buffer`（Apple） | `AVFrame` 的缓冲引用 | 解码回调返回；合成结果等命令缓冲完成 | 该帧编码包返回之后 |
| `d3d11_texture`（Windows） | `AVFrame` 的缓冲引用（纹理和数组下标） | 同一设备上下文按提交顺序；合成结果等 GPU 完成 | 该帧编码包返回之后 |

新增硬件路径时增加存储种类和取值，不改结构。已知限制：companion 路径不应用片源的旋转标记，这类视频会横着播放并记为 `not_upright`，Android 会转正。片源没有标记矩阵时，高度 600 以上按 BT.709，否则按 BT.601。

`counters.copies` 只计本应用和随包 libav 的显式复制，每类给出次数和字节。缩放、颜色转换和混合是计算，不算复制。

| `copies` | companion | Android |
| --- | --- | --- |
| `picture` | 往解码器仍在引用的画面上混合前复制整帧；定格和卡片每次覆盖层变化一次。编码器收 NV12 时每次合成另有一次色度交织，只计色度字节 | 0 |
| `picture_upload`、`picture_readback`、`picture_gpu` | CPU 级别为 `null`。GPU 级别上，软件解码的画面每张上传一次，每个输出帧读回一次，GPU 内复制由后端计数，没有发生的为 0 | 0 |
| `encoder_input` | VideoToolbox 每帧一次；Media Foundation 每帧至少一次；MPEG-2 和编码器直接读取纹理时为 `null` | `null`，由系统决定 |
| `overlay` | Rust 图层到 companion 缓冲，只计实际写入的矩形 | 变化的矩形拼接、JNI 数组、直接缓冲各一次，首个编码帧之前另保留一份整幅 |
| `overlay_upload` | CPU 级别为 `null`，GPU 级别计变化矩形 | 每个上传的矩形。Skia 级别不计入 |
| `encoded` | 只在关键帧缺少参数集、需要拼接时 | 取出、打包和 JNI 传递 |

覆盖层按提示、操作卡、整屏卡片及背景分层缓存像素（`cast_session/overlay/layers.rs`）。内容不变的层不重画，只转换和混合变化的矩形，矩形按 2×2 色度对齐且互不重叠。
Android 用同一组矩形，纹理只分配一次。每次更新都以前一次为基础，所以最多只有一次在等待绘制：先用 `recallOverlay` 收回尚未画出的更新，再合并重发。
`BILIKARA_CAST_LAYERS=off` 恢复整幅转换和整幅上传，用于对照。

### 采集基线

Linux、Windows、macOS 的 companion 路径：

```sh
BILIKARA_TEST_CAST_COMPANION=<测试 companion> \
BILIKARA_BASELINE_VIDEO=<视频> BILIKARA_BASELINE_AUDIO=<音频> \
BILIKARA_BASELINE_SIZE=1280x720 BILIKARA_BASELINE_SECONDS=20 \
cargo test --release --manifest-path rust-runtime/Cargo.toml --features native-host --lib -- \
  --ignored --exact --nocapture \
  native_host::cast_session::show::tests::pipeline_facts_describe_a_real_transcode_without_changing_it
```

每行 `BASELINE` 是一份 JSON，依次为无提示、单提示、三提示、数值持续变化和提示入退场。对照时固定机器、片源、尺寸和构建方式。Android 从正常投屏的诊断报告取同一组字段。

### 长时间与高频操作

由手动脚本完成，不进 CI。需要 `BILIKARA_TEST_LIBAV_COMPANION`：

```sh
node tests/run_cast_l2_endurance.mjs --scenario continuous --minutes 30 --output <目录>
node tests/run_cast_l2_endurance.mjs --scenario operations --rounds 20 --output <目录>
node tests/run_cast_l2_endurance.mjs --scenario switching --rounds 10 --output <目录>
```

可加 `--slow-disk 200-1600`（每次写盘同步耗时的毫秒数）、`--picture transitions`（视频和合成过场）、`--picture passing`（测试过的电视上的完整合成）和 `--frames 60`。后三项需要 `ffmpeg` 命令代替平台的 H.264 编码器。

真实 Host 通过 HTTP 接受 Host 页面、Remote 和模拟电视的操作。片源画面写有歌曲号和帧号，声音写有歌曲、源时间、变调和音轨，所以脚本从解码后的码流判断断流、音画偏差、重复播放和切换位置，不依赖 Host 自报的位置。
`report.json` 是结论，`samples.jsonl` 每 5 秒记录内存、线程、文件描述符、磁盘和领先量，`--analyze <目录>` 可重新分析。

模拟接收端和本机 MPEG-2 的结果不是电视兼容性证据。电视是否接受 MPEG-2 TS、长时间连续流和片段边界的时间戳跳变，以及硬件编码器的码率控制，都需要真机验证。

## 兼容性测试

设备行上的「兼容性测试」（代码和报告里叫 self-test）依次播放几段画面，问用户看到了什么，把结论写入设备选项，并生成脱敏报告。快照有 `cast.self_test` 时才提供。
`POST /api/cast/self-test/start` 只接受 `{generation, device_key}`，代次不符返回 `cast_self_test_stale`。`device_key` 为空时由服务端自动发现，正好发现一台才采用。
测试与检测本机、连接、纯 K 准备和待处理的投屏互斥。

没有第二个纯 K 输入：凭据只来自 `/api/purek/prepare` 已准备的房间，并且只用于描述地址相同的设备。不匹配时按普通 DLNA 测试，并在快照 `self_test.purek_room_unmatched`、报告和弹窗中提示。

| 阶段 | 内容 |
| --- | --- |
| S0 环境 | 平台、网卡与出口地址类别、是否同一 /24、Windows 网络类型、VPN/TUN、Android 网络事实、companion 能力、样片 B 校验；只记录 |
| S1 授权前发现 | 15 秒；已选定设备且没有纯 K 凭据时 4 秒。记录设备数量、厂商类别和目标是否在列 |
| S2 纯 K 解析和路由 | 二维码字段是否存在（不记值）、地址类别、出口路由 |
| S3 纯 K 登记 | 授权前后的描述、登记的 HTTP 状态和 Fault 码、UDN 是否相同、服务是否变化，再发现 5 秒。KTV 房台登记失败时继续，标为未登记试播；家用码登记失败时测试结束 |
| S4 能力 | GetProtocolInfo、GetTransportInfo 和服务是否存在；失败只记录 |
| S5 媒体预检 | 合成的数字画面及合成速度，样片 A（由缓存歌曲合流）与随包样片 B 的编码参数和校验 |
| S6 播放 | 依次播放下表各项，每项 20 秒，15 秒后提问，60 秒内未回答记为未回答 |
| S7 收尾 | 停止；按用户选择继续投屏或撤销登记；写回结论；生成报告。取消时也执行 |

S6 的顺序。歌曲一旦有画面也有声音，后面的都记为 `not_needed`，所以通常只问两次：

| 项 | 内容 | 用途 |
| --- | --- | --- |
| `composited` | 直播，现场合成的两段画面：1080p 上的大号“1”，换成 720p 的“2” | 电视能不能放 L2，中途换尺寸后是否还有画面 |
| `live_a` | 直播，缓存歌曲 | 普通投屏的默认方式 |
| `file_a`、`file_mp4_a` | 文件 TS、faststart MP4，同一首歌 | 直播不行时的退路 |
| `live_b`、`file_b` | 样片 B | 这首歌怎样都放不了时，区分是歌还是电视 |

- 数字画面取自一首已缓存歌曲的中段，每段 6 秒。没有合适的歌曲时是黑底、没有声音，此时不问声音。它走完整的 L2 编码路径，因此同时测出本机速度 `environment.machine.speed_milli`（媒体时长与耗时之比，千分数）。黑底画面测出的速度只在太慢时才采用。第二段做不出来时只问“1”，换尺寸没有结论。
- 只有媒体确实送到接收端、用户说没有画面或声音，或者接收端自己拒绝（SOAP 错误、`CurrentTransportStatus` 为 `ERROR_OCCURRED`），才算“放不了”。没有拉流可能是防火墙，不下结论。规则在 `rust/src/cast_capability.rs` 和 `dlna/diagnostics/output.rs`，结论在报告的 `cast_self_test.receiver`。
- 自动交付方式优先直播，文件也能放不是改用文件的理由。
- 报告在交接前冻结（`finished_at`），经 `/api/cast/self-test/report` 读取、`/download` 下载。Android 可通过系统分享发送，iOS 可保存到「文件」或分享。
- 继续投屏时 `cast.room` 改为实际接管的设备；准备好的房间正是该设备时保留其凭据。

**`retain_room`。** 界面的顺序是准备、`/api/cast/disconnect`、开始。`retain_room:true` 让普通会话照常被替换、登记照常撤销并等待完成，只保留已授权的纯 K 凭据供重新登记。已连接的纯 K 房间主动断开时也可以保留，供再次连接。
尚未完成交接的 Remote 协助候选（含恢复候选）在断开推进房间代次前按原归属清理，不因保留参数残留。普通 DLNA 描述地址不保留，非布尔值按无效请求拒绝。

**样片 B** 是合成测试片（[来源说明](../resources/cast-samples/SOURCE.md)）。桌面随包资源目录分发，不进前端 dist；Android 作为 APK 资产；iOS 作为只读 app 资源，不写入可清理的歌曲缓存。读取时检查大小和校验和。

## 检测本机

「设置 → 投屏与耳机」的“检测本机”不需要电视或房台授权。它走真实的 Rust L1 管线，在本机或观众屏试播当前歌曲，用同一位置的“结束本机试播”返回。
只在未连接设备、本地播放、companion 和本地解码器都可用时提供。试播期间「无线投屏」开关保持关闭。

页面发送 `POST /api/player/output {"target":"native","experimental":true}`。音量、音调、音轨、定位、暂停和切歌由同一权威控制器处理，返回本地时恢复保留的 Web 媒体节点。双屏时 Host 静音，由 Audience 播放处理后的声音。

同时运行一次无接收端的链路检查（`cast_session/pipeline.rs`）：把缓存歌曲合流成文件 TS，发布到回环端点，读取首个 TS 包，并校验样片 B。通过后电脑再合成一次数字画面测速；它与试播同时进行，所以速度偏保守。手机不合成，`machine` 是芯片名称和系统给出的编码能力。
结果在 `cast.pipeline_result`，失败码为 `cast_backend_unavailable`（没有投屏合流）、`cast_no_media`（没有缓存歌曲）或 `cast_sample_not_integrated`。

本机预览的边界：

- `/api/player/output-preview` 返回当前 generation、period 和私有 HLS 地址，反馈必须绑定当前 generation。`/media/native-output/` 同样要求 Host 身份。URI 不进入公共 SSE、Remote 状态或持久化。
- 每个 Host 生命周期保留一个有界预览会话：最多 6 段、16 MiB，并发响应最多 8 个。暂停、定位和切歌以 discontinuity 换段。旧运行不能向新运行写入，其播放列表和结束反馈失效。Host 退出会取消等待中的响应。
- 仅 producer EOF 不能推进队列。播放列表写入 ENDLIST 后，当前 generation 实际播完才推进。
- Safari／WKWebView 使用系统 HLS；其他浏览器有 AVC/AAC MSE 时使用随包 hls.js，不按 WebView 版本或 UA 排除；没有原生 HLS 的 WebKit 移植不可用，保留 Web 播放。向接收端投屏不依赖浏览器的预览能力。
- 管线或解码错误先发生时，之后的预览失联不会覆盖它。明确重试创建新运行后才清除。

## 诊断

`GET /api/cast/report`、“复制诊断报告”和诊断 ZIP 都使用同一份分阶段轨迹（`rust-runtime/src/dlna/diagnostics/`）。完整字段、上限和脱敏规则见 [`diagnostics/README.md`](../rust-runtime/src/dlna/diagnostics/README.md)。

- 失败阶段区分媒体准备、控制命令、电视未拉流、拉流被拒绝或中断、已写入但未确认播放、播放随后停止。“已写入”只表示数据进入本机套接字。`delivery.first_get_written` 同样只表示已向该代次的 GET 写出媒体字节。
- `recent_outputs` 保留最近 32 段输出：交付方式和选择原因、视频参数、进入和结束原因（`entered_by`、`ended_by`）、最后 16 次轮询、32 次曲终判定、`file_restart`、`live_consumption` 和 `live_pause`。纯媒体的帧率与码率按视频轨平均值记录，合成画面记录所选编码计划。
- `transition` 保留从 Stop 到首次有效 GET 的最近 64 次传输状态。Play 成功后单独读取一次 GetMediaInfo，`uri_check` 只记录 URI 是否相等、主机是否相同及路径类型；`different` 也可能只是转义差异。
- `eof_gap` 从自然结束开始记录接收端状态，最多 16 条，不参与监测、重试或推进队列。
- “电视卡顿、黑屏或没有声音？”写入 `session_evidence.problem_marks`，保留最近 32 个会话相对时间、输出 ID 和播放代次。
- `lifecycle.platform` 提供 Android Activity、服务状态、请求和已应用模式、停止原因与锁状态。

诊断 ZIP 只在 `diagnostics.cast.json` 里写一次类型化投屏报告。`runtime-state.json` 的 `diagnostics.purek`、`diagnostics.cast`（以及相同时的 `diagnostics.cast_self_test`）是 `{"exported_as":"diagnostics.cast.json#/diagnostics/cast"}` 这样的引用。其他未类型化的数据按通用敏感键规则整段隐藏。

轨迹不包含接收端或本机地址、流 URL 与能力令牌、房间标识、二维码内容、授权链接、Cookie、凭据、HTTP 正文或 SOAP 负载。设备 key、UDN 摘要和未知服务用随机密钥的 HMAC 重新散列，设备名称只给摘要和长度，品牌按白名单归类。

### Host 网络诊断

在 Host「设置 → 高级与系统维护」打开「网络诊断」后，右上角显示实时速率，点击可查看时延和超时情况。手机只在播放页显示。
开关默认关闭，保存在 `native-preferences.json`。测量只在内存里，关闭即清空。

- 箭头以 Host 为准。Remote 汇总已授权设备的 HTTP 正文、SSE、耳机原唱垫音和公网 DataChannel。投放统计媒体套接字读写，以及 UPnP 描述和 SOAP 正文。下载统计原生缓存读取和 aria2c 报告的字节。各类处于不同协议层，不宜相加后与网卡流量对照。
- 接收端 RTT 包含接收端响应和 Host 处理时间，取最近最多 10 次查询的中位数。播放中约每 2 秒查询一次，已连接但空闲时可点“重新检查”。SOAP 错误回复也算完成了一次往返。超过 45 秒无样本或切换连接后显示不可用。超时率不是丢包率，不能单凭它判定掉线原因。
- 至少 3 次样本后，RTT 中位数达到 250 ms，或至少 2 次超时且比例达到 20%，出现可关闭的建议。
- 开启耳机原唱垫音的局域网 Remote 随校时请求附带上一次 RTT，90 秒后过期。

## 网络与隐私边界

- 所有网络 XML（设备描述、SSDP、授权 SOAP／Fault、能力查询与媒体控制回复）只经过 `rust/src/dlna_policy.rs` 的 `bounded_xml`：描述 1 MiB、SOAP 64 KiB、SSDP 16 KiB，嵌套 64 层，节点 8192。拒绝 DTD、无法安全识别的标签和引号内的 `<`。超限返回结构化错误，不截断后继续解析，也不回显原始 XML。
- 描述地址和二维码地址只接受局域网 IPv4，公网 IPv4 一律拒绝，具体范围见“扫码与 Remote 协助”和“接口”。不跟随 HTTP 重定向，URL 不得含凭据。
- 纯 K 登记前后只比较 UDN。授权后服务列表变化是预期情况，以授权后的描述为准。健康检查容忍暂时失败，连续五次失败或 UDN 改变才释放，近期有实际交付时延长容忍。SSDP 代公告尽力而为，失败不撤销登记。取消、断开、generation 替换和取消测试都等待撤销（`Enable=0`）完成，不依赖 Drop。
- 设备地址、控制地址、UDN、二维码内容、Token、授权链接、流 URL 和原始协议响应不进入公共状态、日志、诊断导出、验证记录或截图。型号、固件和脱敏的网络拓扑可记录，不要附带门店名称、房间编号或无关局域网地址。

## 平台说明

- **companion**：Android、iOS 和桌面使用同一套 libav／Signalsmith 源码、ABI 准入和能力报告。缺失、加载失败或协商失败只让投屏与 libav 媒体能力不可用（`cast_backend_unavailable`），Host 照常启动。
- **Android**：只从系统提供的 `nativeLibraryDir` 加载。构建、16 KB 对齐、源码包和样片开关见 [Android libav](android-libav.md)，前台服务、Wi-Fi／多播锁和热状态见 [Android Host](android-host-beta.md)。
- **iOS**：标准 ARM64 设备构建嵌入投屏 framework，Host 只从 app 内的可信路径加载，见[构建检查](../media-libav/REBUILD.md#ios-cast-companion-artifact-check)。检测本机使用同一 framework。标准签名没有组播权限，SSDP 可能发现不到设备，此时可手动输入描述地址或扫描纯 K 二维码，仍需局域网权限。系统挂起 App 时直播数据的生产也会中断。发现权限、锁屏和设备验收见 [iOS Host](ios-host.md)。
- 软件编码与 DSP 的 CPU、发热、耗电和后台行为需要真机对照，不能由桌面或交叉编译结果推断。

## 验证

在仓库根目录执行。先用当前平台已准备的 libav prefix 构建产品和测试 companion：

```sh
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- \
  libav-companion --prefix /absolute/prefix --out /absolute/owned-companion --test
export BILIKARA_TEST_LIBAV_COMPANION=/absolute/owned-companion/libbilikara_media_libav.so
export BILIKARA_TEST_CAST_COMPANION=/absolute/owned-companion/libbilikara_media_libav_test.so
```

macOS 和 Windows 使用当前平台的 dylib／DLL 绝对路径，Windows 另把 prefix 的 FFmpeg DLL 复制到 companion 旁。

```sh
cargo test --manifest-path rust/Cargo.toml --locked
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib dlna::
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib native_host::cast_session -- --test-threads=1
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib native_host::cast_session -- --ignored --test-threads=1
npm run test:cast-room
npm run test:media-output
npm run test:cast-ui
npm run test:cast-scan
npm run test:cast-output
npm run test:cast-l1
npm run test:cast-controller
```

- 需要 companion 的测试缺少它时必须失败，不得跳过。ignored 用例依赖进程级故障注入计数，须串行运行；CI 用 `scripts/ci_cast_session.sh` 对照完整清单 `.github/actions/desktop-checks/cast-session-companion-tests.txt`。
- 部分 DLNA 用例使用 `127.0.0.1` 以外的回环别名，macOS 须先按 [macOS 测试](macos_testing.md) 添加，否则写明原因后跳过（`BILIKARA_REQUIRE_LOOPBACK_ALIAS=1` 时失败）。
- 界面测试只在 Linux 上启动真实 Host，其他系统上的跳过不算通过。

| 命令 | 覆盖内容 |
| --- | --- |
| `test:cast-room` | 二维码解析与扫码画面、Remote 协助的身份、邀请、授权和隐私、让给房台 |
| `test:media-output` | 投影字段、开关和错误的生命周期、公网 Remote 传输 |
| `test:cast-ui` | 设备行、选项、偏好冲突、三语几何、兼容性测试弹窗、恢复说明框、下载让路开关、L2 与 Audience 页面对照 |
| `test:cast-scan` | 查找设备：描述返回 204 的接收端列为待扫码授权，不发送登记请求 |
| `test:cast-output` | HTTP 合同（来源、并发、停读、Range、关键帧加入）和失联监测 |
| `test:cast-controller` | 纯 K 与普通 DLNA 的起播、暂停、跳转、下一首、自然结束、断开恢复，以及多种能力声明的实际试播 |
| `test:cast-l1` | 检测本机、直播 L1、L2 连续流（整场一次 SetURI、定格、卡片、换歌、切回纯媒体）和歌曲原样通过 |
| `test:dlna` | `test:cast-controller` 中普通 DLNA 的部分 |

Node 测试启动实际 Rust Host 和真实 companion。模拟接收端提供设备描述、ConnectionManager 和 AVTransport，并实际拉取、解析输出 TS（DTS/PCR、PAT/PMT、连续计数、ADTS 帧和音画时长）。普通 DLNA 分支收到 `SetDeviceAuthorization` 即失败。
绝对路径 `BILIKARA_TEST_DLNA_EVIDENCE` 可保存脱敏的动作计数、TS 字节数和检查项。这是控制与拉流模拟，不是 UPnP 认证，不会把 `qualified` 改为真。

让给房台的界面测试分两份：`cast_handoff_ui_browser` 用真实 Host 和独立的 KTV 接收端夹具；`cast_handoff_ui_frontend_browser` 只覆盖 Rust 无法按需复现的前端时序，使用 Rust 的绑定和回包形状。

检查平台 CI 产物时，`records/config_components.h` 中 `CONFIG_MPEGTS_MUXER`、`CONFIG_AAC_ENCODER`、`CONFIG_H264_MP4TOANNEXB_BSF` 均须为 `1`。产品中不得执行 FFmpeg/ffprobe 程序。

### 实机验收

运行结果保存在忽略的 `.tmp/` 或仓库外，经过脱敏。兼容性测试报告是首选证据。没有实测值时保留 `null` 和 `false`。需要覆盖：

- 服务存在性与 `sink_formats`；文件与直播、样片 A 与 B 的差别。
- 单个地址连续播放至少三十分钟，记录首帧、缓冲、暂停和重连；切歌和跳转。
- 在真实房台用两种延迟调节方式执行 +150 → 0 → −150 ms、音轨和变调操作，核对画面、声音和调节延迟（含约 1.9 秒的交付预留）。
- 合成画面的编码器、码率控制、发热、耗电和长时间连续流。

GetProtocolInfo 的格式依据 [UPnP ConnectionManager:3](https://www.upnp.org/specs/av/UPnP-av-ConnectionManager-v3-Service-20101231.pdf)。
