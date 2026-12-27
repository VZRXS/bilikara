// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

// Windows native local playback candidate. All business admission, timeline,
// DSP, command fencing and EOS stay in the shared Rust worker. This file owns
// only the Win32 stage, Media Foundation reader and WASAPI render client.
#define NOMINMAX
#define WIN32_LEAN_AND_MEAN
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0A00
#endif
#include <windows.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mmdeviceapi.h>
#include <audioclient.h>
#include <audiopolicy.h>
#include <commctrl.h>
#include <d3d11.h>
#include <dcomp.h>
#include <dwmapi.h>
#include <mmreg.h>
#include <propvarutil.h>
#include <wrl/client.h>
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <memory>
#include <mutex>
#include <new>
#include <optional>
#include <vector>

using Microsoft::WRL::ComPtr;
namespace {
// Shared-mode engine converts our fixed libav PCM format to the endpoint mix format.
constexpr DWORD auto_convert_pcm = 0x80000000u, default_src_quality = 0x08000000u;
constexpr int64_t rate = 48000;
// About 250 ms of PCM ahead of the device, so a slow decode or command on the
// shared worker cannot starve the endpoint.
constexpr UINT32 chunk = 1024, queue_frames = 12 * chunk;
constexpr REFERENCE_TIME endpoint_buffer = 3000000; // 300 ms in 100 ns units
constexpr int64_t max_duration = 21600 * rate;
constexpr UINT refresh_message = WM_APP + 0x371;
constexpr wchar_t stage_class[] = L"BilikaraNativeVideoStageV1";
constexpr wchar_t surface_class[] = L"BilikaraNativeVideoSurfaceV1";

using WrapStream = HRESULT (WINAPI *)(IStream *, IMFByteStream **);

WrapStream wrap_stream() {
    static const WrapStream wrap = [] {
        const auto library = LoadLibraryExW(L"mfplat.dll", nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32);
        FARPROC symbol = library ? GetProcAddress(library, "MFCreateMFByteStreamOnStream") : nullptr;
        WrapStream function = nullptr;
        static_assert(sizeof(function) == sizeof(symbol));
        std::memcpy(&function, &symbol, sizeof(function));
        return function;
    }();
    return wrap;
}

bool media_runtime() {
    // Keep the system libraries loaded before any delay-import call. Windows N
    // without its Media Feature Pack must remain on Legacy, not fail at launch.
    static const bool available = [] {
        const wchar_t *names[] = {L"mfplat.dll", L"mfreadwrite.dll", L"mf.dll"};
        for (const auto name : names)
            if (!LoadLibraryExW(name, nullptr, LOAD_LIBRARY_SEARCH_SYSTEM32)) return false;
        return wrap_stream() != nullptr;
    }();
    return available;
}
// The decoded sample is copied and released at once: holding Media
// Foundation output samples across threads could starve a pooled allocator.
struct Frame {
    UINT32 width = 0, height = 0;
    double pixel_aspect = 1; // width of one pixel in heights of one
    std::vector<uint8_t> bgra;
};
// Render in a separate borderless surface window kept directly beneath the
// main window, so the frame shows through the page's transparent stage hole
// while every DOM overlay stays above it. A visual bound to the Wry container
// itself is clipped by its WebView2 child window (DirectComposition clipping
// rules), so it can never show there. Input and focus stay with the main
// window, which covers the surface completely.
struct Composition {
    ComPtr<ID3D11Device> gpu;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<IDCompositionDevice> device;
    ComPtr<IDCompositionTarget> target;
    ComPtr<IDCompositionVisual> root, picture, background;
    ComPtr<IDCompositionSurface> surface;
    UINT width = 0, height = 0;
    double pixel_aspect = 1;
    bool attached = false;

    bool write(IDCompositionSurface *dest, UINT w, UINT h, const void *pixels) {
        ComPtr<IDXGISurface> draw;
        POINT offset{};
        if (FAILED(dest->BeginDraw(nullptr, IID_PPV_ARGS(&draw), &offset))) return false;
        ComPtr<ID3D11Texture2D> texture;
        bool ok = SUCCEEDED(draw.As(&texture)) && offset.x >= 0 && offset.y >= 0;
        if (ok) {
            const auto x = UINT(offset.x), y = UINT(offset.y);
            D3D11_TEXTURE2D_DESC desc{};
            texture->GetDesc(&desc);
            ok = x + w <= desc.Width && y + h <= desc.Height;
            if (ok) {
                const D3D11_BOX box{x, y, 0, x+w, y+h, 1};
                context->UpdateSubresource(texture.Get(), 0, &box, pixels, w*4, 0);
                ok = SUCCEEDED(gpu->GetDeviceRemovedReason());
            }
        }
        texture.Reset();
        draw.Reset();
        return SUCCEEDED(dest->EndDraw()) && ok;
    }
    bool open(HWND parent) {
        constexpr auto flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;
        if (FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_HARDWARE, nullptr, flags,
                  nullptr, 0, D3D11_SDK_VERSION, &gpu, nullptr, &context))
            && FAILED(D3D11CreateDevice(nullptr, D3D_DRIVER_TYPE_WARP, nullptr, flags,
                  nullptr, 0, D3D11_SDK_VERSION, &gpu, nullptr, &context))) return false;
        ComPtr<IDXGIDevice> dxgi;
        ComPtr<IDCompositionSurface> black;
        const uint32_t opaque_black = 0xff000000u;
        return SUCCEEDED(gpu.As(&dxgi))
            && SUCCEEDED(DCompositionCreateDevice(dxgi.Get(), IID_PPV_ARGS(&device)))
            && SUCCEEDED(device->CreateTargetForHwnd(parent, TRUE, &target))
            && SUCCEEDED(device->CreateVisual(&root))
            && SUCCEEDED(device->CreateVisual(&background))
            && SUCCEEDED(device->CreateVisual(&picture))
            && SUCCEEDED(device->CreateSurface(1, 1, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_IGNORE, &black))
            && write(black.Get(), 1, 1, &opaque_black)
            && SUCCEEDED(background->SetContent(black.Get()))
            && SUCCEEDED(picture->SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR))
            && SUCCEEDED(root->AddVisual(background.Get(), FALSE, nullptr))
            && SUCCEEDED(root->AddVisual(picture.Get(), TRUE, background.Get()));
    }
    bool hide(bool discard) {
        const bool removed_surface = discard && surface;
        if (removed_surface && !clear()) return false;
        if (!attached) return !removed_surface || SUCCEEDED(device->Commit());
        attached = false;
        return SUCCEEDED(target->SetRoot(nullptr)) && SUCCEEDED(device->Commit());
    }
    bool clear() {
        if (!surface) return true;
        if (FAILED(picture->SetContent(nullptr))) return false;
        surface.Reset();
        width = height = 0;
        return true;
    }
    bool upload(const Frame &frame) {
        pixel_aspect = frame.pixel_aspect;
        if (!surface || width != frame.width || height != frame.height) {
            width = frame.width;
            height = frame.height;
            if (FAILED(device->CreateSurface(width, height, DXGI_FORMAT_B8G8R8A8_UNORM,
                       DXGI_ALPHA_MODE_IGNORE, surface.ReleaseAndGetAddressOf()))
                || FAILED(picture->SetContent(surface.Get()))) return false;
        }
        return write(surface.Get(), width, height, frame.bgra.data());
    }
    bool show(const RECT &rect) {
        if (!attached) {
            if (FAILED(target->SetRoot(root.Get()))) return false;
            attached = true;
        }
        // The surface window itself is placed at the stage rectangle.
        const float w = float(rect.right - rect.left), h = float(rect.bottom - rect.top);
        D2D_MATRIX_3X2_F transform{};
        transform._11 = w;
        transform._22 = h;
        if (FAILED(background->SetTransform(transform))) return false;
        if (surface) {
            const float wide = float(width * pixel_aspect), scale = std::min(w / wide, h / height);
            // DirectComposition applies visual offsets before its transform.
            // Keep the centering translation in output pixels in the matrix.
            transform._11 = float(scale * pixel_aspect);
            transform._22 = scale;
            transform._31 = (w-wide*scale)/2;
            transform._32 = (h-height*scale)/2;
            if (FAILED(picture->SetTransform(transform))) return false;
        }
        return SUCCEEDED(device->Commit());
    }
};

LRESULT CALLBACK surface_proc(HWND window, UINT message, WPARAM wp, LPARAM lp) {
    // Never take input or activation; the main window above owns both.
    if (message == WM_NCHITTEST) return HTTRANSPARENT;
    if (message == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    return DefWindowProcW(window, message, wp, lp);
}
LRESULT CALLBACK follow_proc(HWND, UINT, WPARAM, LPARAM, UINT_PTR, DWORD_PTR);
void CALLBACK cloak_changed(HWINEVENTHOOK, DWORD, HWND, LONG, LONG, DWORD, DWORD);
struct Stage;
// UI thread only: stages with a surface, and one hook for main-window
// cloaking (virtual desktop switches send no window-position message).
thread_local std::vector<Stage *> followed;
thread_local HWINEVENTHOOK cloak_hook = nullptr;

struct Stage {
    std::atomic<unsigned> refs{1};
    std::atomic<HWND> window{nullptr};
    HWND parent = nullptr;
    // The hidden child dispatches refreshes on the UI thread and follows its
    // parent's destruction. Frames are composed in `surface`, a borderless
    // popup kept directly beneath `root`, the main top-level window.
    HWND root = nullptr, surface = nullptr;
    bool following = false;
    RECT rect{};
    // Dual-screen: while the Audience window reports a visible stage, the
    // same surface sits beneath that window's stage instead (UI thread only).
    HWND audience = nullptr, audience_root = nullptr;
    bool audience_visible = false, audience_following = false;
    RECT audience_rect{};
    // Per-stage subclass ids: a retiring stage never removes its successor's.
    UINT_PTR follow_id(bool for_audience) const {
        return reinterpret_cast<UINT_PTR>(this) | (for_audience ? 1 : 0);
    }
    bool audience_paints() const { return audience && audience_visible && IsWindow(audience); }
    std::unique_ptr<Composition> composition;
    ULONGLONG renewed = 0;
    std::atomic<bool> visible{false}, refresh_queued{false};
    std::atomic<bool> enabled{false}, failed{false};
    std::mutex mutex;
    uint64_t generation = 0, serial = 0, committed = 0, delivered = 0;
    std::shared_ptr<const Frame> frame;
    void retain() { refs.fetch_add(1, std::memory_order_relaxed); }
    void release() { if (refs.fetch_sub(1, std::memory_order_acq_rel) == 1) delete this; }
    void refresh() {
        if (refresh_queued.exchange(true)) return;
        const auto w = window.load();
        if (!w || !PostMessageW(w, refresh_message, 0, 0)) refresh_queued.store(false);
    }
    // UI thread only. Keeps the surface exactly behind the page's stage hole
    // and directly beneath the main window, or hidden with it.
    void place() {
        if (!surface) return;
        const bool elsewhere = audience_paints();
        const HWND top = elsewhere ? audience_root : root, container = elsewhere ? audience : parent;
        const RECT &area = elsewhere ? audience_rect : rect;
        DWORD cloaked = 0;
        if (FAILED(DwmGetWindowAttribute(top, DWMWA_CLOAKED, &cloaked, sizeof cloaked))) cloaked = 0;
        // Also black without a song: the page may still leave its stage open, and
        // the desktop would show through it.
        const bool shown = (elsewhere || visible.load()) && composition && IsWindow(top)
            && IsWindowVisible(top) && !IsIconic(top) && !cloaked;
        if (!shown) {
            if (IsWindowVisible(surface)) ShowWindow(surface, SW_HIDE);
            return;
        }
        POINT origin{area.left, area.top};
        if (!ClientToScreen(container, &origin)) return;
        SetWindowPos(surface, top, origin.x, origin.y, area.right - area.left, area.bottom - area.top,
            SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_SHOWWINDOW);
    }
    // UI thread only. Follows the Audience top-level window like the main one.
    bool follow_audience(HWND next_root) {
        if (next_root == audience_root && (audience_following || !next_root)) return true;
        if (audience_following) RemoveWindowSubclass(audience_root, follow_proc, follow_id(true));
        audience_following = false;
        audience_root = next_root;
        if (!next_root) return true;
        audience_following = SetWindowSubclass(next_root, follow_proc, follow_id(true),
            reinterpret_cast<DWORD_PTR>(this));
        return audience_following;
    }
    bool open_surface() {
        if (surface) return true;
        root = GetAncestor(parent, GA_ROOT);
        if (!root) return false;
        HINSTANCE module = GetModuleHandleW(nullptr);
        WNDCLASSW wc{}; wc.lpfnWndProc = surface_proc; wc.hInstance = module; wc.lpszClassName = surface_class;
        if (!RegisterClassW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return false;
        // No owner: an owned window always stays above its owner.
        surface = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
            surface_class, L"", WS_POPUP, 0, 0, 1, 1, nullptr, nullptr, module, nullptr);
        if (!surface) return false;
        if (following) return true;
        following = SetWindowSubclass(root, follow_proc, follow_id(false), reinterpret_cast<DWORD_PTR>(this));
        if (!following) { DestroyWindow(surface); surface = nullptr; return false; }
        followed.push_back(this);
        if (!cloak_hook) cloak_hook = SetWinEventHook(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, nullptr,
            cloak_changed, GetCurrentProcessId(), GetCurrentThreadId(), WINEVENT_OUTOFCONTEXT);
        return true;
    }
    void close_surface() {
        composition.reset(); // Release D3D and DComp on their owner thread.
        if (following) RemoveWindowSubclass(root, follow_proc, follow_id(false));
        following = false;
        follow_audience(nullptr);
        audience = nullptr;
        followed.erase(std::remove(followed.begin(), followed.end(), this), followed.end());
        if (followed.empty() && cloak_hook) { UnhookWinEvent(cloak_hook); cloak_hook = nullptr; }
        if (surface) DestroyWindow(surface);
        surface = nullptr;
    }
    // The graphics device can go away during a song: a new driver, a dock, a
    // remote session. One new device takes over with the picture that was shown;
    // a second loss right after it is a failure.
    bool renew() {
        const auto now = GetTickCount64();
        if (!composition || (renewed && now - renewed < 2000)) return false;
        renewed = now;
        composition.reset();
        DestroyWindow(surface);
        surface = nullptr;
        return composite();
    }
    bool composite() {
        const bool active = enabled.load();
        const bool elsewhere = audience_paints();
        if (!(elsewhere || visible.load()) || (!active && !composition)) {
            place();
            return !composition || composition->hide(!active);
        }
        if (!composition) {
            if (!open_surface()) return false;
            auto next = std::make_unique<Composition>();
            if (!next->open(surface)) return false;
            composition = std::move(next);
        }
        // Snapshot the stage without blocking the audio/decoder worker during
        // the texture upload and compositor commit.
        std::shared_ptr<const Frame> f;
        uint64_t current, sequence;
        bool changed;
        {
            std::lock_guard<std::mutex> lock(mutex);
            f = frame; current = generation; sequence = serial;
            changed = sequence != committed;
        }
        if (f && (changed || !composition->surface) && !composition->upload(*f)) return false;
        if (!f && !composition->clear()) return false;
        place();
        if (!composition->show(elsewhere ? audience_rect : rect)) return false;
        if (f && changed) {
            std::lock_guard<std::mutex> lock(mutex);
            if (current == generation) {
                committed = sequence;
                ++delivered;
            }
        }
        return true;
    }
};

LRESULT CALLBACK stage_proc(HWND window, UINT message, WPARAM wp, LPARAM lp) {
    if (message == WM_NCCREATE) {
        auto s = static_cast<Stage *>(reinterpret_cast<CREATESTRUCTW *>(lp)->lpCreateParams);
        s->retain();
        s->window.store(window);
        SetWindowLongPtrW(window, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(s));
        return TRUE;
    }
    auto s = reinterpret_cast<Stage *>(GetWindowLongPtrW(window, GWLP_USERDATA));
    if (!s) return DefWindowProcW(window, message, wp, lp);
    switch (message) {
    case refresh_message:
        s->refresh_queued.store(false);
        try {
            if (s->composite() || s->renew()) return 0;
        } catch (...) {}
        s->close_surface();
        s->failed.store(true);
        return 0;
    case WM_CLOSE:
        DestroyWindow(window);
        return 0;
    case WM_NCDESTROY:
        s->window.store(nullptr);
        s->close_surface();
        SetWindowLongPtrW(window, GWLP_USERDATA, 0);
        s->release();
        break;
    }
    return DefWindowProcW(window, message, wp, lp);
}

// Main-window moves, resizes, activation (z-order), minimize and hide reach
// the surface synchronously on the UI thread, before the next composition.
LRESULT CALLBACK follow_proc(HWND window, UINT message, WPARAM wp, LPARAM lp, UINT_PTR id, DWORD_PTR data) {
    auto s = reinterpret_cast<Stage *>(data);
    if (message == WM_WINDOWPOSCHANGED) {
        const LRESULT result = DefSubclassProc(window, message, wp, lp);
        s->place();
        return result;
    }
    if (message == WM_NCDESTROY) {
        RemoveWindowSubclass(window, follow_proc, id);
        if (id == s->follow_id(true)) {
            // A closed Audience returns the picture to the main window; it
            // never fails the execution.
            s->audience_following = false;
            s->audience = s->audience_root = nullptr;
            s->refresh();
        } else s->following = false;
    }
    return DefSubclassProc(window, message, wp, lp);
}

void CALLBACK cloak_changed(HWINEVENTHOOK, DWORD, HWND window, LONG object, LONG, DWORD, DWORD) {
    if (object != OBJID_WINDOW) return;
    for (auto s : followed) if (s->root == window || s->audience_root == window) s->place();
}

bool present(Stage *s, uint64_t token, std::shared_ptr<const Frame> f) {
    if (!s->window.load()) return false;
    {
        std::lock_guard<std::mutex> lock(s->mutex);
        if (token != s->generation || !s->enabled.load()) return false;
        s->frame = std::move(f);
        ++s->serial;
    }
    s->refresh();
    return true;
}

// A seekable, read-only stream over a duplicated *authorized file handle*.
// No caller-controlled path, temporary file, URL, or second cache lookup.
class HandleStream final : public IStream {
    std::atomic<ULONG> refs{1};
    HANDLE file;
    std::mutex mutex;
public:
    explicit HandleStream(HANDLE value) : file(value) {}
    ~HandleStream() { close(); }
    // The decoder owner closes the authorized handle after quiescing Media
    // Foundation. A late MF reference can no longer reach the cached file, and
    // a read already in progress finishes before this returns.
    void close() {
        std::lock_guard<std::mutex> lock(mutex);
        if (file != INVALID_HANDLE_VALUE) CloseHandle(file);
        file = INVALID_HANDLE_VALUE;
    }
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID id, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (id != IID_IUnknown && id != IID_ISequentialStream && id != IID_IStream)
            return E_NOINTERFACE;
        *out = static_cast<IStream *>(this); AddRef(); return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        auto n = --refs; if (!n) delete this; return n;
    }
    HRESULT STDMETHODCALLTYPE Read(void *out, ULONG size, ULONG *read) override {
        if (read) *read = 0;
        if (!out && size) return STG_E_INVALIDPOINTER;
        if (!size) return S_OK;
        std::lock_guard<std::mutex> lock(mutex);
        if (file == INVALID_HANDLE_VALUE) return HRESULT_FROM_WIN32(ERROR_INVALID_HANDLE);
        DWORD actual = 0;
        if (!ReadFile(file, out, size, &actual, nullptr)) return HRESULT_FROM_WIN32(GetLastError());
        if (read) *read = actual;
        return actual == size ? S_OK : S_FALSE;
    }
    HRESULT STDMETHODCALLTYPE Write(const void *, ULONG, ULONG *) override { return STG_E_ACCESSDENIED; }
    HRESULT STDMETHODCALLTYPE Seek(LARGE_INTEGER move, DWORD origin, ULARGE_INTEGER *position) override {
        if (origin > STREAM_SEEK_END) return STG_E_INVALIDFUNCTION;
        std::lock_guard<std::mutex> lock(mutex);
        if (file == INVALID_HANDLE_VALUE) return HRESULT_FROM_WIN32(ERROR_INVALID_HANDLE);
        LARGE_INTEGER actual{};
        if (!SetFilePointerEx(file, move, &actual, origin)) return HRESULT_FROM_WIN32(GetLastError());
        if (position) position->QuadPart = actual.QuadPart;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE SetSize(ULARGE_INTEGER) override { return STG_E_ACCESSDENIED; }
    HRESULT STDMETHODCALLTYPE CopyTo(IStream *, ULARGE_INTEGER, ULARGE_INTEGER *, ULARGE_INTEGER *) override { return E_NOTIMPL; }
    HRESULT STDMETHODCALLTYPE Commit(DWORD) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE Revert() override { return STG_E_REVERTED; }
    HRESULT STDMETHODCALLTYPE LockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override { return STG_E_INVALIDFUNCTION; }
    HRESULT STDMETHODCALLTYPE UnlockRegion(ULARGE_INTEGER, ULARGE_INTEGER, DWORD) override { return STG_E_INVALIDFUNCTION; }
    HRESULT STDMETHODCALLTYPE Stat(STATSTG *stat, DWORD) override {
        if (!stat) return E_POINTER;
        std::memset(stat, 0, sizeof(*stat));
        std::lock_guard<std::mutex> lock(mutex);
        if (file == INVALID_HANDLE_VALUE) return HRESULT_FROM_WIN32(ERROR_INVALID_HANDLE);
        LARGE_INTEGER size{};
        if (!GetFileSizeEx(file, &size)) return HRESULT_FROM_WIN32(GetLastError());
        stat->type = STGTY_STREAM; stat->cbSize.QuadPart = size.QuadPart;
        stat->grfMode = STGM_READ;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE Clone(IStream **) override { return E_NOTIMPL; }
};

struct ComApartment {
    HRESULT hr = CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    DWORD thread = GetCurrentThreadId();
    // A sink whose close is retried may be destroyed by a later worker; only
    // the initializing thread balances its own COM initialization.
    ~ComApartment() { if (SUCCEEDED(hr) && thread == GetCurrentThreadId()) CoUninitialize(); }
};
// Media Foundation invokes this on its own threads. Keep a single outstanding
// request and return immediately from the callback. Only the media worker
// touches the source reader, presenter, audio sink and playback state.
struct VideoSample {
    HRESULT status = S_OK;
    DWORD flags = 0;
    LONGLONG pts = 0;
    ComPtr<IMFSample> sample;
};
struct ReaderCallback final : IMFSourceReaderCallback {
    std::atomic<ULONG> refs{1};
    std::mutex mutex;
    bool flushing = false, stopped = false;
    std::optional<VideoSample> result;

    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid != __uuidof(IUnknown) && iid != __uuidof(IMFSourceReaderCallback))
            return E_NOINTERFACE;
        *out = static_cast<IMFSourceReaderCallback *>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG count = --refs;
        if (!count) delete this;
        return count;
    }
    HRESULT STDMETHODCALLTYPE OnReadSample(HRESULT status, DWORD, DWORD flags,
                                            LONGLONG pts, IMFSample *sample) override {
        std::lock_guard<std::mutex> lock(mutex);
        if (!flushing && !stopped) result.emplace(VideoSample{status, flags, pts, sample});
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnFlush(DWORD) override {
        std::lock_guard<std::mutex> lock(mutex);
        flushing = false;
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnEvent(DWORD, IMFMediaEvent *) override { return S_OK; }

    void begin_flush() {
        std::optional<VideoSample> discard;
        {
            std::lock_guard<std::mutex> lock(mutex);
            flushing = true;
            discard.swap(result);
        }
    }
    bool flush_complete() {
        std::lock_guard<std::mutex> lock(mutex);
        return !flushing;
    }
    std::optional<VideoSample> take() {
        std::lock_guard<std::mutex> lock(mutex);
        std::optional<VideoSample> ready;
        ready.swap(result);
        return ready;
    }
    void stop() {
        std::optional<VideoSample> discard;
        {
            std::lock_guard<std::mutex> lock(mutex);
            stopped = true;
            discard.swap(result);
        }
    }
};

struct Video {
    ComApartment com;
    bool started = false;
    using Clock = std::chrono::steady_clock;
    static constexpr auto io_timeout = std::chrono::seconds(5);
    ComPtr<ReaderCallback> callback;
    ComPtr<IMFSourceReader> reader;
    ComPtr<IMFByteStream> byte_stream;
    ComPtr<IStream> stream;
    HandleStream *file_stream = nullptr; // owned by `stream`
    ComPtr<IMFSample> next, candidate;
    int64_t next_pts = 0, duration = 0;
    std::optional<int64_t> pending_seek;
    std::optional<Clock::time_point> read_deadline;
    Clock::time_point flush_deadline;
    // The picture and where it lies in the decoder's larger one.
    UINT32 width = 0, height = 0, left = 0, top = 0, stored_height = 0;
    double pixel_aspect = 1;
    LONG stride = 0;
    bool initial = true, eof = false;
    ~Video() {
        // An outstanding asynchronous read or flush can still use the byte
        // stream on MF threads. Flush it and wait (bounded) for completion
        // before the reader and the authorized file are released.
        if (reader && callback && (read_deadline || pending_seek)) {
            bool flushing = pending_seek.has_value();
            if (!flushing) {
                callback->begin_flush();
                flushing = SUCCEEDED(reader->Flush(MF_SOURCE_READER_FIRST_VIDEO_STREAM));
            }
            const auto deadline = Clock::now() + std::chrono::seconds(2);
            while (flushing && !callback->flush_complete() && Clock::now() < deadline) Sleep(2);
        }
        if (callback) callback->stop();
        candidate.Reset(); next.Reset(); reader.Reset();
        callback.Reset();
        if (byte_stream) byte_stream->Close();
        byte_stream.Reset();
        if (file_stream) file_stream->close();
        stream.Reset();
        if (started) MFShutdown();
    }
    // Decoders store whole blocks: a picture of 1080 lines arrives with 1088, and
    // the rest is not black but green. Only the part that the type names is shown.
    void crop(IMFMediaType *type) {
        const UINT32 stored = width;
        stored_height = height;
        left = top = 0;
        MFVideoArea area{};
        bool named = SUCCEEDED(type->GetBlob(MF_MT_MINIMUM_DISPLAY_APERTURE,
                reinterpret_cast<UINT8 *>(&area), sizeof area, nullptr))
            || SUCCEEDED(type->GetBlob(MF_MT_GEOMETRIC_APERTURE,
                reinterpret_cast<UINT8 *>(&area), sizeof area, nullptr));
        if (!named) {
            // A converter may drop that note. The file itself still knows its size.
            ComPtr<IMFMediaType> file;
            UINT32 w = 0, h = 0;
            named = SUCCEEDED(reader->GetNativeMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM,
                    MF_SOURCE_READER_CURRENT_TYPE_INDEX, &file))
                && SUCCEEDED(MFGetAttributeSize(file.Get(), MF_MT_FRAME_SIZE, &w, &h))
                && w <= stored && h <= stored_height && stored - w < 64 && stored_height - h < 64;
            area.Area.cx = LONG(w);
            area.Area.cy = LONG(h);
        }
        const int64_t x = area.OffsetX.value, y = area.OffsetY.value, w = area.Area.cx, h = area.Area.cy;
        if (!named || x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > stored || y + h > stored_height) return;
        left = UINT32(x); top = UINT32(y); width = UINT32(w); height = UINT32(h);
    }
    bool format() {
        ComPtr<IMFMediaType> type;
        if (FAILED(reader->GetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, &type))
            || FAILED(MFGetAttributeSize(type.Get(), MF_MT_FRAME_SIZE, &width, &height))
            || !width || !height || width > 8192 || height > 8192
            || uint64_t(width) * height > 16'777'216) return false;
        const UINT32 stored = width;
        GUID subtype{};
        if (FAILED(type->GetGUID(MF_MT_SUBTYPE, &subtype)) || subtype != MFVideoFormat_RGB32)
            return false;
        UINT32 raw = 0, across = 1, down = 1;
        if (SUCCEEDED(type->GetUINT32(MF_MT_DEFAULT_STRIDE, &raw))) stride = static_cast<LONG>(raw);
        else if (FAILED(MFGetStrideForBitmapInfoHeader(MFVideoFormat_RGB32.Data1, stored, &stride))) return false;
        if (stride == 0 || std::abs(int64_t(stride)) < int64_t(stored) * 4) return false;
        crop(type.Get());
        // Pixels that are not square, as a browser shows them. Nonsense counts as square.
        if (FAILED(MFGetAttributeRatio(type.Get(), MF_MT_PIXEL_ASPECT_RATIO, &across, &down)) || !across || !down)
            across = down = 1;
        pixel_aspect = double(across) / down;
        if (pixel_aspect < 0.25 || pixel_aspect > 4) pixel_aspect = 1;
        return true;
    }
    bool open(HANDLE file) {
        if (FAILED(com.hr) || !media_runtime() || FAILED(MFStartup(MF_VERSION, MFSTARTUP_LITE))) return false;
        started = true;
        HANDLE duplicate = nullptr;
        if (!DuplicateHandle(GetCurrentProcess(), file, GetCurrentProcess(), &duplicate,
                             0, FALSE, DUPLICATE_SAME_ACCESS)) return false;
        auto handle_stream = new (std::nothrow) HandleStream(duplicate);
        if (!handle_stream) { CloseHandle(duplicate); return false; }
        stream.Attach(handle_stream);
        file_stream = handle_stream;
        if (FAILED(wrap_stream()(stream.Get(), byte_stream.GetAddressOf()))) return false;
        ComPtr<IMFAttributes> stream_attributes;
        if (SUCCEEDED(byte_stream.As(&stream_attributes)))
            stream_attributes->SetString(MF_BYTESTREAM_CONTENT_TYPE, L"video/mp4");
        ComPtr<IMFAttributes> attrs;
        callback.Attach(new (std::nothrow) ReaderCallback);
        if (!callback || FAILED(MFCreateAttributes(&attrs, 2))
            || FAILED(attrs->SetUnknown(MF_SOURCE_READER_ASYNC_CALLBACK, callback.Get()))
            || FAILED(attrs->SetUINT32(MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, TRUE))
            || FAILED(MFCreateSourceReaderFromByteStream(byte_stream.Get(), attrs.Get(), &reader))
            || FAILED(reader->SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS, FALSE))
            || FAILED(reader->SetStreamSelection(MF_SOURCE_READER_FIRST_VIDEO_STREAM, TRUE))) return false;
        ComPtr<IMFMediaType> output;
        if (FAILED(MFCreateMediaType(&output))
            || FAILED(output->SetGUID(MF_MT_MAJOR_TYPE, MFMediaType_Video))
            || FAILED(output->SetGUID(MF_MT_SUBTYPE, MFVideoFormat_RGB32))
            || FAILED(reader->SetCurrentMediaType(MF_SOURCE_READER_FIRST_VIDEO_STREAM, nullptr, output.Get()))
            || !format()) return false;
        PROPVARIANT length{};
        HRESULT hr = reader->GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE, MF_PD_DURATION, &length);
        if (SUCCEEDED(hr) && length.vt == VT_UI8 && length.uhVal.QuadPart <= 21600ULL * 10000000)
            duration = int64_t(length.uhVal.QuadPart * rate / 10000000);
        PropVariantClear(&length);
        return duration > 0 && duration <= max_duration;
    }
    bool seek(int64_t frame) {
        frame = std::clamp(frame, int64_t(0), duration-1);
        if (!pending_seek) {
            callback->begin_flush();
            if (FAILED(reader->Flush(MF_SOURCE_READER_FIRST_VIDEO_STREAM))) return false;
            flush_deadline = Clock::now() + io_timeout;
        }
        // A newer seek supersedes the previous target without extending the
        // deadline or submitting a read ahead of the flush acknowledgement.
        pending_seek = frame;
        return true;
    }
    bool apply_seek() {
        PROPVARIANT position{}; position.vt = VT_I8;
        position.hVal.QuadPart = *pending_seek * 10000000 / rate;
        if (FAILED(reader->SetCurrentPosition(GUID_NULL, position))) return false;
        pending_seek.reset();
        read_deadline.reset();
        next.Reset(); candidate.Reset(); eof = false; initial = true;
        return true;
    }
    bool poll_sample() {
        if (auto result = callback->take()) {
            read_deadline.reset();
            const DWORD flags = result->flags;
            if (FAILED(result->status) || (flags & MF_SOURCE_READERF_ERROR)) return false;
            if (flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED) {
                candidate.Reset();
                if (!format()) return false;
            }
            eof = (flags & MF_SOURCE_READERF_ENDOFSTREAM) != 0;
            next = std::move(result->sample);
            next_pts = std::clamp<int64_t>(result->pts, 0, 21600LL*10000000) * rate / 10000000;
            return true;
        }
        if (read_deadline) return Clock::now() < *read_deadline;
        read_deadline = Clock::now() + io_timeout;
        return SUCCEEDED(reader->ReadSample(MF_SOURCE_READER_FIRST_VIDEO_STREAM, 0,
                                            nullptr, nullptr, nullptr, nullptr));
    }
    std::shared_ptr<const Frame> decode(IMFSample *sample) {
        ComPtr<IMFMediaBuffer> buffer;
        if (FAILED(sample->ConvertToContiguousBuffer(&buffer))) return {};
        auto f = std::make_shared<Frame>();
        f->width = width; f->height = height; f->pixel_aspect = pixel_aspect;
        const size_t row = size_t(width) * 4, skip = size_t(left) * 4;
        f->bgra.resize(row * height);
        ComPtr<IMF2DBuffer> two;
        BYTE *data = nullptr;
        LONG pitch = 0;
        if (SUCCEEDED(buffer.As(&two)) && SUCCEEDED(two->Lock2D(&data, &pitch))) {
            bool valid = data && std::abs(int64_t(pitch)) >= int64_t(skip + row);
            if (valid) for (UINT32 y = 0; y < height; ++y)
                std::memcpy(f->bgra.data()+y*row, data+ptrdiff_t(top+y)*pitch+skip, row);
            two->Unlock2D();
            return valid ? f : std::shared_ptr<const Frame>{};
        }
        DWORD bytes = 0;
        if (FAILED(buffer->Lock(&data, nullptr, &bytes))) return {};
        const size_t step = size_t(std::abs(int64_t(stride)));
        const bool valid = data && step >= skip+row && step*(stored_height-1)+skip+row <= bytes;
        if (valid) for (UINT32 y = 0; y < height; ++y) {
            const size_t line = size_t(top) + y, source_y = stride < 0 ? stored_height-1-line : line;
            std::memcpy(f->bgra.data()+y*row, data+source_y*step+skip, row);
        }
        buffer->Unlock();
        return valid ? f : std::shared_ptr<const Frame>{};
    }
    int tick(Stage *s, uint64_t token, int64_t target) {
        if (pending_seek) {
            if (!callback->flush_complete()) return Clock::now() < flush_deadline ? 0 : -1;
            if (!apply_seek()) return -1;
        }
        // Hold at most one candidate and one future sample. GOP preroll is
        // decoded by MF, but intermediate frames never enter the BGRA copy or
        // the UI queue.
        bool bracketed = false;
        for (int i = 0; i < 8; ++i) {
            if (!next && !eof && !poll_sample()) return -1;
            if (!next) { bracketed = eof; break; }
            if (next_pts > target + rate/100 && target < duration) {
                bracketed = true;
                if (!initial || candidate) break;
            }
            candidate = std::move(next);
            if (bracketed || eof) { bracketed = true; break; }
        }
        if (initial && !bracketed) return 0;
        if (candidate) {
            auto frame = decode(candidate.Get());
            candidate.Reset();
            if (!frame || !present(s, token, std::move(frame))) return -1;
            initial = false;
            return 1;
        }
        // An end seek can reach the stream end without a sample to present.
        if (initial) return eof && !next ? 2 : -1;
        return eof && !next ? 2 : 0;
    }
};

// A browser keeps the screen on for its own video and knows nothing of this one.
// The request belongs to the media worker's thread and ends with it.
void keep_awake(bool playing) {
    SetThreadExecutionState(ES_CONTINUOUS | (playing ? ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED : 0));
}

// Default render endpoint changes (headphones, Bluetooth, user selection) do
// not move an open shared-mode stream. Flag them so the worker rebuilds the
// sink on the new default at the last consumed position.
struct DeviceWatch final : IMMNotificationClient {
    std::atomic<ULONG> refs{1};
    std::shared_ptr<std::atomic<bool>> lost;
    explicit DeviceWatch(std::shared_ptr<std::atomic<bool>> flag) : lost(std::move(flag)) {}
    HRESULT STDMETHODCALLTYPE QueryInterface(REFIID iid, void **out) override {
        if (!out) return E_POINTER;
        *out = nullptr;
        if (iid != __uuidof(IUnknown) && iid != __uuidof(IMMNotificationClient)) return E_NOINTERFACE;
        *out = static_cast<IMMNotificationClient *>(this);
        AddRef();
        return S_OK;
    }
    ULONG STDMETHODCALLTYPE AddRef() override { return ++refs; }
    ULONG STDMETHODCALLTYPE Release() override {
        const ULONG count = --refs;
        if (!count) delete this;
        return count;
    }
    HRESULT STDMETHODCALLTYPE OnDeviceStateChanged(LPCWSTR, DWORD) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnDeviceAdded(LPCWSTR) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnDeviceRemoved(LPCWSTR) override { return S_OK; }
    HRESULT STDMETHODCALLTYPE OnDefaultDeviceChanged(EDataFlow flow, ERole role, LPCWSTR) override {
        if (flow == eRender && role == eMultimedia) lost->store(true);
        return S_OK;
    }
    HRESULT STDMETHODCALLTYPE OnPropertyValueChanged(LPCWSTR, const PROPERTYKEY) override { return S_OK; }
};

struct Audio {
    ComApartment com;
    ComPtr<IMMDeviceEnumerator> enumerator;
    ComPtr<IMMDevice> device;
    ComPtr<IAudioClient> client;
    ComPtr<IAudioRenderClient> render;
    ComPtr<IAudioStreamVolume> volume;
    ComPtr<IAudioClock> device_clock;
    ComPtr<DeviceWatch> watch;
    std::shared_ptr<std::atomic<bool>> lost = std::make_shared<std::atomic<bool>>(false);
    UINT64 frequency = 0;
    UINT32 capacity = 0;
    uint64_t submitted = 0;
    bool started = false;

    // The endpoint is gone; a stream on it can no longer render.
    static bool gone(HRESULT hr) {
        return hr == AUDCLNT_E_DEVICE_INVALIDATED || hr == AUDCLNT_E_SERVICE_NOT_RUNNING;
    }
    bool check(HRESULT hr) {
        if (gone(hr)) lost->store(true);
        return SUCCEEDED(hr);
    }
    bool open() {
        if (FAILED(com.hr)
            || FAILED(CoCreateInstance(__uuidof(MMDeviceEnumerator), nullptr, CLSCTX_INPROC_SERVER,
                                       IID_PPV_ARGS(&enumerator)))
            || FAILED(enumerator->GetDefaultAudioEndpoint(eRender, eMultimedia, &device))
            || FAILED(device->Activate(__uuidof(IAudioClient), CLSCTX_INPROC_SERVER, nullptr,
                                       reinterpret_cast<void **>(client.GetAddressOf())))) return false;
        WAVEFORMATEX fmt{};
        fmt.wFormatTag = WAVE_FORMAT_IEEE_FLOAT; fmt.nChannels = 2;
        fmt.nSamplesPerSec = UINT32(rate); fmt.wBitsPerSample = 32;
        fmt.nBlockAlign = 8; fmt.nAvgBytesPerSec = fmt.nSamplesPerSec * fmt.nBlockAlign;
        DWORD flags = auto_convert_pcm | default_src_quality;
        if (FAILED(client->Initialize(AUDCLNT_SHAREMODE_SHARED, flags, endpoint_buffer, 0, &fmt, nullptr))
            || FAILED(client->GetBufferSize(&capacity)) || capacity < chunk
            || FAILED(client->GetService(IID_PPV_ARGS(&render)))
            || FAILED(client->GetService(IID_PPV_ARGS(&volume)))
            || FAILED(client->GetService(IID_PPV_ARGS(&device_clock)))
            || FAILED(device_clock->GetFrequency(&frequency)) || !frequency) return false;
        watch.Attach(new (std::nothrow) DeviceWatch(lost));
        // Without the notification, device removal still surfaces as an
        // invalidated stream; only a default-device switch goes unnoticed.
        if (watch && FAILED(enumerator->RegisterEndpointNotificationCallback(watch.Get()))) watch.Reset();
        return true;
    }
    bool padding(UINT32 &value) {
        return check(client->GetCurrentPadding(&value)) && value <= capacity;
    }
    bool space() {
        UINT32 used = 0;
        return padding(used) && used <= std::min(capacity, queue_frames)
            && std::min(capacity, queue_frames)-used >= chunk;
    }
    bool push(const float *samples, UINT32 frames) {
        UINT32 used = 0;
        if (!samples || !frames || frames > chunk || !padding(used)
            || used > std::min(capacity, queue_frames)
            || frames > std::min(capacity, queue_frames)-used) return false;
        BYTE *data = nullptr;
        if (!check(render->GetBuffer(frames, &data))) return false;
        std::memcpy(data, samples, size_t(frames) * 2 * sizeof(float));
        if (!check(render->ReleaseBuffer(frames, 0))) return false;
        submitted += frames;
        return true;
    }
    // Frames of this stream the device reports as rendered (IAudioClock
    // includes the endpoint's latency). Padding only says what the engine
    // has read, not what has been heard. -2 when the stream must be rebuilt.
    int64_t clock() {
        if (lost->load()) return -2;
        UINT64 position = 0;
        const HRESULT hr = device_clock->GetPosition(&position, nullptr);
        if (!check(hr)) return lost->load() ? -2 : -1;
        const uint64_t whole = position / frequency, part = position % frequency;
        return int64_t(whole * uint64_t(rate) + part * uint64_t(rate) / frequency);
    }
    // Idempotent. True once the stream is stopped (or its endpoint is gone)
    // and released; false keeps it for the worker to retry.
    bool close() {
        if (client && started) {
            const HRESULT hr = client->Stop();
            if (FAILED(hr) && !gone(hr)) return false;
            started = false;
            keep_awake(false);
        }
        if (watch) {
            if (enumerator) enumerator->UnregisterEndpointNotificationCallback(watch.Get());
            watch.Reset();
        }
        device_clock.Reset(); volume.Reset(); render.Reset(); client.Reset();
        device.Reset(); enumerator.Reset();
        return true;
    }
};
} // namespace

extern "C" {
void *bk_windows_stage_create(void *raw) {
    HWND parent = static_cast<HWND>(raw);
    if (!parent || !IsWindow(parent)
        || GetWindowThreadProcessId(parent, nullptr) != GetCurrentThreadId()
        || !media_runtime()) return nullptr;
    HINSTANCE module = GetModuleHandleW(nullptr);
    WNDCLASSW wc{}; wc.lpfnWndProc = stage_proc; wc.hInstance = module; wc.lpszClassName = stage_class;
    if (!RegisterClassW(&wc) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return nullptr;
    auto s = new (std::nothrow) Stage;
    if (!s) return nullptr;
    s->parent = parent;
    HWND window = CreateWindowExW(WS_EX_NOACTIVATE, stage_class, L"", WS_CHILD,
        0, 0, 1, 1, parent, nullptr, module, s);
    if (!window) { s->release(); return nullptr; }
    return s;
}
bool bk_windows_stage_available(void *raw) {
    auto s = static_cast<Stage *>(raw);
    return s && s->window.load() && IsWindow(s->parent) && !s->failed.load();
}
bool bk_windows_stage_surface(void *raw, bool visible, double x, double y, double w, double h) {
    auto s = static_cast<Stage *>(raw); HWND window = s->window.load();
    if (!window || GetWindowThreadProcessId(window, nullptr) != GetCurrentThreadId()) return false;
    const double scale = double(GetDpiForWindow(s->parent)) / 96.;
    if (scale <= 0 || scale > 10) return false;
    s->visible = visible && w > 0 && h > 0;
    const auto pixels = [scale](double v) { return int(std::lround(v * scale)); };
    const int left = pixels(x), top = pixels(y);
    // Round both edges in the same coordinate space as the WebView hole.
    s->rect = {left, top, std::max(left+1, pixels(x+w)), std::max(top+1, pixels(y+h))};
    s->refresh();
    return true;
}
// The dual-screen Audience's WebView2 container (nullptr detaches). Its CSS
// rectangle is already scaled by that WebView's zoom; this applies its DPI.
bool bk_windows_stage_target(void *raw, void *view, bool visible, double x, double y, double w, double h) {
    auto s = static_cast<Stage *>(raw); HWND window = s->window.load();
    if (!window || GetWindowThreadProcessId(window, nullptr) != GetCurrentThreadId()) return false;
    HWND next = static_cast<HWND>(view);
    if (next && (!IsWindow(next) || GetWindowThreadProcessId(next, nullptr) != GetCurrentThreadId())) return false;
    const HWND next_root = next ? GetAncestor(next, GA_ROOT) : nullptr;
    if (next && !next_root) return false;
    if (!s->follow_audience(next_root)) {
        s->audience = nullptr;
        s->refresh();
        return false;
    }
    s->audience = next;
    s->audience_visible = false;
    if (next && visible && w > 0 && h > 0) {
        const double scale = double(GetDpiForWindow(next)) / 96.;
        if (scale > 0 && scale <= 10) {
            const auto pixels = [scale](double v) { return int(std::lround(v * scale)); };
            const int left = pixels(x), top = pixels(y);
            s->audience_rect = {left, top, std::max(left+1, pixels(x+w)), std::max(top+1, pixels(y+h))};
            s->audience_visible = true;
        }
    }
    s->refresh();
    return true;
}
uint64_t bk_windows_stage_reset(void *raw, bool enabled) {
    auto s = static_cast<Stage *>(raw);
    uint64_t token;
    {
        std::lock_guard<std::mutex> lock(s->mutex);
        token = ++s->generation; s->frame.reset(); s->delivered = 0; s->committed = s->serial;
        s->enabled.store(enabled); s->failed.store(false);
    }
    s->refresh();
    return token;
}
bool bk_windows_stage_active(void *raw) {
    auto s = static_cast<Stage *>(raw);
    return s->window.load() != nullptr && IsWindow(s->parent);
}
bool bk_windows_stage_failed(void *raw) {
    auto s = static_cast<Stage *>(raw);
    return s->failed.load() || !s->window.load();
}
uint64_t bk_windows_stage_delivered(void *raw) {
    auto s = static_cast<Stage *>(raw);
    std::lock_guard<std::mutex> lock(s->mutex); return s->delivered;
}
bool bk_windows_stage_primed(void *raw) {
    auto s = static_cast<Stage *>(raw);
    std::lock_guard<std::mutex> lock(s->mutex);
    // An intentionally hidden/minimized stage still retains the first frame
    // for its next commit. Waiting for composition there would stall audio and seek.
    return s->delivered > 0 || (s->frame &&
        (!s->visible.load() || IsIconic(GetAncestor(s->parent, GA_ROOT))));
}
void bk_windows_stage_release(void *raw) {
    if (!raw) return;
    auto s = static_cast<Stage *>(raw);
    s->enabled.store(false);
    if (auto window = s->window.load()) PostMessageW(window, WM_CLOSE, 0, 0);
    s->release();
}
void *bk_windows_video_open(void *file, int64_t *duration) {
    if (!file || file == INVALID_HANDLE_VALUE || !duration) return nullptr;
    try {
        auto video = std::make_unique<Video>();
        if (!video->open(static_cast<HANDLE>(file))) return nullptr;
        *duration = video->duration;
        return video.release();
    } catch (...) { return nullptr; }
}
bool bk_windows_video_seek(void *raw, int64_t frame) {
    return raw && static_cast<Video *>(raw)->seek(frame);
}
int32_t bk_windows_video_tick(void *raw, void *surface, uint64_t token, int64_t target) {
    try { return static_cast<Video *>(raw)->tick(static_cast<Stage *>(surface), token, target); }
    catch (...) { return -1; }
}
void bk_windows_video_close(void *raw) { delete static_cast<Video *>(raw); }
void *bk_windows_audio_open(void **unconfirmed) {
    if (unconfirmed) *unconfirmed = nullptr;
    try {
        auto audio = std::make_unique<Audio>();
        if (audio->open()) return audio.release();
        // A partial stream that cannot be disposed is handed back for retry.
        if (!audio->close() && unconfirmed) *unconfirmed = audio.release();
        return nullptr;
    } catch (...) { return nullptr; }
}
bool bk_windows_audio_space(void *raw) { return static_cast<Audio *>(raw)->space(); }
bool bk_windows_audio_push(void *raw, const float *samples, uint32_t frames) {
    return static_cast<Audio *>(raw)->push(samples, frames);
}
bool bk_windows_audio_start(void *raw) {
    auto a = static_cast<Audio *>(raw);
    if (!a->started && !a->check(a->client->Start())) return false;
    a->started = true;
    keep_awake(true);
    return true;
}
bool bk_windows_audio_pause(void *raw) {
    auto a = static_cast<Audio *>(raw);
    if (a->started) {
        const HRESULT hr = a->client->Stop();
        // A stream on a vanished endpoint is silent; the worker rebuilds it.
        if (FAILED(hr) && !Audio::gone(hr)) return false;
        a->check(hr);
        keep_awake(false);
    }
    a->started = false; return true;
}
bool bk_windows_audio_gain(void *raw, float gain) {
    if (!std::isfinite(gain) || gain < 0 || gain > 1) return false;
    auto a = static_cast<Audio *>(raw);
    const float channels[] = {gain, gain};
    const HRESULT hr = a->volume->SetAllVolumes(2, channels);
    // The rebuilt sink receives the same gain when it opens.
    return a->check(hr) || Audio::gone(hr);
}
int64_t bk_windows_audio_clock(void *raw) { return static_cast<Audio *>(raw)->clock(); }
bool bk_windows_audio_close(void *raw) {
    auto a = static_cast<Audio *>(raw);
    if (!a) return true;
    // Stop must succeed (or the endpoint be gone) before the stream counts
    // as retired; otherwise the worker keeps it and retries.
    if (!a->close()) return false;
    delete a;
    return true;
}
} // extern "C"
