# macOS 开发包验收

适用于 Bundle 生成的 `bilikara-desktop.app`。包使用 ad-hoc 签名，没有 Developer ID 或 Apple 公证；`codesign` 校验通过不代表 Gatekeeper 信任。

## 完整解压与校验

下载与本机架构对应的完整 ZIP，保留 `dist_release/` 中的 App、`license/`、`README-macOS.txt`、`导入旧数据.command` 及相对链接。唯一启动入口是 `bilikara-desktop.app`；Host 和 updater 嵌在 `Contents/Frameworks/bilikara-backend.app` 中，不单独启动。

在解压目录运行：

```sh
codesign --verify --deep --strict --verbose=4 bilikara-desktop.app/Contents/Frameworks/bilikara-backend.app
codesign --verify --deep --strict --verbose=4 bilikara-desktop.app
cargo run --manifest-path /absolute/checkout/xtask/Cargo.toml --locked --target host-tuple -- verify-native-desktop /absolute/extracted/bilikara-desktop.app/Contents/Frameworks/bilikara-backend.app/Contents/MacOS/bilikara-desktop-host
```

最后一条需要仓库构建环境。它用隔离数据检查实际包，不会修复或重新签名。Bundle 还检查架构、依赖、归档解压往返与独立启动；手动验收时也要做到，不能只确认文件存在。

## 启动与数据

尝试打开 App，再按「系统设置 → 隐私与安全性」中的提示允许。仅对已确认来源、签名完整的**自己的开发包**，可以移除隔离属性再测试：

```sh
xattr -dr com.apple.quarantine /absolute/trusted/bilikara-desktop.app
open /absolute/trusted/bilikara-desktop.app
```

此步骤不能代替公证，也不应批量作用于无关目录。

首次测试请使用独立的数据目录和日志，从终端直接启动：

```sh
BILIKARA_NATIVE_DATA_DIR=/absolute/isolated/data \
BILIKARA_DESKTOP_STARTUP_LOG=/absolute/isolated/desktop-startup.log \
  /absolute/trusted/bilikara-desktop.app/Contents/MacOS/bilikara
```

升级时按[升级说明](upgrading.md)保留已有数据，不向签名 App 内写入用户数据。

检查 Finder 启动、退出后 Host 回收、再次打开、继续上一场的选择、播放／切歌／音轨、Remote、导出和窗口状态。双屏必须使用系统的扩展模式，并在实际显示器上验证；浏览器截图不能代替。

正常启动的诊断在 `~/Library/Application Support/bilikara/logs/desktop-startup.log`。设置了 `BILIKARA_NATIVE_DATA_DIR` 时，只有用 `BILIKARA_DESKTOP_STARTUP_LOG` 指定文件才会写日志。不要公开附带完整数据目录、cookies 或认证令牌。更新失败时，保留数据目录下的 `update-logs/` 和恢复目录，先查明结果再清理。

## 源码测试：回环别名

macOS 的 `lo0` 默认只有 `127.0.0.1`。`rust-runtime` 的 `native-host` 测试里，DLNA 用例会绑定 `127.0.0.2`–`127.0.0.13` 并经 `127.1.0.1` 路由（Linux、Windows 整段 `127/8` 都可用）。在 macOS 本机运行这些测试前先加别名（重启后失效）：

```sh
for address in 127.0.0.{2..13} 127.1.0.1; do sudo ifconfig lo0 alias "$address" up; done
```

没有别名时这些用例会写明原因后跳过；设置 `BILIKARA_REQUIRE_LOOPBACK_ALIAS=1` 时改为失败（CI 的 iOS 作业在 macOS 上就是这样运行的）。
