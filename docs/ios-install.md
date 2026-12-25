# 在 iPhone / iPad 上安装

[Releases](https://github.com/VZRXS/bilikara/releases) 中的 `bilikara-<版本>-ios-arm64-unsigned.ipa` 未签名，需使用自己的 Apple ID 签名后安装。App 要求 iOS 15.4 及以上。

签名工具由第三方开发，与本项目无关。工具需要登录 Apple ID，请仅从官方网站下载；如有顾虑，可使用单独的 Apple ID。

## 安装

1. 从 Releases 下载 IPA，请勿解压。
2. 在电脑上安装一个签名工具：
   - [iloader](https://github.com/nab138/iloader)：支持 Windows、macOS 和 Linux，开源。
   - [Sideloadly](https://sideloadly.io/)：支持 Windows 和 macOS。Windows 需先安装苹果官网版的 iTunes 和 iCloud，不支持微软商店版。
3. 用数据线连接 iPhone / iPad，在设备上点击「信任」。
4. 在工具中登录 Apple ID，选择下载的 IPA 并开始安装。
5. iOS 16 及以上：打开「设置 → 隐私与安全性 → 开发者模式」，并按提示重启。
6. 如打开 App 时提示「不受信任的开发者」，请在「设置 → 通用 → VPN 与设备管理」中点击自己的 Apple ID，再点击「信任」。

首次打开 bilikara 时，请允许访问本地网络，否则手机点歌和投屏均无法连接。

## 免费 Apple ID 的限制

- 签名 **7 天后过期**，App 将无法打开。请使用同一个 Apple ID 重新安装，**请勿先删除 App**，否则歌单和设置会一并删除。
- 每台设备最多同时安装 3 个这样的 App。
- 付费开发者账号的签名最长可用一年。

Sideloadly 可以在电脑和设备连接时自动续签。

## 更新

App 内仅检查新版本，不下载或安装。下载新的 IPA 后，按上述步骤覆盖安装，数据会保留。

## 参考

- [Apple：免费与付费账号的区别](https://developer.apple.com/support/compare-memberships/)
- [Sideloadly 常见问题](https://sideloadly.io/faq)
- [iloader 说明](https://github.com/nab138/iloader)
