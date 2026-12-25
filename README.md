# bilikara

`bilikara` 是一个支持 Bilibili 与 YouTube 视频的卡拉 OK 点歌平台。主要由 OpenAI Codex 协助设计与实现，并经过人工整理、验证与迭代。

[下载](https://github.com/VZRXS/bilikara/releases) · [开始使用](#开始使用) · [快速说明与常见问题](docs/quick-start.md) · [投屏到电视](docs/casting.md) · [开发文档](#开发)

<table>
  <tr>
    <td width="78%" align="center" valign="top">
      <img src="images/host.png" alt="桌面 Host 主界面：左侧播放，右侧点歌队列与工作区导航" width="100%"><br>
      <sub>桌面 Host</sub>
    </td>
    <td width="22%" align="center" valign="top">
      <img src="images/android_host.png" alt="Android Host 播放页：同一歌曲、用户与播放位置" width="100%"><br>
      <sub>Android Host</sub>
    </td>
  </tr>
</table>

| 平台 | 安装包 | 说明 |
| --- | --- | --- |
| Windows | x64、ARM64 | 解压后打开 `bilikara-desktop.exe` |
| macOS | Apple 芯片、Intel | 首次打开需要在系统设置中允许 |
| Android | ARM64 APK | 需要 WebView 111 及以上；兼容模式最低 83 |
| iPhone / iPad | 未签名 IPA | 需要 iOS 15.4 及以上，[自行签名后安装](docs/ios-install.md) |

点歌用的手机不需要安装，扫码打开网页即可。

> [!IMPORTANT]
> **从 v0.8 升级前请先备份数据。** Windows 和 macOS 的 v0.8.0 可以在软件内更新；没有成功时，下载完整包替换。步骤见[升级说明](docs/upgrading.md)。

## 开始使用

1. 从 [Releases](https://github.com/VZRXS/bilikara/releases) 下载对应平台的安装包并打开。播放歌曲、管理队列的这台设备称为 **Host**。
2. 在「本场用户」添加参与者，选择点歌人，再粘贴 Bilibili / YouTube 视频链接或 BV / av 号；也可以搜索和浏览曲库。缓存完成后开始播放。
3. 点歌手机与 Host 连接同一网络，在 Host 上打开「手机点歌」并扫码。扫码后的点歌页面称为 **Remote**。不在同一网络时，先创建公网房间，再用公网二维码和房间密码连接。

> [!NOTE]
> **macOS 首次打开被系统拦截时**，先尝试打开 App，再前往「系统设置 → 隐私与安全性 → 安全性」，找到 bilikara 并点击「仍要打开」，按系统提示确认。完成一次授权后即可正常启动。

连接不上、排序规则、来源拉取等问题见[快速说明与常见问题](docs/quick-start.md)，公网房间的网络要求见[公网 Remote 网络说明](docs/internet-remote-network.md)。

## 找歌与点歌

- **快速点歌**：支持 Bilibili 链接、BV / av 号、b23.tv 分享文案及常见 YouTube 单视频链接；可点歌或顶到下一首。
- **搜索与发现**：搜索共享曲库或本地曲库，按类别、名称、歌手浏览；点击封面查看歌曲详情。
- **来源**：按 UID 拉取 UP 主稿件和收藏夹，拉取后可以搜索和点歌，也可以[排序和移除](docs/source-management.md)。
- **试试运气**：从自己的卡池，或共享曲库的分类、标签里随机抽一首。
- **分 P 与音轨**：选择视频画面和音频轨道，播放时随时切换原唱、伴奏等音轨。

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <img src="images/remote_search.png" alt="Remote 搜索共享曲库，点击封面查看详情并点歌" width="100%"><br>
      <sub>搜索 → 共享曲库</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="images/remote_categories.png" alt="Remote 发现页：浏览类别与主题" width="100%"><br>
      <sub>发现 → 类别</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="images/remote_favorites.png" alt="Remote 来源页：浏览 UID 671767 的公开收藏夹歌曲" width="100%"><br>
      <sub>来源 → 收藏夹</sub>
    </td>
  </tr>
</table>

## 手机控制

扫码并选择本场身份后，手机可以点歌、调整队列和控制播放。按住歌曲编号上下拖动可以调整顺序，也可以用歌曲右侧的菜单移除或顶歌。

点击或上划底部播放栏，展开播放抽屉：暂停、重唱、切歌、前后跳转 15 秒、切换音轨，调整音量、音画延迟和升降调。抽屉右上角的「评价」可以为当前和上一首歌曲打 1～5 星。手势和按钮的用法见[快速说明](docs/quick-start.md#如何使用播放抽屉与进度条)。

同一局域网里的手机还可以打开「耳机原唱垫音」：戴耳机听原唱，外放仍是伴奏。

<table>
  <tr>
    <td width="33%" align="center" valign="top">
      <img src="images/remote_top.png" alt="Remote 快速点歌与队列管理" width="100%"><br>
      <sub>点歌与管理队列</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="images/remote_control_panel.png" alt="Remote 播放控制抽屉：音轨、进度、音量、音画延迟与升降调" width="100%"><br>
      <sub>播放控制</sub>
    </td>
    <td width="33%" align="center" valign="top">
      <img src="images/remote_rating.png" alt="Remote 视频打分页：为当前歌曲选择星级并保存" width="100%"><br>
      <sub>视频打分</sub>
    </td>
  </tr>
</table>

## 用手机当 Host

没有电脑时，Android 和 iPhone / iPad 也可以作为 Host：点歌、播放、投屏都在手机上完成，其他人照常扫码点歌。平板横屏时使用与电脑相同的双栏界面。

播放页右上角可以把这台手机临时切换成 Remote，扫码加入别人的 Host，之后再切换回来。iPhone 在本机播放时锁屏，歌曲会继续播放，点歌的手机也不会断开。

## 投屏到电视

电视与 Host 处于同一网络时，点击右上角「投屏设备」中的「连接设备」，即可直接投送歌曲，无需接线或镜像屏幕。支持带 DLNA 的电视、投影仪和电视盒子，也支持 KTV 房间和家用卡拉 OK 设备的扫码投屏。

「电视画面」可以只显示歌曲视频，也可以在切歌时显示后续歌曲和倒计时，或全程显示点歌提示。不同电视支持的画面不同，首次使用建议先进行「兼容性测试」。步骤和常见问题见 **[投屏到电视](docs/casting.md)**。

<table><tr>
  <td width="65%" align="center" valign="top"><img src="images/cast_up_next.png" alt="电视上的切歌画面：下一首、后续点歌列表与倒计时" width="100%"><br><sub>切歌时的电视画面</sub></td>
  <td width="35%" align="center" valign="top"><img src="images/cast_devices.png" alt="投屏设备窗口：设备列表与所选电视的选项" width="100%"><br><sub>投屏设备 → 设备列表</sub></td>
</tr></table>

## 历史、统计与歌单导出

历史记录保留点过的歌曲，方便重新点歌；「统计」会把全部或近 30 天的 K 歌记录整理成一组卡片。在「历史记录 → 导出」可以选择本场、以前的某一场或全部历史，保存为 CSV 或歌单图片。局域网 Remote 也可以导出，公网 Remote 不支持。

<table><tr>
  <td width="55%" align="center" valign="top"><img src="images/playlist_export.png" alt="仅导出所选场次的示例歌单" width="100%"><br><sub>歌单图片</sub></td>
  <td width="45%" align="center" valign="top"><img src="images/stats.png" alt="K 歌统计：一段时间里的演唱记录卡片" width="100%"><br><sub>K 歌统计</sub></td>
</tr></table>

## 全屏与双屏播放

单屏可以直接全屏播放。用线连接电视或投影仪后，在右上角「投屏设备」的「外接屏幕」中选择观众屏并打开开关，电脑保留点歌与播放控制；有多个屏幕时，可以点击「识别屏幕」查看编号。观众屏和全屏画面都可以显示手机点歌二维码，收到新点歌时会显示提示。

**需要在系统显示设置中选择「扩展」，不能使用「复制」或镜像模式。** Windows 可以按 `Win + P` 选择「扩展」。

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="images/dual_screen_control.png" alt="双屏：电脑保留点歌队列与播放控制台" width="100%"><br>
      <sub>控制台：点歌与播放控制</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="images/fullscreen.png" alt="双屏：观众屏完整视频与右上角手机点歌二维码" width="100%"><br>
      <sub>观众屏：播放与扫码入口</sub>
    </td>
  </tr>
</table>

## 设置与维护

电脑的「运行设置」和手机的「我的」里可以登录 Bilibili，调整清晰度、优先 Hi-Res、缓存数量和切歌延迟。语言、主题、播放引擎、下载器、投屏与耳机、更新和诊断在「设置」里，电脑和横屏平板可以点标题旁的搜索图标，按名称查找。

<table>
  <tr>
    <td width="39%" align="center" valign="top">
      <img src="images/server_settings.png" alt="运行设置菜单示例：缓存快调和 Bilibili 扫码登录" width="100%"><br>
      <sub>运行设置与扫码登录</sub>
    </td>
    <td width="61%" align="center" valign="top">
      <img src="images/ui_settings.png" alt="设置工作区：语言、主题、更新与维护" width="100%"><br>
      <sub>语言、外观与维护</sub>
    </td>
  </tr>
</table>

- 歌曲会提前缓存，失败后可以重试；电脑版退出时清理播放缓存，手机版可以手动清理，歌单和设置都会保留。
- 清晰度和 Hi-Res 只用于之后开始的下载，不会重新下载已缓存的歌曲。
- 默认下载器是内置的 Rust Native；电脑版也可以选择 DownKyi (aria2c)，需要登录 Bilibili。BBDown 从 v0.9 起不再提供。
- 各首歌音量差别较大时，可以打开[自动音量](docs/automatic-volume.md)。
- 登录凭据保存在本机，请勿分享登录凭据或完整的数据文件夹。遇到问题时，可以在设置中导出诊断包。

## 开发

当前桌面、Android 和 iOS Host 共用 Rust 后端与网页组件，Rust AppState 是业务状态的唯一权威；Tauri 与平台适配器处理窗口、设备、权限和生命周期。移动端在应用进程内运行 Host。开发入口、验证范围和目录职责见 [AGENTS.md](AGENTS.md)，具体指南如下：

- [原生桌面与本地构建](docs/native-desktop.md) · [macOS 开发包验收](docs/macos_testing.md)
- [Android Host](docs/android-host.md) · [iOS Host](docs/ios-host.md)
- [媒体依赖与打包](media-libav/PACKAGING.md) · [CI、Bundle 与平台验证](docs/ci.md)
- [共享 UI 规范](docs/ui/design-decisions.md) · [组件所有权](docs/ui/component-ownership.md)
- [播放引擎](docs/media-backend.md) · [投屏](docs/cast-media-output.md) · [耳机原唱垫音](docs/ear-monitor.md)
- [共享曲库](docs/shared-catalog.md) · [账号同步](docs/user-sync.md) · [更新公告](docs/announcements.md)
- [公网 Remote 协议](docs/internet-remote-v1-protocol.md) · [部署](docs/internet-remote-deployment.md)
- [旧 Python Host 与兼容测试](docs/source-compatibility.md)

## 致谢

- [BBDown](https://github.com/nilaoda/BBDown)
- [FFmpeg](https://github.com/FFmpeg/FFmpeg)

## License 与使用边界

本项目采用 [Apache License 2.0](LICENSE)。使用、修改或移植本项目代码并分发时，请保留版权声明和 [NOTICE](NOTICE) 中的署名。该许可仅适用于本项目自身的源代码和文档，不授予任何 B 站内容、音乐、视频、歌词、封面、字幕、公开播放、下载缓存、商业使用或第三方平台服务的授权。

`bilikara` 是用于本地 / 局域网卡拉 OK 点歌与播放管理的工具，不是 B 站下载器，也不应被作为视频、音频或其他平台内容的下载、保存、分发工具使用。

本地缓存仅服务于当前播放流程。电脑版退出时会自动清理已缓存内容，手机版可在「我的」中手动清理；缓存媒体不属于本项目授权范围，相关权利仍归原权利人或对应平台所有。

使用者应自行确保使用场景符合相关法律法规、平台规则、版权要求，以及公开播放 / 商业使用所需的许可。请勿将本项目用于未经授权的下载、缓存、传播、公开播放、商业放映、规避访问限制、批量抓取或其他可能侵犯第三方权益或违反平台规则的用途。

更完整的法律边界、第三方工具说明和责任说明请阅读 [LEGAL.md](LEGAL.md) 和 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
