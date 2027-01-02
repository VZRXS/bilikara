// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Included by local_video.c. Measure just the first packets of the requested
 * streams. The caller chooses the common origin, padding and fallback. Never
 * buffer media until the last stream arrives, or use a container duration as
 * an assumed first sample. */
#define LV_CUT_SECONDS 30

static int lv_time(int64_t ticks, AVRational base) {
    if (base.num <= 0 || base.den <= 0 || ticks == AV_NOPTS_VALUE) return 0;
    int64_t us = av_rescale_q(ticks, base, AV_TIME_BASE_Q);
    /* Also leave arithmetic headroom for rescaling, priming and lookahead. */
    return us >= -INT64_C(604800000000) && us <= INT64_C(604800000000) &&
           ticks >= INT64_MIN / 4 && ticks <= INT64_MAX / 4;
}

/* A silent LC access unit can be reused with the same standard rate,
 * channel configuration and 1024-sample block. Never prepend raw FLAC
 * frames to an intact stream: the block/sample index is part of the
 * CRC-protected packet, and the STREAMINFO digest covers the original PCM. */
static int lv_fixed_lc(const AVCodecParameters *p) {
    static const int rates[] = {96000, 88200, 64000, 48000, 44100, 32000,
                                24000, 22050, 16000, 12000, 11025, 8000, 7350};
    if (p->codec_id != AV_CODEC_ID_AAC || p->profile != AV_PROFILE_AAC_LOW ||
        p->frame_size != 1024 || !p->extradata || p->extradata_size < 2) return 0;
    unsigned asc = AV_RB16(p->extradata);
    unsigned index = (asc >> 7) & 15, channels = (asc >> 3) & 15;
    return (asc >> 11) == 2 && !(asc & 7) && index < FF_ARRAY_ELEMS(rates) &&
           rates[index] == p->sample_rate && channels > 0 && channels <= 7 &&
           (channels == 7 ? 8 : (int)channels) == p->ch_layout.nb_channels;
}

static int lv_aac_silence(const AVCodecParameters *p, uint32_t skip, int matroska) {
    /* A packet trim may discard audible samples. mov.c also puts the
     * edit's media_time into initial_padding. Only Matroska CodecDelay
     * identifies this as decoder delay rather than a media edit, and only as
     * far as an encoder can have one: a cut MP4 that was put into Matroska
     * carries its edit there as well. */
    if (skip && (!matroska || (int64_t)skip != p->initial_padding || skip > 4 * 1024)) return 0;
    return lv_fixed_lc(p) && p->ch_layout.nb_channels <= 2;
}

static uint32_t lv_packet_start(const AVStream *st, const AVPacket *packet,
                                BmVideoStart *out, int matroska) {
    const AVCodecParameters *p = st->codecpar;
    if (!lv_time(packet->pts, st->time_base)) return BM_UNSUPPORTED_LAYOUT;
    if (!packet->data || packet->size <= 0 || (packet->flags & AV_PKT_FLAG_CORRUPT))
        return BM_INVALID_MEDIA;
    out->source_start_us = av_rescale_q(packet->pts, st->time_base, AV_TIME_BASE_Q);
    if (p->codec_type != AVMEDIA_TYPE_AUDIO) return BM_OK;
    if (p->sample_rate <= 0) return BM_INVALID_MEDIA;
    size_t size = 0;
    const uint8_t *sd = av_packet_get_side_data(packet, AV_PKT_DATA_SKIP_SAMPLES, &size);
    if (sd && size < 10) return BM_INVALID_MEDIA;
    /* The demuxer can report the same delay in both places. Count it once.
     * Never guess a priming delay from the codec name or leading silence. */
    out->skip_samples = sd ? AV_RL32(sd) : (uint32_t)FFMAX(p->initial_padding, 0);
    /* The Opus decoder honors OpusHead pre-skip even when the demuxer
     * reports no packet skip or initial_padding (e.g. enhanced FLV).
     * This field is in 48 kHz samples, independent of the input rate tag. */
    if (!out->skip_samples && p->codec_id == AV_CODEC_ID_OPUS &&
        p->sample_rate == 48000 && p->extradata_size >= 19 && p->extradata &&
        !memcmp(p->extradata, "OpusHead", 8))
        out->skip_samples = AV_RL16(p->extradata + 10);
    /* A clip that was cut without encoding keeps the sound from the key
     * picture before the cut, and an edit skips it. Key pictures of web
     * videos stand up to ten seconds apart. */
    if (out->skip_samples > LV_CUT_SECONDS * (uint64_t)p->sample_rate)
        return BM_UNSUPPORTED_LAYOUT;
    out->source_start_us += av_rescale(out->skip_samples, AV_TIME_BASE, p->sample_rate);
    out->silence_samples = lv_aac_silence(p, out->skip_samples, matroska) ? 1024 : 0;
    return BM_OK;
}

/* With a long audio introduction, avformat_find_stream_info can exhaust
 * its budget before the first AVC picture. Use the active SPS of that
 * access unit. Increasing analyzeduration alone still fails at probesize.
 * Do not retain all the packets of the introduction in the probe buffer. */
static int lv_sparse_avc(const AVStream *st) {
    return lv_picture(st) && st->codecpar->codec_id == AV_CODEC_ID_H264 &&
           st->codecpar->format == AV_PIX_FMT_NONE;
}

static int lv_first_avc(const AVStream *st, const AVPacket *packet, int *delay, BmText *pixel) {
    if (!(packet->flags & AV_PKT_FLAG_KEY) || (packet->flags & AV_PKT_FLAG_CORRUPT)) return 0;
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_H264);
    AVCodecContext *d = codec ? avcodec_alloc_context3(codec) : NULL;
    int depth = 0;
    if (!d || avcodec_parameters_to_context(d, st->codecpar) < 0) goto done;
    d->thread_count = 1;
    d->max_pixels = 8192 * 4320;
    d->pkt_timebase = st->time_base;
    d->err_recognition = AV_EF_BITSTREAM | AV_EF_BUFFER | AV_EF_EXPLODE;
    if (avcodec_open2(d, codec, NULL) < 0 || avcodec_send_packet(d, packet) < 0) goto done;
    const AVPixFmtDescriptor *fmt = av_pix_fmt_desc_get(d->pix_fmt);
    if (fmt && fmt->nb_components) {
        depth = fmt->comp[0].depth;
        if (delay) *delay = d->has_b_frames;
        if (pixel && !COPY(*pixel, fmt->name)) depth = 0;
    }
done:
    avcodec_free_context(&d);
    return depth;
}

/* Only isolate failures attributed to one selected audio stream. A demux,
 * callback or resource failure still aborts the entire operation. */
static uint32_t lv_track_status(const AVStream *st, uint32_t status, uint32_t *failed) {
    if (st->codecpar->codec_type == AVMEDIA_TYPE_AUDIO &&
        (status == BM_INVALID_MEDIA || status == BM_UNSUPPORTED_CODEC ||
         status == BM_UNSUPPORTED_LAYOUT || status == BM_VIDEO_RETRY_AAC)) {
        *failed = status;
        return BM_OK;
    }
    return status;
}

static uint32_t lv_measure(LvSource *s, BmVideoMetadata *out) {
    const BmVideoInput *q = s->reader.request;
    uint32_t mask = q->measure;
    unsigned n = s->format->nb_streams;
    if (n < 32 && (mask >> n)) return BM_INVALID_REQUEST;
    for (unsigned i = 0; i < n; ++i) {
        const AVStream *st = s->format->streams[i];
        if ((mask & (UINT32_C(1) << i)) && !lv_picture(st) &&
            st->codecpar->codec_type != AVMEDIA_TYPE_AUDIO) return BM_INVALID_REQUEST;
        if (!q->measure && lv_sparse_avc(st)) mask |= UINT32_C(1) << i;
    }
    if (!mask) return BM_OK;
    AVPacket *packet = av_packet_alloc();
    if (!packet) return BM_BACKEND_FAILURE;
    uint32_t status = BM_OK;
    while (mask) {
        if (lv_cancel((void *)q)) { status = BM_CANCELLED; break; }
        int ret = av_read_frame(s->format, packet);
        if (ret == AVERROR_EOF) {
            for (unsigned i = 0; q->measure && !status && i < n; ++i) {
                if (mask & (UINT32_C(1) << i))
                    status = lv_track_status(s->format->streams[i], BM_INVALID_MEDIA,
                                             &out->starts[i].status);
            }
            break;
        }
        if (ret < 0) { status = error_status(ret); break; }
        q->packet(q->opaque);
        unsigned i = (unsigned)packet->stream_index;
        if (s->format->nb_streams != n || i >= n) { status = BM_INVALID_MEDIA; break; }
        uint32_t bit = UINT32_C(1) << i;
        if (mask & bit) {
            const AVStream *st = s->format->streams[i];
            if (q->measure) {
                status = lv_packet_start(st, packet, &out->starts[i],
                                         !strcmp(s->container, "matroska"));
                status = lv_track_status(st, status, &out->starts[i].status);
            }
            if (status) break;
            BmStream *stream = &out->metadata.streams[i];
            if (lv_sparse_avc(st)) {
                int depth = lv_first_avc(st, packet, NULL, &out->tags[i].pixel_format);
                if (depth) { stream->present |= BM_RAW_BITS; stream->raw_bit_depth = depth; }
            }
            mask &= ~bit;
        }
        av_packet_unref(packet);
    }
    av_packet_free(&packet);
    return status;
}
