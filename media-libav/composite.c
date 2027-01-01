// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* L2: the composited cast. L1 audio with a video stream that was decoded,
 * overlaid and re-encoded. The video either arrives from the caller as encoded
 * H.264 access units (a platform hardware pipeline, e.g. Android MediaCodec)
 * or is transcoded here: source decode -> contain-fit to the output size ->
 * overlay blend -> encoder. The output runs on a constant frame grid in source
 * time, so the L1 audio, pacing and T4 timestamps stay unchanged. HOLD repeats
 * one source frame and BLANK one black frame (pause and full-frame cards of a
 * continuous cast). Rust owns the overlay image and all policy. */
#include "composite_blur.h"
#include "composite_gpu.h"
#include <libavutil/avstring.h>
#include <libavutil/csp.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/time.h>

/* The platform's backend. Its file is included here (composite_d3d11.c) or
 * linked and declared here (composite_metal.m), and names its L2GpuOpen. */
#ifdef __APPLE__
L2GpuOpen l2_metal_open;
#endif
#ifdef _WIN32
#include "composite_d3d11.c"
#endif
#if !defined(L2_GPU_OPEN) && defined(__APPLE__)
#define L2_GPU_OPEN l2_metal_open
#elif !defined(L2_GPU_OPEN) && defined(_WIN32)
#define L2_GPU_OPEN l2_d3d11_open
#elif !defined(L2_GPU_OPEN)
static int l2_gpu_absent(L2Gpu *gpu) { gpu->lacks = BM_L2_LACKS_BACKEND; return AVERROR(ENOSYS); }
#define L2_GPU_OPEN l2_gpu_absent
#endif

#define L2_MAX_WIDTH 1920
#define L2_MAX_HEIGHT 1088
#define L2_MAX_SOURCE_WIDTH 4096
#define L2_MAX_SOURCE_HEIGHT 2304
#define L2_MAX_UNIT (8 * 1024 * 1024)
#define L2_STARTUP_FRAMES 30
#define L2_INFLIGHT 64 /* power of two; only bounds the timing ring */

/* A picture and its description. The frame's buffer references are its
 * ownership: the memory may be written once this is the only one left, and it
 * is complete as soon as the call that produced it returned. */
typedef struct { AVFrame *frame; BmFrame info; } L2Picture;

typedef struct {
    const BmL2Request *request;
    BmL2Result *result;
    /* transcode */
    LiveInput source;
    AVCodecContext *decoder, *encoder;
    L2Picture current, next;
    AVFrame *out;
    AVFrame *scaled;     /* output-size picture for fitted or full-range sources */
    AVBufferPool *chroma; /* interleaved planes for an NV12 encoder or texture */
    int has_current, has_next, decoder_eof, flushed, pending;
    int opened;          /* the source is usable: later errors are not its */
    int width, height;   /* output size */
    int fit[4];          /* x, y, width, height of the picture in the output */
    int fitted[3];       /* source width, height and full range the fit is for */
    AVFrame *memory;     /* a picture on its way to or from the GPU */
    AVBufferPool *copies; /* composed pictures read back for the encoder */
    uint32_t level;      /* BM_L2_LEVEL_* of this request */
    int32_t *columns;    /* luma then chroma: source x << 8 | weight per output column */
    uint8_t range[2][256]; /* luma and chroma levels into limited range */
    AVRational rate;     /* output frames per second */
    int64_t origin_us;   /* source time of output frame 0 */
    int64_t slot;        /* next output frame index */
    int64_t end_us;      /* source time where the output ends */
    int64_t frame_us;    /* nominal source frame duration */
    uint32_t rotation;   /* of the source track; not applied by this compositor */
    int capped;          /* the output rate is below the source rate */
    int shown;           /* s->current was output at least once */
    int64_t sent[L2_INFLIGHT]; /* when each slot was handed to the encoder */
    int64_t refused_since; /* the encoder has neither taken s->out nor given a packet since */
    int h264;
    L2Gpu *gpu;          /* NULL: pictures are composed in system memory */
    AVFrame *held[L2_GPU_OUTPUTS]; /* textures inside the encoder, by slot */
    AVBufferRef *inputs; /* textures for pictures decoded in memory */
    L2Picture uploaded;  /* s->current in one of them, or nothing */
    uint8_t *config;     /* last in-band SPS/PPS, prepended to keys lacking it */
    int config_size;
    /* overlay, converted once per generation */
    uint64_t generation;
    uint8_t *rgba, *y, *a, *u, *v, *ac;
    BmRect box[BM_L2_RECTS]; /* visible, even-aligned, never overlapping */
    uint32_t boxes;
    BmPanel panel[BM_L2_PANELS];
    uint32_t panels;
    L2Blur blur;
    AVFrame *still;      /* the composed picture of a pause or card */
    uint64_t still_generation;
} L2Video;

static int l2_decodes_in_hardware(const L2Video *s) {
    return s->level == BM_L2_LEVEL_GPU_FULL || s->level == BM_L2_LEVEL_GPU_READBACK;
}
static int l2_encodes_textures(const L2Video *s) {
    return s->level == BM_L2_LEVEL_GPU_FULL || s->level == BM_L2_LEVEL_GPU_UPLOAD;
}
static void l2_release(LiveInput *in) {
    L2Video *s = in->state;
    if (!s) return;
    /* Whoever still reads textures goes before their device. */
    avcodec_free_context(&s->encoder);
    for (int n = 0; n < L2_GPU_OUTPUTS; ++n) av_frame_free(&s->held[n]);
    av_frame_free(&s->current.frame); av_frame_free(&s->next.frame); av_frame_free(&s->out); av_frame_free(&s->scaled); av_frame_free(&s->still);
    av_frame_free(&s->uploaded.frame); av_frame_free(&s->memory);
    avcodec_free_context(&s->decoder);
    av_buffer_unref(&s->inputs);
    if (s->gpu) {
        s->gpu->release(s->gpu);
        av_buffer_unref(&s->gpu->outputs); av_buffer_unref(&s->gpu->device);
        av_freep(&s->gpu);
    }
    av_freep(&s->columns); av_freep(&s->blur.memory);
    av_buffer_pool_uninit(&s->chroma); av_buffer_pool_uninit(&s->copies);
    live_close(&s->source);
    av_freep(&s->config);
    av_freep(&s->rgba); av_freep(&s->y); av_freep(&s->a); av_freep(&s->u); av_freep(&s->v); av_freep(&s->ac);
    av_free(s); in->state = NULL;
}

/* 0 when nobody observes: the clock is then never read. */
static int64_t l2_clock(const L2Video *s) {
    return s->request->observe ? av_gettime_relative() : 0;
}
static void l2_observe(L2Video *s, uint32_t stage, int64_t since) {
    if (!since) return;
    const int64_t us = av_clip64(av_gettime_relative() - since, 0, UINT32_MAX);
    s->request->observe(s->request->observe_opaque, stage, s->slot <= L2_STARTUP_FRAMES, (uint32_t)us, s->result);
}
/* The first cause wins; a cancelled call is not a failure. */
static int l2_fault(L2Video *s, uint32_t fault, int ret) {
    if (ret < 0 && ret != AVERROR_EXIT && s->result && !s->result->fault) s->result->fault = fault;
    return ret;
}

static void l2_copied(L2Video *s, uint32_t kind, uint64_t bytes) {
    if (!s->result) return;
    ++s->result->copies[kind].count; s->result->copies[kind].bytes += bytes;
}
/* Writing a picture somebody else still reads means copying all of it first. */
static int l2_writable(L2Video *s, AVFrame *f) {
    if (!av_frame_is_writable(f)) l2_copied(s, BM_COPY_PICTURE, (uint64_t)av_image_get_buffer_size(f->format, f->width, f->height, 1));
    return av_frame_make_writable(f);
}
static uint32_t l2_matrix(enum AVColorSpace space) {
    switch (space) {
    case AVCOL_SPC_BT470BG: case AVCOL_SPC_SMPTE170M: return BM_MATRIX_BT601;
    case AVCOL_SPC_BT709: return BM_MATRIX_BT709;
    case AVCOL_SPC_BT2020_NCL: case AVCOL_SPC_BT2020_CL: return BM_MATRIX_BT2020;
    default: return 0;
    }
}
static BmFrame l2_describe(const L2Video *s, int width, int height, int format, enum AVColorRange range, enum AVColorSpace space) {
    return (BmFrame){
        .generation = s->request->generation, .rotation = s->rotation,
        .format = format == AV_PIX_FMT_YUV420P || format == AV_PIX_FMT_YUVJ420P ? BM_PIXEL_YUV420P
                : format == AV_PIX_FMT_NV12 ? BM_PIXEL_NV12 : 0,
        .matrix = l2_matrix(space),
        /* An untagged picture stays unknown here and is treated as limited. */
        .range = format == AV_PIX_FMT_YUVJ420P || range == AVCOL_RANGE_JPEG ? BM_RANGE_FULL
               : range == AVCOL_RANGE_MPEG ? BM_RANGE_LIMITED : 0,
        .width = (uint32_t)width, .height = (uint32_t)height,
        .visible = {0, 0, (uint32_t)width, (uint32_t)height},
    };
}
/* A decoded texture: larger than its picture, which starts at the cropping. */
static BmFrame l2_describe_texture(const L2Video *s, const AVFrame *f) {
    const AVHWFramesContext *pool = (const AVHWFramesContext *)f->hw_frames_ctx->data;
    BmFrame info = l2_describe(s, pool->width, pool->height, pool->sw_format, f->color_range, f->colorspace);
    info.storage = s->gpu->storage;
    info.visible = (BmRect){(uint32_t)f->crop_left, (uint32_t)f->crop_top,
                            (uint32_t)(f->width - (int)f->crop_left), (uint32_t)(f->height - (int)f->crop_top)};
    return info;
}
/* Names the part of the GPU path that failed, as composite_gpu.h defines. A
 * stopped output is no failure, whatever else happened meanwhile. */
static int l2_gpu_fault(L2Video *s, int ret) {
    if (interrupted(&s->source.call)) return AVERROR_EXIT;
    return l2_fault(s, ret == AVERROR(ENOMEM) ? BM_L2_FAULT_RESOURCES : ret == AVERROR(ETIMEDOUT) ? BM_L2_FAULT_DEVICE_TIMEOUT :
                       ret == AVERROR_DECODER_NOT_FOUND ? BM_L2_FAULT_DECODER : BM_L2_FAULT_DEVICE, ret);
}
/* An encoder that has given nothing yet may only have refused the textures. */
static int l2_encoder_fault(L2Video *s, int ret) {
    const int untried = s->result && !s->result->video_packets;
    return l2_fault(s, s->gpu && l2_encodes_textures(s) && untried ? BM_L2_FAULT_TEXTURE : BM_L2_FAULT_ENCODER, ret);
}

static int l2_has_nal(const uint8_t *p, int size, int type) {
    for (int i = 0; i + 3 < size; ++i)
        if (!p[i] && !p[i + 1] && p[i + 2] == 1 && (p[i + 3] & 0x1f) == type) return 1;
    return 0;
}
/* 0xPPLL of the first SPS, 0 without one. */
static uint32_t l2_sps(const uint8_t *p, int size) {
    for (int i = 0; i + 6 < size; ++i)
        if (!p[i] && !p[i + 1] && p[i + 2] == 1 && (p[i + 3] & 0x1f) == 7) return (uint32_t)p[i + 4] << 8 | p[i + 6];
    return 0;
}
/* A receiver keeps the decoder it set up for the first key picture: the same
 * profile at no higher level. */
static int l2_same_stream(L2Video *s, uint32_t sps) {
    if (s->result && !s->result->sps) s->result->sps = sps;
    const uint32_t published = s->request->sps;
    if (!published || (sps >> 8 == published >> 8 && (sps & 255) <= (published & 255))) return 0;
    return l2_fault(s, BM_L2_FAULT_PARAMETERS, AVERROR_INVALIDDATA);
}
/* Every IDR must be decodable by a receiver joining at it. Encoders that emit
 * SPS/PPS only once get the last seen parameter sets prepended. */
static int l2_parameter_sets(L2Video *s, AVPacket *p) {
    if (!s->h264 || !(p->flags & AV_PKT_FLAG_KEY)) return 0;
    if (l2_has_nal(p->data, p->size, 7)) {
        int end = 0;
        for (int i = 0; i + 3 < p->size; ++i)
            if (!p->data[i] && !p->data[i + 1] && p->data[i + 2] == 1) {
                int type = p->data[i + 3] & 0x1f;
                if (type != 7 && type != 8 && type != 9) { end = i && !p->data[i - 1] ? i - 1 : i; break; }
            }
        if (end > 0) {
            uint8_t *copy = av_memdup(p->data, end);
            if (!copy) return AVERROR(ENOMEM);
            av_free(s->config); s->config = copy; s->config_size = end;
        }
        return l2_same_stream(s, l2_sps(p->data, p->size));
    }
    const uint8_t *config = s->config;
    int size = s->config_size;
    if (!config && s->encoder && s->encoder->extradata_size > 4 &&
        (AV_RB32(s->encoder->extradata) == 1 || AV_RB24(s->encoder->extradata) == 1)) {
        config = s->encoder->extradata; size = s->encoder->extradata_size;
    }
    if (!config) return AVERROR_INVALIDDATA;
    int same = l2_same_stream(s, l2_sps(config, size));
    if (same < 0) return same;
    AVPacket *joined = av_packet_alloc();
    if (!joined) return AVERROR(ENOMEM);
    int ret = av_new_packet(joined, size + p->size);
    if (ret >= 0) ret = av_packet_copy_props(joined, p);
    if (ret < 0) { av_packet_free(&joined); return ret; }
    memcpy(joined->data, config, size);
    memcpy(joined->data + size, p->data, p->size);
    l2_copied(s, BM_COPY_ENCODED, (uint64_t)size + p->size);
    av_packet_unref(p); av_packet_move_ref(p, joined); av_packet_free(&joined);
    return 0;
}

/* The matrix the stream is tagged with: a receiver converts the overlay back
 * with it. Tags that are no luma matrix fall back to the size, like untagged
 * sources do in l2_encoder. */
static void l2_luma(const L2Video *s, int height, double *kr, double *kb) {
    const enum AVColorSpace space = s->encoder->colorspace;
    const AVLumaCoefficients *luma = space == AVCOL_SPC_RGB || space == AVCOL_SPC_YCGCO ? NULL : av_csp_luma_coeffs_from_avcsp(space);
    *kr = luma ? av_q2d(luma->cr) : height >= 600 ? 0.2126 : 0.299;
    *kb = luma ? av_q2d(luma->cb) : height >= 600 ? 0.0722 : 0.114;
}
/* Premultiplied RGBA -> premultiplied Y'CbCr contributions and alpha. With
 * a = alpha/255: Y = Y_src * (1 - a) + y_p, likewise for chroma. */
static void l2_convert_overlay(L2Video *s, int width, int height, const BmRect *rect) {
    double kr, kb;
    l2_luma(s, height, &kr, &kb);
    const double kg = 1 - kr - kb;
    const int x0 = rect->x, y0 = rect->y, x1 = x0 + rect->width, y1 = y0 + rect->height;
    for (int j = y0; j < y1; ++j)
        for (int i = x0; i < x1; ++i) {
            const uint8_t *p = s->rgba + ((size_t)j * width + i) * 4;
            int alpha = FFMIN(p[3], 255), r = FFMIN(p[0], alpha), g = FFMIN(p[1], alpha), b = FFMIN(p[2], alpha);
            double luma = kr * r + kg * g + kb * b;
            s->y[(size_t)j * width + i] = (uint8_t)lrint(16.0 * alpha / 255 + 219.0 / 255 * luma);
            s->a[(size_t)j * width + i] = (uint8_t)alpha;
        }
    const int cw = width / 2;
    for (int j = y0 / 2; j < y1 / 2; ++j)
        for (int i = x0 / 2; i < x1 / 2; ++i) {
            double r = 0, g = 0, b = 0, alpha = 0;
            for (int n = 0; n < 4; ++n) {
                const uint8_t *p = s->rgba + ((size_t)(j * 2 + n / 2) * width + i * 2 + n % 2) * 4;
                int a = FFMIN(p[3], 255);
                alpha += a; r += FFMIN(p[0], a); g += FFMIN(p[1], a); b += FFMIN(p[2], a);
            }
            alpha /= 4; r /= 4; g /= 4; b /= 4;
            double luma = kr * r + kg * g + kb * b;
            double cb = 128.0 * alpha / 255 + 112.0 / 255 * (b - luma) / (1 - kb);
            double cr = 128.0 * alpha / 255 + 112.0 / 255 * (r - luma) / (1 - kr);
            s->u[(size_t)j * cw + i] = (uint8_t)av_clip(lrint(cb), 0, 255);
            s->v[(size_t)j * cw + i] = (uint8_t)av_clip(lrint(cr), 0, 255);
            s->ac[(size_t)j * cw + i] = (uint8_t)lrint(alpha);
        }
    if (s->result) s->result->converted_pixels += (uint64_t)rect->width * rect->height;
}
/* The bounding box of everything visible, for a reader that names no regions. */
static uint32_t l2_scan_overlay(const L2Video *s, int width, int height, BmRect *box) {
    int x0 = width, y0 = height, x1 = 0, y1 = 0;
    for (int j = 0; j < height; ++j)
        for (int i = 0; i < width; ++i)
            if (s->a[(size_t)j * width + i]) { x0 = FFMIN(x0, i); y0 = FFMIN(y0, j); x1 = FFMAX(x1, i + 1); y1 = FFMAX(y1, j + 1); }
    if (x1 <= x0) return 0;
    x0 &= ~1; y0 &= ~1;
    *box = (BmRect){x0, y0, FFMIN(width, (x1 + 1) & ~1) - x0, FFMIN(height, (y1 + 1) & ~1) - y0};
    return 1;
}
static int l2_valid_rects(const BmRect *rects, uint32_t count, uint32_t width, uint32_t height, int disjoint) {
    if (count > BM_L2_RECTS) return 0;
    for (uint32_t n = 0; n < count; ++n) {
        const BmRect *r = &rects[n];
        if (!r->width || !r->height || ((r->x | r->y | r->width | r->height) & 1) || r->x >= width || r->y >= height ||
            r->width > width - r->x || r->height > height - r->y) return 0;
        for (uint32_t m = 0; disjoint && m < n; ++m) {
            const BmRect *o = &rects[m];
            if (r->x < o->x + o->width && o->x < r->x + r->width && r->y < o->y + o->height && o->y < r->y + r->height) return 0;
        }
    }
    return 1;
}
/* Rust writes this one without a size check at run time. */
_Static_assert(sizeof(BmPanel) == 48 && sizeof(BmOverlayRegions) == 460, "mirrored in experimental_libav");
/* Comparisons that hold are false for anything that is not a number. */
static int l2_within(float value, double least, double most) { return value >= least && value <= most; }
static int l2_valid_panels(const BmPanel *panels, uint32_t count, uint32_t width, uint32_t height) {
    BmRect areas[BM_L2_PANELS];
    if (count > BM_L2_PANELS) return 0;
    for (uint32_t n = 0; n < count; ++n) {
        const BmPanel *p = &panels[n];
        const double x = p->area.x, y = p->area.y, right = x + p->area.width, bottom = y + p->area.height;
        /* A fractional edge may round past the area it touches. */
        const double rounding = 1. / 256;
        if (!l2_within(p->box[0], x, right) || !l2_within(p->box[1], y, bottom) || !(p->box[2] > 0) || !(p->box[3] > 0) ||
            !((double)p->box[0] + p->box[2] <= right + rounding) || !((double)p->box[1] + p->box[3] <= bottom + rounding) ||
            !l2_within(p->corner, 0, FFMIN(p->box[2], p->box[3]) / 2. + rounding) || !l2_within(p->sigma, 0, width) ||
            !l2_within(p->saturation, 0, 16) || !l2_within(p->opacity, 0, 1)) return 0;
        areas[n] = p->area;
    }
    return l2_valid_rects(areas, count, width, height, 1);
}
static int l2_overlay_update(L2Video *s, int width, int height) {
    const BmL2Request *q = s->request;
    if (!q->overlay) return 0;
    uint64_t generation = s->generation;
    BmOverlayRegions regions = {0};
    int32_t status = q->overlay(q->overlay_opaque, &generation, s->rgba, (uint32_t)width, (uint32_t)height, &regions);
    if (status) return status == BM_CANCELLED ? AVERROR_EXIT : AVERROR_INVALIDDATA;
    if (generation == s->generation) return 0;
    if (!l2_valid_rects(regions.damage, regions.damaged, width, height, 0) ||
        !l2_valid_rects(regions.content, regions.visible, width, height, 1) ||
        !l2_valid_panels(regions.panel, regions.panels, width, height)) return AVERROR_INVALIDDATA;
    s->generation = generation;
    s->panels = regions.panels; memcpy(s->panel, regions.panel, sizeof(s->panel));
    const int64_t since = l2_clock(s);
    const BmRect whole = {0, 0, (uint32_t)width, (uint32_t)height};
    if (!regions.damaged) l2_convert_overlay(s, width, height, &whole);
    for (uint32_t n = 0; n < regions.damaged; ++n) l2_convert_overlay(s, width, height, &regions.damage[n]);
    /* Only a reader that named its damage can say that nothing is left. */
    if (regions.damaged) { s->boxes = regions.visible; memcpy(s->box, regions.content, sizeof(s->box)); }
    else s->boxes = l2_scan_overlay(s, width, height, s->box);
    if (s->result) ++s->result->overlays;
    l2_observe(s, BM_L2_STAGE_CONVERT, since);
    if (!s->gpu) return 0;
    const int64_t upload = l2_clock(s);
    const uint32_t count = regions.damaged ? regions.damaged : 1;
    const BmRect *changed = regions.damaged ? regions.damage : &whole;
    const int ret = s->gpu->upload(s->gpu, changed, count);
    if (ret < 0) return l2_gpu_fault(s, ret);
    uint64_t bytes = 0;
    for (uint32_t n = 0; n < count; ++n) bytes += (uint64_t)changed[n].width * changed[n].height / 4 * L2_GPU_OVERLAY_BYTES;
    l2_copied(s, BM_COPY_OVERLAY_UPLOAD, bytes);
    l2_observe(s, BM_L2_STAGE_UPLOAD, upload);
    return 0;
}
static inline uint8_t l2_mix(uint8_t base, uint8_t alpha, uint8_t add) {
    return (uint8_t)FFMIN(255, (base * (255 - alpha) + 127) / 255 + add);
}
/* The panels' backdrop filters, and the overlay over them. */
static int l2_blend(L2Video *s, AVFrame *f) {
    const int width = f->width, cw = width / 2;
    const int64_t since = l2_clock(s);
    const L2BlurPlane planes[3] = {{f->data[0], f->linesize[0], 1}, {f->data[1], f->linesize[1], 1}, {f->data[2], f->linesize[2], 1}};
    const int ret = l2_blur_panels(&s->blur, planes, s->panel, s->panels);
    if (ret < 0) return ret;
    for (uint32_t n = 0; n < s->boxes; ++n) {
        const BmRect *box = &s->box[n];
        const int x0 = box->x, y0 = box->y, x1 = x0 + box->width, y1 = y0 + box->height;
        if (s->result) s->result->blended_pixels += (uint64_t)box->width * box->height;
        for (int j = y0; j < y1; ++j) {
            uint8_t *row = f->data[0] + (ptrdiff_t)j * f->linesize[0];
            const uint8_t *y = s->y + (size_t)j * width, *a = s->a + (size_t)j * width;
            for (int i = x0; i < x1; ++i) if (a[i]) row[i] = l2_mix(row[i], a[i], y[i]);
        }
        for (int j = y0 / 2; j < y1 / 2; ++j) {
            uint8_t *u = f->data[1] + (ptrdiff_t)j * f->linesize[1], *v = f->data[2] + (ptrdiff_t)j * f->linesize[2];
            const uint8_t *pu = s->u + (size_t)j * cw, *pv = s->v + (size_t)j * cw, *a = s->ac + (size_t)j * cw;
            for (int i = x0 / 2; i < x1 / 2; ++i)
                if (a[i]) { u[i] = l2_mix(u[i], a[i], pu[i]); v[i] = l2_mix(v[i], a[i], pv[i]); }
        }
    }
    l2_observe(s, BM_L2_STAGE_COMPOSE, since);
    return 0;
}

/* Contain-fit (black bars) of a source picture in the output, even-aligned. */
static int l2_refit(L2Video *s, int sw, int sh, int full) {
    const double scale = FFMIN((double)s->width / sw, (double)s->height / sh);
    const int w = av_clip((int)lrint(sw * scale / 2) * 2, 2, s->width);
    const int h = av_clip((int)lrint(sh * scale / 2) * 2, 2, s->height);
    s->fit[0] = ((s->width - w) / 2) & ~1; s->fit[1] = ((s->height - h) / 2) & ~1;
    s->fit[2] = w; s->fit[3] = h;
    av_freep(&s->columns);
    s->columns = av_malloc_array((size_t)w + w / 2, sizeof(*s->columns));
    if (!s->columns) return AVERROR(ENOMEM);
    const int widths[2][2] = {{sw, w}, {(sw + 1) / 2, w / 2}};
    for (int plane = 0, offset = 0; plane < 2; offset += widths[plane][1], ++plane)
        for (int i = 0; i < widths[plane][1]; ++i) {
            int64_t f = (int64_t)(2 * i + 1) * widths[plane][0] * 256 / (2 * widths[plane][1]) - 128;
            s->columns[offset + i] = (int32_t)av_clip64(f, 0, (int64_t)(widths[plane][0] - 1) << 8);
        }
    for (int v = 0; v < 256; ++v) {
        s->range[0][v] = full ? (uint8_t)(16 + (v * 219 + 127) / 255) : (uint8_t)v;
        s->range[1][v] = full ? (uint8_t)av_clip(128 + (int)lrint((v - 128) * 224.0 / 255), 0, 255) : (uint8_t)v;
    }
    s->fitted[0] = sw; s->fitted[1] = sh; s->fitted[2] = full;
    return 0;
}
/* Bilinear, 8-bit weights; output rows/columns sample at their centres. */
static void l2_scale_plane(const uint8_t *src, ptrdiff_t stride, int sw, int sh, uint8_t *dst,
                           ptrdiff_t out_stride, int dw, int dh, const int32_t *columns, const uint8_t *levels) {
    for (int j = 0; j < dh; ++j) {
        const int64_t f = av_clip64((int64_t)(2 * j + 1) * sh * 256 / (2 * dh) - 128, 0, (int64_t)(sh - 1) << 8);
        const int y0 = (int)(f >> 8), wy = (int)(f & 255);
        const uint8_t *r0 = src + y0 * stride, *r1 = src + FFMIN(y0 + 1, sh - 1) * stride;
        uint8_t *out = dst + j * out_stride;
        for (int i = 0; i < dw; ++i) {
            const int x0 = columns[i] >> 8, wx = columns[i] & 255, x1 = FFMIN(x0 + 1, sw - 1);
            const int top = r0[x0] * (256 - wx) + r0[x1] * wx, bottom = r1[x0] * (256 - wx) + r1[x1] * wx;
            out[i] = levels[(top * (256 - wy) + bottom * wy + 32768) >> 16];
        }
    }
}
/* s->out: the source picture at the output size, limited range, writable
 * when an overlay will be blended into it. */
static int l2_output(L2Video *s, const L2Picture *picture) {
    const AVFrame *src = picture->frame;
    const BmRect *visible = &picture->info.visible;
    const int full = picture->info.range == BM_RANGE_FULL, sw = (int)visible->width, sh = (int)visible->height;
    av_frame_unref(s->out);
    int ret;
    if (sw == s->width && sh == s->height && !full) {
        ret = av_frame_ref(s->out, src);
        if (ret < 0) return ret;
        s->out->format = AV_PIX_FMT_YUV420P;
        return s->boxes || s->panels ? l2_writable(s, s->out) : 0;
    }
    if (sw != s->fitted[0] || sh != s->fitted[1] || full != s->fitted[2]) {
        ret = l2_refit(s, sw, sh, full);
        if (ret < 0) return ret;
    }
    const int64_t since = l2_clock(s);
    ret = l2_writable(s, s->scaled);
    if (ret < 0) return ret;
    AVFrame *f = s->scaled;
    for (int j = 0; j < s->height; ++j) memset(f->data[0] + j * f->linesize[0], 16, s->width);
    for (int plane = 1; plane < 3; ++plane)
        for (int j = 0; j < s->height / 2; ++j) memset(f->data[plane] + j * f->linesize[plane], 128, s->width / 2);
    const int x = s->fit[0], y = s->fit[1], w = s->fit[2], h = s->fit[3];
    l2_scale_plane(src->data[0], src->linesize[0], sw, sh,
                   f->data[0] + y * f->linesize[0] + x, f->linesize[0], w, h, s->columns, s->range[0]);
    for (int plane = 1; plane < 3; ++plane)
        l2_scale_plane(src->data[plane], src->linesize[plane], (sw + 1) / 2, (sh + 1) / 2,
                       f->data[plane] + y / 2 * f->linesize[plane] + x / 2, f->linesize[plane], w / 2, h / 2,
                       s->columns + w, s->range[1]);
    l2_observe(s, BM_L2_STAGE_SCALE, since);
    return av_frame_ref(s->out, f);
}

/* One pooled plane of interleaved chroma beside the luma plane that `f` keeps. */
static int l2_interleave(L2Video *s, AVFrame *f) {
    const int width = (f->width + 1) / 2, rows = (f->height + 1) / 2, stride = FFALIGN(2 * width, 64);
    if (!s->chroma && !(s->chroma = av_buffer_pool_init((size_t)stride * rows, NULL))) return AVERROR(ENOMEM);
    AVBufferRef *shared = av_frame_get_plane_buffer(f, 0);
    AVBufferRef *luma = shared ? av_buffer_ref(shared) : NULL, *chroma = av_buffer_pool_get(s->chroma);
    if (!luma || !chroma || chroma->size < (size_t)stride * rows) {
        av_buffer_unref(&luma); av_buffer_unref(&chroma); return AVERROR(ENOMEM);
    }
    for (int j = 0; j < rows; ++j) {
        const uint8_t *u = f->data[1] + (ptrdiff_t)j * f->linesize[1], *v = f->data[2] + (ptrdiff_t)j * f->linesize[2];
        uint8_t *uv = chroma->data + (size_t)j * stride;
        for (int i = 0; i < width; ++i) { uv[2 * i] = u[i]; uv[2 * i + 1] = v[i]; }
    }
    for (int n = 0; n < AV_NUM_DATA_POINTERS; ++n) av_buffer_unref(&f->buf[n]);
    f->buf[0] = luma; f->buf[1] = chroma;
    f->data[1] = chroma->data; f->linesize[1] = stride;
    f->data[2] = NULL; f->linesize[2] = 0;
    f->format = AV_PIX_FMT_NV12;
    l2_copied(s, BM_COPY_PICTURE, (uint64_t)width * 2 * rows);
    return 0;
}
/* A picture decoded in memory, once as a texture for all of its slots. */
static int l2_upload_picture(L2Video *s, const L2Picture *source) {
    AVFrame *from = s->memory, *to = s->uploaded.frame;
    const int width = source->frame->width, height = source->frame->height;
    const int64_t since = l2_clock(s);
    const AVHWFramesContext *pool = s->inputs ? (const AVHWFramesContext *)s->inputs->data : NULL;
    if (!pool || width > pool->width || height > pool->height) {
        av_buffer_unref(&s->inputs); av_buffer_pool_uninit(&s->chroma);
        s->inputs = s->gpu->inputs(s->gpu, width, height);
        if (!s->inputs) return l2_gpu_fault(s, AVERROR(ENOMEM));
        pool = (const AVHWFramesContext *)s->inputs->data;
    }
    av_frame_unref(from);
    int ret = av_frame_ref(from, source->frame);
    if (ret >= 0) ret = l2_interleave(s, from);
    if (ret >= 0) ret = av_hwframe_get_buffer(s->inputs, to, 0);
    if (ret >= 0) ret = av_hwframe_transfer_data(to, from, 0);
    if (ret >= 0) ret = av_frame_copy_props(to, source->frame);
    av_frame_unref(from);
    if (ret < 0) { av_frame_unref(to); return l2_gpu_fault(s, ret); }
    l2_copied(s, BM_COPY_UPLOAD, (uint64_t)av_image_get_buffer_size(AV_PIX_FMT_NV12, width, height, 1));
    s->uploaded.info = source->info;
    s->uploaded.info.storage = s->gpu->storage; s->uploaded.info.format = BM_PIXEL_NV12;
    s->uploaded.info.width = (uint32_t)pool->width; s->uploaded.info.height = (uint32_t)pool->height;
    l2_observe(s, BM_L2_STAGE_PICTURE_UPLOAD, since);
    return 0;
}
/* The composed picture back in memory, for an encoder that takes no textures. */
static int l2_read_back(L2Video *s) {
    AVFrame *to = s->memory;
    const int64_t since = l2_clock(s);
    const int size = av_image_get_buffer_size(AV_PIX_FMT_NV12, s->width, s->height, 64);
    if (!s->copies && !(s->copies = av_buffer_pool_init((size_t)size, NULL))) return l2_gpu_fault(s, AVERROR(ENOMEM));
    av_frame_unref(to);
    to->format = AV_PIX_FMT_NV12; to->width = s->width; to->height = s->height;
    to->buf[0] = av_buffer_pool_get(s->copies);
    int ret = to->buf[0] ? av_image_fill_arrays(to->data, to->linesize, to->buf[0]->data, AV_PIX_FMT_NV12, s->width, s->height, 64) : AVERROR(ENOMEM);
    if (ret >= 0) ret = av_hwframe_transfer_data(to, s->out, 0);
    if (ret >= 0) ret = av_frame_copy_props(to, s->out);
    av_frame_unref(s->out);
    if (ret < 0) { av_frame_unref(to); return l2_gpu_fault(s, ret); }
    av_frame_move_ref(s->out, to);
    l2_copied(s, BM_COPY_READBACK, (uint64_t)av_image_get_buffer_size(AV_PIX_FMT_NV12, s->width, s->height, 1));
    l2_observe(s, BM_L2_STAGE_PICTURE_READBACK, since);
    return 0;
}

/* l2_output and l2_blend on the GPU, complete when this returns. */
static int l2_gpu_output(L2Video *s, const L2Picture *source) {
    L2Gpu *gpu = s->gpu;
    if (!l2_decodes_in_hardware(s)) {
        const int uploaded = s->uploaded.frame->buf[0] ? 0 : l2_upload_picture(s, source);
        if (uploaded < 0) return uploaded;
        source = &s->uploaded;
    }
    const int full = source->info.range == BM_RANGE_FULL, sw = (int)source->info.visible.width, sh = (int)source->info.visible.height;
    int ret;
    if (sw != s->fitted[0] || sh != s->fitted[1] || full != s->fitted[2]) {
        ret = l2_refit(s, sw, sh, full);
        if (ret < 0) return ret;
    }
    const L2GpuPicture picture = {
        source->frame, &source->info, {(uint32_t)s->fit[0], (uint32_t)s->fit[1], (uint32_t)s->fit[2], (uint32_t)s->fit[3]}, s->box, s->boxes,
        s->panel, s->panels,
    };
    int64_t since = l2_clock(s);
    av_frame_unref(s->out);
    ret = av_hwframe_get_buffer(gpu->outputs, s->out, 0);
    if (ret >= 0) ret = av_frame_copy_props(s->out, source->frame);
    if (ret >= 0) ret = gpu->compose(gpu, &picture, s->out);
    if (ret < 0) return l2_gpu_fault(s, ret);
    if (s->result) s->result->copies[BM_COPY_GPU] = gpu->copied;
    s->out->crop_left = s->out->crop_top = s->out->crop_right = s->out->crop_bottom = 0;
    s->out->color_range = AVCOL_RANGE_MPEG;
    l2_observe(s, BM_L2_STAGE_COMPOSE, since);
    since = l2_clock(s);
    ret = gpu->finish(gpu, s->out);
    if (ret < 0) return l2_gpu_fault(s, ret);
    l2_observe(s, BM_L2_STAGE_GPU_WAIT, since);
    return l2_encodes_textures(s) ? 0 : l2_read_back(s);
}

/* The composed picture in the layout the encoder was opened with. The source
 * planes may be shared with the decoder and are never written. */
static int l2_encoder_layout(L2Video *s, AVFrame *f) {
    if (s->encoder->pix_fmt != AV_PIX_FMT_NV12) return 0;
    const int64_t since = l2_clock(s);
    const int ret = l2_interleave(s, f);
    if (ret >= 0) l2_observe(s, BM_L2_STAGE_SUBMIT, since);
    return ret;
}

static int l2_usable(const L2Video *s, const AVFrame *f) {
    if (!l2_decodes_in_hardware(s)) return f->format == AV_PIX_FMT_YUV420P || f->format == AV_PIX_FMT_YUVJ420P;
    return f->format == s->gpu->format && f->hw_frames_ctx &&
        ((const AVHWFramesContext *)f->hw_frames_ctx->data)->sw_format == AV_PIX_FMT_NV12;
}
/* Only the software decoder can say that the media is at fault. */
static int l2_decoder_failed(L2Video *s, int ret) {
    return l2_decodes_in_hardware(s) ? l2_gpu_fault(s, AVERROR_DECODER_NOT_FOUND) : ret;
}
/* One decoded picture into s->next; 0 at the end of the source. */
static int l2_decode(L2Video *s) {
    const int64_t since = l2_clock(s);
    for (;;) {
        if (interrupted(&s->source.call)) return AVERROR_EXIT;
        int ret = avcodec_receive_frame(s->decoder, s->next.frame);
        if (ret >= 0) {
            AVFrame *f = s->next.frame;
            if (f->pts == AV_NOPTS_VALUE) f->pts = f->best_effort_timestamp;
            /* libavcodec has already cropped it, except a texture's left and top. */
            if (f->pts == AV_NOPTS_VALUE || f->width - (int)f->crop_left != s->decoder->width ||
                f->height - (int)f->crop_top != s->decoder->height || !l2_usable(s, f) || f->decode_error_flags) {
                av_frame_unref(f); return l2_decoder_failed(s, AVERROR_INVALIDDATA);
            }
            f->pts = live_time(&s->source, f->pts);
            if (l2_decodes_in_hardware(s)) s->next.info = l2_describe_texture(s, f);
            else {
                s->next.info = l2_describe(s, f->width, f->height, f->format, f->color_range, f->colorspace);
                s->next.info.storage = BM_FRAME_CPU;
            }
            s->next.info.pts_us = f->pts;
            if (f->duration > 0) s->next.info.duration_us = FFMAX(1, av_rescale_q(f->duration, s->source.format->streams[0]->time_base, AV_TIME_BASE_Q));
            if (s->result) s->result->input = s->next.info;
            l2_observe(s, BM_L2_STAGE_DECODE, since);
            return 1;
        }
        if (ret == AVERROR_EOF) return 0;
        if (ret != AVERROR(EAGAIN)) return l2_decoder_failed(s, ret);
        ret = live_read(&s->source);
        if (ret < 0) return ret;
        ret = avcodec_send_packet(s->decoder, ret ? s->source.packet : NULL);
        if (ret < 0 && ret != AVERROR_EOF) return l2_decoder_failed(s, ret);
    }
}
/* Advance so s->current is the source frame shown at time t: the latest one
 * whose time has (nearly) come. Output slots start on a source frame, so both
 * clocks meet on every frame and differ only by their rounding: comparing them
 * exactly would repeat and drop frames after a start in mid-song.
 * Returns 0 once t is past the last frame's display time. */
static int l2_frame_at(L2Video *s, int64_t t) {
    const int64_t due = t + s->frame_us / 4;
    for (;;) {
        if (!s->has_next && !s->decoder_eof) {
            int ret = l2_decode(s);
            if (ret < 0) return ret;
            if (!ret) s->decoder_eof = 1; else s->has_next = 1;
        }
        if (s->has_next && (!s->has_current || s->next.info.pts_us <= due)) {
            if (s->has_current && s->next.info.pts_us <= s->current.info.pts_us) return AVERROR_INVALIDDATA;
            if (s->has_current && !s->shown && s->result) {
                if (s->capped) ++s->result->planned_drops; else ++s->result->unexpected_drops;
            }
            av_frame_unref(s->current.frame); av_frame_move_ref(s->current.frame, s->next.frame);
            s->current.info = s->next.info;
            av_frame_unref(s->uploaded.frame);
            s->has_current = 1; s->has_next = 0; s->shown = 0;
            continue;
        }
        if (!s->has_current) return 0;
        const int64_t shown = s->current.info.duration_us > 0 ? s->current.info.duration_us : s->frame_us;
        return s->has_next || t < s->current.info.pts_us + FFMAX(shown, 1) ? 1 : 0;
    }
}
static int64_t l2_slot_time(const L2Video *s, int64_t slot) {
    return s->origin_us + av_rescale_q(slot, av_inv_q(s->rate), AV_TIME_BASE_Q);
}
/* The encoder takes nothing now: 0 to ask again. Never wait forever on a
 * transform that stopped working. */
static int l2_refused(L2Video *s) {
    const int64_t now = av_gettime_relative();
    if (!s->refused_since) s->refused_since = now;
    if (s->request->stall_ms && now - s->refused_since > (int64_t)s->request->stall_ms * 1000)
        return interrupted(&s->source.call) ? AVERROR_EXIT : l2_fault(s, BM_L2_FAULT_TIMEOUT, AVERROR(ETIMEDOUT));
    av_usleep(1000);
    return 0;
}
/* The encoder took s->out. */
static void l2_sent(L2Video *s) {
    s->refused_since = 0;
    s->sent[s->out->pts & (L2_INFLIGHT - 1)] = l2_clock(s);
    if (!s->result) return;
    s->result->output.pts_us = l2_slot_time(s, s->out->pts);
    /* mfenc.c and videotoolboxenc.c fill the system's buffer from ours. A
     * picture mfenc.c has to offer again is copied again, which it hides. */
    if (s->result->counted & 1u << BM_COPY_ENCODER)
        l2_copied(s, BM_COPY_ENCODER, (uint64_t)av_image_get_buffer_size(AV_PIX_FMT_YUV420P, s->width, s->height, 1));
    ++s->result->frames;
    const uint64_t queued = s->result->frames - s->result->video_packets;
    if (queued > s->result->queue_max) s->result->queue_max = (uint32_t)queued;
}
static int l2_transcode_next(LiveInput *in) {
    L2Video *s = in->state;
    for (;;) {
        if (interrupted(&in->call)) return AVERROR_EXIT;
        int ret = avcodec_receive_packet(s->encoder, in->packet);
        if (ret >= 0) {
            AVPacket *p = in->packet;
            /* It works. The next question may come minutes later, when a
             * paused receiver reads on. */
            s->refused_since = 0;
            if (p->pts == AV_NOPTS_VALUE || p->dts == AV_NOPTS_VALUE) return l2_encoder_fault(s, AVERROR_INVALIDDATA);
            const int64_t slot = av_rescale_q(p->pts, s->encoder->time_base, av_inv_q(s->rate));
            p->pts = l2_slot_time(s, slot);
            p->dts = l2_slot_time(s, av_rescale_q(p->dts, s->encoder->time_base, av_inv_q(s->rate)));
            p->duration = av_rescale_q(1, av_inv_q(s->rate), AV_TIME_BASE_Q);
            ret = l2_parameter_sets(s, p);
            if (ret < 0) return l2_encoder_fault(s, ret);
            if (s->result) ++s->result->video_packets;
            for (int n = 0; n < L2_GPU_OUTPUTS; ++n)
                if (s->held[n] && s->held[n]->pts <= slot) av_frame_free(&s->held[n]);
            if (slot >= 0) l2_observe(s, BM_L2_STAGE_ENCODE, s->sent[slot & (L2_INFLIGHT - 1)]);
            return 1;
        }
        if (ret == AVERROR_EOF) { in->eof = 1; return 0; }
        if (ret != AVERROR(EAGAIN) || s->flushed) return l2_encoder_fault(s, ret < 0 ? ret : AVERROR_BUG);
        /* An encoder may refuse input until it has emitted output (async
         * Media Foundation transforms); keep the frame and retry. */
        if (s->pending) {
            ret = avcodec_send_frame(s->encoder, s->out);
            if (ret == AVERROR(EAGAIN)) {
                ret = l2_refused(s);
                if (ret < 0) return ret;
                continue;
            }
            if (ret < 0) return l2_encoder_fault(s, ret);
            s->pending = 0;
            l2_sent(s);
            continue;
        }
        /* HOLD and BLANK repeat their one picture until the end. */
        ret = s->request->source == BM_L2_SOURCE_PLAY ? l2_frame_at(s, l2_slot_time(s, s->slot)) : s->has_current;
        if (ret < 0) return l2_fault(s, BM_L2_FAULT_SOURCE, ret);
        if (!ret || l2_slot_time(s, s->slot) >= s->end_us) {
            s->flushed = 1; ret = avcodec_send_frame(s->encoder, NULL);
            if (ret < 0) return l2_encoder_fault(s, ret);
            continue;
        }
        if (s->held[s->slot % L2_GPU_OUTPUTS]) {
            ret = l2_refused(s);
            if (ret < 0) return ret;
            continue;
        }
        ret = l2_overlay_update(s, s->width, s->height);
        if (ret < 0) return ret;
        if (s->shown && s->request->source == BM_L2_SOURCE_PLAY && s->result) ++s->result->repeated;
        s->shown = 1;
        /* A pause or card repeats one picture: compose it once per overlay. */
        const int still = s->request->source != BM_L2_SOURCE_PLAY;
        if (still && s->still->buf[0] && s->still_generation == s->generation) {
            av_frame_unref(s->out);
            ret = av_frame_ref(s->out, s->still);
            if (ret < 0) return ret;
        } else if (s->gpu) {
            ret = l2_gpu_output(s, &s->current);
            if (ret < 0) return ret;
        } else {
            ret = l2_output(s, &s->current);
            if (ret < 0) return ret;
            ret = s->boxes || s->panels ? l2_blend(s, s->out) : 0;
            if (ret >= 0) ret = l2_encoder_layout(s, s->out);
            if (ret < 0) return ret;
            if (still) {
                av_frame_unref(s->still);
                ret = av_frame_ref(s->still, s->out);
                if (ret < 0) return ret;
                s->still_generation = s->generation;
            }
        }
        s->out->pict_type = AV_PICTURE_TYPE_NONE;
        s->out->pts = s->slot++;
        s->out->duration = 1;
        s->out->time_base = av_inv_q(s->rate);
        /* A system encoder may drop its frame while it still reads the
         * texture, and the pool would hand that out again: keep a reference
         * until the picture's packet is out. */
        if (s->gpu && l2_encodes_textures(s) && !(s->held[s->out->pts % L2_GPU_OUTPUTS] = av_frame_clone(s->out)))
            return l2_gpu_fault(s, AVERROR(ENOMEM));
        ret = avcodec_send_frame(s->encoder, s->out);
        if (ret == AVERROR(EAGAIN)) { s->pending = 1; s->refused_since = av_gettime_relative(); continue; }
        if (ret < 0) return l2_encoder_fault(s, ret);
        l2_sent(s);
    }
}

/* Output rate: the source rate, halved until it is at most the requested cap. A
 * container's average is only close to it: the rounded times of a song with 60
 * pictures a second may say 60.0003, and that is not a reason to drop every other one. */
static AVRational l2_rate(AVRational source, AVRational cap) {
    const AVRational most = av_mul_q(cap, (AVRational){103, 100});
    if (source.num <= 0 || source.den <= 0 || av_q2d(source) > 240) source = (AVRational){30, 1};
    while (av_cmp_q(source, most) > 0) source = av_mul_q(source, (AVRational){1, 2});
    return av_cmp_q(source, cap) > 0 ? cap : source;
}
typedef struct {
    const char *name, *options;
    uint32_t id;
    enum AVPixelFormat format; /* of the pictures it is given */
    int gpu;                   /* also takes the GPU's: its textures, or NV12 read back */
} L2EncoderChoice;
static int l2_software(uint32_t encoder) { return encoder == BM_L2_ENCODER_MF_SOFTWARE || encoder == BM_L2_ENCODER_MPEG2; }
/* color: the source's tags, or NULL for a generated picture. */
static uint32_t l2_encoder(L2Video *s, const AVCodecParameters *color) {
    const BmL2Request *q = s->request;
    /* mfenc accepts a transform only when it lists exactly the given layout.
     * A hardware one may list NV12 alone: with I420 only, its negotiation
     * fails and the system's software encoder runs instead, unnoticed. */
    static const L2EncoderChoice h264[] = {
        {"h264_mf", "hw_encoding=1:scenario=live_streaming:rate_control=cbr", BM_L2_ENCODER_MF_HARDWARE, AV_PIX_FMT_NV12, 1},
        {"h264_mf", "hw_encoding=1:scenario=live_streaming:rate_control=cbr", BM_L2_ENCODER_MF_HARDWARE, AV_PIX_FMT_YUV420P, 0},
        {"h264_mf", "scenario=live_streaming:rate_control=cbr", BM_L2_ENCODER_MF_SOFTWARE, AV_PIX_FMT_YUV420P, 0},
        {"h264_videotoolbox", "realtime=1", BM_L2_ENCODER_VIDEOTOOLBOX, AV_PIX_FMT_YUV420P, 1},
    };
    static const L2EncoderChoice mpeg2[] = {
        {"mpeg2video", "", BM_L2_ENCODER_MPEG2, AV_PIX_FMT_YUV420P, 0},
    };
    const L2EncoderChoice *choices = q->kind == BM_L2_H264 ? h264 : mpeg2;
    const int count = q->kind == BM_L2_H264 ? FF_ARRAY_ELEMS(h264) : FF_ARRAY_ELEMS(mpeg2);
    const int hd = s->height >= 600, textures = s->gpu && l2_encodes_textures(s);
    int ret = AVERROR_ENCODER_NOT_FOUND;
    /* First pass: only the encoder the published stream already uses. The GPU
     * never starts another one; system memory can still feed the right one. */
    for (int step = q->encoder ? -count : 0; step < (s->gpu && q->encoder ? 0 : count); ++step) {
        const int n = step < 0 ? step + count : step;
        const L2EncoderChoice *choice = &choices[n];
        if (q->encoder && (step < 0) != (choice->id == q->encoder)) continue;
        if (s->gpu ? !choice->gpu : choice->format == AV_PIX_FMT_NV12 && !(q->allow & BM_L2_ALLOW_NV12)) continue;
        if (s->level == BM_L2_LEVEL_CPU_SOFTWARE && !l2_software(choice->id)) continue;
        const AVCodec *codec = avcodec_find_encoder_by_name(choice->name);
        if (!codec) continue;
        AVCodecContext *e = avcodec_alloc_context3(codec);
        if (!e) return BM_BACKEND_FAILURE;
        e->width = s->width; e->height = s->height;
        e->pix_fmt = s->gpu ? AV_PIX_FMT_NV12 : choice->format;
        if (textures) {
            e->pix_fmt = s->gpu->format; e->sw_pix_fmt = AV_PIX_FMT_NV12;
            e->hw_frames_ctx = av_buffer_ref(s->gpu->outputs);
            if (!e->hw_frames_ctx) { avcodec_free_context(&e); return BM_BACKEND_FAILURE; }
        }
        /* Output pictures are always limited range (l2_output converts). */
        e->color_range = AVCOL_RANGE_MPEG;
        if (color && color->color_space != AVCOL_SPC_UNSPECIFIED) {
            e->color_primaries = color->color_primaries; e->color_trc = color->color_trc; e->colorspace = color->color_space;
        } else {
            e->color_primaries = hd ? AVCOL_PRI_BT709 : AVCOL_PRI_SMPTE170M;
            e->color_trc = hd ? AVCOL_TRC_BT709 : AVCOL_TRC_SMPTE170M;
            e->colorspace = hd ? AVCOL_SPC_BT709 : AVCOL_SPC_SMPTE170M;
        }
        e->sample_aspect_ratio = (AVRational){1, 1};
        e->framerate = s->rate; e->time_base = av_inv_q(s->rate);
        e->gop_size = FFMAX(1, (int)lrint(av_q2d(s->rate)));
        e->max_b_frames = 0;
        e->bit_rate = q->bit_rate;
        /* Bounded VBR for MPEG-2 (its CBR needs min == max and stuffing);
         * Media Foundation applies its own CBR from the options below. */
        if (q->kind == BM_L2_MPEG2) { e->rc_max_rate = q->bit_rate / 2 * 3; e->rc_buffer_size = q->bit_rate; }
        if (q->kind == BM_L2_H264) e->profile = AV_PROFILE_H264_HIGH;
        e->thread_count = 1;
        AVDictionary *dict = NULL;
        ret = av_dict_parse_string(&dict, choice->options, "=", ":", 0);
        if (ret >= 0) ret = avcodec_open2(e, codec, &dict);
        av_dict_free(&dict);
        if (ret >= 0) { s->encoder = e; s->h264 = q->kind == BM_L2_H264; if (s->result) s->result->encoder = choice->id; return BM_OK; }
        avcodec_free_context(&e);
    }
    return ret == AVERROR_ENCODER_NOT_FOUND ? BM_UNAVAILABLE : error_status(ret);
}
static uint32_t l2_frame_buffer(AVFrame *f, int width, int height) {
    f->format = AV_PIX_FMT_YUV420P; f->width = width; f->height = height;
    f->color_range = AVCOL_RANGE_MPEG;
    return av_frame_get_buffer(f, 0) < 0 ? BM_BACKEND_FAILURE : BM_OK;
}
static enum AVPixelFormat l2_gpu_format(AVCodecContext *c, const enum AVPixelFormat *formats) {
    const L2Video *s = c->opaque;
    for (const enum AVPixelFormat *f = formats; *f != AV_PIX_FMT_NONE; ++f) if (*f == s->gpu->format) return *f;
    return avcodec_default_get_format(c, formats);
}
static int l2_gpu_decodes(const AVCodec *codec, const L2Gpu *gpu) {
    const AVCodecHWConfig *config;
    for (int n = 0; (config = avcodec_get_hw_config(codec, n)); ++n)
        if (config->pix_fmt == gpu->format && config->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX) return 1;
    return 0;
}
/* Opens the device of a GPU level, or says what is missing. */
static uint32_t l2_gpu_open(L2Video *s, const AVCodecParameters *par, const AVCodec *codec) {
    /* The software decoder refuses these as well: no level plays them. */
    if (par->format != AV_PIX_FMT_NONE && par->format != AV_PIX_FMT_YUV420P && par->format != AV_PIX_FMT_YUVJ420P) return BM_INVALID_MEDIA;
    L2Gpu *gpu = av_mallocz(sizeof(*gpu));
    if (!gpu) { l2_gpu_fault(s, AVERROR(ENOMEM)); return BM_BACKEND_FAILURE; }
    gpu->width = s->width; gpu->height = s->height;
    gpu->y = s->y; gpu->a = s->a; gpu->u = s->u; gpu->v = s->v; gpu->ac = s->ac;
    gpu->timeout_us = L2_GPU_TIMEOUT_US; gpu->second = s->request->adapter;
    gpu->cancelled = interrupted; gpu->opaque = &s->source.call;
    const int opened = L2_GPU_OPEN(gpu);
    if (s->result) { s->result->gpu_vendor = gpu->vendor; s->result->gpu_device = gpu->adapter; s->result->gpu_adapters = gpu->adapters; }
    if (opened < 0) {
        if (s->result) s->result->gpu_lacks = gpu->lacks;
        av_free(gpu);
        l2_fault(s, opened == AVERROR(ENOMEM) ? BM_L2_FAULT_RESOURCES : BM_L2_FAULT_UNAVAILABLE, opened);
        return BM_UNAVAILABLE;
    }
    s->gpu = gpu;
    if (!l2_decodes_in_hardware(s) || l2_gpu_decodes(codec, gpu)) return BM_OK;
    l2_decoder_failed(s, 0);
    return BM_UNSUPPORTED_CODEC;
}
/* Decodes from the start position up to its first picture, kept in s->next. */
static uint32_t l2_first_picture(L2Video *s, const BmL2Request *q, const AVCodec *codec) {
    AVFormatContext *format = s->source.format;
    const AVStream *source = format->streams[0];
    if (q->l1.live.start_us > 0) {
        int ret = av_seek_frame(format, 0, av_rescale_q(q->l1.live.start_us, AV_TIME_BASE_Q, source->time_base), AVSEEK_FLAG_BACKWARD);
        if (ret < 0) return error_status(ret);
    }
    s->decoder = avcodec_alloc_context3(codec);
    if (!s->decoder) return BM_BACKEND_FAILURE;
    int ret = avcodec_parameters_to_context(s->decoder, source->codecpar);
    if (ret < 0) return error_status(ret);
    s->decoder->pkt_timebase = source->time_base;
    s->decoder->thread_count = 4;
    s->decoder->thread_type = FF_THREAD_FRAME | FF_THREAD_SLICE;
    if (l2_decodes_in_hardware(s)) {
        /* Frame threads would each keep surfaces of a bounded pool; the two
         * extra ones are s->current and s->next. */
        s->decoder->thread_count = 1;
        s->decoder->extra_hw_frames = 2;
        s->decoder->opaque = s;
        s->decoder->get_format = l2_gpu_format;
        s->decoder->hw_device_ctx = av_buffer_ref(s->gpu->device);
        if (!s->decoder->hw_device_ctx) return BM_BACKEND_FAILURE;
    }
    ret = avcodec_open2(s->decoder, codec, NULL);
    if (ret < 0) return error_status(l2_decoder_failed(s, ret));
    /* Frame 0 is the first one at or after the requested start. */
    for (;;) {
        ret = l2_decode(s);
        if (ret < 0) return interrupted(&s->source.call) ? BM_CANCELLED : error_status(ret);
        if (!ret) return BM_INVALID_MEDIA;
        if (s->next.info.pts_us >= q->l1.live.start_us) return BM_OK;
        av_frame_unref(s->next.frame);
    }
}

/* The output picture before any overlay: decoded source frames, or one black
 * frame for BLANK. Pictures of any size are contain-fitted to the output. */
static uint32_t l2_transcode_open(LiveInput *in, L2Video *s, const BmL2Request *q) {
    if (q->width < 16 || q->height < 16 || q->width > L2_MAX_WIDTH || q->height > L2_MAX_HEIGHT ||
        (q->width & 1) || (q->height & 1)) return BM_UNSUPPORTED_LAYOUT;
    s->width = (int)q->width; s->height = (int)q->height;
    /* Still pictures are composed once: a device would only cost time. */
    s->level = !q->level || (q->level < BM_L2_LEVEL_CPU_HARDWARE && (q->source != BM_L2_SOURCE_PLAY || q->kind != BM_L2_H264)) ?
        BM_L2_LEVEL_CPU_HARDWARE : q->level;
    s->current.frame = av_frame_alloc(); s->next.frame = av_frame_alloc(); s->out = av_frame_alloc(); s->scaled = av_frame_alloc(); s->still = av_frame_alloc();
    s->uploaded.frame = av_frame_alloc(); s->memory = av_frame_alloc();
    if (!s->current.frame || !s->next.frame || !s->out || !s->scaled || !s->still || !s->uploaded.frame || !s->memory ||
        l2_frame_buffer(s->scaled, s->width, s->height)) return BM_BACKEND_FAILURE;
    /* The converted overlay; a GPU backend reads the same planes. */
    const size_t pixels = (size_t)s->width * s->height;
    s->rgba = av_mallocz(pixels * 4);
    s->y = av_mallocz(pixels); s->a = av_mallocz(pixels);
    s->u = av_mallocz(pixels / 4); s->v = av_mallocz(pixels / 4); s->ac = av_mallocz(pixels / 4);
    if (!s->rgba || !s->y || !s->a || !s->u || !s->v || !s->ac) return BM_BACKEND_FAILURE;
    uint32_t status;
    const AVCodec *codec = NULL;
    const AVCodecParameters *color = NULL;
    int64_t start_time = 0;
    if (q->source == BM_L2_SOURCE_BLANK) {
        s->rate = l2_rate((AVRational){(int)q->fps_num, (int)q->fps_den}, (AVRational){(int)q->fps_num, (int)q->fps_den});
        AVFrame *black = s->current.frame;
        if (l2_frame_buffer(black, s->width, s->height)) return BM_BACKEND_FAILURE;
        for (int j = 0; j < s->height; ++j) memset(black->data[0] + j * black->linesize[0], 16, s->width);
        for (int plane = 1; plane < 3; ++plane)
            for (int j = 0; j < s->height / 2; ++j) memset(black->data[plane] + j * black->linesize[plane], 128, s->width / 2);
        s->current.info = l2_describe(s, s->width, s->height, black->format, black->color_range, black->colorspace);
        s->current.info.storage = BM_FRAME_CPU;
        s->has_current = 1; s->decoder_eof = 1;
        s->origin_us = q->l1.live.start_us;
    } else {
        /* Desktop downloaders can supply HEVC for composition. The mobile
         * HEVC decoder is for thumbnails. The Host checks local eligibility
         * before entering this shared network-song path. */
        status = live_open(&s->source, &q->l1.live.video, AVMEDIA_TYPE_VIDEO, AV_CODEC_ID_NONE, "mov");
        if (status) return status;
        AVStream *source = s->source.format->streams[0];
        const AVCodecParameters *par = source->codecpar;
        if (par->codec_id != AV_CODEC_ID_H264 &&
            (BM_MOBILE_HOST || par->codec_id != AV_CODEC_ID_HEVC)) return BM_UNSUPPORTED_CODEC;
        if (par->width <= 0 || par->height <= 0 || par->width > L2_MAX_SOURCE_WIDTH || par->height > L2_MAX_SOURCE_HEIGHT)
            return BM_UNSUPPORTED_LAYOUT;
        color = par;
        s->rotation = live_rotation(par);
        if (s->result) s->result->input = l2_describe(s, par->width, par->height, par->format, par->color_range, par->color_space);
        codec = avcodec_find_decoder(par->codec_id);
        if (!codec) return BM_UNSUPPORTED_CODEC;
        if (s->result) av_strlcpy(s->result->decoder, codec->name, sizeof(s->result->decoder));
        if (s->level < BM_L2_LEVEL_CPU_HARDWARE) {
            status = l2_gpu_open(s, par, codec);
            if (status) return status;
        }
        AVRational source_rate = source->avg_frame_rate.num > 0 ? source->avg_frame_rate : source->r_frame_rate;
        s->rate = l2_rate(source_rate, (AVRational){(int)q->fps_num, (int)q->fps_den});
        s->capped = source_rate.num > 0 && av_cmp_q(source_rate, s->rate) > 0;
        if (s->result && source_rate.num > 0) s->result->source_fps_milli = (uint32_t)av_clip64(av_rescale(source_rate.num, 1000, source_rate.den), 0, UINT32_MAX);
        s->frame_us = source_rate.num > 0 ? av_rescale_q(1, av_inv_q(source_rate), AV_TIME_BASE_Q) : 33333;
        status = l2_first_picture(s, q, codec);
        if (status) return status;
        s->has_next = 1;
        s->origin_us = s->next.info.pts_us;
        if (q->source == BM_L2_SOURCE_HOLD) {
            av_frame_move_ref(s->current.frame, s->next.frame);
            s->current.info = s->next.info;
            s->has_current = 1; s->has_next = 0; s->decoder_eof = 1;
        }
        start_time = source->start_time == AV_NOPTS_VALUE ? 0 : av_rescale_q(source->start_time, source->time_base, AV_TIME_BASE_Q);
    }
    status = l2_encoder(s, color);
    s->opened = 1;
    if (status) { l2_encoder_fault(s, AVERROR_ENCODER_NOT_FOUND); return status; }
    if (s->result) {
        s->result->level = s->gpu ? s->level : l2_software(s->result->encoder) ? BM_L2_LEVEL_CPU_SOFTWARE : BM_L2_LEVEL_CPU_HARDWARE;
        /* What the encoder is told it gets. A rotated source stays rotated. */
        BmFrame *out = &s->result->output;
        *out = l2_describe(s, s->width, s->height, s->encoder->pix_fmt, AVCOL_RANGE_MPEG, s->encoder->colorspace);
        out->storage = BM_FRAME_CPU;
        out->duration_us = av_rescale_q(1, av_inv_q(s->rate), AV_TIME_BASE_Q);
        s->result->counted = 1u << BM_COPY_PICTURE | 1u << BM_COPY_ENCODED;
        if (s->gpu) {
            s->result->counted |= 1u << BM_COPY_UPLOAD | 1u << BM_COPY_READBACK | 1u << BM_COPY_GPU | 1u << BM_COPY_OVERLAY_UPLOAD;
            s->result->gpu_api = s->gpu->api;
        }
        /* An encoder reads a texture itself. mpeg2video keeps or copies its
         * input depending on its private layout, so that one stays unknown. */
        if (s->gpu && l2_encodes_textures(s)) { out->format = BM_PIXEL_NV12; out->storage = s->gpu->storage; }
        else if (s->result->encoder != BM_L2_ENCODER_MPEG2) s->result->counted |= 1u << BM_COPY_ENCODER;
    }
    in->next = l2_transcode_next;
    AVStream *stream = avformat_new_stream(in->format, NULL);
    if (!stream) return BM_BACKEND_FAILURE;
    int ret = avcodec_parameters_from_context(stream->codecpar, s->encoder);
    if (ret < 0) return error_status(ret);
    stream->time_base = AV_TIME_BASE_Q;
    stream->start_time = start_time;
    stream->duration = q->end_us - FFMAX(0, start_time);
    in->format->bit_rate = q->bit_rate;
    return BM_OK;
}

static int l2_external_next(LiveInput *in) {
    L2Video *s = in->state;
    const BmL2Request *q = s->request;
    BmVideoUnit unit = {0};
    int32_t status = q->next(q->video, &unit);
    if (status) return status == BM_CANCELLED ? AVERROR_EXIT : AVERROR_INVALIDDATA;
    if (!unit.size) { in->eof = 1; return 0; }
    if (!unit.data || unit.size > L2_MAX_UNIT || unit.key > 1 || unit.pts_us < unit.dts_us ||
        unit.dts_us < -INT64_C(604800000000) || unit.pts_us > INT64_C(604800000000) ||
        (AV_RB32(unit.data) != 1 && AV_RB24(unit.data) != 1)) return AVERROR_INVALIDDATA;
    int ret = av_new_packet(in->packet, (int)unit.size);
    if (ret < 0) return ret;
    memcpy(in->packet->data, unit.data, unit.size);
    in->packet->pts = unit.pts_us; in->packet->dts = unit.dts_us;
    in->packet->flags = unit.key ? AV_PKT_FLAG_KEY : 0;
    in->packet->stream_index = 0;
    if (unit.key && !l2_has_nal(unit.data, (int)unit.size, 7)) return AVERROR_INVALIDDATA;
    if (s->result) ++s->result->video_packets;
    return 1;
}
static uint32_t l2_external_open(LiveInput *in, const BmL2Request *q) {
    if (!q->next || !q->width || !q->height || q->width > 4096 || q->height > 4096) return BM_INVALID_REQUEST;
    in->next = l2_external_next;
    AVStream *stream = avformat_new_stream(in->format, NULL);
    if (!stream) return BM_BACKEND_FAILURE;
    stream->codecpar->codec_type = AVMEDIA_TYPE_VIDEO;
    stream->codecpar->codec_id = AV_CODEC_ID_H264;
    stream->codecpar->width = (int)q->width; stream->codecpar->height = (int)q->height;
    stream->time_base = AV_TIME_BASE_Q;
    stream->start_time = 0;
    stream->duration = q->end_us;
    in->format->bit_rate = q->bit_rate;
    return BM_OK;
}

static uint32_t l2_video_open(LiveInput *in, const BmL2Request *q, BmL2Result *result) {
    in->call.request = &q->l1.live.video;
    if (interrupted(&in->call)) return BM_CANCELLED;
    L2Video *s = av_mallocz(sizeof(*s));
    if (!s) return BM_BACKEND_FAILURE;
    in->state = s; in->release = l2_release;
    s->request = q; s->result = result; s->end_us = q->end_us;
    s->source.call.request = &q->l1.live.video;
    in->packet = av_packet_alloc();
    in->format = avformat_alloc_context();
    if (!in->packet || !in->format) return BM_BACKEND_FAILURE;
    if (q->kind == BM_L2_EXTERNAL) return l2_external_open(in, q);
    const uint32_t status = l2_transcode_open(in, s, q);
    /* Everything before the encoder is the source file. */
    if (status && status != BM_CANCELLED && !s->opened) l2_fault(s, BM_L2_FAULT_SOURCE, AVERROR_INVALIDDATA);
    return status;
}

uint32_t bm_l2_info_v1(uint32_t size, BmL2Info *info) {
    BmLiveInfo base;
    if (!info || size != sizeof(*info) || bm_l1_info_v1(sizeof(base), &base)) return BM_UNAVAILABLE;
    uint32_t kinds = BM_L2_EXTERNAL;
    if (avcodec_find_encoder_by_name("h264_mf") || avcodec_find_encoder_by_name("h264_videotoolbox")) kinds |= BM_L2_H264;
    if (avcodec_find_encoder_by_name("mpeg2video")) kinds |= BM_L2_MPEG2;
    *info = (BmL2Info){1, sizeof(BmL2Request), sizeof(BmL2Result), kinds};
    return BM_OK;
}
static int l2_valid(const BmL2Request *q) {
    return !(q->source > BM_L2_SOURCE_BLANK || q->sps > 0xffff || q->allow & ~(BM_L2_ALLOW_NV12 | BM_L2_ALLOW_LONG_GOPS) || q->level > BM_L2_LEVEL_CPU_SOFTWARE || q->adapter > 1 || q->end_us <= 0 || q->end_us > INT64_C(21600000000) ||
        !q->bit_rate || q->bit_rate > 100000000 || !q->fps_num || !q->fps_den || q->fps_num > 240 * q->fps_den ||
        (q->kind != BM_L2_EXTERNAL && q->kind != BM_L2_H264 && q->kind != BM_L2_MPEG2));
}
void bm_l2_video_close_v1(void *video) {
    if (!video) return;
    live_close(video);
    av_free(video);
}
uint32_t bm_l2_video_open_v1(const BmL2Request *q, BmL2Result *r, void **video) {
    BmL2Info info;
    if (video) *video = NULL;
    if (!r || !video) return BM_INVALID_REQUEST;
    memset(r, 0, sizeof(*r));
    if (!q || !l2_valid(q) || q->kind == BM_L2_EXTERNAL || !q->l1.live.video.cancelled ||
        q->l1.live.start_us < 0 || q->l1.live.start_us > INT64_C(21600000000)) return BM_INVALID_REQUEST;
    if (bm_l2_info_v1(sizeof(info), &info) || !(info.kinds & q->kind)) return BM_UNAVAILABLE;
    LiveInput *in = av_mallocz(sizeof(*in));
    if (!in) return BM_BACKEND_FAILURE;
    const uint32_t status = l2_video_open(in, q, r);
    if (status) bm_l2_video_close_v1(in); else *video = in;
    return status;
}
uint32_t bm_l2_video_next_v1(void *video, int64_t end_us, BmVideoUnit *unit) {
    LiveInput *in = video;
    if (!in || !unit) return BM_INVALID_REQUEST;
    *unit = (BmVideoUnit){0};
    L2Video *s = in->state;
    if (end_us > 0 && !s->flushed) s->end_us = end_us;
    const int ret = live_read(in);
    if (ret < 0) return interrupted(&in->call) ? BM_CANCELLED : error_status(ret);
    if (!ret) return BM_OK;
    const AVPacket *p = in->packet;
    *unit = (BmVideoUnit){.data = p->data, .size = (uint32_t)p->size, .key = p->flags & AV_PKT_FLAG_KEY ? 1u : 0u,
        .pts_us = p->pts, .dts_us = p->dts};
    return BM_OK;
}
uint32_t bm_live_l2_v1(const BmL2Request *q, BmL2Result *r) {
    BmL2Info info;
    if (!r) return BM_INVALID_REQUEST;
    memset(r, 0, sizeof(*r));
    if (!q || !q->l1.render || q->l1.tracks > 2 || (!q->l1.tracks && q->source == BM_L2_SOURCE_PLAY) || !l2_valid(q)) return BM_INVALID_REQUEST;
    if (bm_l2_info_v1(sizeof(info), &info)) return BM_UNAVAILABLE;
    if (!(info.kinds & q->kind)) { r->live.status = BM_UNAVAILABLE; return BM_OK; }
    return live_mux(&q->l1.live, &q->l1, q, r, &r->live);
}
