# 在 iPhone / iPad 上安装

[Releases](https://github.com/VZRXS/bilikara/releases) 里的 `bilikara-<版本>-ios-arm64-unsigned.ipa` 没有签名，需要用你自己的 Apple ID 签名后才能安装。App 要求 iOS 15.4 及以上。

签名工具由第三方开发，和本项目无关。它们需要登录 Apple ID，请只从官方网站下载；介意的话，可以单独准备一个 Apple ID。

## 安装

1. 从 Releases 下载 IPA，不要解压。
2. 在电脑上安装一个签名工具：
   - [iloader](https://github.com/nab138/iloader)：支持 Windows、macOS 和 Linux，开源。
   - [Sideloadly](https://sideloadly.io/)：支持 Windows 和 macOS。Windows 需要先装苹果官网版的 iTunes 和 iCloud，不能用微软商店版。
3. 用数据线连接 iPhone / iPad，在设备上点「信任」。
4. 在工具里登录 Apple ID，选择下载的 IPA，开始安装。
5. iOS 16 及以上：在「设置 → 隐私与安全性 → 开发者模式」中打开，并按提示重启。
6. 如果打开时提示「不受信任的开发者」，在「设置 → 通用 → VPN 与设备管理」中点自己的 Apple ID，再点「信任」。

第一次打开 bilikara 时，请允许访问本地网络，否则手机点歌和投屏都连不上。

## 免费 Apple ID 的限制

- 签名 **7 天后过期**，App 会打不开。用同一个 Apple ID 再装一次即可，**不要先删除 App**，删除会清掉歌单和设置。
- 每台设备最多同时安装 3 个这样的 App。
- 付费开发者账号的签名最长可用一年。

Sideloadly 可以在电脑和设备连接时自动续签。

## 更新

App 内只检查新版本，不下载也不安装。下载新的 IPA 后，按上面的步骤覆盖安装，数据会保留。

## 参考

- [Apple：免费与付费账号的区别](https://developer.apple.com/support/compare-memberships/)
- [Sideloadly 常见问题](https://sideloadly.io/faq)
- [iloader 说明](https://github.com/nab138/iloader)
