# 公网 Remote 的网络连接与 TURN

公网网页能打开、房间能创建，只表示网页和信令服务可达。手机控制使用 WebRTC DataChannel：Host 和 Remote 先通过信令交换 offer、answer 与 ICE 候选，再由浏览器建立加密连接。队列、状态和控制命令不经过信令 Worker。管理员配置 TURN 后，这些加密数据可以经过 TURN 中继。

在 Host 本机打开自己的公网链接，不能证明另一台设备、另一网络或公共 Wi-Fi 可连接。同一 Wi-Fi 下局域网 HTTP 失败也不足以确定原因：客户端隔离、访客网络、防火墙、地址选择和路由都可能有影响。应分别确认网页、信令、ICE、密码和身份阶段。仅有 ICE 失败不能诊断 AP 隔离。

## 连接阶段与诊断

| Remote 显示 | 含义与排查方向 |
| --- | --- |
| 正在连接 | 信令 socket 尚未建立；检查服务、房间和网络可达性。 |
| 等待 Host 提供连接信息… | 信令已连接，尚未收到 Host 的 offer；不能据此认为设备间网络已连通。 |
| 正在建立设备连接… | 已开始 offer / answer、ICE 与 DataChannel；网络限制或中继不可达可能阻止这一步。 |
| 正在认证… | 两条 DataChannel 已可用，Host 正在验证密码并接纳 peer。 |
| 正在同步状态和身份… | 已认证，仍需获取首次状态并完成身份登记或恢复。 |
| 正在等待 Host 恢复… | 曾经连上，连接中断后正在自动重连。 |

全部应用步骤完成才算就绪；ICE connected 或 `auth.ok` 本身不算。每个阶段有自己的期限和固定错误代码，传输失败、密码错误、认证限流、房间过期、Runtime 拒绝和身份冲突各自处理。不要用统一加长等待来掩盖连接故障。

连接诊断只保留相对阶段耗时、ICE 与通道状态、选中的候选类型、传输与 relay 协议以及固定失败代码。只有实际选中的候选对包含 `relay` 才能说此次连接使用了中继；配置了 TURN 或收集到 relay 候选都不能证明。浏览器未提供的统计记为 `unknown`。统计只在阶段转换时读取，没有持续轮询。

诊断不保留 SDP、候选地址、房间链接 / token、密码、TURN 用户名 / credential、个人名字或 provider secret。不要把完整浏览器控制台、带二维码的截图或网络请求头当成可公开分享的诊断包。Host 的「设置 → 高级与系统维护 → 诊断信息」包含最近的连接事件；查看 Remote 本次连接时，在浏览器开发者工具读取 `BilikaraInternetRemoteDiagnostics.getSnapshot()`。

## 管理员可选 TURN 配置

未启用时使用 `stun:stun.cloudflare.com:3478` 和直连。启用后，信令服务下发的有期限配置替换默认 `iceServers`，`iceTransportPolicy` 为 `all`，直连、反射和中继之间由 ICE 自动选择。不需要用户开关，也不根据 Wi-Fi 名称或一次局域网失败判定 AP 隔离。`relay` policy 仅用于受控诊断。

AP 隔离场地需要管理员提供两端都能访问的 TURN；UDP 不通时需提供 TCP / TLS 入口，并验证场地实际允许这些协议。配置未签发、凭据无效和中继不可达应分别排查，不能用强制 `relay`、更换公共 STUN 或增加超时代替。

- TURN 地址必须来自受信任信令服务的管理员配置。房间链接的 query / fragment、Remote 普通请求、localStorage 和 peer 消息不能选择服务器或提供 credentials。
- 长期 provider API key 或 coturn shared secret 留在服务端。浏览器只收到短期 credentials，经 HTTPS / WSS 传送，不写入静态资源、安装包、URL、日志或持久存储。
- 密码认证需要先有 DataChannel，所以短期凭据的下发依靠已有的 Host / join bearer：服务先核对房间、到期时间、socket 的 role / peer、Origin 和请求形状。共享 join token 的持有人可以在密码验证前请求建立传输，这部分成本必须由服务端限流和 TURN 配额约束。

### 独立 Worker 的最小兼容合同

信令 Worker 在独立的私有仓库，部署与归属见[公网资源发布](internet-remote-deployment.md)。它还没有 TURN 支持；以下是待实现的合同。信令服务在已经鉴别的 WebSocket 上发送一个可忽略的服务消息（此例仅说明格式）：

```json
{
  "type": "ice.config",
  "payload": {
    "expires_at": 1790000000000,
    "ice_servers": [
      {
        "urls": ["turn:relay.example.invalid:3478?transport=udp", "turns:relay.example.invalid:5349?transport=tcp"],
        "username": "short-lived-user",
        "credential": "short-lived-credential"
      }
    ]
  }
}
```

- `expires_at` 是 Unix 毫秒，接收时剩余 30～600 秒；最后 5 秒起视为过期，过期后建立新 peer 会失败。它不得晚于房间过期时间。
- payload 至多 16 KiB、4 个 server、合计 8 个 URL，每个 URL 至多 512 字符，不允许其他键。只接受 `stun:`（不带 transport 参数）、`turn:` 和 `turns:`（不能是 UDP）。TURN 条目必须带用户名和密码，各 1～256 字符，不含控制字符或空白；STUN 条目不能带。
- 客户端只接受没有 `from` 的服务消息，服务不得转发 peer 发来的同名消息。服务只发送管理员白名单地址，不允许请求体指定 TURN URL 或 TTL。
- Android App 内的公网 Remote 只使用 443、3478、5349 端口的 TCP / TLS 中继，见 [Android Host](android-host.md#network-boundary)。
- 配置必须在 Host 的 `peer.join` 及 Remote 的 `offer` 之前送达。客户端每次新建信令 socket 都清除旧配置。未启用的 Worker 完全不发送此消息。启用后若签发失败，必须明确发送 `payload: null`，使客户端停止该次协商并提示配置不可用；不得省略消息、返回匿名中继或换成公共免费 TURN。
- 服务必须合并并发签发，复用未过期结果，为每个 socket / peer、房间、来源 IP 和全局设置预算，超限时明确失败，并在房间关闭或过期后停止下发。旧异步结果不得改动新 peer。健康会话不会因配置过期被客户端拆除，状态推送和心跳不触发签发。
- Origin 按 role 区分：Remote 为实际托管的精确 HTTPS origin，Host 为受支持的本地 origin；不能用 `Origin: *` 替代审核，Origin 也不能替代 bearer 鉴权。

**Allocation 寿命需单独验证。** 配置有效期不等于 TURN allocation 可持续的时间；管理员必须测试 provider 的签发与刷新语义，明确长会话行为。`setConfiguration()` 不能续期已有 allocation，关闭房间也不能默认立即撤销已发出的 credentials。用户名带房间 ID 并不会把 TURN 限制为该房间的数据。

生产中保留 relay peer ACL，禁止向 loopback、私网、组播和其他保留地址转发，限制 allocation 数量、带宽和 lifetime，并设置用量预算；本地 fixture 必需的私网许可不能复制到生产。自建 [coturn](https://github.com/coturn/coturn) 是独立运维依赖，不随 bilikara 打包。使用 Cloudflare 托管服务时参见其[短期凭据接口](https://developers.cloudflare.com/realtime/turn/generate-credentials/)和[计费说明](https://developers.cloudflare.com/realtime/turn/faq/)。

`turn:...?transport=tcp` 和 `turns:...?transport=tcp` 分别测试客户端到 TURN 的 TCP 和 TLS。证书必须受系统或隔离测试 CA 信任，不忽略证书错误。443 端口上的 TURN / TLS 不是普通 HTTPS，HTTP 代理或协议过滤仍可能阻止它；本地高端口测试通过不能证明场地允许 443。只允许 HTTPS 代理的场地可能连 TURN / TLS 也不可用；bilikara 没有实现 HTTP / WebSocket 应用数据中继。`all` policy 在 gathering 阶段就申请 relay 候选，即使最终直连也可能消耗少量 TURN 流量；中继不承载歌曲媒体。

## 零生产流量本地验证

```sh
# 配置、生命周期和同步检查
node --test tests/internet_remote_provisioning.test.mjs
npm run test:remote-sync
# 真实浏览器与原生 Host；不隔离网络
npm run test:native-transport
# 隔离的 relay 矩阵
npm run test:native-relay
```

`BILIKARA_TRANSPORT_HOST` 和 `BILIKARA_RELAY_HOST` 选择已构建的原生 Host，未设置时使用当前 Cargo 产物。需要零外部流量时，把前者放进无外网的测试网络。

relay 矩阵需要 Linux 的 user / network `unshare`、`nsenter`、`ip`，Playwright Chromium，coturn 4.5.2，iptables-nft / ip6tables-nft 和 NSS `certutil`。runner 默认在 `.tmp/internet-remote-relay-tools` 查找工具（`BILIKARA_RELAY_TOOLS` 或各自的 `BILIKARA_TEST_*` 变量可指定），不下载依赖，缺少前提时明确报错。这个 coturn 版本只用于可重复的本地实验，不是生产建议。

runner 在自己的 namespace 中建立没有外网接口的服务网络和两个浏览器 peer，信令、资源、STUN 和 TURN 都是本地目的地，规则不修改工作站防火墙。信令使用窄合同 fixture，**不执行私有 Worker 源码**。WebRTC 的 ICE 包不受浏览器拦截控制，由网络栈的出口限制约束。不要用公用 TURN 或远程 Worker preview 代替本地依赖。

| 场景 | 网络与配置 | 必要证据 |
| --- | --- | --- |
| A | 允许直连，无 TURN | 认证、状态、身份和一个无害命令及其结果。 |
| B | 双向直连禁止，信令可达，无 TURN | 有界传输失败和失败 UI，不显示密码错误或虚假就绪。 |
| C | 同 B，本地鉴权 TURN，`all` policy | 实际选中 relay candidate pair，并完成 A 的应用交换。 |
| D-TCP / D-TLS | 同 C，再禁客户端 UDP | 分别记录浏览器实际候选；TLS 必须信任隔离 CA。 |
| E-invalid / E-unavailable | 禁止直连，凭据无效或 relay 不可达 | 有界失败，socket / timer / peer / allocation 释放，Host 本地控制仍可用。 |

检查 `.tmp/internet-remote-relay/matrix.json` 中的出口和拒绝计数，不要用报告中的常量证明生产流量为零。缺少 namespace 权限时仍可运行合同检查，但必须标明隔离未覆盖；同一网络栈中的两个浏览器或单独的 `relay` policy 都不能作为 AP 隔离复现。

本地通过只证明该本地模型。应用代码就绪、伴随 Worker 就绪、本地 relay 已验证、公开部署和原场地已验证是五个不同状态，部署及原场地复测需另行授权。
