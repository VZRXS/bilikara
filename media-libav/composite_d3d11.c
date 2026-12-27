// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

/* The Windows backend of composite_gpu.h: Media Foundation's encoder and
 * libavcodec's D3D11VA decoder share one device with the shaders below.
 *
 * They compute in whole numbers what l2_scale_plane, l2_refit's level tables
 * and l2_blend compute, one draw per plane, so the result does not depend on a
 * driver's filtering or blending precision. Only a backdrop filter is
 * calculated in fractions. A decoder's texture cannot be read by a shader;
 * each picture is copied once inside the GPU.
 *
 * Everything on the immediate context happens under libavutil's lock: the
 * decoder uses the same one. Feature level 10.0 is enough. */
#define COBJMACROS
#include <d3d11.h>
#include <dxgi.h>
#include <d3dcompiler.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_d3d11va.h>
#include <libavutil/mem.h>
#include <libavutil/time.h>

static const char l2_d3d11_shader[] =
"cbuffer Picture : register(b0) {\n"
"    uint2 size, from;\n"      /* the visible picture in this plane, and where it starts */
"    uint4 fit;\n"             /* its place in the output plane */
"    uint full, chroma, cover, unused;\n"
/* A backdrop filter: every pixel of this plane that its box touches (x, y,
 * width, height), then the box and its corners in output pixels. */
"    uint4 touched;\n"
"    float4 box;\n"
"    float corner, sigma, saturation, opacity;\n" /* sigma in pixels of this plane */
"};\n"
"Texture2D<float4> picture : register(t0);\n"
"Texture2D<float4> overlay : register(t1);\n"
"Texture2D<float4> softened : register(t2);\n"
"float4 whole(uint id : SV_VertexID) : SV_Position {\n"
"    return float4(id == 1 ? 3.0 : -1.0, id == 2 ? 3.0 : -1.0, 0.0, 1.0);\n"
"}\n"
"uint2 texel(uint x, uint y) {\n"
"    return uint2(picture.Load(int3(int(from.x + x), int(from.y + y), 0)).rg * 255.0 + 0.5);\n"
"}\n"
"float4 covered(uint2 p, uint2 value) {\n"
"    if (cover) {\n"
"        uint4 c = uint4(overlay.Load(int3(int2(p), 0)) * 255.0 + 0.5);\n"
"        uint alpha = chroma ? c.a : c.g;\n"
"        if (alpha) value = min((value * (255 - alpha) + 127) / 255 + (chroma ? c.rg : c.rr), 255);\n"
"    }\n"
"    return float4(float2(value) / 255.0, 0.0, 1.0);\n"
"}\n"
"float4 compose(float4 at : SV_Position) : SV_Target {\n"
"    uint2 p = uint2(at.xy), value = chroma ? uint2(128, 128) : uint2(16, 16);\n"
"    if (all(p >= fit.xy) && all(p < fit.xy + fit.zw)) {\n"
"        uint2 f = (2 * (p - fit.xy) + 1) * size * 256 / (2 * fit.zw);\n"
"        f = min(max(f, 128) - 128, (size - 1) * 256);\n"
"        uint2 a = f >> 8, w = f & 255, b = min(a + 1, size - 1);\n"
"        uint2 top = texel(a.x, a.y) * (256 - w.x) + texel(b.x, a.y) * w.x;\n"
"        uint2 bottom = texel(a.x, b.y) * (256 - w.x) + texel(b.x, b.y) * w.x;\n"
"        value = (top * (256 - w.y) + bottom * w.y + 32768) >> 16;\n"
"        if (full) value = chroma ? (value * 224 + 4095) / 255 : 16 + (value * 219 + 127) / 255;\n"
"    }\n"
"    return covered(p, value);\n"
"}\n"
/* One direction of the Gaussian over the touched pixels, mirrored at their
 * edges with the edge pixel repeated. */
"float2 spread(Texture2D<float4> image, int2 p, int2 direction) {\n"
"    int reach = min(int(ceil(3.0 * sigma)), 512);\n"
"    int2 first = int2(touched.xy), extent = int2(touched.zw);\n"
"    float2 sum = 0.0;\n"
"    float total = 0.0;\n"
"    [loop] for (int i = -reach; i <= reach; ++i) {\n"
"        float weight = reach ? exp(-0.5 * float(i) * float(i) / (sigma * sigma)) : 1.0;\n"
"        int2 q = (p - first + direction * i) % (2 * extent);\n"
"        q += (q < 0) * 2 * extent;\n"
"        q = min(q, 2 * extent - 1 - q);\n"
"        sum += weight * image.Load(int3(first + q, 0)).rg;\n"
"        total += weight;\n"
"    }\n"
"    return sum / total;\n"
"}\n"
"float4 soften(float4 at : SV_Position) : SV_Target {\n"
"    return float4(spread(picture, int2(at.xy), int2(1, 0)), 0.0, 1.0);\n"
"}\n"
"float inside(float2 at) {\n"
"    float2 edge = abs(at - box.xy - 0.5 * box.zw) - (0.5 * box.zw - corner);\n"
"    return saturate(0.5 - (length(max(edge, 0.0)) + min(max(edge.x, edge.y), 0.0) - corner));\n"
"}\n"
"float4 panel(float4 at : SV_Position) : SV_Target {\n"
"    float2 here = picture.Load(int3(int2(at.xy), 0)).rg;\n"
"    float2 soft = spread(softened, int2(at.xy), int2(0, 1));\n"
/* CSS saturates around the luma of BT.709: only the chroma moves. */
"    if (chroma) soft = saturate(128.0 / 255.0 + (soft - 128.0 / 255.0) * saturation);\n"
/* A chroma sample is as much inside as its four luma positions. */
"    float2 p = 2.0 * at.xy;\n"
"    float part = chroma ? 0.25 * (inside(p + float2(-0.5, -0.5)) + inside(p + float2(0.5, -0.5))\n"
"        + inside(p + float2(-0.5, 0.5)) + inside(p + float2(0.5, 0.5))) : inside(at.xy);\n"
"    float2 value = lerp(here, soft, part * opacity);\n"
"    return covered(uint2(at.xy), uint2(saturate(value) * 255.0 + 0.5));\n"
"}\n";

typedef struct {
    UINT size[2], from[2], fit[4], full, chroma, cover, unused, touched[4];
    FLOAT box[4], corner, sigma, saturation, opacity;
} L2D3D11Constants;
_Static_assert(sizeof(L2D3D11Constants) == 96, "whole registers of the shader's buffer");
typedef struct { ID3D11Texture2D *texture; ID3D11ShaderResourceView *read; ID3D11RenderTargetView *draw; } L2D3D11Image;
enum { L2_D3D11_COMPOSE, L2_D3D11_SOFTEN, L2_D3D11_PANEL, L2_D3D11_SHADERS };
typedef struct {
    ID3D11Device *device;
    ID3D11DeviceContext *context;
    void (*lock)(void *); void (*unlock)(void *); void *lock_ctx;
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel[L2_D3D11_SHADERS];
    ID3D11RasterizerState *raster;
    ID3D11Buffer *constants;
    ID3D11Query *done;
    /* The overlay: Y and alpha, then U, V, unused, alpha at half size. */
    L2D3D11Image overlay[2];
    uint8_t *rows; /* one overlay rectangle in the layout of its texture */
    /* Only for backdrop filters: both planes before the overlay, and the
     * panels softened in one direction. */
    L2D3D11Image plain[2], softened;
    /* The copy of the decoded picture, as large as the decoder's texture. */
    ID3D11Texture2D *source;
    ID3D11ShaderResourceView *source_view[2];
    UINT source_width, source_height;
} L2D3D11;

static void l2_d3d11_no_lock(void *opaque) { (void)opaque; }
static int l2_d3d11_error(HRESULT hr) { return hr == E_OUTOFMEMORY ? AVERROR(ENOMEM) : AVERROR_EXTERNAL; }
static int l2_d3d11_lost(const L2D3D11 *d) { return FAILED(ID3D11Device_GetDeviceRemovedReason(d->device)); }
#define L2_D3D11_DROP(type, object) do { if (object) { type##_Release(object); (object) = NULL; } } while (0)

static void l2_d3d11_drop(L2D3D11Image *image) {
    L2_D3D11_DROP(ID3D11RenderTargetView, image->draw);
    L2_D3D11_DROP(ID3D11ShaderResourceView, image->read);
    L2_D3D11_DROP(ID3D11Texture2D, image->texture);
}
static void l2_d3d11_drop_source(L2D3D11 *d) {
    for (int n = 0; n < 2; ++n) L2_D3D11_DROP(ID3D11ShaderResourceView, d->source_view[n]);
    L2_D3D11_DROP(ID3D11Texture2D, d->source);
}
static void l2_d3d11_release(L2Gpu *gpu) {
    L2D3D11 *d = gpu->state;
    if (!d) return;
    /* The runtime keeps what submitted work still uses. */
    l2_d3d11_drop_source(d);
    for (int n = 0; n < 2; ++n) { l2_d3d11_drop(&d->overlay[n]); l2_d3d11_drop(&d->plain[n]); }
    l2_d3d11_drop(&d->softened);
    L2_D3D11_DROP(ID3D11Query, d->done);
    L2_D3D11_DROP(ID3D11Buffer, d->constants);
    L2_D3D11_DROP(ID3D11RasterizerState, d->raster);
    for (int n = 0; n < L2_D3D11_SHADERS; ++n) L2_D3D11_DROP(ID3D11PixelShader, d->pixel[n]);
    L2_D3D11_DROP(ID3D11VertexShader, d->vertex);
    av_free(d->rows); av_free(d);
    gpu->state = NULL;
}

static HRESULT l2_d3d11_texture(L2D3D11 *d, UINT width, UINT height, DXGI_FORMAT format, UINT bind, ID3D11Texture2D **texture) {
    const D3D11_TEXTURE2D_DESC desc = {
        .Width = width, .Height = height, .MipLevels = 1, .ArraySize = 1, .Format = format,
        .SampleDesc = {.Count = 1}, .Usage = D3D11_USAGE_DEFAULT, .BindFlags = bind,
    };
    return ID3D11Device_CreateTexture2D(d->device, &desc, NULL, texture);
}
static HRESULT l2_d3d11_readable(L2D3D11 *d, ID3D11Texture2D *texture, DXGI_FORMAT format, ID3D11ShaderResourceView **view) {
    D3D11_SHADER_RESOURCE_VIEW_DESC desc = {.Format = format, .ViewDimension = D3D11_SRV_DIMENSION_TEXTURE2D};
    desc.Texture2D.MipLevels = 1;
    return ID3D11Device_CreateShaderResourceView(d->device, (ID3D11Resource *)texture, &desc, view);
}
static HRESULT l2_d3d11_drawable(L2D3D11 *d, ID3D11Texture2D *texture, DXGI_FORMAT format, ID3D11RenderTargetView **view) {
    const D3D11_RENDER_TARGET_VIEW_DESC desc = {.Format = format, .ViewDimension = D3D11_RTV_DIMENSION_TEXTURE2D};
    return ID3D11Device_CreateRenderTargetView(d->device, (ID3D11Resource *)texture, &desc, view);
}
static HRESULT l2_d3d11_image(L2D3D11 *d, UINT width, UINT height, DXGI_FORMAT format, int drawn, L2D3D11Image *image) {
    HRESULT hr = l2_d3d11_texture(d, width, height, format, D3D11_BIND_SHADER_RESOURCE | (drawn ? D3D11_BIND_RENDER_TARGET : 0), &image->texture);
    if (SUCCEEDED(hr)) hr = l2_d3d11_readable(d, image->texture, format, &image->read);
    if (SUCCEEDED(hr) && drawn) hr = l2_d3d11_drawable(d, image->texture, format, &image->draw);
    return hr;
}
/* The planes of one NV12 texture, as the shaders read or draw them. */
static const DXGI_FORMAT l2_d3d11_planes[2] = {DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM};
/* What a driver reports about NV12 does not say which views it accepts. */
static int l2_d3d11_handles_nv12(L2D3D11 *d) {
    ID3D11Texture2D *texture = NULL;
    HRESULT hr = l2_d3d11_texture(d, 64, 64, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET, &texture);
    for (int n = 0; n < 2 && SUCCEEDED(hr); ++n) {
        ID3D11ShaderResourceView *read = NULL;
        ID3D11RenderTargetView *draw = NULL;
        hr = l2_d3d11_readable(d, texture, l2_d3d11_planes[n], &read);
        if (SUCCEEDED(hr)) hr = l2_d3d11_drawable(d, texture, l2_d3d11_planes[n], &draw);
        L2_D3D11_DROP(ID3D11ShaderResourceView, read);
        L2_D3D11_DROP(ID3D11RenderTargetView, draw);
    }
    L2_D3D11_DROP(ID3D11Texture2D, texture);
    return SUCCEEDED(hr);
}

/* Compiled when a device opens: neither a compiler nor bytecode ships. */
static ID3DBlob *l2_d3d11_compile(pD3DCompile compile, const char *entry, const char *target) {
    ID3DBlob *code = NULL, *messages = NULL;
    const HRESULT hr = compile(l2_d3d11_shader, sizeof(l2_d3d11_shader) - 1, "composite_d3d11", NULL, NULL, entry, target,
                               D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &code, &messages);
    if (messages) {
        av_log(NULL, FAILED(hr) ? AV_LOG_ERROR : AV_LOG_VERBOSE, "%s: %.*s\n", entry,
               (int)ID3D10Blob_GetBufferSize(messages), (const char *)ID3D10Blob_GetBufferPointer(messages));
        ID3D10Blob_Release(messages);
    }
    return FAILED(hr) ? NULL : code;
}
static HRESULT l2_d3d11_shaders(L2D3D11 *d) {
    static const char *const entries[L2_D3D11_SHADERS] = {"compose", "soften", "panel"};
    HMODULE library = LoadLibraryExW(L"d3dcompiler_47.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!library) return HRESULT_FROM_WIN32(GetLastError());
    pD3DCompile compile = (pD3DCompile)(void *)GetProcAddress(library, "D3DCompile");
    HRESULT hr = compile ? S_OK : E_FAIL;
    for (int n = -1; n < L2_D3D11_SHADERS && SUCCEEDED(hr); ++n) {
        ID3DBlob *code = l2_d3d11_compile(compile, n < 0 ? "whole" : entries[n], n < 0 ? "vs_4_0" : "ps_4_0");
        if (!code) { hr = E_FAIL; break; }
        const void *bytes = ID3D10Blob_GetBufferPointer(code);
        const SIZE_T size = ID3D10Blob_GetBufferSize(code);
        hr = n < 0 ? ID3D11Device_CreateVertexShader(d->device, bytes, size, NULL, &d->vertex)
                   : ID3D11Device_CreatePixelShader(d->device, bytes, size, NULL, &d->pixel[n]);
        ID3D10Blob_Release(code);
    }
    FreeLibrary(library);
    return hr;
}

/* Copies the changed rectangles into both overlay textures. */
static int l2_d3d11_upload(L2Gpu *gpu, const BmRect *changed, uint32_t count) {
    L2D3D11 *d = gpu->state;
    const size_t width = (size_t)gpu->width, half = width / 2;
    d->lock(d->lock_ctx);
    for (uint32_t n = 0; n < count; ++n) {
        const BmRect *r = &changed[n];
        uint8_t *to = d->rows;
        for (uint32_t j = r->y; j < r->y + r->height; ++j) for (uint32_t i = r->x; i < r->x + r->width; ++i) {
            *to++ = gpu->y[j * width + i]; *to++ = gpu->a[j * width + i];
        }
        const D3D11_BOX box = {r->x, r->y, 0, r->x + r->width, r->y + r->height, 1};
        ID3D11DeviceContext_UpdateSubresource(d->context, (ID3D11Resource *)d->overlay[0].texture, 0, &box, d->rows, r->width * 2, 0);
        to = d->rows;
        for (uint32_t j = r->y / 2; j < (r->y + r->height) / 2; ++j) for (uint32_t i = r->x / 2; i < (r->x + r->width) / 2; ++i) {
            *to++ = gpu->u[j * half + i]; *to++ = gpu->v[j * half + i]; *to++ = 0; *to++ = gpu->ac[j * half + i];
        }
        const D3D11_BOX chroma = {r->x / 2, r->y / 2, 0, (r->x + r->width) / 2, (r->y + r->height) / 2, 1};
        ID3D11DeviceContext_UpdateSubresource(d->context, (ID3D11Resource *)d->overlay[1].texture, 0, &chroma, d->rows, r->width * 2, 0);
    }
    d->unlock(d->lock_ctx);
    return l2_d3d11_lost(d) ? AVERROR_EXTERNAL : 0;
}

static HRESULT l2_d3d11_source(L2D3D11 *d, UINT width, UINT height) {
    if (d->source && width == d->source_width && height == d->source_height) return S_OK;
    l2_d3d11_drop_source(d);
    HRESULT hr = l2_d3d11_texture(d, width, height, DXGI_FORMAT_NV12, D3D11_BIND_SHADER_RESOURCE, &d->source);
    for (int n = 0; n < 2 && SUCCEEDED(hr); ++n) hr = l2_d3d11_readable(d, d->source, l2_d3d11_planes[n], &d->source_view[n]);
    if (FAILED(hr)) l2_d3d11_drop_source(d);
    d->source_width = width; d->source_height = height;
    return hr;
}
/* What backdrop filters need, once the first one appears. */
static HRESULT l2_d3d11_filters(L2Gpu *gpu) {
    L2D3D11 *d = gpu->state;
    HRESULT hr = S_OK;
    for (UINT n = 0; n < 2 && SUCCEEDED(hr); ++n)
        if (!d->plain[n].draw) hr = l2_d3d11_image(d, (UINT)gpu->width >> n, (UINT)gpu->height >> n, l2_d3d11_planes[n], 1, &d->plain[n]);
    if (SUCCEEDED(hr) && !d->softened.draw) hr = l2_d3d11_image(d, (UINT)gpu->width, (UINT)gpu->height, DXGI_FORMAT_R16G16_UNORM, 1, &d->softened);
    return hr;
}
static void l2_d3d11_draw(L2D3D11 *d, int shader, ID3D11RenderTargetView *to, ID3D11ShaderResourceView *picture, ID3D11ShaderResourceView *overlay,
                          ID3D11ShaderResourceView *softened, const L2D3D11Constants *constants, const UINT area[4]) {
    ID3D11DeviceContext *c = d->context;
    ID3D11ShaderResourceView *none[3] = {NULL, NULL, NULL}, *views[3] = {picture, overlay, softened};
    const D3D11_VIEWPORT viewport = {(FLOAT)area[0], (FLOAT)area[1], (FLOAT)area[2], (FLOAT)area[3], 0, 1};
    ID3D11DeviceContext_UpdateSubresource(c, (ID3D11Resource *)d->constants, 0, NULL, constants, 0, 0);
    ID3D11DeviceContext_PSSetShader(c, d->pixel[shader], NULL, 0);
    ID3D11DeviceContext_PSSetShaderResources(c, 0, 3, none); /* what was read may be drawn now */
    ID3D11DeviceContext_OMSetRenderTargets(c, 1, &to, NULL);
    ID3D11DeviceContext_PSSetShaderResources(c, 0, 3, views);
    ID3D11DeviceContext_RSSetViewports(c, 1, &viewport);
    ID3D11DeviceContext_Draw(c, 3, 0);
}
/* One plane of the output; `n` is 1 for chroma. */
static void l2_d3d11_plane(L2Gpu *gpu, const L2GpuPicture *picture, UINT n, ID3D11RenderTargetView *target) {
    L2D3D11 *d = gpu->state;
    const BmRect *seen = &picture->info->visible, *fit = &picture->fit;
    const UINT all[4] = {0, 0, (UINT)gpu->width >> n, (UINT)gpu->height >> n}, covered = picture->overlays > 0;
    L2D3D11Constants k = {
        .size = {(seen->width + n) >> n, (seen->height + n) >> n}, .from = {seen->x >> n, seen->y >> n},
        .fit = {fit->x >> n, fit->y >> n, fit->width >> n, fit->height >> n},
        .full = picture->info->range == BM_RANGE_FULL, .chroma = n, .cover = covered && !picture->panels,
    };
    ID3D11ShaderResourceView *overlay = d->overlay[n].read;
    l2_d3d11_draw(d, L2_D3D11_COMPOSE, picture->panels ? d->plain[n].draw : target, d->source_view[n], overlay, NULL, &k, all);
    if (!picture->panels) return;
    /* The same picture again, now below the overlay, and the panels over it. */
    k = (L2D3D11Constants){.size = {all[2], all[3]}, .fit = {0, 0, all[2], all[3]}, .chroma = n, .cover = covered};
    l2_d3d11_draw(d, L2_D3D11_COMPOSE, target, d->plain[n].read, overlay, NULL, &k, all);
    for (uint32_t i = 0; i < picture->panels; ++i) {
        const BmPanel *p = &picture->panel[i];
        for (int axis = 0; axis < 2; ++axis) {
            /* Pixels the box reaches into by more than the rounding of its edges. */
            const int start = (int)(axis ? p->area.y : p->area.x), end = start + (int)(axis ? p->area.height : p->area.width);
            const UINT first = (UINT)av_clip((int)floor(p->box[axis] + 1. / 256), start, end - 1);
            const UINT past = (UINT)av_clip((int)ceil((double)p->box[axis] + p->box[axis + 2] - 1. / 256), (int)first + 1, end);
            k.touched[axis] = first >> n; k.touched[axis + 2] = ((past + n) >> n) - (first >> n);
        }
        memcpy(k.box, p->box, sizeof(k.box));
        k.corner = p->corner; k.sigma = n ? p->sigma / 2 : p->sigma; k.saturation = p->saturation; k.opacity = p->opacity;
        l2_d3d11_draw(d, L2_D3D11_SOFTEN, d->softened.draw, d->plain[n].read, NULL, NULL, &k, k.touched);
        l2_d3d11_draw(d, L2_D3D11_PANEL, target, d->plain[n].read, overlay, d->softened.read, &k, k.touched);
    }
}
static int l2_d3d11_compose(L2Gpu *gpu, const L2GpuPicture *picture, AVFrame *out) {
    L2D3D11 *d = gpu->state;
    ID3D11Texture2D *decoded = (ID3D11Texture2D *)picture->source->data[0], *target = (ID3D11Texture2D *)out->data[0];
    const UINT slice = (UINT)(intptr_t)picture->source->data[1];
    D3D11_TEXTURE2D_DESC desc;
    ID3D11Texture2D_GetDesc(decoded, &desc);
    if (desc.Format != DXGI_FORMAT_NV12) return AVERROR_DECODER_NOT_FOUND;
    ID3D11RenderTargetView *planes[2] = {NULL, NULL};
    HRESULT hr = l2_d3d11_source(d, desc.Width, desc.Height);
    if (SUCCEEDED(hr) && picture->panels) hr = l2_d3d11_filters(gpu);
    for (int n = 0; n < 2 && SUCCEEDED(hr); ++n) hr = l2_d3d11_drawable(d, target, l2_d3d11_planes[n], &planes[n]);
    if (SUCCEEDED(hr)) {
        ID3D11DeviceContext *c = d->context;
        d->lock(d->lock_ctx);
        ID3D11DeviceContext_CopySubresourceRegion(c, (ID3D11Resource *)d->source, 0, 0, 0, 0, (ID3D11Resource *)decoded, slice * desc.MipLevels, NULL);
        ++gpu->copied.count; gpu->copied.bytes += (uint64_t)desc.Width * desc.Height * 3 / 2;
        ID3D11DeviceContext_IASetInputLayout(c, NULL);
        ID3D11DeviceContext_IASetPrimitiveTopology(c, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D11DeviceContext_VSSetShader(c, d->vertex, NULL, 0);
        ID3D11DeviceContext_PSSetConstantBuffers(c, 0, 1, &d->constants);
        ID3D11DeviceContext_RSSetState(c, d->raster);
        ID3D11DeviceContext_OMSetBlendState(c, NULL, NULL, 0xffffffff);
        ID3D11DeviceContext_OMSetDepthStencilState(c, NULL, 0);
        for (UINT n = 0; n < 2; ++n) l2_d3d11_plane(gpu, picture, n, planes[n]);
        /* The encoder reads the target next, and the copy is written again. */
        ID3D11ShaderResourceView *none[3] = {NULL, NULL, NULL};
        ID3D11DeviceContext_OMSetRenderTargets(c, 0, NULL, NULL);
        ID3D11DeviceContext_PSSetShaderResources(c, 0, 3, none);
        ID3D11DeviceContext_End(c, (ID3D11Asynchronous *)d->done);
        ID3D11DeviceContext_Flush(c);
        d->unlock(d->lock_ctx);
    }
    for (int n = 0; n < 2; ++n) L2_D3D11_DROP(ID3D11RenderTargetView, planes[n]);
    if (FAILED(hr)) return l2_d3d11_error(hr);
    return l2_d3d11_lost(d) ? AVERROR_EXTERNAL : 0;
}
static int l2_d3d11_finish(L2Gpu *gpu, AVFrame *out) {
    L2D3D11 *d = gpu->state;
    const int64_t since = av_gettime_relative();
    (void)out;
    for (;;) {
        BOOL done = FALSE;
        d->lock(d->lock_ctx);
        const HRESULT hr = ID3D11DeviceContext_GetData(d->context, (ID3D11Asynchronous *)d->done, &done, sizeof(done), D3D11_ASYNC_GETDATA_DONOTFLUSH);
        d->unlock(d->lock_ctx);
        if (hr == S_OK && done) return l2_d3d11_lost(d) ? AVERROR_EXTERNAL : 0;
        if (gpu->cancelled(gpu->opaque)) return AVERROR_EXIT;
        if (FAILED(hr) || l2_d3d11_lost(d)) return l2_d3d11_error(hr);
        const int64_t waited = av_gettime_relative() - since;
        if (waited > gpu->timeout_us) return AVERROR(ETIMEDOUT);
        /* A picture normally takes a millisecond or two. Sleeping may take a
         * whole timer tick, up to half a picture. */
        if (waited < 3000) SwitchToThread(); else Sleep(1);
    }
}

/* Everything but libavutil's own contexts, for any device: tests attach a
 * software adapter, which has no video interfaces. */
static int l2_d3d11_attach(L2Gpu *gpu, ID3D11Device *device, ID3D11DeviceContext *context,
                           void (*lock)(void *), void (*unlock)(void *), void *lock_ctx) {
    L2D3D11 *d = av_mallocz(sizeof(*d));
    if (!d) return AVERROR(ENOMEM);
    gpu->state = d;
    d->device = device; d->context = context;
    d->lock = lock ? lock : l2_d3d11_no_lock; d->unlock = unlock ? unlock : l2_d3d11_no_lock; d->lock_ctx = lock_ctx;
    d->rows = av_malloc((size_t)gpu->width * gpu->height * 2);
    int ret = d->rows ? 0 : AVERROR(ENOMEM);
    if (!ret && !l2_d3d11_handles_nv12(d)) { gpu->lacks = BM_L2_LACKS_FORMAT; ret = AVERROR(ENOSYS); }
    if (!ret && (ID3D11Device_GetFeatureLevel(device) < D3D_FEATURE_LEVEL_10_0 || FAILED(l2_d3d11_shaders(d)))) {
        gpu->lacks = BM_L2_LACKS_SHADERS; ret = AVERROR(ENOSYS);
    }
    if (ret) { l2_d3d11_release(gpu); return ret; }
    const D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_NONE, .DepthClipEnable = TRUE};
    const D3D11_BUFFER_DESC constants = {.ByteWidth = sizeof(L2D3D11Constants), .Usage = D3D11_USAGE_DEFAULT, .BindFlags = D3D11_BIND_CONSTANT_BUFFER};
    const D3D11_QUERY_DESC query = {.Query = D3D11_QUERY_EVENT};
    HRESULT hr = ID3D11Device_CreateRasterizerState(device, &raster, &d->raster);
    if (SUCCEEDED(hr)) hr = ID3D11Device_CreateBuffer(device, &constants, NULL, &d->constants);
    if (SUCCEEDED(hr)) hr = ID3D11Device_CreateQuery(device, &query, &d->done);
    for (UINT n = 0; n < 2 && SUCCEEDED(hr); ++n)
        hr = l2_d3d11_image(d, (UINT)gpu->width >> n, (UINT)gpu->height >> n, n ? DXGI_FORMAT_R8G8B8A8_UNORM : DXGI_FORMAT_R8G8_UNORM, 0, &d->overlay[n]);
    if (FAILED(hr)) { l2_d3d11_release(gpu); return l2_d3d11_error(hr); }
    gpu->format = AV_PIX_FMT_D3D11; gpu->storage = BM_FRAME_D3D11_TEXTURE; gpu->api = BM_L2_GPU_D3D11;
    gpu->upload = l2_d3d11_upload; gpu->compose = l2_d3d11_compose; gpu->finish = l2_d3d11_finish; gpu->release = l2_d3d11_release;
    return 0;
}
/* Microsoft's software adapter is also listed without its DXGI flag. */
static int l2_d3d11_identify(IDXGIAdapter *adapter, uint32_t ids[2]) {
    static const GUID adapter1 = {0x29038f61, 0x3839, 0x4626, {0x91, 0xfd, 0x08, 0x68, 0x79, 0x01, 0x1a, 0x05}};
    IDXGIAdapter1 *described = NULL;
    DXGI_ADAPTER_DESC1 desc = {0};
    if (FAILED(IDXGIAdapter_QueryInterface(adapter, &adapter1, (void **)&described))) return 0;
    const HRESULT hr = IDXGIAdapter1_GetDesc1(described, &desc);
    IDXGIAdapter1_Release(described);
    ids[0] = desc.VendorId; ids[1] = desc.DeviceId;
    return SUCCEEDED(hr) && !(desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) && !(desc.VendorId == 0x1414 && desc.DeviceId == 0x8c);
}
/* The index of the first or second hardware adapter, or -1. Counts as
 * libavutil does, which takes the index as a string. */
static int l2_d3d11_choose(L2Gpu *gpu) {
    static const GUID factory1 = {0x770aae78, 0xf26f, 0x4dba, {0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87}};
    typedef HRESULT (WINAPI *Create)(REFIID, void **);
    HMODULE library = LoadLibraryExW(L"dxgi.dll", NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
    const Create create = library ? (Create)(void *)GetProcAddress(library, "CreateDXGIFactory1") : NULL;
    IDXGIFactory1 *factory = NULL;
    IDXGIAdapter *adapter = NULL;
    int chosen = -1;
    gpu->lacks = BM_L2_LACKS_DEVICE;
    if (!create || FAILED(create(&factory1, (void **)&factory))) factory = NULL;
    for (UINT n = 0; factory && gpu->adapters < 2 && IDXGIFactory1_EnumAdapters(factory, n, &adapter) == S_OK; ++n) {
        uint32_t ids[2] = {0};
        const int hardware = l2_d3d11_identify(adapter, ids);
        IDXGIAdapter_Release(adapter);
        if (!hardware) {
            if (gpu->adapters) continue;
            gpu->lacks = BM_L2_LACKS_HARDWARE; gpu->vendor = ids[0]; gpu->adapter = ids[1];
        } else if (gpu->adapters++ == gpu->second) { chosen = (int)n; gpu->vendor = ids[0]; gpu->adapter = ids[1]; }
    }
    L2_D3D11_DROP(IDXGIFactory1, factory);
    if (library) FreeLibrary(library);
    return chosen;
}

static AVBufferRef *l2_d3d11_pool(L2Gpu *gpu, int width, int height, UINT bind) {
    AVBufferRef *ref = av_hwframe_ctx_alloc(gpu->device);
    if (!ref) return NULL;
    AVHWFramesContext *pool = (AVHWFramesContext *)ref->data;
    pool->format = AV_PIX_FMT_D3D11; pool->sw_format = AV_PIX_FMT_NV12;
    pool->width = FFALIGN(width, 2); pool->height = FFALIGN(height, 2);
    /* One texture each: a render target need not be an array slice. */
    ((AVD3D11VAFramesContext *)pool->hwctx)->BindFlags = bind;
    if (av_hwframe_ctx_init(ref) < 0) av_buffer_unref(&ref);
    return ref;
}
static AVBufferRef *l2_d3d11_inputs(L2Gpu *gpu, int width, int height) {
    /* Only copied from, but a texture has to be bound to something. */
    return l2_d3d11_pool(gpu, width, height, D3D11_BIND_SHADER_RESOURCE);
}
static int l2_d3d11_open(L2Gpu *gpu) {
    char index[12];
    const int chosen = l2_d3d11_choose(gpu);
    if (chosen < 0) return AVERROR(ENOSYS);
    snprintf(index, sizeof(index), "%d", chosen);
    /* Creates the device with video support, at the best feature level up to
     * 11.0, and locks it for several threads. */
    gpu->lacks = BM_L2_LACKS_DEVICE;
    int ret = av_hwdevice_ctx_create(&gpu->device, AV_HWDEVICE_TYPE_D3D11VA, index, NULL, 0);
    if (ret < 0) return AVERROR(ENOSYS);
    const AVD3D11VADeviceContext *hw = ((AVHWDeviceContext *)gpu->device->data)->hwctx;
    gpu->lacks = 0;
    ret = l2_d3d11_attach(gpu, hw->device, hw->device_context, hw->lock, hw->unlock, hw->lock_ctx);
    if (ret >= 0) {
        gpu->inputs = l2_d3d11_inputs;
        gpu->outputs = l2_d3d11_pool(gpu, gpu->width, gpu->height, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE);
        if (gpu->outputs) return 0;
        ret = AVERROR(ENOMEM);
        l2_d3d11_release(gpu);
    }
    av_buffer_unref(&gpu->device);
    return ret;
}
