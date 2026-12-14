# Host 账号同步

在数据目录的 `native-preferences.json` 顶层设置 `user_sync_base_url`，保留已有设置。发行版初始地址为 `https://sync.kevinx96.icu`，开发和测试默认留空。显式填写空字符串也会停用地址，设置页显示「未配置」，Host 不请求同步服务。桌面或开发构建可通过 `BILIKARA_USER_SYNC_URL` 覆盖。调试构建支持 HTTP 回环地址用于本地测试。更改地址后重启 Host。

当前 B 站账号首次登录默认开启同步。Host 从已接受的登录凭据读取 `DedeUserID`，使用已有 nav 结果的入口同时检查 `data.mid`。两者矛盾时暂停同步并提示重新登录。知道 UID 的人可以读写或删除这四类数据。设置里的开关只对当前设备上的该账号有效。关闭会停止采集并丢弃本机待传内容；清空云端数据需要单独确认。

## 归档、恢复与保留

Rust 在点歌时绑定账号、房间成员的稳定 ID 和档案 ID。已绑定成员沿用原档案。未绑定成员按 NFC 和首尾去空白后的显示名匹配已有档案，未匹配且有空位时创建档案。30 个名额用尽时，点歌页和本场用户页提示关联已有档案。多个房间成员可以关联同一档案，各自保留本场成员 ID。房间记录继续使用当时的名字。已开始且达到现有 50% 进度阈值的 BV/P 在结束时产生一条演唱记录。明确添加来源或导入收藏夹成功后才记录对应 ID。

本地私有 checkpoint 保存账号视图、本场增量和已封存的待传批次。确认「开启新一场」时，`ResolveNativeSession(continue_previous = false)` 归档上一场。既有 `DiscardBackup` 成功切换到新场次文件时也结算。继续上一场、单首结束、界面恢复或播放心跳均不上传。重新登录或重启后的首次登录 GET 云端镜像，叠加本机草稿和待传批次，只补传已经封存的批次。未归档的草稿保留到换场；可在设置里手工恢复。重新导入收藏夹和重新添加来源都需显式选择，使用现有曲库队列。

上传按档案、演唱、收藏夹、来源的顺序装批，每批合计最多 512 条，按编码后的 JSON 最多 128 KiB。收到成功确认才移除该批。网络失败保留原批和重试时间，下次登录或归档时遵守指数退避及 Retry-After。账号切换使旧任务的本机提交失效。删除和上传串行；删除结果不明时先读取云端核对。其他设备尚未发送的旧数据仍有可能在之后回写。

同一 event_id 首次写入生效。每个 UID 的演唱按结束时间、再按 event_id 文本降序保留最近 10,000 首，满库可继续上传。收藏夹与来源分别按最近导入、添加时间和 ID 降序保留 50 和 500 条。点歌者上限 30，保留已有档案；改名按改名时间、同毫秒按 NFC 名称字节序合并，最近使用时间独立取最大。删除名称会移除该账号关联的演唱，房间历史和导出保留原名。

## 本地验证

- `cargo test --manifest-path rust-runtime/Cargo.toml --features native-host --locked --lib user_sync` 运行模型和边界测试。
- `npm run test:user-sync` 运行前端契约和桌面、安卓布局浏览器用例。Linux CI 的 frontend 和 shared 组均运行浏览器用例。默认从当前检出构建两种 Host，本地可用 `BILIKARA_TEST_NATIVE_HOST_BINARY` 和 `BILIKARA_TEST_NATIVE_ALPHA_BINARY` 指定二进制，用 `BILIKARA_BROWSER_EXECUTABLE` 和 `BILIKARA_USER_SYNC_SCREENSHOTS` 指定 Chromium 与截图目录。

### 手动运行 D1 端到端测试

在本机或自备 Linux 机器上准备 Node 24、Host 仓库指定的 Rust 工具链和本机原生构建依赖。分别在 Host 和独立 Worker 的检出目录执行 `npm ci`。Worker 的锁文件提供 Miniflare、Wrangler、TypeScript 和本平台的 workerd。离线运行前，预先缓存两个项目锁定的 npm 包和 Host 的 Cargo 依赖，之后可用 `npm ci --offline` 安装。

`BILIKARA_TEST_USER_SYNC_WORKER` 是测试进程读取的环境变量，值为本机 Worker 检出目录的绝对路径，其中须有 `wrangler.jsonc`、`src/`、`migrations/` 和已安装依赖的 `node_modules/`。如果通过仓库变量保存路径，调用脚本时需将该值传入同名环境变量。

以下命令在 Host 根目录执行。

**Linux**

```sh
export BILIKARA_TEST_USER_SYNC_WORKER=/path/to/bilikara-user-sync
CARGO_NET_OFFLINE=true node scripts/ci_tests.mjs user-sync-d1
```

**PowerShell**

```powershell
$env:BILIKARA_TEST_USER_SYNC_WORKER = 'D:/bilikara/bilikara-user-sync'
$env:CARGO_NET_OFFLINE = 'true'
node scripts/ci_tests.mjs user-sync-d1
```

该组只执行 `tests/user_sync_e2e.test.mjs`，启动两个隔离的 Host、临时 Miniflare D1 和回环 B 站夹具。默认从当前检出构建 Rust 测试程序，也可用 `BILIKARA_TEST_USER_SYNC_LIB` 指定同一提交已构建的测试二进制。
