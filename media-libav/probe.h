// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

#ifndef BILIKARA_LIBAV_PROBE_H
#define BILIKARA_LIBAV_PROBE_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif

/* Project ABI v1. No FFmpeg types/enums cross this boundary.
 * All arrays have explicit byte lengths (UTF-8, no required trailing NUL).
 * The companion owns one aggregate result; only bm_release may free it.
 * Request/callback/descriptor are borrowed until bm_probe_metadata returns.
 * The caller keeps the library loaded until all calls/releases have finished. */
#define BM_ABI 1u
#define BM_STREAMS 32u
#define BM_TEXT 128u
#define BM_CONFIG 2048u
#define BM_OK 0u
#define BM_UNAVAILABLE 1u
#define BM_INVALID_REQUEST 2u
#define BM_SOURCE_MISSING 3u
#define BM_UNSUPPORTED_FORMAT 4u
#define BM_UNSUPPORTED_CODEC 5u
#define BM_CONTRACT 6u
#define BM_INVALID_MEDIA 7u
#define BM_IO 8u
#define BM_CANCELLED 9u
#define BM_BACKEND_FAILURE 10u

/* Optional-field bits. Absent values are unspecified, never sentinels. */
#define BM_DURATION 1u
#define BM_START 2u
#define BM_TIME_BASE 4u
#define BM_WIDTH 8u
#define BM_HEIGHT 16u
#define BM_RATE 32u
#define BM_CHANNELS 64u
#define BM_BIT_RATE 128u
#define BM_RAW_BITS 256u

typedef struct { uint32_t len; uint8_t bytes[BM_TEXT]; } BmText;
typedef struct { uint32_t len; uint8_t bytes[BM_CONFIG]; } BmConfig;
typedef struct {
    uint32_t abi, request_size, result_size, stream_size;
    uint32_t build_versions[3], runtime_versions[3]; /* format, codec, util */
    BmText backend, build_version, runtime_version;
    BmConfig build_config, runtime_configs[3];
} BmInfo;
typedef struct {
    int32_t fd; /* Read-only, seekable, regular file, positioned at start. */
    int32_t (*cancelled)(void *opaque); /* Must not unwind. */
    void *opaque;
} BmRequest;
typedef struct {
    uint32_t index, media_type, present;
    /* Project media types: 0 unknown, 1 video, 2 audio, 3 subtitle,
     * 4 data, 5 attachment. Codec is a name, never an AVCodecID. */
    BmText codec;
    int64_t duration_ticks, start_ticks;
    int32_t time_base_num, time_base_den;
    uint32_t width_px, height_px, sample_rate_hz, channels;
    int64_t bit_rate_bps;
    uint32_t raw_bit_depth;
} BmStream;
typedef struct {
    uint32_t status, inspection_level; /* 1 = stream_metadata */
    BmText message, container;
    uint32_t present, stream_count;
    int64_t duration_us, start_time_us, bit_rate_bps;
    BmStream streams[BM_STREAMS];
} BmResult;

#if defined(_WIN32)
#define BM_EXPORT __declspec(dllexport)
#elif defined(__GNUC__)
#define BM_EXPORT __attribute__((visibility("default")))
#else
#define BM_EXPORT
#endif
BM_EXPORT uint32_t bm_abi_version(void);
BM_EXPORT uint32_t bm_get_info(uint32_t size, BmInfo *info);
/* Non-OK function status means no result (e.g. allocation failure).
 * Otherwise inspect result->status and release even error/cancelled results. */
BM_EXPORT uint32_t bm_probe_metadata(const BmRequest *request, BmResult **result);
BM_EXPORT void bm_release(BmResult *result);

/* Additive, independently sized scan schema. M1 structs/exports stay unchanged;
 * absence of these symbols means scanning is unavailable, not a CLI fallback.
 * One exact audio/video stream per call, including in a muxed input. */
#define BM_SCAN_SCHEMA 1u
#define BM_SCAN_INCOMPLETE 0u
#define BM_SCAN_EOF 1u
#define BM_SCAN_PTS 1u
#define BM_SCAN_DTS 2u
#define BM_SCAN_BASE 4u
typedef struct {
    uint32_t schema, request_size, result_size, summary_size;
} BmScanInfo;
typedef struct {
    BmRequest input;
    uint32_t stream_index, media_type; /* exactly 1 video or 2 audio */
} BmScanRequest;
typedef struct {
    uint32_t index, media_type, present;
    BmText codec;
    int32_t time_base_num, time_base_den;
    uint64_t packet_count, payload_bytes, corrupt_packets;
    int64_t pts_min, pts_max, dts_min, dts_max; /* ticks, not decode end */
} BmPacketSummary;
typedef struct {
    uint32_t status, inspection_level, terminal, selected_count; /* depth 2 */
    uint64_t demuxed_packets, incidental_corrupt_packets;
    BmPacketSummary selected; /* valid only when selected_count == 1 */
} BmScanResult;
BM_EXPORT uint32_t bm_scan_info_v1(uint32_t size, BmScanInfo *info);
BM_EXPORT uint32_t bm_scan_packets_v1(const BmScanRequest *request, BmScanResult **result);
BM_EXPORT void bm_scan_release_v1(BmScanResult *result);

/* Optional full audio decode, independent of probe/scan/remux ABI. Only a
 * single mono/stereo audible audio stream; no downmix/resample/video decoding.
 * Borrowed interleaved float PCM, at most 4096 frames per synchronous visit.
 * Nonzero visitor result cancels. No FFmpeg types or file paths cross the ABI. */
#define BM_PCM_FRAMES 4096u
typedef struct { uint32_t schema, request_size, result_size, max_frames; } BmPcmInfo;
typedef struct {
    BmRequest input;
    int32_t (*visit)(void *opaque, const float *samples, uint32_t frames,
                     uint32_t channels, uint32_t sample_rate);
    void *opaque;
} BmPcmRequest;
typedef struct {
    uint32_t status, complete, sample_rate, channels;
    uint64_t frames;
    BmText codec;
} BmPcmResult;
BM_EXPORT uint32_t bm_pcm_info_v1(uint32_t size, BmPcmInfo *info);
BM_EXPORT uint32_t bm_decode_audio_v1(const BmPcmRequest *request, BmPcmResult *result);

/* M5: independent optional schema, never an extension of an M1/M3 struct.
 * Rust owns a private, empty regular staging file in an exclusive directory.
 * Only this path may be written/reopened; the public destination is NOT passed.
 * No AV types, paths or codec bytes are returned. No publication occurs here. */
#define BM_UNSUPPORTED_LAYOUT 11u
typedef struct {
    uint32_t schema, request_size, result_size, scan_size;
} BmRemuxInfo;
typedef struct {
    BmRequest input;
    uint32_t media_type;
    const char *staging_path; /* borrowed NUL-terminated absolute local path; UTF-8 on Windows */
} BmRemuxRequest;
typedef struct {
    uint32_t status, stage, finalized, configuration_preserved;
    /* stages: 0 discovery, 1 contract, 2 header, 3 packets, 4 trailer,
     * 5 close, 6 configuration check, 7 complete (still unpublished). */
    BmScanResult input_scan;
} BmRemuxResult;
BM_EXPORT uint32_t bm_remux_info_v1(uint32_t size, BmRemuxInfo *info);
/* Optional durl profile uses the same negotiated probe/remux layouts. */
BM_EXPORT uint32_t bm_probe_durl_v1(const BmRequest *request, BmResult **result);
BM_EXPORT uint32_t bm_copy_durl_v1(const BmRemuxRequest *request, BmRemuxResult **result);
BM_EXPORT uint32_t bm_copy_remux_mp4_v1(const BmRemuxRequest *request, BmRemuxResult **result);
/* Additive profile capability: same negotiated layout/ownership, distinct
 * exports so an accepted MP4-only companion cannot select a different muxer. */
BM_EXPORT uint32_t bm_flac_info_v1(uint32_t size, BmRemuxInfo *info);
BM_EXPORT uint32_t bm_copy_flac_v1(const BmRemuxRequest *request, BmRemuxResult **result);
BM_EXPORT void bm_remux_release_v1(BmRemuxResult *result);
/* P1: optional, independently negotiated live H.264/AAC MPEG-TS copy muxer.
 * Descriptors/callback contexts remain borrowed until the synchronous call ends.
 * visit receives bounded TS bytes in decode order; key marks the first bytes
 * of a video random-access unit including fresh PAT/PMT. Nonzero cancels.
 * No paths, network, process, encoder or application state in this interface. */
typedef struct { uint32_t schema, request_size, result_size; } BmLiveInfo;
typedef struct {
    BmRequest video, audio;
    int64_t start_us;
    int32_t (*visit)(void *opaque, const uint8_t *bytes, uint32_t size,
                     int64_t time_us, uint32_t key);
    void *opaque;
} BmLiveRequest;
typedef struct { uint32_t status, complete; uint64_t packets, bytes; } BmLiveResult;
BM_EXPORT uint32_t bm_live_info_v1(uint32_t size, BmLiveInfo *info);
BM_EXPORT uint32_t bm_live_ts_v1(const BmLiveRequest *request, BmLiveResult *result);
typedef struct {
    uint32_t status, complete;
    uint64_t packets[2];
    int64_t first_dts[2], last_dts[2], min_pts[2], max_pts[2]; /* microseconds */
} BmLiveCheck;
BM_EXPORT uint32_t bm_live_check_v1(const BmRequest *request, uint32_t size, BmLiveCheck *result);
/* Independently negotiated L1 ABI. Audio callbacks are synchronous, with
 * bounded interleaved f32 stereo at 48 kHz. Source positions use sample units. */
typedef int32_t (*BmAudioRead)(void *, uint32_t track, int64_t start, uint32_t frames, float *out);
typedef int32_t (*BmAudioRender)(void *, BmAudioRead, void *decoder,
                               int64_t source_us, int64_t frame, uint32_t frames, float *out);
typedef struct {
    BmLiveRequest live;
    BmRequest audio[2];
    uint32_t tracks;
    BmAudioRender render;
    void *opaque;
} BmL1Request;
BM_EXPORT uint32_t bm_l1_info_v1(uint32_t size, BmLiveInfo *info);
BM_EXPORT uint32_t bm_live_l1_v1(const BmL1Request *request, BmLiveResult *result);
/* L2, the composited cast: L1 audio plus a re-encoded video stream, negotiated
 * independently of L1. EXTERNAL takes caller-encoded H.264 access units (a
 * platform hardware pipeline); H264/MPEG2 transcode l1.live.video here:
 * decode, blend the caller's overlay, encode on a constant frame grid whose
 * times are source microseconds. Overlay images are premultiplied RGBA at the
 * output size; read() leaves *generation unchanged when nothing changed. */
#define BM_L2_EXTERNAL 1u
#define BM_L2_H264 2u
#define BM_L2_MPEG2 4u
#define BM_L2_ENCODER_EXTERNAL 0u
#define BM_L2_ENCODER_MPEG2 1u
#define BM_L2_ENCODER_MF_HARDWARE 2u
#define BM_L2_ENCODER_MF_SOFTWARE 3u
#define BM_L2_ENCODER_VIDEOTOOLBOX 4u
/* Video source of one request. PLAY shows the program from start_us; HOLD
 * repeats its first frame at or after start_us; BLANK needs no video input
 * (black frames for a full-frame overlay). HOLD and BLANK accept zero audio
 * tracks: the renderer then supplies the audio (normally silence). */
#define BM_L2_SOURCE_PLAY 0u
#define BM_L2_SOURCE_HOLD 1u
#define BM_L2_SOURCE_BLANK 2u
/* Paths no device has confirmed yet. NV12: offer Media Foundation's hardware
 * encoder that layout first; many list no other. */
#define BM_L2_ALLOW_NV12 1u
/* Key pictures may be further apart than our own encoders place them. */
#define BM_L2_ALLOW_LONG_GOPS 2u
/* Where the parts of PLAY into H.264 run, best first. Everything else runs as
 * the fifth level. Rust chooses (rust/src/composite_ladder.rs): a request runs
 * at its level or fails and says on what. */
#define BM_L2_LEVEL_GPU_FULL 1u     /* hardware decoder, GPU, textures into a hardware encoder */
#define BM_L2_LEVEL_GPU_READBACK 2u /* the same with the composed picture read back for it */
#define BM_L2_LEVEL_GPU_UPLOAD 3u   /* software decoder, uploaded, textures into the encoder */
#define BM_L2_LEVEL_GPU_COMPOSE 4u  /* uploaded and read back */
#define BM_L2_LEVEL_CPU_HARDWARE 5u /* also 0: memory only, a hardware encoder before a software one */
#define BM_L2_LEVEL_CPU_SOFTWARE 6u /* no hardware encoder either */
#define BM_L2_GPU_METAL 1u
#define BM_L2_GPU_D3D11 2u
#define BM_L2_GPU_D3D11_WARP 3u     /* a software adapter, for tests */
/* What a backend that could not open was missing. */
#define BM_L2_LACKS_BACKEND 1u      /* none in this build */
#define BM_L2_LACKS_DEVICE 2u       /* no graphics device, or not one that decodes */
#define BM_L2_LACKS_HARDWARE 3u     /* only a software adapter */
#define BM_L2_LACKS_FORMAT 4u       /* NV12 cannot be read or drawn */
#define BM_L2_LACKS_SHADERS 5u      /* they do not build or load */
/* Stages of one output picture. observe() runs on the calling thread after a
 * stage, with its microseconds and the counters so far; NULL stops the clocks.
 * startup marks the first second of a request. */
#define BM_L2_STAGE_DECODE 0u  /* time inside demuxing and decoding */
#define BM_L2_STAGE_SCALE 1u   /* contain-fit and range conversion */
#define BM_L2_STAGE_CONVERT 3u /* overlay RGBA to the video's color space */
#define BM_L2_STAGE_UPLOAD 4u  /* converted overlay to the GPU */
#define BM_L2_STAGE_COMPOSE 5u /* overlay blend; on a GPU submitting all of the drawing */
#define BM_L2_STAGE_SUBMIT 6u  /* bringing a picture into the encoder's layout */
#define BM_L2_STAGE_ENCODE 7u  /* from handing a picture over to its packet */
#define BM_L2_STAGE_GPU_WAIT 8u /* waiting for the GPU before the encoder reads */
#define BM_L2_STAGE_PICTURE_UPLOAD 9u    /* a decoded picture to the GPU */
#define BM_L2_STAGE_PICTURE_READBACK 10u /* the composed one back to memory */
/* What a failed request failed on; 0 when nothing names a side. */
#define BM_L2_FAULT_SOURCE 1u     /* the video cannot be read or decoded */
#define BM_L2_FAULT_ENCODER 2u    /* the encoder refused or failed */
#define BM_L2_FAULT_TIMEOUT 3u    /* the encoder stopped taking pictures */
#define BM_L2_FAULT_PARAMETERS 4u /* another profile or a higher level than .sps */
#define BM_L2_FAULT_DEVICE 5u     /* the graphics device was lost */
#define BM_L2_FAULT_RESOURCES 6u  /* no memory or no free picture in a pool */
#define BM_L2_FAULT_DECODER 7u    /* no hardware decoder for this video, or the GPU cannot read its pictures */
#define BM_L2_FAULT_TEXTURE 8u    /* no encoder took one of the GPU's own pictures */
#define BM_L2_FAULT_UNAVAILABLE 9u /* no usable graphics device: .gpu_lacks */
#define BM_L2_FAULT_DEVICE_TIMEOUT 10u /* the graphics device did not finish a picture */
typedef struct { uint32_t schema, request_size, result_size, kinds; } BmL2Info;
typedef struct {
    const uint8_t *data; /* Annex B; SPS/PPS precede every key unit */
    uint32_t size, key;  /* size 0: end of stream */
    int64_t pts_us, dts_us;
} BmVideoUnit;
typedef int32_t (*BmVideoNext)(void *opaque, BmVideoUnit *unit);
/* A reader that changes the image may name what it wrote and what is visible,
 * even-aligned and inside the image. Zero rectangles mean the whole image;
 * visible ones never overlap, since each is blended once. */
#define BM_L2_RECTS 8
typedef struct { uint32_t x, y, width, height; } BmRect;
/* One picture between decoder, compositor and encoder. 0 is "not known" in
 * every field with BM_* values. The storage fixes who owns the memory and when
 * it may be read or written again; Rust documents both (experimental_libav/
 * live_audio/frame.rs). Pictures are opaque: only overlays carry alpha, premultiplied. */
#define BM_FRAME_CPU 1u /* planes in process memory, held by buffer references */
#define BM_FRAME_CV_PIXEL_BUFFER 2u /* Apple, held by buffer references */
#define BM_FRAME_D3D11_TEXTURE 3u   /* Windows, a texture and its array slice, likewise */
#define BM_PIXEL_YUV420P 1u
#define BM_PIXEL_NV12 2u
#define BM_MATRIX_BT601 1u
#define BM_MATRIX_BT709 2u
#define BM_MATRIX_BT2020 3u
#define BM_RANGE_LIMITED 1u
#define BM_RANGE_FULL 2u
typedef struct {
    uint64_t generation;         /* the request's; names the segment it belongs to */
    int64_t pts_us, duration_us; /* source time; duration 0: not known */
    uint32_t storage;            /* 0: announced by the file, no picture yet */
    uint32_t format, matrix, range;
    uint32_t width, height;      /* of the resource */
    BmRect visible;              /* the part of it to show */
    uint32_t rotation;           /* degrees clockwise still missing to be upright */
} BmFrame;
/* Explicit copies between a decoded picture and its encoded packet. Pictures
 * count whole, or the chroma alone where only that is rearranged for the
 * encoder; overlays count what was moved. .counted has the bit of every
 * kind the path accounts for: the others are unknown or cannot happen there.
 * Nothing here says what a system codec or driver copies inside. */
#define BM_COPY_PICTURE 0u        /* picture, memory to memory */
#define BM_COPY_UPLOAD 1u         /* picture, memory to GPU */
#define BM_COPY_READBACK 2u       /* picture, GPU to memory */
#define BM_COPY_GPU 3u            /* picture, GPU to GPU */
#define BM_COPY_ENCODER 4u        /* picture, by libav into a system encoder's input: at
                                   * least one each, a busy transform makes it repeat */
#define BM_COPY_OVERLAY 5u        /* overlay, memory to memory */
#define BM_COPY_OVERLAY_UPLOAD 6u /* overlay, memory to GPU */
#define BM_COPY_ENCODED 7u        /* encoded packet */
#define BM_COPY_KINDS 8
typedef struct { uint64_t count, bytes; } BmTransfer;
/* One panel with a CSS backdrop filter. Before the overlay is blended, the
 * picture inside the rounded box becomes
 *   mix(picture, saturate(blur(picture)), coverage(box, corner) * opacity)
 * in gamma-encoded values. Panels never overlap. Every compositor agrees on:
 *  - the blur reads the whole samples that the box touches, no others, and
 *    mirrors them at their edges; chroma positions are halved outwards; an
 *    edge less than 1/256 beyond a sample does not touch it
 *  - the Gaussian reaches three standard deviations
 *  - a chroma sample is covered by the mean of its four luma positions
 *  - the saturation acts on the chroma alone
 * and comes within one level of the exact result. */
#define BM_L2_PANELS 4
typedef struct {
    BmRect area;        /* even-aligned, inside the image, holds the whole box */
    float box[4];       /* x, y, width, height in output pixels, may be fractional */
    float corner;       /* corner radius, output pixels */
    float sigma;        /* Gaussian standard deviation, output pixels; CSS blur(r) is sigma r */
    float saturation;   /* 1: unchanged */
    float opacity;      /* of the whole panel while it fades, 0..1 */
} BmPanel;
typedef struct {
    uint32_t damaged, visible;
    BmRect damage[BM_L2_RECTS], content[BM_L2_RECTS];
    /* Of the returned generation, until the next one. */
    uint32_t panels;    /* 0: no backdrop filter */
    BmPanel panel[BM_L2_PANELS];
} BmOverlayRegions;
typedef int32_t (*BmOverlayRead)(void *opaque, uint64_t *generation, uint8_t *rgba,
                                 uint32_t width, uint32_t height, BmOverlayRegions *regions);
typedef struct {
    BmLiveResult live;
    uint32_t encoder, fault;      /* BM_L2_ENCODER_*, BM_L2_FAULT_* */
    uint64_t frames, video_packets, overlays;
    uint64_t repeated;            /* PLAY slots showing the previous picture again */
    uint64_t planned_drops, unexpected_drops; /* source pictures never shown */
    uint64_t converted_pixels, blended_pixels;
    uint32_t queue_max;           /* most pictures inside the encoder */
    uint32_t sps;                 /* 0xPPLL of the H.264 output */
    uint32_t source_fps_milli, counted; /* counted: 1 << BM_COPY_* */
    uint32_t level, gpu_api;            /* BM_L2_LEVEL_* that runs, 0: none yet; BM_L2_GPU_* */
    uint32_t gpu_vendor, gpu_device;    /* PCI ids of the adapter asked, 0: not known */
    uint32_t gpu_lacks;                 /* BM_L2_LACKS_* with BM_L2_FAULT_UNAVAILABLE */
    uint32_t gpu_adapters;              /* hardware adapters found, at most 2, 0: not known */
    char decoder[32];
    BmFrame input, output;        /* newest decoded picture, newest one sent to the encoder */
    BmTransfer copies[BM_COPY_KINDS];
} BmL2Result;
typedef void (*BmL2Observe)(void *opaque, uint32_t stage, uint32_t startup, uint32_t us,
                            const BmL2Result *so_far);
typedef struct {
    BmL1Request l1;
    uint32_t kind;                /* exactly one BM_L2_* */
    uint32_t width, height;       /* output; transcodes contain-fit the source */
    uint32_t fps_num, fps_den;    /* frame rate cap; source rate is halved to fit */
    uint32_t bit_rate;            /* video bps */
    uint32_t source;              /* BM_L2_SOURCE_* */
    uint32_t encoder;             /* BM_L2_ENCODER_* to try first, 0: default order */
    uint32_t sps;                 /* 0xPPLL of the stream this continues, 0: none */
    uint32_t stall_ms;            /* longest wait for the encoder to take a picture */
    uint32_t allow;               /* BM_L2_ALLOW_*: paths off by default */
    uint32_t level;               /* BM_L2_LEVEL_*, 0: BM_L2_LEVEL_CPU_HARDWARE */
    uint32_t adapter;             /* 0: the first hardware graphics adapter, 1: the second */
    int64_t end_us;               /* program end, bounds L1 audio */
    uint64_t generation;          /* stamped on every picture of this request */
    BmVideoNext next; void *video;                /* EXTERNAL */
    BmOverlayRead overlay; void *overlay_opaque;  /* transcode, optional */
    BmL2Observe observe; void *observe_opaque;    /* transcode, optional */
} BmL2Request;
/* The pictures of an H.264 file as they are, for a BmVideoNext: a song passes
 * through the composited stream without being decoded. Opening starts at the
 * key picture at or before start_us. A unit stays valid until the next call,
 * the descriptor and the cancellation context until close. */
typedef struct {
    uint32_t schema, size;       /* 1, sizeof(BmCopyInfo) */
    uint32_t width, height;
    int32_t profile, level;      /* profile_idc and level_idc */
    uint32_t full_range, rotation; /* rotation: degrees clockwise still missing */
    uint32_t chroma_420_8bit;
    uint32_t bit_rate;           /* average, 0: not known */
    int64_t start_us;            /* shown time of the first unit */
    int64_t reorder_us;          /* how much earlier it is decoded */
} BmCopyInfo;
BM_EXPORT uint32_t bm_copy_open_v1(const BmRequest *video, int64_t start_us, BmCopyInfo *info, void **copy);
BM_EXPORT uint32_t bm_copy_next_v1(void *copy, BmVideoUnit *unit);
/* Shown time of the first key picture at or after from_us; INT64_MAX: none. The next picture stays the same. */
BM_EXPORT uint32_t bm_copy_key_v1(void *copy, int64_t from_us, int64_t *shown_us);
BM_EXPORT void bm_copy_close_v1(void *copy);
BM_EXPORT uint32_t bm_l2_info_v1(uint32_t size, BmL2Info *info);
BM_EXPORT uint32_t bm_live_l2_v1(const BmL2Request *request, BmL2Result *result);
/* The composed pictures of a transcode alone (.l1 needs only the video and its
 * start), for a BmVideoNext that puts them between copied ones. The request,
 * the result and what they point to are used until close. end_us replaces the
 * request's end as long as the end was not reached. */
BM_EXPORT uint32_t bm_l2_video_open_v1(const BmL2Request *request, BmL2Result *result, void **video);
BM_EXPORT uint32_t bm_l2_video_next_v1(void *video, int64_t end_us, BmVideoUnit *unit);
BM_EXPORT void bm_l2_video_close_v1(void *video);
/* Native Signalsmith voice, never Web Audio/WASM. All calls on owning thread. */
BM_EXPORT void *bm_stretch_new_v1(void);
BM_EXPORT void bm_stretch_free_v1(void *);
BM_EXPORT uint32_t bm_stretch_latency_v1(void *);
BM_EXPORT int32_t bm_stretch_prime_v1(void *, const float *input, uint32_t frames, float semitones);
BM_EXPORT int32_t bm_stretch_process_v1(void *, const float *input, uint32_t input_frames,
                                     float *output, uint32_t output_frames, float semitones);
#if defined(_WIN32)
/* Additive Windows adapter. Duplicate a borrowed read-only disk HANDLE into
 * the companion/FFmpeg shared /MD CRT; close only that owned descriptor. */
BM_EXPORT int32_t bm_fd_from_handle_v1(void *handle);
BM_EXPORT void bm_fd_close_v1(int32_t fd);
#endif
/* T3: independently negotiated cast generator. All calls are synchronous.
 * output_kind: 0 callback TS, 1 private faststart MP4 staging file.
 * TS callbacks start at packet boundaries; key marks the first chunk of an
 * IDR group (PAT/PMT precede the video PES). Never retain borrowed bytes. */
typedef struct { uint32_t schema, request_size, result_size, start_size; } BmCastInfo;
typedef struct {
    int64_t source_start_us, timestamp_origin_us;
    int32_t profile, level;
    uint32_t width, height, has_b_frames, audio_transcoded;
} BmCastStart;
typedef struct {
    BmRequest video, audio;
    int64_t start_us;
    int32_t (*visit)(void *, const uint8_t *, uint32_t, int64_t, uint32_t);
    void *opaque;
    uint32_t output_kind;
    const char *staging_path;
    uint64_t max_bytes;
    uint32_t ts_cbr; /* 0 file VBR, 1 live CBR; independent of Rust pacing */
    int32_t (*on_start)(void *, const BmCastStart *); /* exactly once before bytes */
} BmCastRequest;
typedef struct {
    uint32_t status, complete;
    uint64_t packets, bytes;
    int32_t profile, level; /* H.264 profile_idc/level_idc, -1 if unavailable */
    uint32_t width, height, has_b_frames, audio_transcoded;
    int64_t source_start_us, duration_us, gop_us;
} BmCastResult;
BM_EXPORT uint32_t bm_cast_info_v1(uint32_t size, BmCastInfo *info);
BM_EXPORT uint32_t bm_cast_preflight_v1(const BmRequest *, BmCastResult *);
BM_EXPORT uint32_t bm_cast_mux_v1(const BmCastRequest *, BmCastResult *);

/* Independent ear-monitor schema 1. Descriptor-only audio input; private empty
 * staging file only, never a public destination. Synchronous cancellation.
 * AAC-LC 48 kHz stereo at 192 kbps, MP4 edit list retains encoder priming. */
typedef struct { uint32_t schema, request_size, result_size; } BmEarInfo;
typedef struct {
    BmRequest input;
    const char *staging_path; /* absolute local path, UTF-8 on Windows */
    uint64_t max_bytes;
} BmEarRequest;
typedef struct {
    uint32_t status, complete, sample_rate, channels;
    uint64_t packets, bytes, frames; /* audible 48 kHz frames, excluding padding */
} BmEarResult;
/* Borrowed descriptor/cancellation context must outlive this opaque stream. */
BM_EXPORT void *bm_local_pcm_open_v1(const BmRequest *request);
BM_EXPORT int64_t bm_local_pcm_end_v1(void *handle);
BM_EXPORT int32_t bm_local_pcm_read_v1(void *handle, int64_t start, uint32_t count, float key, float *out);
BM_EXPORT void bm_local_pcm_close_v1(void *handle);
BM_EXPORT uint32_t bm_ear_info_v1(uint32_t size, BmEarInfo *info);
BM_EXPORT uint32_t bm_ear_audio_v1(const BmEarRequest *, BmEarResult *);

/* Local files only. No paths, AV objects or ownership transfer. The host
 * bounds positional I/O to one read-only input slice and fresh scratch files.
 * Callbacks return byte counts (negative on error) and never unwind. */
/* Per-output status only. Discard the copy and retry this AAC stream once
 * with action 3. Never publish the failed attempt. No layout change. */
#define BM_VIDEO_RETRY_AAC 12u
typedef int32_t (*BmVideoRead)(void *, int64_t, uint8_t *, uint32_t);
typedef struct {
    void *opaque;
    BmVideoRead read_at;
    int32_t (*cancelled)(void *);
    void (*packet)(void *);
    int64_t length;
    uint32_t measure; /* bit per selected stream, zero for ordinary discovery */
} BmVideoInput;
typedef struct {
    uint32_t is_default, attached_picture;
    int32_t rotation_deg;
    BmText title, language, pixel_format;
} BmVideoTags;
typedef struct {
    int64_t source_start_us; /* first presentation, excluding decoder preroll */
    uint32_t skip_samples, silence_samples;
    uint32_t status; /* optional audio failure, never trusted as a start */
} BmVideoStart;
typedef struct {
    BmResult metadata;
    BmVideoTags tags[BM_STREAMS];
    BmVideoStart starts[BM_STREAMS];
} BmVideoMetadata;
typedef struct {
    void *opaque;
    BmVideoRead read_at; /* only this output, for faststart and verification */
    int32_t (*write_at)(void *, int64_t, const uint8_t *, uint32_t);
    /* Faststart may seek beyond EOF. Check quota before moving, then
     * recheck and zero-fill the gap on actual write. Zero means allowed. */
    int32_t (*check_extent)(void *, int64_t);
    uint32_t index, action; /* 1 video copy, 2 audio copy, 3 encode AAC */
    BmText codec; /* check the selected input still matches discovery */
    BmVideoStart start;
    int64_t lead_us; /* hold the first picture or prepend silence */
} BmVideoOutput;
typedef struct {
    uint64_t packets, payload_bytes;
    int64_t start_us;
    int64_t first_frame_duration_us; /* measured in output, zero for audio */
    int64_t max_frame_duration_us;
    uint32_t status; /* failed audio outputs must be discarded */
} BmVideoSummary;
typedef struct {
    uint8_t *rgb; /* tightly packed RGB24, caller owns 320 * 320 * 3 bytes */
    uint32_t capacity, width, height; /* zero dimensions mean no frame */
    int64_t pts_us, end_us;
} BmVideoFrame;
typedef struct {
    uint32_t schema, input_size, metadata_size, output_size, summary_size, frame_size;
} BmVideoInfo;
BM_EXPORT uint32_t bm_video_info_v1(uint32_t size, BmVideoInfo *info);
BM_EXPORT uint32_t bm_video_probe_v1(const BmVideoInput *, BmVideoMetadata *);
BM_EXPORT uint32_t bm_video_split_v1(const BmVideoInput *, const BmVideoOutput *,
                                     uint32_t count, BmVideoSummary *);
BM_EXPORT uint32_t bm_video_frame_v1(const BmVideoInput *, uint32_t video, BmVideoFrame *);

#ifdef __cplusplus
}
#endif
#endif
