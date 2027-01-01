// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Midpoint in presentation order. Included by local_video.c.
 * Mobile builds have no swscale or JPEG encoder. Return only tightly packed
 * RGB pixels; the host encodes a fresh, size-limited JPEG. */
#define LV_FRAME_LIMIT 300

typedef struct {
    int64_t start, end, target, pts, next;
    AVFrame *best;
    BmVideoFrame key;
    int finished, packets, frames, over_budget, limit;
} LvMiddle;

/* This is a thumbnail budget, never a playback or remux gate. Codecpar
 * can omit the active SPS and reference count, or change after a seek.
 * Recheck the actual format before giving the decoder a picture buffer.
 * Reserve at least four references plus current, reordered, retained
 * midpoint and scratch pictures. Estimate aligned planes, including 10 bit. */
static int lv_frame_fits(int width, int height, enum AVPixelFormat format,
                         int refs, int mobile) {
    if (width <= 0 || height <= 0 || FFMAX(width, height) > (mobile ? 4096 : 8192) ||
        FFMIN(width, height) > (mobile ? 2160 : 4320)) return 0;
    if (format == AV_PIX_FMT_NONE) return 1; /* check at allocation */
    int bytes = av_image_get_buffer_size(format, width, height, 64);
    int64_t limit = (mobile ? 256 : 512) * INT64_C(1024) * 1024;
    return bytes > 0 && (int64_t)FFMAX(refs, 4) + 4 <= limit / bytes;
}

static int lv_frame_buffer(AVCodecContext *d, AVFrame *f, int flags) {
    LvMiddle *mid = d->opaque;
    if (mid->over_budget || f->format == AV_PIX_FMT_NONE ||
        !lv_frame_fits(f->width, f->height, (enum AVPixelFormat)f->format,
                       FFMAX(d->refs, d->has_b_frames), BM_MOBILE_HOST)) {
        mid->over_budget = 1;
        return AVERROR(ENOMEM);
    }
    return avcodec_default_get_buffer2(d, f, flags);
}

static void lv_frame_budget(AVCodecContext *d, LvMiddle *mid) {
    d->opaque = mid;
    d->max_pixels = BM_MOBILE_HOST ? 4096 * 2160 : 8192 * 4320;
    d->get_buffer2 = lv_frame_buffer;
    d->thread_count = 1;
}

static int lv_span(LvSource *s, AVStream *st, AVPacket *p, LvMiddle *mid) {
    AVRational base = st->time_base;
    if (s->format->iformat == av_find_input_format("mov") &&
        lv_time(st->start_time, base) && st->duration > 0 && lv_time(st->duration, base)) {
        mid->start = st->start_time;
        mid->end = st->start_time + st->duration;
    } else {
        /* Container duration may include a longer audio/subtitle track.
         * Count no frames and store no packet array, even for VFR sources. */
        int64_t last = INT64_MIN, length = 0;
        mid->start = INT64_MAX;
        for (;;) {
            if (lv_cancel((void *)s->reader.request)) return 0;
            int ret = av_read_frame(s->format, p);
            if (ret == AVERROR_EOF) break;
            if (ret < 0) return 0;
            s->reader.request->packet(s->reader.request->opaque);
            if (p->stream_index == st->index) {
                if (!lv_time(p->pts, base) || p->flags & AV_PKT_FLAG_CORRUPT) return 0;
                mid->start = FFMIN(mid->start, p->pts);
                if (p->pts > last) { last = p->pts; length = p->duration; }
            }
            av_packet_unref(p);
        }
        if (last == INT64_MIN || length <= 0 || !lv_time(length, base)) return 0;
        mid->end = last + length;
    }
    if (mid->end <= mid->start || !lv_time(mid->end, base)) return 0;
    mid->target = mid->start + (mid->end - mid->start) / 2;
    mid->pts = AV_NOPTS_VALUE;
    return av_seek_frame(s->format, st->index, mid->target, AVSEEK_FLAG_BACKWARD) >= 0;
}

static int lv_rgb(const AVFrame *f, const AVStream *st, int rotation, BmVideoFrame *out);

/* A long GOP may exhaust the packet budget before the midpoint. Save
 * only a visible key picture in the caller's small RGB buffer, with its
 * actual presentation interval. No extra full-size frame. */
static void lv_remember_key(LvMiddle *mid, const AVStream *st, int64_t next) {
    if ((mid->best->flags & AV_FRAME_FLAG_KEY) && mid->pts >= mid->start &&
        lv_rgb(mid->best, st, lv_rotation(st->codecpar), &mid->key)) {
        mid->key.pts_us = av_rescale_q(mid->pts, st->time_base, AV_TIME_BASE_Q);
        mid->key.end_us = av_rescale_q(next, st->time_base, AV_TIME_BASE_Q);
    }
}

static int lv_decode_picture(LvSource *s, const AVStream *st, AVCodecContext *decoder,
                             AVFrame *frame, const AVPacket *packet, LvMiddle *mid) {
    if (packet && ++mid->packets > LV_FRAME_LIMIT) { mid->limit = 1; return 0; }
    if (avcodec_send_packet(decoder, packet) < 0 || mid->over_budget) return 0;
    for (;;) {
        if (lv_cancel((void *)s->reader.request)) return 0;
        if (mid->frames >= LV_FRAME_LIMIT) { mid->limit = 1; return 0; }
        int ret = avcodec_receive_frame(decoder, frame);
        if (mid->over_budget) return 0;
        if (ret == AVERROR_EOF && !packet) {
            mid->next = mid->end;
            mid->finished = 1;
            return 1;
        }
        if (ret == AVERROR(EAGAIN) && packet) return 1;
        if (ret < 0 || frame->decode_error_flags || (frame->flags & AV_FRAME_FLAG_CORRUPT))
            return 0;
        mid->frames++;
        int64_t pts = frame->best_effort_timestamp;
        if (pts == AV_NOPTS_VALUE || pts <= mid->pts) return 0;
        if (pts > mid->target) {
            mid->next = FFMIN(pts, mid->end);
            mid->finished = 1;
            return 1;
        }
        lv_remember_key(mid, st, pts);
        mid->pts = pts;
        av_frame_unref(mid->best);
        av_frame_move_ref(mid->best, frame);
    }
}

static int lv_component(const AVFrame *f, const AVPixFmtDescriptor *fmt,
                        int component, int x, int y) {
    const AVComponentDescriptor *c = &fmt->comp[component];
    if (component) { x >>= fmt->log2_chroma_w; y >>= fmt->log2_chroma_h; }
    const uint8_t *v = f->data[c->plane] + (ptrdiff_t)y * f->linesize[c->plane] +
                       x * c->step + c->offset;
    return c->depth == 8 ? v[0] : (AV_RL16(v) >> (c->shift + c->depth - 8));
}

static int lv_rgb(const AVFrame *f, const AVStream *st, int rotation, BmVideoFrame *out) {
    const AVPixFmtDescriptor *fmt = av_pix_fmt_desc_get((enum AVPixelFormat)f->format);
    if (!fmt || fmt->nb_components != 3 || !(fmt->flags & AV_PIX_FMT_FLAG_PLANAR) ||
        (fmt->flags & (AV_PIX_FMT_FLAG_RGB | AV_PIX_FMT_FLAG_BE | AV_PIX_FMT_FLAG_HWACCEL |
                       AV_PIX_FMT_FLAG_FLOAT | AV_PIX_FMT_FLAG_BITSTREAM)) ||
        f->width <= 0 || f->height <= 0 || f->width > 16384 || f->height > 16384 ||
        rotation % 90) return 0;
    for (int i = 0; i < 3; ++i) {
        const AVComponentDescriptor *c = &fmt->comp[i];
        if (c->depth < 8 || c->depth > 16 || c->shift + c->depth > 16 ||
            !f->data[c->plane]) return 0;
    }
    AVRational sar = f->sample_aspect_ratio;
    if (sar.num <= 0 || sar.den <= 0) sar = st->sample_aspect_ratio;
    double aspect = (double)f->width / f->height;
    if (sar.num > 0 && sar.den > 0) aspect *= av_q2d(sar);
    if (!(aspect > 0.0) || !isfinite(aspect)) return 0;
    int edge = FFMIN(320, FFMAX(f->width, f->height));
    int w = aspect >= 1 ? edge : FFMAX(1, (int)round(edge * aspect));
    int h = aspect <= 1 ? edge : FFMAX(1, (int)round(edge / aspect));
    int angle = (rotation + 360) % 360;
    int width = angle % 180 ? h : w;
    int height = angle % 180 ? w : h;
    int full = f->color_range == AVCOL_RANGE_JPEG;
    int hd = f->colorspace == AVCOL_SPC_BT709;
    for (int y = 0; y < height; ++y) for (int x = 0; x < width; ++x) {
        /* av_display_rotation_get reports counterclockwise degrees. */
        int u = angle == 90 ? w - y - 1 : angle == 180 ? w - x - 1 : angle == 270 ? y : x;
        int v = angle == 90 ? x : angle == 180 ? h - y - 1 : angle == 270 ? h - x - 1 : y;
        int sx = (2 * u + 1) * f->width / (2 * w);
        int sy = (2 * v + 1) * f->height / (2 * h);
        int luma = lv_component(f, fmt, 0, sx, sy);
        int cb = lv_component(f, fmt, 1, sx, sy) - 128;
        int cr = lv_component(f, fmt, 2, sx, sy) - 128;
        int l = (full ? 256 * luma : 298 * (luma - 16)) + 128;
        uint8_t *rgb = out->rgb + 3 * (y * width + x);
        rgb[0] = av_clip_uint8((l + (hd ? (full ? 403 : 459) : (full ? 359 : 409)) * cr) >> 8);
        rgb[1] = av_clip_uint8((l - (hd ? (full ? 48 : 55) : (full ? 88 : 100)) * cb
                                  - (hd ? (full ? 120 : 136) : (full ? 183 : 208)) * cr) >> 8);
        rgb[2] = av_clip_uint8((l + (hd ? (full ? 475 : 541) : (full ? 454 : 516)) * cb) >> 8);
    }
    out->width = width;
    out->height = height;
    return 1;
}

uint32_t bm_video_frame_v1(const BmVideoInput *q, uint32_t video, BmVideoFrame *out) {
    if (!lv_valid(q) || !out || !out->rgb || out->capacity < 320 * 320 * 3)
        return BM_INVALID_REQUEST;
    out->width = out->height = 0;
    out->pts_us = out->end_us = 0;
    LvSource source = {0};
    LvMiddle mid = {0};
    mid.key = *out;
    AVCodecContext *decoder = NULL;
    AVPacket *packet = NULL;
    AVFrame *frame = NULL;
    uint32_t status = lv_open(&source, q);
    if (status) goto done;
    if (video >= source.format->nb_streams || !lv_picture(source.format->streams[video])) {
        status = BM_INVALID_REQUEST;
        goto done;
    }
    AVStream *st = source.format->streams[video];
    if (!lv_frame_fits(st->codecpar->width, st->codecpar->height,
                       (enum AVPixelFormat)st->codecpar->format, st->codecpar->video_delay,
                       BM_MOBILE_HOST)) goto done;
    const AVCodec *codec = avcodec_find_decoder(st->codecpar->codec_id);
    if (!codec) goto done;
    decoder = avcodec_alloc_context3(codec);
    packet = av_packet_alloc();
    frame = av_frame_alloc();
    mid.best = av_frame_alloc();
    if (!decoder || !packet || !frame || !mid.best) { status = BM_BACKEND_FAILURE; goto done; }
    if (avcodec_parameters_to_context(decoder, st->codecpar) < 0) goto done;
    decoder->pkt_timebase = st->time_base;
    lv_frame_budget(decoder, &mid);
    decoder->err_recognition = AV_EF_BITSTREAM | AV_EF_BUFFER | AV_EF_EXPLODE;
    if (avcodec_open2(decoder, codec, NULL) < 0 || !lv_span(&source, st, packet, &mid)) goto done;
    while (!mid.finished) {
        if (lv_cancel((void *)q)) goto done;
        int ret = av_read_frame(source.format, packet);
        if (ret == AVERROR_EOF) {
            if (!lv_decode_picture(&source, st, decoder, frame, NULL, &mid)) goto done;
            break;
        }
        if (ret < 0) goto done;
        q->packet(q->opaque);
        if (packet->stream_index == (int)video && ((packet->flags & AV_PKT_FLAG_CORRUPT) ||
            !lv_decode_picture(&source, st, decoder, frame, packet, &mid))) goto done;
        av_packet_unref(packet);
    }
    if (mid.pts >= mid.start && mid.pts <= mid.target && mid.next > mid.target &&
        lv_rgb(mid.best, st, lv_rotation(st->codecpar), out)) {
        out->pts_us = av_rescale_q(mid.pts, st->time_base, AV_TIME_BASE_Q);
        out->end_us = av_rescale_q(mid.next, st->time_base, AV_TIME_BASE_Q);
    }
done:
    status = lv_status(&source, status);
    if (status == BM_OK && mid.limit && mid.key.pts_us < mid.key.end_us) *out = mid.key;
    av_frame_free(&mid.best);
    av_frame_free(&frame);
    av_packet_free(&packet);
    avcodec_free_context(&decoder);
    lv_close(&source);
    return status;
}
