/* Test-only stand-ins for the L2 components this machine cannot run. The
 * system's "h264_mf" becomes an I_PCM H.264 writer: every picture is an IDR
 * picture that carries its samples unchanged, so the bytes of two runs are
 * equal exactly when their pictures are. This is evidence about the choice
 * and handling of an encoder, not about any real one. */
#include <libavcodec/avcodec.h>
#include <libavutil/avassert.h>
#include <libavutil/dict.h>
#include <libavutil/time.h>

/* What an opened stand-in was asked for. */
#define TEST_L2_HARDWARE_NV12 1u
#define TEST_L2_HARDWARE_I420 2u
#define TEST_L2_SOFTWARE_I420 4u
typedef struct {
    uint32_t encoders; /* TEST_L2_* that open; 0 leaves the real registry alone */
    uint32_t sps;      /* 0xPPLL they write, 0: High 4.0 */
    uint32_t delay;    /* pictures kept inside before the first packet */
} TestL2;
typedef struct {
    uint32_t tried, order[8]; /* every open, as TEST_L2_* */
    uint32_t opened;          /* the last one that succeeded */
    uint32_t pictures;
} TestL2Seen;
static TestL2 test_l2;
static TestL2Seen test_l2_seen;

typedef struct {
    AVPacket *queue[64];
    unsigned head, tail;
    int draining;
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
    const uint32_t kind = !hardware ? TEST_L2_SOFTWARE_I420 :
        c->pix_fmt == AV_PIX_FMT_NV12 ? TEST_L2_HARDWARE_NV12 : TEST_L2_HARDWARE_I420;
    av_assert0(hardware || c->pix_fmt == AV_PIX_FMT_YUV420P);
    if (test_l2_seen.tried < 8) test_l2_seen.order[test_l2_seen.tried] = kind;
    ++test_l2_seen.tried;
    if (!(test_l2.encoders & kind)) return AVERROR_EXTERNAL; /* "format negotiation failed" */
    test_l2_seen.opened = kind;
    e->sps = test_l2.sps ? test_l2.sps : 100u << 8 | 40;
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
static uint8_t *test_parameter_sets(uint8_t *out, TestBits *b, uint32_t sps, int width, int height) {
    const int mw = (width + 15) / 16, mh = (height + 15) / 16;
    test_put(b, sps >> 8, 8); test_put(b, 0, 8); test_put(b, sps & 255, 8);
    test_ue(b, 0);
    if (sps >> 8 == 100) { test_ue(b, 1); test_ue(b, 0); test_ue(b, 0); test_put(b, 0, 2); }
    test_ue(b, 0); test_ue(b, 2); test_ue(b, 0); test_put(b, 0, 1);
    test_ue(b, mw - 1); test_ue(b, mh - 1);
    test_put(b, 3, 2); /* frame macroblocks, direct 8x8 */
    test_put(b, 1, 1); test_ue(b, 0); test_ue(b, (mw * 16 - width) / 2); test_ue(b, 0); test_ue(b, (mh * 16 - height) / 2);
    test_put(b, 0, 1);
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
    uint8_t *out = test_parameter_sets(p->data, &b, sps, f->width, f->height);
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
static int test_send_frame(AVCodecContext *c, const AVFrame *f) {
    TestEncoder *e = test_encoder_of(c);
    if (!e) return avcodec_send_frame(c, f);
    if (e->draining) return AVERROR_EOF;
    if (!f) { e->draining = 1; return 0; }
    if (e->tail - e->head > test_l2.delay || e->tail - e->head == 64) return AVERROR(EAGAIN);
    av_assert0(f->format == c->pix_fmt && f->width == c->width && f->height == c->height);
    /* Media Foundation copies a system-memory picture while it takes it. */
    e->queue[e->tail++ % 64] = test_encode(e->sps, e->pictures++, f);
    ++test_l2_seen.pictures;
    return 0;
}
static int test_receive_packet(AVCodecContext *c, AVPacket *p) {
    TestEncoder *e = test_encoder_of(c);
    if (!e) return avcodec_receive_packet(c, p);
    if (e->head == e->tail) return e->draining ? AVERROR_EOF : AVERROR(EAGAIN);
    if (!e->draining && e->tail - e->head <= test_l2.delay) return AVERROR(EAGAIN);
    AVPacket **next = &e->queue[e->head++ % 64];
    av_packet_unref(p); av_packet_move_ref(p, *next); av_packet_free(next);
    return 0;
}
