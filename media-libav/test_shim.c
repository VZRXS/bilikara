/* Test-only inclusion exercises pinned AVERROR mappings and the deny callback;
 * these helpers are not extra companion exports. Real success uses Rust tests. */
#include <libavformat/avformat.h>
/* Private compile-time seam: inject only after successful real reads. This is
 * lifecycle/error handling evidence, not proof of real-media rejection. */
static unsigned reads, inject_after;
static int inject_error, inject_corrupt, stop_after;
static unsigned remux_fault;
static int *stop_flag;
static int test_read_frame(AVFormatContext *s, AVPacket *p) {
    if (inject_after && reads == inject_after && inject_error) return inject_error;
    int ret = av_read_frame(s, p);
    if (ret >= 0) {
        reads++;
        if (inject_after && reads == inject_after && inject_corrupt) p->flags |= AV_PKT_FLAG_CORRUPT;
        if (remux_fault == 5 && reads == 3) p->dts = AV_NOPTS_VALUE;
        if (remux_fault == 7 && reads == 3) s->streams[p->stream_index]->nb_frames += 1;
        if (remux_fault == 6 && reads == 3) {
            AVCodecParameters *par = s->streams[p->stream_index]->codecpar;
            uint8_t *side = av_packet_new_side_data(p, AV_PKT_DATA_NEW_EXTRADATA, par->extradata_size);
            if (!side) return AVERROR(ENOMEM);
            par->extradata[par->extradata_size - 1] ^= 1;
            memcpy(side, par->extradata, par->extradata_size);
        }
        if (stop_after && reads == (unsigned)stop_after) *stop_flag = 1;
    }
    return ret;
}
static unsigned remux_writes;
static void (*remux_checkpoint)(void *);
static void *remux_opaque;
static int test_write_frame(AVFormatContext *s, AVPacket *p) {
    int packet = p != NULL;
    int ret = av_interleaved_write_frame(s, p);
    if (ret >= 0 && packet && ++remux_writes == 3 && remux_fault == 1)
        remux_checkpoint(remux_opaque);
    return ret;
}
static int test_write_trailer(AVFormatContext *s) {
    int ret = av_write_trailer(s);
    return ret >= 0 && remux_fault == 2 ? AVERROR(EIO) : ret;
}
#include "test_l2.c"
#define av_read_frame test_read_frame
#define av_interleaved_write_frame test_write_frame
#define av_write_trailer test_write_trailer
#define avcodec_find_encoder_by_name test_find_encoder
#define avcodec_alloc_context3 test_alloc_context
#define avcodec_free_context test_free_context
#define avcodec_open2 test_open_codec
#define avcodec_send_frame test_send_frame
#define avcodec_receive_packet test_receive_packet
#include "probe.c"
#undef av_read_frame
#undef av_interleaved_write_frame
#undef av_write_trailer
#undef avcodec_find_encoder_by_name
#undef avcodec_alloc_context3
#undef avcodec_free_context
#undef avcodec_open2
#undef avcodec_send_frame
#undef avcodec_receive_packet
#include <assert.h>
#include <stdio.h>

static int cancelled(void *opaque) { return *(int *)opaque; }

/* Only the private test companion exports this setter. No test flags/env
 * handling are linked into the real companion or its negotiated schema. */
BM_EXPORT void bm_test_remux_fault(uint32_t mode, void (*checkpoint)(void *), void *opaque) {
    remux_fault = mode; remux_writes = 0;
    remux_checkpoint = checkpoint; remux_opaque = opaque;
    reads = 0; inject_after = mode == 3 || mode == 4 ? 3 : 0;
    inject_error = mode == 3 ? AVERROR(EIO) : 0;
    inject_corrupt = mode == 4; stop_after = 0;
}

static void scan_tests(void) {
    BmScanInfo info;
    assert(bm_scan_info_v1(sizeof(info), &info) == BM_OK);
    assert(bm_scan_info_v1(sizeof(info)-1, &info) == BM_UNAVAILABLE);
    assert(info.schema == 1 && info.result_size == sizeof(BmScanResult));
    BmScanResult r = { .selected_count = 1 };
    r.selected.present = BM_SCAN_BASE;
    AVPacket *p = av_packet_alloc();
    assert(p && av_new_packet(p, 7) == 0);
    p->pts = -5; p->dts = AV_NOPTS_VALUE;
    p->flags = AV_PKT_FLAG_KEY | AV_PKT_FLAG_DISCARD;
    assert(accumulate(&r, p) == BM_OK);
    p->pts = -10; p->dts = -12; p->flags = AV_PKT_FLAG_CORRUPT;
    assert(accumulate(&r, p) == BM_OK);
    assert(r.selected.packet_count == 2 && r.selected.payload_bytes == 14);
    assert(r.selected.corrupt_packets == 1 && r.selected.pts_min == -10 && r.selected.pts_max == -5);
    assert(r.selected.dts_min == -12 && r.selected.dts_max == -12);
    p->stream_index = 1;
    assert(accumulate(&r, p) == BM_OK && r.incidental_corrupt_packets == 1);
    p->stream_index = 0;
    r.selected.payload_bytes = UINT64_MAX - 6;
    assert(accumulate(&r, p) == BM_BACKEND_FAILURE && r.selected.packet_count == 2);
    r.selected.payload_bytes = 14;
    r.selected.packet_count = UINT64_MAX;
    assert(accumulate(&r, p) == BM_BACKEND_FAILURE);
    r.selected.packet_count = 2; r.demuxed_packets = UINT64_MAX;
    assert(accumulate(&r, p) == BM_BACKEND_FAILURE);
    av_packet_free(&p);

    const char *fixture = getenv("BILIKARA_M3_SHIM_INPUT");
    if (!fixture) return; /* build --test runs arithmetic; live suite requires fixture */
    int fd = open(fixture, O_RDONLY);
    assert(fd >= 0);
    int flag = 0;
    stop_flag = &flag;
    BmScanRequest q = { .input = { fd, cancelled, &flag }, .media_type = 2 };
    const int failures[] = {AVERROR_INVALIDDATA, AVERROR(EIO), AVERROR_EXIT, -12345678};
    for (unsigned i = 0; i < sizeof(failures)/sizeof(failures[0]); i++) {
        assert(lseek(fd, 0, SEEK_SET) == 0);
        reads = 0; inject_after = 3; inject_error = failures[i];
        BmScanResult *result = NULL;
        assert(bm_scan_packets_v1(&q, &result) == BM_OK && result);
        assert(reads == 3 && result->selected.packet_count == 3);
        assert(result->status == error_status(failures[i]) && result->terminal == BM_SCAN_INCOMPLETE);
        bm_scan_release_v1(result);
    }
    inject_error = 0; inject_corrupt = 1;
    assert(lseek(fd, 0, SEEK_SET) == 0); reads = 0;
    BmScanResult *result = NULL;
    assert(bm_scan_packets_v1(&q, &result) == BM_OK);
    assert(result->terminal == BM_SCAN_EOF && result->status == BM_INVALID_MEDIA);
    assert(result->selected.corrupt_packets == 1 && result->selected.packet_count > 3);
    bm_scan_release_v1(result);
    inject_corrupt = 0; stop_after = 4;
    assert(lseek(fd, 0, SEEK_SET) == 0); reads = 0;
    assert(bm_scan_packets_v1(&q, &result) == BM_OK);
    assert(reads == 4 && result->status == BM_CANCELLED && result->terminal == BM_SCAN_INCOMPLETE);
    assert(result->selected.packet_count == 3);
    bm_scan_release_v1(result);
    close(fd);
    puts("scan shim: real reads + injected non-EOF errors/corrupt flag/cancellation passed (lifecycle evidence)");
}

#ifdef _WIN32
static void windows_long_path_tests(void) {
    wchar_t temporary[1024], root[1024], path[1024];
    DWORD length = GetTempPathW(1024, temporary);
    assert(length && length < 1024);
    assert(GetTempFileNameW(temporary, L"bmk", 0, root));
    assert(DeleteFileW(root) && CreateDirectoryW(root, NULL));
    /* Construct independently of bm_wide so this catches its MAX_PATH bug. */
    wcscpy(path, L"\\\\?\\");
    wcscat(path, root);
    size_t root_length = wcslen(path);
    for (int i = 0; i < 6; i++) {
        wcscat(path, L"\\synthetic-012345678901234567890123456789-\x7a7a");
        assert(CreateDirectoryW(path, NULL));
    }
    size_t directory_length = wcslen(path);
    wcscat(path, L"\\output.mp4");
    assert(wcslen(path + 4) > MAX_PATH);
    HANDLE output = CreateFileW(path, GENERIC_READ | GENERIC_WRITE,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, NULL, CREATE_NEW, 0, NULL);
    assert(output != INVALID_HANDLE_VALUE);
    char utf8[4096];
    assert(WideCharToMultiByte(CP_UTF8, 0, path + 4, -1, utf8, sizeof(utf8), NULL, NULL));
    int fd = bm_open_read(utf8);
    assert(fd >= 0);
    assert(bm_empty_distinct_output(fd, utf8) == BM_INVALID_REQUEST);
    close(fd);
    /* Use a separate regular input and retain the empty/distinct guard. */
    wcscat(root, L"\\input.bin");
    HANDLE input = CreateFileW(root, GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ,
                              NULL, CREATE_NEW, 0, NULL);
    assert(input != INVALID_HANDLE_VALUE);
    fd = bm_fd_from_handle_v1(input);
    assert(fd >= 0 && bm_empty_distinct_output(fd, utf8) == BM_OK);
    /* The Rust Host keeps canonical \\?\ drive paths all the way to remux. */
    char canonical[4096];
    assert(WideCharToMultiByte(CP_UTF8, 0, path, -1, canonical, sizeof(canonical), NULL, NULL));
    assert(bm_absolute_path(canonical));
    int canonical_fd = bm_open_read(canonical);
    assert(canonical_fd >= 0);
    assert(bm_empty_distinct_output(canonical_fd, canonical) == BM_INVALID_REQUEST);
    close(canonical_fd);
    assert(bm_empty_distinct_output(fd, canonical) == BM_OK);
    DWORD written;
    assert(WriteFile(output, "x", 1, &written, NULL) && written == 1);
    assert(bm_empty_distinct_output(fd, utf8) == BM_INVALID_REQUEST);
    assert(bm_empty_distinct_output(fd, canonical) == BM_INVALID_REQUEST);
    close(fd);
    CloseHandle(input);
    CloseHandle(output);
    assert(DeleteFileW(root) && DeleteFileW(path));
    path[directory_length] = 0;
    while (wcslen(path) > root_length) {
        assert(RemoveDirectoryW(path));
        *wcsrchr(path, L'\\') = 0;
    }
    assert(RemoveDirectoryW(path));
    assert(!bm_wide("\\\\server\\share\\file") && !bm_wide("C:relative"));
    assert(!bm_wide("\\\\?\\UNC\\server\\share\\file"));
    assert(!bm_wide("\\\\.\\PhysicalDrive0"));
    assert(!bm_wide("\\\\?\\C:\\file:stream"));
    puts("Windows long-path I/O: Unicode, empty/distinct and nonempty guards passed");
}
#endif

/* Exercise the real bounded PCM history across multiple wraps and reads. */
static void l1_history_tests(void) {
    BmL1Request request={.tracks=1};
    L1Audio audio={.request=&request};
    L1Source *s=&audio.sources[0];
    s->cache=av_malloc_array(L1_CACHE*2,sizeof(float));
    s->converted=av_malloc_array(L1_CONVERT*2,sizeof(float));
    assert(s->cache && s->converted);
    for(int64_t start=0;start<L1_CACHE*3;start+=10001) {
        for(int n=0;n<10001;n++) {
            s->converted[n*2]=(float)(start+n);
            s->converted[n*2+1]=-(float)(start+n);
        }
        assert(l1_append(s,start,10001)==0);
        assert(s->count<=L1_CACHE);
    }
    s->done=1; /* The declared stream has ended: reads must not seek forward. */
    float samples[16384*2];
    int64_t end=s->base+s->count;
    for(int64_t start=s->base;start+16384<end;start+=8191) {
        assert(l1_read(&audio,0,start,16384,samples)==BM_OK);
        for(int n=0;n<16384;n++) {
            assert(samples[n*2]==(float)(start+n));
            assert(samples[n*2+1]==-(float)(start+n));
        }
    }
    assert(l1_read(&audio,0,end-32,64,samples)==BM_OK);
    for(int n=0;n<64;n++) assert(samples[n*2]==(n<32?(float)(end-32+n):0));
    assert(l1_read(&audio,0,end+L1_CACHE,64,samples)==BM_OK);
    for(int n=0;n<128;n++) assert(samples[n]==0);
    assert(l1_read(&audio,1,0,64,samples)==BM_INVALID_REQUEST);
    s->converted[0]=NAN;
    assert(l1_append(s,end,1)==AVERROR_INVALIDDATA);
    av_free(s->cache);av_free(s->converted);
}

/* A picture whose planes, strides and rows all differ. */
static AVFrame *l2_test_picture(int width, int height, int seed) {
    AVFrame *f = av_frame_alloc();
    assert(f && !l2_frame_buffer(f, width, height));
    for (int plane = 0; plane < 3; ++plane)
        for (int j = 0; j < (plane ? height / 2 : height); ++j)
            for (int i = 0; i < (plane ? width / 2 : width); ++i)
                f->data[plane][j * f->linesize[plane] + i] = (uint8_t)(16 + (i * (plane + 3) + j * 7 + seed * 5) % 200);
    return f;
}
/* NV12 for the encoder: exact samples, shared luma, untouched source planes,
 * one pooled chroma plane that returns when the last reference goes. */
static void l2_layout_tests(void) {
    AVCodecContext encoder = {.pix_fmt = AV_PIX_FMT_NV12};
    const BmL2Request request = {0};
    L2Video s = {.request = &request, .width = 50, .height = 38, .encoder = &encoder};
    AVFrame *source = l2_test_picture(s.width, s.height, 1), *f = av_frame_alloc(), *kept = av_frame_alloc();
    AVFrame *before = l2_test_picture(s.width, s.height, 1);
    const uint8_t *plane = NULL;
    assert(f && kept);
    for (int round = 0; round < 3; ++round) {
        assert(!av_frame_ref(f, source) && !l2_encoder_layout(&s, f));
        assert(f->format == AV_PIX_FMT_NV12 && f->data[0] == source->data[0] && !f->data[2] && !f->linesize[2]);
        for (int j = 0; j < s.height / 2; ++j) for (int i = 0; i < s.width / 2; ++i) {
            const uint8_t *uv = f->data[1] + j * f->linesize[1] + 2 * i;
            assert(uv[0] == source->data[1][j * source->linesize[1] + i] && uv[1] == source->data[2][j * source->linesize[2] + i]);
        }
        if (round == 1) { assert(f->data[1] == plane); assert(!av_frame_ref(kept, f)); } /* still inside the encoder */
        if (round == 2) assert(f->data[1] != plane);
        plane = f->data[1];
        av_frame_unref(f);
    }
    for (int n = 0; n < 3; ++n) for (int j = 0; j < (n ? s.height / 2 : s.height); ++j)
        assert(!memcmp(source->data[n] + j * source->linesize[n], before->data[n] + j * before->linesize[n], n ? s.width / 2 : s.width));
    encoder.pix_fmt = AV_PIX_FMT_YUV420P;
    assert(!av_frame_ref(f, source) && !l2_encoder_layout(&s, f));
    assert(f->format == AV_PIX_FMT_YUV420P && f->data[1] == source->data[1] && f->data[2] == source->data[2]);
    av_buffer_pool_uninit(&s.chroma); /* the kept picture outlives the pool */
    assert(kept->data[1][0] == source->data[1][0]);
    av_frame_free(&source); av_frame_free(&before); av_frame_free(&f); av_frame_free(&kept);
}

typedef struct {
    uint32_t status;
    int error, packets;
    size_t size;
    uint8_t *bytes;
    BmL2Result result;
} L2Run;
/* The video side of one request, without audio and mux. */
static L2Run l2_run(const BmL2Request *q) {
    L2Run run = {0};
    LiveInput in = {0};
    test_l2_seen = (TestL2Seen){0};
    run.status = l2_video_open(&in, q, &run.result);
    while (!run.status) {
        int ret = live_read(&in);
        if (ret <= 0) { run.error = ret; break; }
        run.bytes = av_realloc_f(run.bytes, run.size + in.packet->size, 1);
        assert(run.bytes);
        memcpy(run.bytes + run.size, in.packet->data, in.packet->size);
        run.size += in.packet->size; ++run.packets;
    }
    live_close(&in);
    return run;
}
static int32_t l2_test_overlay(void *opaque, uint64_t *generation, uint8_t *rgba, uint32_t width, uint32_t height, BmOverlayRegions *regions) {
    const uint64_t shown = ++*(uint64_t *)opaque / 5 + 1; /* a new image every five pictures */
    (void)height;
    if (*generation == shown) return BM_OK;
    const BmRect box = {8, 6, 20, 18};
    for (uint32_t j = box.y; j < box.y + box.height; ++j) for (uint32_t i = box.x; i < box.x + box.width; ++i) {
        uint8_t *p = rgba + (j * width + i) * 4;
        p[3] = (uint8_t)(i * 11 + shown * 40);
        p[0] = p[3] / 2; p[1] = (uint8_t)(p[3] * j / 40); p[2] = p[3];
    }
    if (*generation) { regions->damaged = regions->visible = 1; regions->damage[0] = regions->content[0] = box; }
    *generation = shown;
    return BM_OK;
}
static void l2_encoder_tests(void) {
    int flag = 0;
    uint64_t asked = 0;
    BmL2Request q = {
        .l1.live.video = {.fd = -1, .cancelled = cancelled, .opaque = &flag},
        .kind = BM_L2_H264, .width = 66, .height = 50, .fps_num = 30, .fps_den = 1, .bit_rate = 1000000,
        .source = BM_L2_SOURCE_BLANK, .end_us = 1000000, .stall_ms = 1000,
        .overlay = l2_test_overlay, .overlay_opaque = &asked,
    };
    const uint32_t every = TEST_L2_HARDWARE_NV12 | TEST_L2_HARDWARE_I420 | TEST_L2_SOFTWARE_I420;
    const struct {
        uint32_t allow, encoder, accepts, tried, order[3], used;
    } cases[] = {
        /* Without the switch nothing offers NV12, whatever the transform lists. */
        {0, 0, every, 1, {TEST_L2_HARDWARE_I420}, BM_L2_ENCODER_MF_HARDWARE},
        {0, 0, TEST_L2_HARDWARE_NV12 | TEST_L2_SOFTWARE_I420, 2, {TEST_L2_HARDWARE_I420, TEST_L2_SOFTWARE_I420}, BM_L2_ENCODER_MF_SOFTWARE},
        {BM_L2_ALLOW_NV12, 0, every, 1, {TEST_L2_HARDWARE_NV12}, BM_L2_ENCODER_MF_HARDWARE},
        {BM_L2_ALLOW_NV12, 0, TEST_L2_HARDWARE_I420 | TEST_L2_SOFTWARE_I420, 2, {TEST_L2_HARDWARE_NV12, TEST_L2_HARDWARE_I420}, BM_L2_ENCODER_MF_HARDWARE},
        {BM_L2_ALLOW_NV12, 0, TEST_L2_SOFTWARE_I420, 3, {TEST_L2_HARDWARE_NV12, TEST_L2_HARDWARE_I420, TEST_L2_SOFTWARE_I420}, BM_L2_ENCODER_MF_SOFTWARE},
        /* A continued stream keeps its encoder, in either layout. */
        {BM_L2_ALLOW_NV12, BM_L2_ENCODER_MF_SOFTWARE, every, 1, {TEST_L2_SOFTWARE_I420}, BM_L2_ENCODER_MF_SOFTWARE},
        {BM_L2_ALLOW_NV12, BM_L2_ENCODER_MF_HARDWARE, every, 1, {TEST_L2_HARDWARE_NV12}, BM_L2_ENCODER_MF_HARDWARE},
        {BM_L2_ALLOW_NV12, BM_L2_ENCODER_MF_HARDWARE, TEST_L2_HARDWARE_I420 | TEST_L2_SOFTWARE_I420, 2, {TEST_L2_HARDWARE_NV12, TEST_L2_HARDWARE_I420}, BM_L2_ENCODER_MF_HARDWARE},
    };
    L2Run reference = {0};
    for (unsigned n = 0; n < sizeof(cases) / sizeof(cases[0]); ++n) {
        test_l2 = (TestL2){.encoders = cases[n].accepts, .delay = n % 3};
        q.encoder = cases[n].encoder; asked = 0;
        q.allow = cases[n].allow;
        L2Run run = l2_run(&q);
        assert(!run.status && !run.error && run.packets == 30 && run.result.frames == 30 && run.result.overlays == 7);
        assert(test_l2_seen.tried == cases[n].tried && !memcmp(test_l2_seen.order, cases[n].order, cases[n].tried * sizeof(uint32_t)));
        assert(run.result.encoder == cases[n].used && run.result.sps == (100u << 8 | 40));
        /* What the encoder got, and one rearranged chroma plane per overlay. */
        const unsigned nv12 = test_l2_seen.opened == TEST_L2_HARDWARE_NV12;
        assert(run.result.output.format == (nv12 ? BM_PIXEL_NV12 : BM_PIXEL_YUV420P));
        const BmTransfer *moved = run.result.copies;
        assert(moved[BM_COPY_PICTURE].count == 7 + 7 * nv12 && moved[BM_COPY_PICTURE].bytes == 7u * 66 * 50 * 3 / 2 + 7 * nv12 * 66 * 25);
        assert(moved[BM_COPY_ENCODER].count == 30 && moved[BM_COPY_ENCODER].bytes == 30u * 66 * 50 * 3 / 2);
        /* The layout and the encoder's own delay never change a sample. */
        if (!n) { reference = run; continue; }
        assert(run.size == reference.size && !memcmp(run.bytes, reference.bytes, run.size));
        av_free(run.bytes);
    }
    av_free(reference.bytes);
    /* The published profile holds for an NV12 encoder too, at no higher level. */
    const struct { uint32_t published, sps, fault; } levels[] = {
        {100u << 8 | 40, 100u << 8 | 40, 0}, {100u << 8 | 40, 100u << 8 | 31, 0},
        {100u << 8 | 40, 100u << 8 | 41, BM_L2_FAULT_PARAMETERS}, {100u << 8 | 40, 77u << 8 | 40, BM_L2_FAULT_PARAMETERS},
    };
    for (unsigned n = 0; n < sizeof(levels) / sizeof(levels[0]); ++n) {
        test_l2 = (TestL2){.encoders = TEST_L2_HARDWARE_NV12, .sps = levels[n].sps};
        q.encoder = BM_L2_ENCODER_MF_HARDWARE; q.sps = levels[n].published; asked = 0;
        L2Run run = l2_run(&q);
        assert(!run.status && run.result.fault == levels[n].fault);
        assert(levels[n].fault ? run.error == AVERROR_INVALIDDATA && !run.packets : !run.error && run.packets == 30);
        av_free(run.bytes);
    }
    q.sps = 0;
    test_l2 = (TestL2){0};
}

/* Test-only independent demux inspection of finalized cast output. */
typedef struct {
    uint32_t status, streams, first_video_key, audio_rate, audio_channels;
    int64_t duration_us;
    uint64_t packets[2];
    int64_t first_pts_us[2],last_end_us[2];
    int32_t audio_profile;
} CastCheck;
BM_EXPORT uint32_t bm_test_cast_check_v1(const BmRequest *q,uint32_t size,CastCheck *r) {
    if(!q || !r || size!=sizeof(*r)) return BM_INVALID_REQUEST;
    memset(r,0,sizeof(*r));
    CastInput in={0};
    /* Auto-probe only for this test reader; production input stays restricted. */
    in.call.request=q;
    in.format=avformat_alloc_context();
    if(!in.format) return BM_BACKEND_FAILURE;
    in.format->opaque=&in.call;in.format->io_open=deny_open;
    in.format->interrupt_callback=(AVIOInterruptCB){interrupted,&in.call};
    in.format->flags|=AVFMT_FLAG_CUSTOM_IO;
    AVDictionary *options=NULL;
    av_dict_set_int(&options,"fd",q->fd,0);
    int ret=avio_open2(&in.io,"fd:",AVIO_FLAG_READ,&in.format->interrupt_callback,&options);
    av_dict_free(&options);
    if(ret<0) goto failed;
    in.format->pb=in.io;
    ret=avformat_open_input(&in.format,"",NULL,NULL);
    if(ret<0) goto failed;
    ret=avformat_find_stream_info(in.format,NULL);
    if(ret<0) goto failed;
    r->streams=in.format->nb_streams;
    if(r->streams!=2 || in.format->streams[0]->codecpar->codec_id!=AV_CODEC_ID_H264 ||
        in.format->streams[1]->codecpar->codec_id!=AV_CODEC_ID_AAC) {r->status=BM_CONTRACT;goto done;}
    r->duration_us=in.format->duration;
    r->audio_rate=in.format->streams[1]->codecpar->sample_rate;
    r->audio_channels=in.format->streams[1]->codecpar->ch_layout.nb_channels;
    r->audio_profile=in.format->streams[1]->codecpar->profile;
    in.packet=av_packet_alloc();
    if(!in.packet) {r->status=BM_BACKEND_FAILURE;goto done;}
    for(;;) {
        ret=av_read_frame(in.format,in.packet);
        if(ret==AVERROR_EOF) break;
        if(ret<0) goto failed;
        int n=in.packet->stream_index;
        if(n<0 || n>1 || (in.packet->flags&AV_PKT_FLAG_CORRUPT)) {r->status=BM_INVALID_MEDIA;goto done;}
        if(n==0 && !r->packets[0]) r->first_video_key=!!(in.packet->flags&AV_PKT_FLAG_KEY);
        if(!r->packets[n]) r->first_pts_us[n]=av_rescale_q(in.packet->pts,in.format->streams[n]->time_base,AV_TIME_BASE_Q);
        r->last_end_us[n]=av_rescale_q(in.packet->pts+in.packet->duration,in.format->streams[n]->time_base,AV_TIME_BASE_Q);
        r->packets[n]++;av_packet_unref(in.packet);
    }
    goto done;
failed:
    r->status=error_status(ret);
done:
    cast_close(&in);return BM_OK;
}

/* Test-only repeated H.264 fixture: original encoded samples, three GOPs.
 * Caller provides a test-owned output path; never used by the product. */
static uint32_t test_cast_fixture(const BmRequest *q,const char *path,int intra) {
    CastInput in={0};AVFormatContext *out=NULL;uint32_t status=BM_OK;int ret;
    status=cast_open(&in,q,AVMEDIA_TYPE_VIDEO,AV_CODEC_ID_H264,"mov");
    if(status) goto done;
    ret=avformat_alloc_output_context2(&out,NULL,"mp4",path);
    if(ret<0 || !out) {status=BM_BACKEND_FAILURE;goto done;}
    AVStream *stream=avformat_new_stream(out,NULL);
    if(!stream) {status=BM_BACKEND_FAILURE;goto done;}
    avcodec_parameters_copy(stream->codecpar,in.config);stream->time_base=in.format->streams[0]->time_base;
    ret=avio_open(&out->pb,path,AVIO_FLAG_WRITE);if(ret<0) goto failed;
    ret=avformat_write_header(out,NULL);if(ret<0) goto failed;
    for(int repeat=0;repeat<3;repeat++) {
        ret=av_seek_frame(in.format,0,0,AVSEEK_FLAG_BACKWARD);if(ret<0) goto failed;
        int64_t origin=AV_NOPTS_VALUE;
        for(;;) {
            ret=av_read_frame(in.format,in.packet);if(ret==AVERROR_EOF) break;if(ret<0) goto failed;
            AVPacket *p=in.packet;
            if(intra && !(p->flags&AV_PKT_FLAG_KEY)) {av_packet_unref(p);continue;}
            if(intra) {p->dts=p->pts;p->duration=av_rescale_q(1001000,AV_TIME_BASE_Q,in.format->streams[0]->time_base);}
            if(origin==AV_NOPTS_VALUE) origin=p->pts;
            p->pts-=origin;p->dts-=origin;
            av_packet_rescale_ts(p,in.format->streams[0]->time_base,stream->time_base);
            int64_t offset=av_rescale_q((int64_t)repeat*1001000,AV_TIME_BASE_Q,stream->time_base);
            p->pts+=offset;p->dts+=offset;p->pos=-1;
            ret=av_write_frame(out,p);av_packet_unref(p);if(ret<0) goto failed;
        }
    }
    ret=av_write_trailer(out);if(ret<0) goto failed;goto done;
failed: status=error_status(ret);
done:
    if(out) {if(out->pb) avio_closep(&out->pb);avformat_free_context(out);}
    cast_close(&in);return status;
}

BM_EXPORT uint32_t bm_test_cast_fixture_v1(const BmRequest *q,const char *path) { return test_cast_fixture(q,path,0); }
BM_EXPORT uint32_t bm_test_cast_intra_fixture_v1(const BmRequest *q,const char *path) { return test_cast_fixture(q,path,1); }

/* Fault injection after genuine demux setup: IO must survive the audio
 * decode/resample/encode hook, not be collapsed into INVALIDDATA. */
BM_EXPORT uint32_t bm_test_cast_audio_io_v1(const BmRequest *q) {
    CastInput in={0};uint32_t transcoded=0;
    uint32_t status=cast_audio_open(&in,q,0,&transcoded);
    if(!status) {
        inject_after=reads+1;inject_error=AVERROR(EIO);
        int ret;
        do {ret=cast_read(&in);} while(ret>0);
        inject_after=0;inject_error=0;
        status=ret<0?error_status(ret):BM_OK;
    }
    cast_close(&in);return status;
}

/* Native test fixture encoder, independent of the cast resampling/EOF path.
 * kind 0: 96k FLAC; 1: 5.1 AAC-LC; 2: 32k stereo AAC-LC. */
BM_EXPORT uint32_t bm_test_cast_audio_v1(const char *path,uint32_t kind,uint32_t seconds) {
    if(kind>2 || !seconds || seconds>60) return BM_INVALID_REQUEST;
    AVCodecContext *e=NULL;AVFormatContext *out=NULL;AVFrame *f=NULL;AVPacket *p=NULL;
    int ret=AVERROR(ENOMEM);
    const AVCodec *codec=avcodec_find_encoder(kind?AV_CODEC_ID_AAC:AV_CODEC_ID_FLAC);
    e=avcodec_alloc_context3(codec);f=av_frame_alloc();p=av_packet_alloc();
    if(!e||!f||!p) goto done;
    e->sample_rate=kind==2?32000:kind?48000:96000;e->sample_fmt=kind?AV_SAMPLE_FMT_FLTP:AV_SAMPLE_FMT_S16;
    e->ch_layout=kind==1?(AVChannelLayout)AV_CHANNEL_LAYOUT_5POINT1:(AVChannelLayout)AV_CHANNEL_LAYOUT_STEREO;
    e->time_base=(AVRational){1,e->sample_rate};e->flags|=AV_CODEC_FLAG_GLOBAL_HEADER;
    e->bit_rate=384000;e->profile=AV_PROFILE_AAC_LOW;
    ret=avcodec_open2(e,codec,NULL);if(ret<0) goto done;
    ret=avformat_alloc_output_context2(&out,NULL,kind?"mp4":"flac",path);if(ret<0||!out) goto done;
    AVStream *stream=avformat_new_stream(out,NULL);if(!stream) {ret=AVERROR(ENOMEM);goto done;}
    ret=avcodec_parameters_from_context(stream->codecpar,e);if(ret<0) goto done;
    stream->time_base=e->time_base;
    ret=avio_open(&out->pb,path,AVIO_FLAG_WRITE);if(ret<0) goto done;
    ret=avformat_write_header(out,NULL);if(ret<0) goto done;
    f->format=e->sample_fmt;f->sample_rate=e->sample_rate;f->nb_samples=e->frame_size;
    ret=av_channel_layout_copy(&f->ch_layout,&e->ch_layout);if(ret<0) goto done;
    ret=av_frame_get_buffer(f,0);if(ret<0) goto done;
    int64_t total=(int64_t)seconds*e->sample_rate;
    for(int64_t pos=0;;) {
        if(pos<total) {
            ret=av_frame_make_writable(f);if(ret<0) goto done;
            f->nb_samples=(int)FFMIN(e->frame_size,total-pos);f->pts=pos;
            for(int n=0;n<f->nb_samples;n++) for(int ch=0;ch<e->ch_layout.nb_channels;ch++) {
                double value=0.125*sin(2*3.141592653589793*440*(pos+n)/e->sample_rate);
                if(kind) ((float *)f->data[ch])[n]=(float)value;
                else ((int16_t *)f->data[0])[n*e->ch_layout.nb_channels+ch]=(int16_t)(value*32767);
            }
            pos+=f->nb_samples;ret=avcodec_send_frame(e,f);
        } else ret=avcodec_send_frame(e,NULL);
        if(ret<0) goto done;
        for(;;) {
            ret=avcodec_receive_packet(e,p);
            if(ret==AVERROR(EAGAIN)||ret==AVERROR_EOF) break;
            if(ret<0) goto done;
            av_packet_rescale_ts(p,e->time_base,stream->time_base);p->stream_index=0;
            ret=av_write_frame(out,p);av_packet_unref(p);if(ret<0) goto done;
        }
        if(ret==AVERROR_EOF) break;
    }
    ret=av_write_trailer(out);
done:
    if(out) {if(out->pb) avio_closep(&out->pb);avformat_free_context(out);}
    avcodec_free_context(&e);av_frame_free(&f);av_packet_free(&p);
    return ret<0?error_status(ret):BM_OK;
}

/* The stand-in encoders of test_l2.c for the runs that follow; 0 ends it. */
BM_EXPORT void bm_test_l2_v1(uint32_t encoders) { test_l2 = (TestL2){.encoders = encoders}; }

int main(void) {
    BmEarInfo ear_info;
    assert(bm_ear_info_v1(sizeof(ear_info),&ear_info)==BM_OK);
    assert(ear_info.schema==1 && ear_info.request_size==sizeof(BmEarRequest) && ear_info.result_size==sizeof(BmEarResult));
    assert(bm_ear_info_v1(sizeof(ear_info)-1,&ear_info)==BM_UNAVAILABLE);
    assert(bm_ear_info_v1(sizeof(ear_info),NULL)==BM_UNAVAILABLE);
    BmEarResult ear_result;
    assert(bm_ear_audio_v1(NULL,&ear_result)==BM_INVALID_REQUEST);
    assert(ear_result.complete==0);
    const int ear_rates[]={8000,44100,48000,96000,192000};
    for(unsigned i=0;i<sizeof(ear_rates)/sizeof(ear_rates[0]);i++) {
        int64_t decoded=INT64_C(21600)*ear_rates[i]-1024;
        assert(cast_audio_count_samples(&decoded,1024,ear_rates[i]));
        assert(decoded==INT64_C(21600)*ear_rates[i]);
        assert(!cast_audio_count_samples(&decoded,1,ear_rates[i]));
    }
    AVCodecParameters aac={0};
    aac.codec_id=AV_CODEC_ID_AAC;aac.profile=AV_PROFILE_AAC_LOW;
    aac.sample_rate=48000;aac.ch_layout=(AVChannelLayout)AV_CHANNEL_LAYOUT_STEREO;
    assert(cast_aac_copy_supported(&aac));
    aac.profile=AV_PROFILE_AAC_HE;assert(!cast_aac_copy_supported(&aac));
    aac.profile=AV_PROFILE_AAC_HE_V2;assert(!cast_aac_copy_supported(&aac));
    aac.profile=AV_PROFILE_AAC_MAIN;assert(!cast_aac_copy_supported(&aac));
    aac.profile=AV_PROFILE_UNKNOWN;assert(!cast_aac_copy_supported(&aac));
    aac.profile=AV_PROFILE_AAC_LOW;aac.ch_layout.nb_channels=6;assert(!cast_aac_copy_supported(&aac));
    aac.ch_layout.nb_channels=2;aac.sample_rate=32000;assert(!cast_aac_copy_supported(&aac));
    BmCastInfo cast_info;
    assert(bm_cast_info_v1(sizeof(cast_info),&cast_info)==BM_OK);
    assert(bm_cast_info_v1(sizeof(cast_info)-1,&cast_info)==BM_UNAVAILABLE);
    assert(cast_info.schema==2 && cast_info.request_size==sizeof(BmCastRequest) && cast_info.result_size==sizeof(BmCastResult));

    assert(flac_time_matches(95856, (AVRational){1, 96000}, 96000, 96000));
    assert(flac_time_matches(95712, (AVRational){1, 96000}, 96000, 96000));
    /* Both sides of the inclusive 200 ms boundary, in microseconds. */
    assert(flac_time_matches(1199999, (AVRational){1, 1000000}, 96000, 96000));
    assert(flac_time_matches(1200000, (AVRational){1, 1000000}, 96000, 96000));
    assert(!flac_time_matches(1200001, (AVRational){1, 1000000}, 96000, 96000));
    assert(flac_time_matches(800001, (AVRational){1, 1000000}, 96000, 96000));
    assert(flac_time_matches(800000, (AVRational){1, 1000000}, 96000, 96000));
    assert(!flac_time_matches(799999, (AVRational){1, 1000000}, 96000, 96000));
    assert(!flac_time_matches(-1, (AVRational){1, 1000000}, 96000, 96000));
    assert(!flac_time_matches(1000000, (AVRational){1, 1000000}, -1, 96000));
    assert(!flac_time_matches(INT64_MAX, (AVRational){1, 1}, 96000, 96000));
    assert(!flac_time_matches(0, (AVRational){1, 1}, INT64_MAX, 1));
#ifdef _WIN32
    windows_long_path_tests();
#endif
    scan_tests();
    BmRemuxInfo remux_info;
    assert(bm_remux_info_v1(sizeof(remux_info), &remux_info) == BM_OK);
    assert(bm_remux_info_v1(sizeof(remux_info) - 1, &remux_info) == BM_UNAVAILABLE);
    assert(remux_info.schema == 1 && remux_info.result_size == sizeof(BmRemuxResult));
    assert(bm_flac_info_v1(sizeof(remux_info), &remux_info) == BM_OK);
    assert(bm_flac_info_v1(sizeof(remux_info) - 1, &remux_info) == BM_UNAVAILABLE);
    AVPacket *timestamp = av_packet_alloc();
    assert(timestamp);
    timestamp->pts = -1024; timestamp->dts = AV_NOPTS_VALUE; timestamp->duration = 512;
    av_packet_rescale_ts(timestamp, (AVRational){1, 48000}, (AVRational){1, 96000});
    assert(timestamp->pts == -2048 && timestamp->dts == AV_NOPTS_VALUE && timestamp->duration == 1024);
    av_packet_free(&timestamp);
    assert(error_status(AVERROR_INVALIDDATA) == BM_INVALID_MEDIA);
    assert(error_status(AVERROR_EOF) == BM_INVALID_MEDIA);
    assert(error_status(AVERROR_DECODER_NOT_FOUND) == BM_UNSUPPORTED_CODEC);
    assert(error_status(AVERROR(EIO)) == BM_IO);
    assert(error_status(AVERROR(EACCES)) == BM_IO);
    assert(error_status(AVERROR(ENOMEM)) == BM_BACKEND_FAILURE);
    assert(error_status(AVERROR(EINVAL)) == BM_BACKEND_FAILURE);
    assert(error_status(AVERROR_EXIT) == BM_BACKEND_FAILURE);
    assert(error_status(AVERROR_PATCHWELCOME) == BM_BACKEND_FAILURE);
    assert(error_status(-12345678) == BM_BACKEND_FAILURE);
    BmInfo info;
    assert(bm_get_info(sizeof(info), &info) == BM_OK);
    assert(bm_get_info(sizeof(info) - 1, &info) == BM_UNAVAILABLE);
    int flag = 1;
    BmRequest request = { .fd = -1, .cancelled = cancelled, .opaque = &flag };
    BmResult *result = NULL;
    assert(bm_probe_metadata(&request, &result) == BM_OK);
    assert(result && result->status == BM_CANCELLED);
    bm_release(result);
    flag = 0;
    assert(bm_probe_metadata(&request, &result) == BM_OK);
    assert(result && result->status == BM_IO);
    bm_release(result);
    Call call = { .request = &request };
    AVFormatContext *context = avformat_alloc_context();
    assert(context);
    context->opaque = &call;
    assert(deny_open(context, NULL, "/another/local/file", AVIO_FLAG_READ, NULL) == AVERROR(EACCES));
    assert(call.denied_open);
    RemuxOutput output = { .input = &call, .path = "/owned/private/output.mp4" };
    context->opaque = &output;
    assert(reopen_staging(context, NULL, "/another/local/file", AVIO_FLAG_READ, NULL) == AVERROR(EACCES));
    assert(output.denied_open);
    output.denied_open = 0;
    assert(reopen_staging(context, NULL, output.path, AVIO_FLAG_WRITE, NULL) == AVERROR(EACCES));
    assert(output.denied_open);
    avformat_free_context(context);
    l1_history_tests();
    l2_layout_tests();
    l2_encoder_tests();
    puts("shim: 6 groups passed (error mapping, negotiation, cancellation/cleanup, subordinate-open denial, bounded L1 PCM history, L2 encoder choice and layout with a stand-in encoder)");
    return 0;
}
