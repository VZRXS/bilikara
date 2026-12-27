// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* Included after cast_mux.c: shared descriptor decoder/resampler/AAC encoder
 * and bounded MP4 staging I/O. No video, DSP, publication or network I/O. */
typedef struct {
    Call *call;
    AVIOContext *file;
    uint64_t limit, extent;
} EarWriter;

uint32_t bm_ear_info_v1(uint32_t size,BmEarInfo *info) {
    if(!info || size!=sizeof(*info) || !compatible() ||
       !av_guess_format("mp4",NULL,NULL) || !avcodec_find_encoder(AV_CODEC_ID_AAC) ||
       swresample_version()!=LIBSWRESAMPLE_VERSION_INT ||
       strcmp(swresample_configuration(),BM_BUILD_CONFIG)) return BM_UNAVAILABLE;
    *info=(BmEarInfo){1,sizeof(BmEarRequest),sizeof(BmEarResult)};
    return BM_OK;
}
static int ear_write(void *opaque,const uint8_t *bytes,int size) {
    EarWriter *w=opaque;
    if(interrupted(w->call)) return AVERROR_EXIT;
    return bounded_file_write(w->file,w->limit,&w->extent,bytes,size);
}
static int64_t ear_seek(void *opaque,int64_t offset,int whence) {
    EarWriter *w=opaque;
    if(interrupted(w->call)) return AVERROR_EXIT;
    return bounded_file_seek(w->file,w->limit,w->extent,offset,whence);
}
uint32_t bm_ear_audio_v1(const BmEarRequest *q,BmEarResult *r) {
    if(!r) return BM_INVALID_REQUEST;
    memset(r,0,sizeof(*r));
    if(!q || !q->input.cancelled || q->input.fd<0 || !q->staging_path ||
       !q->max_bytes || q->max_bytes>INT64_MAX) return BM_INVALID_REQUEST;
    BmEarInfo info;
    if(bm_ear_info_v1(sizeof(info),&info)) return BM_UNAVAILABLE;
    CastInput input={0};
    AVFormatContext *out=NULL;
    AVIOContext *io=NULL;
    AVDictionary *options=NULL;
    EarWriter writer={.call=&input.call,.limit=q->max_bytes};
    RemuxOutput scope={.input=&input.call,.path=q->staging_path};
    uint32_t status=cast_audio_transcode_open(&input,&q->input,0);
    int ret=0;
    if(status) goto done;
    const AVCodecParameters *source=((CastAudio *)input.state)->sources[0].input.config;
    if(av_packet_side_data_get(source->coded_side_data,source->nb_coded_side_data,AV_PKT_DATA_ENCRYPTION_INIT_INFO)) {
        status=BM_UNSUPPORTED_LAYOUT;goto done;
    }
#ifdef _WIN32
    status=bm_empty_distinct_output(q->input.fd,q->staging_path);
#else
    struct stat a,b;
    if(q->staging_path[0]!='/') status=BM_INVALID_REQUEST;
    else if(fstat(q->input.fd,&a)||stat(q->staging_path,&b)) status=BM_IO;
    else if(!S_ISREG(b.st_mode)||b.st_size || (a.st_dev==b.st_dev&&a.st_ino==b.st_ino)) status=BM_INVALID_REQUEST;
#endif
    if(status) goto done;
    ret=avformat_alloc_output_context2(&out,NULL,"mp4",q->staging_path);
    if(ret<0) goto failed;
    if(!out) {status=BM_BACKEND_FAILURE;goto done;}
    out->flags|=AVFMT_FLAG_CUSTOM_IO;
    out->flags&=~AVFMT_FLAG_AUTO_BSF;
    out->avoid_negative_ts=AVFMT_AVOID_NEG_TS_DISABLED;
    AVStream *stream=avformat_new_stream(out,NULL);
    if(!stream) {status=BM_BACKEND_FAILURE;goto done;}
    ret=avcodec_parameters_copy(stream->codecpar,input.format->streams[0]->codecpar);
    if(ret<0) goto failed;
    stream->codecpar->codec_tag=0;stream->time_base=(AVRational){1,CAST_AUDIO_RATE};
    ret=open_staging_output(out,&scope,&writer.file);
    if(ret<0) goto failed;
    uint8_t *buffer=av_malloc(32768);
    if(!buffer) {status=BM_BACKEND_FAILURE;goto done;}
    io=avio_alloc_context(buffer,32768,1,&writer,NULL,ear_write,ear_seek);
    if(!io) {av_free(buffer);status=BM_BACKEND_FAILURE;goto done;}
    out->pb=io;
    av_dict_set(&options,"movflags","+faststart",0);
    av_dict_set(&options,"use_editlist","1",0);
    /* Avoid millisecond rounding of the audible tail in the movie edit list. */
    av_dict_set(&options,"movie_timescale","48000",0);
    ret=avformat_write_header(out,&options);
    if(ret<0) goto failed;
    if(av_dict_count(options)) {status=BM_UNAVAILABLE;goto done;}
    int64_t last=INT64_MIN;
    while((ret=cast_read(&input))>0) {
        AVPacket *p=input.packet;
        CastAudio *audio=input.state;
        if(p->pts==AV_NOPTS_VALUE || p->dts==AV_NOPTS_VALUE || p->dts<=last || p->duration<=0) {
            status=BM_INVALID_MEDIA;goto done;
        }
        last=p->dts;
        /* Preserve negative priming PTS. MP4's edit list maps audible sample 0
         * to time 0; clip only tail padding, never shift the source timeline. */
        if(audio->draining && p->pts+p->duration>audio->sent)
            p->duration=FFMAX(0,audio->sent-p->pts);
        if(!p->duration) {av_packet_unref(p);continue;}
        av_packet_rescale_ts(p,input.format->streams[0]->time_base,stream->time_base);
        p->stream_index=0;p->pos=-1;
        ret=av_write_frame(out,p);
        av_packet_unref(p);avio_flush(io);
        if(ret<0 || io->error<0) {if(ret>=0) ret=io->error;goto failed;}
        r->packets++;
    }
    if(ret<0) goto failed;
    r->frames=(uint64_t)((CastAudio *)input.state)->sent;
    if(!r->frames || r->frames>UINT64_C(21600)*CAST_AUDIO_RATE || !r->packets) {status=BM_INVALID_MEDIA;goto done;}
    ret=av_write_trailer(out);avio_flush(io);
    if(ret<0 || io->error<0) {if(ret>=0) ret=io->error;goto failed;}
    if(scope.denied_open || scope.close_error) {status=BM_IO;goto done;}
    if(interrupted(&input.call)) {status=BM_CANCELLED;goto done;}
    r->sample_rate=CAST_AUDIO_RATE;r->channels=2;r->complete=1;
    goto done;
failed:
    status=interrupted(&input.call)?BM_CANCELLED:(io&&io->error<0?output_error(io->error):error_status(ret));
done:
    av_dict_free(&options);
    if(out) {out->pb=NULL;avformat_free_context(out);}
    if(io) {av_freep(&io->buffer);avio_context_free(&io);}
    if(writer.file && avio_close(writer.file)<0 && status==BM_OK) status=BM_IO;
    cast_close(&input);
    r->bytes=writer.extent;r->status=status;
    if(status) r->complete=0;
    return BM_OK;
}
