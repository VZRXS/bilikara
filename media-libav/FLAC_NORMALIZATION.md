# FLAC-in-MP4 → native FLAC 契约

`CopyProfile::Flac`（profile `mp4_single_flac_to_native_flac_v1`）把 MP4 里的 FLAC 样本原样写成 native `.flac`，不编码、不重采样、不增删样本。
入口为 `LibavMetadataProbe::copy_profile(&CopyRemuxRequest, CopyProfile::Flac, &AtomicBool)`。
C 数据包循环、暂存、发布、取消和错误分类与 [copy-remux](COPY_REMUX.md) 相同，本文只写 FLAC 的差异。

缓存规范化的目标扩展名为 `.flac` 时，`media_routing.rs` 在 Android、Linux、macOS 和 Windows 上选用本 profile；iOS 使用 Pure Rust 写入器。

`bm_flac_info_v1` 和 `bm_copy_flac_v1` 单独协商，沿用 remux 的 request、result 和释放接口。缺少它们的 companion 对 FLAC 请求返回 `Unavailable`，MP4、probe 和 scan 不受影响。

## 输入和输出

输入是可信、不再变化的本地自包含 MP4 族文件，总共恰好一条 FLAC 音频流。格式由解复用器和编码确定，与扩展名无关。
视频、第二条音频或封面等任何额外的流都违反契约。`moov` 和 `mdat` 必须存在，metadata 探测成功不能代替这项检查。

输出含 `fLaC`、正常的 metadata 头和完整的 34 字节 STREAMINFO。封装器可以写自己的 vendor comment、默认 padding 和必要的声道掩码；
不复制输入的标签、章节和封面。重新打开后逐字节核对 extradata、采样率、声道和位深，只有下面说明的总采样数字段可以改变。

## 时间语义

只支持从零开始、连续、没有裁剪的样本序列，按原顺序保留全部编码样本。检查 `start_time`、首尾 padding、seek preroll、包的 PTS/DTS/duration、
skip/discard side data、流时长和已知的总采样数。发现偏移、间隙、裁剪、重复或配置改变时返回 `UnsupportedContainerLayout`，不修改样本来修复时间。

- 真实的样本数来自 FLAC 帧头解析器。DASH 封装的时间戳可能被取整，所以每个边界和每帧时长最多允许 **200 ms** 的容器时间差（含边界）。这是兼容阈值，不是典型的舍入误差，也不逐帧累积。
- 解复用得到的 PTS/DTS 仍须从零开始严格连续。
- STREAMINFO 已知的总采样数与实际累计数也用 200 ms 容差。范围内的不一致在输出头部改为实际值，零表示未知并原样保留。`nb_frames` 只是提示，不符时不拒绝。
- 不按容器时长删减样本，超过 200 ms 一律拒绝。

这项容差容忍来源端不准确的元数据，不证明音频完整：来源缺失的部分如果仍形成连续可读的流，且差异在阈值内，就无法识别。
它也不是任意 edit list 的解析器。raw FLAC 不保留容器的 edit list、间隙、裁剪和呈现偏移，不能表达为上述样本序列的时间线不支持。

STREAMINFO 只检查采样率、声道、位深和 block 大小的合法性。最小和最大帧长、总采样数和 MD5 的零值表示未知，原样保留。已有的 MD5 不代替 PCM 校验。
复制过程不能发现所有编码层损坏。

## 与命令行和 Pure Rust 对照

前置条件见 [README](README.md#build-and-reproduce)，参数和报告规则见 [COMPARISON](COMPARISON.md)：

```bash
FLAC_PREFIX="/absolute/test-prefix"
FLAC_OUT=/tmp/bilikara-flac
cargo run --manifest-path xtask/Cargo.toml --locked --target host-tuple -- libav-companion --prefix "$FLAC_PREFIX" --out "$FLAC_OUT/companion" --test
cargo build --manifest-path rust-runtime/Cargo.toml --locked --example libav_metadata
rust-runtime/target/debug/examples/libav_metadata compare \
  "$FLAC_OUT/companion/libbilikara_media_libav.so" "$FLAC_PREFIX" \
  "/absolute/fixtures/flac.mp4" synthetic-flac-96k24 \
  --flac audio
```

输出默认自动清理。`--keep-outputs /absolute/NEW-directory` 保留 `companion.flac`、`reference.flac` 和 `pure-rust.flac`，目录不得已存在。
先完成 companion 契约，再做命令行和 Pure Rust 对照。Pure Rust 无法处理的输入记为 `not_comparable`。

命令行使用 `-map 0:0 -c copy -map_metadata -1 -map_metadata:s -1 -map_chapters -1 -fflags -autobsf -avoid_negative_ts disabled -write_header 1 -f flac -n`。
它的自动 encoder comment 可能多几个字节；comment、padding、顺序、容器码率和文件大小不同都不算音频差异。

- 编码内容按顺序逐字节比较，忽略包的分组和 MP4 时间戳。包数相等不是跨解复用器的等价规则。
- PCM 只在开发工具里解码：同构建 ffmpeg 用 `-map 0:0 -c:a pcm_s32le -f s32le pipe:1`，不加 `-ar`、`-ac` 或滤镜，必须完整到 EOF。源和输出直接逐字节比较，并核对精确的每声道样本数。
- Claxon 提供独立证据：它返回原精度的整数，先扩展到 i64，乘 `2^(32-bits)` 后逐样本比较。它不支持的输入（包括 32-bit）记为 `not_comparable`。其余三路都共用 libav。
- 上限为 4 MiB 压缩媒体、256 包、24 MiB 内容 JSON 和 16 MiB PCM，超限即失败，不会只比较前缀。报告不含 PCM、编码负载、标签、私有路径、stderr 或凭证。

## 回归测试

包含 metadata、scan 和 MP4 的检查，只能在 Linux 上运行：

```bash
npm run test:media -- \
  --companion "$FLAC_OUT/companion/libbilikara_media_libav.so" \
  --prefix "$FLAC_PREFIX" --fixtures "/absolute/fixtures" \
  --long-fixture /absolute/fixtures/synthetic_hires_large.mp4 \
  --out "$FLAC_OUT/live" --flac \
  --old-companion "/absolute/previous-metadata-companion.so" \
  --shim-test "$FLAC_OUT/companion/test_shim" \
  --remux-old-companion /absolute/previous-scan-companion.so \
  --fault-companion "$FLAC_OUT/companion/libbilikara_media_libav_test.so" \
  --fragmented-fixture /absolute/fixtures/fragmented.m4a \
  --flac-old-companion /absolute/previous-remux-companion.so
```

测试须保留：16/24-bit 立体声、未知总数和已知 WAV 的完整 PCM 与 Claxon 对照；单个 bit 改动、丢失样本和声道交换必须失败；
错误的编码和类型、多轨、raw 输入、缺少 mdat、错误的 STREAMINFO 和 edit list 裁剪；
时间和总采样数在正负 200 ms 边界、超出一个采样点和中途超界的结果，放行时 PCM、样本总数和源文件不变，未知总数保持未知；
以及真实发布过程中的取消、读写和 trailer 错误、竞争目标、配置变化、迟到的取消、清理警告，和没有残留的暂存或描述符。

## 参考

实现和 ABI 以固定的 **9.0.1** `avformat.h`、`codec_par.h`、`packet.h` 及 `flacenc.c`、`flacenc_header.c`、`flacdec.c`、`mov.c` 为准：
`mov_read_dfla` 导出完整 STREAMINFO，`avcodec_parameters_copy` 深拷贝配置，封装器用 `write_header=1` 写正常的头。背景资料：
[FLAC muxer 文档](https://ffmpeg.org/ffmpeg-formats.html#flac-2)、[RFC 9639 STREAMINFO](https://www.rfc-editor.org/rfc/rfc9639.html#section-8.2)、
[RFC 9639 frame 语义](https://www.rfc-editor.org/rfc/rfc9639.html#section-9)。
