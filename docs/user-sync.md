# Host 账号同步

Host 登录 B 站账号后，可以把点歌者名称、演唱记录、收藏夹 ID 和来源 UID 保存到云端，在另一台 Host 登录同一账号时恢复。入口是「设置 → 账号同步」。

**知道该 UID 的人可以读取、添加或删除这四类数据**，请使用愿意公开的称呼。账号首次登录时默认开启。「关闭同步」只对当前设备上的该账号有效，会停止采集并丢弃本机待传内容，不删除云端数据；清空云端需在「管理账号记录」中点「清空账号」并确认。

「允许 Remote 选择曾用名」默认关闭，开启后手机可以从该账号的点歌者名称中选择。扫码登录完成后会询问，可以勾选「不再提示此消息」。

## 服务地址

在数据目录的 `native-preferences.json` 顶层设置 `user_sync_base_url`，保留其他设置。正式构建默认为 `https://sync.kevinx96.icu`，调试构建默认留空。空字符串停用同步，设置页显示「未配置」。桌面和调试构建可用 `BILIKARA_USER_SYNC_URL` 覆盖。只接受没有路径的 HTTPS 地址，调试构建另可使用回环 HTTP 地址。更改后重启 Host。

## 身份

Host 从登录凭据读取 `DedeUserID`，取得 nav 结果时同时检查 `data.mid`。两者矛盾时暂停同步，显示「账号身份无法确认，请重新登录」。切换账号使旧任务的本机提交失效。

只有当前凭据的 nav 返回 HTTP 2xx，且整数 `code=-101` 或整数 `code=0`、布尔 `data.isLogin=false`，Host 才提示「登录已过期，请重新扫码」。下载或收藏夹等请求返回业务码 `-101` 时，后台合并并发请求，用 nav 复核。确认有效后 10 分钟、结果不明后 60 秒内不重复复核。网络错误和限流保留登录状态，不定时查询。

过期时暂停同步和 Remote 共享，保留待传记录、待核对的删除和已点歌曲的账号归属。原账号已知且同步已开启时，新点的歌仍记入该账号的本机草稿。重新扫码登录同一账号后按原规则恢复。过期状态不写盘，重启后会先显示已登录，直至再次确认过期。此时主动退出再登录会按退出规则清除在唱和排队歌曲的账号归属。

## 记录与归档

- 点歌时，Rust 把歌曲绑定到账号、本场成员的稳定 ID 和点歌者档案。已绑定成员沿用原档案；未绑定成员按 NFC 规范化、去掉首尾空白后的名称匹配档案，没有匹配且有空位时新建。多个成员可以关联同一档案，房间记录仍使用当时的名字。
- 一个账号最多 30 位点歌者。用尽时，点歌页和本场用户页提示关联已有档案，新名称不再记录。
- 已达到 50% 播放进度的歌曲（BV 与分 P）在结束时产生一条演唱记录。成功添加来源或导入收藏夹后记录对应 ID。
- 新记录先留在本机私有 checkpoint 的草稿中。开启新一场时，上一场的草稿才封存为待传批次并上传。继续上一场、单首结束、界面恢复或播放心跳都不上传。
- 登录后先读取云端镜像，叠加本机草稿和待传批次，再补传已封存的批次。「从云端恢复」可手工执行同一过程。恢复不会自动导入收藏夹或来源；在「管理账号记录」中对单项选择「重新导入」或「重新添加」，加入现有拉取队列。

每批最多 512 条、128 KiB JSON，按点歌者、演唱、收藏夹、来源的顺序装批，收到成功确认才移除。网络失败时保留原批，按指数退避和 Retry-After 等待，在之后的登录、归档或手工恢复时重试。

## 合并与保留

| 数据 | 上限 | 保留规则 |
| --- | --- | --- |
| 点歌者 | 30 | 保留已有档案；改名取改名时间较新者，同毫秒按名称字节序；最近使用时间取最大 |
| 演唱记录 | 10,000 | 同一 `event_id` 首次写入生效；按结束时间、`event_id` 降序保留最近的 |
| 收藏夹 | 50 | 按最近导入时间和 ID 降序保留 |
| 来源 | 500 | 按最近添加时间和 ID 降序保留 |

删除点歌者会同时移除该账号下关联的演唱记录，房间历史和导出保留原名。删除和上传依次执行；删除结果不明时，先读取云端核对，不重复删除。其他设备尚未发送的旧数据仍可能在之后写回。

## 在 Host 的统计里看本账号

Host 的 K 歌统计可以选“本账号”：从云端恢复的演唱，加上这台设备还没上传的。未登录时不显示“本账号”，只有本机统计，原因在标题旁的帮助里。它只读 Host 已保存的同步记录，不发送新请求，断网和重启后仍可看。“本机”照旧统计这台设备的历史，两个范围会重叠，不相加。Remote 只有“本机”的统计。

- 快照的 `capabilities.account_history` 只给 Host。`status` 是 `signedOut`、`expired`（登录已过期，重新扫码后恢复）、`disabled`、`unconfigured`、`conflict`、`pending`、`retry`、`deleting` 或 `ready`；`account: true` 才能读取。从未恢复过的账号不可读，不显示为 0。
- `GET /api/stats/summary?scope=account&range=all|30d&access_revision=…`，可加 `singer`。`singer` 用应答里 `profiles` 的 `handle`；应答不含 UID 和同步用的点歌者 ID。
- `access_revision` 随登录、同步开关和 Host 重启变化；`account_revision` 随显示的记录变化。两者只比较是否相同，与快照不同的应答要丢弃。
- 计算规则与“本机”相同。记录只有结束时间，所以按结束时间统计，`totals.sessions` 为 `null`。`records.capped` 表示已达 10,000 条，只含最近的演唱。
- 正在删除的点歌者立即隐藏，清空时整个账号不可读，直到结果核对完。
- 同步记录没有歌名。Host 依次用自己的历史和队列、共享曲库、以前查过的结果补上，仍不知道的 `title` 为空，页面显示 BV 号，并可请 Host 去查。

| 状态码和 `code` | 含义 |
| --- | --- |
| 400 `invalid_stats_query` | 参数不对，或所选点歌者已不存在 |
| 409 `access_changed` | 账号或记录刚变，按新快照重读 |
| 503 `account_unavailable` | 现在不可读，原因见 `status` |

### 补歌名

`POST /api/stats/song-display` 只给 Host 页面用。请求带上所显示统计的 `access_revision`、`account_revision`、`range`、可选的 `singer`，以及 1 至 11 个榜上的 `bvids`。应答的 `songs` 是已知的歌名、UP 主和封面，`pending` 是还没有结果的，`retry_after_ms` 是下次再问前要等的时间。两处都没有的歌查不到，不必再问。

- 每次请求最多查一个视频，整台 Host 每秒最多一次。失败后等 30 秒起，被限流后等 60 秒起，逐次加倍，最多 5 分钟。没有页面请求就不查。
- 只向 B 站请求公开的视频信息，不带登录凭据和账号信息。不在榜上的 BV 号返回 400，错误码与统计相同。
- 结果存在 `cache/.stats-song-display.json`，最多 512 首、30 天，清理缓存时一并删除。它不影响 `account_revision`。

页面和 Host 共用的样例在 `tests/fixtures/account_history.json`。

## 本地验证

- `cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib user_sync` 运行模型和边界测试。
- `npm run test:user-sync` 运行前端契约和桌面、Android 布局的浏览器用例，默认从当前检出构建两种 Host。可用 `BILIKARA_TEST_NATIVE_HOST_BINARY` 和 `BILIKARA_TEST_NATIVE_ALPHA_BINARY` 指定二进制，用 `BILIKARA_BROWSER_EXECUTABLE` 指定 Chromium，用 `BILIKARA_USER_SYNC_SCREENSHOTS` 指定截图目录。

### 手动运行 D1 端到端测试

该测试不在 CI 中运行。它启动两个隔离的 Host、临时 Miniflare D1 和回环 B 站夹具，需要独立 Worker 仓库的检出。准备 Node 24、本仓库指定的 Rust 工具链和本机原生构建依赖，在两个检出目录分别执行 `npm ci`；Worker 的锁文件提供 Miniflare、Wrangler、TypeScript 和 workerd。

`BILIKARA_TEST_USER_SYNC_WORKER` 是 Worker 检出目录的绝对路径，其中须有 `wrangler.jsonc`、`src/`、`migrations/` 和已安装依赖的 `node_modules/`。在 Host 仓库根目录执行：

```sh
export BILIKARA_TEST_USER_SYNC_WORKER=/path/to/bilikara-user-sync
node scripts/ci_tests.mjs user-sync-d1
```

PowerShell：

```powershell
$env:BILIKARA_TEST_USER_SYNC_WORKER = 'D:/path/to/bilikara-user-sync'
node scripts/ci_tests.mjs user-sync-d1
```

离线运行时先缓存两个仓库锁定的 npm 包和 Cargo 依赖，再使用 `npm ci --offline` 和 `CARGO_NET_OFFLINE=true`。`BILIKARA_TEST_USER_SYNC_LIB` 可指定同一提交已构建的测试二进制。
