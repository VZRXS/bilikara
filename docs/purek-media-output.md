# 纯 K 媒体输出

局域网 Remote 耳返只在本地 Web 播放时可用，投屏接管时停止播放，耳返转码给投屏让位。其接口、原文件回退与独立存储合同见[局域网耳返](ear-monitor.md)；编解码与 ABI 见 [EAR_AUDIO](../media-libav/EAR_AUDIO.md)。耳返不改变本页的投屏权威或接收端资格。

原生 Host 的实验性 DLNA／纯 K 投屏以移植自 bilikara R1/R2 的 Rust 投屏会话为唯一权威：发现与控制、文件／直播两种交付、纯 K 登记、诊断和门店自检都在其中；next 的 L1 音频处理通过它的直播模式向接收端供流，独立管线测试保留。Android 和已嵌入对应 framework 的 iOS 构建使用同一 libav/companion 边界。iOS 的实际发现权限、框架装载与设备验收见 [iOS Host](ios-host.md)。授权、协议探测、实际发送与实机资格是不同的条件；协议声明及模拟房台不能使 `supports_*` 变为真。软件检查、模拟接收端和 APK 构建不代替 G0–G4 房台与设备验收。

## 查看 Host 网络诊断

在 Host「设置 → 高级与诊断」打开「网络诊断」。右上角显示实时速率，点击可查看时延和最近的请求超时情况。窄窗口和手机使用相同的图标入口。开关默认关闭，保存在本机的 `native-preferences.json`。关闭会清空测量窗口。测量数据仅保存在内存中。

- 所有箭头均以 Host 为准。Remote 汇总已授权设备的 HTTP 请求和响应正文、SSE、局域网耳返音频及公网 Remote 的 DataChannel 消息帧。投放统计媒体服务套接字读写，以及 UPnP 描述和 SOAP 请求的正文。下载统计 Rust Native 缓存读取的响应字节（包括范围读取、重试）和 aria2c 报告的精确字节增量。各类别处于不同协议层，不宜相加后与网卡流量对照。
- 接收端 RTT 包含接收端响应和 Host 处理时间。播放中的 DLNA 状态查询约每 2 秒一次，Pure K 还复用既有的设备描述健康检查。普通 DLNA 已连接但空闲时，可以在设备管理中点「重新检查」，查看这次能力查询的 RTT。切歌抢占的查询不进入窗口，SOAP 错误回复仍说明完成了一次往返。最近最多 10 次有效结果用于计算 RTT 中位数和请求超时率。超过 45 秒无样本或切换连接后显示不可用。超时率不能换算成 IP 数据包丢包率，也无法单凭它判定掉线原因。
- 开启耳返的局域网 Remote 可在下一次既有校时请求中附带上一次 RTT。Host 显示最近一次读数，90 秒后过期。普通 SSE 心跳无回执。外部下载器无法提供字节数时显示不可用。
- 至少 3 次样本后，RTT 中位数达到 250 ms，或至少 2 次超时且比例达到 20%，会出现可关闭的建议气泡。250 ms 已能明显感觉到点播控制延迟，超时门槛用于过滤偶发的一次慢响应。可以更换网络，或让纯 K 和手机 Remote 连到 Host 开的热点，Host 另连 Wi-Fi 下载。

## 本机扫码与 Remote 房间协助

桌面 Host 提供“请求 Remote 扫码”和现有连接管理/媒体输出。Android、iOS
Host 使用本机实时相机或图片导入，复用 `ktv-scanner.js`；图片、文件名和像素留在本机。
纯 K 专用域名交给 Host-only `/api/purek/prepare`，由 Rust `Room::from_input` 验证。
扫码只暂存候选；KTV 外层码仍须完成微信官方授权并明确检查连接，家用码则由检查连接为 Host 自己的 IP 登记。已连接设备时，通用扫码仍可用，房台码
必须等当前连接或协助结束后才可处理。普通 DLNA 可继续通过手动设备地址明确连接。
已认证、已登记身份的 Remote 仍使用一次性纯 K 协助许可，并且不能调用 Host-only 接口或在 Host
设备上打开其他应用。

家用海豚星空接收端使用裸 `http(s)://conn.dolphinstar.cn/Remote` 码，Rust 将其标记为
`room_kind: home`，KTV 外层码为 `ktv`，普通 DLNA 为 null。家用码仅允许 `url`、`token`、
可选 `name`/`appid`，拒绝重复键、夹带 `place_code`/`bill_id`/`projection_url` 或未知字段。
目标必须为 HTTP、标准点分私网 IPv4 和显式非零端口，不允许路径、查询、片段、凭据或主机名。
token 接受合成测试覆盖的 8-4 十六进制 UUID 前缀、完整 UUID 或 8–64 位十六进制变体；
appid 如存在须为 32 位十六进制。KTV 外层码的既有 token、地址和字段规则不变。
没有设备名时使用品牌名 Dolphinstar。Remote 暂存、Host 领取与连接沿用同一个绑定许可，
家用码不等待不存在的门店 `place_code`。重启后旧 token 若被设备拒绝，错误在登记授权阶段
报告并尝试撤销；用户须重新扫码，不通过 `GetAuthorization` 自动取新 token。

jsQR 文本为空或含替换字符时，从 `binaryData` 先严格 UTF-8、再严格 GBK 解码；
Rust 也为家用码的百分号编码 `name` 提供相同顺序的解码，其他凭据字段不做 GBK 宽松解释。
官方链接返回前将名称规范化为 UTF-8，避免协助领取后再次解析卡住。
[Encoding Standard](https://encoding.spec.whatwg.org/) 定义 GBK 的 TextDecoder 标签；
[浏览器兼容数据](https://raw.githubusercontent.com/mdn/browser-compat-data/main/api/TextDecoder.json)
记录 Chromium 38、Safari 10.1 起支持 TextDecoder，因此目标 Android System WebView（含 83）、
WKWebView 和 WebView2 按标准具备该入口。缺少 TextDecoder 或 GBK 表的环境仍能扫描 ASCII/UTF-8，
遇到 GBK 明确提示更新 WebView 或粘贴二维码链接，不返回损坏的凭据。上述是兼容资料与软件测试，
不是本次实际 WebView/接收端验收；真实扫码、登记、确认 UDN 和出画另由设备验证。

普通 HTTP(S) 码只预览目标站点，点击打开才交给系统处理。Android 让系统通过 `ACTION_VIEW` 选择
浏览器或已验证的 App Link，iOS 使用系统 URL 打开接口。纯 K 专用域名和含用户凭据的链接不可经过
此入口。未知自定义协议只提示复制或使用对应接收端的 App 扫描。二维码的解码结果不会写入日志、
浏览器存储或 Remote 状态；跳转前释放相机，返回后不自动重启扫码。

实时相机需要安全上下文和系统许可；iOS 声明扫码用途，未申请麦克风。
Android 主清单声明 `android.permission.CAMERA`；相机硬件声明为非必需，无摄像头设备仍可安装。
Android Host 打开相机前先经 Host 桥接 `camera-permission` 由 Activity 检查并申请运行时权限
（`CameraPermission`），再调用 `getUserMedia`：未授权时总是发起系统请求，由系统决定弹窗或
直接拒绝，App 不另存拒绝记录；结果按系统实际状态重新判断，并把已授权但被相机 app-op 关闭的情况
当作关闭，被系统中断（空结果）的请求按“可再问”处理。拒绝但可再问时提示允许或改用图片；“不再询问”、
被关闭时提示去系统设置，扫码画面同时显示“打开设置”（`open-app-settings`，打开本 App 的系统应用
信息页，按异步动作保持 busy）；无相机时提示改用图片；上一次申请仍未结束时提示稍后再试，不再经
WebView 重复申请。权限框关闭后等页面重新可见再开相机（上限 15 秒）。桥接不可用时退回 WebView
自身的权限请求。两个动作只对 Host 主文档开放。没有实时相机（无 `getUserMedia`）而改用系统拍照时，
同样先申请：拒绝按上面的提示处理，不打开拍照；申请弹过窗后这次点按已失效，提示再点一次。
App 内置公网 Remote 的纯 K 协助扫码走同一流程，权限经 Remote 自己的模式桥接（不是 Host 桥接）
由 Remote Activity 申请，见 `docs/android-host-beta.md`。
debug 清单继承主清单，无需重复声明。与 iOS 一样，仅在用户扫码时使用相机，
不申请录音或存储权限；拒绝相机时保留权限提示和图片导入，图片在本机解码，
不上传图片或文件名。
各端图库／拍照输入保留 `accept="image/*"` 和原有 `Image → canvas` 解码路径，
Android 系统选择器也允许 GIF；有效 GIF 已在模拟器验证可原样导入，不做 GIF
专用拒绝或提示。不可读文件仍走现有图片／唯一二维码错误处理。
Android Host 等待权限结果（含上述桥接申请）时，权限 Activity 引起的短暂隐藏
不取消请求：恢复可见后允许即可预览，拒绝则保留原权限提示。若结果回来时
仍在后台，新轨道立即停止且不挂载预览；已运行相机的后台事件及 `pagehide`
仍立即取消并释放资源。沿用原请求期限，不另用延时猜测权限框是否结束。
iOS、桌面和 Remote 的隐藏停止策略不变。
移动 Host 的外层“扫描二维码”直接打开共用扫码画面，图库导入入口位于
画面内，以 44px 圆角方形图库图标显示，不再重复展示扫描/拍照按钮。
解码覆盖整幅输入画面，不按中央取景框裁剪；预览显示完整视频。识别仍受
清晰度、二维码大小及既有图片上限影响。相机只在明确扫描操作后启动，不在
页面加载或收到 Remote 邀请时开启；取消、后台或页面退休会停止采集和丢弃
迟到的回调。授权链接只用于当前页面的明确复制操作，不存入浏览器存储。
真实 UIKit/WebView 相机许可和外部微信返回仍须对应设备验证。

桌面从独立侧栏「工具设备 → 投屏设备」进入；手机 Host 保留五个底部入口，在「我的 → 设置」最上方放置同一投屏组件及局域网耳返。`host-layout.js` 移动原有分组，设备控制器不另建卡片或接管布局。桌面标题、帮助和实验性标记位于卡片外；手机沿用其他设置组的单层表面，标题和控件同在组内，没有第二张内层卡片。扫码入口使用中性紧凑工具按钮，标题旁保留一处连接摘要；卡内只去除重复的“未连接设备”，输出活动、等待／恢复和实际错误继续显示。DLNA 开关、运行状态和延迟模式保留各自职责。没有可用 Remote 也可以打开连接管理查找普通 DLNA 接收端。管线测试使用内容宽度的次级工具按钮，桌面 30px、手机 44px，长文案可换行而不撑成整行主操作。

Host 的设备分组不保留常驻扫码说明；桌面入口为“请求 Remote 扫码”，
操作差异收纳在 i 帮助中。移动 Host 直接进入共享扫码画面，
不展示 Remote 选择、邀请或公网配对提示，也不为打开弹窗读取 Remote 列表。
授权和房台网络条件收纳在现有 i 说明中；识别到纯 K 房间后才显示微信授权
步骤；移动端连接后入口改为“管理设备”，桌面保留快捷断开和单独的管理动作。
R8 §14.3 将设备入口与播放输出开关分开，AGENTS §5.3 的职责边界不变。
未连接设备时，输出组复用原有 `#purek-open` 扫码动作作为独立入口：
桌面请求 Remote 协助，Android／iOS 使用本机扫码；后续官方授权和普通 DLNA
地址流程仍由原有弹窗负责。入口不因缺少 companion 而禁用，保留原操作的
进行中守卫。连接后该节点恢复原有移动端管理／桌面断开角色，不额外显示
一个未连接设备入口。组件用 `data-media-output-add-device` 标识未连接角色。
未连接设备且当前本地播放时，DLNA 开关关闭并禁用，显示“未连接设备”，
无论 companion 是否存在；开关从不打开 Scan/Manage，也不自动尝试独立管线。
已连接设备仍通过现有请求由 Rust 检查资格、能力和格式，缺少真实 companion
时返回明确不可用，保持 Web 播放；不伪造设备或房台授权。
独立管线通过输出组单独的“管线测试”动作启动：仅在未连接设备、当前本地
播放、companion 和本地解码器均可用时显示。按钮沿用异步操作守卫，明确发送
`{target:"native",experimental:true}`，复用真实 Rust L1 管线及本机／Audience
接收，不需要纯 K 授权或接收端。启动前 DLNA 开关仍关闭、禁用并显示
“未连接设备”。本机试播使用同一独立操作位的「结束本机试播」返回本地；DLNA 开关保持关闭。
缺少 companion 或解码器时隐藏测试动作，并在现有帮助中说明不可用原因；
普通本地 Web 播放保持可用。连接设备后不再提供开始独立测试的动作。
`tests/media_output.test.mjs` 覆盖入口可操作、开关不打开扫描、复用现有处理、
连接后入口角色切换，以及独立管线返回本地；跨平台渲染和真实扫码由浏览器验收。
IOS-R2-04b：操作失败保留现有 toast 归属和组内具体错误；无关快照、进度、
延迟更新与语言切换不清除它。重试成功、相关输出状态变化或关闭／离开该组
后清理临时“操作未完成”；数据使组隐藏也会失效当前操作的提示归属。
离开期间返回的失败仍交给 toast，但不在重入后复活
旧提示。后端仍报告的实际输出错误继续显示，不随组的关闭而被抹除。
`tests/media_output.test.mjs` 覆盖生命周期，`tests/media_output_browser.test.mjs`
补充真实导航与渲染状态验证。
已选中的普通 DLNA 端点经实际 AVTransport 和兼容 TS 声明确认后，每次连接默认
启用一次；能力未知、声明不兼容及 AirPlay 屏幕不触发默认开启。用户随后手动关闭
不会被刷新／重新探测覆盖。这里描述所选协议端点，不声称物理电视没有其他协议。移动端连接后的“管理设备”打开已有管理
弹窗，断开操作仍在弹窗内；桌面保留原断开快捷入口。双屏菜单不再提供投屏入口，设备管理只在共享设备输出组和
Scan/Manage 弹窗中（见“Manage 弹窗与设备行”）。
扫码弹窗使用共用 20px 内容边距与 12px 标题／内容间距。IOS-09-04：取景框
上方有标题栏，下方有设备连接和协助操作，不是贴近外框角的相邻内框，
因此不与弹窗外框同心，不能只从水平 inset 推导圆角。Host 和本地／公网
Remote 均保持共享扫码组件已批准的 14px 取景框圆角。
弹窗继续按排除 safe area、键盘和 dock 后的可用区域居中，正文独立滚动，
不压缩取景区或 44px 操作目标。`tests/ktv_assistance_browser.test.mjs` 对实际
边距、圆角和可用区域进行断言，涵盖短屏、横屏、平板与权限失败状态；
原有照片导入／授权用例继续保留。浏览器标记不替代 iOS 实机验收。
“手动连接其他 DLNA 设备”有明确展开箭头，技术地址输入仅在展开后出现。

桌面 Host 保留 Remote 扫码引导和协助流程。设备选择平等列出已认证、已登记
身份且当前在线的本地局域网及 Internet Remote，不要求创建公网房间。没有
合格连接时可打开现有手机连接菜单。用户名可以重复，路由使用服务端随机
连接 ID；设备行只显示登记用户名和本地/公网连接方式，不保存离线邀请，
不采集浏览器或机型信息。

Remote 顶部菜单在“外观”后提供“投屏设备”。Host 可指定连接发送邀请；
只有目标 Remote 收到接受/拒绝弹窗，收到邀请不会开启相机。Remote 也可
主动请求，此时 Host 自动打开设备弹窗，由 Host 允许或拒绝本次协助。Host
发出的邀请已经代表本次许可，手机接受即可扫描。连接设备后关闭 Remote
扫码入口，后端也拒绝新扫描许可；桌面 Host 的主按钮变为“断开连接”，明确断开
后两端通过状态更新恢复入口，不提供静默替换。
Remote 不重复显示“已批准”等状态或常驻相机说明，底部按“取消本次协助｜
扫描二维码”排列，图库入口整合在同一扫码画面内，高级区保留链接/普通 DLNA
地址输入。安全上下文可直接预览相机；HTTP 的扫描操作打开系统图片/拍摄
选择器，不再单列“拍照识别”按钮。没有 BarcodeDetector 时使用随包 jsQR；最多 12 MiB、
24 MP 的图片在本机缩至 1024px 解码，整张照片、像素和文件名不经过协议。
不把 capture 属性当作跨浏览器的相机保证。

一次性许可由 Rust AppState 的 transient native session 持有：256-bit 随机
请求 ID、准确的认证连接、Host epoch、稳定用户 ID、场次代次、房间代次和
单调截止时间共同验证。最多一个活动协助，邀请接受/Host 批准限时 60 秒，
接受后扫描与授权另限时 5 分钟。关闭邀请等同拒绝，取消、超时、断线、
身份删除/场次变化和 Host 重启撤销旧许可。检查中的网络结果回锁后重新
验证；取消后完成撤销登记才释放 I/O 租约，不能让旧回调登记新房间。
连接检查先确认已接收并返回 connecting，再在锁外执行房台 I/O，由私有
状态通知最终结果；控制通道不会等待 SOAP，取消因此不会排在检查后面。

暂存候选也有独立的服务端记录，绑定原始请求、准确连接、Host epoch、
稳定用户/场次代次、房间代次和原始截止时间。检查必须拥有当前候选；
新扫描许可不继承非空的 purek.room。取消、过期和新扫描替换会清理所拥有
的未连接候选；代次不匹配时只撤销旧记录，不清除其他房间或已连接接收器。
取消检查不会提前释放正在登记/回滚的 I/O 租约。

**换页面后的 Host 批准恢复。** Internet Remote 正常卸载且 `leaving` 已送达时，通道关闭即撤销原许可。
若卸载帧丢失，Rust 先为原文档保留 180 秒暂离宽限。宽限内只有原文档可以继续该请求。
两条路径在撤销原许可后都由 Rust 检查暂存候选。仍在原期限内、绑定有效且没有检查或接收器 I/O 的候选
转为 Host 持有的限时恢复记录。新文档选择“请求恢复上次授权”，Host 单独执行 `approve_resume`
后才会绑定新的请求和连接、推进房间代次；批准沿用原期限。Host 取消、候选过期、身份或场次失效、
房间被替换及 Host 重启都会使该候选失效。局域网文档被替换后须重新申请、经 Host 批准并扫描。

**同一页面的暂离宽限。** 手机把 Remote 页面切到其他 App（如微信授权）时
页面隐藏、事件流常被冻结或断开，这不是离开。LAN 事件流带上本页面的
`client_id`（每个文档一份，不持久化）；同一设备 cookie 且同一 `client_id`
的页面在 `AWAY_GRACE`（180 秒）内重新打开事件流时重绑原连接 ID，会话、
候选和期限都不变，宽限也不延长会话或候选自身的期限。只有承载活动协助
会话的连接会在最后一条流结束后保留为 away；其余照旧立即关闭。已断开传输的会话一旦
终止（Host 取消、拒绝或完成），暂离记录在下一次刷新、准入或到期检查时释放。
准入新连接前先清理已到期记录。两种传输共用一个到期检查。暂离期间，
Host 的 LAN 和公网协助会话均投影 `remote_presence: "away"`
并显示“Remote 暂时离开”，该连接不出现在邀请列表，`invite` 也拒绝它。
宽限到期由 Rust 判为 `disconnected`，`end_reason` 为 `remote_away_timeout`，
Host 显示原因。

Remote 保留对话框并显示正在重连、禁用操作，只有当前私有流的帧才结束重连态。
LAN 状态读取的网络错误、503 或无效回复无论与私有流以何种顺序到达都不退役
连接；只有 Rust 对同页查询给出的明确终态才退役：`ktv_away_expired`（宽限
到期）、`ktv_host_cancelled`（away 期间 Host 取消或拒绝）、`ktv_offline`
（其他）。Rust 为最近结束的 away 连接保留有界的原因记录，只向同一设备
cookie 加页面 key 的请求说明原因；当前流送来新连接 ID 时，Remote 以旧 ID
做一次同页查询，按返回的实际原因提示，不再自行推断“离开过久”。

可重绑连接的同页证明是设备 cookie 加页面 key：`/api/ktv/remote` 用
`X-Bilikara-Client` 头，`/api/ktv/away` 在请求体带 `client_id`；只知道连接 ID
或共用同一设备 cookie 的其他标签页都不能操作它。页面 key 使用密码学随机数；
没有 Web Crypto 的环境不发送页面 key，保持不可重绑、随流立即撤销。
页面维护只增不减的可见性序号，奇数表示前台、偶数表示后台：暂离报告带 `seq`，
协助请求带 `presence_seq`，事件流带 `ktv_seq`。Rust 只接受严格大于已应用值的
序号并按奇偶设定可见性，因此后台重连与同序号 beacon、前台重连与迟到报告的
任意送达顺序都收敛到最新状态；缺少序号（0）不改变可见性。页面在 `window`
捕获阶段先推进序号，前台重连与首次读取已携带新序号；BFCache 返回先推进序号
再重连。页面隐藏或 persisted `pagehide` 时以 `POST /api/ktv/away` 报告暂离，
只改变显示、不撤销任何东西；非 persisted `pagehide`（文档确实卸载）带
`leaving`，这是终态，先于序号校验生效，其流结束即按原规则立即撤销。不带
`client_id` 的流不可重绑，按设备 cookie 校验并立即撤销。

**公网 DataChannel。** Host 通过公共能力 `ktv_page_presence` 声明支持同页重绑。
已登记的控制端仅经已认证的加密控制通道发送 `ktv.presence`。每份文档生成独立的
256 位随机 `page_key`，只保存在页面内存。初次登记的 `connection_id` 为空，重绑时携带原 ID。
同一页面跨 peer epoch 使用单调递增的 `seq`（奇数前台、偶数后台）；Rust 忽略迟到的可见性变更。
重绑还要求相同 peer ID、页面凭据、稳定用户和场次代际。旧客户端或旧 Host 沿用原断线及单独批准恢复流程。

公网活动协助收到隐藏报告或失去通道时开始 180 秒计时，重复后台报告和后台重连均不续期。
通道仍在时，如果 Host 先完成检查、取消、拒绝，或原会话先到期，页面保留连接和真实终态；
若宽限先到期，则撤销原许可。Host 专属的 `remote_presence` 和 `end_reason` 不进入 Remote 私有帧或公共投影。
返回原文档时，Rust 只向能证明原 peer 和页面凭据的请求说明连接因宽限到期或 Host 取消而结束。
单纯断线期间保留已打开的协助弹窗及内存中的官方链接，停止相机、禁用协助操作，重绑后可直接继续。
进入 BFCache 则关闭弹窗并清理链接，返回后由用户按需重新取链。

授权生命周期的受控对照如下；微信和真实房台均须另做设备验收，浏览器后台事件夹具不等于系统后台策略。

| 对照 | 软件回归观察 | 物理验收 |
| --- | --- | --- |
| 扫码后保持 Remote 连接 | 当前 request/connection 不变；Host 显式取链、检查成功/失败及重试 | 微信/真实房台未验 |
| 暂时后台或 BFCache 后返回 | 同一页面在 180 秒暂离宽限内重绑原连接并保留原请求；不自动复开相机、不自动登记 | Safari/微信 WebView 卸载和网络策略未验 |
| 电脑版微信授权，手机 Remote 保持连接 | Host 主动读取链接，Desktop 检查使用原候选绑定；没有自动续期 | 电脑版微信官方授权未验 |
| 宽限到期或换文档 | 旧许可撤销。LAN 重新申请扫描；Internet 的安全候选在原期限内可经 Host 单独批准后绑定新请求 | 两类实际网络断线待验 |

| 接口/操作 | 权限与内容 |
| --- | --- |
| GET/POST /api/ktv/host | Host 独占；在线连接、invite/approve/approve_resume/decline/cancel；authorization_link/check 必须携带当前 request_id 与 host_epoch，并重验当前候选；替换已连接房间须显式 replace_connected，先执行现有安全 disconnect |
| POST /api/ktv/remote | 本地局域网窄协助封套；按认证 cookie 再校验准确 SSE 连接和登记身份，支持下列普通协助操作；只有同一页面在暂离宽限内可重绑 |
| POST /api/ktv/away | 本地局域网页面隐藏/`pagehide` 的暂离报告（sendBeacon）；须同一设备 cookie 与页面 key（`client_id`），按 `seq` 丢弃迟到报告；不撤销许可，`leaving` 表示文档卸载 |
| GET /api/ktv/internet-events | Host 独占的每 peer 私有事件；Host 仅转发至对应已认证 DataChannel，不进入公共 state 或信令 |
| ktv.presence | 公网控制端登记、报告可见性、同页重绑，发送 `page_key`、`connection_id`、`seq` 和可选的卸载标志 `leaving` |
| ktv.status.get / ktv.scan.request | 读取本连接的许可状态，或请求 Host 批准；无房间凭据 |
| ktv.scan.accept / decline / cancel | 绑定请求 ID、Host epoch 与连接；不能选用户名或代替其他连接操作 |
| ktv.scan.submit | 仅已批准的本地局域网或 Internet Remote 连接提交解码文本，Host 严格复用 Room::from_input |
| ktv.authorization.check | 仅有效许可可请求 Host 真实登记、重读接收器身份、查询 GetProtocolInfo；不能调用任意管理/输出接口 |
| ktv.authorization.resume.request | 安全公网连接单独申请恢复限时候选，必须经 Host approve_resume，不按用户名继承 |
| ktv.authorization.link.get | 当前候选所有者在其已认证连接中显式获取官方链接；结果不进入事件或公共状态，LAN HTTP 响应仍是明文 |

LAN 的每个页面获得独立服务端连接 ID（同一页面在暂离宽限内重开的流沿用它），私有 ktv 事件不进入共享缓存帧；
原有设备计数仍合并多标签页。公网 endpoint ID 改为每个页面独立，重连的
peer epoch 也参与撤销；Viewer 不进入扫描设备列表，也无协助写权限。
公共 LAN/Internet state 的 ktv_room 只含固定状态与连接类型，不含接收器
地址、UDN、名称、房间令牌、官方授权 URL 或一次性许可 ID。

**协助权限、传输保密性和相机能力互相独立。** 本地局域网 HTTP 的已认证、
已登记身份连接可请求或接受邀请；经 Host 批准后，可提交 Pure K 二维码或
普通 DLNA 描述地址、获取本次授权链接、检查及取消。公网 Remote 是可选
替代方式。LAN 始终报告 `confidential=false`；客户端安全上下文或
`X-Forwarded-Proto` 不会改变此事实，也不会赋予协助权限。产品接受二维码中
设备授权信息经已认证 LAN HTTP 明文传输的保密性限制；这不等于保密通道。
说明收纳在扫码弹窗 i 帮助中，不重复阻断用户操作。

普通非回环 HTTP 页面通常不能打开实时相机，但不妨碍申请许可、接受邀请、
打开弹窗、拍照/导入图片、本机解码、粘贴房间链接、提交和检查授权。实时
相机仅在浏览器提供安全上下文与 getUserMedia 时可用，并仍须系统许可。
统一扫描入口在实时相机不可用时使用带 `capture="environment"` 的图片输入；系统可能提供拍照或
选图，不保证直接启动相机。不通过新协议或安全配置绕过浏览器限制。
不在 URL 片段、历史、localStorage、信令或诊断中转存扫描内容以便跨页搬运。
Internet 提交继续复用已认证的加密 DataChannel。Host 仍须在能实际访问房台
的网络，两类 Remote 均不提供房台网络隧道。

Pure K 暂存成功后，只有有效提交、当前候选所有者或可信 Host 主动获取链接的私有响应携带严格限定为
wx.chunk.cn/projection/login 的官方授权 URL。微信 WebView 可明确打开该
官方页；其他浏览器提供复制、手动在微信打开的指引和浏览器支持的分享
选单，不承诺能直接启动微信，也不创建 bilikara OAuth/callback。Desktop Host 的授权区与
移动端本机扫码区独立；用户先点击“获取官方授权链接”，再点击“复制微信授权链接”，可在电脑版
微信中完成官方授权。两步操作保留浏览器剪贴板所需的直接用户手势；打开弹窗、恢复页面及 SSE 更新
都不会自动取链。链接只保留在当前弹窗内存，关闭、取消、断线失效、候选变更或开始连接检查时清空；
迟到的取链响应不得回填已失效的候选。取链不更新期限、不执行房台 I/O，也不向公共状态、SSE、
诊断、历史或持久化文件写入链接。已连接房台、过期/撤销候选和待批准的公网恢复均不可取链。
Remote 协助时应保持原 Remote 页面连接；Desktop 的“检查连接”复用当前请求绑定的异步协助管线，
保留注册失败重试、取消及回滚租约。返回后由
用户点击“我已完成授权 — 检查连接”。普通 DLNA 没有微信步骤。若微信
暂时切后台只停止相机；连接及期限仍有效时，返回后读取许可，用户可以明确
继续。页面进入 BFCache 不提前断开仍有效的连接，也不强制重载；恢复时
重新核对现有连接，失效则由原传输重连。同一公网文档在宽限内凭页面凭据继续原请求。
若文档已替换或超过宽限，Internet Remote 可对仍有效的安全暂存候选选择“请求恢复上次授权”，等待 Host 单独批准，
再明确检查；需要重开官方页时显式获取链接。无法恢复时直接重新扫码。
所有路径都不自动启动相机、重发二维码或检查授权，也不存储恢复 bearer。
生命周期分支参考 [pagehide](https://developer.mozilla.org/en-US/docs/Web/API/Window/pagehide_event)
及 [pageshow](https://developer.mozilla.org/en-US/docs/Web/API/Window/pageshow_event)；
persisted 标记不替代连接、候选所有权和过期校验，手机行为仍需实测。

模拟器只证明协议及本地浏览器闭环。iPhone/Android 浏览器的相机、后台
恢复、微信页面/分享选单、真实照片与房台授权、网络可达性和媒体输出仍需
设备验收，均不得用软件通过标为已验证。`/api/purek/prepare`、`/api/purek/decode`
和 Rust QR 解析器保留为扫码合同；连接、断开和探测改用 `/api/cast/*`（见“接口”）。

## 投屏会话与状态投影

接收端投屏只有一个状态权威：Rust `AppState` 原生会话中的投屏会话
（`rust-runtime/src/native_host/cast_session/`，状态位于 `native_session.cast`）。
它负责发现、连接、纯 K 登记与健康维护、起播和播放控制、HTTP 发布、诊断以及门店自检。
next 原有的快照字段保留名称、取值词汇和隐私边界，但只是从这份状态计算出的只读投影；
不得为它们另存第二份状态，也不得由前端、Python 或平台层自行推算。

| 快照字段 | 来源与语义 |
| --- | --- |
| `media_output` | 目标（`local`／`purek`／`native`）、状态、待播放意图、发送端估计进度、`pipeline_level`、`volume_control`、offset 模式、错误与失败阶段。本地 L1 独立管线占用播放时改由该管线投影。公网 Remote 收到同一份脱敏投影 |
| `player_control_command` | 投屏接管播放时由会话发布到既有 FIFO 的命令；本地播放器不认领、不发布观测、不 ACK |
| `purek` | Host 专用：房间连接与下表的 `output` schema 1，附带父级 native session 的 `revision`、`state_epoch` |
| `ktv_assistance`、`ktv_room` | Remote 协助挂在同一房间状态上，协议与公开字段不变 |
| `cast` | Host 专用：`phase`、`busy`、设备行与偏好、`pipeline_running`／`pipeline_result`、`self_test`；有活动会话或已保存偏好时才出现 |
| `diagnostics.purek` | 由投屏会话生成的兼容摘要；完整轨迹在 `diagnostics.cast` 与 `diagnostics.cast_self_test` |

`purek.output` schema version 1：

| 字段 | 当前语义 |
| --- | --- |
| `schema_version` | `1` |
| `target_room_id` | 每次连接生成的随机标识；不是房间名称、设备 UDN 或凭据 |
| `generation` | 房间操作代次；重试、断开和失联使旧结果失效 |
| `status` | `stopped`、`authorized`、`waiting`、`probing`、`unverified`、`unsupported`、`starting`、`streaming`、`pausing`、`paused`、`stopping` 或 `error` |
| `capabilities.has_*`、`sink_formats` | 已校验描述中的服务存在性和 GetProtocolInfo 声明的 MIME／profile，不输出原始 vendor 参数 |
| `capabilities.protocol_info_state / protocol_info_error` | `not_checked`、`reported`、`empty` 或 `unavailable`；查询失败保留固定错误码，不改写为空声明 |
| `capabilities.supports_*`、`qualified` | 始终为 `false`；协议声明、模拟接收端或试播成功都不能把它们改为真 |
| `pipeline_level` | 见“投屏中的 L1”；不是旧 L0 直通管线的标记 |
| `offset_mode` | `splice`（默认）或 `gradual`，仅 L1 生效 |
| `last_error` | 可本地化的固定错误码，无远端错误正文 |
| `measured_adjust_latency_ms` | `null`，无 G3 实机测量 |

错误词汇：会话内部保留 R1 的 `cast_*` 原始码（`cast.error_code`、诊断），投影映射回 next 的
`purek_*` 词汇和 `route`／`description`／`authorization`／`revalidation`／`health_check` 阶段。
只影响输出的失败（例如 companion 不可用、准备或发布失败）不写入 `purek.error_code`，
而是在 `purek.output`／`media_output` 报告 `status=error` 和 `purek_output_backend_unavailable`
或 `purek_output_pipeline`，失败阶段为 `media_preparation` 或 `media_pipeline`。
缺少 AVTransport 投影为 `unsupported / purek_output_no_av_transport`；
GetProtocolInfo 为空、失败或未列出兼容 MPEG-TS 时为 `unverified`，仍允许用户显式试播。
自检占用播放（交接前）时投影为 `status=probing`、`busy=true`、`target` 与
`requested_target` 为 `purek`、`desired_playing=false`，不出现 `stopping`。

## 接口

Host 管理接收端只使用 `/api/cast/*`；除下表注明的播放控制外均为 Host 专用。`/api/purek/prepare`、`/api/purek/decode`（扫码合同）
和全部 `/api/ktv/*`（Remote 协助）保留不变。其他 `/api/purek/*`
（`connect`、`disconnect`、`probe`、`output/*`、`state`、`preferences` 等）已退役：
Host 收到 `410 purek_retired`，Remote 仍为 403。静态 Host、本地 Remote 和公网 Remote
都不调用退役接口。

连接接收端时，如果本机原生输出正在启动或停止，Host 会等待启停结束后再按需请求切回本地播放；交接等待超过 3 秒就返回 `cast_native_output_active`。

门店 KTV 二维码的连接检查先读取房台描述，再向描述中公布的 ConnectionManager 发送登记请求，并重新读取描述以确认 UDN。若描述返回明确的 HTTP 204 授权门槛，请先完成微信官方授权，再手动重试。此时 Host 尚未发送登记请求。家庭版二维码使用独立的配对流程。门店登记检查期间，当前 Web 播放继续由 Host 控制，确认房台后才交接。

门店登记、确认和撤销绑定 Host 到房台的路由源地址。SOAP 的 `DeviceIP` 使用相同地址，`Token` 来自房间二维码，`Enable` 选择登记或撤销。只有本会话实际发过 SSDP 存活公告时，结束才发送离线公告。

Host 或获准的 Remote 准备房间时，可以结束排队中或正在运行的发现。旧发现的结果不会覆盖新房间。Remote 准备的房间须通过原协助许可执行检查。

纯媒体投屏可通过尾部停止或尾部冻结确认自然结束。仅发送完文件、生产者 EOF、发送端估计位置或失联都不能单独触发 Next。传输状态监测进入退避后按 2、4、8 秒重试。

| 路径 | 请求与行为 |
| --- | --- |
| `POST /api/cast/mark-problem` | 仅 Host，接受空对象 `{}`。在当前投屏诊断中标记最近一段输出和时间，返回 `accepted` 和 `output`。尚无输出时返回 409。 |
| `POST /api/cast/discover` | 逐网卡发现；可选 `description_url`（局域网 IPv4 描述地址）。已连接或会话占用播放时 409 |
| `POST /api/cast/connect` | `device_key`（发现得到的设备行），或使用 `/api/purek/prepare` 已准备的房间（纯 K 二维码或普通 DLNA 描述地址）。接受后异步执行，返回操作 ID；结果经快照发布。扫描进行中也可以连接已发现的设备行：连接替换发现操作，扫描停止（`discovery_outcome: cancelled`），已发现的行保留 |
| `POST /api/cast/disconnect` | 撤销纯 K 登记并等待 release 后才结束会话；可选布尔 `retain_room`，见“门店自检”。仅传 `discovery_operation_id` 时，只取消匹配的发现，保留已准备的房间 |
| `POST /api/cast/output` | `{"enabled":bool}`，只切换输出、保留连接和登记 |
| `POST /api/cast/probe` | `{}`，对已连接设备重新查询 GetProtocolInfo；不接受客户端提供的地址 |
| `POST /api/cast/preferences` | `{"auto_discovery":bool}` |
| `POST /api/cast/command` | 投屏中的播放控制（带 `item_id`、`playback_generation`，下一首另带 `expected_queue_version`），与本地播放命令一样允许已登记的 Remote；`cast.set_device_mode`／`cast.set_device_learning`／`cast.set_device_picture` 仅 Host |
| `POST /api/cast/overlay` | 仅 Host：合成画面的覆盖层视图模型和卡片文字，见“合成投屏（L2，连续流）” |
| `GET /api/cast/capabilities` | `pipeline_available` 兼容旧客户端，等同 `l0_available`。`l1_available` 同时要求投屏合流与 L1 DSP ABI 验证通过。不可用时 `backend_reason` 给出固定原因，不包含路径或 loader 错误。 |
| `GET /api/cast/report` | 当前投屏会话的脱敏报告 |
| `/api/cast/self-test/{start,answer,cancel,handoff,report,download}` | 门店自检 |
| `POST /api/player/output` | 保留：`{"target":"purek","experimental":true}` 映射为投屏输出开关；`native` 启动独立管线测试；`local` 返回本地 |

网络 I/O 在 AppState 锁外执行，开始和结束在锁内提交；旧 generation 的回调不能修改新会话或
释放新操作的 busy。连接或纯 K 准备进行中时，独立 L1 的并发启动返回 busy。

## Manage 弹窗与设备行

共享输出组（DLNA 开关、添加设备、管线测试）从桌面「工具设备」或手机「我的 → 设置」顶部进入；
双屏菜单没有投屏面板，手机“我的”也没有第二张投屏卡片。`#purek-modal`（Scan/Manage）在原有的扫码、纯 K
授权和协助流程之外，增加发现得到的稳定设备行、临时／保存的偏好标签、`auto`／`file`／`live`
交付方式、取消发现，以及带展开箭头的手动地址输入。设备行按稳定 key 渲染；偏好修订冲突只重试一次，
重试前确认设备仍存在且操作仍可执行。异步操作立即 `disabled` 并设置 `aria-busy`，等待权威终态；
发现不会因超时而在前端自行解锁。关闭弹窗或设备、连接变化时清除瞬时错误。

暂停输出（开关关闭或本地管线错误）保留连接、平台 lease 和纯 K 登记，并通过既有 FIFO 恢复本地
播放位置和意图；只有显式断开才撤销登记。连接或授权本身不切换输出。切到 DLNA 前必须关闭物理
双屏输出；Tauri 的 `presentation` 以带 generation 的网络 renderer 互斥防止物理双屏与网络输出
并发，旧代次不能释放新占用。

已完成连接的纯 K 房间可在主动断开后再次检查连接。断开等待原登记撤销，房间信息只保留在内存；
从设备行重新连接时，仅同一设备 key 且描述地址与准备好的房间一致才复用该房间。新的连接仍执行
完整登记和设备校验。扫码区未开启相机时整块可点击，图片选择仍是独立操作。

快照包含 `cast.self_test` 时，设备行显示兼容性测试入口（见“门店自检”）。

## 投屏偏好

每台设备的交付方式（`auto`／`file`／`live`）、自检学到的方式与变体、厂商类别和最近使用时间，
以及“自动发现”开关，单独保存在原生数据目录的 `cast-devices.json`（与 `host-state.json` 同目录，
Windows 桌面为 `runtime/data/cast-devices.json`）。规则：

- 不进入主 checkpoint（`host-state.json`）；文件上限 256 KiB，按稳定设备 key（UDN 摘要）索引，
  有最近使用淘汰和修订校验。不保存设备地址、描述、房间凭据或授权链接。
- 原生启动（F2 `native_startup_pending`）完成、进入 Ready 之前不写盘；启动失败丢弃未提交的更改。
- 首次替换前保留 `cast-devices.v1.backup.json`；损坏的原文件不覆盖、不阻止 Host 启动，按无偏好处理。
- 桌面导入工具不转换、不校验、不合并它：复制原生数据目录时它作为普通文件原样随行，旧版记录转换不会生成它。
- 桌面、iOS 和安卓的 `auto` 默认直播，自检学到“文件”或直播管线不可用时使用文件。接收端拒绝直播、Play 发出后 10 秒内没有请求流，或者把直播地址当作文件分段读取（Play 生效后 6 秒内，有 20 个请求各自同时满足：带有界 Range、收到了媒体数据、1 秒内由接收端断开；并且没有持续读取超过 2 秒的连接，例如小电视的 IJK 播放器），Host 会从原位置用文件重试当前歌曲。达到 20 个时如果还有连接在读，再给它 2.5 秒，读满 2 秒即判为正常直播。开放式 Range、收到数据前就断开的请求都不计入，Pure K 和普通 DLNA 渲染器按开放式读取，不会被误判。手动选“直播”时不回落，而是报 `cast_live_unsupported`，关闭投屏输出、回到本地播放，设备连接、Pure K 房间和“直播”偏好都保留，改成文件后重新打开输出即可，无须重连。自动重连重新准入之后才出现这种情况时也一样：恢复就此结束，本机在恢复点暂停，刚重新建立的连接和房间保留。每段直播输出的诊断记录 `live_consumption`（请求数、有界 Range 数、快速断开数、同时满足三项的请求数 `churned`、是否持续读取和判定结果）。本次连接之后的歌曲也使用文件，重新连接后按设备偏好选择。回落原因只保存在会话中。
- 诊断的 `recent_outputs` 保留最近 32 段的交付方式、选择原因和可获得的视频参数。纯媒体的帧率与码率按视频轨平均值记录，合成画面记录所选编码计划。iOS 被系统挂起时，直播数据生产也会中断。
- 每段输出的 `transition.states` 保留从 Stop 到接收端首次有效 GET 的最近 64 次传输状态观察。时间以 Stop 为零点，`dropped_states` 记录覆盖数，`first_get_since_stop_ms` 为空表示尚未观察到 GET。Play 成功后单独读取一次 GetMediaInfo，`uri_check` 只包含 URI 是否相等、主机是否相同及路径类型。比较使用接收端返回的原始 URI 字符串；`different` 也可能只是转义或大小写等 URL 规范化差异。回读失败不影响播放或 1.5 秒 Stop 确认。
- 电视画面 `picture`：`pure`（默认，纯媒体）或 `composited`（合成，见“合成投屏（L2，连续流）”）。合成总是直播交付，
  交付方式的选择仍保存，切回纯媒体后生效。`pure` 不写入文件，旧版本仍能读取。

投屏会话的结束摘要另存于同目录的 `cast-session-ends.json`，只用于诊断，进程重启后仍能导出（运行时诊断 `diagnostics.cast_session_ends`）：

- 写入时机：会话因错误结束且没有自动恢复（`ended`）、自动重连耗尽进入等待网络（`waiting_network`）、等待网络到期断开（`wait_expired`）。用户主动断开不写。
- 内容：事件、墙钟时间、结束原因、阶段、结束机制、去掉构建后缀的版本号，以及最后一次归档会话的最多 12 条阶段摘要。阶段摘要只保留 `stage`、`at_ms`、`attempt`、`elapsed_ms`、`transport_error`、`http_status`、`upnp_code`、`disposition`。记录是类型化的：名称必须与投屏 trace 的分类词表完全一致（`dlna::diagnostics::history::vocabulary`，由 trace 自身使用的枚举生成），数字按字段类型解析，版本号只保存 `主.次.修订` 或 `主.次.修订-dev`：预发布标签和构建后缀可以是任意文本，写入时一律去掉，读回时不接受其他形式。三个阶段的过滤规则不同：
  - 由 trace 构造记录时：词表之外的原因记为 `unknown`；词表之外的阶段丢弃该阶段；词表之外的 `transport_error`、`disposition` 只省略该字段，同一阶段的其他合法字段和数值保留；
  - 写入前校验整条记录：不合格（例如版本号不是允许的形式）则整条不写；
  - 读回文件时：任何一条记录不合格，整个文件按受保护处理，不读入、不覆盖。

  不保存设备地址、URL、曲名、正文或凭据。
- 最多 5 条、文件上限 64 KiB，最旧的先淘汰；不进入主 checkpoint。Ready 之前只记在内存，Ready 后写盘；损坏、超限、未知版本或含未分类内容的原文件不覆盖、不阻止启动，导出显示 `available: false`。桌面导入工具不转换、不校验它。
- 文件读写只在单独的写入线程中进行（数据目录归属确定后启动），不在 AppState 锁内，也不在投屏交还路径上：AppState 只在锁内追加记录和版本号，写入线程写入最新版本，失败时重试（每个版本单独计次），进程收尾时先写完再退出。Shutdown 在释放 AppState 锁之后，先让写入线程写完并结束，再释放数据目录锁，所以旧进程的写入不会覆盖下一个拥有者的文件。导出时在 AppState 锁外等待首次读盘（最多 500 ms），锁内只取不阻塞的快照，仍在读盘时标记 `loading`。
- 导出：类型化的摘要在脱敏之后插入 `runtime-state.json` 的 `diagnostics.cast_session_ends`（Markdown 和 ZIP 用同一份），而不是给这个键开脱敏例外；其他来源的同名字段仍按通用规则隐藏。

## 交付模式与拉流

- **模式 F（文件）**：T3 合流（`media-libav/cast_mux.c`）生成定长 MPEG-TS（自检的追加格为 faststart MP4）。
  HEAD 返回长度；单段、开放和后缀 Range 返回 206 与 `Content-Range`，不可满足的有效范围 416，其他 Range
  忽略并返回 200 全量。暂停、恢复和跳转使用 SOAP Pause／Play／Seek，保持同一 URI。
  变调、音画延迟和音轨写进文件（见“文件模式中的 L1”）：设置为中性时仍是 T3 的原样拷贝，
  否则由 L1 全速渲染；设置改变后重新生成并发布新 URI。
- **模式 L（直播）**：无 Content-Length、忽略所有 Range、`Accept-Ranges: none`。每个读者从播放点之前最近的
  关键帧加入，按读者重写 continuity counter。暂停／恢复重建 URI；跳转（`/api/cast/command` 与
  `/api/player/control`）不向接收端发 SOAP Seek：播放中在目标位置重建生产者和 URI，从目标之前最近的关键帧开始，
  位置按新流的实际起点计；暂停中只记录目标，恢复时从该位置重建。
- **视频编码**：两种模式都只转发 H.264。HEVC／AV1 缓存在开播预检或合流时返回
  `cast_media_unsupported_codec`（不是笼统的 `cast_prepare_failed`），提示对该歌曲“重新下载缓存”。
  连接接收端期间（`cast.connected`），DownKyi 的新下载也只选 AVC（原生下载器本来只下 AVC）；
  手动重新缓存（`/api/cache/retry` 带 `force:true`）因此得到 AVC 版本。连接状态的变化按解码兼容性变化处理，
  替换仍在进行的下载；已完成的缓存不会被自动替换。
- 起播与换歌都先发 Stop。除取消外，Stop 出错也继续，每 100 ms 查询一次 GetTransportInfo，最多等 1.5 秒。
  STOPPED 或 NO_MEDIA_PRESENT 确认已停；PAUSED_PLAYBACK 仍可能恢复播放，继续查询。中间轮询记入诊断，
  超时记 `stop_unconfirmed`。随后发 SetAVTransportURI 和 Play。DIDL-Lite 元数据被拒时用空元数据重试一次。
  GetProtocolInfo 失败、为空或未列出 MPEG-TS 时仍使用 `http-get:*:video/MP2T:*`。
- 从发出 SetAVTransportURI 起接受当前 URI 的首个 GET，截止时间为**最后一次实际发出的 Play 加 3 秒**。
  接收端可以在 Play 前预取，也可以等 Play 成功后再拉流。Play 自身重试时重新计时，以容纳慢 SOAP。
  未收到 GET 时，对同一 URI 重发一次完整序列；仍未收到则报 `cast_receiver_stalled`。两轮请求使用同一
  URI 和输出代次，第二轮等待期间迟到的 GET 仍表示这份媒体已送达。送达前的 STOPPED 不参与曲终或停止计数。
  自动重连时，对支持传输状态查询的设备还要确认已恢复播放或暂停。仅拉取媒体、始终返回 STOPPED 的设备会耗尽同一重试预算。
  文件换音轨共用 3 秒窗口，须收到首批正文才提交新轨。候选文件未送达时重发同一 URI 一次，
  两轮都未送达才回滚原轨。候选文件从第一次 Stop 发出至收取正文最多等待 7 秒，重发及两轮
  SOAP 耗时共用这一上限。第二轮仍发 Stop，停稳确认最晚在第 5 秒结束，尽量给重发的 SetURI、Play
  和首批正文留下 2 秒。若 Stop 或后续 SOAP 响应本身很慢，实际读取窗口会更短，硬截止保持在第 7 秒。
  计时前先准备文件、查询设备能力；送达后恢复位置的 Seek、恢复暂停的 Pause，以及失败后的原轨回滚
  都另行计时。回滚原轨也确认送达，并允许一次重发。Host 与 Remote 在操作期间显示「音轨切换中」并禁用重复
  选择，回滚成功后显示恢复原轨的原因。这样既能容忍漏拉一次，也能给用户一个可预期的回滚时机。
- 拉流来源：私有、共享（100.64.0.0/10）、链路本地和回环来源一律接受；与描述地址不同只记
  `http.peer_mismatch` 诊断；**只有公网来源**在读完请求头后返回 403。**不返回 409**：每个端点（即每个能力
  令牌）同时最多 4 个 GET，第五个关闭最旧的连接。请求头须在 5 秒、8 KiB 内完整到达，否则不回应直接关闭。
- 背压：两种模式都等待 socket 背压；每次写入进展重置期限，**连续 15 秒没有写入进展**才断开该连接，
  不设短写超时。取消输出立即结束发送。
- 新 generation 发布后旧 URI 返回 404。
- GetTransportInfo 遇到 Fault、HTTP 404 或非标准回复可停止该项监测。GetPositionInfo 接受裸秒数（如 `0`）；
  单次时间格式异常后继续读取。明确拒绝该动作（UPnP 401）或连续三次其他协议错误时，本次输出停读位置，
  仍监测传输状态。持续 8 秒通信静默，再经过 4 秒恢复窗口仍无回复，才确认失联。
- 纯媒体自然曲终要求当前输出代次已写入媒体、接收端确曾 PLAYING、播放未暂停、未主动停止且 Seek 已稳定。
  新增的尾部窗口要求实测位置达到可信时长的 95% 且距末尾最多 6 秒。时长相差超过 5 秒时优先采用 Host 时长，
  位置已明显越过 Host 末尾时沿用接收端较长时轴。较短的异常接收端时长不能提前触发切歌。
  - 窗口内收到 STOPPED 或 NO_MEDIA_PRESENT 即按自然结束处理，允许交付尚未完成，不累计异常停止。
    停止时位置清零或缺失可采用 6 秒内最后一次实测的 PLAYING 尾部位置。新的非零读数优先。
  - 若仍报告 PLAYING，至少 4 次连续有效轮询的正位置相同、跨度至少 6 秒且已完整交付才算冻结结束。
    位置变化、读数缺失、暂停、Seek、换代或相邻读数间隔超过 6 秒会重置计数。
  - 窗口外的停止沿用原判定。常规容差 3 秒，97% 与轮询宽容最多提前 6 秒。推算只用连续播放中有可信进展、
    且距停止观察不超过 6 秒的测量。仍被拒绝的异常停止累计 3 次后进入 4 秒恢复窗口。
  每代最多推进一次。自然结束、手动 Next 或移除当前曲后，空队列和未缓存歌曲都保留连接和纯 K 登记。
  Host 和 Remote 的 `media_output.status=waiting` 通过 `waiting_reason` 区分等待点歌（`song`）、
  等待缓存（`cache`）和缓存失败（`cache_failed`，同时报告 `last_error=cast_cache_failed`）。缓存就绪后只起播
  当前歌曲和代次。失败时可继续点下一首，断开或重新连接会取消旧等待。重置或替换整个 Host 会话仍结束原投屏。
  合成画面继续通过原 URI 发送等待卡，Host 和 Remote 同时显示对应的等待原因。
- 意外失联、两次起播均无 GET 或持续意外停止时，按保存位置暂停交还本地，并显示自动重连进度。
  自交还起最多 30 秒、三次尝试，各次退避 1、2、4 秒。只续接原设备、房间和歌曲代次，恢复原播放或暂停意图。
  主动断开、新建连接或换歌会取消旧重连。恢复期间（重连或等待网络）请求的播放控制和下一首不会取消重连，
  而是返回 `409 cast_recovering`（见下）；交还命令执行完毕后，Host 上报实际已在本机继续播放仍会取消重连。判断暂停拖动时，先等同代次的暂停回报到达交还点 ±1 秒内；
  此后序号更新且偏离交还点超过 1 秒的暂停回报会取消重连，并保留用户的新位置。这样，交还前采样、
  在命令确认后才送达的旧位置不会误取消重连。瞬态错误耗尽三次重试后进入 `waiting_network`，保留房间、设备、恢复位置和暂停状态的输出租约，最多等待 600 秒。本地仍可播放。
  网络代次变化唤醒重试。连续变化合并，普通重试间隔至少 10 秒，有局域网时每 30 秒兜底一次。手动刷新和等待态的 `POST /api/cast/retry-now {}` 可立即重试。普通 DLNA 按稳定 UDN 寻找变更后的 LOCATION，Pure K 沿用原凭证和地址授权校验。
  主动断开结束等待。超时释放租约，返回 `cast_network_wait_expired`，之后使用 `/api/cast/connect` 重新连接。
- 恢复期的出路：快照的 `media_output.recovery` 给出 `{id, phase, remaining_ms, retry_available}`（Host 和 Remote 都有），
  剩余时间只由 Rust 计算。恢复期间的播放控制和下一首（包括输出已重新取得、尚未 Active 的阶段）返回
  `409 cast_recovering`，带 `recovery` 和调用方可见的当前快照 `data`；前端先按版本守卫接收快照，
  只为仍在进行、且 id 一致的那次恢复打开说明框，所以迟到的拒绝不会重新弹出。
  `POST /api/player/cast-recovery {action, recovery_id}`：`local` 断开并在锁内按原位置和播放意图交还本机一次，
  之后被取消的重连和断开收尾都不再交还；`retry` 只在等待网络时唤醒 worker。id 与当前恢复不符时返回
  `cast_not_recovering`。每个 Host 进程的恢复 id 从随机起点开始（小于 2^52），而不是固定从 1 开始，所以重启后旧页面的动作不会再必然命中新一轮恢复；跨进程碰撞仍有可能，但概率极低（每两个进程约 2^-51；系统随机源不可用时退回用时钟取值）。
  公网 Remote 收到的拒绝只转发经校验的 `recovery`（不转发 Host 快照），按自己的公网快照显示只读说明。

发现结束后，Host 可以区分找到设备、没有回应、仅有待授权设备、扫描失败和用户取消。发现为空时，支持扫描的平台可返回同名 AP 的数量及频段。支持切换的平台在用户已开启设置时才会尝试候选 AP，按信号强度最多尝试四个。找到设备或待授权行即可结束；取消或用完候选后，Host 尝试回到原 AP。切换的三分钟预算包含回原时间。Host 快照仅发布进度、结果及错误类别，完成结果显示 60 秒。

同名 AP 的数量按物理设备估算。Host 忽略 BSSID 首字节的本地管理位和最后一个字节，将其余字节相同的扫描结果归为一组。切换时跳过当前组，每个其他组只尝试信号最强的频段。厂商的地址分配方式各异，估算可能合并两台设备，也可能把同一台设备拆开。

Windows Host 使用当前网卡已保存的 Wi-Fi 配置文件请求连接指定 AP。收到系统连接完成通知后，Host 会核对实际 BSSID。部分驱动会忽略目标，或在成功后自行漫游回原 AP。Windows 11 24H2 的定位权限受限时，Host 会报告 `needs_permission`。用户可在系统的“隐私和安全性 → 位置”中检查桌面应用的权限。诊断导出仅包含会话内加盐的 BSSID 哈希、频段、信号强度分档和同名 AP 数量。

`rust-runtime/src/dlna/cast_http/README.md` 记录 T4 的完整 HTTP 合同、缓冲上限和外部生产者接口。

## 共享输出控制

在设备连接后，用户通过输出组的 DLNA 开关明确开启实验性输出；关闭返回本地播放。投屏复用双屏控制台：
播放器区域显示后续歌曲报幕，沿用同一套播放／暂停、前后 15 秒、进度条、重唱和下一首控件；网络操作进入
Rust 命令 FIFO，本地媒体节点保留但不认领命令。`app.js` 继续使用 next 的 `media_output`、
`player_control_command`、ACK 和播放状态接管逻辑，没有另一层投屏播放控制。已选中的标准 DLNA 端点经实际
AVTransport 和兼容 TS 声明确认后，每次连接默认开启一次；能力未知、声明不兼容和 AirPlay 屏幕不触发默认
开启，用户随后的手动关闭保持关闭。标题后的 i 按钮收纳实验性说明、发送端估计进度的含义和错误详情。

`/api/state`、SSE 与公网 Remote 的 `media_output` 不包含设备地址、名称、URI 或令牌；
`position_source=sender_estimate` 不表示接收端实际出声位置。本地 Remote 可 POST
`{"offset_mode":"splice"}` 或 `gradual` 到 `/api/player/output`；公网 Remote 使用经过 typed 协议权限校验的
`output.set_offset_mode`，不提供远程登记、探测或目标选择。

## L1 音频处理

L1 在同一个 MPEG-TS muxer 中保留 H.264 视频包，音频解码后统一为 48 kHz、f32、stereo，再经过原生 Signalsmith Stretch、增益和 AAC-LC 编码。一个会话只建立一个 192 kbps AAC 编码器，PTS/DTS 由连续输出样本计数产生；参数调整不重建编码器或 URI。编码延迟参与共同时间轴起点计算，结尾仅补齐最后一个 AAC 帧。

每次开始固定并持有当前缓存组的最多两个音源读取租约，接受 AAC、FLAC、E-AC-3、AC-3、MP3、Opus 的本地 MOV/MP4 或 raw FLAC。输入限 8–192 kHz、1–8 声道且布局有效；实际解码、采样率转换、配置改变或损坏检查失败即停止。未缓存的新音轨不会通过客户端路径临时打开。音轨标签与业务选择仍来自 AppState。

- 拼接：在下个 1024 样本边界切换源位置，两个已预热 DSP 声部做 40ms 等功率交叉淡化。
- 渐进：从当前有效 offset 向目标移动，至少三秒，极端调整延长到源消耗速率处于 0.75–1.25；Signalsmith 保持音高。新的调节从当前映射继续。
- 原唱/伴奏切换：预热目标声部，80ms 等功率淡化。淡化期间的快速请求合并到最新 AppState 值，结束后继续处理。
- 变调复用现有 ±6 半音范围，以每秒最多 24 半音接近目标；实时音量复用现有 0–500% 与静音策略，逐样本斜坡并限制输出峰值。直播 L1／L2 使用 Host 增益，接收端音量保持不变。

正 offset 表示音频滞后：可听源位置为 `videoSource − offset`，正向调节重复历史、负向调节前移。规格中“正差值跳过”与这个定义相反，故这里沿用现有播放器语义。DSP 的输入位置在可听位置上加 `inputLatency + outputLatency`，并用 outputSeek 预热，匹配 Host 的 `videoTime − offset + pitchDelay`；规格中的减延迟表达式不能直接用于解码输入游标。原生脉冲测试验证稳态补偿，实际房台缓冲另由 G3 测量。

每轨 PCM 历史使用固定 16 秒环形缓冲，覆盖最大正负 5 秒间的切换和解码预读；转换暂存、PCM 读取和每个 DSP 块另有限额。该历史不同于 T4 的 HTTP 环形缓冲，不随歌曲长度增长。资源在同步调用结束后由分配模块释放；取消、回调 panic、解码失败和网络停止均释放缓存读取租约、DSP 声部、编码器、解码器、resampler 与 descriptor。参数只从 Rust AppState 获取；这些缓冲不拥有第二套用户设置。

原生 Stretch 固定到与前端相同的 1.3.2 提交，Linear 固定为 0.6.6；源码、MIT 许可及逐文件 Git blob/SHA-256 位于 `media-libav/signalsmith/`。使用 C++17 编入 companion，无 Web Audio / AudioWorklet 移植，无新增 FFT 动态依赖。旧媒体 ABI 保留，L1 另按结构大小和 schema 协商。

### 投屏中的 L1

直播模式下，companion 具备 L1 时，L1 通过 T4 的唯一外部生产者
（`LiveStream::external` 与不可复制的 `LiveProducer`）向接收端供流；T4 继续负责 HTTP、环形缓冲、
关键帧加入和每个读者的 continuity 重写（`rust-runtime/src/native_host/cast_session/l1.rs`）。
开播前一次只读包预检（`cast_preflight`）验证并记录片源，结果直接交给 L1。
L1 逐包复用 H.264 视频。关键帧间隔会影响直播加入和跳转起点，但不决定 L1 资格；内存仍受 T4
64 MiB 上限和整 GOP 保留约束。超过实际字节预算时，会话报告失败并按现有路径恢复本地播放。
companion 缺少 L1 时使用 T3。

- **音轨**：companion 的 L1 ABI 一次渲染至多两条音轨。会话送入当前音轨，以及按歌曲顺序的第一条
  其他已缓存音轨；未缓存的音轨被略过，不再使 L1 失败（当前音轨本身必须已缓存）。切到这两条之外的
  已缓存音轨时，会话在当前位置重建生产者和 URI，而不是从头播放。

- **节流预留：投屏中调整变调、音画延迟、音轨或音量，接收端约 1.9 秒后才听到变化。**
  生产者节流从 `producer.start()` 成功时起算，提前量为 `min(突发量, 2 s) − 100 ms`，默认 1.9 秒；
  超过“已播放时长 + 突发量”的写入是 T4 的终止性错误 `ProducerAhead`，负时间戳在等待前即被拒绝。
  这是交付缓冲的固有延迟，不是界面延迟；接收端自身的缓冲另外叠加，需要 G3 实测。
- 每个 DSP 控制回调都从同一 Rust AppState 读取变调、有效延迟、音轨、音量、静音和 splice／gradual，
  调整不重新发布 URI；换轨推进播放代次但保留输出代次，暂停时换轨保持暂停。切歌由会话回收旧生产者，
  复用接收端连接和纯 K 登记。
- **L0 播放**：变调和延迟控件禁用，继续通过信息气泡显示 `media_output.pipeline_reason`。Host 和 Remote
  音轨按钮采用 `media_output.audio_track_switch`，区分暂时忙、文件重新合流和当前直播不支持换轨。
  L0 直播可切到文件交付或返回本地播放后换轨。
- **投屏音量**：Host 与 LAN／公网 Remote 使用 `media_output.volume_control`。直播 L1 和 L2 为
  `host_gain`；L0 和文件 L1 可通过设备声明的 RenderingControl 服务使用 `receiver`，范围为
  0–100%。`media_output.receiver_volume` 提供连接标识、已确认音量 `level` 和最新请求值
  `requested_level`，独立于本地播放设置。Host 和 Remote 用最新请求值显示和步进。
  手动连接时读取 GetVolume。同一连接中的切歌和重新交付保留待发音量。自动重连时保留最后确认值供界面显示，
  优先重发最新待发音量；若断线前的写入结果不明且没有更新的待发值，重连后先读回。
  静音通过将接收端音量设为 0 实现；解除静音、关闭输出或结束连接时，向可联络的接收端恢复此前音量。
  GetVolume 不可用时，界面先显示「—」并允许直接设定；设定后显示请求值并标记未确认，步进以该值为准。
  服务缺失或 SetVolume 失败时禁用音量控件。写入失败由 `media_output.volume_error` 通知界面，投屏继续。
- **L0 文件换轨**：Rust 在旧文件仍可播放时，用指定的已缓存音轨准备 T3 文件。发布新 URI、接收端开始读取新
  代次的数据，并恢复歌曲位置和暂停状态后，才提交所选音轨。接收端拒绝新 URI 或未读取时重新发布原文件。
  选择分 P 音轨会保留当前视频与队列项。接收端明确不支持 Seek 动作、定位方式或目标时，新文件从自身起点播放，
  并保留原先的播放或暂停状态。切换可能因接收端缓冲短暂中断。恢复原文件也失败时使用会话既有的恢复路径。
- `l1_unavailable` 表示 companion 缺少 L1，`file_mode` 表示文件输出尚在准备。旧版快照中
  的 `long_gop` 表示当时的片源间隔规则。

### 文件模式中的 L1

文件交付没有实时 DSP 回调，因此把变调、有效音画延迟和所选音轨写进文件。音量和静音仍由接收端决定，
与之前一致，不触发重新生成。

- **中性设置**（变调 0、延迟 0）：T3 原样拷贝所选音轨，与门店自检验证的文件格式相同；下一首的预取也按
  中性设置生成，开播时设置不一致就按需渲染。
- **非中性设置（边生成边供流）**：开播前用同一次只读预检判断能否走 L1，再由 L1 以全速、固定控制快照，
  从当前位置之前最近的关键帧开始只渲染所选音轨。文件在渲染中就发布：先渲染约 3 秒，用其中两秒的字节增量
  实测恒定码率，按剩余时长加 2 秒余量声明长度（`CastSession::growing_ts` 计入会话配额），以该长度通过
  `CastEndpoint::publish_growing_file` 发布；HEAD、Content-Length 和 Range 都按声明长度，读到尚未渲染的
  位置时等待（无进展 15 秒即结束该读取），渲染失败则读取提前结束。渲染完成后用 TS 空包补齐到声明长度；
  万一实际超出声明，在声明长度处截断并正常收尾。新代次发布、清除或会话结束时渲染停止。
  文件从关键帧起点开始，接收端位置加上该起点换算为歌曲位置（与直播相同），开播后不再 SOAP Seek；
  向起点之后跳转用相对时间的 SOAP Seek，跳到起点之前则在目标位置重建。音频总是转码为 AAC，TS 为恒定码率，
  因此通常比原样拷贝大。若接收端起播前要读文件末尾（例如用末尾时间戳估算时长），仍需等整段渲染完成。
- **重新生成**：播放中 Host 的设置与文件内容不同，并且保持 1 秒不再变化时，会话在当前位置重建（新 URI：
  Stop → SetAVTransportURI → Play → Seek）；连续调整只渲染一次。暂停中不重建，按播放时直接重建，
  不会先用旧设置恢复播放。设置回到中性时重新发布 T3 拷贝。
  - **接着播放的位置**：重建期间接收端仍在播放旧文件，新输出的目标位置是“开始重建时的位置 + 准备耗时”
    （只对播放中的设置重建生效，暂停、用户跳转和换歌不加）。补偿随这次重建的参数传递并绑定播放代：准备期间
    换歌，新歌从 0 开始，不带上一首的补偿。每次尝试有自己的停止信号，换歌时正在进行的渲染立即取消，发布 URI
    前再核对一次当前播放代。
    - 可寻址的文件（T3 拷贝、整段渲染）在接收端报告 PLAYING 之后才发 SOAP Seek，再用 RelTime 双向核验：不早于
      目标减 3 秒，也不晚于目标加上 Seek 之后已播放的时间再加 3 秒（仍报告旧文件较后位置的接收端不算到位）；
      没到位就补发一次。目标离文件开头不足 3 秒时无法分辨，记为 unconfirmed。
    - 6 秒内没有进入 PLAYING（不发 Seek）、Seek 请求本身失败、或两次都没到位，都判定这台接收端不能用 Seek
      定位（例如 IJK 在 TRANSITIONING 时回 200 但不执行）：本次连接内记住，并重建一次——在重试时重新计算
      补偿后的目标，从它之前最近的关键帧发布新文件（T3 也按位置开始），这个文件不再发 Seek。之后的设置重建
      直接按补偿后的目标选关键帧，误差在一个 GOP 以内。这个记忆在新的显式连接时清除；同一设备的自动重连保留。
      从某个位置开始的文件（重建、重连恢复，T3 和 L1 都一样）最晚从实际媒体结束前 1 秒开始：补偿后的目标到达或超过
      片尾（或列表时长比文件长）时，接收端拿到最后一个关键帧组，按正常的曲终流程结束，不会整首从 0 秒重播；超过 3 秒（RelTime 容差）的目标的
      重建如果仍得到从 0 开始的文件，在通知接收端之前按准备失败处理。3 秒以内的目标从第一个关键帧（0 秒）开始是允许的，在 RelTime 精度内无法区分。
    - 边生成边供流的 L1 文件从渲染起点（当前位置之前的关键帧）播放，不发 Seek，也不加补偿。
    - RelTime 不可用时保留 Seek，按原来的时钟逻辑修正。每段文件输出的诊断记录 `file_restart`：方式 `strategy`
      （seek / rebuild / growing_origin / keyframe_cut / keyframe_start）、目标与文件起点秒数、补偿毫秒、是否整段渲染、Seek 次数和结果
      （not_needed / verified / unconfirmed / ignored / not_playing / request_failed）。
  - **读文件末尾的接收端**：接收端在起播前的探测阶段读取文件末尾（Range 从文件后半段开始并到达结尾，例如小电视
    读时长）会被本次连接记住。探测阶段指这一代文件的前 4 个 GET、发布后 15 秒内、已写出的数据不到 4 MiB
    且不到文件的四分之一；正常播放之后跳到后段不算。之后的 L1 重新生成先整段渲染、按准确长度声明再发布
    （不再边生成边供流），末尾可以立即读到；渲染期间旧文件继续播放，完成后按上面的规则定位。
    这类接收端（IJK）在刚起播的文件里收到落在 GOP 中间的 Seek 时，会用文件开头的参考帧去拼目标处的帧，
    画面撕裂 200–400 ms。所以它的设置重建不发 Seek，新文件直接从关键帧开始播放：
    - `keyframe_cut`：L1 整段渲染时记下每个关键帧组的源时间和字节位置；渲染完成后按“开始重建时的位置 + 已过时间
      + 1 秒起播 + 复制耗时估计”选最近的关键帧，把它之后的内容连同文件开头的 PAT/PMT（该组自带时不加）复制成新文件发布。
      复制失败时退回原来的整段文件加 Seek。
    - `keyframe_start`：设置回到中性时，T3 拷贝直接从“预测目标”之前的关键帧开始；预测加上本连接上一次 T3 的
      准备耗时（没有时按 1 秒）和 1 秒起播时间。拷贝意外从 0 开始而目标超过 3 秒时退回 Seek。
    代价是续播位置落在关键帧上。偏差上限 3 秒（与 RelTime 容差相同）：所选关键帧离目标超过 3 秒时（长 GOP、歌曲最后一组），
    `keyframe_cut` 不切片，整段文件照旧 Seek 并核验；`keyframe_start` 落后超过 3 秒时在文件内 Seek，若预测过头（例如上次拷贝慢、这次拷贝和起播都快）、文件起点
    比当前位置超前 3 秒以上（发布前按不含起播预估的当前位置判断，起播后再按实际位置判断一次），就按普通方式（从 0 加 Seek 核验）重新准备一次。`keyframe_cut` 的偏差来自关键帧间距（不超过
    半个 GOP，且不超过 3 秒）加起播与复制耗时的估计误差；`keyframe_start` 的偏差是关键帧间距加 T3 准备时间的预测误差。
    关键帧的源时间用视频时间戳起点换算，开头的音频不会让后续关键帧偏移。切片复制使用本次尝试的停止信号，换歌、断开或
    恢复期取消时会在两块之间停下并删除临时文件。
    其他接收端仍用 Seek。直播交付和 L2 不受影响。
  - **界面**：`media_output.file_regenerating` 表示设置已变、正在等新文件；`media_output.file_settings`
    （`av_offset_ms`、`key_shift`）是接收端当前文件实际写入的值。Host 在投屏状态行显示“正在重新生成”，
    新文件开始播放后用 toast 确认已生效；文件交付时，延迟和变调的信息气泡说明调整会重新生成文件。确认只看
    `media_output.file_applied`（`sequence`、`item_id`、`av_offset_ms`、`key_shift`）：Rust 只在设置重建成功
    提交时写入，并只对同一连接和当前曲目投影；序号在本次 Host 进程内单调递增。Host 页面首次收到快照时只记下
    已有的序号，之后每个新序号确认一次。防抖期内撤销的修改、暂停、换歌、断开和重复快照都不会产生确认；暂停中
    修改、按播放后重建的会确认。Remote 不显示这条确认。
- **中断时长**：接收端重新起播（通常 1–3 秒）加上渲染出前几秒所需的时间；整段渲染（一首 4 分钟 720p 歌曲
  在一个服务器 CPU 核上约 5.5 秒，手机更慢）在后台继续，只有读文件末尾的接收端才需要等它完成。
  需要实时生效时使用直播模式。
- companion 不具备 L1 时，文件模式保留 T3 拷贝与音轨换轨，变调和延迟不可用。长 GOP 可正常进入增长文件模式，继续使用配额和生成长度限制。

`pipeline_level`（`media_output` 与 `purek.output` 一致）：

| 状态 | 值 |
| --- | --- |
| 拥有播放的合成连续流（L2），含暂停定格和卡片 | `"L2"` |
| 已启动并拥有播放的直播 L1，或其暂停状态；可由 L1 重新生成的文件输出 | `"L1"` |
| 片源或 companion 不能走 L1 的直播或文件输出 | `"L0"` |
| 本地播放、仅连接、输出已暂停、失败后回到本地、断开后 | `null` |

只有实际启动成功才标记 L1；准备新管线时的过渡快照可能暂报 `L0`，不能据此开放 L1 控件。

## 合成投屏（L2，连续流）

### 与全屏及 Audience 的视觉边界

iOS 和桌面均由 Host 的 `publishCastOverlay` 通过 `/api/cast/overlay` 提交已本地化的点歌标题、至多两项操作反馈、过期时间和状态卡文案。L1 音频处理保留视频包，不包含这些合成图层。L2 生产端按播放阶段选择下一首倒计时、等待、缓存、暂停和失败画面，`cast_session/overlay.rs` 根据输出高度相对 1080p 的比例，用 cosmic-text 和字体资源绘制预乘 RGBA，再与视频合成。缓存按可见内容更新。

| 项目 | 全屏和 Audience | L2 接收端 |
| --- | --- | --- |
| 点歌提示 | `incoming-request.css` 左上 18 CSS px、14px 圆角、主题材质和 500ms 入退场 | 1080p 左上 32px、16px 圆角、固定色板和透明度 |
| 操作反馈（音量、延迟等） | `ui-surfaces.css` 112px 卡片，右侧避让安全区，120ms 过渡 | 1080p 时高 150px、宽至少 150px，右边距 24px，间距 8px。标签由 24px 最小缩至 18px，数值由 40px 最小缩至 28px。仍放不下时向左加宽，完整显示本地化标签和值，按有效期显示 |
| 转场 | 页面按自身播放状态和布局显示，受屏幕比例、字体和减少动态效果设置影响 | 连续流生产端选择状态卡，暂停覆盖保留帧。卡片在提示下方，输出还受编码与接收端缓冲影响 |

浅色、深色、蓝色的 CSS 变量和平台字体没有随模型下发。比较时应固定歌曲、输出比例、语言和主题，对齐同一节目时间戳，分别采集全屏、Audience 和实际接收端的稳定帧和切歌序列。先验证文案、可见期限、长标题截断、卡片位置与层级，再评估共享布局参数和参考帧。模拟接收端测试无法验证真机的时序和画面。逐帧复制 CSS 动效需要另行评估编码时钟、帧预算及移动端功耗。

### 连续流生命周期

电视画面选“合成”时，接收端整场只收到**一个**直播地址（一次 `SetAVTransportURI` + `Play`），之后不再收到
任何控制命令。歌曲、暂停画面和换歌卡片都由发送端生成，拼成一条连续的 MPEG-TS：这是模拟镜像，电视看到的
就是“播放器”此刻的画面，Host 的操作在“生成领先量（2.5 秒）加电视缓冲”之后出现在电视上。

- **画面内容**：
  - 歌曲：视频按比例缩放进固定的会话画面（加黑边），叠加 Audience 窗口的提示：新点歌提示（左上）和操作反馈
    卡片（右侧）。内容和位置与 Audience 窗口一致，像素和动画不追求一致。
  - 暂停：定格在暂停处的那一帧，中央显示“已暂停”，声音静音；继续播放从定格处接着放，不跳也不重复。
  - 换歌：歌曲自然结束后显示整屏“下一首”卡片（标题、点歌人、倒计时、之后的最多三首），时长等于 Host 的
    换歌间隔设置；为 0 时直接切歌。自然结束时，在卡片之后推进队列。手动切歌先按队列顺序选定下一首，
    倒计时结束后开始播放同一首。
    首帧绘制前按会话时钟计算剩余秒数，向上取整。补齐末帧静音期间保持显示 1 秒，避免短暂显示 0 秒。
    发送端在进入卡片时持久化上一首的结束时间。下一首在已接纳的投屏流生成首个可播放关键帧后才记为开始，
    电视侧的额外缓冲时间另计。
  - 等待：没有当前歌曲时显示“等待点歌”，当前歌曲还在缓存时显示缓存进度；歌曲就绪后自动开始。
  - 播放失败：一首歌无法生成时显示 3 秒“无法播放”卡片，然后切到下一首；连续三个片段失败则停止输出并
    回到本地播放（与其他本地管线失败相同）。
  - 卡片文字由 Host 页面按界面语言随覆盖层一起下发（`labels`），未下发时用中文默认值。
- **Host 操作**：暂停、继续、跳转、下一首、变调、延迟、音量和换音轨都只改变生成内容，不向电视发送 Pause、
  Seek 或新的地址。电视遥控器上的暂停会让 Host 也暂停（随后发送端让电视继续读取定格画面）。
- **拼接**：每个片段（歌曲、定格、卡片）是一次 L2 生成，复用 L1 的音频处理和控制；片段的 PCR/PTS/DTS
  整体平移到会话时钟上（`cast_session/splice.rs`），下一片段首个 AAC 帧紧接上一片段已送出的音频末端。
  每个片段以带 PAT/PMT 和 SPS/PPS（MPEG-2 为序列头）的关键帧开头。连续计数器由每个 HTTP 读者重写。
  L2 每帧 AAC 独立成 PES，每包排空复用器。先发覆盖视频呈现时刻的音频，再发该画面。
  取消定格或卡片时，继续送出整帧静音，直到覆盖最后一帧的显示区间（按实际帧间距估计，最多多等约 100 ms 媒体时间）。
  切换只在包之间生效，按直播缓冲区已接收的 AAC 末端续接，新片段的音频有短暂淡入。断开整个直播仍立即取消。
- **诊断**：`diagnostics.cast.output` 和 `recent_outputs` 中的 `composite_timing` 只含数字。
  `lead_ms` 是已生成音频末端相对会话时钟的领先量（不含电视缓冲），`min_lead_ms` 是约每 500 ms 采样的最小值。
  最小值跳过起步的 2.5 秒和首帧音频前的采样，尚无有效采样时为 `null`。
  `segments_finished` 统计已送出音频的结束片段，`last_audio_gap_us` 和 `total_audio_gap_us` 记录最近片段及累计的
  AAC 时间戳缺口和末帧呈现时刻未被音频覆盖的时长。未发送的编码器预读和电视端实际播放状态不在统计范围内。
  `silent_cuts` 是取消定格和卡片的次数，`last_silence_fill_us` 和 `total_silence_fill_us` 分别为最近一次及累计
  在切换请求触发包之后多送的静音时长。此时音频已经覆盖末帧则记 0。
- **传输码率**：编码计划标注的是视频目标码率。另有 AAC（目标 192 kbps）、TS 封装和节目表开销。
  L2 保留复用器内部的恒定码率时钟和帧间 PCR，在交给直播缓冲区前仅去掉 PID `0x1fff` 的空包。
  HTTP 按媒体时间交付，实际带宽随内容变化，定格和倒计时也适用。L0、L1 的复用策略不变。
- **编码**：会话画面在整场内固定，接收端解码器不会遇到尺寸变化。
  - **平台编码器**（外部单元）：Android 用 MediaCodec 解码到 SurfaceTexture，OpenGL ES 画视频和覆盖层到
    H.264 编码器的输入 Surface，MediaCodec 硬件编码；画面不经过 CPU。定格和卡片也走同一条 GPU 管线
    （`HostCastCompositor` 的 `SOURCE_HOLD`／`SOURCE_BLANK`）。1920×1080，8 Mbps。
  - **companion 转码**（`media-libav/composite.c`）：Windows 的 FFmpeg 构建开启 Media Foundation，用系统
    H.264 编码器 `h264_mf`（先硬件 MFT，再软件 MFT），1920×1080，8 Mbps；其他桌面没有随包的 H.264
    编码器，用软件 MPEG-2，1280×720，7.5 Mbps。companion 自带双线性缩放和全范围到有限范围的转换
    （构建不含 swscale），源最大 4096×2304。`BmL2Request.source` 选择 `PLAY`／`HOLD`／`BLANK`；
    `HOLD`、`BLANK` 可以没有音轨，由 Rust 渲染静音。
  - 帧率上限 30 fps：歌曲按源帧率（高于 30 时减半），定格和卡片为 30 fps。
- **覆盖层接口**：Host 页面在合成投屏期间 `POST /api/cast/overlay`，只在内容变化时发送；Remote 调用为 403。
  字段：`toast`（`key`、`label`、`title`、`expires_at`）、最多两项 `feedback`（`key`、`label`、`value`、
  `expires_at`）和可选的 `labels`（`next`、`later`、`requester`、`countdown`、`waiting`、`caching`、`paused`、
  `failed`、`finished`，各不超过 40 字；`{name}`、`{n}` 为占位符）。时间为纪元毫秒，最多比当前晚 60 秒；
  含控制字符或超长时 400。Rust 优先使用 Host 资源中的思源黑体，在会话画面尺寸上绘制预乘 RGBA，只在可见
  内容变化（含到期、倒计时秒数）时重画。
- **自动兼容与回退**：以下情况自动改用纯媒体（按设备的交付模式），原因写入 `composite_reason`，Host 的 i 提示
  和设备行显示说明；重新选择电视画面会再次尝试合成：
  - `composite_unavailable`：本机没有可用的视频编码器；`l1_unavailable`：缺少 L1 音频处理；
  - `receiver_rejected`：电视拒绝了直播地址（`SetAVTransportURI`／`Play` 失败）；
  - `receiver_live_unsupported`：20 秒内电视既未进入播放也未读取数据，或在播放前连续报告停止。
  companion 注册了 H.264 时，先以投屏尺寸短编码，检查关键帧和视频包。如果失败且接收端未明确排除 MPEG-2，
  选用 720p MPEG-2，`pipeline_reason` 记录 `h264_encoder_unavailable`，继续使用 L2。没有合适的编码器时
  按 `composite_unavailable` 改用纯媒体。投屏地址在实际首段缓冲出关键帧后发布，发布后不在同一地址切换编码器。
  已播放后电视连续三次报告停止时，发送端重新下发一次同一地址；仍失败则按接收端不可达处理。
- **切换**：纯媒体与合成可在连接中随时切换（设备行的“电视画面”），保持同一个接收端连接和纯 K 注册：
  切到合成时结束当前单曲输出、发布连续流；切回纯媒体时结束连续流、从当前位置重新发布单曲输出。关闭输出
  或断开时与纯媒体相同，回到本地播放（含双屏的 Audience 窗口）并恢复位置。
  切回纯媒体时重新读取设备保存的交付方式。电视通过 SOAP 拒绝直播启动时暂停输出，保留连接和纯 K 登记，
  提示用户可选文件模式并重新开启投屏输出。
- **状态**：`media_output` 的 `picture`、`composite_encoder`（`android_mediacodec`、`media_foundation_hardware`、
  `media_foundation_software`、`videotoolbox`、`mpeg2_software`；首段报告实际编码器前为计划值
  `companion_h264`／`companion_mpeg2`）、
  `composite_reason` 和 `receiver_capabilities`（见下）；`pipeline_level` 为 `"L2"`。Host 位置按“会话时钟减去
  生成领先量和约 1 秒接收端缓冲”换算到电视正在显示的歌曲位置；歌曲时长取自片源。

### 接收端能力

连接后 `media_output.receiver_capabilities` 汇总电视在 `GetProtocolInfo` 中声明的格式和门店自检的结论：

| 键 | 含义 |
| --- | --- |
| `declared.ts` | 声明了 MPEG-TS（`video/mp2t`、`video/vnd.dlna.mpeg-tts`、无档次的 `video/mpeg`，或 `MPEG_TS*`／`AVC_TS*` 档次）；`MPEG_PS*` 不算 |
| `declared.h264`、`declared.mpeg2` | TS 中的 H.264（`AVC_TS*` 或无档次）、MPEG-2（`MPEG_TS*` 或无档次） |
| `declared.mp4` | 声明了 `video/mp4` |
| `declared.live` | 自检学到直播可用（`yes`）、只能文件（`no`）或未自检（`unknown`） |
| `composited_codec` | 已启动时为当前编码，否则为平台预估。有平台编码器或 Windows 预估为 `h264`，否则为 `mpeg2`。 |
| `missing.pure`、`missing.composited` | 当前声明为 `no` 的必需项（纯媒体需要 `ts`；合成需要 `ts`、`composited_codec` 和 `live`） |

值为 `yes`、`no` 或 `unknown`；电视未返回协议列表或含通配符时为 `unknown`，不算缺少。Host 的投屏 i 提示
显示“电视能力”一行和当前画面缺少的项，设备行在合成画面缺项或被回退时显示说明。

| 平台 | 合成路径 | 验证 |
| --- | --- | --- |
| Android | MediaCodec 解码 → GLES → MediaCodec 编码（含定格和卡片） | 模拟器设备测试；硬件编码器、发热和耗电需真机 |
| Windows | `h264_mf`（硬件 MFT 优先） | 需要 Windows 机器或 CI；本机只能确认构建配置 |
| Linux | 软件 MPEG-2 720p | 本机端到端测试（模拟接收端） |
| macOS、iOS | 共享 libav VideoToolbox H.264 1080p；兼容 MPEG-2 720p 回退 | Apple 构建及真实接收端尚未验证 |

模拟接收端测试和本机 MPEG-2 结果不能当作电视兼容性证据：电视是否接受 MPEG-2 TS、长时间连续流和片段边界
的时间戳跳变、硬件编码器的码率控制，都需要真机验证。

## Android

Android APK 使用 NDK 构建同一 libav/companion（R1 投屏合流、next 的 L0/L1 与原生 Signalsmith）。
启动只从系统提供的 `nativeLibraryDir` 加载，独立协商 ABI 与构建事实；投屏和独立管线需要投屏合流与 L1
同时可用。companion 缺失、加载失败、协商失败或 JNI 取路径失败**只让投屏与 libav 媒体能力不可用**
（`cast_backend_unavailable`），Host 照常启动；缓存规范化和媒体检查保留 Rust 兼容路径并记录原因。
桌面同样如此：已连接时本地管线失败只暂停输出、保留连接和登记，并恢复本地播放。
构建、16 KB 对齐、`libc++_shared.so` 的 RELRO 例外、源码包分发、样片开关、失败负缓存和音画起点变化
见 [android-libav.md](android-libav.md)；前台服务、Wi-Fi／多播锁和热状态见
[android-host-beta.md](android-host-beta.md)。AAC 软件编码与 DSP 的 CPU、发热、耗电以及后台行为需真机
对照，不能由桌面或交叉编译结果推断；能力标记继续保持实验状态。

## 网络与隐私边界

- 所有网络 XML（设备描述、SSDP、授权 SOAP／Fault、能力查询与媒体控制回复）只经过一个入口
  `rust/src/dlna_policy.rs` 的 `bounded_xml`：按类型限制字节数（描述 1 MiB、SOAP 64 KiB、SSDP 16 KiB），
  线性预扫描限制嵌套 64 层（根为第 1 层，自闭合元素也占一层），XML 节点上限 8192；识别注释、CDATA、
  处理指令和属性引号，引号内的 `<` 也视为无效，拒绝 DTD 和无法安全识别的标签。超限返回结构化错误，
  不截断后继续解析，也不回显原始 XML。
- 普通 DLNA 描述地址和纯 K 二维码地址只接受局域网 IPv4（私有、共享 100.64.0.0/10 等），公网 IPv4 一律拒绝。
  纯 K 二维码解析容忍大小写、端口、路径和编码变体，以及片段；描述路径只追加一次。不跟随 HTTP 重定向，
  URL 不得含凭据。
- 纯 K 登记前后只比较 UDN；授权后服务列表变化是预期情况，以授权后的描述为准。登记报文带 XML 声明。
  健康检查容忍暂时失败，连续五次失败或 UDN 改变才释放；近期有实际交付时延长容忍。SSDP 代公告尽力而为，
  失败不撤销登记。取消、断开、generation 替换和取消自检都等待撤销（`Enable=0`）完成，不依赖 Drop。
- 设备地址、控制地址、UDN、二维码内容、Token、授权链接、流 URL 和原始协议响应不进入公共状态、日志、
  诊断导出、验证记录或截图。设备型号、固件和经过脱敏的网络拓扑可记录；不要附带门店名称、房间编号或
  无关局域网地址。

### 诊断

Host-only `/api/cast/report` 的 `lifecycle.platform` 提供 Android Activity、服务状态、请求和已应用模式、停止原因与锁状态。
`delivery` 提供当前管线等级、原因、媒体交付代次和 `first_get_written`。该标记表示发送端已向该代次
的 GET 写出媒体字节，不能代替接收端画面或声音确认。仅建立连接时标记仍为 false；历史取流事件见有界的诊断跟踪。


投屏会话使用 `rust-runtime/src/dlna/diagnostics/` 的分阶段轨迹（最近六次连接，当前与上一次输出），
由“复制诊断报告”、诊断 ZIP 的 `diagnostics.cast`／`diagnostics.cast_self_test` 和 `/api/cast/report` 输出；
`diagnostics.purek` 只是兼容摘要。失败阶段区分媒体准备、控制命令、电视未拉流、拉流被拒绝或中断、
已写入但未确认播放、播放随后停止。“已写入”只表示数据进入本机套接字。
诊断 ZIP 只在 `diagnostics.cast.json` 里写一次类型化投屏报告（不经过通用脱敏，它本身只含类型化字段）；
`runtime-state.json` 的 `diagnostics.purek`、`diagnostics.cast`（以及相同时的 `diagnostics.cast_self_test`）改为
`{"exported_as":"diagnostics.cast.json#/diagnostics/cast"}` 这样的引用，`#` 后是 RFC 6901 JSON Pointer。
其他未类型化的数据仍按通用敏感键规则整段隐藏，包括名为 `previous_sessions`、`session_evidence` 的键。

Host 可在投屏管理面板点“出问题了”。`session_evidence.problem_marks` 保留最近 32 个会话相对时间、输出 ID 和播放代次。
`recent_outputs` 的每段包含进入和结束原因（`entered_by`、`ended_by`，在播时后者为空）、预取命中与准备耗时、
最后 16 次轮询（`last_polls`）以及最近 32 次曲终判定（`end_attempts`，按段编号，含原始与采用的位置和时长、
状态、交付情况、冻结样本数、结果和拒绝原因）。`eof_gap` 从自然结束开始记录接收端状态及相对毫秒数，
最多保留 16 条。先每 250 毫秒采样 4 次，再每 2 秒采样 12 次，发 Stop 时结束采样。
`stop_ms` 和 `set_uri_ms` 分别表示到下一段发 Stop 和 SetURI 的时间，尚未发出时为空。
空档采样只供诊断，不参与监测、重试或推进队列。Stop 后的状态见下一段的 `transition`。

导出时所有设备 key、UDN 摘要和未知服务摘要用每次会话新盐的 HMAC-SHA256 重新散列；
`friendlyName` 只给摘要、长度和截断标记；品牌按白名单归类，型号经过净化。轨迹不包含接收端或本机地址、
流 URL 与能力令牌、房间标识、二维码内容、授权链接、Cookie、凭据、HTTP 正文或 SOAP 负载。
完整规则见 `rust-runtime/src/dlna/diagnostics/README.md`。

## 门店自检

门店里只有一次机会收集数据，因此兼容性测试在产品内一次跑完、生成脱敏报告。入口在 Manage 弹窗的设备行
（快照有 `cast.self_test` 时显示）；`POST /api/cast/self-test/start` 只接受 `{generation, device_key}`，
代次不符返回 `cast_self_test_stale`，`device_key` 为空表示由服务端自动发现。没有第二个纯 K 输入：
凭据只来自 `/api/purek/prepare` 已准备的房间，并且只挂到位置等于该房间描述地址的设备行上；
不匹配时照常按普通 DLNA 测试，同时在快照 `self_test.purek_room_unmatched`、报告
`environment.purek_room_unmatched` 和弹窗中明确提示。自检与本地 L1 管线、connect、纯 K prepare 和
待处理的投屏互斥。

| 阶段 | 内容 |
| --- | --- |
| S0 环境 | 平台、网卡与出口地址类别、是否同一 /24、Windows 网络类型、VPN/TUN、Android 网络事实、companion 能力、样片 B 校验；只记录，永远继续 |
| S1 授权前发现 | 逐网卡 M-SEARCH 和 NOTIFY，15 秒；记录设备数量、厂商类别和目标是否在列 |
| S2 纯 K 解析和路由 | 二维码字段是否存在（不记值）、地址类别、出口路由 |
| S3 纯 K 登记 | 授权前后描述、`SetDeviceAuthorization` 的 HTTP 状态和 Fault 码、UDN 是否相同、服务是否变化，再做 5 秒发现；登记失败照样继续 S4、S5，标为未登记试播 |
| S4 能力 | GetProtocolInfo 状态与 sink 类别、GetTransportInfo 基线、服务是否存在；失败只记录 |
| S5 媒体预检 | 样片 A（由缓存歌曲合流）与随包样片 B 的编码参数和校验 |
| S6 矩阵 | 文件／直播 × 样片 A／B 四格，每格 20 秒：Stop、Set、Play，记录拉流和传输状态，再问用户画面、声音和同步（60 秒内未回答记为未回答，不伪造）；四格都没有画面时追加 faststart MP4 × A |
| S7 收尾 | Stop；按用户选择交接或撤销纯 K 登记；写回学到的交付方式和变体；生成报告。取消时也执行 |

- 报告在交接前冻结（`finished_at`），之后的普通播放和取消不改变已完成的报告。
  报告经 `/api/cast/self-test/report` 读取、`/download` 下载；Android 可通过系统分享发送，iOS 可保存 JSON 到「文件」或通过 UIKit 分享。内容按“诊断”的规则脱敏；原生面板、取消、iPad 弹出位置与清理仍需设备验证。
- **`retain_room`**：界面的顺序是 prepare → `/api/cast/disconnect` → start。`disconnect` 的可选布尔
  `retain_room:true` 让普通会话照常被替换、登记照常撤销并等待 release，只保留已授权的纯 K 房间凭据供
  自检重新登记；尚未完成连接交接的 Remote 协助候选（含限时恢复候选）在断开推进房间代次前按原归属清理，
  不因保留参数脱离许可而残留。已交接的连接和后续 Host 代次的房间不受旧候选清理影响。
  已连接的纯 K 房间也可在主动断开时请求保留，供再次检查连接。普通 DLNA 描述地址不保留，非布尔值作为无效请求拒绝。
- 交接（继续投屏）时 `cast.room` 改为实际接管的设备；准备好的房间正是该设备时保留其凭据。
- 样片 B 使用 Kirakara Show 投屏参数的合成测试片（`resources/cast-samples/SOURCE.md`），桌面随包资源目录分发
  （不进前端 dist），Android 作为 APK 资产，iOS 作为只读 `.app` 资源并经现有校验和/范围读取逻辑提供。iOS 样片不得写入可清理的歌曲缓存；IPA 资源检查与接收端实测是不同门禁。对比样片 A 可判断失败来自原片编码还是交付方式。

## 无接收设备的独立管线测试

`POST /api/player/output` 的 `target: "native", experimental: true` 是 Host-only
的明确操作；它复用 Rust AppState、L1 libav 音频处理、控制 generation、曲目／
设置签名和输出平台生命周期。无需建立 Pure K 候选，不发送 SOAP。音量、音调、
音轨、定位、暂停和切歌继续由同一权威控制器处理；回到 `local` 恢复保留的 Web
媒体节点。接收端输出 `purek` 由投屏会话负责，见上文。

`target: "native"` 同时运行一次无接收端的 R1 链路检查（R1 的链路检查并入 next 的管线测试，`cast_session/pipeline.rs`）：把当前缓存歌曲
经 T3 合流成文件 TS，由 T4 发布到回环端点，读取首个 TS 包（同步字节 0x47），并校验随包样片 B。结果在
`cast.pipeline_result`，由设置输出组提供与当前曲目、接收端相关的运行状态（检查中／
缺少缓存歌曲／未通过：原因）。检查通过使用短暂通知。它代替 R2 的“家里预检”，不需要接收端或房间授权；接收端兼容性由设备行上的门店自检负责。
companion 不具备投屏合流时报告 `cast_backend_unavailable`，没有缓存歌曲时报告 `cast_no_media`，
平台未集成样片时报告 `cast_sample_not_integrated`。

Host-only `/api/player/output-preview` 返回当前 generation、period 和私有 HLS 展示地址，
反馈必须绑定当前 generation；URI 不进入公共 SSE、Remote 状态或持久化。
`/media/native-output/` 同时要求 Host 身份，未启用该管线时拒绝读取。每个 Host
生命周期保留一个有界预览会话，暂停／定位／切歌以 discontinuity 换段，保留同一个
本地 MediaSource；退出模式时停止读取和停用端点。预览环形窗口至多 6 段、16 MiB，
并发响应至多 8 个，旧运行不能向新运行写入；不复制整首歌到内存。Host 退出会
取消等待响应。随包固定版本 hls.js 只负责浏览器展示，不替代 Rust 编码/DSP。
仅 producer EOF 不能推进队列；播放列表写入 ENDLIST 后，当前 generation 的实际 ended 观察才可推进。
双屏时 Host 画面静音，Audience 负责播放带处理音频的同一管线。

iOS 的[标准 ARM64 设备构建](../media-libav/REBUILD.md#ios-cast-companion-artifact-check)
通过 xtask 嵌入 L0/L1 投屏组件。iOS 与 Android 共用固定 FFmpeg 源码、编解码配置以及
libav/Signalsmith 实现。iOS 只提供 app 内 framework 的可信路径，Rust Cast Session 与桌面
和 Android 共用 ABI 准入、能力报告、接收端会话和传输。组件只供接收端投屏使用。
独立本机 HLS 在 iOS 仍返回不可用，普通 Web 播放由 WebKit 执行。
试播入口收到本机管线不可用时，提示可继续普通播放或连接兼容的 DLNA 接收端。
iOS companion 使用相同的 Rust L2 连续流、卡片、L1 音频和时间轴管线，
额外编入 FFmpeg 的 VideoToolbox H.264 编码（优先 1080p）及软件 MPEG-2
（回退 720p）；不另建 iOS 投屏实现。H.264 编码启动失败时，只在接收端允许
MPEG-2 TS 的条件下回退；否则沿用现有纯媒体回退。该 Apple 硬编与软件路径
均未完成真实 iPhone/接收端的编译、功耗、热量、同步和长时间验收。
标准签名未申请组播权限，真机若无法 SSDP 发现，可在局域网权限允许时手动输入描述 URL。
软件转码、浏览器或接收器夹具不能替代真实 DLNA／AirPlay 资格验收。

浏览器展示按能力和播放器实现准入：Safari/WKWebView 优先使用系统 HLS；
不提供原生 HLS 的 WebKit 移植不启用本机预览；报告明确不可用并保留原 Web 播放。
Android/Windows 等具备 AVC/AAC MSE 的播放器使用随包固定 hls.js；不按 WebView
版本或 Huawei 等 UA 名称排除。接收端 DLNA 发送不依赖浏览器预览能力。

MSE 展示保留同一媒体源，通过实际缓冲片段的 discontinuity/period 进入新运行，
不会把后端换流当成已经完成了浏览器定位；系统 HLS 使用仅含当前运行的私有播放列表。
MSE 窗口可能先于切换通知读到新周期的 ENDLIST。收到通知时保留该已对齐的列表，
用已缓冲的新周期片段进入播放；若 ENDLIST 属于旧周期，刷新时保留原序号和时间轴参考。
快速重试时保持非重叠的 PROGRAM-DATE-TIME；旧 generation 的播放列表/结束反馈失效。
失败的解码器资源可经明确重试重新加载；不延长防抖或用发送完成推断播完。
同一运行已经记录管线或解码错误时，预览取消／失联收尾保留该原始错误，
不会再用 `purek_output_preview_lost` 覆盖。只有此前没有失败时才记录预览失联；
明确重试创建新运行后，才清除旧错误。

连续输入回归使用连续 PCM 时间轴重新编码的 AAC 夹具；循环流复制产生的
priming 时间缺口不能冒充连续输入。另用实际解码的缺口输入验证 `InvalidMedia`，
不放宽连续性检查或自动插入静音。

## 验证

在仓库根目录执行。带 companion 的命令先用当前平台已准备的 libav prefix 构建测试 companion：

```sh
cargo test --manifest-path rust/Cargo.toml --locked dlna_policy
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib dlna::
cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib native_host::cast_session -- --test-threads=1
cargo clippy --manifest-path rust-runtime/Cargo.toml --features native-host --all-targets --locked -- -D warnings
BILIKARA_TEST_LIBAV_COMPANION=/absolute/owned-companion/libbilikara_media_libav.so npm run test:purek
npm run test:media-output
BILIKARA_TEST_LIBAV_COMPANION=/absolute/owned-companion/libbilikara_media_libav.so npm run test:cast-ui
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- libav-companion --prefix /absolute/prefix --out /absolute/owned-companion --test
BILIKARA_TEST_CAST_COMPANION=/absolute/owned-companion/libbilikara_media_libav_test.so cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib native_host::cast_session -- --ignored --test-threads=1
BILIKARA_TEST_LIBAV_COMPANION=/absolute/owned-companion/libbilikara_media_libav.so npm run test:purek-output
BILIKARA_TEST_LIBAV_COMPANION=/absolute/owned-companion/libbilikara_media_libav.so npm run test:purek-l1
BILIKARA_TEST_LIBAV_COMPANION=/absolute/owned-companion/libbilikara_media_libav.so npm run test:purek-controller
```

以上路径示例用于 Linux；macOS/Windows 使用当前平台的 dylib/DLL 绝对路径（Windows 另把 prefix 的 FFmpeg DLL
复制到 companion 旁）。缺少实际 companion 必须失败，不得跳过。`test:purek-output` 在未设置
`BILIKARA_TEST_CAST_COMPANION` 时使用产品库同目录的测试库；两者都不存在时明确失败。cast_session 的 ignored
测试依赖测试 companion 的进程级故障注入计数，须串行运行。Linux CI 的 desktop-checks 构建测试 companion 并导出
这两个变量。部分 DLNA 用例使用 `127.0.0.1` 以外的回环别名；macOS 本机须先按 [macOS 测试](macos_testing.md) 添加别名，
否则这些用例写明原因后跳过（`BILIKARA_REQUIRE_LOOPBACK_ALIAS=1` 时失败）。

Node 测试启动实际 Rust Host、独立 AppState 和真实 companion；Node 模拟接收端提供设备描述、ConnectionManager
和 AVTransport，并实际拉取、解析输出 TS（DTS/PCR、PAT/PMT、连续计数、ADTS 帧和音画时长）。
next 的浏览器测试只在 Linux 运行，Windows 上的跳过不算通过。

### 普通 DLNA 模拟验证

普通 DLNA 与纯 K 共用准备流程：在 Manage 弹窗或 Remote 协助的高级入口输入完整设备描述 URL，例如
`http://192.168.1.10:8200/description.xml`，经 `/api/purek/prepare` 准备后由 `/api/cast/connect` 连接；
也可以直接选发现得到的设备行。普通 DLNA 没有二维码、微信授权或 `SetDeviceAuthorization`。
手动连接时，本机继续播放，直到设备描述和接收端准入检查通过。若描述返回表示授权门禁的空 HTTP 204，
界面会提示检查设备地址或在电视提供二维码时走现有扫码授权流程。

```bash
BILIKARA_TEST_LIBAV_COMPANION=/absolute/prefix/bin/libbilikara_media_libav.so npm run test:dlna
```

`npm run test:purek-controller` 同时验证纯 K 与普通 DLNA 两种路径；普通 DLNA 分支收到
`SetDeviceAuthorization` 即失败。检查包含 SOAP namespace、`InstanceID=0`、`Speed=1`、
Stop → SetAVTransportURI → Play、DIDL 被拒后的空元数据重试、文件模式 Pause／Play／Seek 保持 URI、
下一首、接收端 EOF、本地恢复，以及 14 种能力声明的实际试播。可设置绝对路径
`BILIKARA_TEST_DLNA_EVIDENCE` 保存脱敏的动作计数、TS 字节数和检查项 JSON；报告不包含媒体 URI、
设备地址或授权信息。这是控制与拉流模拟，不是 UPnP 认证，也不替代物理设备的 G2/G3 验收；模拟通过
不会把 `qualified` 或任何实机能力标记改为 true。

### 实机验收

正式启用能力或进入下一产品化阶段前必须保存经过脱敏的实机记录，运行结果保存在忽略的 `.tmp/` 或仓库外。
门店自检报告是首选证据（见“门店自检”）。G0 检查服务存在性与 `sink_formats`；G1 比较文件与直播、样片 A 与 B；
G2 用单 URI 连续播放至少三十分钟并记录首帧、缓冲、暂停和重连；G2b 测切歌和跳转；G3 在真实房台执行两种
offset 模式的 +150 → 0 → −150ms、音轨和变调操作，核对画面、音响、P50/P95 调节延迟（含上述约 1.9 秒的
交付预留）；G4 决定正式支持范围。没有实测值时保留 `null` 和 `false`。

libav 必须检查对应平台 CI 产物中的 `records/config_components.h`，确认 `CONFIG_MPEGTS_MUXER`、
`CONFIG_AAC_ENCODER`、`CONFIG_H264_MP4TOANNEXB_BSF` 均为 `1`。产品中不得执行 FFmpeg/ffprobe 程序。

`GetProtocolInfo` 的 Source/Sink 含义与 CSV protocolInfo 格式依据
[UPnP ConnectionManager:3](https://www.upnp.org/specs/av/UPnP-av-ConnectionManager-v3-Service-20101231.pdf)。

## 移植来源与替换清单

本子系统由 bilikara R1（桌面，T1–T9）和 R2（Android，A1–A7）移植，源树 `b49e1ae`。原则：协议、合流、
HTTP 端点、会话、自检和诊断以 R1 为准；界面合同、Remote 协助、扫码、L1 变调和 Android 平台层以 next 为准。

| 模块 | 去向 |
| --- | --- |
| `rust/src/dlna_policy.rs`（R1 T1） | 新增；合入 next B8 的 XML 边界（节点 8192、引号内 `<` 无效），成为唯一网络 XML 入口 |
| `rust-runtime/src/dlna/{discovery,control}.rs`（T2） | 替换 next `purek.rs` 的单 socket 发现和 `purek/renderer.rs`；逐网卡发现、不按厂商过滤、开播前 Stop 错误一律忽略、GetProtocolInfo 不拦截 |
| `media-libav/cast_mux.c`、`cast_audio.c`（T3） | 新增；与 next 的 `live_ts.c`、`live_audio.c`、`stretch.cpp` 同在一个 companion，同名辅助函数改为 `cast_*`。普通投屏走 cast_mux，L1 保留 next 的管线 |
| `rust-runtime/src/dlna/cast_http/`（T4） | 替换 `purek/stream.rs`（403/409、写超时）；新增给 L1 用的外部生产者接口 |
| `native_host/cast_session/`、`app_state/cast*`（T5） | 替换 `purek/controller.rs` 和 `purek/output.rs` 的 L0 发送；`media_output`、`player_control_command`、`purek`、`ktv_assistance` 改为投影 |
| `dlna/diagnostics/`（T7a） | 替换 `purek/trace.rs`；`diagnostics.purek` 改为兼容摘要 |
| `cast_session/self_test/`、`resources/cast-samples/`（T8、A4） | 新增 |
| `rust-runtime/src/dlna/purek/`（T9） | 替换 `purek/protocol.rs`、`purek/health.rs` 和房间登记；`/api/purek/prepare`、`/decode` 与 `purek/assistance.rs` 改接它 |
| `purek/capabilities.rs` | 删除；sink 声明只作诊断参考 |
| `purek/output.rs`（L1 部分）、`purek/preview.rs` | 保留，独立 L1 移入 `native_output`；投屏中的 L1 经 `cast_session/l1.rs` 接 T4 |
| `static/purek-room.js/.css`、`index.html` | 保留并扩展：R1 设备行、发现、交付方式、手动地址、自检入口、链路检查行。R1 的 `cast.js` 拆入其中 |
| `static/cast-self-test.js` | 新增（T8），从设备行进入 |
| `static/media-output.js/.css`、`native-output.js`、`ktv-scanner.js`、`ktv-remote.js` | 原样保留（公网 Remote 同步 `media-output`） |
| `src-tauri/src/presentation.rs` | 加入网络 renderer 互斥（T6） |
| `xtask/src/android_libav.rs`（A1） | 以 R2 为底（固定 prefix、无路径泄漏、RELRO 检查），开启 Signalsmith，允许 `libc++_shared.so`；源码包改为 APK 旁单独分发 |
| `native_host/android_media.rs`、`experimental_libav/load_cache.rs`（A2） | 合并；companion 失败不再阻止启动，失败负缓存 |
| `HostMediaPlayback.kt`、`HostCastPlatform.kt`、`cast_platform`（A3） | 逐段合并到 next 文件；组播锁改为发现租约，lease 防旧通知 |
| `HostLoginLink.kt` | 保留 next，合入 R2 的授权链接放宽；`HostRoomAuthorization.kt` 用 next 版 |
| `scripts/android_media_check.mjs`（A7） | 新增；六库检查、外部源码包、样片哈希 |
| R2 的 `cast-android.js`、“我的”卡片、`HostCapture.kt`、`android_capture.rs`、`qr_capture.rs` | 不移植；扫码用 next 的 `ktv-scanner`，入口用 next 的输出组 |

## 测试映射

改写只把断言换成 R1 的行为，不放宽、不删除；被替换实现的旧 Rust 测试由 R1 对应层的测试覆盖。

| next 门禁 | 移植后断言 |
| --- | --- |
| `test:purek`（`purek_room`、`ktv_scanner`、`ktv_assistance`、`ktv_assistance_browser`；另含让给房台的 `purek_yield_ui_browser`、`purek_yield_ui_frontend_browser`，见表后说明） | `purek_room` 改调 `/api/cast/*` 并断言 R1 的放宽规则（大小写、端口、片段、100.64/10）、公网 IPv4 拒绝和只比 UDN，错误为对应的 `cast_purek_*` 分类；`ktv_assistance` 只把 state/probe/disconnect 的传输改为 `/api/state` 与 `/api/cast/*`，身份、邀请、授权、隐私断言不变；`ktv_scanner` 原样 |
| `test:purek-output`（`purek_output`、`purek_monitor`） | 不因来源与描述地址不同而拒绝（公网来源仍 403）、不 409（第五个 GET 关闭最旧的）、停读 3／10 秒可继续、15 秒无进展才断开；文件模式 HEAD 长度、Range 206/416；直播忽略 Range、从关键帧加入；监测改为 R1 规则（UPnP 错误不断开，真实断线 8 秒静默 + 4 秒恢复）；完整运行 T4 的真实 companion 用例 |
| `test:purek-controller`（`purek_controller`、`purek_compatibility`） | R1 的起播、文件模式 Pause／Play／Seek 保持 URI、下一首、自然结束、断开恢复；14 种能力声明逐项实际试播，查询结果不阻止试播，`qualified`／`supports_*` 仍为 false；SetURI 被拒时清理会话并恢复本地 |
| `test:purek-l1`（`purek_l1`、`native_output_browser`） | 独立 L1 原样保留；另经 T4 直播供流（`cast_l1_receiver.mjs`），断言调整不换 URI、换轨推进播放代次、频率和增益实际变化、迟加入读者从关键帧开始 |
| `test:purek-l1` 的合成用例（`cast_l2_receiver.mjs`） | 连续流：切到合成后整场只有一次 `SetAVTransportURI`、暂停/跳转不发给电视、画面依次为视频→定格→视频→3 秒卡片→下一首、帧时间单调且无空洞、定格和卡片静音、变调生效、下一首恢复原调、覆盖层出现在视频上、缩放加黑边、切回纯媒体；Remote 不能发覆盖层 |
| `test:media-output`、`ios_output_ui_browser` | 原样通过；投影层保证字段合同 |
| `test:cast-ui`（`cast_browser`、`cast_full_host_browser`、`cast_self_test_browser`，也在 `test:host-experience` 中） | 新增：Manage 设备行、偏好冲突、发现 busy、几何与三语、自检弹窗、`retain_room` 顺序、链路检查行、DSP 禁用原因 |
| `test:android-libav`（`android_libav`、`android_cast_samples`）、`android_media_check` | 新增或扩展：真实 NDK 构建、六库 ELF、外部源码包、样片哈希与 Gradle 开关 |
| Rust `dlna::`、`native_host::cast_session`（含 ignored） | 新增；`purek/tests.rs` 中 B8 的 XML 测试移到 `dlna_policy_xml_tests`，QR 解码与 Node 启动夹具保留原名 |
| R2 `cast_android_browser` | 不再适用（Android 卡片未移植），由 next 移动端输出组测试覆盖 |

让给房台 / 继续 bilikara 的界面测试分两份。`purek_yield_ui_browser` 用实际 Rust Host、实际 L1 companion
和独立的 KTV 接收端夹具（监听真实私网地址），由 Rust 产生 `room_handoff`、`handoff_binding` 和
`/api/cast/yield|resume` 的结果。测试只操纵接收端：在 GetPositionInfo 的 TrackURI 里报告别的媒体来触发 foreign
（Rust 依据 TrackURI 判断，GetMediaInfo 的 CurrentURI 保持不变）；断开连接、不应答任何请求，使接回检查失败为
`purek_network`（不覆盖等待到超时的分支）；暂扣应答以观察真实的 resuming。接收端只监听所选私网地址、只接受本机请求，
也只拉取本次 Host 的媒体地址。缺少 companion 时失败，不跳过。`purek_yield_ui_frontend_browser` 只覆盖 Rust 无法按需复现的前端时序与映射
（回包先于或晚于快照、15 秒无进展、stale/busy/403、各接回错误码文案、Remote 写入与让出竞争），这些用例拦截交接字段，
但使用 Rust 的六字段绑定和回包形状。两份都在 `test:purek`，因此进入 CI 的 shared 组。
