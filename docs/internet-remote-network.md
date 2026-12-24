# 公网 Remote 的网络连接与 TURN

公网网页能打开、房间能创建，只表示网页和信令服务可达。手机控制使用
WebRTC DataChannel：Host 和 Remote 先通过信令交换 offer、answer 与 ICE
候选，再由浏览器建立加密连接。队列、状态和控制命令不经过信令 Worker。
管理员配置 TURN 后，这些加密数据可以经过 TURN 中继；这不是 Worker 中的
HTTP / WebSocket 命令转发。

在 Host 本机打开自己的公网链接，可能用本机候选就完成连接，不能证明另一台
设备、另一网络或公共 Wi-Fi 可连接。同一 Wi-Fi 下局域网 HTTP 失败也不足以
确定原因：AP / 客户端隔离、访客网络、防火墙、地址选择和路由都可能有影响。
应分别确认网页、信令、ICE、密码和身份阶段。仅有 ICE 失败不能诊断 AP 隔离。

## 连接阶段与诊断

顺序：创建房间 → 信令注册 → offer / answer → ICE 候选与连通性检查 →
DTLS 和两条有序 DataChannel → 房间密码 → Rust Runtime 接纳 peer → 首次状态
→ 身份登记或恢复 → 就绪。

| Remote 显示 | 含义与排查方向 |
| --- | --- |
| 正在连接 | 信令 socket 尚未建立；检查服务、房间和网络可达性。 |
| 等待 Host 提供连接信息… | 信令已连接，尚未收到 Host 的 offer；不能据此认为设备间网络已连通。 |
| 正在建立设备连接… | 已开始 offer / answer、ICE 与 DataChannel；网络限制或中继不可达可能阻止这一步。 |
| 正在认证… | 两条 DataChannel 已可用，Host 正在验证密码并接纳 peer。 |
| 正在同步状态和身份… | 已认证，仍需获取首次状态并完成身份登记或恢复。 |
| 正在等待 Host 恢复… | 曾经连上，连接中断后正在自动重连。 |

全部应用步骤完成才算就绪；ICE connected 或 `auth.ok` 本身不算。失败时保留
固定错误代码和已到达的阶段：传输失败、密码错误、认证限流、房间过期、Runtime
拒绝和身份冲突各自处理。

初始 SDP gathering 最多等待 8 秒。Host 发出 offer 后开始 20 秒传输期限，两条
通道打开后开始 10 秒的密码与接纳期限。Remote 的信令、等待 offer、传输、
状态 / 身份同步各有 20 秒期限，密码阶段 10 秒，首次加入总共 65 秒。它们用于
区分失败阶段，不要用统一加长等待来掩盖连接故障。

房间到期时，Host 关闭房间的全部公网连接；Remote 隐藏分享入口并清除浏览器中保存
的房间密码。Remote 的到期计时在密码认证成功后启动，不触发信令请求或轮询。

连接诊断只保留相对阶段耗时、ICE / gathering / connection 状态、control / bulk
通道状态、选中的候选类型、浏览器提供的传输与 relay 协议，以及固定失败代码。
只有实际选中的候选对包含 `relay` 才能说此次连接使用了中继；配置了 TURN 或
收集到 relay 候选都不能证明。浏览器未提供的统计记为 `unknown`，不要据此推断。
连接统计只在阶段转换时读取，没有持续的 `getStats` 轮询。

诊断不保留 SDP、候选地址、房间链接 / token、密码、TURN 用户名 / credential、
个人名字或 provider secret。不要把完整浏览器控制台、带二维码的截图或网络请求头
当成可公开分享的诊断包。

Host 的「设置 → 高级与系统维护 → 诊断信息」包含最近的连接事件（至多 64 条）。
查看 Remote 本次连接时，在浏览器开发者工具读取
`BilikaraInternetRemoteDiagnostics.getSnapshot()`；它返回上述脱敏快照，不读取或
上传密码。

## 管理员可选 TURN 配置

未启用时使用 `stun:stun.cloudflare.com:3478` 和直连。Cloudflare 的 STUN 地址不
提供 TURN 凭据。启用后，信令服务下发的有期限配置替换默认 `iceServers`，
`iceTransportPolicy` 为 `all`。直连、反射和中继之间由 ICE 连通性检查自动选择：
不需要用户开关，也不根据 Wi-Fi 名称或一次局域网失败判定 AP 隔离。`relay`
policy 仅用于受控诊断。

AP 隔离场地需要管理员提供两端都能访问的 TURN；UDP 不通时需提供 TCP / TLS
入口，并验证场地实际允许这些协议。配置未签发、凭据无效和中继不可达应分别
排查，不能用强制 `relay`、更换公共 STUN 或增加超时代替。

TURN 地址必须来自受信任信令服务的管理员配置。房间链接的 query / fragment、
Remote 普通请求、localStorage 和 peer 消息不能选择服务器或提供 credentials。
长期 provider API key 或 coturn shared secret 留在服务端；浏览器只收到短期
allocation credentials，经 HTTPS / WSS 传送，不写入静态资源、安装包、URL、日志
或持久存储。

密码认证需要先有 DataChannel，所以短期凭据的下发依靠已有的 Host / join bearer。
服务先核对房间是否存在和到期、socket 的 role / peer、Origin 和请求形状。它不
读取房间密码，也不把 Host token 交给 Remote。共享 join token 的持有人可以在密码
验证前请求建立传输；这部分成本必须由服务端限流和 TURN 配额约束。

### 独立 Worker 的最小兼容合同

信令 Worker 在独立的私有仓库，部署与归属见
[公网资源发布](internet-remote-deployment.md)。它还没有 TURN 支持；以下是待实现
的合同，可直接复制的开发任务见
[Worker TURN 接入 prompt](internet-remote-worker-turn-prompt.md)。

信令服务在已经鉴别的 WebSocket 上发送一个可忽略的服务消息：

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

此例仅说明格式，不能用于连接。

- `expires_at` 是 Unix 毫秒，接收时剩余 30～600 秒；最后 5 秒起视为过期，过期后
  建立新 peer 会失败。它不得晚于房间过期时间，房间剩余不足 30 秒时不再签发。
- payload 至多 16 KiB、4 个 server、合计 8 个 URL，每个 URL 至多 512 字符，不允许
  其他键。只接受 `stun:`（不带 transport 参数）、`turn:` 和 `turns:`（不能是 UDP）。
- TURN 条目必须带用户名和密码，各 1～256 字符，不含控制字符或空白；STUN 条目
  不能带。
- 客户端只接受没有 `from` 的服务消息，服务不得转发 peer 发来的同名消息。服务只
  发送管理员白名单地址，不允许请求体指定 TURN URL 或 TTL。
- Android App 内的公网 Remote 只使用 443、3478、5349 端口的 TCP / TLS 中继，见
  [Android Host](android-host-beta.md)。

配置必须在 Host 的 `peer.join` 及 Remote 的 `offer` 之前送达。客户端每次新建信令
socket 都清除旧配置，下一次连接需重新下发仍有效的配置或重新签发。未启用的
Worker 完全不发送此消息，客户端沿用默认 STUN。启用后若签发失败，必须明确发送
`payload: null`，使客户端停止该次协商并提示配置不可用；不得省略消息、返回匿名
中继或换成公共免费 TURN。

服务必须合并同一作用域的并发签发，复用未过期结果，为每个 socket / peer、房间、
来源 IP 和全局设置预算，超限时明确失败，并在房间关闭或过期后停止下发。重建房间
或重连后，旧异步结果不得改动新 peer。健康会话不会因配置缓存过期被客户端拆除，
状态推送和心跳不触发签发或轮询。

Origin 按 role 区分：Remote 为实际托管的精确 HTTPS origin，Host 为受支持的桌面
WebView / 本地 Host origin；不能用 `Origin: *` 替代审核，Origin 也不能替代 bearer
鉴权。

**Allocation 寿命需单独验证。** 配置缓存有效期不等于 TURN allocation 可持续的
时间；provider 可能在凭据过期后拒绝 allocation Refresh。管理员必须测试其签发与
刷新语义，明确长会话行为。`setConfiguration()` 不能续期已有 allocation，关闭房间
也不能默认立即撤销已发出的 credentials：coturn REST 凭据通常靠期限失效，provider
的撤销能力由其服务单独实现和验证。

关闭房间或 Remote 正常退出时，客户端关闭信令、DataChannel 和 peer，浏览器可向
TURN 发送 allocation 删除请求。进程被强制结束或网络突然中断时，已有 allocation 会
保留到服务端 lifetime 届满。

用户名带房间 ID 并不会把 TURN 限制为该房间的数据，泄露的短期凭据仍可能被用来
申请其他 allocation。生产中保留 relay peer ACL，禁止向 loopback、私网、组播和其他
保留地址转发，限制 allocation 数量、带宽和 lifetime，并设置用量预算；本地 fixture
必需的私网许可不能复制到生产。自建 [coturn](https://github.com/coturn/coturn) 是
独立运维依赖，不随 bilikara 打包。

### TCP / TLS 与费用

`turn:...?transport=tcp` 和 `turns:...?transport=tcp` 分别测试客户端到 TURN 的 TCP
和 TLS，并不表示浏览器使用 RFC 6062 的 TCP relay。TURN / TLS 的证书必须受系统或
隔离测试 CA 信任，不忽略证书错误。443 端口上的 TURN / TLS 不是普通 HTTPS，HTTP
代理或深度协议过滤仍可能阻止它；本地高端口测试通过不能证明场地允许 443。

信令与签发请求的成本和 TURN 的中继带宽成本分开计算。`all` policy 会在 ICE
gathering 阶段申请 relay 候选，即使最终直连也可能消耗少量 TURN 流量。中继只承载
状态与控制数据，不含歌曲媒体；预算仍需包含协议开销、重连和恶意 allocation。首次
签发和 TURN gathering 可能增加连接耗时。使用 Cloudflare 托管服务时参见其
[短期凭据接口](https://developers.cloudflare.com/realtime/turn/generate-credentials/)
和 [计费说明](https://developers.cloudflare.com/realtime/turn/faq/)。

严格只允许 HTTPS 代理的场地可能连 TURN / TLS 也不可用。HTTP / WebSocket 应用数据
中继是另一项架构选择，会增加 Worker 的连接、处理和流量成本；bilikara 没有实现它。

## 零生产流量本地验证

普通配置、生命周期和同步检查不需要 coturn、容器或 Rust 重建：

```sh
node --test tests/internet_remote_provisioning.test.mjs
npm run test:remote-sync
```

真实浏览器与原生 Host 的传输检查：

```sh
npm run test:native-transport
```

`BILIKARA_TRANSPORT_HOST` 可选择已构建原生 Host 的绝对路径，未设置时使用当前
Cargo 产物。该命令不隔离网络；要求零外部流量时，由调用方放进无外网的测试网络。

隔离的 relay 矩阵单独运行，其他检查不启动这些资源：

```sh
npm run test:native-relay
# 自选证据目录
node tests/run_native_relay.mjs --output .tmp/internet-remote-relay
```

前提是 Linux user / network `unshare`、`nsenter` 和 `ip` 可用，固定版本的 Playwright
Chromium 已安装，原生 Host 已构建或可离线构建。runner 要求 coturn 4.5.2（Ubuntu 包
`4.5.2-3.1~ubuntu22.04.1`），另需 iptables-nft / ip6tables-nft 和 NSS `certutil`，默认
在 `.tmp/internet-remote-relay-tools` 查找；用 `BILIKARA_RELAY_TOOLS` 指定其他已解包
目录，或分别设置 `BILIKARA_TEST_TURNSERVER`、`BILIKARA_TEST_IPTABLES`、
`BILIKARA_TEST_IP6TABLES` 和 `BILIKARA_TEST_CERTUTIL`。`BILIKARA_RELAY_HOST` 选择
已构建的原生 Host，`BILIKARA_RELAY_CASES` 选择部分场景。runner 不下载依赖，缺少
前提时明确报错。这个版本只用于可重复的本地实验，不是生产 TURN 的建议。

runner 创建一个拥有 user / network namespace 的服务网络，地址 `10.77.0.1`，没有外网
接口或默认路由。两个浏览器 peer 各在自己的 netns，地址为 `10.77.1.2` 与
`10.77.2.2`。A 允许两端互相转发；其他场景由服务网络的 FORWARD DROP 禁止直连。
IPv6 的 OUTPUT / FORWARD 全部禁止，D 再禁止两个 peer 的全部 UDP 出口。服务网络只
允许 loopback 和 `10.77.0.0/16` 出口，并用 TEST-NET 探针与规则计数验证限制生效。
规则只属于这些 namespace，不修改工作站防火墙。

本地 coturn 只监听 `10.77.0.1`：3478 为 UDP / TCP，5349 为 TLS，relay 端口
49160～49175。每个用户最多 2 个 allocation，总数最多 8 个，并限制带宽；全部使用
本次生成的短期鉴权。它只允许向 `10.77.0.1`～`10.77.2.2` 转发，禁止 loopback 和组播。

所有信令、资源、STUN、TURN 和 provider 地址都替换为本地目的地。信令使用窄合同
fixture，**不执行私有 Worker 源码**。WebRTC 的 ICE 包不受浏览器 fetch / WebSocket
拦截控制，这里由网络栈的出口限制约束。不要用公用 TURN 或远程 Worker preview 代替
本地依赖。TLS 使用隔离 HOME / NSS profile 信任本次生成的测试 CA，不更改系统信任。

| 场景 | 网络与配置 | 必要证据 |
| --- | --- | --- |
| A | 允许直连，无 TURN | 认证、状态、身份和一个无害命令及其结果。 |
| B | 双向直连禁止，信令可达，无 TURN | 有界传输失败和失败 UI，不显示密码错误或虚假就绪。 |
| C | 同 B，本地鉴权 TURN，`all` policy | 实际选中 relay candidate pair，并完成 A 的应用交换。 |
| D-TCP / D-TLS | 同 C，再禁客户端 UDP | 分别记录浏览器实际候选；TLS 必须信任隔离 CA。 |
| E-invalid / E-unavailable | 禁止直连，凭据无效或 relay 不可达 | 有界失败，socket / timer / peer / allocation 释放，Host 本地控制仍可用。 |

失败场景在终止后再观察 4 秒，确认没有继续建立信令连接。它不是长时间测试，也不
验证凭据过期、撤销或 provider 回收 allocation。

`matrix.json` 和截图默认位于被忽略的 `.tmp/internet-remote-relay/`。检查其中的出口和
拒绝计数，不要用报告中的常量证明生产流量为零。缺少 namespace 权限时仍可运行合同
检查，但必须标明隔离未覆盖；同一网络栈中的两个浏览器或单独的 `relay` policy 都不能
作为 AP 隔离复现。

本地通过只证明该本地模型。应用代码就绪、伴随 Worker 就绪、本地 relay 已验证、公开
部署和原场地已验证是五个不同状态，部署及原场地复测需另行授权。
