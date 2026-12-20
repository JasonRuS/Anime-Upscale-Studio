#include "texture_channel.h"
#include <algorithm>
#include <chrono>
#include <cstdio>
#include <mutex>
#include <thread>
#include <vector>

namespace {
using namespace studio_preview;
using Clock = std::chrono::steady_clock;

struct Receiver {
    Names names;
    Handle demand, signal;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11Texture2D> texture;
    ComPtr<IDXGIKeyedMutex> mutex;
    ComPtr<IDXGISwapChain1> swap_chain;
    ComPtr<ID3D11Texture2D> destination;

    bool connect() {
        demand.reset(OpenEventW(EVENT_MODIFY_STATE, FALSE, names.demand));
        signal.reset(OpenEventW(SYNCHRONIZE, FALSE, names.frame));
        return demand.value && signal.value && SetEvent(demand.value);
    }

    ~Receiver() { if (demand.value) ResetEvent(demand.value); }

    bool open_texture(HWND window) {
        ComPtr<IDXGIFactory2> factory;
        if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory)))) return false;
        for (UINT i = 0;; ++i) {
            ComPtr<IDXGIAdapter1> adapter;
            if (FAILED(factory->EnumAdapters1(i, &adapter))) return false;
            ComPtr<ID3D11Device> candidate;
            ComPtr<ID3D11DeviceContext> candidate_context;
            ComPtr<ID3D11Device1> shared_device;
            if (FAILED(create_device(adapter.Get(), &candidate, &candidate_context)) ||
                FAILED(candidate.As(&shared_device)) ||
                FAILED(shared_device->OpenSharedResourceByName(names.texture, DXGI_SHARED_RESOURCE_READ,
                                                                IID_PPV_ARGS(&texture)))) continue;
            device = candidate;
            context = candidate_context;
            break;
        }
        if (FAILED(texture.As(&mutex))) return false;
        D3D11_TEXTURE2D_DESC desc{};
        texture->GetDesc(&desc);
        DXGI_SWAP_CHAIN_DESC1 swap{};
        swap.Width = desc.Width;
        swap.Height = desc.Height;
        swap.Format = desc.Format;
        swap.SampleDesc.Count = 1;
        swap.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
        swap.BufferCount = 2;
        swap.Scaling = DXGI_SCALING_STRETCH;
        swap.SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL;
        swap.AlphaMode = DXGI_ALPHA_MODE_IGNORE;
        return SUCCEEDED(factory->CreateSwapChainForHwnd(device.Get(), window, &swap, nullptr,
                                                        nullptr, &swap_chain)) &&
               SUCCEEDED(swap_chain->GetBuffer(0, IID_PPV_ARGS(&destination)));
    }

    bool present() {
        if (!swap_chain || mutex->AcquireSync(0, 3) != S_OK) return false;
        context->CopyResource(destination.Get(), texture.Get());
        context->Flush();
        if (FAILED(mutex->ReleaseSync(0))) return false;
        return swap_chain->Present(1, 0) == S_OK;
    }
};

LRESULT CALLBACK surface_proc(HWND hwnd, UINT message, WPARAM wparam, LPARAM lparam) {
    if (message == WM_NCHITTEST) return HTTRANSPARENT;
    if (message == WM_MOUSEACTIVATE) return MA_NOACTIVATE;
    if (message == WM_ERASEBKGND) return 1;
    return DefWindowProcW(hwnd, message, wparam, lparam);
}

HWND make_surface(HWND parent) {
    const HINSTANCE instance = GetModuleHandleW(nullptr);
    WNDCLASSW cls{};
    cls.lpfnWndProc = surface_proc;
    cls.hInstance = instance;
    cls.lpszClassName = L"AnimeUpscaleStudio.TexturePreview";
    RegisterClassW(&cls);
    return CreateWindowExW(WS_EX_NOACTIVATE, cls.lpszClassName, L"Anime Upscale Studio · D3D11",
                           parent ? WS_CHILD | WS_CLIPSIBLINGS : WS_POPUP,
                           40, 100, 768, 432, parent, nullptr, instance, nullptr);
}

bool process_messages() {
    MSG message;
    while (PeekMessageW(&message, nullptr, 0, 0, PM_REMOVE)) {
        if (message.message == WM_QUIT) return false;
        DispatchMessageW(&message);
    }
    return true;
}
}

#ifndef STUDIO_PREVIEW_BENCH
namespace {
struct Placement {
    int x = 0, y = 0, width = 0, height = 0;
    bool operator==(const Placement& other) const {
        return x == other.x && y == other.y && width == other.width && height == other.height;
    }
};

struct Control {
    std::mutex lock;
    Placement placement;
    Clock::time_point updated = Clock::now();
    bool closed = false;
};

void read_layout(Control* control) {
    char line[128];
    while (fgets(line, sizeof line, stdin)) {
        Placement next;
        if (sscanf(line, "%d %d %d %d", &next.x, &next.y, &next.width, &next.height) != 4) continue;
        const std::lock_guard lock(control->lock);
        control->placement = next;
        control->updated = Clock::now();
    }
    const std::lock_guard lock(control->lock);
    control->closed = true;
}

void fit_surface(HWND window, const Placement& position, ID3D11Texture2D* texture) {
    D3D11_TEXTURE2D_DESC desc{};
    texture->GetDesc(&desc);
    const int width = std::min(position.width, int(int64_t(position.height) * desc.Width / desc.Height));
    const int height = std::min(position.height, int(int64_t(position.width) * desc.Height / desc.Width));
    SetWindowPos(window, HWND_TOP, position.x + (position.width - width) / 2,
                 position.y + (position.height - height) / 2, width, height,
                 SWP_NOACTIVATE | SWP_SHOWWINDOW);
}
}

int main(int argc, char** argv) {
    if (argc != 3) return 2;
    HWND parent = reinterpret_cast<HWND>(strtoull(argv[2], nullptr, 10));
    Receiver reader;
    if (!IsWindow(parent) || !reader.names.set(argv[1])) return 2;
    SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(parent));
    HWND window = make_surface(parent);
    if (!window) return 2;
    // The stdin reader ends when the Studio closes its handle. Process shutdown
    // also ends the reader if the host window goes away first.
    auto* control = new Control();
    std::thread(read_layout, control).detach();
    Placement previous{};
    bool visible = false;
    unsigned frames = 0;
    auto last = Clock::now();
    RECT host{};
    while (IsWindow(parent) && process_messages()) {
        Placement requested;
        {
            const std::lock_guard lock(control->lock);
            if (control->closed) break;
            if (Clock::now() - control->updated < std::chrono::seconds(2)) requested = control->placement;
        }
        GetClientRect(parent, &host);
        const bool onscreen = IsWindowVisible(parent) && !IsIconic(parent) &&
            requested.x >= 0 && requested.y >= 0 && requested.width > 0 && requested.height > 0 &&
            requested.width <= host.right - requested.x && requested.height <= host.bottom - requested.y;
        if (!onscreen) {
            if (visible) ShowWindow(window, SW_HIDE);
            if (reader.demand.value) ResetEvent(reader.demand.value);
            visible = false;
            Sleep(25);
            continue;
        }
        if (!reader.signal.value && !reader.connect()) {
            Sleep(25);
            continue;
        }
        if (!visible) SetEvent(reader.demand.value);
        const bool fresh = WaitForSingleObject(reader.signal.value, 25) == WAIT_OBJECT_0;
        if (fresh && !reader.texture && !reader.open_texture(window)) break;
        if (reader.texture && (!visible || !(requested == previous))) {
            fit_surface(window, requested, reader.texture.Get());
            previous = requested;
            visible = true;
        }
        if (fresh && reader.present()) {
            ++frames;
            const auto time = Clock::now();
            if (frames == 1 || time - last >= std::chrono::milliseconds(750)) {
                printf("D3D11 %u\n", frames);
                fflush(stdout);
                last = time;
            }
        }
    }
    DestroyWindow(window);
    return 0;
}
#endif

#ifdef STUDIO_PREVIEW_BENCH
int main(int argc, char** argv) {
    if (argc != 3) return 2;
    Receiver reader;
    if (!reader.names.set(argv[1])) return 2;
    HWND window = make_surface(nullptr);
    if (!window) return 2;
    const auto start = Clock::now();
    const auto maximum = std::chrono::seconds(atoi(argv[2]));
    std::vector<double> intervals;
    Clock::time_point previous{};
    unsigned missed = 0;
    while (Clock::now() - start < maximum && process_messages()) {
        if (!reader.signal.value && !reader.connect()) {
            Sleep(25);
            continue;
        }
        if (WaitForSingleObject(reader.signal.value, 25) != WAIT_OBJECT_0) continue;
        if (!reader.texture && !reader.open_texture(window)) {
            fprintf(stderr, "D3D11 shared texture could not be opened or displayed\n");
            break;
        }
        if (!IsWindowVisible(window)) ShowWindow(window, SW_SHOWNOACTIVATE);
        if (reader.present()) {
            const auto time = Clock::now();
            if (previous != Clock::time_point{})
                intervals.push_back(std::chrono::duration<double, std::milli>(time - previous).count());
            previous = time;
        } else {
            ++missed;
        }
    }
    DestroyWindow(window);
    if (intervals.empty()) return 1;
    double sum = 0;
    for (double interval : intervals) sum += interval;
    std::sort(intervals.begin(), intervals.end());
    printf("D3D11 frames=%zu missed=%u mean_fps=%.2f p50_ms=%.2f p95_ms=%.2f\n",
           intervals.size() + 1, missed, 1000 * intervals.size() / sum,
           intervals[intervals.size() / 2], intervals[(intervals.size() - 1) * 95 / 100]);
    return 0;
}
#endif
