// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The backdrop filter of a BmPanel on the processor, for pictures in system
 * memory. Like composite_metal.m: a Gaussian over the whole samples that the
 * box touches and no others, mirrored at their edges; chroma positions are
 * halved outwards; the saturation acts on the chroma alone; a chroma sample
 * takes the mean coverage of its four luma positions.
 *
 * A wide Gaussian runs at half the size, which costs half as much and stays
 * within one level of the exact one. */
#ifndef BILIKARA_COMPOSITE_BLUR_H
#define BILIKARA_COMPOSITE_BLUR_H
#include "probe.h"
#include <libavutil/common.h>
#include <libavutil/error.h>
#include <libavutil/mem.h>
#include <math.h>

typedef struct { float *memory; unsigned int size; } L2Blur;
/* One plane, or one half of an interleaved one (`step` 2). */
typedef struct { uint8_t *data; ptrdiff_t stride; int step; } L2BlurPlane;

/* GCC vectorizes the loops below at -O3 only; clang and MSVC do at -O2. */
#if defined(__GNUC__) && !defined(__clang__)
#pragma GCC push_options
#pragma GCC optimize("O3")
#endif
static int l2_blur_mirrored(int i, int size) {
    i %= 2 * size;
    if (i < 0) i += 2 * size;
    return i < size ? i : 2 * size - 1 - i;
}
/* In place. `work` holds width * height + width + 4 * reach + 1 values. */
static void l2_blur_gaussian(float *restrict p, int width, int height, float sigma, float *restrict work) {
    const int reach = (int)ceilf(3 * sigma);
    float *restrict rows = work, *restrict line = rows + (size_t)width * height, *restrict weight = line + width + 2 * reach, sum = 1;
    weight[0] = 1;
    for (int k = 1; k <= reach; ++k) { weight[k] = expf(-(float)k * k / (2 * sigma * sigma)); sum += 2 * weight[k]; }
    for (int k = 0; k <= reach; ++k) weight[k] /= sum;
    for (int y = 0; y < height; ++y) {
        const float *restrict from = p + (size_t)y * width;
        float *restrict to = rows + (size_t)y * width;
        for (int x = -reach; x < 0; ++x) line[x + reach] = from[l2_blur_mirrored(x, width)];
        memcpy(line + reach, from, (size_t)width * sizeof(*line));
        for (int x = width; x < width + reach; ++x) line[x + reach] = from[l2_blur_mirrored(x, width)];
        for (int x = 0; x < width; ++x) to[x] = line[x + reach] * weight[0];
        for (int k = 1; k <= reach; ++k) {
            const float *restrict a = line + reach - k, *restrict b = line + reach + k, w = weight[k];
            for (int x = 0; x < width; ++x) to[x] += (a[x] + b[x]) * w;
        }
    }
    for (int y = 0; y < height; ++y) {
        const float *restrict from = rows + (size_t)y * width;
        float *restrict to = p + (size_t)y * width;
        for (int x = 0; x < width; ++x) to[x] = from[x] * weight[0];
        for (int k = 1; k <= reach; ++k) {
            const float *a = rows + (size_t)l2_blur_mirrored(y - k, height) * width, *b = rows + (size_t)l2_blur_mirrored(y + k, height) * width, w = weight[k];
            for (int x = 0; x < width; ++x) to[x] += (a[x] + b[x]) * w;
        }
    }
}
/* The mean of four samples, and back with the tent that fits between them:
 * together they widen the blur by a known amount, which it leaves out. */
static void l2_blur_halve(const float *restrict from, float *restrict to, int width, int height) {
    for (int y = 0; y < height / 2; ++y) {
        const float *restrict a = from + (size_t)2 * y * width, *restrict b = a + width;
        float *restrict out = to + (size_t)y * (width / 2);
        for (int x = 0; x < width / 2; ++x) out[x] = (a[2 * x] + a[2 * x + 1] + b[2 * x] + b[2 * x + 1]) * 0.25f;
    }
}
static void l2_blur_double(const float *restrict from, float *restrict to, int width, int height) {
    const int w = width / 2, h = height / 2;
    for (int y = 0; y < height; ++y) {
        const int row = y / 2, other = av_clip(y & 1 ? row + 1 : row - 1, 0, h - 1);
        const float *restrict a = from + (size_t)row * w, *restrict b = from + (size_t)other * w;
        float *restrict out = to + (size_t)y * width;
        for (int x = 0; x < w; ++x) {
            const int left = FFMAX(x - 1, 0), right = FFMIN(x + 1, w - 1);
            const float middle = a[x] * 0.75f + b[x] * 0.25f;
            out[2 * x] = middle * 0.75f + (a[left] * 0.75f + b[left] * 0.25f) * 0.25f;
            out[2 * x + 1] = middle * 0.75f + (a[right] * 0.75f + b[right] * 0.25f) * 0.25f;
        }
    }
}
/* How much of the pixel around x, y the rounded box covers. */
static inline float l2_blur_covered(const BmPanel *p, float x, float y) {
    const float qx = fabsf(x - p->box[0] - p->box[2] * 0.5f) - p->box[2] * 0.5f + p->corner;
    const float qy = fabsf(y - p->box[1] - p->box[3] * 0.5f) - p->box[3] * 0.5f + p->corner;
    const float outside = (qx > 0 && qy > 0 ? sqrtf(qx * qx + qy * qy) : FFMAX(qx, qy)) - p->corner;
    return av_clipf(0.5f - outside, 0, 1) * p->opacity;
}
static int l2_blur_plane(L2Blur *blur, const BmPanel *p, L2BlurPlane plane, int half) {
    /* Samples the box reaches into by more than the rounding of its edges. */
    int from[2], size[2];
    const uint32_t start[2] = {p->area.x, p->area.y}, end[2] = {p->area.x + p->area.width, p->area.y + p->area.height};
    for (int axis = 0; axis < 2; ++axis) {
        const int first = av_clip((int)floor(p->box[axis] + 1. / 256), (int)start[axis], (int)end[axis] - 1);
        const int until = av_clip((int)ceil((double)p->box[axis] + p->box[axis + 2] - 1. / 256), first + 1, (int)end[axis]);
        from[axis] = first >> half; size[axis] = ((until + half) >> half) - from[axis];
    }
    const int width = size[0], height = size[1], smaller = !((width | height) & 1);
    const float sigma = p->sigma / (float)(1 + half);
    const size_t samples = (size_t)width * height, reach = (size_t)ceilf(3 * sigma) + 1;
    av_fast_malloc(&blur->memory, &blur->size, (2 * samples + samples / 4 + (size_t)width + 4 * reach + 8) * sizeof(*blur->memory));
    if (!blur->memory) return AVERROR(ENOMEM);
    float *behind = blur->memory, *halved = behind + samples, *work = halved + samples / 4;
    uint8_t *first = plane.data + from[1] * plane.stride + (ptrdiff_t)from[0] * plane.step;
    for (int y = 0; y < height; ++y) {
        const uint8_t *in = first + y * plane.stride;
        float *out = behind + (size_t)y * width;
        if (plane.step == 1) for (int x = 0; x < width; ++x) out[x] = in[x];
        else for (int x = 0; x < width; ++x) out[x] = in[(ptrdiff_t)x * plane.step];
    }
    if (smaller && sigma >= 8) {
        l2_blur_halve(behind, halved, width, height);
        /* Taking the mean adds 1/4 to the variance and the tent 3/4. */
        l2_blur_gaussian(halved, width / 2, height / 2, sqrtf(sigma * sigma - 1) / 2, work);
        l2_blur_double(halved, behind, width, height);
    } else if (sigma > 0) l2_blur_gaussian(behind, width, height, sigma, work);
    if (half && p->saturation != 1)
        for (size_t n = 0; n < samples; ++n) behind[n] = av_clipf(128 + (behind[n] - 128) * p->saturation, 0, 255);
    /* Between the rounded corners only the outer samples are not covered whole. */
    for (int y = 0; y < height; ++y) {
        uint8_t *out = first + y * plane.stride;
        const float *in = behind + (size_t)y * width, py = (float)((from[1] + y) << half);
        for (int x = 0; x < width; ++x) {
            const float px = (float)((from[0] + x) << half);
            const float cover = half ? (l2_blur_covered(p, px + 0.5f, py + 0.5f) + l2_blur_covered(p, px + 1.5f, py + 0.5f) +
                                        l2_blur_covered(p, px + 0.5f, py + 1.5f) + l2_blur_covered(p, px + 1.5f, py + 1.5f)) * 0.25f
                                     : l2_blur_covered(p, px + 0.5f, py + 0.5f);
            uint8_t *sample = &out[(ptrdiff_t)x * plane.step];
            *sample = (uint8_t)(*sample + (in[x] - *sample) * cover + 0.5f);
        }
    }
    return 0;
}
#if defined(__GNUC__) && !defined(__clang__)
#pragma GCC pop_options
#endif
/* Y, U and V of a writable picture, 8-bit 4:2:0. The panels never overlap. */
static int l2_blur_panels(L2Blur *blur, const L2BlurPlane planes[3], const BmPanel *panels, uint32_t count) {
    for (uint32_t n = 0; n < count; ++n)
        for (int plane = 0; plane < 3; ++plane) {
            const int ret = panels[n].opacity > 0 ? l2_blur_plane(blur, &panels[n], planes[plane], plane > 0) : 0;
            if (ret < 0) return ret;
        }
    return 0;
}
#endif
