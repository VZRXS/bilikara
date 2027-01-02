// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* One demux pass, one MP4 muxer per selected stream. Included by
 * local_video.c. No file names, global callbacks or shared output handles. */
#include <libavutil/audio_fifo.h>

#define LV_REORDER 16

/* Demuxers may report EOF even for an incomplete, unselected last tag.
 * Check the container's outer bounds once, independently of stream choice.
 * Use short positional reads so a large mdat is never walked for this check. */
static uint32_t lv_exact(const BmVideoInput *q, int64_t pos, uint8_t *out, int bytes) {
    if (pos < 0 || bytes > q->length - pos) return BM_INVALID_MEDIA;
    while (bytes) {
        if (lv_cancel((void *)q)) return BM_CANCELLED;
        int n = q->read_at(q->opaque, pos, out, (uint32_t)bytes);
        if (n <= 0 || n > bytes) return BM_IO;
        pos += n;
        out += n;
        bytes -= n;
    }
    return BM_OK;
}

static uint32_t lv_extent(const LvSource *source) {
    const BmVideoInput *q = source->reader.request;
    uint8_t header[8];
    if (!strcmp(source->container, "matroska")) return BM_OK; /* lv_ebml */
    if (!strcmp(source->container, "flv")) {
        uint32_t status = lv_exact(q, q->length - 4, header, 4);
        if (status) return status;
        uint32_t last = AV_RB32(header);
        if (last < 11 || last > q->length - 17) return BM_INVALID_MEDIA;
        status = lv_exact(q, q->length - 4 - last, header, 4);
        if (status) return status;
        return (uint32_t)AV_RB24(header + 1) == last - 11 ? BM_OK : BM_INVALID_MEDIA;
    }
    int64_t pos = 0;
    for (unsigned i = 0; pos < q->length; ++i) {
        if (i == 65536) return BM_UNSUPPORTED_LAYOUT;
        uint32_t status = lv_exact(q, pos, header, 8);
        if (status) return status;
        uint64_t size = AV_RB32(header);
        if (!size) return BM_OK; /* final box extending to EOF */
        if (size == 1) {
            status = lv_exact(q, pos + 8, header, 8);
            if (status) return status;
            size = AV_RB64(header);
            if (size < 16) return BM_INVALID_MEDIA;
        }
        if (size < 8 || size > (uint64_t)(q->length - pos)) return BM_INVALID_MEDIA;
        pos += (int64_t)size;
    }
    return BM_OK;
}

typedef struct {
    AVCodecContext *decoder, *encoder;
    AVFrame *decoded, *converted, *block;
    AVPacket *packet;
    SwrContext *swr;
    uint64_t input_mask;
    AVAudioFifo *fifo;
    int64_t start, received, submitted;
    int64_t repaired, last_repair_end;
    int priming, short_repair;
} LvAudio;

/* Only a zero-array hev1 needs a synthesized decoder configuration.
 * Accept one stable VPS and SPS, and up to 64 distinct PPS ids. */
typedef struct { const uint8_t *data; int size; } LvNal;
typedef struct {
    LvNal sets[1 + 1 + 64];
    int count, size;
    uint8_t *config;
} LvHev1;

typedef struct {
    LvReader write;
    LvReader faststart;
    const BmVideoOutput *target;
    BmVideoSummary *summary;
    AVStream *input, *output;
    AVCodecParameters *original;
    AVFormatContext *format;
    LvHev1 *hev1;
    LvAudio audio;
    AVCodecParserContext *flac_parser;
    AVCodecContext *flac_context;
    int64_t first_sample, samples, prefix_samples;
    int sample_clock;
    int64_t last_dts, last_duration;
    int64_t order[LV_REORDER + 1], first_pts, step;
    int pending, delay, mkv;
    uint64_t received;
} LvMux;

/* Moving moov ahead of a tiny mdat can seek past EOF. A read cursor is
 * always bounded by its own snapshot, including the faststart reader. */
static int64_t lv_write_seek(void *opaque, int64_t off, int whence) {
    LvMux *m = opaque;
    LvReader *io = &m->write;
    if (lv_cancel((void *)io->request)) return AVERROR_EXIT;
    int64_t next = lv_position(io->pos, io->length, off, whence, INT64_MAX);
    if (next < 0 || (next > io->length && m->target->check_extent(m->target->opaque, next))) {
        /* shift_data may not propagate a failed seek to its caller. */
        io->failed = 1;
        return next < 0 ? next : AVERROR(ENOSPC);
    }
    if (!(whence & AVSEEK_SIZE)) io->pos = next;
    return next;
}

static int lv_write(void *opaque, const uint8_t *buf, int size) {
    LvMux *m = opaque;
    LvReader *io = &m->write;
    if (lv_cancel((void *)io->request)) return AVERROR_EXIT;
    if (size <= 0 || io->pos > INT64_MAX - size ||
        m->target->write_at(m->target->opaque, io->pos, buf, (uint32_t)size) != size) {
        io->failed = 1;
        return AVERROR(EIO);
    }
    io->pos += size;
    io->length = FFMAX(io->length, io->pos);
    return size;
}

/* movenc faststart needs a read cursor over this one output. Never dispatch
 * the URL to a protocol, even on builds with network protocols enabled. */
static int lv_reopen(AVFormatContext *s, AVIOContext **pb, const char *url,
                     int flags, AVDictionary **options) {
    (void)options;
    LvMux *m = s->opaque;
    if (flags != AVIO_FLAG_READ || !url || *url || m->faststart.request) {
        m->write.failed = 1;
        return AVERROR(EACCES);
    }
    m->faststart = m->write;
    m->faststart.pos = 0;
    *pb = lv_reader(&m->faststart);
    return *pb ? 0 : AVERROR(ENOMEM);
}

static int lv_finish_read(AVFormatContext *s, AVIOContext *pb) {
    LvMux *m = s->opaque;
    if (pb->error < 0 && pb->error != AVERROR_EOF) m->faststart.failed = 1;
    lv_free_io(&pb);
    return m->faststart.failed ? AVERROR(EIO) : 0;
}

static uint32_t lv_mux_packet(LvMux *m, AVPacket *p, AVRational base) {
    if (lv_cancel((void *)m->write.request)) return BM_CANCELLED;
    if (!lv_time(p->pts, base) || !lv_time(p->dts, base) || p->duration <= 0 ||
        !lv_time(p->duration, base)) return BM_UNSUPPORTED_LAYOUT;
    av_packet_rescale_ts(p, base, m->output->time_base);
    if (p->pts < p->dts || p->duration <= 0 || p->duration > INT_MAX ||
        (uint64_t)p->pts - (uint64_t)p->dts > INT_MAX ||
        (m->last_dts != AV_NOPTS_VALUE && (p->dts <= m->last_dts ||
         (uint64_t)p->dts - (uint64_t)m->last_dts > INT_MAX))) return BM_UNSUPPORTED_LAYOUT;
    if (!m->summary->packets) {
        if (m->target->action == 1 && !(p->flags & AV_PKT_FLAG_KEY)) return BM_UNSUPPORTED_LAYOUT;
        /* movenc writes a media edit for the initial PTS-DTS difference.
         * Keep the preroll packet. Only a declared decoder delay may
         * coexist with a copied silent prefix (see lv_aac_silence). */
        if (m->output->codecpar->codec_id == AV_CODEC_ID_AAC) {
            int64_t padding = m->target->action == 3 ? m->audio.encoder->initial_padding :
                              (int64_t)m->target->start.skip_samples;
            /* A media edit may skip several complete packets plus part of
             * another one. The first DTS still precedes zero by the entire
             * skip, and all original access units must be kept. */
            if (p->pts != p->dts) return BM_UNSUPPORTED_LAYOUT;
            p->pts += padding;
        }
        m->summary->start_us = av_rescale_q(p->pts, m->output->time_base, AV_TIME_BASE_Q);
        if (m->summary->start_us) return BM_UNSUPPORTED_LAYOUT;
    }
    /* movenc derives stts from consecutive output DTS values. Only the
     * final sample keeps its explicit duration. In particular MKV can
     * report a constant nominal duration across a long VFR hold. */
    if (m->target->action == 1) {
        if (m->summary->packets) {
            int64_t us = av_rescale_q(p->dts - m->last_dts, m->output->time_base, AV_TIME_BASE_Q);
            m->summary->max_frame_duration_us = FFMAX(m->summary->max_frame_duration_us, us);
        }
        m->last_duration = p->duration;
    }
    m->last_dts = p->dts;
    p->stream_index = 0;
    p->pos = -1;
    m->summary->packets++;
    m->summary->payload_bytes += (uint64_t)p->size;
    int ret = av_write_frame(m->format, p);
    if (ret < 0) return output_error(ret);
    return m->format->pb->error < 0 ? BM_IO : BM_OK;
}

#include "local_video_audio.c"

static void lv_mux_close(LvMux *m) {
    if (m->format) {
        lv_free_io(&m->format->pb);
        avformat_free_context(m->format);
    }
    avcodec_parameters_free(&m->original);
    if (m->hev1) av_free(m->hev1->config);
    av_free(m->hev1);
    if (m->flac_parser) av_parser_close(m->flac_parser);
    avcodec_free_context(&m->flac_context);
    lv_audio_close(&m->audio);
}

/* ISO/IEC 14496-15 HEVCDecoderConfigurationRecord. hvc1 requires complete
 * VPS/SPS/PPS arrays. Other arrays (e.g. prefix SEI) normally have bit 7
 * clear. Matroska carries this record without an MP4 sample entry tag.
 * movenc groups arrays by NAL type, even when the source starts with SEI.
 * Match each type exactly once. Within an array only completeness may change. */
static int lv_hvcc(const uint8_t *data, int size, const uint8_t *other, int *complete) {
    if (!data || size < 23 || data[0] != 1 ||
        (other && memcmp(data, other, 23))) return 0;
    int offset[64] = {0}, bytes[64] = {0};
    int pos = 23, all = 1;
    unsigned sets = 0;
    for (int array = 0; array < data[22]; ++array) {
        if (size - pos < 3) return 0;
        unsigned type = data[pos] & 63;
        if (offset[type]) return 0;
        offset[type] = pos++;
        unsigned count = AV_RB16(data + pos);
        if (!count) return 0;
        pos += 2;
        if (type >= 32 && type <= 34) {
            if (!(data[offset[type]] & 0x80)) all = 0;
            sets |= 1u << (type - 32);
        }
        for (unsigned n = 0; n < count; ++n) {
            if (size - pos < 2) return 0;
            int length = AV_RB16(data + pos);
            pos += 2;
            if (length < 2 || length > size - pos || ((data[pos] >> 1) & 63u) != type)
                return 0;
            pos += length;
        }
        bytes[type] = pos - offset[type];
    }
    if (pos != size) return 0;
    *complete = all && sets == 7;
    if (!other) return 1;
    pos = 23;
    for (int array = 0; array < other[22]; ++array) {
        if (pos >= size) return 0;
        unsigned type = other[pos] & 63;
        int src = offset[type], len = bytes[type];
        if (!src || len > size - pos || ((data[src] ^ other[pos]) & 0x7f) ||
            memcmp(data + src + 1, other + pos + 1, len - 1)) return 0;
        offset[type] = 0;
        pos += len;
    }
    return pos == size;
}

static int lv_same_mp4_config(const AVCodecParameters *source, const AVCodecParameters *output) {
    if (same_decoder_config(source, output)) return 1;
    /* A mixed set must use hev1. movenc then clears completeness even on
     * the previously complete arrays. Never mask NAL types, sizes or data. */
    int complete;
    if (source->codec_id != AV_CODEC_ID_HEVC || !output->extradata ||
        source->extradata_size != output->extradata_size ||
        !lv_hvcc(source->extradata, source->extradata_size, output->extradata, &complete) ||
        (complete && output->codec_tag != MKTAG('h','v','c','1'))) return 0;
    AVCodecParameters compared = *output;
    compared.extradata = source->extradata;
    return same_decoder_config(source, &compared);
}

/* The HEVC sample length field is 1, 2 or 4 bytes. Read each NAL inside
 * the current packet only, including the two-byte HEVC NAL header. */
static int lv_hevc_nal(const AVPacket *p, int width, int *pos, LvNal *nal) {
    if ((width != 1 && width != 2 && width != 4) || p->size - *pos < width) return 0;
    unsigned length = 0;
    for (int i = 0; i < width; ++i) length = (length << 8) | p->data[(*pos)++];
    if (length < 2 || length > (unsigned)(p->size - *pos)) return 0;
    nal->data = p->data + *pos;
    nal->size = (int)length;
    *pos += nal->size;
    return !(nal->data[0] & 0x80) && (nal->data[1] & 7);
}

static int lv_known_set(const LvHev1 *h, LvNal nal) {
    for (int i = 0; i < h->count; ++i)
        if (h->sets[i].size == nal.size && !memcmp(h->sets[i].data, nal.data, nal.size))
            return 1;
    return 0;
}

/* pps_pic_parameter_set_id is the first unsigned Exp-Golomb code after
 * the two-byte NAL header. Ids 0..63 occupy at most 13 bits, before any
 * possible emulation-prevention byte. Never read into the next NAL. */
static int lv_hev1_pps_id(LvNal nal) {
    if (nal.size < 3) return -1;
    unsigned bits = (unsigned)nal.data[2] << 8;
    if (nal.size >= 4) bits |= nal.data[3];
    for (int zeros = 0; zeros <= 6; ++zeros) {
        if (!(bits & (0x8000u >> zeros))) continue;
        if (zeros >= 4 && nal.size < 4) return -1;
        int id = (int)(bits >> (15 - 2 * zeros)) - 1;
        return id < 64 ? id : -1;
    }
    return -1;
}

/* Only for opening the decoder on the synthesized in-memory hvcC. No file
 * access occurs here. FFmpeg returns a bare -1 (also AVERROR(EPERM)) for
 * a truncated PTL and PATCHWELCOME for invalid VPS base layer flags.
 * Neither can supply a usable configuration for this sample entry. */
static uint32_t lv_hev1_open_status(int ret) {
    if (ret == -1 || ret == AVERROR_PATCHWELCOME) return BM_INVALID_MEDIA;
    return ret < 0 ? error_status(ret) : BM_OK;
}

/* Build complete hvc1 arrays from the first random-access picture. Keep
 * a separate immutable copy for checking later packets and the final moov.
 * No pointer into the demux packet survives a successful call. */
static uint32_t lv_hev1_config(LvMux *m, const AVPacket *p, int width) {
    uint8_t pps_seen[64] = {0};
    LvHev1 *h = m->hev1;
    int counts[3] = {0}, size = 23 + 3 * 3, pos = 0;
    if (!(p->flags & AV_PKT_FLAG_KEY)) return BM_INVALID_MEDIA;
    for (unsigned i = 0; ; ++i) {
        if (!(i & 255) && lv_cancel((void *)m->write.request)) return BM_CANCELLED;
        LvNal nal;
        if (!lv_hevc_nal(p, width, &pos, &nal)) return BM_INVALID_MEDIA;
        int type = nal.data[0] >> 1;
        if (type <= 31) {
            if (type < 16 || type > 21 || nal.size <= 2 || !(nal.data[2] & 0x80) ||
                !counts[0] || !counts[1] || !counts[2])
                return BM_INVALID_MEDIA;
            break;
        }
        if (type > 34) continue;
        if (nal.size > UINT16_MAX || nal.size <= 2 ||
            (nal.data[0] & 1) || nal.data[1] != 1) return BM_INVALID_MEDIA;
        if (lv_known_set(h, nal)) continue;
        /* Moving two definitions of the same id into hvcC would lose the
         * order in which later in-band repeats switch the active set. */
        if (type == 34) {
            int id = lv_hev1_pps_id(nal);
            if (id < 0) return BM_INVALID_MEDIA;
            if (pps_seen[id]) return BM_UNSUPPORTED_LAYOUT;
            pps_seen[id] = 1;
        } else if (counts[type - 32]) return BM_UNSUPPORTED_LAYOUT;
        counts[type - 32]++;
        h->sets[h->count++] = nal;
        size += nal.size + 2;
    }
    h->size = size;
    h->config = av_mallocz(size + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!h->config) return BM_BACKEND_FAILURE;
    memcpy(h->config, m->original->extradata, 23);
    h->config[22] = 3;
    uint8_t *dst = h->config + 23;
    for (int type = 32; type <= 34; ++type) {
        *dst++ = 0x80 | type;
        AV_WB16(dst, counts[type - 32]);
        dst += 2;
        for (int i = 0; i < h->count; ++i) {
            LvNal *nal = &h->sets[i];
            if ((nal->data[0] >> 1) != type) continue;
            AV_WB16(dst, nal->size);
            dst += 2;
            memcpy(dst, nal->data, nal->size);
            nal->data = dst;
            dst += nal->size;
        }
    }
    AVCodecParameters *out = m->output->codecpar;
    av_freep(&out->extradata);
    out->extradata = av_memdup(h->config, size + AV_INPUT_BUFFER_PADDING_SIZE);
    if (!out->extradata) return BM_BACKEND_FAILURE;
    out->extradata_size = size;
    out->codec_tag = MKTAG('h','v','c','1');

    /* Opening parses the VPS/SPS/PPS and their references. Do not decode
     * pictures or accept a NAL type alone as proof of a usable set. */
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_HEVC);
    if (!codec) return BM_UNAVAILABLE;
    AVCodecContext *check = avcodec_alloc_context3(codec);
    if (!check) return BM_BACKEND_FAILURE;
    int ret = avcodec_parameters_to_context(check, out);
    check->err_recognition = AV_EF_EXPLODE | AV_EF_BITSTREAM | AV_EF_BUFFER;
    check->thread_count = 1;
    uint32_t status = ret < 0 ? error_status(ret)
                              : lv_hev1_open_status(avcodec_open2(check, codec, NULL));
    avcodec_free_context(&check);
    return status;
}

/* hvc1 carries no in-band parameter sets. Strip only identical copies,
 * preserving every other length field, NAL byte and sample boundary. */
static uint32_t lv_hev1_packet(LvMux *m, AVPacket *p) {
    int width = (m->original->extradata[21] & 3) + 1;
    if (!m->received) {
        uint32_t status = lv_hev1_config(m, p, width);
        if (status) return status;
    }
    int pos = 0, kept = 0, has_slice = 0;
    for (unsigned i = 0; pos < p->size; ++i) {
        if (i && !(i & 255) && lv_cancel((void *)m->write.request)) return BM_CANCELLED;
        int start = pos;
        LvNal nal;
        if (!lv_hevc_nal(p, width, &pos, &nal)) return BM_INVALID_MEDIA;
        int type = nal.data[0] >> 1;
        if (type >= 32 && type <= 34) {
            if (!lv_known_set(m->hev1, nal)) return BM_UNSUPPORTED_LAYOUT;
            if (kept == start && av_packet_make_writable(p) < 0) return BM_BACKEND_FAILURE;
        } else {
            /* AUD, SEI, filler and header-only NALs cannot carry a picture. */
            if (nal.size > 2 && (type <= 9 || (type >= 16 && type <= 21))) has_slice = 1;
            if (kept != start) memmove(p->data + kept, p->data + start, pos - start);
            kept += pos - start;
        }
    }
    if (!has_slice) return BM_INVALID_MEDIA;
    if (kept < p->size) av_shrink_packet(p, kept);
    return BM_OK;
}

static uint32_t lv_mux_header(LvMux *m);

static uint32_t lv_mux_open(LvMux *m, LvSource *source, const BmVideoOutput *t,
                            BmVideoSummary *summary) {
    m->summary = summary;
    if (!t->read_at || !t->write_at || !t->check_extent || t->index >= source->format->nb_streams ||
        t->action < 1 || t->action > 3) return BM_INVALID_REQUEST;
    /* Bound synthesized media even on a sparse, malicious timeline. */
    if (t->lead_us < 0 || t->lead_us > INT64_C(600000000)) return BM_UNSUPPORTED_LAYOUT;
    m->input = source->format->streams[t->index];
    const AVCodecParameters *p = m->input->codecpar;
    const char *name = avcodec_get_name(p->codec_id);
    if (t->codec.len != strlen(name) || t->codec.len > BM_TEXT ||
        memcmp(t->codec.bytes, name, t->codec.len) ||
        (t->action == 1 ? !lv_picture(m->input) : p->codec_type != AVMEDIA_TYPE_AUDIO))
        return BM_INVALID_REQUEST;
    if (m->input->time_base.num <= 0 || m->input->time_base.den <= 0 ||
        av_packet_side_data_get(p->coded_side_data, p->nb_coded_side_data,
                                AV_PKT_DATA_ENCRYPTION_INIT_INFO)) return BM_UNSUPPORTED_LAYOUT;
    if (t->action != 3 && (!p->extradata || p->extradata_size <= 0)) return BM_INVALID_MEDIA;
    if (p->codec_id == AV_CODEC_ID_FLAC && !flac_configuration(p)) return BM_INVALID_MEDIA;
    if (t->action == 1 && (p->width <= 0 || p->height <= 0)) return BM_INVALID_MEDIA;
    if (t->action != 1 && (p->sample_rate <= 0 || p->ch_layout.nb_channels <= 0))
        return BM_INVALID_MEDIA;
    m->original = avcodec_parameters_alloc();
    if (!m->original || avcodec_parameters_copy(m->original, p) < 0) return BM_BACKEND_FAILURE;
    m->target = t;
    m->last_dts = AV_NOPTS_VALUE;
    m->mkv = !strcmp(source->container, "matroska");
    m->sample_clock = t->action != 1 && (m->mkv || !strcmp(source->container, "flv"));
    if (t->action == 2 && m->sample_clock && p->codec_id == AV_CODEC_ID_FLAC) {
        m->flac_parser = av_parser_init(AV_CODEC_ID_FLAC);
        m->flac_context = avcodec_alloc_context3(NULL);
        if (!m->flac_parser || !m->flac_context ||
            avcodec_parameters_to_context(m->flac_context, p) < 0) return BM_UNAVAILABLE;
        m->flac_parser->flags = PARSER_FLAG_COMPLETE_FRAMES;
    }
    m->write = (LvReader){source->reader.request, t->opaque, t->read_at, 0, 0, 0};
    if (avformat_alloc_output_context2(&m->format, NULL, "mp4", "") < 0)
        return BM_UNAVAILABLE;
    AVFormatContext *f = m->format;
    f->flags |= AVFMT_FLAG_CUSTOM_IO;
    f->flags &= ~AVFMT_FLAG_AUTO_BSF;
    f->avoid_negative_ts = AVFMT_AVOID_NEG_TS_DISABLED;
    f->interrupt_callback = (AVIOInterruptCB){lv_cancel, (void *)source->reader.request};
    f->opaque = m;
    f->io_open = lv_reopen;
    f->io_close2 = lv_finish_read;
    f->strict_std_compliance = FF_COMPLIANCE_EXPERIMENTAL; /* dfLa in MP4 */
    uint8_t *buf = av_malloc(LV_BUFFER);
    if (!buf) return BM_BACKEND_FAILURE;
    f->pb = avio_alloc_context(buf, LV_BUFFER, 1, m, NULL, lv_write, lv_write_seek);
    if (!f->pb) { av_free(buf); return BM_BACKEND_FAILURE; }
    AVStream *dst = m->output = avformat_new_stream(f, NULL);
    if (!dst) return BM_BACKEND_FAILURE;
    if (t->action != 1) {
        uint32_t status = t->action == 2 ? lv_decoder_open(m, NULL) : lv_audio_open(m);
        if (status) return status;
    }
    if (t->action != 3) {
        if (avcodec_parameters_copy(dst->codecpar, p) < 0) return BM_BACKEND_FAILURE;
        dst->codecpar->codec_tag = 0;
        if (p->codec_id == AV_CODEC_ID_HEVC) {
            int complete;
            if (!lv_hvcc(p->extradata, p->extradata_size, NULL, &complete)) return BM_INVALID_MEDIA;
            if (!p->extradata[22]) {
                if (p->codec_tag != MKTAG('h','e','v','1')) return BM_INVALID_MEDIA;
                m->hev1 = av_mallocz(sizeof(*m->hev1));
                if (!m->hev1) return BM_BACKEND_FAILURE;
            }
            if (complete) dst->codecpar->codec_tag = MKTAG('h','v','c','1');
        }
        dst->time_base = m->input->time_base;
        if (t->action == 1) {
            dst->sample_aspect_ratio = m->input->sample_aspect_ratio;
            dst->avg_frame_rate = m->input->avg_frame_rate;
            AVRational rate = av_guess_frame_rate(source->format, m->input, NULL);
            if (rate.num > 0 && rate.den > 0)
                m->step = av_rescale_q(1, av_inv_q(rate), m->input->time_base);
            m->delay = p->video_delay;
            if (m->mkv && (m->delay < 0 || m->delay > LV_REORDER)) return BM_UNSUPPORTED_LAYOUT;
        }
    }
    /* An in-band configuration is not available until the first packet. */
    return m->hev1 ? BM_OK : lv_mux_header(m);
}

static uint32_t lv_mux_header(LvMux *m) {
    AVFormatContext *f = m->format;
    const BmVideoOutput *t = m->target;
    AVStream *dst = m->output;
    AVDictionary *options = NULL;
    /* Signed composition offsets keep the video media origin at zero even
     * for consumers which do not apply a nonzero video media edit. */
    const char *flags = t->action == 1 ? "+faststart+negative_cts_offsets" : "+faststart";
    int ret = av_dict_set(&options, "movflags", flags, 0);
    if (ret >= 0) ret = av_dict_set(&options, "use_editlist", "1", 0);
    if (ret >= 0) ret = av_dict_set(&options, "movie_timescale", "1000000", 0);
    if (ret >= 0) ret = avformat_write_header(f, &options);
    int unused = av_dict_count(options);
    av_dict_free(&options);
    if (ret < 0) return output_error(ret);
    if (unused) return BM_UNAVAILABLE;
    if (dst->time_base.num <= 0 || dst->time_base.den <= 0) return BM_BACKEND_FAILURE;
    return BM_OK;
}

/* Matroska has presentation timestamps, no independent decode timestamps.
 * Keep packet order. Use the smallest outstanding presentation time as the
 * next decode time after the signalled reordering depth. Only the leading
 * decode slots need extrapolation. There is no constant-rate PTS synthesis:
 * variable gaps and the original millisecond rounding survive the remux. */
static uint32_t lv_mkv_decode_time(LvMux *m, AVPacket *p) {
    if (m->received == 1) {
        m->first_pts = p->pts;
        if (p->duration > 0) m->step = p->duration;
    }
    if (m->step <= 0 || m->step > INT_MAX || p->pts < m->first_pts) return BM_UNSUPPORTED_LAYOUT;
    int i = m->pending++;
    while (i && m->order[i - 1] > p->pts) {
        m->order[i] = m->order[i - 1];
        i--;
    }
    if (i && m->order[i - 1] == p->pts) return BM_UNSUPPORTED_LAYOUT;
    m->order[i] = p->pts;
    if (m->pending <= m->delay) {
        p->dts = m->first_pts - (m->delay + 1 - m->pending) * m->step;
    } else {
        p->dts = m->order[0];
        m->pending--;
        memmove(m->order, m->order + 1, m->pending * sizeof(*m->order));
    }
    return BM_OK;
}

/* A first AAC packet in MKV or all FLAC packets in FLV can have no
 * duration. Recover the sample count, including a short final FLAC frame.
 * Accept only one millisecond of absolute error against the first sample
 * plus the complete running sample count. Never repair a discontinuity. */
static uint32_t lv_copy_samples(LvMux *m, AVPacket *p) {
    if (p->pts != p->dts) return BM_UNSUPPORTED_LAYOUT;
    int rate = m->original->sample_rate;
    AVRational base = {1, rate};
    int64_t duration = m->original->frame_size;
    if (m->flac_parser) {
        uint8_t *frame = NULL;
        int size = 0;
        m->flac_parser->duration = 0;
        int ret = av_parser_parse2(m->flac_parser, m->flac_context, &frame, &size,
                                   p->data, p->size, AV_NOPTS_VALUE, AV_NOPTS_VALUE, 0);
        if (ret != p->size || size != p->size) return BM_INVALID_MEDIA;
        duration = m->flac_parser->duration;
    }
    if (duration <= 0 || duration > 65536) return BM_UNSUPPORTED_LAYOUT;
    int64_t pos = av_rescale_q(p->pts, m->input->time_base, base);
    if (m->received == 1) m->first_sample = pos;
    int64_t delta = pos - m->first_sample - m->samples;
    int64_t tolerance = (rate + 999LL) / 1000;
    if (delta < -tolerance || delta > tolerance) return BM_UNSUPPORTED_LAYOUT;
    p->dts = p->pts = m->prefix_samples - m->target->start.skip_samples + m->samples;
    p->duration = duration;
    m->samples += duration;
    return lv_mux_packet(m, p, base);
}

static uint32_t lv_accept(LvMux *m, AVPacket *p) {
    if (!p->data || p->size <= 0 || (p->flags & AV_PKT_FLAG_CORRUPT)) return BM_INVALID_MEDIA;
    if (!lv_time(p->pts, m->input->time_base)) return BM_UNSUPPORTED_LAYOUT;
    for (int i = 0; i < p->side_data_elems; i++) {
        const AVPacketSideData *sd = &p->side_data[i];
        if (sd->type == AV_PKT_DATA_ENCRYPTION_INFO || sd->type == AV_PKT_DATA_PARAM_CHANGE ||
            (sd->type == AV_PKT_DATA_NEW_EXTRADATA && (!m->original->extradata ||
             sd->size != (size_t)m->original->extradata_size ||
             memcmp(sd->data, m->original->extradata, sd->size)))) return BM_UNSUPPORTED_LAYOUT;
    }
    if (!m->received) {
        BmVideoStart first = {0};
        uint32_t status = lv_packet_start(m->input, p, &first, m->mkv);
        if (status) return status;
        const BmVideoStart *expected = &m->target->start;
        if (first.source_start_us != expected->source_start_us ||
            first.skip_samples != expected->skip_samples ||
            first.silence_samples != expected->silence_samples) return BM_INVALID_MEDIA;
        m->first_pts = p->pts;
        if (m->mkv && m->target->action == 1 && lv_sparse_avc(m->input)) {
            if (!lv_first_avc(m->input, p, &m->delay, NULL) ||
                m->delay < 0 || m->delay > LV_REORDER) return BM_UNSUPPORTED_LAYOUT;
        }
        if (m->target->action == 2 && m->target->lead_us) {
            status = lv_prefix_packets(m);
            if (status) return status;
        }
    }
    if (m->hev1) {
        uint32_t status = lv_hev1_packet(m, p);
        if (!status && !m->received) status = lv_mux_header(m);
        if (status) return status;
    }
    m->received++;
    if (m->target->action != 1) {
        uint32_t status = lv_decode_audio(m, p);
        if (status || m->target->action == 3) return status;
    }
    if (m->sample_clock) return lv_copy_samples(m, p);
    if (!m->mkv && !lv_time(p->dts, m->input->time_base)) return BM_UNSUPPORTED_LAYOUT;
    if (m->target->action == 1) {
        if (m->mkv) {
            uint32_t status = lv_mkv_decode_time(m, p);
            if (status) return status;
        }
        if (p->duration <= 0) p->duration = m->step;
        if (!lv_time(p->duration, m->input->time_base) || p->pts < m->first_pts)
            return BM_UNSUPPORTED_LAYOUT;
        /* Preserve the first picture's decode lead. Shift every subsequent
         * DTS and PTS together. The first stts entry thereby includes the
         * hold, even if the next packet decoded is a future P-frame. */
        int64_t hold = av_rescale_q(m->target->lead_us, AV_TIME_BASE_Q, m->input->time_base);
        if (hold < 0 || hold > INT_MAX || p->duration <= 0) return BM_UNSUPPORTED_LAYOUT;
        p->pts -= m->first_pts;
        p->dts -= m->first_pts;
        if (m->received == 1) p->duration += hold;
        else { p->pts += hold; p->dts += hold; }
    } else {
        if (p->pts != p->dts) return BM_UNSUPPORTED_LAYOUT;
        AVRational base = {1, m->original->sample_rate};
        p->pts = p->dts = av_rescale_q(p->pts - m->first_pts, m->input->time_base, base);
        if (!lv_time(p->duration, m->input->time_base) || p->pts != m->samples)
            return BM_UNSUPPORTED_LAYOUT;
        p->duration = av_rescale_q(p->duration, m->input->time_base, base);
        if (p->duration <= 0 || p->duration > 65536) return BM_UNSUPPORTED_LAYOUT;
        p->pts = p->dts = m->prefix_samples - m->target->start.skip_samples + m->samples;
        m->samples += p->duration;
        return lv_mux_packet(m, p, base);
    }
    return lv_mux_packet(m, p, m->input->time_base);
}

static int32_t lv_check_cancel(void *opaque) {
    return lv_cancel((void *)((LvMux *)opaque)->write.request);
}

static int32_t lv_check_read(void *opaque, int64_t pos, uint8_t *data, uint32_t size) {
    const BmVideoOutput *t = ((LvMux *)opaque)->target;
    return t->read_at(t->opaque, pos, data, size);
}

/* A repair can trust its sample clock only while the original input
 * configuration still holds. Ordinary transcodes can change format. */
static int lv_input_config_valid(const LvMux *m) {
    return (m->target->action == 3 && !m->audio.repaired) ||
           same_decoder_config(m->original, m->input->codecpar);
}

static int lv_staged_config_valid(const LvMux *m, const AVCodecParameters *actual) {
    if (!m->hev1) return lv_same_mp4_config(m->original, actual);
    AVCodecParameters expected = *m->original;
    expected.extradata = m->hev1->config;
    expected.extradata_size = m->hev1->size;
    return actual->codec_tag == MKTAG('h','v','c','1') && same_decoder_config(&expected, actual);
}

static uint32_t lv_mux_finish(LvMux *m) {
    if (!m->received) return BM_INVALID_MEDIA;
    if (m->target->action == 2 && m->samples <= m->target->start.skip_samples)
        return BM_INVALID_MEDIA;
    if (m->target->action != 1) {
        uint32_t status = lv_decode_audio(m, NULL);
        if (status) return status;
    }
    if (!m->summary->packets) return BM_INVALID_MEDIA;
    if (!lv_input_config_valid(m)) return BM_UNSUPPORTED_LAYOUT;
    int ret = av_write_trailer(m->format);
    avio_flush(m->format->pb);
    if (m->write.failed || m->faststart.failed || m->format->pb->error < 0) return BM_IO;
    if (ret < 0) return output_error(ret);
    /* Check the configuration actually published by the MP4 muxer, using
     * only the private output reader. The host also performs its cache scan. */
    if (m->target->action != 3) {
        LvSource check = {0};
        const BmVideoInput *q = m->write.request;
        BmVideoInput staged = *q;
        staged.length = m->write.length;
        staged.opaque = m;
        staged.cancelled = lv_check_cancel;
        staged.read_at = lv_check_read;
        uint32_t status = lv_open(&check, &staged);
        if (!status && check.format->nb_streams != 1) status = BM_INVALID_MEDIA;
        if (!status && !lv_staged_config_valid(m, check.format->streams[0]->codecpar))
            status = BM_INVALID_MEDIA;
        if (!status && m->target->action == 1) {
            AVPacket *first = av_packet_alloc();
            AVRational base = check.format->streams[0]->time_base;
            if (!first) status = BM_BACKEND_FAILURE;
            else if (av_read_frame(check.format, first) < 0 || first->stream_index ||
                     first->pts || first->duration <= 0 || !lv_time(first->duration, base))
                status = BM_INVALID_MEDIA;
            else {
                BmVideoSummary *sum = m->summary;
                sum->first_frame_duration_us = av_rescale_q(first->duration, base, AV_TIME_BASE_Q);
                int64_t last = av_rescale_q(m->last_duration, m->output->time_base, AV_TIME_BASE_Q);
                sum->max_frame_duration_us = FFMAX(sum->max_frame_duration_us,
                                                    FFMAX(last, sum->first_frame_duration_us));
            }
            av_packet_free(&first);
        }
        status = lv_status(&check, status);
        lv_close(&check);
        if (status) return status;
    }
    return BM_OK;
}

uint32_t bm_video_split_v1(const BmVideoInput *q, const BmVideoOutput *outputs,
                          uint32_t count, BmVideoSummary *summaries) {
    if (!lv_valid(q) || !outputs || !summaries || !count || count > BM_STREAMS)
        return BM_INVALID_REQUEST;
    memset(summaries, 0, count * sizeof(*summaries));
    LvSource source = {0};
    LvMux *muxes = av_calloc(count, sizeof(*muxes));
    LvMux *by_index[BM_STREAMS] = {0};
    AVPacket *packet = av_packet_alloc();
    if (!packet || !muxes) { av_packet_free(&packet); av_free(muxes); return BM_BACKEND_FAILURE; }
    uint32_t status = lv_open(&source, q);
    if (status) goto done;
    status = lv_extent(&source);
    if (status) goto done;
    unsigned streams = source.format->nb_streams;
    for (uint32_t i = 0; i < count; ++i) {
        uint32_t index = outputs[i].index;
        if (index >= streams || by_index[index]) { status = BM_INVALID_REQUEST; goto done; }
        by_index[index] = &muxes[i];
        status = lv_mux_open(&muxes[i], &source, &outputs[i], &summaries[i]);
        status = lv_track_status(source.format->streams[index], status, &summaries[i].status);
        if (status) goto done;
    }
    for (;;) {
        if (lv_cancel((void *)q)) { status = BM_CANCELLED; goto done; }
        int ret = av_read_frame(source.format, packet);
        if (ret == AVERROR_EOF) break;
        if (ret < 0) { status = error_status(ret); goto done; }
        q->packet(q->opaque);
        if (source.format->nb_streams != streams || packet->stream_index < 0 ||
            (unsigned)packet->stream_index >= streams) { status = BM_INVALID_MEDIA; goto done; }
        LvMux *m = by_index[packet->stream_index];
        if (m && !m->summary->status) {
            status = lv_accept(m, packet);
            status = lv_track_status(m->input, status, &m->summary->status);
        }
        av_packet_unref(packet);
        if (status) goto done;
    }
    status = lv_status(&source, BM_OK);
    for (uint32_t i = 0; !status && i < count; ++i) {
        if (summaries[i].status) continue;
        status = lv_mux_finish(&muxes[i]);
        status = lv_track_status(muxes[i].input, status, &summaries[i].status);
    }
done:
    status = lv_status(&source, status);
    for (uint32_t i = 0; i < count; ++i) lv_mux_close(&muxes[i]);
    av_free(muxes);
    av_packet_free(&packet);
    lv_close(&source);
    return status;
}
