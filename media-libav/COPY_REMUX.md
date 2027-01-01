# libav MP4 copy-remux 契约

本契约和 durl 的检查只约束原有操作。[本地视频](LOCAL_VIDEO.md) 使用独立接口，不能用它放宽下载文件的检查。

把一条 H.264 或 AAC 轨原样重新封装成普通的 faststart MP4，不解码、不编码、不混音，也不调整音画对齐。
C 实现在 `media-libav/remux.c`（`probe.c` 的私有实现单元），Rust 封装在 `rust-runtime/src/experimental_libav/remux.rs`。

应用用同一实现规范化缓存（`media_routing.rs`，Android、Linux、macOS 和 Windows）。iOS 的规范化使用 Pure Rust 写入器。
是否回退到 Pure Rust 由 `media_routing.rs` 决定，本操作自身不重试、不回退。

## 输入范围

入口是 `LibavMetadataProbe::copy_remux_mp4(&CopyRemuxRequest, &AtomicBool)`。

- 输入是受信任、不再变化的本地普通文件，属于自包含的 MP4 族，有 `ftyp`、`moov` 和 `mdat`。缺少 `mdat` 是 `InvalidMedia`，即使 metadata 和 scan 都能成功。
- 总共恰好一条流，且类型符合 `expected_kind`。多轨不会靠挑选或丢弃变成单轨。
- fragmented 输入输出为普通 MP4。本 profile 不输出 fragment。
- FLAC 使用[单独的 profile](FLAC_NORMALIZATION.md)。其他编码和容器、加密内容、中途变化的解码配置都不支持。

## Bilibili 整段文件提取

没有独立音频的分 P 只有音视频合在一起的整段文件。`CopyProfile::Durl` 从单个 FLV 或 MP4 中取出唯一的 AAC 音频或 H.264 视频。

**只有这个 profile 可以忽略另一条流。** 时间戳、完整解码参数、包计数和负载字节保持不变，并复核输出时间边界。输入、取消、暂存和发布的规则相同。
提取后仍走原缓存路径的单轨规范化，整组发布，失败时不跳过任何已选音轨。所有平台都可用；companion 没有这些接口时返回 `durl_unavailable`。

用本机构建的 companion 运行离线混合分 P 测试。环境里的 `ffmpeg` 须能编码 H.264 和 AAC，只用来生成输入样片：

```sh
BILIKARA_TEST_LIBAV_COMPANION=/absolute/path/libbilikara_media_libav.so \
  cargo test --manifest-path rust-runtime/Cargo.toml --locked --lib durl_two_page_cache -- --ignored
```

## 所有权、写入和发布

能力单独协商，缺少时返回 `Unavailable`，不影响 metadata 和 scan。AV 对象、枚举和解码配置字节留在 C，Rust 验证结果后由分配它的 companion 释放。

1. 目标路径已存在时拒绝，包括悬空的符号链接，以及指向源文件的硬链接或符号链接。
2. 在目标所在的文件系统创建随机命名、独占的 staging 目录和空文件。C 只收到这个私有路径，不知道公开目标。
3. 输入的所有子资源 `io_open` 都被拒绝。输出只允许为 faststart 重新只读打开这个 staging 文件。
4. C 写完并关闭后用只读 fd 重新打开，逐字节核对 extradata，并核对编码、尺寸、采样率和声道布局。
5. Rust 确认 `moov` 在前且没有 fragment，再复核单轨、编码、可读到 EOF、包数、负载总字节数和 PTS/DTS 的起止边界。
6. 最后一次取消检查后，以不覆盖的原子操作发布（`file_publication.rs`）。

每个时间边界最多允许 200 ms 偏差，未知时间不通过。这项容差不证明内容完整，也不代替包数、负载、配置和 EOF 检查。整个过程没有完整解码。

发布前的任何错误或取消只清理自己的 staging，不删除其他进程写出的目标。发布成功后，迟到的取消不改变结果，
staging 清理失败只返回警告。不保证崩溃或断电后的持久性。错误消息只含固定原因和数字阶段，不含路径。

## 时间戳与内容

保留输入的媒体时间线，允许封装器改变 time base。完整复制 `AVCodecParameters`，包括全部 AAC ASC、H.264 avcC 和 coded side data，
只重置由输出封装器选择的 codec tag。输入的标签、track ID 和容器时长不照搬。校验基准在读包前另存一份，因为解复用器读包时可能改写 `codecpar`。

- 每个包连同封装器支持的 side data 原样写入。解码配置中途变化、加密信息或参数变化时拒绝。
- 写文件头之后才按实际的 `AVStream.time_base` 换算时间戳。负数保留。时间戳缺失、时长未知或非正、DTS 不递增、PTS 小于 DTS 时返回 `UnsupportedContainerLayout`。不补零、不用 `genpts`、不逐个归零。
- 输出固定 `avoid_negative_ts=disabled`、`use_editlist=1`、`movflags=+faststart`，关闭自动 BSF。
- 视频另加 `negative_cts_offsets`：重排帧加上正的起始时间时，否则 edit list 会把时间戳移到零。测试逐项断言这种输入的时间戳完全不变，不靠 200 ms 容差。
- 读取直接接着探测阶段缓冲的包，不 seek、不重开，也不把整个文件放进内存。

## 与命令行对照

对照工具只用于开发，规则见 [COMPARISON](COMPARISON.md)，给它的 `compare` 命令加上 `--copy-remux audio` 或 `--copy-remux video`。要保留输出，加 `--keep-outputs /absolute/NEW-directory`（目录必须不存在，且 `--repeat` 为 1）。

除 metadata 和 packet scan 外，还直接比较有序负载、完整 extradata、每包 PTS/DTS/duration 和 skip-samples。时间只允许换算到目标 tick 的精确取整。未知不当作零，也不算已证实相等。
不要求文件字节、metadata 顺序或 padding 相同。命令行参数不等同于 DownKyi 的全部参数。

fragmented AAC 转成普通 MP4 后，末包可能多出 `discard_padding`：AAC-LC 每帧 1024 个样本，末包时长较短时差值写成尾部丢弃。
比较器只认可与同一完整 AAC-LC 配置和已知精确时长匹配的这一末包写法，不推广到 HE-AAC，也不容忍其他偏差。
两边共用 libav，一致不构成独立解码或浏览器播放的证据。

## 回归测试

```bash
npm run test:media -- \
  --companion /absolute/companion/libbilikara_media_libav.so \
  --prefix /absolute/test-prefix --fixtures /absolute/fixtures \
  --long-fixture /absolute/fixtures/synthetic_hires_large.mp4 \
  --out /tmp/bilikara-remux --copy-remux \
  --old-companion /absolute/previous-metadata-companion.so \
  --shim-test /absolute/companion/test_shim \
  --remux-old-companion /absolute/previous-scan-companion.so \
  --fault-companion /absolute/companion/libbilikara_media_libav_test.so \
  --fragmented-fixture /absolute/fixtures/fragmented.m4a
```

`--copy-remux` 包含 packet scan 的检查，因此只能在 Linux 上运行。两个旧 companion 分别只有 metadata 和只到 scan，用来确认缺少能力时的行为。
fault companion 由 `xtask libav-companion --test` 构建，只供测试加载，在真实的写入过程中注入取消、EIO、损坏标记和变化的配置，由此检查 staging、发布和清理。
漏包、截短的配置、改动的负载、PTS 和 padding 的负控须保留。

ABI 和所有权以固定的 **9.0.1** 头文件和同版本的 C 源码为准。
