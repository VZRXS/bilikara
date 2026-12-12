# bilikara

`bilikara` 是一个支持 Bilibili 与 YouTube 视频的卡拉 OK 点歌平台。主要由 OpenAI Codex 协助设计与实现，并经过人工整理、验证与迭代。

[下载桌面版](https://github.com/VZRXS/bilikara/releases) · [开始使用](#开始使用) · [快速说明与常见问题](docs/quick-start.md) · [开发文档](#开发)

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

> [!NOTE]
> 自 v0.8.0 系列起提供 Android Host 测试版 APK。当前源码也已包含独立的 iOS Host 和 Actions 的 IPA 构建入口；未签名 IPA 需自行完成签名与安装。构建通过不等于真机、投屏或后台播放验收，版本与能力边界见 [Android Host](docs/android-host-beta.md) 和 [iOS Host](docs/ios-host.md)。
> Android 版要求 WebView 111 及以上，Android 14 及以上系统通常满足要求；兼容模式最低适配 WebView 83（Android 11 初始版本）。实际兼容性取决于设备的 WebView。

> [!IMPORTANT]
> **从 v0.8.0-preview.2 及更早版本升级时，请下载对应系统与架构的完整包，并保留旧数据。** 简要步骤见 [升级说明](docs/upgrading.md)。

## 开始使用

1. 桌面端从 [Releases](https://github.com/VZRXS/bilikara/releases) 下载并解压对应平台的完整包，Windows 打开 `bilikara-desktop.exe`，macOS 打开 `bilikara-desktop.app`；Android 端安装与设备架构匹配的测试版 APK。
2. 在「本场用户」添加参与者，选择点歌人，再粘贴 Bilibili / YouTube 视频链接或 BV / av 号；也可搜索和浏览曲库。缓存完成后开始播放。
3. 点歌手机与 Host 连接同一网络，打开 Host 的「手机点歌」并扫码。Host 可以运行在电脑或移动设备上；Remote 是点歌与控制页面，投屏房间是接收设备。异地使用时，先创建公网房间，再通过公网入口和房间密码连接。

> [!NOTE]
> **macOS 首次打开被系统拦截时**，先尝试打开 App，再前往「系统设置 → 隐私与安全性 → 安全性」，找到 bilikara 并点击「仍要打开」，按系统提示确认。完成一次授权后即可正常启动。

手机连接、来源拉取、轮转排序和旧场次导出等具体用法见 [快速说明与常见问题](docs/quick-start.md)。
公网网页能打开仍不保证设备间可连接；连接阶段、网络限制和管理员可选 TURN 见 [公网 Remote 网络说明](docs/internet-remote-network.md)。

## 找歌与点歌

- **快速点歌**：支持 Bilibili 链接、BV / av 号、b23.tv 分享文案及常见 YouTube 单视频链接；可点歌或顶到下一首。
- **搜索与发现**：搜索共享曲库或本地曲库，按类别、作品名、歌手浏览；点击封面查看歌曲详情。
- **来源与试试运气**：按 UID 拉取 UP 主稿件、收藏夹等元数据，供来源、本地搜索与试试运气共用；共享曲库、类别和歌手浏览使用在线共享数据库。拉取任务排队处理，失败可重试；Host 可在拉取期间多选、调整来源顺序和移除本地来源，详见[来源管理](docs/source-management.md)。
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

扫码并选择本场身份后，手机可以点歌、调整队列和控制播放。轻点编号可查看拖动提示，按住编号或手柄上下拖动，松手后提交；也可使用歌曲右侧菜单移除或顶歌。队列被其他设备改动时会提示重新拖动。

点击或上划底部播放栏展开控制抽屉，可暂停、重唱、切歌、前后跳转 15 秒、切换音轨，或调整音量、音画延迟和升降调。竖屏长按切歌向左展开重唱，松手后点选，或拖到重唱后松手执行；横屏直接显示重唱。进度条第一次点按显示拖拽球，再次点按或拖动才定位。从抽屉右上角「评价」进入视频打分，为已播放的歌曲选择 1～5 星。抽屉手势与控件优先级见[快速说明](docs/quick-start.md#如何使用播放抽屉与进度条)。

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

## 历史与歌单导出

历史记录保留点过的歌曲，方便重新点歌。Host 和已登记身份的本地 Remote 可在 **「历史记录 → 导出」** 选择本场已播放记录、按日期归档的指定场次，或累计点歌历史，保存为 CSV 或歌单图片；多页图片打包为 ZIP。结束一场并重新打开后仍可选择旧场次。指定场次只包含该场的记录，不混入更早场次。公网 Remote 不支持歌单导出。

<p align="center">
  <img src="images/playlist_export.png" alt="仅导出所选场次的示例歌单" width="600">
</p>

## 全屏与双屏播放

单屏可直接全屏播放；连接电视或投影仪后，在右上角「双屏显示」中选择观众屏，电脑保留点歌与播放控制。可点击「识别屏幕」查看各屏编号。观众屏和全屏画面均可显示手机点歌二维码，其他人随时扫码加入；收到新点歌时，左上角会显示歌曲提示。

**双屏模式需在系统显示设置中选择「扩展」，不能使用「复制」或镜像模式。** Windows 可按 `Win + P` 选择「扩展」。

<table>
  <tr>
    <td width="50%" align="center" valign="top">
      <img src="images/dual_screen_control.png" alt="双屏显示：电脑保留点歌队列与播放控制台" width="100%"><br>
      <sub>控制台：点歌与播放控制</sub>
    </td>
    <td width="50%" align="center" valign="top">
      <img src="images/fullscreen.png" alt="双屏显示：观众屏完整视频与右上角手机点歌二维码" width="100%"><br>
      <sub>观众屏：播放与扫码入口</sub>
    </td>
  </tr>
</table>

## 设置与维护

桌面「运行设置」保留 Bilibili 登录、缓存占用与数量、切歌延迟、清晰度、优先 Hi-Res 和新点歌曲默认音轨；手机 Host 在「我的」使用同一组快调。播放引擎、下载器和自动重置音画延迟位于「设置 → 播放与下载」，快调中的「播放与下载设置」可直接进入该分组。

桌面右侧栏的「工具设备」独立管理投屏设备和局域网耳返；手机底部仍保留五个入口，这两个工具放在「我的 → 设置」最上方。设置中的「高级与系统维护」卡片保留应用更新、播放恢复、诊断和数据管理子组。「设置 → 外观」还可选择点歌人的多色／主题色与标签／文字显示，默认使用多色标签。

开启自动检查后，每次启动检查一次，已有更新操作时等待结束后补查。桌面和 Android 在应用私有设置中保留自动检查与预览版选择；iOS 当前仍使用网页来源存储，并只提供版本检查和前往 GitHub Release，不负责 IPA 下载、签名或安装。详见[升级与更新说明](docs/upgrading.md)。

<table>
  <tr>
    <td width="35%" align="center" valign="top">
      <img src="images/server_settings.png" alt="运行设置菜单示例：缓存快调和 Bilibili 扫码登录" width="100%"><br>
      <sub>运行设置与扫码登录</sub>
    </td>
    <td width="65%" align="center" valign="top">
      <img src="images/ui_settings.png" alt="设置工作区：语言、主题、更新与维护" width="100%"><br>
      <sub>语言、外观与维护</sub>
    </td>
  </tr>
</table>

- 歌曲会提前缓存，失败后可重试；退出后清理播放缓存，歌单和播放器设置会保留。
- 默认使用内置 Rust Native，也可选择 DownKyi / aria2c。BBDown 自 v0.9 起已弃用，不再随应用提供；旧版保存的 BBDown 下载源会显示为不可用，需要手动改选。Bilibili 登录二维码过期后自动刷新，凭据保存在本机，请勿分享登录凭据或完整数据目录。
- Hi-Res 与清晰度都在新建下载任务时生效，不会中断正在下载的任务或自动重下已缓存歌曲。[自动音量（实验性功能）](docs/automatic-volume.md)默认关闭，须由 Host 明确设定基准。
- 遇到播放或启动问题，可在设置中导出诊断包。Windows 数据位于应用旁的 `runtime/data/`；macOS 位于 `~/Library/Application Support/bilikara/data/`。

## 开发

当前桌面、Android 和 iOS Host 共用 Rust 后端与网页组件，Rust AppState 是业务状态的唯一权威；Tauri 与平台适配器处理窗口、设备、权限和生命周期。移动端在应用进程内运行 Host。开发入口、验证范围和目录职责见 [AGENTS.md](AGENTS.md)，具体指南如下：

- [原生桌面与本地构建](docs/native-desktop.md) · [macOS 开发包验收](docs/macos_testing.md)
- [Android Host](docs/android-host-beta.md) · [iOS Host](docs/ios-host.md)
- [媒体依赖与打包](media-libav/PACKAGING.md) · [CI、Bundle 与平台验证](docs/ci.md)
- [共享 UI 规范](docs/v0.9-ui-design-audit.md) · [组件所有权](docs/ui/component-ownership.md)
- [版本路线图](docs/version-roadmap.md) · [共享曲库](docs/shared-catalog.md)
- [deprecated 旧 Python Host 与兼容测试](docs/source-compatibility.md)

## 致谢

- [BBDown](https://github.com/nilaoda/BBDown)
- [FFmpeg](https://github.com/FFmpeg/FFmpeg)

## License 与使用边界

本项目采用 [MIT License](LICENSE)。该许可仅适用于本项目自身的源代码和文档，不授予任何 B 站内容、音乐、视频、歌词、封面、字幕、公开播放、下载缓存、商业使用或第三方平台服务的授权。

`bilikara` 是用于本地 / 局域网卡拉 OK 点歌与播放管理的工具，不是 B 站下载器，也不应被作为视频、音频或其他平台内容的下载、保存、分发工具使用。

本地缓存仅服务于当前播放流程。服务退出后会自动清理已缓存内容；缓存媒体不属于本项目授权范围，相关权利仍归原权利人或对应平台所有。

使用者应自行确保使用场景符合相关法律法规、平台规则、版权要求，以及公开播放 / 商业使用所需的许可。请勿将本项目用于未经授权的下载、缓存、传播、公开播放、商业放映、规避访问限制、批量抓取或其他可能侵犯第三方权益或违反平台规则的用途。

更完整的法律边界、第三方工具说明和责任说明请阅读 [LEGAL.md](LEGAL.md) 和 [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)。
