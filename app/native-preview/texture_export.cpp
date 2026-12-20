#include "texture_channel.h"
#include <d3dcompiler.h>
#include <cuda.h>
#include <cudaD3D11.h>
#include <stdint.h>
#include <cstdio>
#include <new>

extern "C" {
#include <libavutil/frame.h>
#include <libavutil/hwcontext.h>
}
#include "texture_export.h"

namespace {
using namespace studio_preview;

const char shader[] = R"(
struct Vertex { float4 position : SV_Position; float2 uv : TEXCOORD0; };
Vertex vertex(uint id : SV_VertexID) {
    Vertex v;
    v.uv = float2((id << 1) & 2, id & 2);
    v.position = float4(v.uv * float2(2, -2) + float2(-1, 1), 0, 1);
    return v;
}
Texture2D<float> luma : register(t0);
Texture2D<float2> chroma : register(t1);
SamplerState sampleLinear : register(s0);
cbuffer Color : register(b0) {
    float yOffset, yGain, uvOffset, uvGain;
    float kr, kb, pad0, pad1;
};
float4 pixel(Vertex v) : SV_Target {
    float y = (luma.Sample(sampleLinear, v.uv) - yOffset) * yGain;
    float2 uv = (chroma.Sample(sampleLinear, v.uv) - uvOffset) * uvGain;
    float r = y + 2 * (1 - kr) * uv.y;
    float b = y + 2 * (1 - kb) * uv.x;
    return float4(saturate(float3(r, (y - kr*r - kb*b) / (1-kr-kb), b)), 1);
}
)";

struct Plane {
    ComPtr<ID3D11ShaderResourceView> view;
    CUgraphicsResource resource = nullptr;
    ~Plane() { if (resource) cuGraphicsUnregisterResource(resource); }
};

struct Exporter {
    Names names;
    Handle demand, frame_signal, texture_handle;
    ComPtr<ID3D11Device> device;
    ComPtr<ID3D11DeviceContext> context;
    ComPtr<ID3D11RenderTargetView> target;
    ComPtr<IDXGIKeyedMutex> mutex;
    ComPtr<ID3D11VertexShader> vertex;
    ComPtr<ID3D11PixelShader> pixel;
    ComPtr<ID3D11SamplerState> sampler;
    ComPtr<ID3D11Buffer> color;
    Plane planes[2];
    UINT width = 0, height = 0;
    int input_width = 0, input_height = 0, format = -1;
    int64_t next_frame = 0;
    bool failed = false;
    unsigned presented = 0, busy = 0;

    bool connect(const char* token) {
        if (!names.set(token)) return false;
        demand.reset(CreateEventW(nullptr, TRUE, FALSE, names.demand));
        frame_signal.reset(CreateEventW(nullptr, FALSE, FALSE, names.frame));
        return demand.value && frame_signal.value;
    }

    bool prepare_device() {
        CUdevice cuda_device;
        ComPtr<IDXGIFactory1> factory;
        if (cuCtxGetDevice(&cuda_device) ||
            FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&factory)))) return false;
        for (UINT i = 0;; ++i) {
            ComPtr<IDXGIAdapter1> adapter;
            if (FAILED(factory->EnumAdapters1(i, &adapter))) return false;
            CUdevice candidate;
            if (!cuD3D11GetDevice(&candidate, adapter.Get()) && candidate == cuda_device)
                return SUCCEEDED(create_device(adapter.Get(), &device, &context));
        }
    }

    bool make_plane(Plane& plane, UINT w, UINT h, DXGI_FORMAT fmt) {
        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = w;
        desc.Height = h;
        desc.MipLevels = desc.ArraySize = desc.SampleDesc.Count = 1;
        desc.Format = fmt;
        desc.BindFlags = D3D11_BIND_SHADER_RESOURCE;
        ComPtr<ID3D11Texture2D> texture;
        return SUCCEEDED(device->CreateTexture2D(&desc, nullptr, &texture)) &&
               SUCCEEDED(device->CreateShaderResourceView(texture.Get(), nullptr, &plane.view)) &&
               cuGraphicsD3D11RegisterResource(&plane.resource, texture.Get(),
                                               CU_GRAPHICS_REGISTER_FLAGS_NONE) == CUDA_SUCCESS;
    }

    bool prepare(const AVFrame& frame, int sw_format) {
        input_width = frame.width;
        input_height = frame.height;
        format = sw_format;
        float aspect = float(input_width) / input_height;
        if (frame.sample_aspect_ratio.num > 0 && frame.sample_aspect_ratio.den > 0)
            aspect *= float(frame.sample_aspect_ratio.num) / frame.sample_aspect_ratio.den;
        width = aspect >= 16.f / 9 ? 768 : UINT(432 * aspect);
        height = aspect >= 16.f / 9 ? UINT(768 / aspect) : 432;
        if (width < 2 || height < 2 || !prepare_device()) return false;
        const bool ten = sw_format == AV_PIX_FMT_P010LE;
        if (!make_plane(planes[0], input_width, input_height, ten ? DXGI_FORMAT_R16_UNORM : DXGI_FORMAT_R8_UNORM) ||
            !make_plane(planes[1], (input_width + 1) / 2, (input_height + 1) / 2,
                        ten ? DXGI_FORMAT_R16G16_UNORM : DXGI_FORMAT_R8G8_UNORM)) return false;

        D3D11_TEXTURE2D_DESC desc{};
        desc.Width = width;
        desc.Height = height;
        desc.MipLevels = desc.ArraySize = desc.SampleDesc.Count = 1;
        desc.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
        desc.BindFlags = D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE;
        desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED_NTHANDLE | D3D11_RESOURCE_MISC_SHARED_KEYEDMUTEX;
        ComPtr<ID3D11Texture2D> shared;
        ComPtr<IDXGIResource1> resource;
        if (FAILED(device->CreateTexture2D(&desc, nullptr, &shared)) ||
            FAILED(shared.As(&resource)) || FAILED(shared.As(&mutex)) ||
            FAILED(device->CreateRenderTargetView(shared.Get(), nullptr, &target)) ||
            FAILED(resource->CreateSharedHandle(nullptr, DXGI_SHARED_RESOURCE_READ,
                                                names.texture, &texture_handle.value))) return false;

        ComPtr<ID3DBlob> vs, ps;
        if (FAILED(D3DCompile(shader, sizeof shader - 1, nullptr, nullptr, nullptr,
                              "vertex", "vs_4_0", D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &vs, nullptr)) ||
            FAILED(D3DCompile(shader, sizeof shader - 1, nullptr, nullptr, nullptr,
                              "pixel", "ps_4_0", D3DCOMPILE_OPTIMIZATION_LEVEL3, 0, &ps, nullptr)) ||
            FAILED(device->CreateVertexShader(vs->GetBufferPointer(), vs->GetBufferSize(), nullptr, &vertex)) ||
            FAILED(device->CreatePixelShader(ps->GetBufferPointer(), ps->GetBufferSize(), nullptr, &pixel)))
            return false;
        D3D11_SAMPLER_DESC samp{};
        samp.Filter = D3D11_FILTER_MIN_MAG_LINEAR_MIP_POINT;
        samp.AddressU = samp.AddressV = samp.AddressW = D3D11_TEXTURE_ADDRESS_CLAMP;
        samp.ComparisonFunc = D3D11_COMPARISON_NEVER;
        samp.MaxLOD = D3D11_FLOAT32_MAX;
        D3D11_BUFFER_DESC cb{};
        cb.ByteWidth = 8 * sizeof(float);
        cb.BindFlags = D3D11_BIND_CONSTANT_BUFFER;
        return SUCCEEDED(device->CreateSamplerState(&samp, &sampler)) &&
               SUCCEEDED(device->CreateBuffer(&cb, nullptr, &color));
    }

    bool upload(const AVFrame& src) {
        CUgraphicsResource resources[]{planes[0].resource, planes[1].resource};
        // The encoder receives completed output on the legacy CUDA stream.
        // Map/unmap on that stream orders both graphics and source buffer reuse.
        if (cuGraphicsMapResources(2, resources, nullptr)) return false;
        const size_t bytes = format == AV_PIX_FMT_P010LE ? 2 : 1;
        bool ok = true;
        for (unsigned i = 0; i < 2; ++i) {
            CUDA_MEMCPY2D copy{};
            copy.srcMemoryType = CU_MEMORYTYPE_DEVICE;
            copy.srcDevice = reinterpret_cast<CUdeviceptr>(src.data[i]);
            copy.srcPitch = src.linesize[i];
            copy.dstMemoryType = CU_MEMORYTYPE_ARRAY;
            copy.WidthInBytes = (i ? ((input_width + 1) / 2) * 2 : input_width) * bytes;
            copy.Height = i ? (input_height + 1) / 2 : input_height;
            if (cuGraphicsSubResourceGetMappedArray(&copy.dstArray, resources[i], 0, 0) ||
                cuMemcpy2DAsync(&copy, nullptr)) {
                ok = false;
                break;
            }
        }
        return cuGraphicsUnmapResources(2, resources, nullptr) == CUDA_SUCCESS && ok;
    }

    void publish(const AVFrame& src) {
        const auto lock = mutex->AcquireSync(0, 0);
        if (lock != S_OK) {
            failed = lock != WAIT_TIMEOUT;
            ++busy;
            return;
        }
        if (!upload(src)) {
            failed = true;
            mutex->ReleaseSync(0);
            return;
        }
        const bool ten = format == AV_PIX_FMT_P010LE;
        const bool full = src.color_range == AVCOL_RANGE_JPEG;
        const bool sd = src.colorspace == AVCOL_SPC_SMPTE170M || src.colorspace == AVCOL_SPC_BT470BG;
        const bool wide = src.colorspace == AVCOL_SPC_BT2020_NCL;
        const float unit = ten ? 64.f / 65535.f : 1.f / 255;
        const float scale = ten ? 4 : 1;
        const float data[8]{
            full ? 0.f : 16 * scale * unit, 1.f / ((full ? (ten ? 1023.f : 255.f) : 219 * scale) * unit),
            128 * scale * unit, full ? 1.f : 1.f / (224 * scale * unit),
            wide ? .2627f : sd ? .299f : .2126f, wide ? .0593f : sd ? .114f : .0722f, 0, 0
        };
        context->UpdateSubresource(color.Get(), 0, nullptr, data, 0, 0);
        const D3D11_VIEWPORT viewport{0, 0, float(width), float(height), 0, 1};
        context->RSSetViewports(1, &viewport);
        ID3D11RenderTargetView* rtv = target.Get();
        context->OMSetRenderTargets(1, &rtv, nullptr);
        context->IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        context->VSSetShader(vertex.Get(), nullptr, 0);
        context->PSSetShader(pixel.Get(), nullptr, 0);
        ID3D11ShaderResourceView* inputs[]{planes[0].view.Get(), planes[1].view.Get()};
        context->PSSetShaderResources(0, 2, inputs);
        ID3D11Buffer* constant = color.Get();
        context->PSSetConstantBuffers(0, 1, &constant);
        ID3D11SamplerState* linear = sampler.Get();
        context->PSSetSamplers(0, 1, &linear);
        context->Draw(3, 0);
        ID3D11ShaderResourceView* clear[2]{};
        context->PSSetShaderResources(0, 2, clear);
        context->OMSetRenderTargets(0, nullptr, nullptr);
        context->Flush();
        failed = FAILED(mutex->ReleaseSync(0));
        if (!failed) {
            ++presented;
            SetEvent(frame_signal.value);
        }
    }

    void on_frame(const AVFrame& src, int64_t now) {
        if (failed || now < next_frame || WaitForSingleObject(demand.value, 0) != WAIT_OBJECT_0)
            return;
        if (src.format != AV_PIX_FMT_CUDA || !src.hw_frames_ctx || !src.data[1] ||
            src.color_trc == AVCOL_TRC_SMPTE2084 || src.color_trc == AVCOL_TRC_ARIB_STD_B67) return;
        const auto* pool = reinterpret_cast<const AVHWFramesContext*>(src.hw_frames_ctx->data);
        if (pool->sw_format != AV_PIX_FMT_NV12 && pool->sw_format != AV_PIX_FMT_P010LE) return;
        // Keep a 30 Hz timeline without chasing frames after a long render stall.
        next_frame = now - next_frame > 66666 ? now + 33333 : next_frame + 33333;
        if (!device && !prepare(src, pool->sw_format)) {
            failed = true;
            fprintf(stderr, "Studio D3D11 preview: CUDA texture interop unavailable\n");
            return;
        }
        if (src.width == input_width && src.height == input_height && pool->sw_format == format)
            publish(src);
    }
};
}

void* studio_preview_export_open(const char* token) {
    auto* out = new (std::nothrow) Exporter();
    if (out && !out->connect(token)) {
        delete out;
        return nullptr;
    }
    return out;
}

void studio_preview_export_frame(void* channel, const AVFrame* frame, int64_t now) {
    if (channel) static_cast<Exporter*>(channel)->on_frame(*frame, now);
}

void studio_preview_export_close(void* channel) {
    auto* out = static_cast<Exporter*>(channel);
    if (out && (out->presented || out->busy))
        fprintf(stderr, "Studio D3D11 preview: published=%u busy=%u\n", out->presented, out->busy);
    delete out;
}
