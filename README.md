# bilikara

`bilikara` 是一个支持 Bilibili 与 YouTube 视频的卡拉 OK 点歌平台。电脑、手机或平板负责播放，其他人用手机扫码点歌。主要由 OpenAI Codex 协助设计与实现，并经过人工整理、验证与迭代。

[下载](https://github.com/VZRXS/bilikara/releases) · [开始使用](#开始使用) · [快速说明与常见问题](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/quick-start.md) · [投屏到电视](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/casting.md) · [开发文档](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/README.md)

<table><tr>
  <td width="78%" align="center" valign="top"><img src="images/host.png" alt="桌面 Host 主界面：左侧播放，右侧点歌队列与工作区导航" width="100%"><br><sub>桌面 Host</sub></td>
  <td width="22%" align="center" valign="top"><img src="images/android_host.png" alt="Android Host 播放页：同一歌曲、用户与播放位置" width="100%"><br><sub>Android Host</sub></td>
</tr></table>

| 平台 | 安装包 | 说明 |
| --- | --- | --- |
| Windows | x64、ARM64 | 解压后打开 `bilikara-desktop.exe` |
| macOS | Apple 芯片、Intel | 首次打开需要在系统设置中允许 |
| Android | ARM64 APK | 需要 Android 7.0、WebView 111 及以上；兼容模式最低 WebView 83 |
| iPhone / iPad | 未签名 IPA | 需要 iOS 15.4 及以上，[自行签名后安装](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/ios-install.md) |

点歌用的手机不需要安装，扫码打开网页即可。

> [!IMPORTANT]
> **从 v0.8 升级前请先备份数据。** Windows 和 macOS 的 v0.8.0 可以在软件内更新；没有成功时，下载完整包替换。步骤见[升级说明](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/upgrading.md)。

> [!NOTE]
> 本页介绍 v0.9 预览版。正式版仍是 v0.8.0，没有 iPhone / iPad 版和投屏等功能，见 [v0.8.0 的说明](https://github.com/VZRXS/bilikara/blob/v0.8.0/README.md)。

## 开始使用

1. 从 [Releases](https://github.com/VZRXS/bilikara/releases) 下载对应平台的安装包并打开。播放歌曲、管理队列的这台设备称为 **Host**。
2. 在「本场用户」添加参与者，选择点歌人，再粘贴 Bilibili / YouTube 视频链接或 BV / av 号，也可以搜索和浏览曲库。缓存完成后开始播放。
3. 点歌手机与 Host 连接同一网络，在 Host 上打开「手机点歌」并扫码。扫码后的点歌页面称为 **Remote**。不在同一网络时，先创建公网房间，再用公网二维码和房间密码连接。

> [!NOTE]
> **macOS 首次打开被系统拦截时**，先尝试打开 App，再前往「系统设置 → 隐私与安全性 → 安全性」，找到 bilikara 并点击「仍要打开」，按系统提示确认。完成一次授权后即可正常启动。

连接不上、排序规则、清晰度与缓存等问题见[快速说明与常见问题](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/quick-start.md)。

## 找歌与点歌

除了粘贴链接，还可以搜索在线的共享曲库，按类别、名称和歌手浏览，或按 UID 拉取 UP 主的稿件和公开收藏夹。「试试运气」随机抽取一首。点歌时选择视频画面和音频轨道，播放中可以随时切换原唱和伴奏。

<table><tr>
  <td width="33%" align="center" valign="top"><img src="images/remote_search.png" alt="Remote 搜索共享曲库，点击封面查看详情并点歌" width="100%"><br><sub>搜索 → 共享曲库</sub></td>
  <td width="33%" align="center" valign="top"><img src="images/remote_categories.png" alt="Remote 发现页：浏览类别与主题" width="100%"><br><sub>发现 → 类别</sub></td>
  <td width="33%" align="center" valign="top"><img src="images/remote_favorites.png" alt="Remote 来源页：浏览 UID 671767 的公开收藏夹歌曲" width="100%"><br><sub>来源 → 收藏夹</sub></td>
</tr></table>

## 手机控制

扫码并填写用户名后，手机可以点歌、调整队列和控制播放。点击或上划底部播放栏，展开播放抽屉，在其中切歌、重唱、切换音轨，调整进度、音量、音画延迟和升降调，也可以为歌曲评分。[手势和按钮的用法](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/quick-start.md#如何使用播放抽屉与进度条)另有说明。

同一局域网里的手机还可以打开[耳机原唱垫音](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/quick-start.md#如何使用耳机原唱垫音)：戴耳机听原唱，外放仍是伴奏。

<table><tr>
  <td width="33%" align="center" valign="top"><img src="images/remote_top.png" alt="Remote 快速点歌与队列管理" width="100%"><br><sub>点歌与管理队列</sub></td>
  <td width="33%" align="center" valign="top"><img src="images/remote_control_panel.png" alt="Remote 播放控制抽屉：音轨、进度、音量、音画延迟与升降调" width="100%"><br><sub>播放控制</sub></td>
  <td width="33%" align="center" valign="top"><img src="images/remote_rating.png" alt="Remote 歌曲评分：为当前或上一首歌曲选择星级并保存" width="100%"><br><sub>歌曲评分</sub></td>
</tr></table>

没有电脑时，Android 和 iPhone / iPad 也可以[作为 Host](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/quick-start.md#手机怎样当-host)，点歌、播放和投屏都在手机上完成。

## 投屏到电视

电视与 Host 处于同一网络时，点击右上角「投屏设备」中的「连接设备」，即可直接投送歌曲，无需接线或镜像屏幕。支持带 DLNA 的电视、投影仪和电视盒子，也支持 KTV 房间和家用卡拉 OK 设备的扫码投屏。切歌时，电视可以显示后续歌曲和倒计时。步骤、画面选择和常见问题见[投屏到电视](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/casting.md)。

<table><tr>
  <td width="65%" align="center" valign="top"><img src="images/cast_up_next.png" alt="电视上的切歌画面：下一首、后续点歌列表与倒计时" width="100%"><br><sub>切歌时的电视画面</sub></td>
  <td width="35%" align="center" valign="top"><img src="images/cast_devices.png" alt="管理设备窗口：设备列表与所选电视的选项" width="100%"><br><sub>投屏设备 → 管理设备</sub></td>
</tr></table>

## 全屏与双屏播放

用线连接电视或投影仪时，视频在观众屏全屏播放，电脑保留点歌与播放控制。只有一块屏幕时，可以直接全屏播放。连接方法见[双屏与全屏](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/quick-start.md#如何使用双屏与全屏)。

<table><tr>
  <td width="50%" align="center" valign="top"><img src="images/dual_screen_control.png" alt="双屏：电脑保留点歌队列与播放控制台" width="100%"><br><sub>控制台：点歌与播放控制</sub></td>
  <td width="50%" align="center" valign="top"><img src="images/fullscreen.png" alt="双屏：观众屏完整视频与右上角手机点歌二维码" width="100%"><br><sub>观众屏：播放与扫码入口</sub></td>
</tr></table>

## 历史、统计与歌单导出

历史记录保留点过的歌曲，方便重新点歌。「统计」把演唱记录整理成一组卡片。结束后可以按场次[导出歌单](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/quick-start.md#如何导出结束后的指定场次)，保存为 CSV 或图片。

<table><tr>
  <td width="55%" align="center" valign="top"><img src="images/playlist_export.png" alt="仅导出所选场次的示例歌单" width="100%"><br><sub>歌单图片</sub></td>
  <td width="45%" align="center" valign="top"><img src="images/stats.png" alt="K 歌统计：一段时间里的演唱记录卡片" width="100%"><br><sub>K 歌统计</sub></td>
</tr></table>

## 设置与维护

常用选项和 Bilibili 登录在电脑的「运行设置」和手机的「我的」里，其余在「设置」里。各首歌音量差别较大时，可以打开[自动音量](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/automatic-volume.md)。登录凭据保存在本机，请勿分享登录凭据或完整的数据文件夹。

<table><tr>
  <td width="39%" align="center" valign="top"><img src="images/server_settings.png" alt="运行设置菜单示例：缓存快调和 Bilibili 扫码登录" width="100%"><br><sub>运行设置与扫码登录</sub></td>
  <td width="61%" align="center" valign="top"><img src="images/ui_settings.png" alt="设置：语言、主题、点歌人显示、播放引擎与下载器" width="100%"><br><sub>设置：外观、播放与下载</sub></td>
</tr></table>

## 开发

架构、构建、测试和各平台的说明见[文档索引](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/docs/README.md)，开发规则见 [AGENTS.md](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/AGENTS.md)。

## 致谢

- [BBDown](https://github.com/nilaoda/BBDown)
- [FFmpeg](https://github.com/FFmpeg/FFmpeg)
- [yt-dlp](https://github.com/yt-dlp/yt-dlp)

## License 与使用边界

v0.9 起，本项目采用 [Apache License 2.0](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/LICENSE)；v0.8.0 及更早版本的代码，包括 `main` 分支目前的代码，仍采用 [MIT License](LICENSE)。使用、修改或移植 v0.9 起的代码并分发时，必须保留版权声明和 [NOTICE](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/NOTICE) 中的署名。把代码翻译成另一种语言或改写到其他项目里同样如此，无论由人还是由工具完成。如果只参考了本项目的设计，希望你也能注明来源。该许可仅适用于本项目自身的源代码和文档，不授予任何 B 站内容、音乐、视频、歌词、封面、字幕、公开播放、下载缓存、商业使用或第三方平台服务的授权。

`bilikara` 是用于本地 / 局域网卡拉 OK 点歌与播放管理的工具，不是 B 站下载器，也不应被作为视频、音频或其他平台内容的下载、保存、分发工具使用。

本地缓存仅服务于当前播放流程。软件退出时会自动清理已缓存内容；手机 App 被系统直接结束时来不及清理的部分，会在下次打开时清理，也可以在「我的」中手动清理。缓存媒体不属于本项目授权范围，相关权利仍归原权利人或对应平台所有。

`bilikara` 不支持 Bilibili 的番剧、影视、课程等正版内容，以及充电专属和付费视频，免费或已付费的也不支持。

使用者应自行确保使用场景符合相关法律法规、平台规则、版权要求，以及公开播放 / 商业使用所需的许可。请勿将本项目用于未经授权的下载、缓存、传播、公开播放、商业放映、规避访问限制、批量抓取或其他可能侵犯第三方权益或违反平台规则的用途。

如需移除共享曲库或本项目中涉及你权利的内容，请[提交移除请求](https://github.com/VZRXS/bilikara/issues/new?template=content-removal.yml)。

更完整的法律边界、第三方工具说明和责任说明请阅读 [LEGAL.md](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/LEGAL.md) 和 [THIRD_PARTY_NOTICES.md](https://github.com/VZRXS/bilikara/blob/v0.9.0-preview.1/THIRD_PARTY_NOTICES.md)。软件内也可以在「设置 → 高级与系统维护 → 开源许可」中查看各组件的许可证。
