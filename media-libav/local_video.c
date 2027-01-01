// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Included only by probe.c. Local discovery uses a bounded, caller-owned
 * slice. It shares the metadata schema, never the network-song profiles. */
#include <libavutil/display.h>
#include <libavutil/pixdesc.h>
#include <libavutil/avstring.h>
#include <math.h>

#define LV_BUFFER (64 * 1024)

typedef struct {
    const BmVideoInput *request;
    void *opaque;
    BmVideoRead read_at;
    int64_t pos, length;
    int failed;
} LvReader;

typedef struct {
    LvReader reader;
    AVFormatContext *format;
    AVIOContext *io;
    int denied_open;
    const char *container;
} LvSource;

static int lv_cancel(void *opaque) {
    const BmVideoInput *q = opaque;
    return q->cancelled(q->opaque) != 0;
}

static int lv_read(void *opaque, uint8_t *dst, int size) {
    LvReader *r = opaque;
    if (lv_cancel((void *)r->request)) return AVERROR_EXIT;
    if (r->pos == r->length) return AVERROR_EOF;
    int wanted = (int)FFMIN(size, r->length - r->pos);
    int n = r->read_at(r->opaque, r->pos, dst, (uint32_t)wanted);
    if (n <= 0 || n > wanted) {
        r->failed = 1;
        return AVERROR(EIO);
    }
    r->pos += n;
    return n;
}

static int64_t lv_position(int64_t pos, int64_t length, int64_t off, int whence, int64_t limit) {
    whence &= ~AVSEEK_FORCE;
    if (whence == AVSEEK_SIZE) return length;
    int64_t base = whence == SEEK_SET ? 0 : whence == SEEK_CUR ? pos :
                   whence == SEEK_END ? length : -1;
    if (base < 0 || off < -base || off > limit - base) return AVERROR(EINVAL);
    return base + off;
}

static int64_t lv_seek(void *opaque, int64_t off, int whence) {
    LvReader *r = opaque;
    if (lv_cancel((void *)r->request)) return AVERROR_EXIT;
    int64_t next = lv_position(r->pos, r->length, off, whence, r->length);
    if (next >= 0 && !(whence & AVSEEK_SIZE)) r->pos = next;
    return next;
}

static AVIOContext *lv_reader(LvReader *reader) {
    uint8_t *buf = av_malloc(LV_BUFFER);
    if (!buf) return NULL;
    AVIOContext *io = avio_alloc_context(buf, LV_BUFFER, 0, reader, lv_read, NULL, lv_seek);
    if (!io) av_free(buf);
    return io;
}

static void lv_free_io(AVIOContext **io) {
    if (*io) av_freep(&(*io)->buffer);
    avio_context_free(io);
}

static int lv_deny(AVFormatContext *s, AVIOContext **pb, const char *url,
                   int flags, AVDictionary **options) {
    (void)pb; (void)url; (void)flags; (void)options;
    ((LvSource *)s->opaque)->denied_open = 1;
    return AVERROR(EACCES);
}

static void lv_close(LvSource *s) {
    avformat_close_input(&s->format);
    lv_free_io(&s->io);
}

static uint32_t lv_status(LvSource *s, uint32_t status) {
    if (lv_cancel((void *)s->reader.request)) return BM_CANCELLED;
    if (s->denied_open) return BM_CONTRACT;
    if (s->reader.failed || (s->io && s->io->error < 0 && s->io->error != AVERROR_EOF))
        return BM_IO;
    return status;
}

static int lv_available(void) {
    return compatible() && swresample_version() == LIBSWRESAMPLE_VERSION_INT &&
           !strcmp(swresample_configuration(), BM_BUILD_CONFIG) &&
           av_find_input_format("mov") && av_find_input_format("matroska") &&
           av_find_input_format("flv") && av_guess_format("mp4", NULL, NULL) &&
           avcodec_find_encoder(AV_CODEC_ID_AAC);
}

uint32_t bm_video_info_v1(uint32_t size, BmVideoInfo *info) {
    if (!info || size != sizeof(*info) || !lv_available()) return BM_UNAVAILABLE;
    *info = (BmVideoInfo){2, sizeof(BmVideoInput), sizeof(BmVideoMetadata),
                          sizeof(BmVideoOutput), sizeof(BmVideoSummary), sizeof(BmVideoFrame)};
    return BM_OK;
}

static int lv_valid(const BmVideoInput *q) {
    return q && q->length > 0 && q->read_at && q->cancelled && q->packet;
}

/* Matroska and WebM share a demuxer. Inspect the bounded EBML header's
 * DocType, not a filename or a substring in arbitrary packet data. A known
 * Segment size also catches a cut file even when the demuxer reports EOF. */
static int lv_vint(AVIOContext *io, int id, uint64_t *value) {
    unsigned first = avio_r8(io);
    if (!first) return 0;
    unsigned mask = 128;
    int width = 1;
    while (!(first & mask)) { mask >>= 1; width++; }
    if (id && width > 4) return 0;
    uint64_t result = id ? first : first & (mask - 1);
    for (int i = 1; i < width; ++i) result = (result << 8) | avio_r8(io);
    if (io->eof_reached || io->error) return 0;
    *value = !id && result == (UINT64_C(1) << (7 * width)) - 1 ? UINT64_MAX : result;
    return 1;
}

static uint32_t lv_ebml(AVIOContext *io, int64_t length) {
    uint64_t size, id;
    if (avio_rb32(io) != 0x1a45dfa3 || !lv_vint(io, 0, &size) || size > 65536)
        return BM_INVALID_MEDIA;
    int64_t end = avio_tell(io) + (int64_t)size;
    int found = 0;
    while (avio_tell(io) < end) {
        if (!lv_vint(io, 1, &id) || !lv_vint(io, 0, &size) || avio_tell(io) > end ||
            size > (uint64_t)(end - avio_tell(io))) return BM_INVALID_MEDIA;
        if (id == 0x4282) {
            uint8_t type[8];
            if (found || size != sizeof(type) || avio_read(io, type, 8) != 8 ||
                memcmp(type, "matroska", 8)) return BM_UNSUPPORTED_FORMAT;
            found = 1;
        } else if (avio_skip(io, (int64_t)size) < 0) return BM_INVALID_MEDIA;
    }
    if (!found) return BM_UNSUPPORTED_FORMAT;
    /* A Void may precede the Segment. Never walk the whole file here. */
    for (int i = 0; i < 16; ++i) {
        if (!lv_vint(io, 1, &id) || !lv_vint(io, 0, &size)) return BM_INVALID_MEDIA;
        if (size != UINT64_MAX && size > (uint64_t)(length - avio_tell(io)))
            return BM_INVALID_MEDIA;
        if (id == 0x18538067) return BM_OK;
        if (id != 0xec || size > 65536 || avio_skip(io, (int64_t)size) < 0)
            return BM_UNSUPPORTED_LAYOUT;
    }
    return BM_UNSUPPORTED_LAYOUT;
}

static uint32_t lv_open(LvSource *s, const BmVideoInput *q) {
    s->reader = (LvReader){q, q->opaque, q->read_at, 0, q->length, 0};
    if (lv_cancel((void *)q)) return BM_CANCELLED;
    if (!lv_available()) return BM_UNAVAILABLE;
    s->io = lv_reader(&s->reader);
    if (!s->io) return BM_BACKEND_FAILURE;
    const AVInputFormat *format = NULL;
    int ret = av_probe_input_buffer2(s->io, &format, "", NULL, 0, LV_BUFFER);
    if (ret < 0) return error_status(ret);
    int mov = format == av_find_input_format("mov");
    if (format == av_find_input_format("matroska")) {
        s->container = "matroska";
        uint32_t status = lv_ebml(s->io, q->length);
        if (status) return status;
        if (avio_seek(s->io, 0, SEEK_SET) < 0) return BM_IO;
    } else if (mov) s->container = "mp4";
    else if (format == av_find_input_format("flv")) s->container = "flv";
    else return BM_UNSUPPORTED_FORMAT;

    AVFormatContext *f = s->format = avformat_alloc_context();
    if (!f) return BM_BACKEND_FAILURE;
    f->pb = s->io;
    f->flags |= AVFMT_FLAG_CUSTOM_IO;
    f->opaque = s;
    f->io_open = lv_deny;
    f->interrupt_callback = (AVIOInterruptCB){lv_cancel, (void *)q};
    f->max_streams = BM_STREAMS;
    f->probesize = 4 * 1024 * 1024;
    /* A late first picture must still supply its pixel format and reorder
     * depth. Keep the byte cap in force during a sparse audio lead-in. */
    f->max_analyze_duration = 10000000;
    f->max_probe_packets = 512;
    f->skip_estimate_duration_from_pts = 1;
    AVDictionary *opts = NULL;
    if (av_opt_set(f, "protocol_whitelist", "", 0) < 0 ||
        av_opt_set(f, "format_whitelist", "mov,flv,matroska", 0) < 0 ||
        (mov && (av_dict_set(&opts, "enable_drefs", "0", 0) < 0 ||
                 av_dict_set(&opts, "use_absolute_path", "0", 0) < 0))) {
        av_dict_free(&opts);
        return BM_BACKEND_FAILURE;
    }
    ret = avformat_open_input(&s->format, "", format, &opts);
    int unused = av_dict_count(opts);
    av_dict_free(&opts);
    if (ret < 0) return error_status(ret);
    if (unused) return BM_UNAVAILABLE;
    if (mov) {
        const AVDictionaryEntry *brand = av_dict_get(f->metadata, "major_brand", NULL, 0);
        if (!brand || !strcmp(brand->value, "qt  ")) s->container = "mov";
        else if (!strncmp(brand->value, "3g", 2) || !strncmp(brand->value, "mjp", 3))
            return BM_UNSUPPORTED_FORMAT;
    }
    ret = avformat_find_stream_info(f, NULL);
    if (ret < 0) return error_status(ret);
    if (!f->nb_streams || f->nb_streams > BM_STREAMS) return BM_INVALID_MEDIA;
    return lv_status(s, BM_OK);
}

static int lv_picture(const AVStream *st) {
    return st->codecpar->codec_type == AVMEDIA_TYPE_VIDEO &&
           !(st->disposition & AV_DISPOSITION_ATTACHED_PIC);
}

static int lv_rotation(const AVCodecParameters *p) {
    const AVPacketSideData *matrix = av_packet_side_data_get(
        p->coded_side_data, p->nb_coded_side_data, AV_PKT_DATA_DISPLAYMATRIX);
    if (!matrix || matrix->size < 9 * sizeof(int32_t)) return 0;
    double angle = av_display_rotation_get((const int32_t *)matrix->data);
    return isfinite(angle) ? (int)round(angle) : 0;
}

/* Demuxers without a local decoder may still supply hvcC/av1C. */
static int lv_depth(const AVCodecParameters *p) {
    const AVPixFmtDescriptor *d = av_pix_fmt_desc_get((enum AVPixelFormat)p->format);
    if (d && d->nb_components) return d->comp[0].depth;
    if (p->bits_per_raw_sample > 0) return p->bits_per_raw_sample;
    if (p->codec_id == AV_CODEC_ID_HEVC && p->extradata_size >= 23 && p->extradata[0] == 1)
        return 8 + (p->extradata[17] & 7);
    if (p->codec_id == AV_CODEC_ID_AV1 && p->extradata_size >= 4 && p->extradata[0] == 0x81)
        return (p->extradata[2] & 0x40) ? ((p->extradata[2] & 0x20) ? 12 : 10) : 8;
    return 0;
}

static void lv_tag(BmText *dst, const AVStream *st, const char *key) {
    const AVDictionaryEntry *tag = av_dict_get(st->metadata, key, NULL, 0);
    if (!tag) return;
    size_t n = av_strnlen(tag->value, BM_TEXT + 1);
    if (n > BM_TEXT) {
        n = BM_TEXT;
        while (n && ((unsigned char)tag->value[n] & 0xc0) == 0x80) n--;
    }
    memcpy(dst->bytes, tag->value, n);
    dst->len = (uint32_t)n;
}

#include "local_video_start.c"

uint32_t bm_video_probe_v1(const BmVideoInput *q, BmVideoMetadata *out) {
    if (!lv_valid(q) || !out) return BM_INVALID_REQUEST;
    memset(out, 0, sizeof(*out));
    LvSource source = {0};
    uint32_t status = lv_open(&source, q);
    if (!status) {
        const AVFormatContext *f = source.format;
        BmResult *r = &out->metadata;
        r->inspection_level = 1;
        COPY(r->container, source.container);
        r->stream_count = f->nb_streams;
        if (f->duration != AV_NOPTS_VALUE && f->duration >= 0) {
            r->present |= BM_DURATION; r->duration_us = f->duration;
        }
        if (f->start_time != AV_NOPTS_VALUE) {
            r->present |= BM_START; r->start_time_us = f->start_time;
        }
        for (uint32_t i = 0; i < f->nb_streams; i++) {
            const AVStream *st = f->streams[i];
            BmStream *stream = &r->streams[i];
            if (!describe_stream(st, stream)) { status = BM_BACKEND_FAILURE; break; }
            BmVideoTags *tags = &out->tags[i];
            tags->is_default = !!(st->disposition & AV_DISPOSITION_DEFAULT);
            tags->attached_picture = !!(st->disposition & AV_DISPOSITION_ATTACHED_PIC);
            if (stream->media_type == 1) {
                tags->rotation_deg = lv_rotation(st->codecpar);
                const char *format = av_get_pix_fmt_name((enum AVPixelFormat)st->codecpar->format);
                if (format && !COPY(tags->pixel_format, format)) { status = BM_BACKEND_FAILURE; break; }
                int depth = lv_depth(st->codecpar);
                if (depth > 0) { stream->present |= BM_RAW_BITS; stream->raw_bit_depth = depth; }
            }
            if (stream->media_type == 2) {
                lv_tag(&tags->title, st, "title");
                /* MOV writers often store a track name only in hdlr. Do not
                 * surface the muxer's generic name as an authored title. */
                if (!tags->title.len && (f->iformat == av_find_input_format("mov"))) {
                    const AVDictionaryEntry *name = av_dict_get(st->metadata, "handler_name", NULL, 0);
                    if (name && strcmp(name->value, "SoundHandler"))
                        lv_tag(&tags->title, st, "handler_name");
                }
                lv_tag(&tags->language, st, "language");
            }
        }
    }
    if (!status) status = lv_measure(&source, out);
    status = lv_status(&source, status);
    lv_close(&source);
    return status;
}

#include "local_video_split.c"
#include "local_video_frame.c"
