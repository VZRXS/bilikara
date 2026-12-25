# FLAC-in-MP4 → native FLAC 契约

`CopyProfile::Flac` 把 MP4 里的 FLAC 样本原样写成 native `.flac`，不编码、不重采样、不增删样本。
C 数据包循环、暂存、发布、取消和错误分类与 [copy-remux](COPY_REMUX.md) 相同，本文只写 FLAC 的差异。

缓存规范化的目标扩展名为 `.flac` 时，`media_routing.rs` 在 Android、Linux、macOS 和 Windows 上选用本 profile；iOS 使用 Pure Rust 写入器。
能力单独协商，缺少时对 FLAC 请求返回 `Unavailable`，MP4、probe 和 scan 不受影响。

## 输入和输出

输入是可信、不再变化的本地自包含 MP4 族文件，总共恰好一条 FLAC 音频流。格式由解复用器和编码确定，与扩展名无关。
视频、第二条音频或封面等任何额外的流都违反契约。`moov` 和 `mdat` 必须存在。

输出含正常的 metadata 头和完整的 34 字节 STREAMINFO，不复制输入的标签、章节和封面。重新打开后逐字节核对 extradata、采样率、声道和位深，只有下面说明的总采样数字段可以改变。

## 时间语义

只支持从零开始、连续、没有裁剪的样本序列，按原顺序保留全部编码样本。发现偏移、间隙、裁剪、重复或配置改变时返回 `UnsupportedContainerLayout`，不修改样本来修复时间。

- 真实的样本数来自 FLAC 帧头解析器。DASH 封装的时间戳可能被取整，所以每个边界和每帧时长最多允许 **200 ms** 的容器时间差。这是兼容阈值，不是典型的舍入误差，也不逐帧累积。解复用得到的 PTS/DTS 仍须从零开始严格连续。
- STREAMINFO 已知的总采样数与实际累计数也用 200 ms 容差。范围内的不一致在输出头部改为实际值，零表示未知并原样保留。`nb_frames` 只是提示，不符时不拒绝。
- 不按容器时长删减样本，超过 200 ms 一律拒绝。

这项容差容忍来源端不准确的元数据，不证明音频完整：来源缺失的部分如果仍形成连续可读的流，且差异在阈值内，就无法识别。
它也不是任意 edit list 的解析器；raw FLAC 不保留 edit list、间隙、裁剪和呈现偏移，不能表达为上述样本序列的时间线不支持。

STREAMINFO 中最小和最大帧长、总采样数和 MD5 的零值表示未知，原样保留。已有的 MD5 不代替 PCM 校验。复制过程不能发现所有编码层损坏。

## 与命令行和 Pure Rust 对照

规则见 [COMPARISON](COMPARISON.md)，给它的 `compare` 命令加上 `--flac audio`。先完成 companion 契约，再做命令行和 Pure Rust 对照。Pure Rust 无法处理的输入记为 `not_comparable`。

- 编码内容按顺序逐字节比较，忽略包的分组和 MP4 时间戳。comment、padding、顺序、容器码率和文件大小不同都不算音频差异。
- PCM 只在开发工具里解码，不加重采样或滤镜，必须完整到 EOF。源和输出直接逐字节比较，并核对精确的每声道样本数。
- Claxon 提供独立证据，因为其余三路都共用 libav。它不支持的输入（包括 32-bit）记为 `not_comparable`。
- 媒体、包数和 PCM 超过上限即失败，不会只比较前缀。报告不含 PCM、编码负载、标签、私有路径、stderr 或凭证。

## 回归测试

包含 metadata、scan 和 MP4 的检查，只能在 Linux 上运行：

```bash
npm run test:media -- \
  --companion /absolute/companion/libbilikara_media_libav.so \
  --prefix /absolute/test-prefix --fixtures /absolute/fixtures \
  --long-fixture /absolute/fixtures/synthetic_hires_large.mp4 \
  --out /tmp/bilikara-flac --flac \
  --old-companion /absolute/previous-metadata-companion.so \
  --shim-test /absolute/companion/test_shim \
  --remux-old-companion /absolute/previous-scan-companion.so \
  --fault-companion /absolute/companion/libbilikara_media_libav_test.so \
  --fragmented-fixture /absolute/fixtures/fragmented.m4a \
  --flac-old-companion /absolute/previous-remux-companion.so
```

测试须保留：16/24-bit 立体声、未知总数和已知 WAV 的完整 PCM 与 Claxon 对照；单个 bit 改动、丢失样本和声道交换必须失败；
时间和总采样数在正负 200 ms 边界、超出一个采样点和中途超界的结果；以及真实发布过程中的取消、读写和 trailer 错误、竞争目标、迟到的取消和没有残留的暂存或描述符。

实现和 ABI 以固定的 **9.0.1** 头文件和同版本的 FLAC 与 MOV 源码为准。STREAMINFO 见 [RFC 9639](https://www.rfc-editor.org/rfc/rfc9639.html#section-8.2)。
