# libav MP4 copy-remux 契约

把一条 H.264 或 AAC 轨原样重新封装成普通的 faststart MP4，不解码、不编码、不混音，也不调整音画对齐。
C 实现在 `media-libav/remux.c`（`probe.c` 的私有实现单元），Rust 封装在 `rust-runtime/src/experimental_libav/remux.rs`。

应用用同一实现规范化缓存（`media_routing.rs`，Android、Linux、macOS 和 Windows）。iOS 的规范化使用 Pure Rust 写入器。
是否回退到 Pure Rust 由 `media_routing.rs` 决定，本操作自身不重试、不回退。

## 输入范围

profile 为 `mp4_single_h264_or_aac_faststart_v1`，入口是
`LibavMetadataProbe::copy_remux_mp4(&CopyRemuxRequest, &AtomicBool)`。

- 输入是受信任、不再变化的本地普通文件，属于自包含的 MP4 族，有 `ftyp`、`moov` 和 `mdat`。
- 总共恰好一条流，且类型符合 `expected_kind`：H.264 视频或 AAC 音频。多轨不会靠挑选或丢弃变成单轨。
- fragmented 输入输出为普通 MP4。本 profile 不输出 fragment。
- FLAC 使用[单独的 profile](FLAC_NORMALIZATION.md)。其他编码和容器、加密内容、中途变化的解码配置都不支持。

## Bilibili 整段文件提取

没有独立音频的分 P 只有音视频合在一起的整段文件。`CopyProfile::Durl` 通过 `bm_probe_durl_v1` 和
`bm_copy_durl_v1` 从单个 FLV 或 MP4 中取出唯一的 AAC 音频或 H.264 视频，复用已协商的 metadata 和 remux 结构。

只有这个 profile 可以忽略另一条流。时间戳、完整解码参数、包计数和负载字节保持不变，并复核输出时间边界。
只读 fd、拒绝子资源、取消、私有暂存和不覆盖发布的规则相同。提取后仍走原缓存路径的单轨规范化，整组发布，失败时不跳过任何已选音轨。
所有平台都可用；companion 没有这两个接口时返回 `durl_unavailable`。

用本机构建的 companion 运行离线混合分 P 测试。环境里的 `ffmpeg` 须能编码 H.264 和 AAC，只用来生成输入样片：

```sh
BILIKARA_TEST_LIBAV_COMPANION=/absolute/path/libbilikara_media_libav.so \
  cargo test --manifest-path rust-runtime/Cargo.toml --locked --lib durl_two_page_cache -- --ignored
```

## ABI、所有权和失败

`bm_remux_info_v1`、`bm_copy_remux_mp4_v1` 和 `bm_remux_release_v1` 独立协商 request、result 和内嵌的 packet scan 尺寸，
不影响 metadata 和 scan。companion 缺少该能力时操作返回 `Unavailable`。AV 对象、枚举和解码配置字节留在 C，
Rust 验证结果后由分配它的 companion 释放。

写入和发布：

1. Rust 以只读 fd 打开输入。目标路径已存在时拒绝，包括悬空的符号链接，以及指向源文件的硬链接或符号链接。
2. 在目标所在的文件系统创建随机命名、独占的 staging 目录（POSIX 权限 `0700`）和空文件。C 只收到这个私有路径，不知道公开目标。
3. 输入的所有子资源 `io_open` 都被拒绝。输出只允许为 faststart 重新只读打开这个 staging 文件。
4. C 依次写文件头、数据包、trailer 和 faststart，检查 AVIO 错误后关闭，再用只读 fd 重新打开，逐字节核对 extradata，
   并核对编码、尺寸、采样率和声道布局。
5. Rust 检查最多 4096 个顶层 box，确认 `moov` 在前且没有 fragment，再复核单轨、编码、可读到 EOF、包数、负载总字节数和 PTS/DTS 的起止边界。
6. 最后一次取消检查后，以不覆盖的原子操作发布（`file_publication.rs`）：Android 用 `renameat2(RENAME_NOREPLACE)`，iOS 用 Darwin 的独占重命名，其他平台用硬链接。

边界按各自的 time base 精确比较，每个边界最多允许 200 ms 偏差（含边界），未知时间不通过。这项容差不证明内容完整，也不代替包数、负载、配置和 EOF 检查。整个过程没有完整解码。
缺少 `mdat` 的源文件是 `InvalidMedia`，即使 metadata 和 scan 都能成功。

发布前的任何错误或取消只清理自己的 staging，不删除其他进程写出的目标。发布成功后，迟到的取消不改变结果，
staging 清理失败只返回警告 `owned_scratch_cleanup_incomplete`。不保证崩溃或断电后的持久性。

错误区分 `Unavailable`、`InvalidRequest`、`SourceMissing`、`DestinationExists`、`UnsupportedFormat`、`UnsupportedCodec`、
`UnsupportedContainerLayout`、`MediaContractViolation`、`InvalidMedia`、`Io`、`Cancelled` 和后端失败。消息只含固定原因和数字阶段，不含路径。

## 时间戳与内容

保留输入的媒体时间线，允许封装器改变 time base。完整复制 `AVCodecParameters`，包括全部 AAC ASC、H.264 avcC 和 coded side data，
只重置由输出封装器选择的 codec tag。输入的标签、track ID 和容器时长不照搬。校验基准在读包前另存一份，因为解复用器读包时可能改写 `codecpar`。

- 每个包连同封装器支持的 side data 原样写入。`AV_PKT_DATA_NEW_EXTRADATA` 与初始配置不同、加密信息或参数变化时拒绝。
- 写文件头之后才按实际的 `AVStream.time_base` 换算时间戳。负数保留。PTS/DTS 缺失、时长未知或非正、DTS 不递增、PTS 小于 DTS
  或超出可表示范围时返回 `UnsupportedContainerLayout`。不补零、不用 `genpts`、不逐个归零。
- 输出固定 `avoid_negative_ts=disabled`、`use_editlist=1`、`movflags=+faststart`，关闭自动 BSF。
- 视频另加 `negative_cts_offsets`：重排帧加上正的起始时间时，否则 edit list 会把时间戳移到零。它只改变 MP4 时间表的写法。测试逐项断言这种输入的时间戳完全不变，不靠 200 ms 容差。
- 读取直接接着探测阶段缓冲的包，不 seek、不重开，也不把整个文件放进内存。
- 取消在读包、写包前后和发布前检查；libav 写 trailer 的每一步不一定都能立即中断。

## 与命令行对照

对照工具只用于开发。前置条件见 [README](README.md#build-and-reproduce)，参数和报告规则见 [COMPARISON](COMPARISON.md)：

```bash
REMUX_PREFIX="/absolute/test-prefix"
REMUX_OUT=/tmp/bilikara-remux
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- libav-companion --prefix "$REMUX_PREFIX" --out "$REMUX_OUT/companion" --test
cargo build --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata
rust-runtime/target/debug/examples/libav_metadata compare \
  "$REMUX_OUT/companion/libbilikara_media_libav.so" "$REMUX_PREFIX" \
  "/absolute/fixtures/aac.m4a" synthetic-aac \
  --copy-remux audio > "$REMUX_OUT/comparison.json" 2>/dev/null
```

默认在临时私有目录生成 `companion.mp4` 和 `reference.mp4`，结束后清理。要保留输出，加 `--keep-outputs /absolute/NEW-directory`：
目录必须不存在，且 `--repeat` 为 1。报告含完整的有效参数，路径用固定占位符，不保存源路径、标签、媒体字节或 stderr。

同构建 ffmpeg 使用 `-copyts -map 0:0 -c copy -copytb 1 -map_metadata -1 -map_metadata:s -1 -map_chapters -1 -fflags -autobsf
-avoid_negative_ts disabled -movflags +faststart -use_editlist 1 -f mp4 -n`，视频的 movflags 为 `+faststart+negative_cts_offsets`。
它不等同于 DownKyi 的全部参数。

除 metadata 和 packet scan 外，还直接比较有序负载、完整 extradata、每包 PTS/DTS/duration 和 skip-samples。每个文件最多 4 MiB、256 包、
24 MiB 的临时 ffprobe JSON，内容只在内存。时间只允许换算到目标 tick 的精确取整（半数远离零）。未知不当作零，也不算已证实相等。
不要求文件字节、metadata 顺序或 padding 相同。带诊断信息的命令行执行不算干净的参考。

fragmented AAC 转成普通 MP4 后，末包可能多出 `discard_padding`：AAC-LC 每帧 1024 个样本，末包时长较短时差值写成尾部丢弃。
比较器只认可与同一完整 AAC-LC 配置和已知精确时长匹配的这一末包写法，不推广到 HE-AAC，也不容忍其他偏差。
两边共用 libav，一致不构成独立解码或浏览器播放的证据。

## 回归测试

```bash
npm run test:media -- \
  --companion "$REMUX_OUT/companion/libbilikara_media_libav.so" \
  --prefix "$REMUX_PREFIX" --fixtures "/absolute/fixtures" \
  --long-fixture /absolute/fixtures/synthetic_hires_large.mp4 \
  --out "$REMUX_OUT/live" --copy-remux \
  --old-companion "/absolute/previous-metadata-companion.so" \
  --shim-test "$REMUX_OUT/companion/test_shim" \
  --remux-old-companion /absolute/previous-scan-companion.so \
  --fault-companion "$REMUX_OUT/companion/libbilikara_media_libav_test.so" \
  --fragmented-fixture /absolute/fixtures/fragmented.m4a
```

`--copy-remux` 包含 packet scan 的检查，因此只能在 Linux 上运行。两个旧 companion 分别只有 metadata 和只到 scan，用来确认缺少能力时的行为。
`--test` 额外构建的 fault companion 只供测试加载：它在第三个包写入后触发取消，在 trailer 完成后返回 EIO，或在第三次读包后注入 EIO、损坏标记、
未知 DTS 和变化的解码配置，由此检查真实的 staging、发布和清理。测试还覆盖初次检查后才出现的目标、源文件别名、悬空符号链接、迟到的取消和清理失败，
并用漏包、截短的配置、改动的负载、PTS 和 padding 作负控。

## 参考

ABI 和所有权以固定的 **9.0.1** 头文件（`avformat.h`、`avio.h`、`codec_par.h`、`packet.h`）和同版本的 `codec_par.c`、`packet.c`、`mux.c`、`movenc.c`、
`mux_utils.c`、`mov.c`、`demux.c` 为准。背景资料：[remuxing 示例](https://ffmpeg.org/doxygen/trunk/remuxing_8c-example.html)、
[MP4 muxer 文档](https://ffmpeg.org/ffmpeg-formats.html#mov_002c-mp4_002c-ismv)。
