// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Included by local_video_split.c. Each audio track gets a decoder. Only
 * conversions need a resampler and AAC encoder. Never open a video encoder. */
#define LV_RATE 48000
#define LV_SAMPLES 1024
#define LV_HEADROOM 0.92

/* Encode an all-zero LC block at the original rate and channel count. Use
 * a steady-state access unit, not the priming packet with the encoder tag.
 * The original AudioSpecificConfig and every original byte remain intact. */
static uint32_t lv_prefix_packets(LvMux *m) {
    const AVCodecParameters *p = m->original;
    /* The output's single leading edit cannot trim the original audio in
     * the middle of a stream. Refuse an incompatible copy request. */
    if (!lv_aac_silence(p, m->target->start.skip_samples, m->mkv)) return BM_UNSUPPORTED_LAYOUT;
    const AVCodec *codec = avcodec_find_encoder(AV_CODEC_ID_AAC);
    if (!codec) return BM_UNAVAILABLE;
    AVCodecContext *e = avcodec_alloc_context3(codec);
    AVFrame *frame = av_frame_alloc();
    AVPacket *packet = av_packet_alloc();
    uint32_t status = BM_BACKEND_FAILURE;
    if (!e || !frame || !packet) goto done;
    e->time_base = (AVRational){1, p->sample_rate};
    e->sample_rate = frame->sample_rate = p->sample_rate;
    e->sample_fmt = AV_SAMPLE_FMT_FLTP;
    frame->format = e->sample_fmt;
    e->profile = AV_PROFILE_AAC_LOW;
    e->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    e->thread_count = 1;
    av_channel_layout_default(&e->ch_layout, p->ch_layout.nb_channels);
    if (avcodec_open2(e, codec, NULL) < 0 || e->frame_size != LV_SAMPLES ||
        e->extradata_size < 2 || memcmp(e->extradata, p->extradata, 2)) {
        status = BM_UNSUPPORTED_LAYOUT;
        goto done;
    }
    frame->nb_samples = LV_SAMPLES;
    if (av_channel_layout_copy(&frame->ch_layout, &e->ch_layout) < 0 ||
        av_frame_get_buffer(frame, 0) < 0 ||
        av_samples_set_silence(frame->extended_data, 0, LV_SAMPLES,
                               e->ch_layout.nb_channels, e->sample_fmt) < 0) goto done;
    for (int i = 0; i < 4; ++i) {
        frame->pts = i * LV_SAMPLES;
        if (avcodec_send_frame(e, frame) < 0) goto done;
        int ret = avcodec_receive_packet(e, packet);
        if (ret == AVERROR(EAGAIN)) continue;
        if (ret < 0) goto done;
        if (packet->pts >= 0) break;
        av_packet_unref(packet);
    }
    if (packet->size <= 0 || packet->duration != LV_SAMPLES) goto done;
    int64_t count = av_rescale(m->target->lead_us, p->sample_rate,
                               INT64_C(1000000) * LV_SAMPLES);
    if (count <= 0) { status = BM_UNSUPPORTED_LAYOUT; goto done; }
    for (int64_t i = 0; i < count; ++i) {
        packet->pts = packet->dts = i * LV_SAMPLES - m->target->start.skip_samples;
        packet->duration = LV_SAMPLES;
        status = lv_mux_packet(m, packet, e->time_base);
        if (status) goto done;
    }
    m->prefix_samples = count * LV_SAMPLES;
done:
    av_packet_free(&packet);
    av_frame_free(&frame);
    avcodec_free_context(&e);
    return status;
}

static void lv_audio_close(LvAudio *a) {
    avcodec_free_context(&a->decoder);
    avcodec_free_context(&a->encoder);
    swr_free(&a->swr);
    av_frame_free(&a->decoded);
    av_frame_free(&a->converted);
    av_frame_free(&a->block);
    av_packet_free(&a->packet);
    if (a->fifo) av_audio_fifo_free(a->fifo);
}

/* Use actual speaker labels. Only an unspecified order permits a count-based
 * default. Do not silently omit speakers with no stereo route in swr. */
static int lv_layout(const AVChannelLayout *input, AVChannelLayout *layout) {
    if (!av_channel_layout_check(input)) return 0;
    if (input->order == AV_CHANNEL_ORDER_UNSPEC)
        av_channel_layout_default(layout, input->nb_channels);
    else if (input->order == AV_CHANNEL_ORDER_NATIVE) *layout = *input;
    else return 0;
    uint64_t supported = AV_CH_LAYOUT_7POINT1 | AV_CH_BACK_CENTER |
                         AV_CH_FRONT_LEFT_OF_CENTER | AV_CH_FRONT_RIGHT_OF_CENTER |
                         AV_CH_TOP_FRONT_LEFT | AV_CH_TOP_FRONT_RIGHT;
    return layout->order == AV_CHANNEL_ORDER_NATIVE && !(layout->u.mask & ~supported);
}

static uint32_t lv_decoder_open(LvMux *m, const AVChannelLayout *layout) {
    LvAudio *a = &m->audio;
    AVCodecParameters *p = m->original;
    const AVCodec *decoder = avcodec_find_decoder(p->codec_id);
    if (!decoder) return BM_UNSUPPORTED_CODEC;
    AVCodecContext *d = a->decoder = avcodec_alloc_context3(decoder);
    a->decoded = av_frame_alloc();
    if (!d || !a->decoded) return BM_BACKEND_FAILURE;
    if (avcodec_parameters_to_context(d, p) < 0) return BM_BACKEND_FAILURE;
    if (layout) d->ch_layout = *layout;
    d->thread_count = 1;
    d->pkt_timebase = m->input->time_base;
    d->err_recognition = AV_EF_CRCCHECK | AV_EF_BITSTREAM | AV_EF_BUFFER | AV_EF_EXPLODE;
    int ret = avcodec_open2(d, decoder, NULL);
    return ret < 0 ? error_status(ret) : BM_OK;
}

static uint32_t lv_audio_open(LvMux *m) {
    LvAudio *a = &m->audio;
    AVCodecParameters *p = m->original;
    AVChannelLayout layout = {0};
    if (p->sample_rate < 8000 || p->sample_rate > 192000 ||
        !lv_layout(&p->ch_layout, &layout)) return BM_UNSUPPORTED_LAYOUT;
    uint32_t status = lv_decoder_open(m, &layout);
    if (status) return status;
    const AVCodec *encoder = avcodec_find_encoder(AV_CODEC_ID_AAC);
    if (!encoder) return BM_UNSUPPORTED_CODEC;
    AVCodecContext *e = a->encoder = avcodec_alloc_context3(encoder);
    a->converted = av_frame_alloc();
    a->block = av_frame_alloc();
    a->packet = av_packet_alloc();
    if (!e || !a->converted || !a->block || !a->packet) return BM_BACKEND_FAILURE;
    e->thread_count = 1;
    e->sample_fmt = AV_SAMPLE_FMT_FLTP;
    e->sample_rate = LV_RATE;
    e->time_base = (AVRational){1, LV_RATE};
    e->ch_layout = p->ch_layout.nb_channels == 1 ?
        (AVChannelLayout)AV_CHANNEL_LAYOUT_MONO : (AVChannelLayout)AV_CHANNEL_LAYOUT_STEREO;
    e->profile = AV_PROFILE_AAC_LOW;
    e->bit_rate = 96000 * e->ch_layout.nb_channels;
    e->flags |= AV_CODEC_FLAG_GLOBAL_HEADER;
    if (avcodec_open2(e, encoder, NULL) < 0 || e->frame_size != LV_SAMPLES ||
        e->initial_padding != LV_SAMPLES) return BM_UNAVAILABLE;
    m->output->time_base = e->time_base;
    if (avcodec_parameters_from_context(m->output->codecpar, e) < 0) return BM_BACKEND_FAILURE;
    a->fifo = av_audio_fifo_alloc(e->sample_fmt, e->ch_layout.nb_channels, LV_SAMPLES);
    if (!a->fifo) return BM_BACKEND_FAILURE;
    a->block->format = e->sample_fmt;
    a->block->sample_rate = e->sample_rate;
    a->block->nb_samples = LV_SAMPLES;
    if (av_channel_layout_copy(&a->block->ch_layout, &e->ch_layout) < 0 ||
        av_frame_get_buffer(a->block, 0) < 0) return BM_BACKEND_FAILURE;
    a->priming = 1;
    return BM_OK;
}

static uint32_t lv_encode(LvMux *m, AVFrame *frame) {
    LvAudio *a = &m->audio;
    int ret = avcodec_send_frame(a->encoder, frame);
    if (ret < 0) return error_status(ret);
    for (;;) {
        if (lv_cancel((void *)m->write.request)) return BM_CANCELLED;
        AVPacket *p = a->packet;
        ret = avcodec_receive_packet(a->encoder, p);
        if (ret == AVERROR(EAGAIN) && frame) return BM_OK;
        if (ret == AVERROR_EOF && !frame) return BM_OK;
        if (ret < 0) return error_status(ret);
        /* Pass through the complete preroll, trimmed in the media edit. */
        if (a->priming) {
            if (p->pts != -LV_SAMPLES || p->duration != LV_SAMPLES)
                return BM_UNSUPPORTED_LAYOUT;
            a->priming = 0;
        }
        uint32_t status = lv_mux_packet(m, p, a->encoder->time_base);
        av_packet_unref(p);
        if (status) return status;
    }
}

/* Keep at most a partial encoder block between resampler calls. A short
 * final block is passed with its real duration, never rounded up to 1024. */
static uint32_t lv_blocks(LvMux *m, int final) {
    LvAudio *a = &m->audio;
    int n;
    while ((n = av_audio_fifo_size(a->fifo)) >= LV_SAMPLES || (final && n > 0)) {
        n = FFMIN(n, LV_SAMPLES);
        AVFrame *block = a->block;
        if (av_frame_make_writable(block) < 0) return BM_BACKEND_FAILURE;
        if (av_audio_fifo_read(a->fifo, (void **)block->extended_data, n) != n)
            return BM_BACKEND_FAILURE;
        block->nb_samples = n;
        block->pts = a->submitted;
        a->submitted += n;
        uint32_t status = lv_encode(m, block);
        if (status) return status;
    }
    return final ? lv_encode(m, NULL) : BM_OK;
}

/* Feed bounded chunks, including a fractional final block which the first
 * real samples complete. Input timestamps still use the source sample
 * clock. The encoder clock starts at zero even for a common nonzero origin. */
static uint32_t lv_prefix_pcm(LvMux *m) {
    LvAudio *a = &m->audio;
    int64_t left = av_rescale(m->target->lead_us, LV_RATE, AV_TIME_BASE);
    while (left > 0) {
        if (lv_cancel((void *)m->write.request)) return BM_CANCELLED;
        int n = (int)FFMIN(left, LV_SAMPLES);
        AVFrame *block = a->block;
        if (av_frame_make_writable(block) < 0 ||
            av_samples_set_silence(block->extended_data, 0, n, block->ch_layout.nb_channels,
                                   a->encoder->sample_fmt) < 0 ||
            av_audio_fifo_write(a->fifo, (void **)block->extended_data, n) != n)
            return BM_BACKEND_FAILURE;
        uint32_t status = lv_blocks(m, 0);
        if (status) return status;
        left -= n;
    }
    return BM_OK;
}

/* A float-to-float swr conversion otherwise allows unbounded sums. For
 * conventional stereo, send center to both sides and surrounds to the
 * corresponding side at -3 dB relative to the fronts. Exclude LFE. Scale
 * both rows together, leaving room for resampling and AAC reconstruction. */
static int lv_stereo_mix(SwrContext *swr) {
    double level = sqrt(0.5);
    return av_opt_set_double(swr, "center_mix_level", level, 0) >= 0 &&
           av_opt_set_double(swr, "surround_mix_level", level, 0) >= 0 &&
           av_opt_set_double(swr, "lfe_mix_level", 0, 0) >= 0 &&
           av_opt_set_double(swr, "rematrix_maxval", LV_HEADROOM, 0) >= 0;
}

/* A lossy input decoder can itself exceed full scale. Reduce an exceptional
 * block with a single gain on both channels instead of clipping samples. */
static int lv_stereo_peak(AVFrame *out, int n) {
    float peak = 0;
    for (int c = 0; c < 2; c++) {
        const float *plane = (const float *)out->extended_data[c];
        for (int i = 0; i < n; i++) {
            if (!isfinite(plane[i])) return 0;
            peak = FFMAX(peak, fabsf(plane[i]));
        }
    }
    if (peak > LV_HEADROOM) {
        float gain = (float)(LV_HEADROOM / peak);
        for (int c = 0; c < 2; c++) {
            float *plane = (float *)out->extended_data[c];
            for (int i = 0; i < n; i++) plane[i] *= gain;
        }
    }
    return 1;
}

static uint32_t lv_convert(LvMux *m, AVFrame *input) {
    LvAudio *a = &m->audio;
    AVCodecContext *d = a->decoder, *e = a->encoder;
    int surround = m->original->ch_layout.nb_channels > 2;
    if (input) {
        if (input->format != d->sample_fmt ||
            !lv_time(input->pts, d->pkt_timebase)) return BM_INVALID_MEDIA;
        AVChannelLayout layout = {0};
        if (!lv_layout(&input->ch_layout, &layout) ||
            layout.nb_channels != m->original->ch_layout.nb_channels ||
            (a->received && a->input_mask != layout.u.mask)) return BM_UNSUPPORTED_LAYOUT;
        int64_t pos = av_rescale_q(input->pts, d->pkt_timebase, e->time_base);
        if (!a->received) {
            a->start = pos;
            a->input_mask = layout.u.mask;
            int ret = swr_alloc_set_opts2(&a->swr, &e->ch_layout, e->sample_fmt, LV_RATE,
                                          &layout, d->sample_fmt, input->sample_rate, 0, NULL);
            if (ret < 0 || (surround && !lv_stereo_mix(a->swr)) || swr_init(a->swr) < 0)
                return BM_UNSUPPORTED_LAYOUT;
            uint32_t status = lv_prefix_pcm(m);
            if (status) return status;
        }
        /* Compare with the running sample clock. Rounding is bounded at
         * every frame, so a succession of gaps cannot accumulate silently. */
        int64_t delta = pos - a->start - av_rescale(a->received, LV_RATE, input->sample_rate);
        if (delta < -48 || delta > 48) return BM_UNSUPPORTED_LAYOUT;
        a->received += input->nb_samples;
    }
    if (!a->swr) return BM_INVALID_MEDIA;
    do {
        int capacity = swr_get_out_samples(a->swr, input ? input->nb_samples : 0);
        if (capacity < 0 || capacity > 524288) return BM_INVALID_MEDIA;
        if (!capacity) break;
        AVFrame *out = a->converted;
        av_frame_unref(out);
        out->format = e->sample_fmt;
        out->sample_rate = LV_RATE;
        out->nb_samples = capacity;
        if (av_channel_layout_copy(&out->ch_layout, &e->ch_layout) < 0 ||
            av_frame_get_buffer(out, 0) < 0) return BM_BACKEND_FAILURE;
        int n = swr_convert(a->swr, out->extended_data, capacity,
                            input ? (const uint8_t **)input->extended_data : NULL,
                            input ? input->nb_samples : 0);
        if (n < 0) return error_status(n);
        if (!n) break;
        if (surround && !lv_stereo_peak(out, n)) return BM_INVALID_MEDIA;
        if (av_audio_fifo_write(a->fifo, (void **)out->extended_data, n) != n)
            return BM_BACKEND_FAILURE;
        uint32_t status = lv_blocks(m, 0);
        if (status) return status;
    } while (!input);
    return input ? BM_OK : lv_blocks(m, 1);
}

/* Only a decoder's invalid payload in a complete, unflagged LC access unit
 * can be concealed. Never retry a demux, I/O, layout or configuration error.
 * Keep the input sample clock through swr, including a trimmed last block. */
static uint32_t lv_audio_error(LvMux *m, const AVPacket *p, int error, int64_t before) {
    LvAudio *a = &m->audio;
    /* The AAC decoder also reports private parse errors, e.g. when a
     * partially erased packet looks like ADTS. Scope this to send/receive
     * on an open AAC decoder. lv_status checks the caller's cancel flag. */
    uint32_t failure = error_status(error);
    if (m->original->codec_id != AV_CODEC_ID_AAC || failure == BM_IO ||
        error == AVERROR(ENOMEM) || error == AVERROR_EXIT) return failure;
    if (!p || before != a->received || before < 2 * LV_SAMPLES ||
        !lv_fixed_lc(m->original) || p->pts != p->dts ||
        (p->flags & (AV_PKT_FLAG_DISCARD | AV_PKT_FLAG_CORRUPT)) ||
        !lv_time(p->duration, m->input->time_base) || p->duration < 0)
        return BM_INVALID_MEDIA;
    int rate = m->original->sample_rate;
    uint64_t elapsed = (uint64_t)before + m->target->start.skip_samples;
    if (elapsed % LV_SAMPLES || m->received != elapsed / LV_SAMPLES + 1)
        return BM_INVALID_MEDIA;
    if (a->repaired && before - a->last_repair_end < rate) return BM_INVALID_MEDIA;
    AVRational base = {1, rate};
    int64_t at = av_rescale_q(p->pts - m->first_pts, m->input->time_base, base);
    int64_t n = av_rescale_q(p->duration, m->input->time_base, base);
    int64_t delta = at - m->target->start.skip_samples - before;
    if (m->sample_clock) {
        /* MKV/FLV have millisecond timestamps and may omit duration. */
        int64_t tolerance = (rate + 999LL) / 1000;
        if (delta < -tolerance || delta > tolerance ||
            (n && (n < LV_SAMPLES - tolerance || n > LV_SAMPLES + tolerance)))
            return BM_INVALID_MEDIA;
        n = LV_SAMPLES;
    } else if (delta || n <= 0 || n > LV_SAMPLES ||
               av_compare_ts(n, base, p->duration, m->input->time_base)) {
        return BM_INVALID_MEDIA;
    }
    /* mov.c can also mark the short final packet with discard padding.
     * Accept only an exact duplicate of the duration, never a second edit. */
    if (p->side_data_elems) {
        size_t size = 0;
        const uint8_t *trim = av_packet_get_side_data(p, AV_PKT_DATA_SKIP_SAMPLES, &size);
        if (p->side_data_elems != 1 || !trim || size != 10 || n == LV_SAMPLES ||
            AV_RL32(trim) || AV_RL32(trim + 4) != (uint32_t)(LV_SAMPLES - n) ||
            trim[8] || trim[9]) return BM_INVALID_MEDIA;
    }
    if (m->target->action == 2) return BM_VIDEO_RETRY_AAC;
    if (!a->swr || !a->input_mask || a->decoder->sample_rate != rate ||
        a->decoder->ch_layout.nb_channels != m->original->ch_layout.nb_channels)
        return BM_INVALID_MEDIA;

    avcodec_flush_buffers(a->decoder);
    AVFrame *silence = a->decoded;
    av_frame_unref(silence);
    silence->format = a->decoder->sample_fmt;
    silence->sample_rate = rate;
    silence->nb_samples = (int)n;
    silence->pts = p->pts;
    if (av_channel_layout_from_mask(&silence->ch_layout, a->input_mask) < 0 ||
        av_frame_get_buffer(silence, 0) < 0 ||
        av_samples_set_silence(silence->extended_data, 0, (int)n,
                               silence->ch_layout.nb_channels, silence->format) < 0)
        return BM_BACKEND_FAILURE;
    uint32_t status = lv_convert(m, silence);
    av_frame_unref(silence);
    a->repaired++;
    a->last_repair_end = a->received;
    a->short_repair = n < LV_SAMPLES;
    return status;
}

static uint32_t lv_decode_audio(LvMux *m, const AVPacket *packet) {
    LvAudio *a = &m->audio;
    int copy = m->target->action == 2;
    int64_t before = a->received;
    if (packet && a->short_repair) return BM_INVALID_MEDIA;
    int ret = avcodec_send_packet(a->decoder, packet);
    if (ret < 0) return lv_audio_error(m, packet, ret, before);
    for (;;) {
        if (lv_cancel((void *)m->write.request)) return BM_CANCELLED;
        AVFrame *frame = a->decoded;
        ret = avcodec_receive_frame(a->decoder, frame);
        if (ret == AVERROR(EAGAIN) && packet) return BM_OK;
        if (ret == AVERROR_EOF && !packet) {
            if (copy) return a->received ? BM_OK : BM_INVALID_MEDIA;
            /* Count audible input, never padding or a claimed file length.
             * Charge a short last repair as one full LC access unit. */
            if (a->repaired > a->received / (100 * LV_SAMPLES)) return BM_INVALID_MEDIA;
            return lv_convert(m, NULL);
        }
        if (ret < 0) return lv_audio_error(m, packet, ret, before);
        if (frame->decode_error_flags || (frame->flags & AV_FRAME_FLAG_CORRUPT) ||
            frame->nb_samples <= 0 || frame->nb_samples > 65536 ||
            frame->sample_rate != m->original->sample_rate) return BM_INVALID_MEDIA;
        /* A damaged AAC packet or FLAC frame can have a valid container
         * timestamp and size. Check it here, then mux the original bytes. */
        uint32_t status = BM_OK;
        if (copy) {
            if (frame->ch_layout.nb_channels != m->original->ch_layout.nb_channels)
                return BM_UNSUPPORTED_LAYOUT;
            a->received += frame->nb_samples;
        } else status = lv_convert(m, frame);
        av_frame_unref(frame);
        if (status) return status;
    }
}
