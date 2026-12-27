// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Test-only stand-ins for the L2 components this machine cannot run. The
 * system's "h264_mf" becomes an I_PCM H.264 writer: every picture is an IDR
 * picture that carries its samples unchanged, so the bytes of two runs are
 * equal exactly when their pictures are. The GPU backend draws in ordinary
 * memory and fails on request. This is evidence about the choice, lifetime
 * and failure handling of such components, not about any real one. */
#include "composite_blur.h"
#include "composite_gpu.h"
#include <libavcodec/avcodec.h>
#include <libavutil/avassert.h>
#include <libavutil/dict.h>
#include <libavutil/hwcontext.h>
#include <libavutil/imgutils.h>
#include <libavutil/time.h>

/* What an opened stand-in was asked for. */
#define TEST_L2_HARDWARE_NV12 1u
#define TEST_L2_HARDWARE_I420 2u
#define TEST_L2_SOFTWARE_I420 4u
#define TEST_L2_HARDWARE_TEXTURE 8u
/* What fails, once `fault_at` pictures are done. */
enum {
    TEST_GPU_FINE, TEST_GPU_ABSENT, TEST_GPU_NO_DECODER, TEST_GPU_SOFTWARE_DECODER, TEST_GPU_DEEP_DECODER,
    TEST_GPU_UPLOAD_LOST, TEST_GPU_COMPOSE_LOST, TEST_GPU_FINISH_LOST, TEST_GPU_COMPOSE_MEMORY,
    TEST_GPU_POOL_EMPTY, TEST_GPU_LATE, TEST_GPU_CANCELLED,
    TEST_GPU_SOURCE_REFUSED, TEST_GPU_NO_INPUTS, TEST_GPU_TO_LOST, TEST_GPU_FROM_LOST, TEST_ENCODER_REFUSES, TEST_ENCODER_BREAKS, TEST_ENCODER_STALLS,
    /* Refuses a picture, gives one out, and refuses the same one once more. */
    TEST_ENCODER_BUSY,
};
typedef struct {
    uint32_t encoders; /* TEST_L2_* that open; 0 leaves the real registry alone */
    uint32_t sps;      /* 0xPPLL they write, 0: High 4.0 */
    uint32_t delay;    /* pictures kept inside before the first packet */
    uint32_t delay_us; /* and time until a picture's packet is out */
    uint32_t hold_us;  /* the reader's own pause after each packet */
    uint32_t gpu;      /* the backend exists */
    uint32_t fault, fault_at, once; /* once: the next device works */
    uint32_t adapters;  /* 2: there is a second one, without the fault and with textures the encoder takes */
    uint32_t decoded_at;            /* fault_at in decoded pictures */
    uint32_t crop;     /* left and top cropping of decoded textures */
    int *cancel;
} TestL2;
typedef struct {
    uint32_t tried, order[8]; /* every open, as TEST_L2_* */
    uint32_t opened;          /* the last one that succeeded */
    uint32_t pictures;
    uint32_t gpu_opened, composed, decoded, uploads, waits;
    uint32_t most_outputs;    /* textures of the output pool in use at once */
    uint32_t panels;          /* of the picture composed last */
    uint32_t sent_up, read_back, pools; /* whole pictures, input pools made */
    uint32_t second;          /* the last device was the second adapter's */
} TestL2Seen;
static TestL2 test_l2;
static TestL2Seen test_l2_seen;

/* A texture is private memory behind a frame of the backend's format. */
typedef struct {
    int width, height, stride;
    uint32_t used;   /* how often the pool handed it out */
    int output;
    uint8_t *planes[2];
} TestTexture;
static int test_outputs, test_decoded; /* alive */
static int test_gpu_faulty(uint32_t fault);
/* The fault of the adapter in use. */
static uint32_t test_fault(void) { return test_l2_seen.second ? TEST_GPU_FINE : test_l2.fault; }

typedef struct {
    AVPacket *queue[64];
    const TestTexture *textures[64]; /* not a frame reference: see test_send_frame */
    int64_t pts[64], since[64];
    unsigned head, tail;
    int draining, hardware;
    unsigned refused; /* how often it refused the picture at fault_at */
    uint32_t sps, pictures;
} TestEncoder;
static const AVCodec test_encoder = {.name = "h264_mf", .type = AVMEDIA_TYPE_VIDEO, .id = AV_CODEC_ID_H264};

static TestEncoder *test_encoder_of(const AVCodecContext *c) {
    return c && c->codec_type == AVMEDIA_TYPE_VIDEO && !c->codec ? c->opaque : NULL;
}
/* The stand-in is then the only H.264 encoder: a Mac's own one would take over
 * where a test has none left. */
static const AVCodec *test_find_encoder(const char *name) {
    if (!test_l2.encoders || strncmp(name, "h264_", 5)) return avcodec_find_encoder_by_name(name);
    return strcmp(name, test_encoder.name) ? NULL : &test_encoder;
}
static AVCodecContext *test_alloc_context(const AVCodec *codec) {
    if (codec != &test_encoder) return avcodec_alloc_context3(codec);
    AVCodecContext *c = avcodec_alloc_context3(NULL);
    if (!c || !(c->opaque = av_mallocz(sizeof(TestEncoder)))) { avcodec_free_context(&c); return NULL; }
    c->codec_type = codec->type; c->codec_id = codec->id;
    return c;
}
static void test_free_context(AVCodecContext **c) {
    TestEncoder *e = test_encoder_of(*c);
    if (e) {
        while (e->head != e->tail) av_packet_free(&e->queue[e->head++ % 64]);
        av_freep(&(*c)->opaque);
    }
    avcodec_free_context(c);
}
static int test_open_codec(AVCodecContext *c, const AVCodec *codec, AVDictionary **options) {
    TestEncoder *e = test_encoder_of(c);
    if (!e) return avcodec_open2(c, codec, options);
    const int hardware = av_dict_get(*options, "hw_encoding", NULL, 0) != NULL;
    const uint32_t kind = !hardware ? TEST_L2_SOFTWARE_I420 : c->pix_fmt == AV_PIX_FMT_D3D11 || c->pix_fmt == AV_PIX_FMT_VIDEOTOOLBOX ? TEST_L2_HARDWARE_TEXTURE :
        c->pix_fmt == AV_PIX_FMT_NV12 ? TEST_L2_HARDWARE_NV12 : TEST_L2_HARDWARE_I420;
    av_assert0(hardware || c->pix_fmt == AV_PIX_FMT_YUV420P);
    av_assert0((kind == TEST_L2_HARDWARE_TEXTURE) == (c->hw_frames_ctx && c->sw_pix_fmt == AV_PIX_FMT_NV12));
    if (test_l2_seen.tried < 8) test_l2_seen.order[test_l2_seen.tried] = kind;
    ++test_l2_seen.tried;
    if (!((test_l2.encoders | (test_l2_seen.second ? TEST_L2_HARDWARE_TEXTURE : 0)) & kind)) return AVERROR_EXTERNAL; /* "format negotiation failed" */
    test_l2_seen.opened = kind;
    e->sps = test_l2.sps ? test_l2.sps : 100u << 8 | 40; e->hardware = hardware;
    return 0;
}

typedef struct { uint8_t *data; size_t bit; } TestBits;
static void test_put(TestBits *b, uint32_t value, int count) {
    while (count-- > 0) {
        if (value >> count & 1) b->data[b->bit >> 3] |= (uint8_t)(128 >> (b->bit & 7));
        ++b->bit;
    }
}
static void test_ue(TestBits *b, uint32_t value) {
    int bits = 0;
    while ((value + 1) >> (bits + 1)) ++bits;
    test_put(b, 0, bits);
    test_put(b, value + 1, bits + 1);
}
/* Appends one NAL unit with its trailing bits and emulation prevention. */
static uint8_t *test_nal(uint8_t *out, uint8_t header, TestBits *b) {
    test_put(b, 1, 1);
    b->bit = (b->bit + 7) & ~(size_t)7;
    *out++ = 0; *out++ = 0; *out++ = 0; *out++ = 1; *out++ = header;
    int zeros = 0;
    for (size_t i = 0; i < b->bit >> 3; ++i) {
        if (zeros == 2 && b->data[i] <= 3) { *out++ = 3; zeros = 0; }
        *out++ = b->data[i];
        zeros = b->data[i] ? 0 : zeros + 1;
    }
    memset(b->data, 0, b->bit >> 3); b->bit = 0;
    return out;
}
static uint8_t *test_parameter_sets(uint8_t *out, TestBits *b, uint32_t sps, int width, int height, int full) {
    const int mw = (width + 15) / 16, mh = (height + 15) / 16;
    test_put(b, sps >> 8, 8); test_put(b, 0, 8); test_put(b, sps & 255, 8);
    test_ue(b, 0);
    if (sps >> 8 == 100) { test_ue(b, 1); test_ue(b, 0); test_ue(b, 0); test_put(b, 0, 2); }
    test_ue(b, 0); test_ue(b, 2); test_ue(b, 0); test_put(b, 0, 1);
    test_ue(b, mw - 1); test_ue(b, mh - 1);
    test_put(b, 3, 2); /* frame macroblocks, direct 8x8 */
    test_put(b, 1, 1); test_ue(b, 0); test_ue(b, (mw * 16 - width) / 2); test_ue(b, 0); test_ue(b, (mh * 16 - height) / 2);
    test_put(b, 1, 1); test_put(b, 1, 3); test_put(b, 5, 3); test_put(b, full, 1); test_put(b, 0, 7); /* VUI: the range */
    out = test_nal(out, 0x67, b);
    test_ue(b, 0); test_ue(b, 0); test_put(b, 0, 2); test_ue(b, 0); test_ue(b, 0); test_ue(b, 0);
    test_put(b, 0, 3); test_ue(b, 0); test_ue(b, 0); test_ue(b, 0); test_put(b, 4, 3);
    return test_nal(out, 0x68, b);
}
static AVPacket *test_encode(uint32_t sps, uint32_t number, const AVFrame *f) {
    const int mw = (f->width + 15) / 16, mh = (f->height + 15) / 16, interleaved = f->format == AV_PIX_FMT_NV12;
    const size_t raw = (size_t)mw * mh * 400 + 256;
    TestBits b = {.data = av_mallocz(raw)};
    AVPacket *p = av_packet_alloc();
    av_assert0(b.data && p && !av_new_packet(p, (int)(raw * 3 / 2)));
    av_assert0(interleaved || f->format == AV_PIX_FMT_YUV420P);
    uint8_t *out = test_parameter_sets(p->data, &b, sps, f->width, f->height, f->color_range == AVCOL_RANGE_JPEG);
    test_ue(&b, 0); test_ue(&b, 7); test_ue(&b, 0); test_put(&b, 0, 4); test_ue(&b, number & 1);
    test_put(&b, 0, 2); test_ue(&b, 0); test_ue(&b, 1);
    for (int mb = 0; mb < mw * mh; ++mb) {
        const int x = mb % mw * 16, y = mb / mw * 16;
        test_ue(&b, 25); /* I_PCM */
        b.bit = (b.bit + 7) & ~(size_t)7;
        uint8_t *to = b.data + (b.bit >> 3);
        for (int j = 0; j < 16; ++j) for (int i = 0; i < 16; ++i)
            *to++ = f->data[0][FFMIN(y + j, f->height - 1) * (ptrdiff_t)f->linesize[0] + FFMIN(x + i, f->width - 1)];
        for (int plane = 0; plane < 2; ++plane) for (int j = 0; j < 8; ++j) for (int i = 0; i < 8; ++i) {
            const int cx = FFMIN(x / 2 + i, f->width / 2 - 1), cy = FFMIN(y / 2 + j, f->height / 2 - 1);
            *to++ = interleaved ? f->data[1][cy * (ptrdiff_t)f->linesize[1] + 2 * cx + plane]
                                : f->data[1 + plane][cy * (ptrdiff_t)f->linesize[1 + plane] + cx];
        }
        b.bit += 384 * 8;
    }
    out = test_nal(out, 0x65, &b);
    av_free(b.data);
    av_shrink_packet(p, (int)(out - p->data));
    p->pts = p->dts = f->pts; p->duration = 1; p->flags = AV_PKT_FLAG_KEY;
    return p;
}
/* A picture of a real backend, which only libavutil can read here. */
static AVPacket *test_encode_real(uint32_t sps, uint32_t number, const AVFrame *f) {
    AVFrame *memory = av_frame_alloc();
    av_assert0(memory);
    memory->format = AV_PIX_FMT_NV12;
    av_assert0(av_hwframe_transfer_data(memory, f, 0) >= 0 && av_frame_copy_props(memory, f) >= 0);
    AVPacket *p = test_encode(sps, number, memory);
    av_frame_free(&memory);
    return p;
}
static int test_send_frame(AVCodecContext *c, const AVFrame *f) {
    TestEncoder *e = test_encoder_of(c);
    if (!e) return avcodec_send_frame(c, f);
    if (e->draining) return AVERROR_EOF;
    if (!f) { e->draining = 1; return 0; }
    /* Only the hardware encoder does any of this. */
    if (e->hardware && test_fault() == TEST_ENCODER_REFUSES && !e->pictures) return AVERROR_EXTERNAL;
    if (e->hardware && test_gpu_faulty(TEST_ENCODER_BREAKS)) return AVERROR_EXTERNAL;
    if (e->hardware && test_fault() == TEST_ENCODER_STALLS) return AVERROR(EAGAIN);
    if (e->hardware && test_fault() == TEST_ENCODER_BUSY && e->tail == test_l2.fault_at && e->refused < 2) { ++e->refused; return AVERROR(EAGAIN); }
    if ((!test_l2.delay_us && e->tail - e->head > test_l2.delay) || e->tail - e->head == 64) return AVERROR(EAGAIN);
    av_assert0(f->format == c->pix_fmt && f->width == c->width && f->height == c->height);
    const unsigned n = e->tail++ % 64;
    /* mfenc copies a picture in system memory while it takes it. A texture is
     * only named to the transform, which reads it later, and the frame that
     * keeps it out of the pool is dropped at once. */
    if (f->format == AV_PIX_FMT_D3D11) { e->textures[n] = (const TestTexture *)f->data[0]; e->pts[n] = f->pts; }
    else e->queue[n] = (f->format == AV_PIX_FMT_VIDEOTOOLBOX ? test_encode_real : test_encode)(e->sps, e->pictures++, f);
    e->since[n] = av_gettime_relative();
    ++test_l2_seen.pictures;
    return 0;
}
static int test_receive_packet(AVCodecContext *c, AVPacket *p) {
    TestEncoder *e = test_encoder_of(c);
    if (!e) return avcodec_receive_packet(c, p);
    if (e->head == e->tail) return e->draining ? AVERROR_EOF : AVERROR(EAGAIN);
    if (!e->draining && e->refused != 1 && e->tail - e->head <= test_l2.delay) return AVERROR(EAGAIN);
    if (!e->draining && test_l2.delay_us && av_gettime_relative() - e->since[e->head % 64] < test_l2.delay_us) return AVERROR(EAGAIN);
    const unsigned n = e->head++ % 64;
    if (e->textures[n]) {
        const TestTexture *t = e->textures[n];
        const AVFrame f = {.format = AV_PIX_FMT_NV12, .width = t->width, .height = t->height, .pts = e->pts[n],
            .data = {t->planes[0], t->planes[1]}, .linesize = {t->stride, t->stride}, .color_range = AVCOL_RANGE_MPEG};
        e->queue[n] = test_encode(e->sps, e->pictures++, &f);
        e->textures[n] = NULL;
    }
    AVPacket **next = &e->queue[n];
    av_packet_unref(p); av_packet_move_ref(p, *next); av_packet_free(next);
    return 0;
}

/* ---- the GPU backend ---- */
static void test_texture_free(void *opaque, uint8_t *data) {
    TestTexture *t = (TestTexture *)data;
    (void)opaque;
    av_free(t->planes[0]); av_free(t->planes[1]); av_free(t);
}
static AVBufferRef *test_texture(int width, int height, int output) {
    TestTexture *t = av_mallocz(sizeof(*t));
    av_assert0(t);
    *t = (TestTexture){.width = width, .height = height, .stride = FFALIGN(width, 32) + 32, .output = output};
    t->planes[0] = av_malloc((size_t)t->stride * height); t->planes[1] = av_malloc((size_t)t->stride * height / 2);
    av_assert0(t->planes[0] && t->planes[1]);
    /* What nobody drew must be visible. */
    memset(t->planes[0], 235, (size_t)t->stride * height); memset(t->planes[1], 60, (size_t)t->stride * height / 2);
    AVBufferRef *ref = av_buffer_create((uint8_t *)t, sizeof(*t), test_texture_free, NULL, 0);
    av_assert0(ref);
    return ref;
}
/* The library's context first, so that a frame of either pool describes itself. */
typedef struct { AVHWFramesContext frames; int width, height, output; AVBufferRef *free[16]; int idle; } TestPool;
typedef struct { AVBufferRef *pool, *texture; } TestLease;
static void test_pool_free(void *opaque, uint8_t *data) {
    TestPool *pool = (TestPool *)data;
    (void)opaque;
    while (pool->idle) av_buffer_unref(&pool->free[--pool->idle]);
    av_free(pool);
}
/* The last frame reference went: the pool may hand the texture out again. */
static void test_lease_free(void *opaque, uint8_t *data) {
    TestLease *lease = opaque;
    TestPool *pool = (TestPool *)lease->pool->data;
    (void)data;
    --*(pool->output ? &test_outputs : &test_decoded);
    av_assert0(pool->idle < 16);
    pool->free[pool->idle++] = lease->texture;
    av_buffer_unref(&lease->pool);
    av_free(lease);
}
static AVBufferRef *test_pool(int width, int height, int output) {
    TestPool *pool = av_mallocz(sizeof(*pool));
    av_assert0(pool);
    pool->width = pool->frames.width = width; pool->height = pool->frames.height = height; pool->output = output;
    pool->frames.format = AV_PIX_FMT_D3D11; pool->frames.sw_format = AV_PIX_FMT_NV12;
    AVBufferRef *ref = av_buffer_create((uint8_t *)pool, sizeof(*pool), test_pool_free, NULL, 0);
    av_assert0(ref);
    return ref;
}
static int test_frame_buffer(AVBufferRef *outputs, AVFrame *f, int flags) {
    if (!test_l2.gpu) return av_hwframe_get_buffer(outputs, f, flags);
    TestPool *pool = (TestPool *)outputs->data;
    if (pool->output && test_fault() == TEST_GPU_POOL_EMPTY && test_l2_seen.composed == test_l2.fault_at) return AVERROR(ENOMEM);
    TestLease *lease = av_mallocz(sizeof(*lease));
    (void)flags;
    av_assert0(lease);
    lease->pool = av_buffer_ref(outputs);
    /* Oldest first would hide an early return; take the newest. */
    lease->texture = pool->idle ? pool->free[--pool->idle] : test_texture(pool->width, pool->height, pool->output);
    TestTexture *t = (TestTexture *)lease->texture->data;
    ++t->used;
    f->buf[0] = av_buffer_create((uint8_t *)t, sizeof(*t), test_lease_free, lease, 0);
    f->hw_frames_ctx = av_buffer_ref(outputs);
    av_assert0(lease->pool && f->buf[0] && f->hw_frames_ctx);
    f->data[0] = (uint8_t *)t; f->format = AV_PIX_FMT_D3D11; f->width = pool->width; f->height = pool->height;
    if (!pool->output) ++test_decoded;
    else if ((uint32_t)++test_outputs > test_l2_seen.most_outputs) test_l2_seen.most_outputs = (uint32_t)test_outputs;
    return 0;
}
/* libavutil's rules: one side is a frame of a pool, the other one memory in
 * exactly the pool's layout and no larger. */
static int test_transfer(AVFrame *to, const AVFrame *from, int flags) {
    if (!test_l2.gpu) return av_hwframe_transfer_data(to, from, flags);
    const int up = to->format == AV_PIX_FMT_D3D11;
    const AVFrame *texture = up ? to : from, *memory = up ? from : to;
    TestTexture *t = (TestTexture *)texture->data[0];
    (void)flags;
    av_assert0(texture->format == AV_PIX_FMT_D3D11 && texture->hw_frames_ctx && to->buf[0]);
    av_assert0(memory->format == AV_PIX_FMT_NV12 && !memory->hw_frames_ctx && memory->width <= t->width && memory->height <= t->height);
    if (test_gpu_faulty(up ? TEST_GPU_TO_LOST : TEST_GPU_FROM_LOST)) return AVERROR_UNKNOWN;
    uint8_t *planes[4] = {t->planes[0], t->planes[1]};
    int strides[4] = {t->stride, t->stride};
    if (up) av_image_copy2(planes, strides, memory->data, memory->linesize, AV_PIX_FMT_NV12, memory->width, memory->height);
    else av_image_copy2(to->data, to->linesize, planes, strides, AV_PIX_FMT_NV12, memory->width, memory->height);
    ++*(up ? &test_l2_seen.sent_up : &test_l2_seen.read_back);
    return 0;
}

typedef struct {
    AVFrame *source, *out;
    L2GpuPicture picture;
    BmFrame info;
    BmRect overlay[BM_L2_RECTS];
    BmPanel panel[BM_L2_PANELS];
    uint32_t used;           /* of the output texture when it was submitted */
    uint8_t *planes[5];      /* the uploaded overlay */
    int width, height;
} TestJob;
static TestJob *test_late; /* still running on a device that was closed */

static int test_level(int value, int chroma, int full) {
    if (!full) return value;
    return chroma ? av_clip(128 + (int)lrint((value - 128) * 224.0 / 255), 0, 255) : 16 + (value * 219 + 127) / 255;
}
/* Bilinear at output sample centres with 8-bit weights. `step` 2 is one half
 * of an interleaved plane. */
static int test_sample(const uint8_t *plane, int stride, int step, int width, int height, int x, int y, int dw, int dh) {
    const int64_t fx = av_clip64((int64_t)(2 * x + 1) * width * 256 / (2 * dw) - 128, 0, (int64_t)(width - 1) << 8);
    const int64_t fy = av_clip64((int64_t)(2 * y + 1) * height * 256 / (2 * dh) - 128, 0, (int64_t)(height - 1) << 8);
    const int x0 = (int)(fx >> 8), y0 = (int)(fy >> 8), wx = (int)(fx & 255), wy = (int)(fy & 255);
    const int x1 = FFMIN(x0 + 1, width - 1), y1 = FFMIN(y0 + 1, height - 1);
#define AT(i, j) plane[(ptrdiff_t)(j) * stride + (ptrdiff_t)(i) * step]
    const int top = AT(x0, y0) * (256 - wx) + AT(x1, y0) * wx, bottom = AT(x0, y1) * (256 - wx) + AT(x1, y1) * wx;
#undef AT
    return (top * (256 - wy) + bottom * wy + 32768) >> 16;
}
/* BmPanel as probe.h says it, in double precision, with a Gaussian that
 * reaches twice as far as the compositors' and is summed without any texture. */
static double test_covered(const BmPanel *p, double x, double y) {
    const double qx = fabs(x - p->box[0] - p->box[2] / 2.) - p->box[2] / 2. + p->corner, qy = fabs(y - p->box[1] - p->box[3] / 2.) - p->box[3] / 2. + p->corner;
    const double outside = hypot(FFMAX(qx, 0), FFMAX(qy, 0)) + FFMIN(FFMAX(qx, qy), 0) - p->corner;
    return av_clipd(0.5 - outside, 0, 1) * p->opacity;
}
static void test_gaussian(const double *from, double *to, int size, int step, double sigma) {
    const int reach = (int)ceil(6 * sigma);
    for (int i = 0; i < size; ++i) {
        double sum = 0, weights = 0;
        for (int k = -reach; k <= reach; ++k) {
            int at = (i + k) % (2 * size);
            if (at < 0) at += 2 * size;
            const double weight = k ? exp(-(double)k * k / (2 * sigma * sigma)) : 1;
            sum += weight * from[(at < size ? at : 2 * size - 1 - at) * step]; weights += weight;
        }
        to[i * step] = sum / weights;
    }
}
static void test_backdrop(AVFrame *f, const BmPanel *p) {
    for (int plane = 0; plane < 3; ++plane) {
        const int half = plane > 0, stride = f->linesize[plane];
        const int left = (int)floor(p->box[0] + 1. / 256) >> half, top = (int)floor(p->box[1] + 1. / 256) >> half;
        const int width = (((int)ceil(p->box[0] + p->box[2] - 1. / 256) + half) >> half) - left, height = (((int)ceil(p->box[1] + p->box[3] - 1. / 256) + half) >> half) - top;
        uint8_t *samples = f->data[plane] + top * stride + left;
        double *a = av_malloc_array((size_t)width * height, sizeof(*a)), *b = av_malloc_array((size_t)width * height, sizeof(*b));
        av_assert0(a && b);
        for (int j = 0; j < height; ++j) for (int i = 0; i < width; ++i) a[j * width + i] = samples[j * stride + i];
        for (int j = 0; j < height; ++j) test_gaussian(a + j * width, b + j * width, width, 1, p->sigma / (1. + half));
        for (int i = 0; i < width; ++i) test_gaussian(b + i, a + i, height, width, p->sigma / (1. + half));
        for (int j = 0; j < height; ++j) for (int i = 0; i < width; ++i) {
            double behind = a[j * width + i], alpha = 0;
            if (half) behind = av_clipd(128 + (behind - 128) * p->saturation, 0, 255);
            for (int n = 0; n < (half ? 4 : 1); ++n)
                alpha += test_covered(p, ((left + i) << half) + 0.5 + n % 2, ((top + j) << half) + 0.5 + n / 2) / (half ? 4 : 1);
            samples[j * stride + i] = (uint8_t)lrint(samples[j * stride + i] * (1 - alpha) + behind * alpha);
        }
        av_free(a); av_free(b);
    }
}
/* The page's request notice and three cards at 1080p, scaled to the output:
 * boxes between pixels, one still fading, and extremes at small sizes. */
static BmPanel test_panel(int n, int width, int height) {
    static const float boxes[BM_L2_PANELS][4] = {{0.6771f, 0.0372f, 0.3021f, 0.1223f}, {0.05f, 0.3f, 0.12f, 0.2f}, {0.2f, 0.55f, 0.3127f, 0.25f}, {0.7f, 0.6f, 0.2f, 0.3f}};
    const float unit = height / 1080.f, sigma[BM_L2_PANELS] = {27 * unit, 18 * unit, 0, 130 * unit};
    BmPanel p = {.corner = (n ? 14 : 27) * unit, .sigma = sigma[n], .saturation = n == 1 ? 1 : n == 3 ? 3 : 1.12f, .opacity = n == 1 ? 0.37f : 1};
    for (int k = 0; k < 4; ++k) p.box[k] = boxes[n][k] * (k & 1 ? height : width);
    p.area.x = (uint32_t)p.box[0] & ~1u; p.area.y = (uint32_t)p.box[1] & ~1u;
    p.area.width = (((uint32_t)ceil(p.box[0] + p.box[2]) + 1) & ~1u) - p.area.x; p.area.height = (((uint32_t)ceil(p.box[1] + p.box[3]) + 1) & ~1u) - p.area.y;
    return p;
}
/* What the shaders have to compute, from nothing but the backend's inputs. */
static void test_draw(const TestJob *job) {
    const TestTexture *in = (const TestTexture *)job->source->data[0];
    TestTexture *out = (TestTexture *)job->out->data[0];
    const L2GpuPicture *p = &job->picture;
    av_assert0(out->used == job->used); /* nobody else owns the texture yet */
    for (int chroma = 0; chroma < 2; ++chroma) {
        const int w = out->width >> chroma, h = out->height >> chroma, step = 1 + chroma;
        const int x0 = p->fit.x >> chroma, y0 = p->fit.y >> chroma, fw = p->fit.width >> chroma, fh = p->fit.height >> chroma;
        const BmRect *visible = &job->info.visible;
        const int sw = ((int)visible->width + chroma) >> chroma, sh = ((int)visible->height + chroma) >> chroma;
        const uint8_t *from = in->planes[chroma] + (ptrdiff_t)(visible->y >> chroma) * in->stride + (visible->x >> chroma) * step;
        for (int j = 0; j < h; ++j) for (int i = 0; i < w; ++i) for (int c = 0; c < step; ++c) {
            uint8_t *to = out->planes[chroma] + (ptrdiff_t)j * out->stride + i * step + c;
            *to = i < x0 || j < y0 || i >= x0 + fw || j >= y0 + fh ? (chroma ? 128 : 16) :
                (uint8_t)test_level(test_sample(from + c, in->stride, step, sw, sh, i - x0, j - y0, fw, fh), chroma, job->info.range == BM_RANGE_FULL);
        }
    }
    /* The compositor's own blur: this stands in for a device, and what a real
     * one makes of a panel is compared with test_backdrop. */
    L2Blur blur = {0};
    const L2BlurPlane planes[3] = {{out->planes[0], out->stride, 1}, {out->planes[1], out->stride, 2}, {out->planes[1] + 1, out->stride, 2}};
    av_assert0(l2_blur_panels(&blur, planes, job->panel, p->panels) >= 0);
    av_free(blur.memory);
    for (int chroma = 0; chroma < 2; ++chroma) {
        const int w = out->width >> chroma, step = 1 + chroma;
        for (uint32_t n = 0; n < p->overlays; ++n) {
            const BmRect *r = &job->overlay[n];
            for (int j = r->y >> chroma; j < (int)(r->y + r->height) >> chroma; ++j)
                for (int i = r->x >> chroma; i < (int)(r->x + r->width) >> chroma; ++i) for (int c = 0; c < step; ++c) {
                    const size_t at = (size_t)j * w + i;
                    const int alpha = job->planes[chroma ? 4 : 1][at], add = job->planes[chroma ? 2 + c : 0][at];
                    uint8_t *to = out->planes[chroma] + (ptrdiff_t)j * out->stride + i * step + c;
                    if (alpha) *to = (uint8_t)FFMIN(255, (*to * (255 - alpha) + 127) / 255 + add);
                }
        }
    }
}
static void test_job_free(TestJob **job) {
    av_frame_free(&(*job)->source); av_frame_free(&(*job)->out);
    for (int n = 0; n < 5; ++n) av_free((*job)->planes[n]);
    av_freep(job);
}
static int test_gpu_faulty(uint32_t fault) {
    if (test_fault() != fault || test_l2_seen.composed < test_l2.fault_at) return 0;
    if (test_l2.once) test_l2.fault = TEST_GPU_FINE;
    return 1;
}
static int test_gpu_upload(L2Gpu *gpu, const BmRect *changed, uint32_t count) {
    TestJob *job = gpu->state;
    const uint8_t *planes[5] = {gpu->y, gpu->a, gpu->u, gpu->v, gpu->ac};
    if (test_gpu_faulty(TEST_GPU_UPLOAD_LOST)) return AVERROR_EXTERNAL;
    for (uint32_t n = 0; n < count; ++n) for (int plane = 0; plane < 5; ++plane) {
        const int half = plane > 1, width = gpu->width >> half;
        for (uint32_t j = changed[n].y >> half; j < (changed[n].y + changed[n].height) >> half; ++j)
            memcpy(job->planes[plane] + j * width + (changed[n].x >> half), planes[plane] + j * width + (changed[n].x >> half), changed[n].width >> half);
    }
    ++test_l2_seen.uploads;
    return 0;
}
static int test_gpu_compose(L2Gpu *gpu, const L2GpuPicture *picture, AVFrame *out) {
    TestJob *job = gpu->state;
    av_assert0(!job->source && picture->source->format == gpu->format && out->format == gpu->format);
    if (test_gpu_faulty(TEST_GPU_COMPOSE_LOST)) return AVERROR_EXTERNAL;
    if (test_gpu_faulty(TEST_GPU_COMPOSE_MEMORY)) return AVERROR(ENOMEM);
    if (test_gpu_faulty(TEST_GPU_SOURCE_REFUSED)) return AVERROR_DECODER_NOT_FOUND;
    job->picture = *picture; job->info = *picture->info;
    av_assert0(job->info.storage == gpu->storage && job->info.format == BM_PIXEL_NV12);
    av_assert0((int)job->info.width == ((TestTexture *)picture->source->data[0])->width);
    memcpy(job->overlay, picture->overlay, picture->overlays * sizeof(*job->overlay));
    test_l2_seen.panels = picture->panels;
    memcpy(job->panel, picture->panel, picture->panels * sizeof(*job->panel));
    job->source = av_frame_clone(picture->source); job->out = av_frame_clone(out);
    av_assert0(job->source && job->out);
    job->used = ((TestTexture *)out->data[0])->used;
    /* A backend that cannot sample decoder textures copies each one. */
    ++gpu->copied.count; gpu->copied.bytes += (uint64_t)job->info.width * job->info.height * 3 / 2;
    return 0;
}
static int test_gpu_finish(L2Gpu *gpu, AVFrame *out) {
    TestJob *job = gpu->state;
    av_assert0(job->source && job->out->data[0] == out->data[0]);
    if (test_gpu_faulty(TEST_GPU_FINISH_LOST)) return AVERROR_EXTERNAL;
    if (test_gpu_faulty(TEST_GPU_CANCELLED) || test_gpu_faulty(TEST_GPU_LATE)) {
        /* Its clock counts the waits, so a busy machine changes nothing. */
        for (int64_t waited = 0;; waited += 1000) {
            if (gpu->cancelled(gpu->opaque)) return AVERROR_EXIT;
            if (waited >= gpu->timeout_us) return AVERROR(ETIMEDOUT);
            /* Someone stops the output during the last wait there is. */
            if (test_fault() == TEST_GPU_CANCELLED && waited + 1000 >= gpu->timeout_us) *test_l2.cancel = 1;
            ++test_l2_seen.waits;
            av_usleep(1000);
        }
    }
    test_draw(job);
    av_frame_free(&job->source); av_frame_free(&job->out);
    ++test_l2_seen.composed;
    return 0;
}
static void test_gpu_release(L2Gpu *gpu) {
    TestJob *job = gpu->state;
    /* Only unfinished work still holds textures. */
    av_assert0(test_decoded == !!job->source && test_outputs == !!job->out);
    /* Submitted work outlives the backend, as a command buffer does. */
    if (test_fault() == TEST_GPU_LATE && job->source) { av_assert0(!test_late); test_late = job; }
    else test_job_free(&job);
    gpu->state = NULL;
}
static AVBufferRef *test_gpu_inputs(L2Gpu *gpu, int width, int height) {
    (void)gpu;
    if (test_fault() == TEST_GPU_NO_INPUTS) return NULL;
    ++test_l2_seen.pools;
    /* Larger than asked, as drivers align. */
    return test_pool(FFALIGN(width, 16) + 16, FFALIGN(height, 2) + 2, 0);
}
/* The GPU gets to its last picture after everything else is gone. */
static void test_gpu_complete_late(void) {
    if (!test_late) return;
    test_draw(test_late);
    test_job_free(&test_late);
}
#ifdef __APPLE__
static int test_metal_open(L2Gpu *gpu);
#endif
static int test_gpu_open(L2Gpu *gpu) {
#ifdef __APPLE__
    if (!test_l2.gpu) return test_metal_open(gpu); /* the real one */
#else
    if (!test_l2.gpu) { gpu->lacks = BM_L2_LACKS_BACKEND; return AVERROR(ENOSYS); }
#endif
    av_assert0(gpu->second < FFMAX(test_l2.adapters, 1));
    test_l2_seen.second = gpu->second; gpu->adapters = FFMAX(test_l2.adapters, 1);
    if (test_fault() == TEST_GPU_ABSENT) { gpu->vendor = 0x1414; gpu->lacks = BM_L2_LACKS_SHADERS; return AVERROR(ENOSYS); }
    test_gpu_complete_late(); /* at the latest before the next one opens */
    TestJob *job = av_mallocz(sizeof(*job));
    av_assert0(job);
    for (int n = 0; n < 5; ++n) av_assert0((job->planes[n] = av_mallocz((size_t)gpu->width * gpu->height)));
    gpu->format = AV_PIX_FMT_D3D11; gpu->storage = BM_FRAME_D3D11_TEXTURE; gpu->api = BM_L2_GPU_D3D11_WARP;
    gpu->vendor = 0x1414; gpu->adapter = 0x8c + gpu->second;
    gpu->device = av_buffer_allocz(1);
    gpu->outputs = test_pool(gpu->width, gpu->height, 1);
    av_assert0(gpu->device);
    gpu->timeout_us = 20000;
    gpu->state = job;
    gpu->inputs = test_gpu_inputs;
    gpu->upload = test_gpu_upload; gpu->compose = test_gpu_compose; gpu->finish = test_gpu_finish; gpu->release = test_gpu_release;
    ++test_l2_seen.gpu_opened;
    return 0;
}

/* A decoder that was given the device answers with textures. */
static const AVCodecHWConfig *test_hw_config(const AVCodec *codec, int index) {
    static const AVCodecHWConfig config = {.pix_fmt = AV_PIX_FMT_D3D11, .methods = AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX, .device_type = AV_HWDEVICE_TYPE_D3D11VA};
    if (!test_l2.gpu) return avcodec_get_hw_config(codec, index);
    return index || test_fault() == TEST_GPU_NO_DECODER ? NULL : &config;
}
static void test_decoded_free(void *opaque, uint8_t *data) {
    AVBufferRef *texture = opaque;
    (void)data;
    --test_decoded;
    av_buffer_unref(&texture);
}
static int test_receive_frame(AVCodecContext *c, AVFrame *f) {
    int ret = avcodec_receive_frame(c, f);
    if (ret < 0 || !test_l2.gpu || !c->hw_device_ctx || (test_fault() == TEST_GPU_SOFTWARE_DECODER && test_l2_seen.decoded >= test_l2.decoded_at)) return ret;
    const int crop = (int)test_l2.crop, width = f->width, height = f->height;
    /* Surfaces hold whole macroblocks; the rest stays the texture's fill. */
    AVBufferRef *ref = test_texture(FFALIGN(width + crop, 16), FFALIGN(height + crop, 16) + 16, 0);
    TestTexture *t = (TestTexture *)ref->data;
    for (int j = 0; j < height; ++j) memcpy(t->planes[0] + (j + crop) * t->stride + crop, f->data[0] + j * f->linesize[0], width);
    for (int j = 0; j < (height + 1) / 2; ++j) for (int i = 0; i < (width + 1) / 2; ++i) for (int n = 0; n < 2; ++n)
        t->planes[1][(j + crop / 2) * t->stride + crop + 2 * i + n] = f->data[1 + n][j * f->linesize[1 + n] + i];
    AVFrame *texture = av_frame_alloc();
    av_assert0(texture && !av_frame_copy_props(texture, f));
    texture->format = AV_PIX_FMT_D3D11; texture->width = width + crop; texture->height = height + crop;
    texture->crop_left = texture->crop_top = (size_t)crop;
    texture->data[0] = ref->data;
    texture->buf[0] = av_buffer_create(ref->data, sizeof(*t), test_decoded_free, ref, 0);
    texture->hw_frames_ctx = av_buffer_allocz(sizeof(AVHWFramesContext));
    av_assert0(texture->buf[0] && texture->hw_frames_ctx);
    AVHWFramesContext *pool = (AVHWFramesContext *)texture->hw_frames_ctx->data;
    pool->width = t->width; pool->height = t->height;
    pool->sw_format = test_fault() == TEST_GPU_DEEP_DECODER ? AV_PIX_FMT_P010 : AV_PIX_FMT_NV12;
    ++test_decoded; ++test_l2_seen.decoded;
    av_frame_unref(f); av_frame_move_ref(f, texture); av_frame_free(&texture);
    return 0;
}
#define L2_GPU_OPEN test_gpu_open
