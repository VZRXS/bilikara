// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Synchronous, descriptor-only P1 copy pipeline. FFmpeg 9.0.1 public APIs.
 * Rust owns cancellation, pacing, bounded queues, reader leases and HTTP. */
#include <libavcodec/bsf.h>
#include <libavutil/display.h>
#include <math.h>

typedef struct LiveInput {
    Call call;
    AVFormatContext *format;
    AVIOContext *io;
    AVPacket *packet;
    AVCodecParameters *config;
    int eof;
    int (*next)(struct LiveInput *);
    void (*release)(struct LiveInput *);
    void *state;
} LiveInput;
typedef struct {
    const BmLiveRequest *request;
    BmLiveResult *result;
    int64_t time_us;
    uint32_t key;
} LiveWriter;

uint32_t bm_live_info_v1(uint32_t size, BmLiveInfo *info) {
    if (!info || size != sizeof(*info) || !compatible() ||
        !av_guess_format("mpegts", NULL, NULL) ||
        !av_bsf_get_by_name("h264_mp4toannexb")) return BM_UNAVAILABLE;
    *info = (BmLiveInfo){1, sizeof(BmLiveRequest), sizeof(BmLiveResult)};
    return BM_OK;
}

static void live_close(LiveInput *in) {
    if(in->release) in->release(in);
    av_packet_free(&in->packet);
    avcodec_parameters_free(&in->config);
    avformat_close_input(&in->format);
    if (in->io) avio_close(in->io);
}
static uint32_t live_open(LiveInput *in, const BmRequest *request,
                          enum AVMediaType type, enum AVCodecID codec, const char *format) {
    in->call.request = request;
    if (interrupted(&in->call)) return BM_CANCELLED;
#ifdef _WIN32
    if (request->fd < 0 || !bm_regular_fd(request->fd)) return BM_INVALID_REQUEST;
#else
    struct stat st;
    int flags = fcntl(request->fd, F_GETFL);
    if (fstat(request->fd, &st) || !S_ISREG(st.st_mode) || flags < 0 ||
        (flags & O_ACCMODE) != O_RDONLY) return BM_INVALID_REQUEST;
#endif
    in->format = avformat_alloc_context();
    in->packet = av_packet_alloc();
    if (!in->format || !in->packet) return BM_BACKEND_FAILURE;
    AVFormatContext *s = in->format;
    s->opaque = &in->call;
    s->io_open = deny_open;
    s->interrupt_callback = (AVIOInterruptCB){interrupted, &in->call};
    s->flags |= AVFMT_FLAG_CUSTOM_IO;
    s->probesize = 1024 * 1024;
    s->max_analyze_duration = 1000000;
    s->max_streams = strcmp(format,"mpegts") ? 1 : 2;
    AVDictionary *options = NULL;
    int ret = av_dict_set_int(&options, "fd", request->fd, 0);
    if (ret >= 0) ret = av_dict_set(&options, "protocol_whitelist", "fd", 0);
    if (ret >= 0) ret = avio_open2(&in->io, "fd:", AVIO_FLAG_READ, &s->interrupt_callback, &options);
    int unused = av_dict_count(options);
    av_dict_free(&options);
    if (ret < 0) return error_status(ret);
    if (unused) return BM_UNAVAILABLE;
    s->pb = in->io;
    if (!strcmp(format,"mov")) {
        av_dict_set(&options, "enable_drefs", "0", 0);
        av_dict_set(&options, "use_absolute_path", "0", 0);
    }
    ret = avformat_open_input(&in->format, "", av_find_input_format(format), &options);
    unused = av_dict_count(options);
    av_dict_free(&options);
    if (ret < 0) return error_status(ret);
    if (unused) return BM_UNAVAILABLE;
    s = in->format;
    ret = avformat_find_stream_info(s, NULL);
    if (ret < 0) return error_status(ret);
    if (in->call.denied_open) return BM_CONTRACT;
    if (!strcmp(format,"mpegts")) return BM_OK;
    if (s->nb_streams != 1 || s->streams[0]->codecpar->codec_type != type) return BM_CONTRACT;
    const AVCodecParameters *par = s->streams[0]->codecpar;
    if (codec != AV_CODEC_ID_NONE && par->codec_id != codec) return BM_UNSUPPORTED_CODEC;
    if (par->extradata_size <= 0 || !par->extradata) return BM_INVALID_MEDIA;
    if (codec == AV_CODEC_ID_AAC && (par->profile != AV_PROFILE_AAC_LOW ||
        par->ch_layout.nb_channels < 1 || par->ch_layout.nb_channels > 2 || par->sample_rate <= 0)) return BM_UNSUPPORTED_CODEC;
    if (s->streams[0]->time_base.num <= 0 || s->streams[0]->time_base.den <= 0) return BM_INVALID_MEDIA;
    in->config = avcodec_parameters_alloc();
    if (!in->config || avcodec_parameters_copy(in->config,par)<0) return BM_BACKEND_FAILURE;
    return BM_OK;
}
static int live_read(LiveInput *in) {
    av_packet_unref(in->packet);
    if (in->eof) return 0;
    if (in->next) return in->next(in);
    int ret = av_read_frame(in->format, in->packet);
    if (in->call.denied_open) return AVERROR_INVALIDDATA;
    if (ret == AVERROR_EOF) {
        if (in->io->error < 0 && in->io->error != AVERROR_EOF) return in->io->error;
        in->eof = 1; return 0;
    }
    if (ret < 0) return ret;
    AVPacket *p = in->packet;
    if (p->stream_index != 0 || p->dts == AV_NOPTS_VALUE || p->pts == AV_NOPTS_VALUE ||
        p->pts < p->dts || p->size <= 0 || p->size > 8 * 1024 * 1024 ||
        (p->flags & AV_PKT_FLAG_CORRUPT) ||
        av_packet_get_side_data(p, AV_PKT_DATA_NEW_EXTRADATA, NULL) ||
        av_packet_get_side_data(p, AV_PKT_DATA_ENCRYPTION_INFO, NULL) ||
        !same_decoder_config(in->config,in->format->streams[0]->codecpar)) return AVERROR_INVALIDDATA;
    /* Bound source times before origin subtraction and muxer arithmetic. Reject
     * rescale overflow (INT64_MIN) and malformed durations instead of wrapping. */
    AVRational base=in->format->streams[0]->time_base;
    int64_t dts=av_rescale_q(p->dts,base,AV_TIME_BASE_Q);
    int64_t pts=av_rescale_q(p->pts,base,AV_TIME_BASE_Q);
    int64_t duration=av_rescale_q(p->duration,base,AV_TIME_BASE_Q);
    if (dts < -INT64_C(604800000000) || dts > INT64_C(604800000000) ||
        pts < -INT64_C(604800000000) || pts > INT64_C(604800000000) ||
        duration < 0 || duration > 4000000) return AVERROR_INVALIDDATA;
    return 1;
}
/* Degrees clockwise that the pictures of a track still have to turn. */
static uint32_t live_rotation(const AVCodecParameters *par) {
    const AVPacketSideData *side = av_packet_side_data_get(par->coded_side_data, par->nb_coded_side_data, AV_PKT_DATA_DISPLAYMATRIX);
    if (!side || side->size < 9 * sizeof(int32_t)) return 0;
    /* libav turns counterclockwise; a flip alone reports no angle. */
    const double degrees = -av_display_rotation_get((const int32_t *)side->data);
    return degrees == degrees ? (uint32_t)(((int)lrint(degrees / 90) % 4 + 4) % 4 * 90) : 0;
}
static int64_t live_time(const LiveInput *in, int64_t ticks) {
    return av_rescale_q(ticks, in->format->streams[0]->time_base, AV_TIME_BASE_Q);
}
static int live_write(void *opaque, const uint8_t *bytes, int size) {
    LiveWriter *writer = opaque;
    if (size <= 0 || size > 32768) return AVERROR(EINVAL);
    if (writer->request->visit(writer->request->opaque, bytes, (uint32_t)size,
                               writer->time_us, writer->key)) return AVERROR_EXIT;
    writer->key = 0;
    writer->result->bytes += (uint32_t)size;
    return size;
}

/* Keep the muxer's CBR clock (including PCR between pictures), but do not
 * send its rate padding over HTTP. The live ring is paced by media time,
 * not byte count. Forward whole runs without copying or consuming a key
 * boundary on an all-null chunk. AVIO still consumed the original size. */
static int live_l2_write(void *opaque, const uint8_t *bytes, int size) {
    if (size <= 0 || size > 188 * 128 || size % 188) return AVERROR(EINVAL);
    int start = 0;
    for (int i = 0; i < size; i += 188) {
        if (bytes[i] != 0x47) return AVERROR_INVALIDDATA;
        if ((bytes[i + 1] & 0x1f) != 0x1f || bytes[i + 2] != 0xff) continue;
        if (start < i && live_write(opaque, bytes + start, i - start) < 0) return AVERROR_EXIT;
        start = i + 188;
    }
    if (start < size && live_write(opaque, bytes + start, size - start) < 0) return AVERROR_EXIT;
    return size;
}

/* A seek can land on a picture that starts an open GOP. It is no IDR, and the
 * filter adds the parameter sets only before one, so no receiver would ever
 * show the stream. They go behind a leading access unit delimiter. */
static int live_parameter_sets(AVPacket *p, const uint8_t *sets, int size) {
    int at = -1;
    for (int i = 2; i + 1 < p->size; ++i) {
        if (p->data[i] != 1 || p->data[i - 1] || p->data[i - 2]) continue;
        int type = p->data[i + 1] & 0x1f;
        if (type == 7) return 0;
        if (at < 0 && type != 9) at = i > 2 && !p->data[i - 3] ? i - 3 : i - 2;
        if (type >= 1 && type <= 5) break;
    }
    if (at < 0 || size <= 0) return 0;
    AVPacket *n = av_packet_alloc();
    if (!n) return AVERROR(ENOMEM);
    int ret = av_new_packet(n, p->size + size);
    if (ret >= 0) ret = av_packet_copy_props(n, p);
    if (ret >= 0) {
        memcpy(n->data, p->data, at);
        memcpy(n->data + at, sets, size);
        memcpy(n->data + at + size, p->data + at, p->size - at);
        av_packet_unref(p);
        av_packet_move_ref(p, n);
    }
    av_packet_free(&n);
    return ret;
}

static uint32_t l1_audio_open(LiveInput *,const BmL1Request *,int64_t,int64_t);
static uint32_t l2_video_open(LiveInput *, const BmL2Request *, BmL2Result *);
/* l2 (with its result counters) replaces the copied source video with the
 * composited stream; everything after the first video packet is shared. */
static uint32_t live_mux(const BmLiveRequest *q, const BmL1Request *l1,
                         const BmL2Request *l2, BmL2Result *counters, BmLiveResult *r) {
    if (!r) return BM_INVALID_REQUEST;
    memset(r, 0, sizeof(*r));
    if (!q || !q->visit || !q->video.cancelled || !q->audio.cancelled ||
        q->start_us < 0 || q->start_us > INT64_C(21600000000)) return BM_INVALID_REQUEST;
    BmLiveInfo info;
    if (bm_live_info_v1(sizeof(info), &info)) return BM_UNAVAILABLE;
    LiveInput inputs[2] = {0};
    AVFormatContext *out = NULL;
    AVIOContext *io = NULL;
    AVBSFContext *filter = NULL;
    AVPacket *filtered = av_packet_alloc();
    AVDictionary *options = NULL;
    LiveWriter writer = {.request=q, .result=r};
    uint32_t status = BM_OK;
    int ret = 0;
    if (!filtered) { status = BM_BACKEND_FAILURE; goto done; }
    status = l2 ? l2_video_open(&inputs[0], l2, counters)
                : live_open(&inputs[0], &q->video, AVMEDIA_TYPE_VIDEO, AV_CODEC_ID_H264,"mov");
    if (status) goto done;
    if (!l2 && q->start_us > 0) {
        int64_t target = av_rescale_q(q->start_us, AV_TIME_BASE_Q, inputs[0].format->streams[0]->time_base);
        ret = av_seek_frame(inputs[0].format, 0, target, AVSEEK_FLAG_BACKWARD);
        if (ret < 0) goto failed;
    }
    do { ret = live_read(&inputs[0]); } while (ret > 0 && !(inputs[0].packet->flags & AV_PKT_FLAG_KEY));
    if (ret <= 0) { status = BM_INVALID_MEDIA; goto done; }
    int64_t source_start = live_time(&inputs[0], inputs[0].packet->pts);
    if(l1) {
        AVStream *v=inputs[0].format->streams[0];
        if(v->duration<=0 || v->duration==AV_NOPTS_VALUE) {status=BM_UNSUPPORTED_LAYOUT;goto done;}
        int64_t duration=av_rescale_q(v->duration,v->time_base,AV_TIME_BASE_Q);
        if(duration<=0||duration>INT64_C(21600000000)) {status=BM_UNSUPPORTED_LAYOUT;goto done;}
        int64_t begin=av_rescale_q(FFMAX(0,v->start_time),v->time_base,AV_TIME_BASE_Q);
        if(begin<0||begin>INT64_C(604800000000)) {status=BM_INVALID_MEDIA;goto done;}
        status=l1_audio_open(&inputs[1],l1,source_start,begin+duration);
        if(status) goto done;
    } else {
        status = live_open(&inputs[1], &q->audio, AVMEDIA_TYPE_AUDIO, AV_CODEC_ID_AAC,"mov");
        if (status) goto done;
    }
    if (!l1 && source_start > 0) {
        ret = av_seek_frame(inputs[1].format, 0,
            av_rescale_q(source_start, AV_TIME_BASE_Q, inputs[1].format->streams[0]->time_base), AVSEEK_FLAG_BACKWARD);
        if (ret < 0) goto failed;
    }
    do { ret = live_read(&inputs[1]); }
    while (!l1 && ret > 0 && live_time(&inputs[1], inputs[1].packet->pts) < source_start);
    if (ret <= 0) { status = BM_INVALID_MEDIA; goto done; }
    int64_t origin = live_time(&inputs[0], inputs[0].packet->dts);
    if(l1) origin=FFMIN(origin,live_time(&inputs[1],inputs[1].packet->dts));
    const int64_t audio_start = inputs[1].packet->dts;
    const int64_t audio_offset = live_time(&inputs[1], audio_start) - origin;
    int64_t last_dts[2] = {INT64_MIN, INT64_MIN};
    int64_t last_key = 0;
    int opened = 0;
    /* Composited video is already Annex B (or not H.264 at all). */
    if (!l2) {
        ret = av_bsf_alloc(av_bsf_get_by_name("h264_mp4toannexb"), &filter);
        if (ret < 0) goto failed;
        ret = avcodec_parameters_copy(filter->par_in, inputs[0].format->streams[0]->codecpar);
        if (ret < 0) goto failed;
        filter->time_base_in = inputs[0].format->streams[0]->time_base;
        ret = av_bsf_init(filter);
        if (ret < 0) goto failed;
    }
    ret = avformat_alloc_output_context2(&out, NULL, "mpegts", NULL);
    if (ret < 0 || !out) goto failed;
    out->max_delay = 500000; /* decode lead for CBR PCR, not a source A/V shift */
    out->flags |= AVFMT_FLAG_CUSTOM_IO | AVFMT_FLAG_FLUSH_PACKETS;
    out->flags &= ~AVFMT_FLAG_AUTO_BSF;
    out->avoid_negative_ts = AVFMT_AVOID_NEG_TS_DISABLED;
    for (int i = 0; i < 2; ++i) {
        AVStream *stream = avformat_new_stream(out, NULL);
        if (!stream) { status = BM_BACKEND_FAILURE; goto done; }
        ret = avcodec_parameters_copy(stream->codecpar, i ? inputs[1].format->streams[0]->codecpar :
                                      filter ? filter->par_out : inputs[0].format->streams[0]->codecpar);
        if (ret < 0) goto failed;
        stream->codecpar->codec_tag = 0;
        stream->time_base = (AVRational){1, 90000};
    }
    uint8_t *buffer = av_malloc(188 * 128);
    if (!buffer) { status = BM_BACKEND_FAILURE; goto done; }
    io = avio_alloc_context(buffer, 188 * 128, 1, &writer, NULL, l2 ? live_l2_write : live_write, NULL);
    if (!io) { av_free(buffer); status = BM_BACKEND_FAILURE; goto done; }
    out->pb = io;
    av_dict_set(&options, "mpegts_flags", "resend_headers+pat_pmt_at_frames", 0);
    av_dict_set(&options, "pat_period", "0.05", 0);
    av_dict_set(&options, "pcr_period", "20", 0);
    /* VBR can emit PCR only on video frames (41.7 ms at 24 fps). CBR lets
     * the muxer insert adaptation-only PCR/null packets between such frames. */
    if (inputs[0].format->bit_rate>256000000 || inputs[1].format->bit_rate>256000000) {
        status=BM_UNSUPPORTED_LAYOUT;goto done;
    }
    int64_t rate=inputs[0].format->bit_rate>0 ? inputs[0].format->bit_rate : 0;
    if (inputs[1].format->bit_rate>0) rate+=inputs[1].format->bit_rate;
    if (rate>256000000) {status=BM_UNSUPPORTED_LAYOUT;goto done;}
    rate=rate*2+1000000;
    av_dict_set_int(&options,"muxrate",rate,0);
    if (l2) av_dict_set(&options, "pes_payload_size", "0", 0);
    ret = avformat_write_header(out, &options);
    if (ret < 0 || av_dict_count(options)) { status = BM_UNAVAILABLE; goto done; }
    while (!inputs[0].eof || !inputs[1].eof) {
        if (interrupted(&inputs[0].call) || interrupted(&inputs[1].call)) { status = BM_CANCELLED; goto done; }
        /* Convert the AAC sample delta directly. Rounding each absolute
         * timestamp through microseconds can jitter by a tick after a seek. */
        int64_t audio_ticks = 0;
        if (l2 && !inputs[1].eof) {
            AVRational base = out->streams[1]->time_base;
            audio_ticks = av_rescale_q(audio_offset, AV_TIME_BASE_Q, base) +
                av_rescale_q(inputs[1].packet->dts - audio_start, inputs[1].format->streams[0]->time_base, base);
        }
        int index;
        if (inputs[0].eof || inputs[1].eof) {
            index = inputs[0].eof ? 1 : 0;
        } else if (l2) {
            /* A retarget can arrive after any packet. Commit the AAC frame
             * covering the picture's PTS first, even for early video DTS.
             * Compare on the wire clock (including ties at 90 kHz). */
            int64_t video = live_time(&inputs[0], inputs[0].packet->pts) - origin;
            index = audio_ticks <= av_rescale_q(video, AV_TIME_BASE_Q, out->streams[0]->time_base);
        } else {
            index = live_time(&inputs[0], inputs[0].packet->dts) >
                    live_time(&inputs[1], inputs[1].packet->dts);
        }
        LiveInput *in = &inputs[index];
        AVPacket *p = in->packet;
        int64_t dts = live_time(in, p->dts) - origin;
        if (dts < 0 || dts <= last_dts[index]) { status = BM_UNSUPPORTED_LAYOUT; goto done; }
        last_dts[index] = dts;
        writer.time_us = dts;
        writer.key = !index && (p->flags & AV_PKT_FLAG_KEY) ? 1 : 0;
        if (writer.key) last_key = dts;
        /* Only enforce the cadence of our own L2 encoder. Copied video
         * interleaves packet by packet with audio regardless of key spacing.
         * Live retention and pacing remain bounded by the caller. */
        if (l2 && !(l2->allow & BM_L2_ALLOW_LONG_GOPS) && !index && dts - last_key > 4000000) { status = BM_UNSUPPORTED_LAYOUT; goto done; }
        if (!index && filter) {
            ret = av_bsf_send_packet(filter, p);
            if (ret < 0) goto failed;
            ret = av_bsf_receive_packet(filter, filtered);
            if (ret < 0) goto failed;
            p = filtered;
            if (!opened) {
                opened = 1;
                ret = live_parameter_sets(p, filter->par_out->extradata, filter->par_out->extradata_size);
                if (ret < 0) goto failed;
            }
        }
        p->pts = av_rescale_q(live_time(in, p->pts) - origin, AV_TIME_BASE_Q, out->streams[index]->time_base);
        p->dts = av_rescale_q(dts, AV_TIME_BASE_Q, out->streams[index]->time_base);
        if (l2 && index) p->pts = p->dts = audio_ticks;
        p->duration = av_rescale_q(p->duration, in->format->streams[0]->time_base, out->streams[index]->time_base);
        p->stream_index = index;
        p->pos = -1;
        ret = av_write_frame(out, p);
        /* Even a zero PES target rounds up to a TS payload block. Drain
         * small/silent AAC frames before the next cancellation check. */
        if (ret >= 0 && l2) ret = av_write_frame(out, NULL);
        av_packet_unref(filtered);
        avio_flush(io);
        if (ret < 0 || io->error < 0) { if (ret >= 0) ret = io->error; goto failed; }
        ++r->packets;
        ret = live_read(in);
        if (ret < 0) goto failed;
    }
    ret = av_write_trailer(out);
    avio_flush(io);
    if (ret < 0 || io->error < 0) { if (ret >= 0) ret = io->error; goto failed; }
    r->complete = 1;
    goto done;
failed:
    status = (inputs[0].call.request && interrupted(&inputs[0].call)) || (inputs[1].call.request && interrupted(&inputs[1].call))
        ? BM_CANCELLED : error_status(ret);
done:
    av_dict_free(&options);
    av_packet_free(&filtered);
    av_bsf_free(&filter);
    if (out) { out->pb = NULL; avformat_free_context(out); }
    if (io) { av_freep(&io->buffer); avio_context_free(&io); }
    live_close(&inputs[1]);
    live_close(&inputs[0]);
    r->status = status;
    return BM_OK;
}
uint32_t bm_live_ts_v1(const BmLiveRequest *q,BmLiveResult *r) { return live_mux(q,NULL,NULL,NULL,r); }

/* The same copied pictures, handed out one by one (probe.h). */
typedef struct {
    BmRequest request;
    LiveInput in;       /* .packet: the next picture, unless .in.eof */
    AVBSFContext *filter;
    AVPacket *unit;     /* what the caller reads */
} LiveCopy;
void bm_copy_close_v1(void *copy) {
    LiveCopy *c = copy;
    if (!c) return;
    av_packet_free(&c->unit);
    av_bsf_free(&c->filter);
    live_close(&c->in);
    av_free(c);
}
static uint32_t live_copy_open(LiveCopy *c, const BmRequest *video, int64_t start_us, BmCopyInfo *info) {
    uint32_t status = live_open(&c->in, video, AVMEDIA_TYPE_VIDEO, AV_CODEC_ID_H264, "mov");
    if (status) return status;
    c->unit = av_packet_alloc();
    if (!c->unit) return BM_BACKEND_FAILURE;
    AVStream *stream = c->in.format->streams[0];
    if (start_us > 0) {
        int ret = av_seek_frame(c->in.format, 0, av_rescale_q(start_us, AV_TIME_BASE_Q, stream->time_base), AVSEEK_FLAG_BACKWARD);
        if (ret < 0) return error_status(ret);
    }
    int ret;
    do { ret = live_read(&c->in); } while (ret > 0 && !(c->in.packet->flags & AV_PKT_FLAG_KEY));
    if (ret <= 0) return ret < 0 && interrupted(&c->in.call) ? BM_CANCELLED : BM_INVALID_MEDIA;
    ret = av_bsf_alloc(av_bsf_get_by_name("h264_mp4toannexb"), &c->filter);
    if (ret >= 0) ret = avcodec_parameters_copy(c->filter->par_in, stream->codecpar);
    if (ret < 0) return error_status(ret);
    c->filter->time_base_in = stream->time_base;
    ret = av_bsf_init(c->filter);
    if (ret < 0) return error_status(ret);
    const AVCodecParameters *par = stream->codecpar;
    const int64_t rate = par->bit_rate > 0 ? par->bit_rate : c->in.format->bit_rate;
    *info = (BmCopyInfo){
        .schema = 1, .size = sizeof(*info), .width = (uint32_t)par->width, .height = (uint32_t)par->height,
        .profile = par->profile & 0xff, .level = par->level, .rotation = live_rotation(par),
        .full_range = par->color_range == AVCOL_RANGE_JPEG || par->format == AV_PIX_FMT_YUVJ420P,
        .chroma_420_8bit = par->format == AV_PIX_FMT_YUV420P || par->format == AV_PIX_FMT_YUVJ420P,
        .bit_rate = (uint32_t)av_clip64(rate, 0, 256000000),
        .start_us = live_time(&c->in, c->in.packet->pts),
        .reorder_us = live_time(&c->in, c->in.packet->pts) - live_time(&c->in, c->in.packet->dts)};
    return par->width > 0 && par->height > 0 ? BM_OK : BM_INVALID_MEDIA;
}
uint32_t bm_copy_open_v1(const BmRequest *video, int64_t start_us, BmCopyInfo *info, void **copy) {
    BmLiveInfo live;
    if (copy) *copy = NULL;
    if (!video || !video->cancelled || !info || info->size != sizeof(*info) || !copy ||
        start_us < 0 || start_us > INT64_C(21600000000)) return BM_INVALID_REQUEST;
    if (bm_live_info_v1(sizeof(live), &live)) return BM_UNAVAILABLE;
    LiveCopy *c = av_mallocz(sizeof(*c));
    if (!c) return BM_BACKEND_FAILURE;
    c->request = *video;
    const uint32_t status = live_copy_open(c, &c->request, start_us, info);
    if (status) bm_copy_close_v1(c); else *copy = c;
    return status;
}
static int live_copy_read_at(LiveCopy *c, int64_t dts) {
    int ret = av_seek_frame(c->in.format, 0, dts, AVSEEK_FLAG_BACKWARD | AVSEEK_FLAG_ANY);
    c->in.eof = 0;
    if (ret >= 0) ret = live_read(&c->in);
    /* The demuxer takes that for a shown time and stops a few pictures before. */
    while (ret > 0 && c->in.packet->dts < dts) ret = live_read(&c->in);
    return ret > 0 && c->in.packet->dts != dts ? AVERROR_INVALIDDATA : ret;
}
uint32_t bm_copy_key_v1(void *copy, int64_t from_us, int64_t *shown_us) {
    LiveCopy *c = copy;
    if (!c || !shown_us) return BM_INVALID_REQUEST;
    *shown_us = INT64_MAX;
    AVStream *stream = c->in.format->streams[0];
    const int count = avformat_index_get_entries_count(stream), ended = c->in.eof;
    const int64_t next = ended ? 0 : c->in.packet->dts;
    int ret = 1, moved = 0;
    /* The index has decoding times only, and how much later a key picture is
     * shown differs from one to the next: read it. */
    for (int n = 0; n < count && ret > 0 && *shown_us == INT64_MAX; ++n) {
        const AVIndexEntry *entry = avformat_index_get_entry(stream, n);
        if (!entry || !(entry->flags & AVINDEX_KEYFRAME) || live_time(&c->in, entry->timestamp) < from_us - 2 * AV_TIME_BASE) continue;
        moved = 1;
        ret = live_copy_read_at(c, entry->timestamp);
        if (ret > 0 && live_time(&c->in, c->in.packet->pts) >= from_us) *shown_us = live_time(&c->in, c->in.packet->pts);
    }
    if (moved && ended) { av_packet_unref(c->in.packet); c->in.eof = 1; }
    else if (moved && ret > 0) ret = live_copy_read_at(c, next);
    return ret > 0 ? BM_OK : ret < 0 && !interrupted(&c->in.call) ? error_status(ret) : ret ? BM_CANCELLED : BM_INVALID_MEDIA;
}
uint32_t bm_copy_next_v1(void *copy, BmVideoUnit *unit) {
    LiveCopy *c = copy;
    if (!c || !unit) return BM_INVALID_REQUEST;
    *unit = (BmVideoUnit){0};
    av_packet_unref(c->unit);
    if (interrupted(&c->in.call)) return BM_CANCELLED;
    if (c->in.eof) return BM_OK;
    int ret = av_bsf_send_packet(c->filter, c->in.packet);
    if (ret >= 0) ret = av_bsf_receive_packet(c->filter, c->unit);
    const int key = ret >= 0 && c->unit->flags & AV_PKT_FLAG_KEY;
    if (key) ret = live_parameter_sets(c->unit, c->filter->par_out->extradata, c->filter->par_out->extradata_size);
    if (ret < 0) return error_status(ret);
    *unit = (BmVideoUnit){.data = c->unit->data, .size = (uint32_t)c->unit->size, .key = (uint32_t)key,
        .pts_us = live_time(&c->in, c->unit->pts), .dts_us = live_time(&c->in, c->unit->dts)};
    ret = live_read(&c->in);
    return ret < 0 ? interrupted(&c->in.call) ? BM_CANCELLED : error_status(ret) : BM_OK;
}

uint32_t bm_live_check_v1(const BmRequest *q, uint32_t size, BmLiveCheck *r) {
    if (!q || !q->cancelled || !r || size!=sizeof(*r)) return BM_INVALID_REQUEST;
    memset(r,0,sizeof(*r));
    LiveInput in={0};
    r->status=live_open(&in,q,AVMEDIA_TYPE_UNKNOWN,AV_CODEC_ID_NONE,"mpegts");
    if (r->status) goto done;
    if (in.format->nb_streams!=2 || in.format->streams[0]->codecpar->codec_id!=AV_CODEC_ID_H264 ||
        in.format->streams[1]->codecpar->codec_id!=AV_CODEC_ID_AAC) {r->status=BM_CONTRACT;goto done;}
    for (;;) {
        if (interrupted(&in.call)) {r->status=BM_CANCELLED;goto done;}
        int ret=av_read_frame(in.format,in.packet);
        if (ret==AVERROR_EOF) break;
        if (ret<0) {r->status=error_status(ret);goto done;}
        int i=in.packet->stream_index;
        if (i<0 || i>1 || in.packet->dts==AV_NOPTS_VALUE || in.packet->pts==AV_NOPTS_VALUE || (in.packet->flags&AV_PKT_FLAG_CORRUPT)) {r->status=BM_INVALID_MEDIA;goto done;}
        AVRational base=in.format->streams[i]->time_base;
        int64_t dts=av_rescale_q(in.packet->dts,base,AV_TIME_BASE_Q);
        int64_t pts=av_rescale_q(in.packet->pts,base,AV_TIME_BASE_Q);
        if (r->packets[i]) {
            if (dts<=r->last_dts[i]) {r->status=BM_INVALID_MEDIA;goto done;}
            if (pts<r->min_pts[i]) r->min_pts[i]=pts;
            if (pts>r->max_pts[i]) r->max_pts[i]=pts;
        } else {r->first_dts[i]=dts;r->min_pts[i]=pts;r->max_pts[i]=pts;}
        r->last_dts[i]=dts;++r->packets[i];av_packet_unref(in.packet);
    }
    r->complete=r->packets[0]>0 && r->packets[1]>0;
done:
    live_close(&in);return BM_OK;
}
