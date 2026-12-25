# 文档索引

## 使用

- [快速说明与常见问题](quick-start.md)：点歌、手机控制、排序、来源、双屏、缓存和数据位置。
- [投屏到电视](casting.md)：连接、兼容性测试、电视画面和故障处理。
- [升级说明](upgrading.md)：备份、更新和导入旧数据。
- [在 iPhone / iPad 上安装](ios-install.md)：签名工具、安装步骤和免费账号的限制。
- [自动音量](automatic-volume.md)：设定基准、手动调节、支持的格式和诊断。
- [管理本地来源](source-management.md)：来源的多选、排序、移除和存储规则。
- [账号同步](user-sync.md)：同步哪些数据、如何关闭、合并规则和测试。

## 开发

先读 [AGENTS.md](../AGENTS.md)：目录职责、状态归属、界面规则和检查方法。

- [原生桌面 Host](native-desktop.md)：构建、打包、macOS 验收、数据目录、更新，以及共用的 HTTP 接口和队列规则。
- [Android Host](android-host.md)：构建、签名、权限、WebView 要求、切换到 Remote、更新和设备检查。
- [Android 布局](android-layout.md)：手机和平板的布局选择与手势。
- [iOS Host](ios-host.md)：构建、桥接权限、应用内 Remote、后台播放和设备检查。
- [共享 Host 界面](shared-host-ui.md)：三个平台共用的页面和平台差异。
- [组件所有权](ui/component-ownership.md)：每个共用组件由哪个文件负责。
- [界面设计决定](ui/design-decisions.md)：界面规则的原因和例外。
- [播放引擎](media-backend.md)：各平台的本机播放引擎、回退和自动开始播放。
- [投屏](cast-media-output.md)：投屏的状态、接口、传输方式、合成画面和测试。
- [耳机原唱垫音](ear-monitor.md)：权限、时钟、接口、转码和缓存。
- [播放性能测量](playback-performance.md)：测量方法和已有数据的适用范围。
- [媒体组件](../media-libav/README.md)：libav companion 的功能、边界和测试；[重新构建](../media-libav/REBUILD.md)和 [Android 构建](android-libav.md)另有说明。
- [共享曲库](shared-catalog.md)：数据来源、搜索、缓存和审核接口。
- [更新公告](announcements.md)：公告的格式、展示规则和发布。
- [公网 Remote 协议](internet-remote-v1-protocol.md)：消息、权限和限制。
- [公网 Remote 网络与 TURN](internet-remote-network.md)：连接阶段、诊断、中继配置和隔离测试。
- [公网 Remote 资源发布](internet-remote-deployment.md)：把网页资源交给独立的 Worker 仓库。
- [CI 与 Bundle](ci.md)：检查范围、安装包构建、发布和固定的工具版本。
- [旧 Python Host](source-compatibility.md)：保留范围、启动方式和兼容测试。
