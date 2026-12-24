# 更新公告

原生桌面、Android 和 iOS Host 共用一个可滚动的公告窗口。随时可从「设置 → 高级与系统维护 → 应用更新 → 更新公告」打开。Remote 不显示公告，旧 Python Host 没有这个功能。

## 展示规则

- Host 启动后，在取得有效状态、完成上一场选择且没有其他对话框或全屏时，后台检查一次。它不等待应用更新接口，也不受「自动检查更新」开关影响。没有周期轮询，不暂停或重建播放器。
- **版本公告**：自动展示 `version` 与已安装版本一致（忽略一个前导 `v`）、且本机没有展示过的条目。服务器发布更高版本不会弹出其内容。无法确定安装版本的构建不自动弹版本公告。
- **限时公告**：只在 `starts_at <= 当前时间 < ends_at` 时展示，自动弹窗与手动查看相同，按 Host 系统时钟判断。每次检查或打开都重新筛选本地缓存，离线时也不显示已结束的公告。
- 仍有效的限时公告置顶，各组内按发布时间倒序，同时间按 ID 排序。
- 至少有一条未展示的有效公告才自动弹窗，并同时展示其他仍有效的限时公告。成功显示即记录整个批次，不要求滚到底。右上角关闭、Escape、点击窗口外和 Android 返回都可退出。
- 手动查看包含已发布的版本历史和有效期内的限时公告，不含未开始、已结束或未到发布时间的条目。
- 展示记录在数据目录的 `announcements.json`，与场次、歌曲缓存无关。重启、新建场次、清理歌曲缓存不重置；删除数据目录会丢失。同一 ID 修改文案不会重弹，需要再次通知时发布**新 ID**。
- 本地记录损坏或不可写时不阻止启动，也不覆盖文件：停止自动弹出，仍可手动查看并显示提示。最多保存 4096 个已展示 ID，达到上限报错，不淘汰旧 ID。

## 内容

线上入口：`https://download.kevinx96.icu/bilikara/announcements/index.json`。

在 `announcements/index.json` 编辑真实公告，格式参考 `announcements/example.json`；**不要发布示例文件**。未确认发布的草稿放在 Git 之外。

字段为 `schema_version: 1` 和 `announcements` 数组，每条有不可复用的 `id`、`kind`、`published_at`、`platforms`、`title`、`body_markdown`。后两项为 zh/en/ja 字典，至少一种语言；优先当前语言，缺失时按 en → zh → ja 回退。

- `release` 必须有 `version`，不带起止时间。
- `notice` 必须有 `starts_at`、`ends_at`，开始早于结束，不带版本号。
- 时间使用带时区的 RFC3339。
- `platforms: []` 为所有平台。定向值只有 `windows`、`macos`、`linux`、`android`；没有 `ios`，因此不能发布 iOS 专属公告。
- 文件不超过 512 KiB、128 条；每种语言正文不超过 16 KiB、标题 512 字节；ID 不超过 96 个 ASCII 字母、数字、点、下划线或连字符。历史满了可移除旧条目，但**不要回收 ID**。
- 正文支持段落、标题、列表、粗体、行内/围栏代码及 http(s) 链接，不支持 HTML、图片、iframe 和脚本，不自动请求第三方资源。点击链接会在系统浏览器打开，Host 停留在播放页；打不开时提示换一台设备。

GitHub Release 正文直接在发布页维护，不另存版本 Markdown。正式版先建立带正文的 Release 草稿，目标填标签提交的完整 SHA，CI 上传附件时保留正文；预览版没有草稿时由 GitHub 生成发布说明。

## 发布

发布前用客户端的同一 Rust 校验器检查：

```sh
cargo run --manifest-path rust-runtime/Cargo.toml --locked --features native-host --example validate_announcements -- announcements/index.json
```

工作流 **Announcements**（`.github/workflows/announcements.yml`）只能手动运行，默认只校验。选中 `publish` 才上传**所选分支**的 `index.json` 并读回比较，须先核对分支和内容。它使用 `R2_ACCOUNT_ID`、`R2_ACCESS_KEY_ID`、`R2_SECRET_ACCESS_KEY` 和可选的 `R2_BUCKET`（默认 `bilikara-releases`），只覆盖 `bilikara/announcements/index.json` 一个对象。应用版本发布不会自动制造公告。内容回滚使用 Git 历史。

工作流需要在仓库默认分支上才能手动触发。否则在通过校验后，用具有该 R2 桶权限的 Wrangler 上传同一个文件：

```sh
wrangler r2 object put bilikara-releases/bilikara/announcements/index.json --remote --file announcements/index.json --content-type 'application/json; charset=utf-8' --cache-control 'public, max-age=300, must-revalidate'
```

`download.kevinx96.icu` 须绑定这个 R2 bucket，并为**精确路径** `/bilikara/announcements/index.json` 设置 Cache Rule：Eligible for cache，尊重上面的 `Cache-Control`（或固定 Edge TTL 300 秒）。这只需设置一次。不要使用开发用途的 r2.dev 或目录列表。

上传成功不等于公网可读：检查 HTTP 200、JSON Content-Type、ETag、Cache-Control，并确认 If-None-Match 可返回 304，再在真实安装上查看。文件不存在时，自动检查静默失败。

## 请求量与延迟

- 每次启动至多检查一次，并发检查合并。成功结果跨重启缓存 5 分钟，失败在本进程内也冷却 5 分钟；期间反复打开只读本机数据。
- 过期后的检查最多 **1 次外部 GET**，带保存的 ETag；304 不下载正文。不列举 bucket，没有其他来源或额外重试。
- 不查询 D1，也不调用 Worker 业务 API。R2/CDN 读取仍可能计费：CDN 未命中或重验证会产生 R2 操作，ETag 只节省响应体。
- 网络失败时使用旧缓存并提示；没有缓存时自动检查静默，手动入口显示错误。
- CDN 与本机缓存叠加，新公告最坏约 10 分钟后才能在检查时看到；已打开且不再检查的 Host 不会得知。没有实时推送，紧急通知须预留时间。

参考：[R2 公共存储桶与缓存](https://developers.cloudflare.com/r2/buckets/public-buckets/)、[R2 计费](https://developers.cloudflare.com/r2/pricing/)。

## 验证

```sh
cargo test --manifest-path rust/Cargo.toml --locked announcement_policy
cargo test --manifest-path rust-runtime/Cargo.toml --locked --features native-host announcements
node --check static/announcements.js
node tests/announcements_browser.cjs
node --test tests/copy_i18n_contract.test.mjs
```

浏览器检查需要 Playwright Chromium，使用离线样例和回环 HTTP，不发布或请求线上公告。Android 返回键和安装包的版本来源仍需在 APK 上验收。
