// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The Metal backend of a composited cast: VideoToolbox decodes into pixel
 * buffers, one compute kernel per plane fits, converts and overlays them, and
 * VideoToolbox encodes the result. Both ends are pixel buffers Metal maps as
 * textures, so no picture passes through system memory here. Where one end
 * cannot take part, libavutil fills the input pool or reads the output back.
 *
 * The kernels repeat the integer arithmetic of l2_scale_plane, l2_refit and
 * l2_mix, so both paths produce the same picture to the last bit. Only the
 * blur behind a panel is floating point. */
#include "composite_gpu.h"
#import <CoreVideo/CoreVideo.h>
#import <Metal/Metal.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_videotoolbox.h>
#include <libavutil/time.h>
#include <math.h>
#include <string.h>
#define L2_METAL_SOURCE(...) "#include <metal_stdlib>\nusing namespace metal;\n" #__VA_ARGS__

/* Mirror Job and Panel below: rectangles are x, y, width, height. The kernels'
 * positions fit 32 bits up to 4096 source samples across 1920. */
typedef struct {
    uint32_t visible[4], fit[4], overlay[BM_L2_RECTS][4]; /* in luma samples */
    uint32_t origin[2], size[2]; /* what this pass writes, in samples of its plane */
    uint32_t full, overlays, panels, unused;
} L2MetalJob;
/* A wider blur takes every second sample, or fewer still. */
#define L2_METAL_WEIGHTS 196
typedef struct {
    uint32_t area[2][4]; /* the box in whole samples of luma and chroma */
    float box[4], corner, opacity, saturation, unused;
    uint32_t taps[2], stride[2]; /* to each side */
    float weight[2][L2_METAL_WEIGHTS];
} L2MetalPanel;
_Static_assert(BM_L2_RECTS == 8 && sizeof(L2MetalJob) == 192 && L2_METAL_WEIGHTS == 196 && sizeof(L2MetalPanel) == 1648, "the kernels below");

static const char l2_metal_source[] = L2_METAL_SOURCE(
struct Job { uint4 visible; uint4 fit; uint4 overlay[8]; uint2 origin; uint2 size; uint full; uint overlays; uint panels; uint unused; };
struct Panel { uint4 area[2]; float4 box; float corner; float opacity; float saturation; float unused; uint taps[2]; uint stride[2]; float weight[2][196]; };
typedef texture2d<float, access::read> Read;
typedef texture2d<float, access::write> Write;

static bool inside(uint2 p, uint4 r) { return all(p >= r.xy) && all(p < r.xy + r.zw); }
static uint2 levels(float4 c) { return uint2(round(c.xy * 255.0f)); }

/* Output sample i of `to` on the source axis: its position and 8-bit weight. */
static uint2 place(uint i, uint from, uint to) {
    uint f = (2 * i + 1) * from * 256 / (2 * to);
    f = min(f > 128 ? f - 128 : 0u, (from - 1) << 8);
    return uint2(f >> 8, f & 255);
}
static uint2 fitted(Read source, uint2 p, uint4 visible, uint4 fit) {
    uint2 x = place(p.x - fit.x, visible.z, fit.z);
    uint2 y = place(p.y - fit.y, visible.w, fit.w);
    uint2 a = visible.xy + uint2(x.x, y.x);
    uint2 b = visible.xy + min(uint2(x.x, y.x) + 1, visible.zw - 1);
    uint2 top = levels(source.read(a)) * (256 - x.y) + levels(source.read(uint2(b.x, a.y))) * x.y;
    uint2 bottom = levels(source.read(uint2(a.x, b.y))) * (256 - x.y) + levels(source.read(b)) * x.y;
    return (top * (256 - y.y) + bottom * y.y + 32768) >> 16;
}
static uint over(uint base, float add, float alpha) {
    uint a = uint(round(alpha * 255.0f));
    return min(255u, (base * (255 - a) + 127) / 255 + uint(round(add * 255.0f)));
}
static bool overlaid(uint2 p, constant Job &job, uint shift) {
    for (uint n = 0; n < job.overlays; ++n) if (inside(p, job.overlay[n] >> shift)) return true;
    return false;
}

/* A Gaussian over the samples of the panel's box alone, mirrored at its
 * edges, in one direction. p counts from the corner of the box. */
static uint mirrored(int i, int size) {
    i = i % (2 * size);
    if (i < 0) i += 2 * size;
    return uint(i < size ? i : 2 * size - 1 - i);
}
static float2 blurred(Read from, uint2 p, constant Panel &panel, uint plane, bool down) {
    uint4 r = panel.area[plane];
    int taps = int(panel.taps[plane]);
    float2 sum = float2(0.0f, 0.0f);
    for (int k = -taps; k <= taps; ++k) {
        int step = k * int(panel.stride[plane]);
        uint2 at = down ? uint2(p.x, mirrored(int(p.y) + step, int(r.w))) : uint2(mirrored(int(p.x) + step, int(r.z)), p.y);
        sum = sum + from.read(r.xy + at).xy * panel.weight[plane][abs(k)];
    }
    return sum;
}
/* How much of the pixel around p the rounded box covers. */
static float covered(float2 p, constant Panel &panel) {
    float2 q = abs(p - panel.box.xy - panel.box.zw * 0.5f) - panel.box.zw * 0.5f + float2(panel.corner, panel.corner);
    float outside = length(max(q, float2(0.0f, 0.0f))) + min(max(q.x, q.y), 0.0f) - panel.corner;
    return clamp(0.5f - outside, 0.0f, 1.0f) * panel.opacity;
}

kernel void l2_luma(Read source [[texture(0)]], Write out [[texture(1)]],
                    Read y [[texture(2)]], Read a [[texture(3)]], Read across [[texture(5)]],
                    constant Job &job [[buffer(0)]], constant Panel *panels [[buffer(1)]], uint2 at [[thread_position_in_grid]]) {
    if (at.x >= job.size.x || at.y >= job.size.y) return;
    uint2 p = job.origin + at;
    uint v = 16;
    if (inside(p, job.fit)) {
        v = fitted(source, p, job.visible, job.fit).x;
        if (job.full) v = 16 + (v * 219 + 127) / 255;
    }
    for (uint n = 0; n < job.panels; ++n) if (inside(p, panels[n].area[0])) {
        float behind = blurred(across, p - panels[n].area[0].xy, panels[n], 0, true).x * 255.0f;
        v = uint(round(mix(float(v), behind, covered(float2(p) + float2(0.5f, 0.5f), panels[n]))));
    }
    if (overlaid(p, job, 0)) v = over(v, y.read(p).x, a.read(p).x);
    out.write(float4(float(v) / 255.0f), p);
}
kernel void l2_chroma(Read source [[texture(0)]], Write out [[texture(1)]],
                      Read u [[texture(2)]], Read v [[texture(3)]], Read a [[texture(4)]], Read across [[texture(5)]],
                      constant Job &job [[buffer(0)]], constant Panel *panels [[buffer(1)]], uint2 at [[thread_position_in_grid]]) {
    if (at.x >= job.size.x || at.y >= job.size.y) return;
    uint2 p = job.origin + at;
    uint2 c = uint2(128, 128);
    uint4 fit = job.fit >> 1;
    if (inside(p, fit)) {
        c = fitted(source, p, uint4(job.visible.xy >> 1, (job.visible.zw + 1) >> 1), fit);
        if (job.full) c = (c * 448 + 8191) / 510;
    }
    for (uint n = 0; n < job.panels; ++n) if (inside(p, panels[n].area[1])) {
        float2 grey = float2(128.0f, 128.0f);
        float2 behind = blurred(across, p - panels[n].area[1].xy, panels[n], 1, true) * 255.0f;
        behind = clamp(grey + (behind - grey) * panels[n].saturation, float2(0.0f, 0.0f), float2(255.0f, 255.0f));
        float2 q = float2(p) * 2.0f;
        float alpha = (covered(q + float2(0.5f, 0.5f), panels[n]) + covered(q + float2(1.5f, 0.5f), panels[n]) +
                       covered(q + float2(0.5f, 1.5f), panels[n]) + covered(q + float2(1.5f, 1.5f), panels[n])) * 0.25f;
        c = uint2(round(mix(float2(c), behind, float2(alpha, alpha))));
    }
    if (overlaid(p, job, 1)) {
        float alpha = a.read(p).x;
        c = uint2(over(c.x, u.read(p).x, alpha), over(c.y, v.read(p).x, alpha));
    }
    out.write(float4(float(c.x) / 255.0f, float(c.y) / 255.0f, 0.0f, 1.0f), p);
}
/* The horizontal half of a panel's blur; the kernels above do the other one
 * where they need it. which: the panel and the plane. */
kernel void l2_across(Read picture [[texture(0)]], Write out [[texture(1)]],
                      constant uint2 &which [[buffer(0)]], constant Panel *panels [[buffer(1)]], uint2 p [[thread_position_in_grid]]) {
    uint4 r = panels[which.x].area[which.y];
    if (p.x >= r.z || p.y >= r.w) return;
    out.write(float4(blurred(picture, p, panels[which.x], which.y, false), 0.0f, 1.0f), r.xy + p);
}
);

/* The device and its kernels. Compiling them is too slow for each segment, so
 * the process keeps them, but never after the device failed. */
@interface L2MetalDevice : NSObject {
@public
    id<MTLDevice> device;
    id<MTLComputePipelineState> kernels[3]; /* luma, chroma, across */
}
@end
@implementation L2MetalDevice
@end
static L2MetalDevice *l2_metal_kept;

@interface L2Metal : NSObject {
@public
    L2MetalDevice *shared;
    id<MTLCommandQueue> queue; /* a failed one may refuse further work */
    CVMetalTextureCacheRef cache;
    id<MTLTexture> overlay[5]; /* y, a, u, v, ac: the planes of L2Gpu */
    id<MTLBuffer> panels;      /* L2MetalPanel[BM_L2_PANELS] */
    /* Made for the first panel, per plane: the picture without any overlay,
     * and the same blurred horizontally. */
    id<MTLTexture> behind[2], across[2];
    id<MTLCommandBuffer> running;
    dispatch_semaphore_t done;
}
@end
@implementation L2Metal
- (void)dealloc { if (cache) CFRelease(cache); }
@end

static L2MetalDevice *l2_metal_device(L2Gpu *gpu) {
    @synchronized ([L2MetalDevice class]) {
        if (l2_metal_kept) return l2_metal_kept;
        L2MetalDevice *made = [L2MetalDevice new];
        if (!(made->device = MTLCreateSystemDefaultDevice())) { gpu->lacks = BM_L2_LACKS_DEVICE; return nil; }
        NSError *error = nil;
        id<MTLLibrary> library = [made->device newLibraryWithSource:@(l2_metal_source) options:nil error:&error];
        static NSString *const names[3] = {@"l2_luma", @"l2_chroma", @"l2_across"};
        BOOL ready = library != nil;
        for (int n = 0; ready && n < 3; ++n) {
            id<MTLFunction> function = [library newFunctionWithName:names[n]];
            if (function) made->kernels[n] = [made->device newComputePipelineStateWithFunction:function error:&error];
            ready = made->kernels[n] != nil;
        }
        if (!ready) {
            av_log(NULL, AV_LOG_ERROR, "Metal kernels unavailable: %s\n", error.localizedDescription.UTF8String);
            gpu->lacks = BM_L2_LACKS_SHADERS;
            return nil;
        }
        return l2_metal_kept = made;
    }
}
/* The next open() starts from a new device. */
static int l2_metal_lost(L2Metal *metal) {
    @synchronized ([L2MetalDevice class]) { if (l2_metal_kept == metal->shared) l2_metal_kept = nil; }
    return AVERROR_EXTERNAL;
}

/* libavutil's own pool does not ask for Metal-compatible buffers, and it never
 * frees one it was given: l2_metal_frames_gone does. */
static void l2_metal_drop(void *opaque, uint8_t *pixels) { (void)opaque; CVPixelBufferRelease((CVPixelBufferRef)pixels); }
static AVBufferRef *l2_metal_output(void *pool, size_t size) {
    CVPixelBufferRef pixels = NULL;
    if (CVPixelBufferPoolCreatePixelBuffer(NULL, pool, &pixels) != kCVReturnSuccess) return NULL;
    AVBufferRef *buffer = av_buffer_create((uint8_t *)pixels, size, l2_metal_drop, NULL, 0);
    if (!buffer) CVPixelBufferRelease(pixels);
    return buffer;
}
static void l2_metal_pool_gone(void *pool) { CVPixelBufferPoolRelease(pool); }
static void l2_metal_frames_gone(AVHWFramesContext *frames) { av_buffer_pool_uninit(&frames->pool); }
/* NV12 pictures that Metal, VideoToolbox and the CPU can all use. */
static AVBufferRef *l2_metal_frames(const L2Gpu *gpu, int width, int height) {
    NSDictionary *attributes = @{
        (__bridge id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
        (__bridge id)kCVPixelBufferWidthKey: @(width),
        (__bridge id)kCVPixelBufferHeightKey: @(height),
        (__bridge id)kCVPixelBufferIOSurfacePropertiesKey: @{},
        (__bridge id)kCVPixelBufferMetalCompatibilityKey: @YES,
    };
    AVBufferRef *made = av_hwframe_ctx_alloc(gpu->device);
    if (!made) return NULL;
    AVHWFramesContext *frames = (AVHWFramesContext *)made->data;
    frames->format = AV_PIX_FMT_VIDEOTOOLBOX; frames->sw_format = AV_PIX_FMT_NV12;
    frames->width = width; frames->height = height;
    ((AVVTFramesContext *)frames->hwctx)->color_range = AVCOL_RANGE_MPEG;
    CVPixelBufferPoolRef pool = NULL;
    if (CVPixelBufferPoolCreate(NULL, NULL, (__bridge CFDictionaryRef)attributes, &pool) == kCVReturnSuccess) {
        frames->pool = av_buffer_pool_init2(sizeof(CVPixelBufferRef), pool, l2_metal_output, l2_metal_pool_gone);
        if (frames->pool) frames->free = l2_metal_frames_gone;
        else CVPixelBufferPoolRelease(pool);
    }
    if (!frames->pool || av_hwframe_ctx_init(made) < 0) av_buffer_unref(&made);
    return made;
}
static AVBufferRef *l2_metal_inputs(L2Gpu *gpu, int width, int height) {
    @autoreleasepool { return l2_metal_frames(gpu, FFALIGN(width, 2), FFALIGN(height, 2)); }
}

/* One plane of a pixel buffer as a texture; `keep` holds what the GPU needs
 * until it is done, because neither object retains the other for it. */
static id<MTLTexture> l2_metal_plane(L2Metal *metal, CVPixelBufferRef pixels, size_t plane, BOOL written, NSMutableArray *keep) {
    NSDictionary *usage = @{(__bridge id)kCVMetalTextureUsage: @(written ? MTLTextureUsageShaderWrite : MTLTextureUsageShaderRead)};
    CVMetalTextureRef mapped = NULL;
    if (CVMetalTextureCacheCreateTextureFromImage(NULL, metal->cache, pixels, (__bridge CFDictionaryRef)usage,
            plane ? MTLPixelFormatRG8Unorm : MTLPixelFormatR8Unorm, CVPixelBufferGetWidthOfPlane(pixels, plane),
            CVPixelBufferGetHeightOfPlane(pixels, plane), plane, &mapped) != kCVReturnSuccess || !mapped) return nil;
    [keep addObject:CFBridgingRelease(mapped)];
    return CVMetalTextureGetTexture(mapped);
}

static int l2_metal_upload(L2Gpu *gpu, const BmRect *changed, uint32_t count) {
    @autoreleasepool {
        L2Metal *metal = (__bridge L2Metal *)gpu->state;
        const uint8_t *const planes[5] = {gpu->y, gpu->a, gpu->u, gpu->v, gpu->ac};
        for (uint32_t n = 0; n < count; ++n)
            for (int plane = 0; plane < 5; ++plane) {
                const int shift = plane > 1;
                const size_t stride = (size_t)gpu->width >> shift, x = changed[n].x >> shift, y = changed[n].y >> shift;
                [metal->overlay[plane] replaceRegion:MTLRegionMake2D(x, y, changed[n].width >> shift, changed[n].height >> shift)
                                         mipmapLevel:0
                                           withBytes:planes[plane] + y * stride + x
                                         bytesPerRow:stride];
            }
        return 0;
    }
}

/* What the kernels need of a panel. Its weights reach three deviations, like
 * the browser engine's. */
static L2MetalPanel l2_metal_panel(const BmPanel *p) {
    L2MetalPanel to = {.box = {p->box[0], p->box[1], p->box[2], p->box[3]}, .corner = p->corner, .opacity = p->opacity, .saturation = p->saturation};
    /* Samples the box reaches into by more than the rounding of its edges. */
    const uint32_t start[2] = {p->area.x, p->area.y}, end[2] = {p->area.x + p->area.width, p->area.y + p->area.height};
    for (int axis = 0; axis < 2; ++axis) {
        const uint32_t from = av_clip((int)floor(p->box[axis] + 1. / 256), (int)start[axis], (int)end[axis] - 1);
        const uint32_t until = av_clip((int)ceil((double)p->box[axis] + p->box[axis + 2] - 1. / 256), (int)from + 1, (int)end[axis]);
        for (uint32_t plane = 0; plane < 2; ++plane) {
            to.area[plane][axis] = from >> plane;
            to.area[plane][axis + 2] = ((until + plane) >> plane) - (from >> plane);
        }
    }
    for (int plane = 0; plane < 2; ++plane) {
        const double sigma = p->sigma / (1. + plane);
        const uint32_t reach = (uint32_t)ceil(3 * sigma);
        to.stride[plane] = 1 + reach / L2_METAL_WEIGHTS;
        to.taps[plane] = reach / to.stride[plane];
        double sum = 0;
        for (uint32_t k = 0; k <= to.taps[plane]; ++k) {
            const double from = (double)k * to.stride[plane], weight = k ? exp(-from * from / (2 * sigma * sigma)) : 1;
            to.weight[plane][k] = (float)weight;
            sum += k ? 2 * weight : weight;
        }
        for (uint32_t k = 0; k <= to.taps[plane]; ++k) to.weight[plane][k] = (float)(to.weight[plane][k] / sum);
    }
    return to;
}
static int l2_metal_scratch(const L2Gpu *gpu, L2Metal *metal) {
    for (int n = 0; n < 4 && !metal->across[1]; ++n) {
        const int plane = n & 1;
        const MTLPixelFormat format = n < 2 ? (plane ? MTLPixelFormatRG8Unorm : MTLPixelFormatR8Unorm) : (plane ? MTLPixelFormatRG16Float : MTLPixelFormatR16Float);
        MTLTextureDescriptor *wanted = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:format width:(NSUInteger)gpu->width >> plane
                                                                                         height:(NSUInteger)gpu->height >> plane mipmapped:NO];
        wanted.usage = MTLTextureUsageShaderRead | MTLTextureUsageShaderWrite;
        wanted.storageMode = MTLStorageModePrivate;
        id<MTLTexture> made = [metal->shared->device newTextureWithDescriptor:wanted];
        if (!made) return AVERROR(ENOMEM);
        if (n < 2) metal->behind[plane] = made; else metal->across[plane] = made;
    }
    return 0;
}
static void l2_metal_pass(id<MTLComputeCommandEncoder> encoder, id<MTLComputePipelineState> kernel, id<MTLTexture> from, id<MTLTexture> to, NSUInteger width, NSUInteger height) {
    const NSUInteger w = kernel.threadExecutionWidth, h = kernel.maxTotalThreadsPerThreadgroup / w;
    [encoder setComputePipelineState:kernel];
    [encoder setTexture:from atIndex:0];
    [encoder setTexture:to atIndex:1];
    [encoder dispatchThreadgroups:MTLSizeMake((width + w - 1) / w, (height + h - 1) / h, 1) threadsPerThreadgroup:MTLSizeMake(w, h, 1)];
}

static int l2_metal_compose(L2Gpu *gpu, const L2GpuPicture *picture, AVFrame *out) {
    @autoreleasepool {
        L2Metal *metal = (__bridge L2Metal *)gpu->state;
        CVPixelBufferRef source = (CVPixelBufferRef)picture->source->data[3], target = (CVPixelBufferRef)out->data[3];
        const OSType format = CVPixelBufferGetPixelFormatType(source);
        const BmRect *v = &picture->info->visible, *f = &picture->fit;
        if ((format != kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange && format != kCVPixelFormatType_420YpCbCr8BiPlanarFullRange) ||
            v->x + v->width > CVPixelBufferGetWidth(source) || v->y + v->height > CVPixelBufferGetHeight(source)) return AVERROR_DECODER_NOT_FOUND;
        if (picture->overlays > BM_L2_RECTS || picture->panels > BM_L2_PANELS) return AVERROR(EINVAL);
        L2MetalJob job = {.visible = {v->x, v->y, v->width, v->height}, .fit = {f->x, f->y, f->width, f->height},
                          .full = picture->info->range == BM_RANGE_FULL};
        for (uint32_t n = 0; n < picture->overlays; ++n) memcpy(job.overlay[n], &picture->overlay[n], sizeof(job.overlay[n]));
        /* finish() saw the GPU leave the previous ones. */
        L2MetalPanel *panels = metal->panels.contents;
        for (uint32_t n = 0; n < picture->panels; ++n) panels[n] = l2_metal_panel(&picture->panel[n]);
        if (picture->panels && l2_metal_scratch(gpu, metal) < 0) return AVERROR(ENOMEM);

        NSMutableArray *keep = [NSMutableArray arrayWithObjects:(__bridge id)source, (__bridge id)target, nil];
        id<MTLCommandBuffer> commands = [metal->queue commandBuffer];
        id<MTLComputeCommandEncoder> encoder = [commands computeCommandEncoder];
        if (!encoder) return AVERROR(ENOMEM);
        [encoder setBuffer:metal->panels offset:0 atIndex:1];
        for (int plane = 0; plane < 2; ++plane) {
            id<MTLTexture> from = l2_metal_plane(metal, source, plane, NO, keep), to = l2_metal_plane(metal, target, plane, YES, keep);
            if (!from || !to) { [encoder endEncoding]; return from ? l2_metal_lost(metal) : AVERROR_DECODER_NOT_FOUND; }
            for (int n = 0; n < 2 + plane; ++n) [encoder setTexture:metal->overlay[plane * 2 + n] atIndex:2 + n];
            /* Never read without panels, but always bound. */
            [encoder setTexture:picture->panels ? metal->across[plane] : metal->overlay[0] atIndex:5];
            for (uint32_t n = 0; n < picture->panels; ++n) {
                const uint32_t *area = panels[n].area[plane], which[2] = {n, (uint32_t)plane};
                L2MetalJob bare = job;
                memcpy(bare.origin, area, sizeof(bare.origin)); memcpy(bare.size, area + 2, sizeof(bare.size));
                [encoder setBytes:&bare length:sizeof(bare) atIndex:0];
                l2_metal_pass(encoder, metal->shared->kernels[plane], from, metal->behind[plane], area[2], area[3]);
                [encoder setBytes:which length:sizeof(which) atIndex:0];
                l2_metal_pass(encoder, metal->shared->kernels[2], metal->behind[plane], metal->across[plane], area[2], area[3]);
            }
            L2MetalJob whole = job;
            whole.size[0] = (uint32_t)to.width; whole.size[1] = (uint32_t)to.height;
            whole.overlays = picture->overlays; whole.panels = picture->panels;
            [encoder setBytes:&whole length:sizeof(whole) atIndex:0];
            l2_metal_pass(encoder, metal->shared->kernels[plane], from, to, to.width, to.height);
        }
        [encoder endEncoding];
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        [commands addCompletedHandler:^(id<MTLCommandBuffer> finished) {
            (void)finished;
            [keep removeAllObjects];
            dispatch_semaphore_signal(done);
        }];
        metal->done = done;
        metal->running = commands;
        [commands commit];
        return 0;
    }
}

static int l2_metal_finish(L2Gpu *gpu, AVFrame *out) {
    (void)out;
    @autoreleasepool {
        L2Metal *metal = (__bridge L2Metal *)gpu->state;
        const int64_t until = av_gettime_relative() + gpu->timeout_us;
        while (dispatch_semaphore_wait(metal->done, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_MSEC))) {
            if (gpu->cancelled(gpu->opaque)) return AVERROR_EXIT;
            if (av_gettime_relative() >= until) { l2_metal_lost(metal); return AVERROR(ETIMEDOUT); }
        }
        CVMetalTextureCacheFlush(metal->cache, 0);
        NSError *error = metal->running.error;
        const BOOL completed = metal->running.status == MTLCommandBufferStatusCompleted;
        metal->running = nil;
        if (completed) return 0;
        return error.code == MTLCommandBufferErrorOutOfMemory ? AVERROR(ENOMEM) : l2_metal_lost(metal);
    }
}

static void l2_metal_release(L2Gpu *gpu) {
    @autoreleasepool { if (gpu->state) (void)CFBridgingRelease(gpu->state); }
    gpu->state = NULL;
}

L2GpuOpen l2_metal_open; /* composite.c declares it too */
int l2_metal_open(L2Gpu *gpu) {
    @autoreleasepool {
        L2Metal *metal = [L2Metal new];
        if (!(metal->shared = l2_metal_device(gpu))) return AVERROR(ENOSYS);
        id<MTLDevice> device = metal->shared->device;
        if (!(metal->queue = [device newCommandQueue]) ||
            !(metal->panels = [device newBufferWithLength:BM_L2_PANELS * sizeof(L2MetalPanel) options:MTLResourceStorageModeShared]) ||
            CVMetalTextureCacheCreate(NULL, NULL, device, NULL, &metal->cache) != kCVReturnSuccess) return AVERROR(ENOMEM);
        for (int plane = 0; plane < 5; ++plane) {
            const int shift = plane > 1;
            metal->overlay[plane] = [device newTextureWithDescriptor:
                [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:MTLPixelFormatR8Unorm width:(NSUInteger)gpu->width >> shift
                                                                  height:(NSUInteger)gpu->height >> shift mipmapped:NO]];
            if (!metal->overlay[plane]) return AVERROR(ENOMEM);
        }
        int ret = av_hwdevice_ctx_create(&gpu->device, AV_HWDEVICE_TYPE_VIDEOTOOLBOX, NULL, NULL, 0);
        if (ret < 0) return ret;
        if (!(gpu->outputs = l2_metal_frames(gpu, gpu->width, gpu->height))) { av_buffer_unref(&gpu->device); return AVERROR(ENOMEM); }
        gpu->format = AV_PIX_FMT_VIDEOTOOLBOX; gpu->storage = BM_FRAME_CV_PIXEL_BUFFER;
        gpu->api = BM_L2_GPU_METAL;
        gpu->inputs = l2_metal_inputs; gpu->upload = l2_metal_upload; gpu->compose = l2_metal_compose;
        gpu->finish = l2_metal_finish; gpu->release = l2_metal_release;
        gpu->state = (void *)CFBridgingRetain(metal);
        return 0;
    }
}
