# deprecated Python Host 与兼容边界

桌面、Android 和 iOS 产品使用原生 Rust Host。`deprecated/bilikara/` 保留旧 Python Host 与冻结的兼容实现，Python 导入名仍为 `bilikara`，根目录没有同名 shim。它围绕 Rust AppState 提供旧 HTTP / SSE 与 FFI 传输，并保留 yt-dlp 编排、BBDown 准备和显式媒体 CLI 兼容路径。它不是产品入口，原生包、构建器与解压验收都不依赖它。

在仓库根目录运行：

```bash
python deprecated/run_source.py -m bilikara --no-browser --headless --host 127.0.0.1 --port 8080
npm run build:rust
python deprecated/run_source.py -m unittest discover -s tests -v
python deprecated/run_source.py scripts/dev_smoke_test.py --help
```

不带参数时打开浏览器。`start_bilikara.sh` 转发参数，`scripts/start_debug_log.sh` 和 `scripts\start_debug_log.bat` 另写启动日志。runner 只使用 Python 标准库，只为本次进程及其子进程设置模块搜索路径，并保留调用方工作目录；资源、默认数据与 FFI 库仍从仓库根目录解析。构建、发布、IPA 校验等独立工具留在 `scripts/`，不因使用 Python 而归档。

测试前先构建当前两个 release FFI 库，并像 CI 一样设置 `BILIKARA_REQUIRE_RUST_LIB=1` 和 `BILIKARA_RUST_STRICT_EQUIVALENCE=1`；缺库不能以 Python 回退冒充通过。Rust AppState 初始化是启动条件，没有整场应用的 Python 状态回退。新的后端与业务功能由 Rust 实现，保留的纯工具回退不能扩展成 Python 业务副本。共享 Rust API、JNI 和媒体 C 接口也不能仅因 Python 调用减少而删除。

## 保留的纯工具能力

`bilikara.rust_backend` 独立检测以下兼容能力，`tests/test_native_utility_release_gate.py` 以独立列表检查文档、导出符号、实际库与失败语义：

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

缺失符号只禁用对应能力。库缺失、ABI 不兼容、空指针、无效 UTF-8、调用异常或明确失败标记使用冻结的兼容实现；这不适用于 AppState 或 Rust 专属业务服务。

可选解析的 `(True, value)` 表示成功，`(True, None)` 表示语法被正常拒绝，`(False, None)` 才表示调用未完成。归档识别的 `1` / `0` / `-1` 分别表示真、合法假与失败。资产词元的空列表是成功结果。正常空值或拒绝结果不是回退条件。

## 继续退休的条件

只在能消除具体的重复或过时维护路径、保留有效覆盖，而且不拖慢开发反馈时继续退休。简单的 Python 适配器和测试可以长期保留。移除前先查清仓库、CI、发布脚本和测试中的使用者。
