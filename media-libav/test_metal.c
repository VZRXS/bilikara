/* The Metal backend on a real Metal device, hosted runners' virtual ones
 * included. Every sample must equal the picture composite.c makes of the same
 * input in system memory, whether the source comes from a hardware decoder or
 * is uploaded and whether the output is used as it is or read back, which are
 * the four ways the GPU takes part. Behind a panel, where the GPU adds up
 * weights in floating point, one level is allowed. Prints what ran; without a device it says so, and
 * BILIKARA_TEST_REQUIRE_METAL turns that into a failure. */
#include <CoreVideo/CoreVideo.h>
#include <libavutil/avassert.h>
#include <libavutil/hwcontext.h>

static uint32_t metal_seed;
static uint8_t metal_noise(void) { metal_seed = metal_seed * 1103515245u + 12345u; return (uint8_t)(metal_seed >> 16); }

/* What libav's VideoToolbox decoder hands out: NV12 on an IOSurface, without
 * asking for Metal compatibility. Filled with noise, in light and dark blocks
 * where a blur has to show its shape. */
static AVFrame *metal_decoded(int width, int height, OSType format, int blocks) {
    const void *key = kCVPixelBufferIOSurfacePropertiesKey;
    const void *none = CFDictionaryCreate(NULL, NULL, NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CFDictionaryRef attributes = CFDictionaryCreate(NULL, &key, &none, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
    CVPixelBufferRef pixels = NULL;
    av_assert0(CVPixelBufferCreate(NULL, (size_t)width, (size_t)height, format, attributes, &pixels) == kCVReturnSuccess);
    CFRelease(attributes); CFRelease(none);
    av_assert0(CVPixelBufferLockBaseAddress(pixels, 0) == kCVReturnSuccess);
    for (size_t plane = 0; plane < 2; ++plane) {
        uint8_t *data = CVPixelBufferGetBaseAddressOfPlane(pixels, plane);
        const size_t stride = CVPixelBufferGetBytesPerRowOfPlane(pixels, plane);
        for (int j = 0; j < height >> plane; ++j) for (int i = 0; i < width; ++i) {
            const uint8_t noise = metal_noise();
            data[(size_t)j * stride + i] = !blocks ? noise : (i / 90 + (j << plane) / 70) & 1 ? 128 + noise / 2 : noise / 2;
        }
    }
    CVPixelBufferUnlockBaseAddress(pixels, 0);
    AVFrame *f = av_frame_alloc();
    av_assert0(f);
    f->format = AV_PIX_FMT_VIDEOTOOLBOX; f->width = width; f->height = height;
    f->data[3] = (uint8_t *)pixels;
    return f;
}
/* Samples of `visible` in an NV12 pixel buffer as a planar picture. */
static AVFrame *metal_read(CVPixelBufferRef pixels, const BmRect *visible) {
    AVFrame *f = av_frame_alloc();
    av_assert0(f && !l2_frame_buffer(f, (int)visible->width, (int)visible->height));
    av_assert0(CVPixelBufferLockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly) == kCVReturnSuccess);
    for (size_t plane = 0; plane < 2; ++plane) {
        const uint8_t *data = CVPixelBufferGetBaseAddressOfPlane(pixels, plane);
        const size_t stride = CVPixelBufferGetBytesPerRowOfPlane(pixels, plane);
        const uint32_t w = (visible->width + plane) >> plane, h = (visible->height + plane) >> plane;
        for (uint32_t j = 0; j < h; ++j) for (uint32_t i = 0; i < w; ++i) {
            const uint8_t *from = data + ((visible->y >> plane) + j) * stride + (visible->x & ~(uint32_t)plane) + (i << plane);
            if (!plane) f->data[0][(ptrdiff_t)j * f->linesize[0] + i] = *from;
            else for (int n = 0; n < 2; ++n) f->data[1 + n][(ptrdiff_t)j * f->linesize[1 + n] + i] = from[n];
        }
    }
    CVPixelBufferUnlockBaseAddress(pixels, kCVPixelBufferLock_ReadOnly);
    return f;
}
/* A planar picture as a software decoder's, interleaved and uploaded the way
 * the core does it. */
static AVFrame *metal_uploaded(AVBufferRef *pool, const AVFrame *planar) {
    AVFrame *memory = av_frame_alloc(), *f = av_frame_alloc();
    av_assert0(memory && f);
    memory->format = AV_PIX_FMT_NV12; memory->width = planar->width; memory->height = planar->height;
    av_assert0(av_frame_get_buffer(memory, 0) >= 0);
    for (int j = 0; j < planar->height; ++j) memcpy(memory->data[0] + j * memory->linesize[0], planar->data[0] + j * planar->linesize[0], (size_t)planar->width);
    for (int j = 0; j < (planar->height + 1) / 2; ++j) for (int i = 0; i < (planar->width + 1) / 2; ++i) for (int n = 0; n < 2; ++n)
        memory->data[1][j * memory->linesize[1] + 2 * i + n] = planar->data[1 + n][j * planar->linesize[1 + n] + i];
    av_assert0(av_hwframe_get_buffer(pool, f, 0) >= 0 && av_hwframe_transfer_data(f, memory, 0) >= 0);
    av_frame_free(&memory);
    return f;
}
/* An output picture read back into system memory by libavutil, planar again. */
static AVFrame *metal_read_back(const AVFrame *out) {
    AVFrame *memory = av_frame_alloc(), *f = av_frame_alloc();
    av_assert0(memory && f && !l2_frame_buffer(f, out->width, out->height));
    memory->format = AV_PIX_FMT_NV12;
    av_assert0(av_hwframe_transfer_data(memory, out, 0) >= 0 && memory->format == AV_PIX_FMT_NV12);
    for (int j = 0; j < out->height; ++j) memcpy(f->data[0] + j * f->linesize[0], memory->data[0] + j * memory->linesize[0], (size_t)out->width);
    for (int j = 0; j < out->height / 2; ++j) for (int i = 0; i < out->width / 2; ++i) for (int n = 0; n < 2; ++n)
        f->data[1 + n][j * f->linesize[1 + n] + i] = memory->data[1][j * memory->linesize[1] + 2 * i + n];
    av_frame_free(&memory);
    return f;
}
/* BmPanel as probe.h says it, in double precision, with a Gaussian that
 * reaches twice as far as the kernels' and is summed without any texture. */
static double metal_covered(const BmPanel *p, double x, double y) {
    const double qx = fabs(x - p->box[0] - p->box[2] / 2.) - p->box[2] / 2. + p->corner, qy = fabs(y - p->box[1] - p->box[3] / 2.) - p->box[3] / 2. + p->corner;
    const double outside = hypot(FFMAX(qx, 0), FFMAX(qy, 0)) + FFMIN(FFMAX(qx, qy), 0) - p->corner;
    return av_clipd(0.5 - outside, 0, 1) * p->opacity;
}
static void metal_gaussian(const double *from, double *to, int size, int step, double sigma) {
    const int reach = (int)ceil(6 * sigma);
    for (int i = 0; i < size; ++i) {
        double sum = 0, weights = 0;
        for (int k = -reach; k <= reach; ++k) {
            int at = (i + k) % (2 * size);
            if (at < 0) at += 2 * size;
            const double weight = k ? exp(-(double)k * k / (2 * sigma * sigma)) : 1;
            sum += weight * from[(at < size ? at : 2 * size - 1 - at) * step]; weights += weight;
        }
        to[i * step] = sum / weights;
    }
}
static void metal_backdrop(AVFrame *f, const BmPanel *p) {
    for (int plane = 0; plane < 3; ++plane) {
        const int half = plane > 0, stride = f->linesize[plane];
        const int left = (int)floor(p->box[0] + 1e-3) >> half, top = (int)floor(p->box[1] + 1e-3) >> half;
        const int width = (((int)ceil(p->box[0] + p->box[2] - 1e-3) + half) >> half) - left, height = (((int)ceil(p->box[1] + p->box[3] - 1e-3) + half) >> half) - top;
        uint8_t *samples = f->data[plane] + top * stride + left;
        double *a = av_malloc_array((size_t)width * height, sizeof(*a)), *b = av_malloc_array((size_t)width * height, sizeof(*b));
        av_assert0(a && b);
        for (int j = 0; j < height; ++j) for (int i = 0; i < width; ++i) a[j * width + i] = samples[j * stride + i];
        for (int j = 0; j < height; ++j) metal_gaussian(a + j * width, b + j * width, width, 1, p->sigma / (1. + half));
        for (int i = 0; i < width; ++i) metal_gaussian(b + i, a + i, height, width, p->sigma / (1. + half));
        for (int j = 0; j < height; ++j) for (int i = 0; i < width; ++i) {
            double behind = a[j * width + i], alpha = 0;
            if (half) behind = av_clipd(128 + (behind - 128) * p->saturation, 0, 255);
            for (int n = 0; n < (half ? 4 : 1); ++n)
                alpha += metal_covered(p, ((left + i) << half) + 0.5 + n % 2, ((top + j) << half) + 0.5 + n / 2) / (half ? 4 : 1);
            samples[j * stride + i] = (uint8_t)lrint(samples[j * stride + i] * (1 - alpha) + behind * alpha);
        }
        av_free(a); av_free(b);
    }
}
/* The page's request notice and three cards at 1080p, scaled to the output:
 * boxes between pixels, one still fading, and extremes at small sizes. */
static BmPanel metal_panel(int n, int width, int height) {
    static const float boxes[BM_L2_PANELS][4] = {{0.6771f, 0.0372f, 0.3021f, 0.1223f}, {0.05f, 0.3f, 0.12f, 0.2f}, {0.2f, 0.55f, 0.3127f, 0.25f}, {0.7f, 0.6f, 0.2f, 0.3f}};
    const float unit = height / 1080.f, sigma[BM_L2_PANELS] = {27 * unit, 18 * unit, 0, 130 * unit};
    BmPanel p = {.corner = (n ? 14 : 27) * unit, .sigma = sigma[n], .saturation = n == 1 ? 1 : n == 3 ? 3 : 1.12f, .opacity = n == 1 ? 0.37f : 1};
    for (int k = 0; k < 4; ++k) p.box[k] = boxes[n][k] * (k & 1 ? height : width);
    p.area.x = (uint32_t)p.box[0] & ~1u; p.area.y = (uint32_t)p.box[1] & ~1u;
    p.area.width = (((uint32_t)ceil(p.box[0] + p.box[2]) + 1) & ~1u) - p.area.x; p.area.height = (((uint32_t)ceil(p.box[1] + p.box[3]) + 1) & ~1u) - p.area.y;
    return p;
}
static int metal_never(void *opaque) { (void)opaque; return 0; }

/* The real backend inside the test library, reporting its device lost at the
 * n-th picture from now on; 0 never. The GPU is then still at work. */
static uint32_t metal_lost_at;
static int (*metal_finish)(L2Gpu *, AVFrame *);
static int metal_finish_or_lose(L2Gpu *gpu, AVFrame *out) {
    if (metal_lost_at && !--metal_lost_at) return AVERROR_EXTERNAL;
    return metal_finish(gpu, out);
}
static int test_metal_open(L2Gpu *gpu) {
    const int ret = l2_metal_open(gpu);
    if (ret >= 0) { metal_finish = gpu->finish; gpu->finish = metal_finish_or_lose; }
    return ret;
}
BM_EXPORT void bm_test_l2_metal_v1(uint32_t lost_at) { metal_lost_at = lost_at; }

static int metal_tests(void) {
    static const struct { int texture_width, texture_height, width, height; uint32_t x, y; int out_width, out_height, full; uint32_t boxes, panels; } cases[] = {
        {1920, 1088, 1920, 1080, 0, 0, 1920, 1080, 0, 2, 0}, /* padded rows of the decoder */
        {1920, 1080, 1920, 1080, 0, 0, 1920, 1080, 1, 2, 0}, /* levels only */
        {1280, 720, 1280, 720, 0, 0, 1920, 1080, 0, 0, 0},
        {640, 480, 640, 480, 0, 0, 1920, 1080, 1, 8, 0},     /* bars at the sides */
        {960, 720, 960, 720, 0, 0, 1280, 720, 1, 3, 0},      /* the same unscaled */
        {4096, 1716, 4096, 1716, 0, 0, 1920, 1080, 0, 1, 0}, /* bars above and below */
        {1080, 1920, 1080, 1920, 0, 0, 1280, 720, 0, 2, 0},
        {1936, 1096, 1920, 1080, 4, 4, 1280, 720, 0, 2, 0},  /* cropped at the start */
        {162, 92, 161, 91, 0, 0, 320, 180, 0, 2, 0},
        {1920, 1088, 1920, 1080, 0, 0, 1920, 1080, 0, 2, 4},
        {960, 720, 960, 720, 0, 0, 1280, 720, 1, 0, 2},   /* across the edge of a bar */
        {960, 720, 960, 720, 0, 0, 1280, 720, 1, 3, 4},
        {162, 92, 161, 91, 0, 0, 320, 180, 0, 2, 3},
    };
    unsigned compared = 0;
    uint64_t behind = 0, off = 0; /* samples of panels, and those one level away */
    metal_seed = 1;
    for (unsigned n = 0; n < FF_ARRAY_ELEMS(cases); ++n) {
        const BmL2Request request = {0};
        BmL2Result result = {0};
        L2Video s = {.request = &request, .result = &result, .width = cases[n].out_width, .height = cases[n].out_height};
        const size_t pixels = (size_t)s.width * s.height;
        const BmRect whole = {0, 0, (uint32_t)s.width, (uint32_t)s.height}, visible = {cases[n].x, cases[n].y, (uint32_t)cases[n].width, (uint32_t)cases[n].height};
        s.rgba = av_mallocz(pixels * 4); s.y = av_mallocz(pixels); s.a = av_mallocz(pixels);
        s.u = av_mallocz(pixels / 4); s.v = av_mallocz(pixels / 4); s.ac = av_mallocz(pixels / 4);
        s.out = av_frame_alloc(); s.scaled = av_frame_alloc(); s.encoder = avcodec_alloc_context3(NULL);
        av_assert0(s.rgba && s.y && s.a && s.u && s.v && s.ac && s.out && s.scaled && s.encoder && !l2_frame_buffer(s.scaled, s.width, s.height));
        L2Gpu gpu = {.width = s.width, .height = s.height, .y = s.y, .a = s.a, .u = s.u, .v = s.v, .ac = s.ac, .timeout_us = 5000000, .cancelled = metal_never};
        if (l2_metal_open(&gpu) < 0) {
            av_assert0(!n); /* a device does not come and go */
            printf("metal: NOT EXECUTED, this machine offers no usable Metal device\n");
            return getenv("BILIKARA_TEST_REQUIRE_METAL") ? 1 : 0;
        }
        for (uint32_t b = 0; b < cases[n].boxes; ++b) {
            s.box[b] = (BmRect){(8 + b % 4 * (whole.width / 4)) & ~1u, (6 + b / 4 * (whole.height / 2)) & ~1u, (whole.width / 5) & ~1u, (whole.height / 3) & ~1u};
            for (uint32_t j = 0; j < s.box[b].height; ++j) for (uint32_t i = 0; i < s.box[b].width; ++i) {
                uint8_t *p = s.rgba + ((size_t)(s.box[b].y + j) * whole.width + s.box[b].x + i) * 4;
                p[3] = metal_noise() % 5 ? metal_noise() : 0;
                for (int c = 0; c < 3; ++c) p[c] = (uint8_t)(metal_noise() * p[3] / 255);
            }
        }
        l2_convert_overlay(&s, s.width, s.height, &whole);
        AVFrame *decoded = metal_decoded(cases[n].texture_width, cases[n].texture_height,
            cases[n].full ? kCVPixelFormatType_420YpCbCr8BiPlanarFullRange : kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange, cases[n].panels > 0);
        L2Picture picture = {metal_read((CVPixelBufferRef)decoded->data[3], &visible), {0}};
        picture.info = l2_describe(&s, cases[n].width, cases[n].height, AV_PIX_FMT_YUV420P, cases[n].full ? AVCOL_RANGE_JPEG : AVCOL_RANGE_MPEG, AVCOL_SPC_BT709);
        s.boxes = cases[n].boxes;
        av_assert0(l2_refit(&s, cases[n].width, cases[n].height, cases[n].full) >= 0 && l2_output(&s, &picture) >= 0);
        BmPanel panels[BM_L2_PANELS];
        for (uint32_t b = 0; b < cases[n].panels; ++b) { panels[b] = metal_panel((int)b, s.width, s.height); metal_backdrop(s.out, &panels[b]); }
        if (s.boxes) l2_blend(&s, s.out);

        BmFrame info = picture.info;
        info.storage = gpu.storage; info.format = BM_PIXEL_NV12; info.visible = visible;
        info.width = (uint32_t)cases[n].texture_width; info.height = (uint32_t)cases[n].texture_height;
        AVBufferRef *pool = gpu.inputs(&gpu, cases[n].width, cases[n].height);
        av_assert0(pool);
        AVFrame *uploaded = metal_uploaded(pool, picture.frame);
        BmFrame plain = info;
        plain.visible = (BmRect){0, 0, visible.width, visible.height};
        plain.width = (uint32_t)((AVHWFramesContext *)pool->data)->width; plain.height = (uint32_t)((AVHWFramesContext *)pool->data)->height;
        const BmRect fit = {(uint32_t)s.fit[0], (uint32_t)s.fit[1], (uint32_t)s.fit[2], (uint32_t)s.fit[3]};
        const L2GpuPicture jobs[2] = {{decoded, &info, fit, s.box, s.boxes, panels, cases[n].panels}, {uploaded, &plain, fit, s.box, s.boxes, panels, cases[n].panels}};
        av_assert0(gpu.upload(&gpu, &whole, 1) >= 0);
        if (!n) {
            /* A picture the kernels cannot read is the decoder's part, not a lost device. */
            AVFrame *deep = metal_decoded(cases[n].texture_width, cases[n].texture_height, kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange, 0);
            AVFrame *out = av_frame_alloc();
            const L2GpuPicture job = {deep, &info, fit, s.box, s.boxes, NULL, 0};
            av_assert0(out && av_hwframe_get_buffer(gpu.outputs, out, 0) >= 0 && gpu.compose(&gpu, &job, out) == AVERROR_DECODER_NOT_FOUND);
            CVPixelBufferRelease((CVPixelBufferRef)deep->data[3]); deep->data[3] = NULL;
            av_frame_free(&deep); av_frame_free(&out);
        }
        /* All four ways, and more rounds than the pool keeps pictures: a
         * reused one is written anew. */
        for (int round = 0; round < L2_GPU_OUTPUTS + 4; ++round) {
            AVFrame *out = av_frame_alloc();
            av_assert0(out && av_hwframe_get_buffer(gpu.outputs, out, 0) >= 0 && out->format == gpu.format);
            const int composed = gpu.compose(&gpu, &jobs[round & 1], out), finished = composed < 0 ? composed : gpu.finish(&gpu, out);
            if (finished < 0) { printf("metal: case %u round %d failed with %d\n", n, round, finished); return 1; }
            AVFrame *f = round & 2 ? metal_read_back(out) : metal_read((CVPixelBufferRef)out->data[3], &whole);
            uint64_t wrong = 0;
            for (int plane = 0; plane < 3; ++plane) for (int j = 0; j < s.height >> !!plane; ++j) for (int i = 0; i < s.width >> !!plane; ++i) {
                const int by = abs(f->data[plane][(ptrdiff_t)j * f->linesize[plane] + i] - s.out->data[plane][(ptrdiff_t)j * s.out->linesize[plane] + i]);
                int within = 0;
                for (uint32_t b = 0; b < cases[n].panels; ++b) {
                    const BmRect *r = &panels[b].area;
                    const uint32_t x = (uint32_t)i << !!plane, y = (uint32_t)j << !!plane;
                    within |= x >= r->x && x < r->x + r->width && y >= r->y && y < r->y + r->height;
                }
                behind += within; off += by == 1 && within;
                wrong += by > within;
            }
            if (wrong) {
                printf("metal: case %u, source %s, output %s: %llu samples differ\n", n, round & 1 ? "uploaded" : "decoded", round & 2 ? "read back" : "direct", (unsigned long long)wrong);
                return 1;
            }
            av_frame_free(&f); av_frame_free(&out);
            ++compared;
        }
        av_frame_free(&uploaded); av_buffer_unref(&pool);
        CVPixelBufferRelease((CVPixelBufferRef)decoded->data[3]); decoded->data[3] = NULL;
        av_frame_free(&decoded); av_frame_free(&picture.frame);
        gpu.release(&gpu);
        av_buffer_unref(&gpu.outputs); av_buffer_unref(&gpu.device);
        av_frame_free(&s.out); av_frame_free(&s.scaled); av_freep(&s.columns); avcodec_free_context(&s.encoder);
        av_freep(&s.rgba); av_freep(&s.y); av_freep(&s.a); av_freep(&s.u); av_freep(&s.v); av_freep(&s.ac);
    }
    printf("metal: %u pictures in %u cases and all 4 arrangements equal the system memory path, in every sample outside panels\n", compared, (unsigned)FF_ARRAY_ELEMS(cases));
    printf("metal: of %llu samples behind panels %llu are one level from the exact blur, none further\n", (unsigned long long)behind, (unsigned long long)off);
    return 0;
}
