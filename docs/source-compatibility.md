# deprecated Python Host 与兼容边界

当前桌面、Android 和 iOS 产品使用原生 Rust Host。旧 Python Host 与冻结兼容实现已移至 `deprecated/bilikara/`，Python 导入名仍为 `bilikara`，根目录不保留同名 shim。它围绕 Rust AppState 提供旧 HTTP / SSE 与 FFI 传输，保留 yt-dlp 编排和显式媒体 CLI 兼容路径；这些是需要维护的兼容消费者，不是新产品入口或原生包、构建器与解压验收的依赖。

在仓库根目录运行：

```bash
python deprecated/run_source.py -m bilikara
# 保留不打开浏览器、后台运行、绑定地址和端口的启动选项
python deprecated/run_source.py -m bilikara --no-browser --headless --host 127.0.0.1 --port 8080
```

`start_bilikara.sh` 保留为 POSIX 兼容入口并转发参数。需要记录启动日志时，在仓库根目录运行 `bash scripts/start_debug_log.sh`，Windows 使用 `scripts\start_debug_log.bat`；它们均经 `deprecated/run_source.py` 启动同一模块。实际旧后端位于 `deprecated/bilikara/server.py`。

runner 只使用 Python 标准库，仅为本次 Source 进程及其子进程设置模块搜索路径；无需用户全局配置 `PYTHONPATH`，正常 Rust/Tauri 构建也不调用它。它保留调用方工作目录，旧 Host 的资源、默认数据与 FFI 库仍从真实仓库根目录解析，不移入 `deprecated/`。活动构建、发布、IPA 校验及其他独立工具继续按职责保留在 `scripts/`，不能只因语言是 Python 就归档。

旧兼容测试与 Source 脚本也显式通过同一 runner，例如：

```bash
python deprecated/run_source.py -m unittest discover -s tests -v
python deprecated/run_source.py scripts/dev_smoke_test.py --help
```

先构建当前 release FFI 库，再按 CI 设置 `BILIKARA_REQUIRE_RUST_LIB=1` 和 `BILIKARA_RUST_STRICT_EQUIVALENCE=1` 运行要求真实库的测试。缺库不能以 Python 回退冒充通过。目录迁移不撤销这些门禁。

Rust AppState 初始化是启动条件，没有整场应用的 Python 状态回退。新的后端与业务功能仍由 Rust 实现；保留的旧纯工具回退不能扩展成新的 Python 业务副本。共享 Rust API、JNI 和媒体 C 接口也不能仅因 Python 调用减少而删除。

Source 的 `--tool-smoke` 保留 `native`、`bbdown`、`aria2c`、`ffmpeg`、`media-routing` 和 `no-media-cli`。只针对旧 PyInstaller 包的 `libav-package`、`windows-libav-preview` 及 `media-libav/windows-smoke.ps1` 已移除；旧参数会在启动前被拒绝，不会转成构建或下载。当前原生包使用 `xtask verify-native-desktop`，媒体比较使用 `npm run test:media`，它们不需要旧包内的 Python、FFmpeg CLI 或私有测试程序。

## 保留的纯工具能力

`bilikara.rust_backend` 保留以下独立检测的旧兼容能力，`tests/test_native_utility_release_gate.py` 以独立列表检查文档、导出符号、实际库与失败语义：

```text
title_cleanup
safe_filename
normalize_version_tag
version_tuple
version_sort_key
normalize_machine_arch
asset_tokens
asset_has_windows
asset_has_macos
asset_has_linux
asset_has_x64
asset_has_arm64
asset_has_universal
release_list_api_from_latest
format_download_proxy_url
is_downloadable_archive
```

这些旧纯工具的缺失符号只禁用对应能力。库缺失、ABI 不兼容、空指针、无效 UTF-8、调用异常或明确失败标记使用原有的冻结兼容实现；这不适用于 AppState 或 Rust 专属业务服务。Source / FFI 的 CI 使用 `BILIKARA_REQUIRE_RUST_LIB=1` 和 `BILIKARA_RUST_STRICT_EQUIVALENCE=1`，要求实际加载当前库并保留等价性检查。

可选解析的 `(True, value)` 表示成功结果，`(True, None)` 表示语法被正常拒绝，`(False, None)` 才表示调用未完成。归档识别的 `1` / `0` / `-1` 分别表示真、合法假与失败。资产词元使用排序后的 ASCII 换行列表，空列表是成功结果；不能把正常空值或拒绝结果误当成回退条件。

## 继续退休的条件

只在能消除具体的重复或过时维护路径、保留有效覆盖，而且不拖慢开发反馈或增加诊断负担时继续退休。简单的 Python 适配器和测试可以长期保留。当前旧应用 Python 的明确消费者是 `deprecated/bilikara/` 的 Source HTTP / FFI、yt-dlp / 媒体 CLI、显式 runner 与兼容启动器及其测试；第三方重建工具链和 AWS CLI 的解释器依赖另行标注。原生桌面与各构建 / 验证命令见 [原生桌面](native-desktop.md)，产品阶段见 [路线图](version-roadmap.md)。
