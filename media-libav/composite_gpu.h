// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The GPU half of a transcode: pictures are fitted and overlaid as textures.
 * composite.c keeps the timeline, the overlay conversion, the parameter-set
 * checks, every limit, and the way of a picture to and from system memory
 * where the decoder or the encoder needs one. One file per platform supplies a backend
 * (composite_d3d11.c, composite_metal.m); it sees nothing but this header.
 *
 * All calls come from the transcoding thread. A negative return ends the use
 * of this backend; afterwards only release() follows. It names the part:
 *   AVERROR(ENOSYS)            open() only: no usable device, or no shaders
 *   AVERROR_DECODER_NOT_FOUND  the GPU cannot read this source picture
 *   AVERROR(ENOMEM)            no memory, or no free picture in a pool
 *   AVERROR(ETIMEDOUT)         the GPU did not finish in time
 *   AVERROR_EXIT               cancelled, also when the time is up as well
 *   anything else              the device is lost
 * An encoder that refuses a texture tells the core itself. A device is
 * recreated by release() and another open(). */
#ifndef BILIKARA_COMPOSITE_GPU_H
#define BILIKARA_COMPOSITE_GPU_H
#include "probe.h"
#include <libavutil/buffer.h>
#include <libavutil/frame.h>

/* Output pictures alive at once: the one being composed and those the encoder
 * still reads. A full ring waits like an encoder that takes no input. */
#define L2_GPU_OUTPUTS 8
/* The GPU must complete one picture within this time. */
#define L2_GPU_TIMEOUT_US 500000
/* Of the overlay planes per 2x2 pixels: Y and alpha, then U, V and alpha. */
#define L2_GPU_OVERLAY_BYTES 11

typedef struct {
    const AVFrame *source;   /* from the decoder or from inputs(), NV12 */
    /* Its picture is info->visible: textures also hold cropped rows. Levels
     * are converted for BM_RANGE_FULL only, as l2_refit does. */
    const BmFrame *info;
    BmRect fit;              /* where the picture goes in the output, black around it */
    const BmRect *overlay;   /* visible overlay parts, never overlapping */
    uint32_t overlays;
    const BmPanel *panel;    /* backdrop filters of the same overlay, drawn below it */
    uint32_t panels;
} L2GpuPicture;

typedef struct L2Gpu L2Gpu;
struct L2Gpu {
    /* Set by the core before open(). */
    int width, height;       /* output, even */
    /* The converted overlay: Y, U and V contributions and their alpha, for
     * out = in * (1 - alpha) + contribution. Luma rows are `width` bytes,
     * chroma rows `width / 2`. */
    const uint8_t *y, *a, *u, *v, *ac;
    int64_t timeout_us;
    int (*cancelled)(void *opaque);
    void *opaque;

    uint32_t second;         /* use the machine's second graphics adapter */

    /* Set by open(). */
    enum AVPixelFormat format; /* of decoder outputs and encoder inputs */
    uint32_t storage;        /* BM_FRAME_* of the same */
    AVBufferRef *device;     /* AVHWDeviceContext shared with the decoder */
    AVBufferRef *outputs;    /* AVHWFramesContext, NV12 at the output size */
    uint32_t api, vendor, adapter; /* BM_L2_GPU_*, PCI ids or 0 */
    uint32_t lacks;          /* BM_L2_LACKS_* when open() fails */
    uint32_t adapters;       /* hardware adapters found, at most 2, or 0: not known */
    void *state;
    BmTransfer copied;       /* whole pictures the backend copied inside the GPU */

    /* A new AVHWFramesContext reference for pictures decoded in memory:
     * `format`, NV12, at least width x height rounded up to even, and readable
     * by compose(). The core owns it and fills its frames with
     * av_hwframe_transfer_data. NULL when it cannot be made. */
    AVBufferRef *(*inputs)(L2Gpu *, int width, int height);
    /* Copies the changed rectangles of the planes above; at first all of them. */
    int (*upload)(L2Gpu *, const BmRect *changed, uint32_t count);
    /* Submits one picture into `out`, a frame of `outputs`. Whatever the GPU
     * uses stays referenced until the GPU is done, even beyond release(). */
    int (*compose)(L2Gpu *, const L2GpuPicture *, AVFrame *out);
    /* Returns once the GPU completed `out`. Checks cancelled() while waiting,
     * and before it gives up with AVERROR(ETIMEDOUT) after timeout_us. */
    int (*finish)(L2Gpu *, AVFrame *out);
    /* Releases everything open() made, with or without unfinished work. The
     * decoder, the encoder and every other frame reference are gone by then. */
    void (*release)(L2Gpu *);
};
/* A backend's entry: fills the second half, or leaves nothing behind but the
 * adapter's ids, what it lacks and how many there are. */
typedef int L2GpuOpen(L2Gpu *);
#endif
