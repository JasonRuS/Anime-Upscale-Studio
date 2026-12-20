//! Zero-overhead GPU VRAM, utilization, temperature, and power telemetry.
//! Uses dynamic FFI against `nvml.dll` on NVIDIA GPUs (<0.05 ms per poll, zero
//! child process spawns) and Win32 DXGI (`IDXGIAdapter3::QueryVideoMemoryInfo`)
//! on AMD / Intel / hybrid adapters so VRAM monitoring works on every Windows 11 GPU.

use crate::hw::Hardware;
use serde::Serialize;
use std::ffi::{c_char, c_uint, c_ulong, c_void};
use std::sync::OnceLock;

#[derive(Debug, Clone, Serialize, Default)]
pub struct GpuTelemetry {
    pub gpu_name: String,
    pub vendor: String,
    pub vram_used_bytes: u64,
    pub vram_total_bytes: u64,
    pub gpu_load_pct: Option<u32>,
    pub mem_load_pct: Option<u32>,
    pub temp_c: Option<u32>,
    pub power_w: Option<f32>,
}

#[repr(C)]
struct NvmlMemory {
    total: u64,
    free: u64,
    used: u64,
}

#[repr(C)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

type NvmlInitFn = unsafe extern "C" fn() -> c_uint;
type NvmlGetHandleByIndexFn = unsafe extern "C" fn(c_uint, *mut *mut c_void) -> c_uint;
type NvmlGetMemoryInfoFn = unsafe extern "C" fn(*mut c_void, *mut NvmlMemory) -> c_uint;
type NvmlGetUtilizationFn = unsafe extern "C" fn(*mut c_void, *mut NvmlUtilization) -> c_uint;
type NvmlGetTemperatureFn = unsafe extern "C" fn(*mut c_void, c_uint, *mut c_uint) -> c_uint;
type NvmlGetPowerUsageFn = unsafe extern "C" fn(*mut c_void, *mut c_uint) -> c_uint;

struct NvmlApi {
    get_handle: NvmlGetHandleByIndexFn,
    get_mem: NvmlGetMemoryInfoFn,
    get_util: NvmlGetUtilizationFn,
    get_temp: Option<NvmlGetTemperatureFn>,
    get_power: Option<NvmlGetPowerUsageFn>,
}

unsafe impl Send for NvmlApi {}
unsafe impl Sync for NvmlApi {}

static NVML: OnceLock<Option<NvmlApi>> = OnceLock::new();

fn load_nvml() -> Option<&'static NvmlApi> {
    NVML.get_or_init(|| unsafe {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        let candidates = [
            "nvml.dll",
            r"C:\Windows\System32\nvml.dll",
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
        ];
        let mut hmod = std::ptr::null_mut();
        for c in candidates {
            let wide: Vec<u16> = std::ffi::OsStr::new(c)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect();
            hmod = LoadLibraryW(wide.as_ptr());
            if !hmod.is_null() {
                break;
            }
        }
        if hmod.is_null() {
            return None;
        }

        let sym = |name: &[u8]| -> Option<unsafe extern "system" fn() -> isize> {
            GetProcAddress(hmod, name.as_ptr())
        };

        let init: NvmlInitFn = std::mem::transmute(sym(b"nvmlInit_v2\0").or_else(|| sym(b"nvmlInit\0"))?);
        if init() != 0 {
            return None;
        }
        let get_handle: NvmlGetHandleByIndexFn = std::mem::transmute(
            sym(b"nvmlDeviceGetHandleByIndex_v2\0").or_else(|| sym(b"nvmlDeviceGetHandleByIndex\0"))?,
        );
        let get_mem: NvmlGetMemoryInfoFn = std::mem::transmute(sym(b"nvmlDeviceGetMemoryInfo\0")?);
        let get_util: NvmlGetUtilizationFn = std::mem::transmute(sym(b"nvmlDeviceGetUtilizationRates\0")?);
        let get_temp: Option<NvmlGetTemperatureFn> =
            sym(b"nvmlDeviceGetTemperature\0").map(|f| std::mem::transmute(f));
        let get_power: Option<NvmlGetPowerUsageFn> =
            sym(b"nvmlDeviceGetPowerUsage\0").map(|f| std::mem::transmute(f));

        Some(NvmlApi {
            get_handle,
            get_mem,
            get_util,
            get_temp,
            get_power,
        })
    })
    .as_ref()
}

/// Query DXGI adapter dedicated VRAM budget & current usage via raw COM vtable
/// (`CreateDXGIFactory1` -> `EnumAdapters1` -> `QueryInterface(IDXGIAdapter3)` -> `QueryVideoMemoryInfo`).
#[cfg(windows)]
fn query_dxgi_vram(adapter_index: u32) -> Option<(u64, u64)> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct DxgiVideoMemoryInfo {
        budget: u64,
        current_usage: u64,
        available_for_reservation: u64,
        current_reservation: u64,
    }

    // IID_IDXGIFactory1 = {770aae78-f26f-4dba-a829-253c83d1b387}
    const IID_IDXGIFACTORY1: Guid = Guid {
        data1: 0x770a_ae78,
        data2: 0xf26f,
        data3: 0x4dba,
        data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
    };
    // IID_IDXGIAdapter3 = {645967A4-1392-4310-A798-8053CE3E93FD}
    const IID_IDXGIADAPTER3: Guid = Guid {
        data1: 0x6459_67a4,
        data2: 0x1392,
        data3: 0x4310,
        data4: [0xa7, 0x98, 0x80, 0x53, 0xce, 0x3e, 0x93, 0xfd],
    };

    unsafe {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

        let wide: Vec<u16> = std::ffi::OsStr::new("dxgi.dll")
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let hmod = LoadLibraryW(wide.as_ptr());
        if hmod.is_null() {
            return None;
        }
        let create_fn = GetProcAddress(hmod, b"CreateDXGIFactory1\0".as_ptr())?;
        let create_factory: unsafe extern "system" fn(*const Guid, *mut *mut c_void) -> i32 =
            std::mem::transmute(create_fn);

        let mut factory: *mut c_void = std::ptr::null_mut();
        if create_factory(&IID_IDXGIFACTORY1, &mut factory) < 0 || factory.is_null() {
            return None;
        }

        // IDXGIFactory1 vtable: 0=QI, 1=AddRef, 2=Release, 3..6=IDXGIObject, 7..11=IDXGIFactory, 12=EnumAdapters1
        let factory_vtbl = *(factory as *const *const usize);
        let release_factory: unsafe extern "system" fn(*mut c_void) -> c_ulong =
            std::mem::transmute(*factory_vtbl.add(2));
        let enum_adapters1: unsafe extern "system" fn(*mut c_void, c_uint, *mut *mut c_void) -> i32 =
            std::mem::transmute(*factory_vtbl.add(12));

        let mut adapter1: *mut c_void = std::ptr::null_mut();
        let hr = enum_adapters1(factory, adapter_index, &mut adapter1);
        if hr < 0 || adapter1.is_null() {
            release_factory(factory);
            return None;
        }

        let adapter1_vtbl = *(adapter1 as *const *const usize);
        let qi_adapter: unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32 =
            std::mem::transmute(*adapter1_vtbl.add(0));
        let release_adapter1: unsafe extern "system" fn(*mut c_void) -> c_ulong =
            std::mem::transmute(*adapter1_vtbl.add(2));

        let mut adapter3: *mut c_void = std::ptr::null_mut();
        let mut res = None;
        if qi_adapter(adapter1, &IID_IDXGIADAPTER3, &mut adapter3) >= 0 && !adapter3.is_null() {
            // IDXGIAdapter3 vtable:
            // 0..2 IUnknown, 3..6 IDXGIObject, 7..9 IDXGIAdapter, 10 GetDesc1, 11 GetDesc2,
            // 12 RegisterHardwareContentProtectionTeardownStatusEvent, 13 Unregister...,
            // 14 QueryVideoMemoryInfo(NodeIndex, MemorySegmentGroup, *pVideoMemoryInfo)
            let adapter3_vtbl = *(adapter3 as *const *const usize);
            let release_adapter3: unsafe extern "system" fn(*mut c_void) -> c_ulong =
                std::mem::transmute(*adapter3_vtbl.add(2));
            let query_vmem: unsafe extern "system" fn(
                *mut c_void,
                c_uint,
                c_uint,
                *mut DxgiVideoMemoryInfo,
            ) -> i32 = std::mem::transmute(*adapter3_vtbl.add(14));

            let mut info = DxgiVideoMemoryInfo {
                budget: 0,
                current_usage: 0,
                available_for_reservation: 0,
                current_reservation: 0,
            };
            // DXGI_MEMORY_SEGMENT_GROUP_LOCAL = 0
            if query_vmem(adapter3, 0, 0, &mut info) >= 0 && info.budget > 0 {
                res = Some((info.current_usage, info.budget));
            }
            release_adapter3(adapter3);
        }

        release_adapter1(adapter1);
        release_factory(factory);
        let _ = std::mem::size_of::<c_char>();
        res
    }
}

pub fn sample(hw: &Hardware, selected_device: &str) -> Option<GpuTelemetry> {
    let gpu = if selected_device != "auto" && !selected_device.is_empty() {
        hw.gpus
            .iter()
            .find(|g| g.id == selected_device || g.index.to_string() == selected_device)
    } else {
        None
    }
    .or_else(|| hw.gpus.iter().find(|g| g.default))
    .or_else(|| hw.gpus.first())?;

    if gpu.vendor == "nvidia" {
        if let Some(api) = load_nvml() {
            unsafe {
                let mut handle: *mut c_void = std::ptr::null_mut();
                let cuda_idx = gpu.cuda_index.unwrap_or(0);
                if (api.get_handle)(cuda_idx, &mut handle) == 0 && !handle.is_null() {
                    let mut mem = NvmlMemory { total: 0, free: 0, used: 0 };
                    let mem_ok = (api.get_mem)(handle, &mut mem) == 0;
                    let mut util = NvmlUtilization { gpu: 0, memory: 0 };
                    let util_ok = (api.get_util)(handle, &mut util) == 0;
                    let mut temp: c_uint = 0;
                    let temp_ok = api
                        .get_temp
                        .map(|f| f(handle, 0, &mut temp) == 0)
                        .unwrap_or(false);
                    let mut power_mw: c_uint = 0;
                    let power_ok = api
                        .get_power
                        .map(|f| f(handle, &mut power_mw) == 0)
                        .unwrap_or(false);

                    if mem_ok && mem.total > 0 {
                        return Some(GpuTelemetry {
                            gpu_name: gpu.name.clone(),
                            vendor: gpu.vendor.clone(),
                            vram_used_bytes: mem.used,
                            vram_total_bytes: mem.total,
                            gpu_load_pct: util_ok.then_some(util.gpu),
                            mem_load_pct: util_ok.then_some(util.memory),
                            temp_c: temp_ok.then_some(temp),
                            power_w: power_ok.then_some(power_mw as f32 / 1000.0),
                        });
                    }
                }
            }
        }
    }

    #[cfg(windows)]
    if let Some((used, budget)) = query_dxgi_vram(gpu.index) {
        return Some(GpuTelemetry {
            gpu_name: gpu.name.clone(),
            vendor: gpu.vendor.clone(),
            vram_used_bytes: used,
            vram_total_bytes: budget,
            gpu_load_pct: None,
            mem_load_pct: None,
            temp_c: None,
            power_w: None,
        });
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::{Gpu, Hardware};

    #[test]
    fn samples_live_gpu_telemetry_without_panic() {
        let hw = Hardware {
            gpus: vec![
                Gpu {
                    index: 0,
                    vendor: "nvidia".into(),
                    name: "Primary NVIDIA".into(),
                    id: "auto".into(),
                    default: true,
                    integrated: false,
                    compute_cap: Some("8.9".into()),
                    cuda_index: Some(0),
                    trt_builder_pack: Some("trt-sm89".into()),
                },
                Gpu {
                    index: 0,
                    vendor: "intel".into(),
                    name: "Fallback DXGI".into(),
                    id: "dxgi0".into(),
                    default: false,
                    integrated: true,
                    compute_cap: None,
                    cuda_index: None,
                    trt_builder_pack: None,
                },
            ],
            encoders: vec![],
            error: None,
        };
        if let Some(t) = sample(&hw, "auto") {
            assert!(t.vram_total_bytes > 0);
        }
        if let Some(d) = sample(&hw, "dxgi0") {
            assert!(d.vram_total_bytes > 0);
        }
    }
}
