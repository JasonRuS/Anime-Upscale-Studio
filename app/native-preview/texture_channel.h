#pragma once

#include <windows.h>
#include <d3d11_1.h>
#include <dxgi1_2.h>
#include <wrl/client.h>
#include <cstring>
#include <cwchar>

namespace studio_preview {
using Microsoft::WRL::ComPtr;

struct Handle {
    HANDLE value = nullptr;
    Handle() = default;
    Handle(const Handle&) = delete;
    Handle& operator=(const Handle&) = delete;
    ~Handle() { reset(); }
    void reset(HANDLE next = nullptr) {
        if (value) CloseHandle(value);
        value = next;
    }
};

struct Names {
    wchar_t demand[80]{};
    wchar_t frame[80]{};
    wchar_t texture[80]{};

    bool set(const char* token) {
        if (!token || strlen(token) != 32) return false;
        wchar_t key[33]{};
        for (int i = 0; i < 32; ++i) {
            const char ch = token[i];
            if (!((ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'f'))) return false;
            key[i] = ch;
        }
        std::swprintf(demand, 80, L"Local\\AUS-preview-%ls-demand", key);
        std::swprintf(frame, 80, L"Local\\AUS-preview-%ls-frame", key);
        std::swprintf(texture, 80, L"Local\\AUS-preview-%ls-texture", key);
        return true;
    }
};

inline HRESULT create_device(IDXGIAdapter1* adapter, ID3D11Device** device,
                             ID3D11DeviceContext** context) {
    const D3D_FEATURE_LEVEL level = D3D_FEATURE_LEVEL_11_0;
    return D3D11CreateDevice(adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr,
                            D3D11_CREATE_DEVICE_BGRA_SUPPORT, &level, 1, D3D11_SDK_VERSION,
                            device, nullptr, context);
}
}
