// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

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
#define avcodec_receive_frame test_receive_frame
#define avcodec_get_hw_config test_hw_config
#define av_hwframe_get_buffer test_frame_buffer
#define av_hwframe_transfer_data test_transfer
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
#undef avcodec_receive_frame
#undef avcodec_get_hw_config
#undef av_hwframe_get_buffer
#undef av_hwframe_transfer_data
#include <assert.h>
#include <stdio.h>
#ifdef __APPLE__
#include "test_metal.c"
#endif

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
static void live_parameter_set_tests(void) {
    static const uint8_t sets[] = {0,0,0,1,0x67,0x64, 0,0,0,1,0x68,0xee};
    static const struct { uint8_t in[24]; int size, at; } cases[] = {
        {{0,0,0,1,0x41,0x9a,0,1}, 8, 0},                          /* a slice alone */
        {{0,0,1,0x06,0x05, 0,0,1,0x41,0x9a}, 10, 0},              /* SEI first */
        {{0,0,0,1,0x09,0x10, 0,0,0,1,0x41,0x9a}, 12, 6},          /* delimiter first */
        {{0,0,1,0x09,0x10, 0,0,1,0x06,0x05, 0,0,1,0x41}, 14, 5},
        {{0,0,0,1,0x67,0x64, 0,0,0,1,0x68,0xee, 0,0,1,0x65}, 16, -1}, /* complete */
        {{0,0,0,1,0x09,0x10}, 6, -1},                             /* no picture */
    };
    for (size_t n = 0; n < sizeof(cases) / sizeof(*cases); ++n) {
        int at = cases[n].at, size = cases[n].size;
        AVPacket *p = av_packet_alloc();
        assert(p && av_new_packet(p, size) >= 0);
        memcpy(p->data, cases[n].in, size);
        p->pts = 7; p->dts = 5; p->flags = AV_PKT_FLAG_KEY;
        assert(live_parameter_sets(p, sets, sizeof(sets)) == 0);
        assert(p->pts == 7 && p->dts == 5 && p->flags == AV_PKT_FLAG_KEY);
        assert(p->size == size + (at < 0 ? 0 : (int)sizeof(sets)));
        if (at < 0) assert(!memcmp(p->data, cases[n].in, size));
        else {
            assert(!memcmp(p->data, cases[n].in, at));
            assert(!memcmp(p->data + at, sets, sizeof(sets)));
            assert(!memcmp(p->data + at + sizeof(sets), cases[n].in + at, size - at));
        }
        av_packet_free(&p);
    }
}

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
        if (test_l2.hold_us) av_usleep(test_l2.hold_us);
    }
    live_close(&in);
    test_gpu_complete_late();
    assert(!test_outputs && !test_decoded);
    return run;
}
static struct { uint32_t count; BmPanel panel[BM_L2_PANELS]; } l2_test_panels;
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
    regions->panels = l2_test_panels.count; memcpy(regions->panel, l2_test_panels.panel, sizeof(regions->panel));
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
/* Backdrop filters are checked like every other region of an overlay. */
static void l2_panel_tests(void) {
    const BmPanel good = {.area = {4, 6, 40, 20}, .box = {4.5f, 6.25f, 39.5f, 19.75f}, .corner = 9.875f, .sigma = 3, .saturation = 1.2f, .opacity = 1};
    BmPanel p[BM_L2_PANELS + 1];
    for (int n = 0; n <= BM_L2_PANELS; ++n) {
        p[n] = good;
        p[n].area.y += 20u * n; p[n].box[1] += 20.f * n; /* one below the other */
    }
    assert(l2_valid_panels(p, 0, 64, 86) && l2_valid_panels(p, BM_L2_PANELS, 64, 86));
    assert(!l2_valid_panels(p, BM_L2_PANELS, 64, 84)); /* the last one leaves the image */
    assert(!l2_valid_panels(p, BM_L2_PANELS + 1, 64, 200));
    p[1] = p[0];
    assert(!l2_valid_panels(p, 2, 64, 86)); /* on top of each other */
#define WITH(field, value) do { p[0] = good; p[0].field = (value); } while (0)
#define REFUSED(field, value) do { WITH(field, value); assert(!l2_valid_panels(p, 1, 64, 86)); } while (0)
#define ACCEPTED(field, value) do { WITH(field, value); assert(l2_valid_panels(p, 1, 64, 86)); } while (0)
    REFUSED(area.x, 5); REFUSED(area.width, 0); REFUSED(area.width, 62); REFUSED(area.height, 18);
    REFUSED(box[0], 3.9f); REFUSED(box[1], NAN); REFUSED(box[2], 0); REFUSED(box[2], 40); REFUSED(box[3], -1); REFUSED(box[3], INFINITY);
    REFUSED(corner, -1); REFUSED(corner, 10); REFUSED(corner, NAN); ACCEPTED(corner, 0);
    REFUSED(sigma, -1); REFUSED(sigma, INFINITY); REFUSED(sigma, NAN); ACCEPTED(sigma, 0);
    REFUSED(saturation, -.5f); REFUSED(saturation, NAN); ACCEPTED(saturation, 0);
    REFUSED(opacity, 1.01f); REFUSED(opacity, -.1f); REFUSED(opacity, NAN); ACCEPTED(opacity, 0);
#undef ACCEPTED
#undef REFUSED
#undef WITH
}

/* The processor's blur against the exact one, on light and dark blocks and on
 * noise: one level apart at most, and no sample outside the boxes touched. */
static void l2_blur_tests(void) {
    static const int sizes[][2] = {{1920, 1080}, {1280, 720}, {320, 180}, {322, 182}};
    L2Blur blur = {0};
    uint32_t seed = 1;
    for (size_t n = 0; n < sizeof(sizes) / sizeof(*sizes); ++n) for (int noise = 0; noise < 2; ++noise) {
        const int width = sizes[n][0], height = sizes[n][1];
        AVFrame *f = l2_test_picture(width, height, 0), *exact = l2_test_picture(width, height, 0), *before = l2_test_picture(width, height, 0);
        for (int plane = 0; plane < 3; ++plane) for (int j = 0; j < height >> !!plane; ++j) for (int i = 0; i < width >> !!plane; ++i) {
            seed = seed * 1103515245u + 12345u;
            const uint8_t value = noise ? (uint8_t)(seed >> 16) : (i / (23 >> !!plane) + j / (17 >> !!plane) + plane) & 1 ? 235 : 16;
            f->data[plane][j * f->linesize[plane] + i] = exact->data[plane][j * exact->linesize[plane] + i] = before->data[plane][j * before->linesize[plane] + i] = value;
        }
        BmPanel panels[BM_L2_PANELS];
        for (int p = 0; p < BM_L2_PANELS; ++p) {
            panels[p] = test_panel(p, width, height);
            /* Rounding moved its edges just past whole pixels. */
            if (p == 1) { panels[p].box[0] = (float)panels[p].area.x + 1.998f; panels[p].box[2] = (float)panels[p].area.width - 3.996f; }
            test_backdrop(exact, &panels[p]);
        }
        assert(l2_valid_panels(panels, BM_L2_PANELS, (uint32_t)width, (uint32_t)height));
        const L2BlurPlane planes[3] = {{f->data[0], f->linesize[0], 1}, {f->data[1], f->linesize[1], 1}, {f->data[2], f->linesize[2], 1}};
        assert(l2_blur_panels(&blur, planes, panels, BM_L2_PANELS) >= 0);
        unsigned changed = 0;
        for (int plane = 0; plane < 3; ++plane) for (int j = 0; j < height >> !!plane; ++j) for (int i = 0; i < width >> !!plane; ++i) {
            const int x = i << !!plane, y = j << !!plane, at = j * f->linesize[plane] + i;
            int inside = 0;
            for (int p = 0; p < BM_L2_PANELS; ++p) inside |= x >= (int)panels[p].area.x && y >= (int)panels[p].area.y &&
                x < (int)(panels[p].area.x + panels[p].area.width) && y < (int)(panels[p].area.y + panels[p].area.height);
            assert(abs(f->data[plane][at] - exact->data[plane][at]) <= (inside ? 1 : 0));
            assert(inside || f->data[plane][at] == before->data[plane][at]);
            changed += f->data[plane][at] != before->data[plane][at];
        }
        assert(changed > (unsigned)(width * height / 20));
        av_frame_free(&f); av_frame_free(&exact); av_frame_free(&before);
    }
    av_free(blur.memory);
}

/* A short MP4 of distinct pictures at 30 fps, written beside the program. */
/* short_by: 1/30000 s that its last picture lacks. */
static void l2_test_movie(const char *path, int width, int height, int count, int full, int short_by) {
    AVFormatContext *out = NULL;
    AVStream *stream;
    TestBits bits = {.data = av_mallocz(256)};
    uint8_t *sets = av_mallocz(256);
    assert(bits.data && sets && avformat_alloc_output_context2(&out, NULL, "mp4", path) >= 0 && (stream = avformat_new_stream(out, NULL)));
    stream->codecpar->codec_type = AVMEDIA_TYPE_VIDEO; stream->codecpar->codec_id = AV_CODEC_ID_H264;
    stream->codecpar->width = width; stream->codecpar->height = height;
    stream->codecpar->extradata = sets;
    stream->codecpar->extradata_size = (int)(test_parameter_sets(sets, &bits, 100u << 8 | 40, width, height, full) - sets);
    stream->time_base = (AVRational){1, 30000}; stream->avg_frame_rate = (AVRational){30, 1};
    assert(avio_open(&out->pb, path, AVIO_FLAG_WRITE) >= 0 && avformat_write_header(out, NULL) >= 0);
    for (int n = 0; n < count; ++n) {
        AVFrame *f = l2_test_picture(width, height, n * 3);
        f->pts = n; f->color_range = full ? AVCOL_RANGE_JPEG : AVCOL_RANGE_MPEG;
        AVPacket *p = test_encode(100u << 8 | 40, (uint32_t)n, f);
        av_packet_rescale_ts(p, (AVRational){1, 30}, stream->time_base);
        if (n == count - 1) p->duration = 1000 - short_by;
        assert(av_write_frame(out, p) >= 0);
        av_packet_free(&p); av_frame_free(&f);
    }
    assert(av_write_trailer(out) >= 0);
    avio_closep(&out->pb); avformat_free_context(out); av_free(bits.data);
}
static int l2_test_open(const char *path) {
#ifdef _WIN32
    const int fd = open(path, _O_RDONLY | _O_BINARY);
#else
    const int fd = open(path, O_RDONLY);
#endif
    assert(fd >= 0);
    return fd;
}
static void l2_gpu_tests(void) {
    static const char *path = "test_shim.mp4";
    int flag = 0;
    uint64_t asked = 0;
    BmL2Request q = {
        .l1.live.video = {.cancelled = cancelled, .opaque = &flag}, .kind = BM_L2_H264, .bit_rate = 1000000, .allow = BM_L2_ALLOW_NV12,
        .fps_num = 30, .fps_den = 1, .end_us = 10000000, .stall_ms = 5000, .overlay_opaque = &asked,
    };
    const uint32_t memory = TEST_L2_HARDWARE_NV12 | TEST_L2_HARDWARE_I420 | TEST_L2_SOFTWARE_I420, every = TEST_L2_HARDWARE_TEXTURE | memory;
    /* Every picture of every level equals the one composed in system memory. */
    const struct { int width, height, full, out_width, out_height; uint32_t fps, crop, delay, delay_us; int64_t start_us; int overlay; } same[] = {
        {64, 48, 0, 64, 48, 30, 0, 0, 0, 0, 0},      {64, 48, 0, 64, 48, 30, 0, 3, 0, 0, 1},
        {64, 48, 0, 98, 54, 30, 2, 7, 0, 400000, 1}, {98, 54, 1, 64, 48, 30, 0, 1, 0, 0, 1},
        {64, 48, 1, 64, 48, 15, 4, 2, 0, 0, 1},      {64, 48, 0, 64, 48, 30, 0, 0, 25000, 0, 1},
    };
    L2Run reference = {0};
    for (unsigned n = 0; n < sizeof(same) / sizeof(same[0]); ++n) for (uint32_t level = 0; level <= BM_L2_LEVEL_CPU_SOFTWARE; ++level) {
        const int hardware = level == BM_L2_LEVEL_GPU_FULL || level == BM_L2_LEVEL_GPU_READBACK;
        const int textures = level == BM_L2_LEVEL_GPU_FULL || level == BM_L2_LEVEL_GPU_UPLOAD;
        if (!level) l2_test_movie(path, same[n].width, same[n].height, 40, same[n].full, 0);
        q.l1.live.video.fd = l2_test_open(path);
        q.l1.live.start_us = same[n].start_us; q.fps_num = same[n].fps;
        q.width = same[n].out_width; q.height = same[n].out_height; q.overlay = same[n].overlay ? l2_test_overlay : NULL;
        test_l2 = (TestL2){.encoders = every, .gpu = 1, .delay = same[n].delay, .crop = same[n].crop, .delay_us = level ? same[n].delay_us : 0};
        asked = 0; q.level = level;
        L2Run run = l2_run(&q);
        assert(!run.status && !run.error && !run.result.fault && run.packets);
        assert(run.result.level == (level ? level : BM_L2_LEVEL_CPU_HARDWARE));
        assert(run.result.encoder == (level == BM_L2_LEVEL_CPU_SOFTWARE ? BM_L2_ENCODER_MF_SOFTWARE : BM_L2_ENCODER_MF_HARDWARE));
        assert(test_l2_seen.opened == (textures ? TEST_L2_HARDWARE_TEXTURE : level == BM_L2_LEVEL_CPU_SOFTWARE ? TEST_L2_SOFTWARE_I420 : TEST_L2_HARDWARE_NV12));
        const int gpu = level && level < BM_L2_LEVEL_CPU_HARDWARE;
        const unsigned shown = (unsigned)(run.result.frames - run.result.repeated);
        assert(test_l2_seen.gpu_opened == (unsigned)gpu && test_l2_seen.composed == (gpu ? (unsigned)run.packets : 0));
        assert(test_l2_seen.most_outputs <= (textures ? L2_GPU_OUTPUTS + 1u : 1u));
        if (!level) av_free(reference.bytes);
        else assert(run.packets == reference.packets && run.size == reference.size && !memcmp(run.bytes, reference.bytes, run.size));
        /* What is said about the pictures: a larger texture around a decoded
         * one, and which of them went through memory on the way. */
        const BmFrame *in = &run.result.input, *out = &run.result.output;
        const uint32_t counted = run.result.counted;
        const BmTransfer *moved = run.result.copies;
        assert(in->range == (same[n].full ? BM_RANGE_FULL : BM_RANGE_LIMITED) && out->range == BM_RANGE_LIMITED);
        assert(in->visible.width == (uint32_t)same[n].width && in->visible.height == (uint32_t)same[n].height);
        assert(in->storage == (hardware ? BM_FRAME_D3D11_TEXTURE : BM_FRAME_CPU) && out->storage == (textures ? BM_FRAME_D3D11_TEXTURE : BM_FRAME_CPU));
        if (hardware) {
            assert(in->format == BM_PIXEL_NV12 && in->width % 16 == 0 && in->height > (uint32_t)same[n].height);
            assert(in->visible.x == same[n].crop && in->visible.y == same[n].crop);
        }
        assert((moved[BM_COPY_ENCODER].count > 0) != textures && (counted >> BM_COPY_ENCODER & 1) != (unsigned)textures);
        if (gpu) {
            const uint32_t known = 1u << BM_COPY_PICTURE | 1u << BM_COPY_UPLOAD | 1u << BM_COPY_READBACK | 1u << BM_COPY_GPU;
            const size_t source = (size_t)same[n].width * same[n].height, output = (size_t)q.width * q.height;
            assert((counted & known) == known && moved[BM_COPY_GPU].count == (unsigned)run.packets);
            assert(run.result.gpu_api == BM_L2_GPU_D3D11_WARP && run.result.gpu_vendor == 0x1414 && run.result.gpu_device == 0x8c);
            assert(out->format == BM_PIXEL_NV12 && out->width == q.width && out->height == q.height && out->pts_us == reference.result.output.pts_us);
            /* A picture shown twice is uploaded once; its chroma was rearranged. */
            assert(moved[BM_COPY_UPLOAD].count == (hardware ? 0 : shown) && moved[BM_COPY_UPLOAD].bytes == moved[BM_COPY_UPLOAD].count * source * 3 / 2);
            assert(moved[BM_COPY_PICTURE].count == moved[BM_COPY_UPLOAD].count && moved[BM_COPY_PICTURE].bytes * 3 == moved[BM_COPY_UPLOAD].bytes);
            assert(moved[BM_COPY_READBACK].count == (textures ? 0 : (unsigned)run.packets) && moved[BM_COPY_READBACK].bytes == moved[BM_COPY_READBACK].count * output * 3 / 2);
            assert(test_l2_seen.sent_up == moved[BM_COPY_UPLOAD].count && test_l2_seen.read_back == moved[BM_COPY_READBACK].count);
            assert(test_l2_seen.pools == (unsigned)!hardware);
            assert(moved[BM_COPY_OVERLAY_UPLOAD].count == run.result.overlays && test_l2_seen.uploads == run.result.overlays);
            assert(moved[BM_COPY_OVERLAY_UPLOAD].bytes * 4 == run.result.converted_pixels * L2_GPU_OVERLAY_BYTES);
        } else assert(!run.result.gpu_api && !moved[BM_COPY_UPLOAD].count && !moved[BM_COPY_READBACK].count);
        if (!level) reference = run; else av_free(run.bytes);
        /* A backend hears about the backdrop filters of the overlay it draws,
         * and a wrong one ends the request. */
        if (level == BM_L2_LEVEL_GPU_FULL && same[n].overlay) {
            l2_test_panels.panel[0] = (BmPanel){.area = {8, 6, 20, 18}, .box = {8, 6, 20, 18}, .corner = 4, .sigma = 2, .saturation = 1, .opacity = 1};
            l2_test_panels.count = 1; asked = 0;
            run = l2_run(&q);
            assert(!run.status && !run.error && test_l2_seen.panels == 1);
            av_free(run.bytes);
            l2_test_panels.panel[0].box[2] = 21; asked = 0;
            run = l2_run(&q);
            assert(!run.status && run.error == AVERROR_INVALIDDATA && !run.packets && !test_l2_seen.composed);
            av_free(run.bytes);
            l2_test_panels.count = 0;
        }
        close(q.l1.live.video.fd);
    }
    av_free(reference.bytes);

    /* A song that seems a little faster than the output keeps every picture, and
     * one of twice the rate every other one. The last has none after it to replace it. */
    l2_test_movie(path, 64, 48, 40, 0, 20);
    q.l1.live.video.fd = l2_test_open(path);
    q.l1.live.start_us = 0; q.width = 64; q.height = 48; q.overlay = NULL; q.level = 0;
    for (uint32_t fps = 30; fps >= 15; fps -= 15) {
        test_l2 = (TestL2){.encoders = every, .gpu = 1};
        q.fps_num = fps;
        L2Run run = l2_run(&q);
        assert(!run.status && !run.error && run.result.source_fps_milli > 30000 && run.result.source_fps_milli < 30100);
        assert(run.packets == (fps == 30 ? 40 : 20) && run.result.planned_drops == (fps == 30 ? 0u : 19u));
        av_free(run.bytes);
    }
    close(q.l1.live.video.fd);

    /* Without one of its parts a level does not start. It names the part, has
     * delivered nothing, and nothing of it stays allocated. */
    enum { FULL = BM_L2_LEVEL_GPU_FULL, READBACK, UPLOAD, COMPOSE, HARDWARE, SOFTWARE };
    l2_test_movie(path, 64, 48, 40, 0, 0);
    q.l1.live.start_us = 0; q.fps_num = 30; q.width = 98; q.height = 54; q.overlay = l2_test_overlay;
    q.l1.live.video.fd = l2_test_open(path);
    test_l2 = (TestL2){.encoders = every, .gpu = 1};
    asked = 0; q.level = 0;
    reference = l2_run(&q);
    assert(!reference.status && reference.packets == 40);
    const struct { uint32_t level, fault, encoders, published, code, opened; } refused[] = {
        {FULL, TEST_GPU_ABSENT, every, 0, BM_L2_FAULT_UNAVAILABLE, 0},
        {READBACK, TEST_GPU_ABSENT, every, 0, BM_L2_FAULT_UNAVAILABLE, 0},
        {UPLOAD, TEST_GPU_ABSENT, every, 0, BM_L2_FAULT_UNAVAILABLE, 0},
        {COMPOSE, TEST_GPU_ABSENT, every, 0, BM_L2_FAULT_UNAVAILABLE, 0},
        {FULL, TEST_GPU_NO_DECODER, every, 0, BM_L2_FAULT_DECODER, 1},
        {READBACK, TEST_GPU_NO_DECODER, every, 0, BM_L2_FAULT_DECODER, 1},
        {FULL, TEST_GPU_SOFTWARE_DECODER, every, 0, BM_L2_FAULT_DECODER, 1},
        {READBACK, TEST_GPU_DEEP_DECODER, every, 0, BM_L2_FAULT_DECODER, 1},
        {FULL, TEST_GPU_SOURCE_REFUSED, every, 0, BM_L2_FAULT_DECODER, 1},
        {UPLOAD, TEST_GPU_SOURCE_REFUSED, every, 0, BM_L2_FAULT_DECODER, 1},
        {FULL, TEST_GPU_FINE, memory, 0, BM_L2_FAULT_TEXTURE, 1},
        {UPLOAD, TEST_GPU_FINE, memory, 0, BM_L2_FAULT_TEXTURE, 1},
        {FULL, TEST_ENCODER_REFUSES, every, 0, BM_L2_FAULT_TEXTURE, 1},
        {UPLOAD, TEST_ENCODER_REFUSES, every, 0, BM_L2_FAULT_TEXTURE, 1},
        /* Not the encoder's software sibling: that is another level. */
        {READBACK, TEST_GPU_FINE, TEST_L2_HARDWARE_TEXTURE | TEST_L2_SOFTWARE_I420, 0, BM_L2_FAULT_ENCODER, 1},
        {COMPOSE, TEST_ENCODER_REFUSES, every, 0, BM_L2_FAULT_ENCODER, 1},
        /* A published encoder is never replaced by another one on a GPU. */
        {FULL, TEST_GPU_FINE, every, BM_L2_ENCODER_VIDEOTOOLBOX, BM_L2_FAULT_TEXTURE, 1},
        {READBACK, TEST_GPU_FINE, every, BM_L2_ENCODER_MF_SOFTWARE, BM_L2_FAULT_ENCODER, 1},
        {UPLOAD, TEST_GPU_NO_INPUTS, every, 0, BM_L2_FAULT_RESOURCES, 1},
        {HARDWARE, TEST_ENCODER_REFUSES, every, 0, BM_L2_FAULT_ENCODER, 0},
        {SOFTWARE, TEST_GPU_FINE, every & ~TEST_L2_SOFTWARE_I420, 0, BM_L2_FAULT_ENCODER, 0},
    };
    for (unsigned n = 0; n < sizeof(refused) / sizeof(refused[0]); ++n) {
        test_l2 = (TestL2){.encoders = refused[n].encoders, .gpu = 1, .fault = refused[n].fault};
        q.level = refused[n].level; q.encoder = refused[n].published; asked = 0;
        L2Run run = l2_run(&q);
        assert((run.status || run.error) && !run.packets && !run.result.video_packets && run.result.fault == refused[n].code);
        assert(run.result.gpu_lacks == (refused[n].fault == TEST_GPU_ABSENT ? BM_L2_LACKS_SHADERS : 0) && test_l2_seen.gpu_opened == refused[n].opened);
        av_free(run.bytes);
    }
    q.encoder = 0;
    /* The request names the adapter; what was found is said even in failure. */
    for (q.adapter = 0; q.adapter < 2; ++q.adapter) {
        test_l2 = (TestL2){.encoders = memory, .gpu = 1, .adapters = 2, .fault = TEST_GPU_SOFTWARE_DECODER};
        q.level = FULL; asked = 0;
        L2Run run = l2_run(&q);
        assert(run.result.gpu_adapters == 2 && run.result.gpu_device == 0x8c + q.adapter);
        if (!q.adapter) assert(run.status && run.result.fault == BM_L2_FAULT_DECODER && !run.packets);
        else assert(!run.status && !run.error && run.result.level == FULL && run.size == reference.size && !memcmp(run.bytes, reference.bytes, run.size));
        av_free(run.bytes);
    }
    q.adapter = 0;
    /* No level plays a file that is no video: that is at fault, not a part. */
    static const char *junk = "test_shim.txt";
    FILE *text = fopen(junk, "wb");
    assert(text && fwrite(junk, 1, 13, text) == 13 && !fclose(text));
    test_l2 = (TestL2){.encoders = every, .gpu = 1};
    const int movie = q.l1.live.video.fd;
    for (q.level = FULL; q.level <= SOFTWARE; ++q.level) {
        q.l1.live.video.fd = l2_test_open(junk);
        L2Run run = l2_run(&q);
        assert(run.status && run.result.fault == BM_L2_FAULT_SOURCE && !test_l2_seen.gpu_opened);
        close(q.l1.live.video.fd);
    }
    q.l1.live.video.fd = movie;
    remove(junk);
    /* Still pictures are composed once and need no device; neither does MPEG-2. */
    const struct { uint32_t source, kind, level, ran; } still[] = {
        {BM_L2_SOURCE_HOLD, BM_L2_H264, FULL, HARDWARE}, {BM_L2_SOURCE_BLANK, BM_L2_H264, COMPOSE, HARDWARE},
        {BM_L2_SOURCE_BLANK, BM_L2_H264, SOFTWARE, SOFTWARE}, {BM_L2_SOURCE_PLAY, BM_L2_MPEG2, FULL, SOFTWARE},
    };
    for (unsigned n = 0; n < sizeof(still) / sizeof(still[0]); ++n) {
        q.source = still[n].source; q.kind = still[n].kind; q.level = still[n].level; q.end_us = 1000000; asked = 0;
        L2Run run = l2_run(&q);
        assert(!run.status && !run.error && run.packets == 30 && run.result.level == still[n].ran && !test_l2_seen.gpu_opened);
        av_free(run.bytes);
    }
    q.source = BM_L2_SOURCE_PLAY; q.kind = BM_L2_H264; q.end_us = 10000000;

    /* Afterwards a failure ends the segment with its own cause. Everything
     * delivered before it is unchanged, and nothing stays allocated. */
    enum { ALL = 1 << FULL | 1 << READBACK | 1 << UPLOAD | 1 << COMPOSE, TEXTURES = 1 << FULL | 1 << UPLOAD, MEMORY = 1 << READBACK | 1 << COMPOSE };
    const struct { uint32_t fault, delay, code; int error, levels; } faults[] = {
        {TEST_GPU_UPLOAD_LOST, 0, BM_L2_FAULT_DEVICE, AVERROR_EXTERNAL, ALL},
        {TEST_GPU_COMPOSE_LOST, 2, BM_L2_FAULT_DEVICE, AVERROR_EXTERNAL, ALL},
        {TEST_GPU_FINISH_LOST, 0, BM_L2_FAULT_DEVICE, AVERROR_EXTERNAL, ALL},
        {TEST_GPU_TO_LOST, 0, BM_L2_FAULT_DEVICE, AVERROR_UNKNOWN, 1 << UPLOAD | 1 << COMPOSE},
        {TEST_GPU_FROM_LOST, 0, BM_L2_FAULT_DEVICE, AVERROR_UNKNOWN, MEMORY},
        {TEST_GPU_COMPOSE_MEMORY, 0, BM_L2_FAULT_RESOURCES, AVERROR(ENOMEM), ALL},
        {TEST_GPU_POOL_EMPTY, 3, BM_L2_FAULT_RESOURCES, AVERROR(ENOMEM), ALL},
        {TEST_GPU_SOURCE_REFUSED, 0, BM_L2_FAULT_DECODER, AVERROR_DECODER_NOT_FOUND, ALL},
        {TEST_GPU_SOFTWARE_DECODER, 0, BM_L2_FAULT_DECODER, AVERROR_DECODER_NOT_FOUND, 1 << FULL | 1 << READBACK},
        {TEST_GPU_LATE, 2, BM_L2_FAULT_DEVICE_TIMEOUT, AVERROR(ETIMEDOUT), ALL},
        {TEST_GPU_CANCELLED, 1, 0, AVERROR_EXIT, ALL},
        /* Whether it refused the textures or broke shows in what came out. */
        {TEST_ENCODER_BREAKS, 0, BM_L2_FAULT_ENCODER, AVERROR_EXTERNAL, ALL},
        /* An encoder that keeps every picture is stuck, not out of memory. */
        {TEST_GPU_FINE, 40, BM_L2_FAULT_TIMEOUT, AVERROR(ETIMEDOUT), TEXTURES},
        {TEST_ENCODER_STALLS, 0, BM_L2_FAULT_TIMEOUT, AVERROR(ETIMEDOUT), ALL},
    };
    for (unsigned n = 0; n < sizeof(faults) / sizeof(faults[0]); ++n) for (unsigned at = 0; at < 20; at += 5) for (q.level = FULL; q.level <= COMPOSE; ++q.level) {
        if (((faults[n].fault == TEST_GPU_FINE || faults[n].fault == TEST_ENCODER_STALLS) && at) || !(faults[n].levels & 1 << q.level)) continue;
        test_l2 = (TestL2){.encoders = every, .gpu = 1, .delay = faults[n].delay, .fault = faults[n].fault, .fault_at = at, .cancel = &flag};
        if (faults[n].fault == TEST_ENCODER_BREAKS) test_l2.fault_at += 2;
        test_l2.decoded_at = at + 2;
        q.stall_ms = 50; flag = 0; asked = 0;
        L2Run run = l2_run(&q);
        assert(!run.status && run.error == faults[n].error && run.result.fault == faults[n].code && run.result.level == q.level);
        /* Twenty waits of a millisecond are the stand-in's whole patience. */
        assert(test_l2_seen.waits == (faults[n].fault == TEST_GPU_LATE || faults[n].fault == TEST_GPU_CANCELLED ? 20u : 0));
        const int taken = (int)test_l2_seen.composed - (faults[n].fault == TEST_GPU_FROM_LOST || faults[n].fault == TEST_ENCODER_BREAKS || faults[n].fault == TEST_ENCODER_STALLS);
        assert(run.packets == FFMAX(0, taken - (int)faults[n].delay));
        assert(run.size < reference.size && (!run.size || !memcmp(run.bytes, reference.bytes, run.size)));
        av_free(run.bytes);
    }
    /* A paused receiver keeps a packet waiting for minutes. An encoder that
     * gave it out is not stuck, however long ago it refused a picture. */
    q.end_us = 200000;
    for (q.level = FULL; q.level <= COMPOSE; ++q.level) {
        test_l2 = (TestL2){.encoders = every, .gpu = 1, .delay = 1, .fault = TEST_ENCODER_BUSY, .fault_at = 3, .hold_us = 80000};
        q.stall_ms = 50; asked = 0;
        L2Run run = l2_run(&q);
        assert(!run.status && !run.error && !run.result.fault && run.packets == 6);
        assert(run.size < reference.size && !memcmp(run.bytes, reference.bytes, run.size));
        av_free(run.bytes);
    }
    close(q.l1.live.video.fd);
    remove(path);
    av_free(reference.bytes);
    test_l2 = (TestL2){0};
}

#ifdef _WIN32
/* The Windows backend's real shaders against composite.c, on Microsoft's
 * software adapter. This is evidence about the composition only: there is no
 * D3D11VA decoder, no hardware encoder and no vendor's driver here. */
static ID3D11Texture2D *d3d11_texture(ID3D11Device *device, UINT width, UINT height, UINT slices, UINT bind, int memory) {
    const D3D11_TEXTURE2D_DESC desc = {
        .Width = width, .Height = height, .MipLevels = 1, .ArraySize = slices, .Format = DXGI_FORMAT_NV12, .SampleDesc = {.Count = 1},
        .Usage = memory ? D3D11_USAGE_STAGING : D3D11_USAGE_DEFAULT, .BindFlags = bind, .CPUAccessFlags = memory ? D3D11_CPU_ACCESS_WRITE : 0,
    };
    ID3D11Texture2D *texture = NULL;
    return SUCCEEDED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &texture)) ? texture : NULL;
}
/* What a decoder hands over, written like libavutil does through a texture in
 * memory: a slice of an array. Where the adapter makes no array of this layout,
 * as Microsoft's software one, it is a texture of its own and `slice` turns 0. */
static ID3D11Texture2D *d3d11_picture(ID3D11Device *device, ID3D11DeviceContext *context, const AVFrame *f, int crop, UINT slices, UINT *slice) {
    static const UINT binds[] = {D3D11_BIND_DECODER, D3D11_BIND_SHADER_RESOURCE};
    const UINT width = FFALIGN(f->width + crop, 16), height = FFALIGN(f->height + crop, 16) + 16;
    ID3D11Texture2D *texture = NULL, *memory = d3d11_texture(device, width, height, 1, 0, 1);
    /* Only copied from, so what else it could be bound to does not matter. */
    for (unsigned n = 0; !texture && n < FF_ARRAY_ELEMS(binds); ++n) texture = d3d11_texture(device, width, height, slices, binds[n], 0);
    if (!texture) { slices = 1; *slice = 0; texture = d3d11_texture(device, width, height, 1, D3D11_BIND_SHADER_RESOURCE, 0); }
    assert(texture && memory);
    for (UINT n = 0; n < slices; ++n) {
        D3D11_MAPPED_SUBRESOURCE map;
        assert(SUCCEEDED(ID3D11DeviceContext_Map(context, (ID3D11Resource *)memory, 0, D3D11_MAP_WRITE, 0, &map)));
        uint8_t *luma = map.pData, *chroma = luma + (size_t)map.RowPitch * height;
        /* Neither the other slices nor what lies outside the picture may be seen. */
        for (UINT j = 0; j < height; ++j) memset(luma + (size_t)j * map.RowPitch, 235, width);
        for (UINT j = 0; j < height / 2; ++j) memset(chroma + (size_t)j * map.RowPitch, 60, width);
        for (int j = 0; n == *slice && j < f->height; ++j) memcpy(luma + (size_t)(j + crop) * map.RowPitch + crop, f->data[0] + j * f->linesize[0], f->width);
        for (int j = 0; n == *slice && j < f->height / 2; ++j) for (int i = 0; i < f->width / 2; ++i) for (int k = 0; k < 2; ++k)
            chroma[(size_t)(j + crop / 2) * map.RowPitch + crop + 2 * i + k] = f->data[1 + k][j * f->linesize[1 + k] + i];
        ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)memory, 0);
        ID3D11DeviceContext_CopySubresourceRegion(context, (ID3D11Resource *)texture, n, 0, 0, 0, (ID3D11Resource *)memory, 0, NULL);
    }
    ID3D11Texture2D_Release(memory);
    return texture;
}
/* The largest difference from an I420 frame, and how many samples differ. */
static int d3d11_compare(ID3D11Device *device, ID3D11DeviceContext *context, ID3D11Texture2D *target, const AVFrame *f, int *different) {
    D3D11_TEXTURE2D_DESC desc;
    D3D11_MAPPED_SUBRESOURCE map;
    ID3D11Texture2D *memory = NULL;
    int most = 0;
    ID3D11Texture2D_GetDesc(target, &desc);
    desc.Usage = D3D11_USAGE_STAGING; desc.BindFlags = 0; desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    assert(SUCCEEDED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &memory)));
    ID3D11DeviceContext_CopyResource(context, (ID3D11Resource *)memory, (ID3D11Resource *)target);
    assert(SUCCEEDED(ID3D11DeviceContext_Map(context, (ID3D11Resource *)memory, 0, D3D11_MAP_READ, 0, &map)));
    const uint8_t *luma = map.pData, *chroma = luma + (size_t)map.RowPitch * desc.Height;
    *different = 0;
    for (int plane = 0; plane < 3; ++plane) for (int j = 0; j < (plane ? f->height / 2 : f->height); ++j)
        for (int i = 0; i < (plane ? f->width / 2 : f->width); ++i) {
            const int drawn = plane ? chroma[(size_t)j * map.RowPitch + 2 * i + plane - 1] : luma[(size_t)j * map.RowPitch + i];
            const int off = abs(drawn - f->data[plane][j * f->linesize[plane] + i]);
            most = FFMAX(most, off); *different += off != 0;
        }
    ID3D11DeviceContext_Unmap(context, (ID3D11Resource *)memory, 0);
    ID3D11Texture2D_Release(memory);
    return most;
}
static int d3d11_never(void *opaque) { (void)opaque; return 0; }
static int d3d11_always(void *opaque) { (void)opaque; return 1; }
/* Whether this machine has to be able to run what follows. */
static void d3d11_skipped(const char *why, HRESULT hr) {
    printf("d3d11 composition: NOT EXECUTED, %s (%08lx)\n", why, (unsigned long)hr);
    assert(!getenv("BILIKARA_REQUIRE_D3D11"));
}
static void d3d11_tests(void) {
    /* The product's entry first: with a hardware adapter that decodes it
     * opens and closes, without one it leaves nothing but a reason. */
    static uint8_t none[64 * 48];
    setvbuf(stdout, NULL, _IONBF, 0); /* a failed check aborts */
    for (uint32_t second = 0; second < 2; ++second) {
        L2Gpu product = {.width = 64, .height = 48, .y = none, .a = none, .u = none, .v = none, .ac = none, .timeout_us = L2_GPU_TIMEOUT_US, .cancelled = d3d11_never, .second = second};
        const int opened = l2_d3d11_open(&product);
        printf("d3d11 product device %u: %d, lacks %u, %u hardware adapters, %04x:%04x\n", second, opened, product.lacks, product.adapters, product.vendor, product.adapter);
        assert(opened ? product.lacks || opened == AVERROR(ENOMEM) : product.adapters > second);
        if (!opened) {
            AVBufferRef *inputs = product.inputs(&product, 63, 47);
            assert(inputs);
            av_buffer_unref(&inputs);
            product.release(&product);
            av_buffer_unref(&product.outputs); av_buffer_unref(&product.device);
        }
        assert(!product.outputs && !product.device && !product.state);
    }

    HMODULE library = LoadLibraryExW(L"d3d11.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    const PFN_D3D11_CREATE_DEVICE create = library ? (PFN_D3D11_CREATE_DEVICE)(void *)GetProcAddress(library, "D3D11CreateDevice") : NULL;
    static const D3D_FEATURE_LEVEL levels[] = {D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_9_3};
    const BmPanel cards[] = {
        {.area = {8, 6, 120, 50}, .box = {8, 6, 120, 50}, .corner = 18, .sigma = 6, .saturation = 1.2f, .opacity = 1},
        {.area = {200, 40, 90, 64}, .box = {200.5f, 40.25f, 88.75f, 63}, .corner = 12.5f, .sigma = 11.5f, .saturation = 1, .opacity = .4f},
        {.area = {140, 6, 40, 20}, .box = {141, 7, 38, 18}, .corner = 0, .sigma = 30, .saturation = 1.8f, .opacity = 1}, /* mirrored more than once */
        {.area = {8, 60, 30, 30}, .box = {8, 60, 30, 30}, .corner = 15, .sigma = 0, .saturation = 0, .opacity = 1},
    };
    const struct { int width, height, full, crop, out_width, out_height, overlay; uint32_t panels; } cases[] = {
        {640, 360, 0, 0, 640, 360, 0, 0}, {640, 360, 0, 0, 640, 360, 1, 0}, {640, 360, 0, 2, 1920, 1080, 1, 0},
        {1920, 1080, 0, 0, 1920, 1080, 1, 0}, {1440, 1080, 1, 0, 1920, 1080, 1, 0}, {854, 480, 1, 4, 1280, 720, 1, 0},
        {1080, 1920, 0, 0, 1280, 720, 1, 0}, {4096, 2304, 0, 0, 1920, 1088, 1, 0},
        {640, 360, 0, 0, 640, 360, 0, 1}, {640, 360, 0, 0, 640, 360, 1, 4}, {854, 480, 1, 4, 1280, 720, 1, 3},
    };
    for (unsigned at = 0; at < FF_ARRAY_ELEMS(levels); ++at) {
        ID3D11Device *device = NULL;
        ID3D11DeviceContext *context = NULL;
        const HRESULT hr = create ? create(NULL, D3D_DRIVER_TYPE_WARP, NULL, 0, &levels[at], 1, D3D11_SDK_VERSION, &device, NULL, &context) : E_FAIL;
        if (FAILED(hr)) { d3d11_skipped("no software adapter at this feature level", hr); continue; }
        int worst[2] = {0}, total = 0, arrays = 0;
        for (unsigned n = 0; n < FF_ARRAY_ELEMS(cases); ++n) {
            const int width = cases[n].out_width, height = cases[n].out_height;
            const size_t pixels = (size_t)width * height;
            uint64_t asked = 0;
            AVCodecContext encoder = {.colorspace = AVCOL_SPC_BT709};
            const BmL2Request request = {.overlay = cases[n].overlay ? l2_test_overlay : NULL, .overlay_opaque = &asked};
            BmL2Result result = {0};
            L2Video s = {.request = &request, .result = &result, .encoder = &encoder, .width = width, .height = height, .out = av_frame_alloc(), .scaled = av_frame_alloc(),
                .rgba = av_mallocz(pixels * 4), .y = av_mallocz(pixels), .a = av_mallocz(pixels), .u = av_mallocz(pixels / 4), .v = av_mallocz(pixels / 4), .ac = av_mallocz(pixels / 4)};
            assert(s.out && s.scaled && !l2_frame_buffer(s.scaled, width, height) && s.rgba && s.y && s.a && s.u && s.v && s.ac);
            L2Gpu gpu = {.width = width, .height = height, .y = s.y, .a = s.a, .u = s.u, .v = s.v, .ac = s.ac, .timeout_us = 60000000, .cancelled = d3d11_never};
            const int attached = l2_d3d11_attach(&gpu, device, context, NULL, NULL, NULL);
            if (levels[at] < D3D_FEATURE_LEVEL_10_0) {
                printf("d3d11 at feature level %x: refused with %d, lacks %u\n", levels[at], attached, gpu.lacks);
                assert(attached == AVERROR(ENOSYS) && gpu.lacks && !gpu.state);
            } else assert(!attached);
            AVFrame *decoded_frame = NULL;
            ID3D11Texture2D *decoded = NULL, *target = NULL;
            if (!attached) {
                L2Picture source = {.frame = l2_test_picture(cases[n].width, cases[n].height, (int)n)};
                source.info = l2_describe(&s, cases[n].width, cases[n].height, AV_PIX_FMT_YUV420P, cases[n].full ? AVCOL_RANGE_JPEG : AVCOL_RANGE_MPEG, AVCOL_SPC_BT709);
                decoded_frame = source.frame;
                UINT slice = 2;
                decoded = d3d11_picture(device, context, source.frame, cases[n].crop, 3, &slice);
                arrays += slice > 0;
                const D3D11_TEXTURE2D_DESC desc = {
                    .Width = (UINT)width, .Height = (UINT)height, .MipLevels = 1, .ArraySize = 1, .Format = DXGI_FORMAT_NV12,
                    .SampleDesc = {.Count = 1}, .Usage = D3D11_USAGE_DEFAULT, .BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE,
                };
                assert(SUCCEEDED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &target)));
                const AVFrame texture = {.data = {(uint8_t *)decoded, (uint8_t *)(intptr_t)slice}, .format = AV_PIX_FMT_D3D11};
                AVFrame out = {.data = {(uint8_t *)target, NULL}, .format = AV_PIX_FMT_D3D11};
                /* Two overlay images: the whole one, then a changed rectangle. */
                for (int round = 0; round < (cases[n].overlay ? 2 : 1); ++round) {
                    const uint64_t before = s.generation;
                    s.gpu = &gpu;
                    while (cases[n].overlay && s.generation == before) assert(!l2_overlay_update(&s, width, height));
                    s.gpu = NULL;
                    assert(!l2_output(&s, &source));
                    if (cases[n].panels && !av_frame_is_writable(s.out)) assert(!av_frame_make_writable(s.out));
                    for (uint32_t i = 0; i < cases[n].panels; ++i) test_backdrop(s.out, &cards[i]);
                    if (s.boxes) l2_blend(&s, s.out);
                    if (!s.fitted[0]) assert(!l2_refit(&s, cases[n].width, cases[n].height, cases[n].full));
                    BmFrame info = source.info;
                    info.visible.x = info.visible.y = (uint32_t)cases[n].crop;
                    const L2GpuPicture picture = {&texture, &info, {(uint32_t)s.fit[0], (uint32_t)s.fit[1], (uint32_t)s.fit[2], (uint32_t)s.fit[3]}, s.box, s.boxes, cards, cases[n].panels};
                    const int64_t since = av_gettime_relative();
                    assert(!gpu.compose(&gpu, &picture, &out));
                    gpu.cancelled = d3d11_always; /* a stopped output does not wait */
                    const int stopped = gpu.finish(&gpu, &out);
                    assert(!stopped || stopped == AVERROR_EXIT);
                    gpu.cancelled = d3d11_never;
                    assert(!gpu.finish(&gpu, &out));
                    const int64_t took = av_gettime_relative() - since;
                    int different;
                    const int most = d3d11_compare(device, context, target, s.out, &different);
                    printf("d3d11 %x %dx%d%s crop %d -> %dx%d overlay %u panels %u: largest difference %d, %d samples, %lld us\n", levels[at], cases[n].width, cases[n].height,
                           cases[n].full ? " full" : "", cases[n].crop, width, height, s.boxes, cases[n].panels, most, different, (long long)took);
                    worst[cases[n].panels > 0] = FFMAX(worst[cases[n].panels > 0], most); ++total;
                }
                assert(gpu.copied.count == (cases[n].overlay ? 2u : 1u));
                gpu.release(&gpu);
            }
            assert(!gpu.state);
            if (decoded) ID3D11Texture2D_Release(decoded);
            if (target) ID3D11Texture2D_Release(target);
            av_frame_free(&decoded_frame); av_frame_free(&s.out); av_frame_free(&s.scaled); av_freep(&s.columns);
            av_free(s.rgba); av_free(s.y); av_free(s.a); av_free(s.u); av_free(s.v); av_free(s.ac);
            if (attached) break;
        }
        ID3D11DeviceContext_ClearState(context); ID3D11DeviceContext_Flush(context);
        ID3D11DeviceContext_Release(context);
        const ULONG left = ID3D11Device_Release(device);
        printf("d3d11 composition at %x: %d pictures, largest difference %d, with panels %d, %lu device references left%s\n", levels[at], total, worst[0], worst[1], (unsigned long)left,
               arrays || !total ? "" : "; slices of an array NOT EXECUTED, this adapter makes none");
        /* Whole numbers may not differ at all; a Gaussian in fractions may
         * round the other way. */
        assert(!worst[0] && worst[1] <= 1 && !left);
    }
    if (library) FreeLibrary(library);
}
#endif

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

/* Test-only decoder of a finished video: its 8-bit 4:2:0 pictures of one size,
 * packed one after another as Y, U, V. Returns how many there are, also beyond
 * `capacity`, or an AVERROR. Machines without a fixture FFmpeg need it. */
BM_EXPORT int32_t bm_test_pictures_v1(const char *path, uint32_t width, uint32_t height, uint8_t *to, uint64_t capacity) {
    AVFormatContext *format = NULL;
    AVCodecContext *decoder = NULL;
    AVPacket *packet = av_packet_alloc();
    AVFrame *f = av_frame_alloc();
    const uint64_t size = (uint64_t)width * height * 3 / 2;
    int pictures = 0, stream = -1, eof = 0, ret = !packet || !f ? AVERROR(ENOMEM) : avformat_open_input(&format, path, NULL, NULL);
    if (ret >= 0) ret = avformat_find_stream_info(format, NULL);
    const AVCodec *codec = NULL;
    if (ret >= 0) ret = stream = av_find_best_stream(format, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
    if (ret >= 0) ret = (decoder = avcodec_alloc_context3(codec)) ? avcodec_parameters_to_context(decoder, format->streams[stream]->codecpar) : AVERROR(ENOMEM);
    if (ret >= 0) { decoder->thread_count = 4; ret = avcodec_open2(decoder, codec, NULL); }
    while (ret >= 0) {
        ret = avcodec_receive_frame(decoder, f);
        if (ret >= 0) {
            if (f->format != AV_PIX_FMT_YUV420P || f->width != (int)width || f->height != (int)height || f->flags & AV_FRAME_FLAG_CORRUPT) { ret = AVERROR_INVALIDDATA; break; }
            if ((uint64_t)(pictures + 1) * size <= capacity)
                ret = av_image_copy_to_buffer(to + pictures * size, (int)size, (const uint8_t *const *)f->data, f->linesize, f->format, f->width, f->height, 1);
            ++pictures;
            continue;
        }
        if (ret == AVERROR_EOF) { ret = 0; break; }
        if (ret != AVERROR(EAGAIN) || eof) break;
        ret = av_read_frame(format, packet);
        if (ret == AVERROR_EOF) { eof = 1; ret = avcodec_send_packet(decoder, NULL); continue; }
        if (ret >= 0 && packet->stream_index == stream) ret = avcodec_send_packet(decoder, packet);
        av_packet_unref(packet);
    }
    av_frame_free(&f); av_packet_free(&packet); avcodec_free_context(&decoder); avformat_close_input(&format);
    return ret < 0 ? ret : pictures;
}

/* Test-only copy of a video whose pictures are those that the platform's own
 * decoder hands over, kept sample by sample as I_PCM; without such a decoder
 * here, those of the software decoder. Some systems convert the pictures on
 * their way out, and a compositor can only be held to what it is given.
 * Returns 1 for the platform's decoder, 0 for the other, or an AVERROR. */
static enum AVPixelFormat test_platform_format(AVCodecContext *c, const enum AVPixelFormat *offered) {
    const enum AVPixelFormat *wanted = c->opaque;
    /* A Mac names a device without having the hardware: its format is then
     * offered once, fails, and is missing when this is asked again. */
    if (c->hw_device_ctx) for (int n = 0; offered[n] != AV_PIX_FMT_NONE; ++n) if (offered[n] == *wanted) return *wanted;
    for (int n = 0; offered[n] != AV_PIX_FMT_NONE; ++n) if (!(av_pix_fmt_desc_get(offered[n])->flags & AV_PIX_FMT_FLAG_HWACCEL)) return offered[n];
    return AV_PIX_FMT_NONE;
}
BM_EXPORT int32_t bm_test_platform_song_v1(const char *path, const char *copy) {
#ifdef _WIN32
    const enum AVHWDeviceType type = AV_HWDEVICE_TYPE_D3D11VA;
    enum AVPixelFormat wanted = AV_PIX_FMT_D3D11;
#else
    const enum AVHWDeviceType type = AV_HWDEVICE_TYPE_VIDEOTOOLBOX;
    enum AVPixelFormat wanted = AV_PIX_FMT_VIDEOTOOLBOX;
#endif
    AVFormatContext *format = NULL, *out = NULL;
    AVCodecContext *decoder = NULL;
    AVBufferRef *device = NULL;
    AVPacket *packet = av_packet_alloc(), *coded = NULL;
    AVFrame *f = av_frame_alloc(), *memory = av_frame_alloc();
    AVStream *from = NULL, *to = NULL;
    const AVCodec *codec = NULL;
    uint32_t number = 0;
    int stream = -1, eof = 0, ret = !packet || !f || !memory ? AVERROR(ENOMEM) : avformat_open_input(&format, path, NULL, NULL);
    int platform = 0;
    (void)av_hwdevice_ctx_create(&device, type, NULL, NULL, 0);
    if (ret >= 0) ret = avformat_find_stream_info(format, NULL);
    if (ret >= 0) ret = stream = av_find_best_stream(format, AVMEDIA_TYPE_VIDEO, -1, -1, &codec, 0);
    if (ret >= 0) from = format->streams[stream];
    if (ret >= 0) ret = (decoder = avcodec_alloc_context3(codec)) ? avcodec_parameters_to_context(decoder, from->codecpar) : AVERROR(ENOMEM);
    if (ret >= 0) {
        decoder->opaque = &wanted; decoder->get_format = test_platform_format;
        if (device && !(decoder->hw_device_ctx = av_buffer_ref(device))) ret = AVERROR(ENOMEM);
    }
    if (ret >= 0) ret = avcodec_open2(decoder, codec, NULL);
    if (ret >= 0) ret = avformat_alloc_output_context2(&out, NULL, "mp4", copy);
    while (ret >= 0) {
        ret = avcodec_receive_frame(decoder, f);
        if (ret >= 0) {
            const AVFrame *picture = f;
            if (!number) platform = f->format == wanted;
            if (platform != (f->format == wanted)) { ret = AVERROR_INVALIDDATA; break; }
            if (platform) {
                av_frame_unref(memory);
                memory->format = AV_PIX_FMT_NV12;
                if ((ret = av_hwframe_transfer_data(memory, f, 0)) < 0 || (ret = av_frame_copy_props(memory, f)) < 0) break;
                picture = memory;
            }
            AVFrame plain = *picture; /* the writer knows two layouts; the range is a tag of its own */
            if (plain.format == AV_PIX_FMT_YUVJ420P) { plain.format = AV_PIX_FMT_YUV420P; plain.color_range = AVCOL_RANGE_JPEG; }
            coded = test_encode(100u << 8 | 40, number++, &plain);
            if (!to) { /* the parameter sets are in front of every picture */
                const uint8_t *slice = coded->data;
                while (slice < coded->data + coded->size - 5 && !(!slice[0] && !slice[1] && !slice[2] && slice[3] == 1 && slice[4] == 0x65)) ++slice;
                const int sets = (int)(slice - coded->data);
                if (!(to = avformat_new_stream(out, NULL)) || !(to->codecpar->extradata = av_mallocz((size_t)sets + AV_INPUT_BUFFER_PADDING_SIZE))) { ret = AVERROR(ENOMEM); break; }
                memcpy(to->codecpar->extradata, coded->data, (size_t)sets); to->codecpar->extradata_size = sets;
                to->codecpar->codec_type = AVMEDIA_TYPE_VIDEO; to->codecpar->codec_id = AV_CODEC_ID_H264;
                to->codecpar->width = plain.width; to->codecpar->height = plain.height;
                to->time_base = from->time_base; to->avg_frame_rate = from->avg_frame_rate;
                if ((ret = avio_open(&out->pb, copy, AVIO_FLAG_WRITE)) < 0 || (ret = avformat_write_header(out, NULL)) < 0) break;
            }
            coded->pts = coded->dts = av_rescale_q(f->pts, from->time_base, to->time_base);
            coded->duration = av_rescale_q(f->duration, from->time_base, to->time_base);
            coded->stream_index = 0;
            ret = av_write_frame(out, coded);
            av_packet_free(&coded);
            continue;
        }
        if (ret == AVERROR_EOF) { ret = to ? av_write_trailer(out) : AVERROR_INVALIDDATA; break; }
        if (ret != AVERROR(EAGAIN) || eof) break;
        ret = av_read_frame(format, packet);
        if (ret == AVERROR_EOF) { eof = 1; ret = avcodec_send_packet(decoder, NULL); continue; }
        if (ret >= 0 && packet->stream_index == stream) ret = avcodec_send_packet(decoder, packet);
        av_packet_unref(packet);
    }
    av_packet_free(&coded); av_packet_free(&packet); av_frame_free(&f); av_frame_free(&memory);
    avcodec_free_context(&decoder); av_buffer_unref(&device); avformat_close_input(&format);
    if (out) { if (out->pb) avio_closep(&out->pb); avformat_free_context(out); }
    return ret < 0 ? ret : platform;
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
/* Adds the stand-in GPU, which fails with TEST_GPU_* after so many more
 * pictures, always or (plus 256) once. Plus 512 there is a second adapter
 * without any fault. Returns how often a request has opened one so far. */
BM_EXPORT uint32_t bm_test_l2_gpu_v1(uint32_t fault, uint32_t after) {
    test_l2.gpu = 1; test_l2.fault = fault & 255; test_l2.once = fault >> 8 & 1; test_l2.adapters = 1 + (fault >> 9 & 1); test_l2_seen.second = 0; test_l2.fault_at = test_l2_seen.composed + after; test_l2.decoded_at = test_l2_seen.decoded + after;
    return test_l2_seen.gpu_opened;
}

static void local_thumbnail_budget_tests(void) {
    LvMiddle mid = {0};
    AVCodecContext decoder = {0};
    lv_frame_budget(&decoder, &mid);
    assert(decoder.max_pixels == (BM_MOBILE_HOST ? 4096 * 2160 : 8192 * 4320));
    assert(decoder.get_buffer2 == lv_frame_buffer && decoder.thread_count == 1);
    assert(lv_frame_fits(4096, 2160, AV_PIX_FMT_YUV420P10LE, 4, 1));
    assert(lv_frame_fits(2160, 4096, AV_PIX_FMT_YUV420P, 4, 1));
    assert(!lv_frame_fits(4098, 2160, AV_PIX_FMT_YUV420P, 1, 1));
    assert(!lv_frame_fits(2162, 4096, AV_PIX_FMT_YUV420P, 1, 1));
    assert(!lv_frame_fits(4096, 2160, AV_PIX_FMT_YUV420P10LE, 16, 1));
    assert(lv_frame_fits(8192, 4320, AV_PIX_FMT_YUV420P, 4, 0));
    assert(!lv_frame_fits(8192, 4320, AV_PIX_FMT_YUV420P, 16, 0));
    assert(!lv_frame_fits(8194, 64, AV_PIX_FMT_YUV420P, 1, 0));
    assert(!lv_frame_fits(4320, 8192, AV_PIX_FMT_YUV420P10LE, INT_MAX, 0));
    AVFrame frame = { .width = 8192, .height = 4320, .format = AV_PIX_FMT_YUV420P };
    decoder.refs = 16;
    assert(decoder.get_buffer2(&decoder, &frame, 0) < 0 && mid.over_budget);

    /* A seek can land on a key picture hidden by the presentation edit. */
    uint8_t y[4] = {64, 64, 64, 64}, uv = 128, rgb[12] = {0};
    AVFrame key = { .width = 2, .height = 2, .format = AV_PIX_FMT_YUV420P,
                    .flags = AV_FRAME_FLAG_KEY, .data = {y, &uv, &uv}, .linesize = {2, 1, 1} };
    AVCodecParameters par = {0};
    AVStream st = { .time_base = {1, 1000}, .codecpar = &par };
    LvMiddle edit = { .best = &key, .start = 50, .pts = 49,
                      .key = { .rgb = rgb, .capacity = sizeof(rgb) } };
    lv_remember_key(&edit, &st, 90);
    assert(!edit.key.end_us && !rgb[0]);
    edit.pts = 50;
    lv_remember_key(&edit, &st, 90);
    assert(edit.key.pts_us == 50000 && edit.key.end_us == 90000 && rgb[0]);
}

static void local_hvcc_tests(void) {
    assert(lv_hev1_open_status(0) == BM_OK);
    assert(lv_hev1_open_status(-1) == BM_INVALID_MEDIA);
    assert(lv_hev1_open_status(AVERROR_PATCHWELCOME) == BM_INVALID_MEDIA);
    assert(lv_hev1_open_status(AVERROR(ENOMEM)) == BM_BACKEND_FAILURE);
    assert(lv_hev1_open_status(AVERROR(EIO)) == BM_IO);
    assert(error_status(AVERROR(EPERM)) == BM_IO);
    assert(error_status(AVERROR_PATCHWELCOME) == BM_BACKEND_FAILURE);
    uint8_t source[23 + 4 * 7] = {1}, sorted[sizeof(source)];
    const unsigned types[] = {39, 32, 33, 34};
    source[22] = 4;
    for (int i = 0; i < 4; ++i) {
        uint8_t *a = source + 23 + i * 7;
        a[0] = types[i] | (i ? 0x80 : 0);
        a[2] = 1; a[4] = 2;
        a[5] = types[i] << 1; a[6] = 1;
    }
    memcpy(sorted, source, 23);
    memcpy(sorted + 23, source + 30, 21);
    memcpy(sorted + 44, source + 23, 7);
    int complete;
    assert(lv_hvcc(source, sizeof(source), sorted, &complete) && complete);
    sorted[23] ^= 0x80;
    assert(lv_hvcc(source, sizeof(source), sorted, &complete));
    sorted[50] ^= 1;
    assert(!lv_hvcc(source, sizeof(source), sorted, &complete)); /* SEI payload */
    memcpy(sorted + 44, sorted + 23, 7);
    assert(!lv_hvcc(source, sizeof(source), sorted, &complete)); /* duplicate output */
    assert(!lv_hvcc(sorted, sizeof(sorted), NULL, &complete));   /* duplicate input */
    source[22] = 3;
    assert(!lv_hvcc(source, sizeof(source), NULL, &complete));   /* trailing bytes */
    source[22] = 0;
    assert(lv_hvcc(source, 23, NULL, &complete) && !complete);
    assert(!lv_hvcc(source, 24, NULL, &complete));
    source[22] = 1;
    source[25] = 0;
    assert(!lv_hvcc(source, 26, NULL, &complete)); /* empty array */

    uint8_t sample[] = {0, 0, 0, 3, 64, 1, 0x80};
    AVPacket p = { .data = sample, .size = sizeof(sample) };
    LvNal nal = {0};
    for (int width = 1; width <= 4; ++width) {
        int pos = 4 - width;
        assert(lv_hevc_nal(&p, width, &pos, &nal) == (width != 3));
        if (width != 3) assert(pos == p.size && nal.size == 3 && nal.data == sample + 4);
    }
    for (int end = 0; end < (int)sizeof(sample); ++end) {
        int pos = 0;
        p.size = end;
        assert(!lv_hevc_nal(&p, 4, &pos, &nal));
    }
    p.size = sizeof(sample);
    int pos = 0;
    sample[4] |= 0x80;
    assert(!lv_hevc_nal(&p, 4, &pos, &nal));
    sample[4] = 64; sample[5] = 0;
    pos = 0;
    assert(!lv_hevc_nal(&p, 4, &pos, &nal));
    sample[5] = 1;
    pos = 0;
    memset(sample, 0xff, 4);
    assert(!lv_hevc_nal(&p, 4, &pos, &nal));

    uint8_t pps[] = {68, 1, 0, 0};
    for (int code = 1, width = 1; code <= 65; ++code) {
        if (code == 1 << width) ++width;
        AV_WB16(pps + 2, code << (17 - 2 * width));
        assert(lv_hev1_pps_id((LvNal){pps, 4}) == (code <= 64 ? code - 1 : -1));
        assert(lv_hev1_pps_id((LvNal){pps, 3}) == (code < 16 ? code - 1 : -1));
    }
    pps[2] = pps[3] = 0;
    assert(lv_hev1_pps_id((LvNal){pps, 4}) == -1);
    assert(lv_hev1_pps_id((LvNal){pps, 2}) == -1);

    uint8_t empty[23] = {1};
    AVCodecParameters original = { .codec_id = AV_CODEC_ID_HEVC,
                                   .extradata = empty, .extradata_size = sizeof(empty) };
    LvHev1 h = { .config = source, .size = sizeof(source) };
    LvMux mux = { .original = &original, .hev1 = &h };
    source[22] = 4;
    source[25] = 1;
    memcpy(sorted, source, sizeof(source));
    AVCodecParameters staged = original;
    staged.extradata = sorted;
    staged.extradata_size = sizeof(sorted);
    staged.codec_tag = MKTAG('h','v','c','1');
    assert(lv_staged_config_valid(&mux, &staged));
    sorted[50] ^= 1;
    assert(!lv_staged_config_valid(&mux, &staged));
    sorted[50] ^= 1;
    staged.codec_tag = MKTAG('h','e','v','1');
    assert(!lv_staged_config_valid(&mux, &staged));

    /* Missing key flag must fail before starting the configuration scan. */
    int stop = 1;
    BmVideoInput req = { .cancelled = cancelled, .opaque = &stop };
    mux.write.request = &req;
    assert(lv_hev1_config(&mux, &p, 4) == BM_INVALID_MEDIA);
    p.flags = AV_PKT_FLAG_KEY;
    assert(lv_hev1_config(&mux, &p, 4) == BM_CANCELLED);
    stop = 0;
    mux.received = 1;
    uint8_t header_only[] = {3, 70, 1, 0x80, 2, 2, 1, 3, 76, 1, 0x80};
    p.data = header_only;
    p.size = sizeof(header_only);
    assert(lv_hev1_packet(&mux, &p) == BM_INVALID_MEDIA);
    header_only[8] = 2; /* The last NAL now has a slice payload. */
    assert(lv_hev1_packet(&mux, &p) == BM_OK);
}

static void local_picture_packet_tests(void) {
    /* Presentations earlier than the first must fail in both paths, even
     * if the next layer would otherwise accept a new decode timestamp. */
    AVStream st = { .time_base = {1, 1000} };
    uint8_t byte = 1;
    AVPacket packet = { .data = &byte, .size = 1, .pts = 99, .dts = 80, .duration = 40 };
    LvMux reorder = { .received = 2, .step = 40, .first_pts = 100 };
    assert(lv_mkv_decode_time(&reorder, &packet) == BM_UNSUPPORTED_LAYOUT);
    packet.pts = 100;
    assert(lv_mkv_decode_time(&reorder, &packet) == BM_OK);

    int stop = 1;
    BmVideoInput input = { .cancelled = cancelled, .opaque = &stop };
    BmVideoOutput target = { .action = 1 };
    BmVideoSummary summary = {0};
    AVCodecParameters par = { .codec_id = AV_CODEC_ID_H264 };
    st.codecpar = &par;
    LvMux mux = { .received = 1, .step = 40, .first_pts = 100, .last_dts = AV_NOPTS_VALUE,
                  .input = &st, .output = &st, .target = &target, .summary = &summary };
    mux.write.request = &input;
    packet.pts = 99;
    packet.dts = 80;
    assert(lv_accept(&mux, &packet) == BM_UNSUPPORTED_LAYOUT);
    packet.pts = 101;
    assert(lv_accept(&mux, &packet) == BM_CANCELLED); /* reached the write boundary */

    /* The key check precedes committing a start time. The deliberately
     * nonzero timestamp keeps the positive control out of av_write_frame. */
    stop = 0;
    packet.pts = packet.dts = 1;
    assert(lv_mux_packet(&mux, &packet, st.time_base) == BM_UNSUPPORTED_LAYOUT);
    assert(summary.start_us == 0);
    packet.flags = AV_PKT_FLAG_KEY;
    assert(lv_mux_packet(&mux, &packet, st.time_base) == BM_UNSUPPORTED_LAYOUT);
    assert(summary.start_us == 1000);
}

static void local_aac_repair_tests(void) {
    uint8_t asc[] = {0x11, 0x90}, trim[10] = {0};
    AVCodecParameters par = {
        .codec_type = AVMEDIA_TYPE_AUDIO, .codec_id = AV_CODEC_ID_AAC, .profile = AV_PROFILE_AAC_LOW,
        .sample_rate = 48000, .frame_size = 1024, .ch_layout = AV_CHANNEL_LAYOUT_STEREO,
        .extradata = asc, .extradata_size = sizeof(asc)
    };
    AVPacketSideData sd = { .type = AV_PKT_DATA_SKIP_SAMPLES, .data = trim, .size = sizeof(trim) };
    AVStream st = { .time_base = {1, 48000} };
    BmVideoOutput target = { .action = 2 };
    LvMux m = { .input = &st, .original = &par, .target = &target, .received = 3 };
    AVPacket p = { .pts = 2048, .dts = 2048, .duration = 1024 };
    m.audio.received = 2048;
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_VIDEO_RETRY_AAC);
    assert(lv_audio_error(&m, &p, AVERROR_PATCHWELCOME, 2048) == BM_VIDEO_RETRY_AAC);
    assert(lv_audio_error(&m, &p, AVERROR(EINVAL), 2048) == BM_VIDEO_RETRY_AAC);
    assert(lv_audio_error(&m, &p, AVERROR_EXIT, 2048) == BM_BACKEND_FAILURE);
    assert(lv_audio_error(&m, &p, AVERROR(EIO), 2048) == BM_IO);
    assert(lv_audio_error(&m, &p, AVERROR(ENOMEM), 2048) == BM_BACKEND_FAILURE);
    par.codec_id = AV_CODEC_ID_FLAC;
    assert(lv_audio_error(&m, &p, AVERROR_PATCHWELCOME, 2048) == BM_BACKEND_FAILURE);
    par.codec_id = AV_CODEC_ID_AAC;
    assert(lv_audio_error(&m, NULL, AVERROR_INVALIDDATA, 2048) == BM_INVALID_MEDIA);
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 1024) == BM_INVALID_MEDIA);
    target.start.skip_samples = 1024;
    m.audio.received = 1024;
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 1024) == BM_INVALID_MEDIA);
    target.start.skip_samples = 0;
    m.audio.received = 2048;
    m.received = 4;
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_INVALID_MEDIA);
    m.received = 3;
    p.pts = p.dts = 2049;
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_INVALID_MEDIA);
    p.pts = p.dts = 2048;
    /* Exercise the real decoder, including its private ADTS parse error. */
    int stop = 0;
    BmVideoInput input = { .cancelled = cancelled, .opaque = &stop };
    m.write.request = &input;
    assert(lv_decoder_open(&m, NULL) == BM_OK);
    uint8_t erased[4 + AV_INPUT_BUFFER_PADDING_SIZE] = {0xff, 0xff, 0xff, 0xff};
    p.data = erased;
    p.size = 4;
    assert(lv_decode_audio(&m, &p) == BM_VIDEO_RETRY_AAC);
    m.audio.short_repair = 1;
    assert(lv_decode_audio(&m, &p) == BM_INVALID_MEDIA);
    m.audio.short_repair = 0;
    lv_audio_close(&m.audio);
    asc[1] |= 4; /* 960 samples */
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_INVALID_MEDIA);
    asc[1] = 0x90;
    p.flags = AV_PKT_FLAG_CORRUPT;
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_INVALID_MEDIA);
    p.flags = 0;
    p.duration = 0;
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_INVALID_MEDIA);
    p.duration = 512;
    p.side_data_elems = 1;
    p.side_data = &sd;
    AV_WL32(trim + 4, 512);
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_VIDEO_RETRY_AAC);
    AV_WL32(trim + 4, 511);
    assert(lv_audio_error(&m, &p, AVERROR_INVALIDDATA, 2048) == BM_INVALID_MEDIA);

    AVCodecParameters changed = par;
    st.codecpar = &changed;
    target.action = 3;
    m.audio.repaired = 1;
    assert(lv_input_config_valid(&m));
    changed.extradata_size--;
    assert(!lv_input_config_valid(&m));
    m.audio.repaired = 0;
    assert(lv_input_config_valid(&m));
}

static void local_audio_layout_tests(void) {
    AVChannelLayout unknown = { .order = AV_CHANNEL_ORDER_UNSPEC, .nb_channels = 6 };
    AVChannelLayout resolved = {0}, standard = {0};
    av_channel_layout_default(&standard, 6);
    assert(lv_layout(&unknown, &resolved));
    assert(av_channel_layout_compare(&standard, &resolved) == 0);
    AVChannelLayout side = AV_CHANNEL_LAYOUT_5POINT1;
    assert(lv_layout(&side, &resolved));
    assert(av_channel_layout_compare(&side, &resolved) == 0);
    unknown.nb_channels = 63;
    assert(!lv_layout(&unknown, &resolved));
    AVCodecParameters audio = { .codec_id = AV_CODEC_ID_AAC, .sample_rate = 48000,
                                .ch_layout = unknown };
    LvMux mux = { .original = &audio };
    assert(lv_audio_open(&mux) == BM_UNSUPPORTED_LAYOUT);
    float left[] = { 1.5f, -0.75f }, right[] = { 0.75f, 0.0f };
    uint8_t *planes[] = { (uint8_t *)left, (uint8_t *)right };
    AVFrame out = { .extended_data = planes };
    assert(lv_stereo_peak(&out, 2));
    assert(fabs(left[0] - LV_HEADROOM) < 1e-6 && right[0] == left[0] * 0.5f);
    assert(left[1] == -right[0] && right[1] == 0.0f);
    left[0] = 0.5f; right[0] = -2.0f;
    assert(lv_stereo_peak(&out, 2));
    assert(right[0] < -0.90f && right[0] > -1.0f && left[0] == -right[0] / 4);
    left[1] = NAN;
    assert(!lv_stereo_peak(&out, 2));
}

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
    d3d11_tests();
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
    live_parameter_set_tests();
    local_aac_repair_tests();
    local_audio_layout_tests();
    local_hvcc_tests();
    local_picture_packet_tests();
    local_thumbnail_budget_tests();
    l1_history_tests();
    l2_layout_tests();
    l2_encoder_tests();
    l2_panel_tests();
    l2_blur_tests();
    l2_gpu_tests();
#ifdef __APPLE__
    if (metal_tests()) return 1;
#endif
    puts("shim: 6 groups passed (error mapping, negotiation, cancellation/cleanup, subordinate-open denial, bounded L1 PCM history, L2 encoder choice, layout, blur and GPU lifetime with stand-ins)");
    return 0;
}
