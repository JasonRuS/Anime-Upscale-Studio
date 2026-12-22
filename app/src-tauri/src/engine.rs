//! Builds what aji_encode is run with: the per-job conf (INI), the argument
//! list and the --vquality string, and checks a job before it starts.
//!
//! Engine facts (animejanai-inference):
//! - --vquality is split on whitespace with no quote support, so values must
//!   not contain spaces; `-b:v` becomes key `b`; aji adds the profile itself.
//! - 4:4:4 needs a software encoder and is refused on DirectML and Vulkan.
//! - --final-resize-height and --final-resize-factor are exclusive.
//! - aji sets max_interleave_delta=0 itself; we never pass it.
//! - Native GPU kernels (`[global] native=yes|off`) execute SPANF3, Compact,
//!   TemporalFix and RIFE directly without waiting for TensorRT compilation.
//! - Held-frame reuse is enabled by default on upscale chains (`--no-reuse-held-frames`
//!   disables it; `--reuse-held-frames-rife` enables it on RIFE without TemporalFix).
//! - RIFE supports fractional factors >= 1 (`factor_numerator / factor_denominator`,
//!   e.g. `5/2` for 23.976 -> 59.94 fps) and `rife_scene_detect_enhanced`.
//! - A chain with 0x0 bounds and 0 fps bounds is active for every input, so the
//!   "no chain active ... passthrough" case cannot happen with our conf; the
//!   runner still treats that log line as a failure.

use crate::hw::Hardware;
use crate::models;
use crate::portable::PortablePaths;
use crate::probe::MediaInfo;
use crate::settings::{AppSettings, RenderSettings};
use crate::sizecalc::{self, Chain, StepIn};
use serde::Serialize;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// VideoJaNai's default and aji's DEFAULT_TRT_ENGINE_SETTINGS: one static
/// engine per input size (optShapes at the actual video size).
pub const TRT_ENGINE_SETTINGS: &str =
    "--builderOptimizationLevel=5 --optShapes=input:%video_resolution% --skipInference";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlanTarget {
    Source,
    Trim,
    Models,
    Frames,
    Encoder,
    Color,
    Container,
    Quality,
    Destination,
    Components,
    Backend,
}

#[derive(Debug, Clone, Serialize)]
pub struct PlanIssue {
    pub target: PlanTarget,
    pub blocking: bool,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub backend: String,
    pub backend_label: String,
    pub device_arg: Option<String>,
    pub native_kernels: bool,
    pub native_fp8: bool,
    /// "upscale" | "rife" | "off_temporal" | "off_rife" | "off_vsdrba" | "off_user" | "off_no_upscale"
    pub held_frames_mode: String,
    pub chain: Chain,
    pub model_files: Vec<String>,
    pub needs_remux: bool,
    pub rife_skipped_high_fps: bool,
    pub est_video_kbps: Option<u32>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub issues: Vec<PlanIssue>,
    pub out_fps_num: i64,
    pub out_fps_den: i64,
}

pub fn is_hdr_media(media: &MediaInfo) -> bool {
    media
        .video
        .as_ref()
        .and_then(|v| v.color_transfer.as_deref())
        .is_some_and(|ct| matches!(ct, "smpte2084" | "arib-std-b67"))
}

/// Coalesces and clamps all active trim segments `(start_sec, end_sec)` when `r.trim_enabled` is true.
pub fn effective_trim_segments(r: &RenderSettings, full_dur_s: f64) -> Vec<(f64, f64)> {
    if !r.trim_enabled {
        return Vec::new();
    }
    let cap = if full_dur_s > 0.1 { full_dur_s } else { 86_400.0 };
    let mut raw: Vec<(f64, f64)> = Vec::new();
    let s0 = r.trim_start_sec.max(0.0).min(cap);
    let e0 = if r.trim_end_sec > 0.0 {
        r.trim_end_sec.min(cap)
    } else {
        cap
    };
    if (s0 > 0.0 || r.trim_end_sec > 0.0 || r.multi_trim_ranges.is_empty()) && e0 > s0 + 0.1 {
        raw.push((s0, e0));
    }
    for z in &r.multi_trim_ranges {
        let zs = z.start_sec.max(0.0).min(cap);
        let ze = if z.end_sec > 0.0 { z.end_sec.min(cap) } else { cap };
        if ze > zs + 0.1 {
            raw.push((zs, ze));
        }
    }
    raw
}

pub fn effective_duration_ms(r: &RenderSettings, media: &MediaInfo) -> Option<u64> {
    let full_ms = media.duration_ms?;
    if !r.trim_enabled {
        return Some(full_ms);
    }
    let full_s = full_ms as f64 / 1000.0;
    let segs = effective_trim_segments(r, full_s);
    if segs.is_empty() {
        return Some(100);
    }
    let sum_s: f64 = segs.into_iter().map(|(a, b)| (b - a).max(0.0)).sum();
    Some((sum_s.max(0.1) * 1000.0).round() as u64)
}

/// Collects, sorts, and coalesces all RIFE exclusion intervals `(start_sec, end_sec)` for `media`,
/// combining manual zone(s) and per-episode auto-detected `OP` / `ED` / `Preview` MKV chapters.
pub fn effective_rife_exclude_zones(r: &RenderSettings, media: &MediaInfo) -> Vec<(f64, f64)> {
    let mut raw: Vec<(f64, f64)> = Vec::new();
    if r.rife.exclude_enabled {
        if r.rife.exclude_end_sec > r.rife.exclude_start_sec + 0.5 {
            raw.push((r.rife.exclude_start_sec.max(0.0), r.rife.exclude_end_sec));
        }
        for z in &r.rife.exclude_zones {
            if z.end_sec > z.start_sec + 0.5 {
                raw.push((z.start_sec.max(0.0), z.end_sec));
            }
        }
    }
    if r.rife.auto_exclude_chapters {
        for (s0, s1, _) in crate::probe::detect_oped_chapters(&media.chapters_list) {
            if s1 > s0 + 0.5 {
                raw.push((s0.max(0.0), s1));
            }
        }
    }
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(raw.len());
    for (s, e) in raw {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 + 0.25 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

pub fn project_interpolation_zones(zones: &[(f64, f64)], segments: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let mut time = 0.0;
    let mut projected = Vec::new();
    for &(start, end) in segments {
        for &(from, until) in zones {
            let a = start.max(from);
            let b = end.min(until);
            if b > a {
                projected.push((time + a - start, time + b - start));
            }
        }
        time += end - start;
    }
    projected
}

/// Returns `(rife_active_for_this_file, skipped_due_to_high_fps)`.
pub fn rife_active_for_media(r: &RenderSettings, media: &MediaInfo) -> (bool, bool) {
    if !r.rife.enabled || media.is_image {
        return (false, false);
    }
    if r.rife.skip_high_fps {
        if let Some(v) = &media.video {
            let (in_n, in_d) = if r.deinterlace == "ivtc" {
                (v.fps_num * 4, v.fps_den.max(1) * 5)
            } else {
                (v.fps_num, v.fps_den.max(1))
            };
            let src_fps = in_n as f64 / in_d as f64;
            if src_fps >= 49.5 {
                return (false, true);
            }
        }
    }
    (true, false)
}

pub fn uses_external_interpolation(r: &RenderSettings) -> bool {
    r.rife.engine == "vsdrba"
}

pub fn interpolation_name(r: &RenderSettings) -> &'static str {
    match r.rife.engine.as_str() {
        "vsdrba" => "VS-DRBA",
        _ => "RIFE",
    }
}

pub fn reuse_held_during_rife(r: &RenderSettings) -> bool {
    !uses_external_interpolation(r) && !r.temporal.enabled &&
        (r.rife.preserve_rhythm || (r.rife.reuse_held_in_rife && (r.reuse_held_frames || !r.upscale_enabled)))
}

/// Even-aligned crop rectangle `(w, h, x, y)` clamped to source frame `(sw, sh)`.
pub fn effective_crop_rect(r: &RenderSettings, sw: i64, sh: i64) -> Option<(i64, i64, i64, i64)> {
    if !r.crop.enabled || r.crop.w < 16 || r.crop.h < 16 {
        return None;
    }
    if sw <= 0 || sh <= 0 {
        return Some((r.crop.w & !1, r.crop.h & !1, r.crop.x.max(0) & !1, r.crop.y.max(0) & !1));
    }
    let x = (r.crop.x.max(0) & !1).min((sw - 16).max(0) & !1);
    let y = (r.crop.y.max(0) & !1).min((sh - 16).max(0) & !1);
    let w = (r.crop.w & !1).min((sw - x) & !1).max(16);
    let h = (r.crop.h & !1).min((sh - y) & !1).max(16);
    if w == sw && h == sh && x == 0 && y == 0 {
        return None;
    }
    Some((w, h, x, y))
}

/// True when `aji_encode` must emit lossless `ffv1` so FFmpeg performs post-filtering
/// (`deband`, `grain`) or encodes with a codec outside `aji_encode`'s built-in set
/// (`libsvtav1`, `prores_ks`, `dnxhd`, or static `.png`/`.webp` image output).
pub fn needs_ffv1_intermediate(r: &RenderSettings, media: &MediaInfo) -> bool {
    let descale_credit_mask = !media.is_image
        && r.protect_1080p_credits
        && media
            .video
            .as_ref()
            .is_some_and(|v| crate::wave5::effective_descaling_dims(r.descaling_height, v.width, v.height).is_some());
    media.is_image
        || r.internal_force_ffv1
        || (r.restore.enabled && r.restore.reconstruct_text)
        || descale_credit_mask
        || r.mastering.deband
        || r.mastering.grain_strength > 0
        || crate::lut::has_active_color_grade(&r.mastering)
        || matches!(r.container.as_str(), "seq_png" | "seq_webp")
        || matches!(r.encode.encoder.as_str(), "libsvtav1" | "prores_ks" | "dnxhd")
}

pub fn compute_target_video_kbps(r: &RenderSettings, media: &MediaInfo) -> Option<u32> {
    if r.encode.rate_mode != "target_size" || r.encode.encoder == "ffv1" {
        return None;
    }
    let dur_s = (effective_duration_ms(r, media).unwrap_or(60_000) as f64 / 1000.0).max(1.0);
    let est_audio_kbps = media.audio_bitrate_kbps as f64;
    let total_kbits = (r.encode.target_size_mb.max(1) as f64) * 8192.0 * 0.95;
    let vid_kbps = ((total_kbits - est_audio_kbps * dur_s) / dur_s).round() as i64;
    Some(vid_kbps.clamp(120, 500_000) as u32)
}

pub fn hdr10_x265_params(r: &RenderSettings, media: &MediaInfo) -> Option<String> {
    if r.color_mode != "preserve" || r.encode.encoder != "libx265" || !r.encode.pix_fmt.ends_with("10") {
        return None;
    }
    let v = media.video.as_ref()?;
    if v.color_transfer.as_deref() != Some("smpte2084") {
        return None;
    }
    let mut parts = vec![
        "hdr10-opt=1".to_string(),
        "repeat-headers=1".to_string(),
        "colorprim=bt2020".to_string(),
        "transfer=smpte2084".to_string(),
        "colormatrix=bt2020nc".to_string(),
    ];
    if let Some(md) = &v.mastering_display {
        parts.push(format!("master-display={md}"));
    }
    if let Some(cll) = &v.max_cll {
        parts.push(format!("max-cll={cll}"));
    }
    Some(parts.join(":"))
}

fn dir_has_files(dir: &Path) -> bool {
    dir.is_dir() && std::fs::read_dir(dir).map(|mut d| d.next().is_some()).unwrap_or(false)
}

fn real_luid(id: &str) -> Option<String> {
    if id.is_empty() || id == "auto" || id.parse::<u32>().map(|v| v < 16).unwrap_or(false) {
        None
    } else {
        Some(id.to_string())
    }
}

fn trt_ready(
    paths: &PortablePaths,
    hw: &Hardware,
    native_kernels: bool,
    target_gpu: Option<&crate::hw::Gpu>,
) -> Option<(u32, Option<String>)> {
    if !paths.engine.join("aji_trt.dll").is_file() || !paths.pack_dir("trt-runtime").join("nvinfer_11.dll").is_file() {
        return None;
    }
    let check_gpu = |g: &crate::hw::Gpu| -> Option<(u32, Option<String>)> {
        if g.vendor != "nvidia" {
            return None;
        }
        let cc = g.compute_cap.as_deref()?;
        let major: f32 = cc.parse().ok()?;
        if major < 7.5 {
            return None;
        }
        let pack = crate::hw::sm_pack(cc);
        let builder_ok = dir_has_files(&paths.pack_dir(pack)) || dir_has_files(&paths.pack_dir("trt-ptx"));
        if builder_ok || native_kernels {
            Some((g.cuda_index.unwrap_or(0), real_luid(&g.id)))
        } else {
            None
        }
    };

    if let Some(g) = target_gpu {
        check_gpu(g)
    } else {
        hw.gpus.iter().find_map(check_gpu)
    }
}

fn trtrtx_ready(paths: &PortablePaths, hw: &Hardware, target_gpu: Option<&crate::hw::Gpu>) -> bool {
    paths.engine.join("aji_trtrtx.dll").is_file()
        && dir_has_files(&paths.pack_dir("trtrtx-runtime"))
        && match target_gpu {
            Some(g) => g.vendor == "nvidia",
            None => hw.gpus.iter().any(|g| g.vendor == "nvidia"),
        }
}

fn vulkan_ready(paths: &PortablePaths) -> bool {
    paths.engine.join("aji_vk.dll").is_file() && paths.engine.join("aji_dml.dll").is_file()
}

fn supports_native_cuda(gpu: &crate::hw::Gpu) -> bool {
    gpu.vendor == "nvidia" && gpu.compute_cap.as_deref()
        .and_then(|cc| cc.split('.').next()?.parse::<u32>().ok())
        .is_some_and(|major| major >= 8)
}

#[inline]
fn tr(en: bool, ru: &str, english: &str) -> String {
    if en { english.to_string() } else { ru.to_string() }
}

/// Resolve the backend actually used: (cli value, label, --device value)
pub fn resolve_backend(
    app: &AppSettings,
    paths: &PortablePaths,
    hw: &Hardware,
) -> Result<(String, String, Option<String>), String> {
    let en = crate::settings::is_english(&app.language);
    let selected_gpu = if app.device == "auto" || app.device.is_empty() {
        None
    } else {
        hw.gpus
            .iter()
            .find(|g| g.id == app.device)
            .or_else(|| hw.gpus.iter().find(|g| g.index.to_string() == app.device))
    };

    // CUDA, TensorRT, TensorRT-RTX, and DirectML accept the DXGI LUID `id=`
    // from `--probe-encoders` (never literal "0").
    let device_luid = || -> Option<String> {
        if app.device == "auto" || app.device.is_empty() {
            None
        } else if let Some(g) = selected_gpu {
            real_luid(&g.id)
        } else {
            real_luid(&app.device)
        }
    };

    // Vulkan av_hwdevice_ctx_create uses adapter index (omitted for 0, "1"/"2" for >0).
    let device_vk = || -> Option<String> {
        if app.device == "auto" || app.device.is_empty() {
            None
        } else if let Some(g) = selected_gpu {
            if g.index == 0 { None } else { Some(g.index.to_string()) }
        } else {
            app.device.parse::<u32>().ok().filter(|&i| i > 0 && i < 16).map(|i| i.to_string())
        }
    };

    let cuda_gpu = || {
        if app.device.is_empty() || app.device == "auto" {
            hw.gpus.iter().filter(|gpu| supports_native_cuda(gpu))
                .max_by_key(|gpu| (
                      gpu.compute_cap.as_deref().and_then(|v|v.split_once('.')).and_then(|(a,b)|Some((a.parse::<u32>().ok()?,b.parse::<u32>().ok()?))).unwrap_or_default(),
                      !gpu.integrated, gpu.default, std::cmp::Reverse(gpu.cuda_index.unwrap_or(u32::MAX))
                  ))
        } else {
            selected_gpu.filter(|gpu| supports_native_cuda(gpu))
        }
    };
    let cuda_ready = || paths.engine.join("aji_cuda.dll").is_file();
    let cuda_backend = |gpu: &crate::hw::Gpu| ("cuda".into(), "CUDA".into(), real_luid(&gpu.id));

    match app.backend.as_str() {
        "cuda" => {
            if !cuda_ready() {
                return Err(tr(en,
                    "Обновите движок во вкладке «Компоненты», чтобы использовать CUDA.",
                    "Update the engine in Components to use CUDA.",
                ));
            }
            cuda_gpu().map(cuda_backend).ok_or_else(|| tr(en,
                    "Для нативного CUDA выберите NVIDIA RTX 30 или новее.",
                    "Select an NVIDIA RTX 30 series or newer GPU for native CUDA.",
            ))
        }
        "tensorrt" => {
            if selected_gpu.is_some_and(|g| g.vendor != "nvidia") {
                return Err(tr(
                    en,
                    "Выбрана видеокарта не NVIDIA: для неё переключите бэкенд на «Авто», «Vulkan» или «DirectML».",
                    "A non-NVIDIA GPU is selected: switch Backend to Auto, Vulkan, or DirectML.",
                ));
            }
            match trt_ready(paths, hw, app.native_kernels, selected_gpu) {
                Some(_) => Ok(("tensorrt".into(), "TensorRT".into(), device_luid())),
                None => {
                    if paths.pack_dir("trt-runtime").join("nvinfer_11.dll").is_file() && !app.native_kernels {
                        Err(tr(
                            en,
                            "Для работы TensorRT с выключенными Native GPU-ядрами установите пакет TensorRT Builder под вашу видеокарту на вкладке «Компоненты».",
                            "Install the matching TensorRT Builder pack in Components to run TensorRT with Native GPU Kernels disabled.",
                        ))
                    } else {
                        Err(tr(
                            en,
                            "TensorRT недоступен: нужна видеокарта NVIDIA (RTX 20 и новее) и установленный компонент NVIDIA TensorRT Runtime.",
                            "TensorRT unavailable: requires an NVIDIA RTX GPU and the NVIDIA TensorRT + CUDA Runtime pack.",
                        ))
                    }
                }
            }
        }
        "tensorrt-rtx" => {
            if selected_gpu.is_some_and(|g| g.vendor != "nvidia") {
                return Err(tr(
                    en,
                    "Выбрана видеокарта не NVIDIA: бэкенд TensorRT-RTX работает только на картах NVIDIA RTX.",
                    "A non-NVIDIA GPU is selected: TensorRT-RTX only supports NVIDIA RTX GPUs.",
                ));
            }
            if trtrtx_ready(paths, hw, selected_gpu) {
                Ok(("tensorrt-rtx".into(), "TensorRT-RTX".into(), device_luid()))
            } else {
                Err(tr(
                    en,
                    "TensorRT-RTX недоступен: установите компонент NVIDIA TensorRT-RTX Runtime (при запуске или на вкладке «Компоненты»).",
                    "TensorRT-RTX unavailable: install the NVIDIA TensorRT-RTX Runtime pack (in the startup prompt or Components tab).",
                ))
            }
        }
        "vulkan" => {
            if vulkan_ready(paths) {
                Ok(("vulkan".into(), "Vulkan".into(), device_vk()))
            } else {
                Err(tr(
                    en,
                    "Бэкенд Vulkan (aji_vk.dll) не найден: обновите или переустановите движок на вкладке «Компоненты».",
                    "Vulkan backend (aji_vk.dll) not found: reinstall or update the engine in the Components tab.",
                ))
            }
        }
        "directml" => Ok(("directml".into(), "DirectML".into(), device_luid())),
        _ => {
            if app.native_kernels && cuda_ready() {
                if let Some(gpu) = cuda_gpu() {
                    return Ok(cuda_backend(gpu));
                }
            }
            if let Some((cuda_idx, auto_luid)) = trt_ready(paths, hw, app.native_kernels, selected_gpu) {
                let dev = device_luid().or_else(|| if cuda_idx == 0 { None } else { auto_luid });
                Ok(("tensorrt".into(), "TensorRT".into(), dev))
            } else {
                Ok(("directml".into(), "DirectML".into(), device_luid()))
            }
        }
    }
}

/// Model ids of the chain for this file (auto model replaces the first step).
/// Empty when neural upscaling is disabled (`!r.upscale_enabled`).
pub fn effective_chain(r: &RenderSettings, media: &MediaInfo) -> Vec<crate::settings::ChainStep> {
    if !r.upscale_enabled {
        return Vec::new();
    }
    let mut chain = r.chain.clone();
    if chain.is_empty() {
        chain.push(Default::default());
    }
    if r.auto_model {
        let raw_h = media.video.as_ref().map(|v| v.height).unwrap_or(1080);
        let raw_w = media.video.as_ref().map(|v| v.width).unwrap_or(1920);
        let eff_h = crate::wave5::effective_descaling_dims(r.descaling_height, raw_w, raw_h)
            .map(|(_, dh)| dh)
            .unwrap_or(raw_h);
        chain[0].model = models::default_for_height(eff_h).to_string();
    }
    chain
}

pub(crate) fn video_container_supported(container: &str, encoder: &str) -> bool {
    !matches!((container, encoder), ("mp4", "ffv1" | "prores_ks" | "dnxhd") | ("mov", "ffv1" | "libsvtav1"))
}

pub fn plan(
    r: &RenderSettings,
    app: &AppSettings,
    media: &MediaInfo,
    paths: &PortablePaths,
    hw: &Hardware,
) -> Plan {
    build_plan(r, app, media, paths, hw, true)
}

pub(crate) fn plan_preview(
    r: &RenderSettings,
    app: &AppSettings,
    media: &MediaInfo,
    paths: &PortablePaths,
    hw: &Hardware,
) -> Plan {
    build_plan(r, app, media, paths, hw, false)
}

fn build_plan(
    r: &RenderSettings,
    app: &AppSettings,
    media: &MediaInfo,
    paths: &PortablePaths,
    hw: &Hardware,
    preserve_source_tracks: bool,
) -> Plan {
    let en = crate::settings::is_english(&app.language);
    let mut issues = Vec::new();
    let mut report = |target, blocking, message| issues.push(PlanIssue { target, blocking, message });

    if !paths.aji_exe().is_file() {
        report(PlanTarget::Components, true, tr(
            en,
            "Движок обработки не установлен (вкладка «Компоненты»).",
            "Upscaling engine is not installed (open the Components tab).",
        ));
    }
    let chain_steps = effective_chain(r, media);
    let (mut backend, mut backend_label, device_arg) = match resolve_backend(app, paths, hw) {
        Ok(b) => b,
        Err(e) => {
            report(PlanTarget::Backend, true, e);
            ("directml".into(), "DirectML".into(), None)
        }
    };
    let uses_cugan = chain_steps.iter().any(|step| matches!(
        step.model.as_str(), "cugan-conservative" | "cugan-denoise1"
    ));
    // Both TensorRT backends run supported kernels natively when native=yes.
    // Pin the GPU that CUDA picked, including when multiple adapters exist.
    if backend == "cuda" && r.upscale_enabled && !chain_steps.is_empty() {
        let gpu = device_arg.as_ref().and_then(|id| hw.gpus.iter().find(|g| &g.id == id));
        let rtx = trtrtx_ready(paths, hw, gpu);
        let trt = trt_ready(paths, hw, false, gpu).is_some();
        let fallback = match app.cuda_fallback.as_str() {
            "tensorrt-rtx" if rtx => Some(("tensorrt-rtx", "TensorRT-RTX")),
            "tensorrt" if trt => Some(("tensorrt", "TensorRT")),
            "tensorrt" | "tensorrt-rtx" => {
                report(PlanTarget::Backend, true, tr(en,
                    "Резервный движок недоступен. Выберите «Авто» или установите TensorRT-RTX либо TensorRT с Builder для вашей карты.",
                    "Fallback unavailable. Select Auto or install TensorRT-RTX or TensorRT with the matching Builder."));
                None
            }
            "disabled" => None,
            _ if rtx => Some(("tensorrt-rtx", "TensorRT-RTX")),
            _ if trt => Some(("tensorrt", "TensorRT")),
            _ => None,
        };
        if let Some((id, name)) = fallback {
            backend = id.into();
            backend_label = format!("CUDA + {name}");
        }
    }
    if app.backend == "auto" && backend == "cuda" && uses_cugan && app.cuda_fallback == "auto" {
        backend = "directml".into();
        backend_label = "DirectML".into();
        report(PlanTarget::Backend, false, tr(en,
            "Для Real-CUGAN автоматически выбран DirectML.",
            "DirectML was selected automatically for Real-CUGAN.",
        ));
    }

    let v = media.video.clone();
    if v.is_none() {
        report(PlanTarget::Source, true, tr(en, "В файле нет видеопотока.", "File contains no video stream."));
    }
    let (raw_sw, raw_sh) = v.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
    let (sw, sh) = effective_crop_rect(r, raw_sw, raw_sh)
        .map(|(cw, ch, _, _)| (cw, ch))
        .unwrap_or((raw_sw, raw_sh));
    let sar_opt = v.as_ref().and_then(|v| v.sar.as_deref());
    let (calc_sw, calc_sh) = if r.square_pixels == "before" {
        sizecalc::apply_sar(sw, sh, sar_opt)
    } else {
        (sw, sh)
    };
    let (desc_sw, desc_sh) = if !media.is_image {
        crate::wave5::effective_descaling_dims(r.descaling_height, calc_sw, calc_sh)
            .unwrap_or((calc_sw, calc_sh))
    } else {
        (calc_sw, calc_sh)
    };

    if !media.is_image && r.trim_enabled {
        let s_sec = r.trim_start_sec.max(0.0);
        let e_sec = r.trim_end_sec.max(0.0);
        if e_sec > 0.0 && e_sec <= s_sec + 0.1 {
            report(PlanTarget::Trim, true, tr(
                en,
                "Конец вырезаемого фрагмента должен быть позже его начала.",
                "Trim end timestamp must be greater than trim start timestamp.",
            ));
        }
        if let Some(dur_ms) = media.duration_ms {
            let dur_s = dur_ms as f64 / 1000.0;
            if dur_s > 0.2 && s_sec >= dur_s - 0.1 {
                report(PlanTarget::Trim, true, tr(
                    en,
                    "Начало вырезаемого фрагмента выходит за пределы длительности видео.",
                    "Trim start timestamp exceeds video duration.",
                ));
            }
        }
    }

    if media.is_image && !r.upscale_enabled {
        report(PlanTarget::Models, true, tr(
            en,
            "Для апскейла изображений и манги включите нейросетевой апскейл в шаге 02.",
            "Enable neural upscaling in Step 02 when processing static images or manga.",
        ));
    } else if !r.upscale_enabled && !r.rife.enabled && !r.temporal.enabled {
        report(PlanTarget::Models, true, tr(
            en,
            "Включите масштабирование, интерполяцию кадров или Temporal Fix на шаге «Изображение».",
            "Enable upscaling, frame interpolation, or Temporal Fix in the Image step.",
        ));
    }

    let mut steps = Vec::new();
    let mut model_files = Vec::new();
    for (i, st) in chain_steps.iter().enumerate() {
        if backend == "vulkan" && matches!(st.model.as_str(), "cugan-conservative" | "cugan-denoise1") {
            report(PlanTarget::Backend, true, tr(
                en,
                "Эта сборка движка не выполняет Real-CUGAN на Vulkan. Выберите DirectML.",
                "This engine build cannot run Real-CUGAN on Vulkan. Select DirectML.",
            ));
        }
        match models::resolve_model(&st.model, &paths.models) {
            Some((file, scale, kind)) if kind == "upscale" => {
                if !paths.models.join(format!("{file}.onnx")).is_file() {
                    let target = if matches!(st.model.as_str(), "cugan-conservative" | "cugan-denoise1" | "realesrgan-anime-6b"
                        | "hd-ultracompact" | "hd-superultracompact") {
                        PlanTarget::Components
                    } else {
                        PlanTarget::Models
                    };
                    report(target, true, if en {
                        format!("Model file {file}.onnx was not found in data/models.")
                    } else {
                        format!("Файл модели {file}.onnx не найден в data/models.")
                    });
                }
                model_files.push(file);
                let height = if st.resize_mode == "height" { st.resize_height as f64 } else { 0.0 };
                let pct = if st.resize_mode == "height" { 100.0 } else { st.resize_pct.clamp(10, 200) as f64 };
                steps.push(StepIn { scale, factor_pct: pct, height });
            }
            _ => report(PlanTarget::Models, true, if en {
                format!("Unknown model in step {}.", i + 1)
            } else {
                format!("Неизвестная модель в шаге {}.", i + 1)
            }),
        }
    }
    let mut chain = sizecalc::compute(desc_sw, desc_sh, &steps, &r.final_size);
    chain.source_w = sw;
    chain.source_h = sh;
    if r.square_pixels == "after" && sizecalc::parse_sar(sar_opt).is_some() {
        let (aw, ah) = sizecalc::apply_sar(chain.final_w, chain.final_h, sar_opt);
        chain.final_w = aw;
        chain.final_h = ah;
    }
    if chain.final_upscales {
        report(PlanTarget::Models, false, if !r.upscale_enabled {
            if en {
                format!(
                    "Target size {}×{} exceeds source frame {}×{}: scaling uses Spline36 instead of a neural upscaler.",
                    chain.final_w, chain.final_h, chain.model_w, chain.model_h
                )
            } else {
                format!(
                    "Итоговый размер {}×{} больше исходного кадра {}×{}: масштабирование будет обычным (Spline36), не нейросетевым.",
                    chain.final_w, chain.final_h, chain.model_w, chain.model_h
                )
            }
        } else if en {
            format!(
                "Target size {}×{} exceeds model output {}×{}: the final step uses conventional scaling instead of neural upscaling.",
                chain.final_w, chain.final_h, chain.model_w, chain.model_h
            )
        } else {
            format!(
                "Итоговый размер {}×{} больше результата модели {}×{}: последний шаг будет обычным масштабированием, не нейросетевым.",
                chain.final_w, chain.final_h, chain.model_w, chain.model_h
            )
        });
    }
    let max_dim = if media.is_image { 16383 } else { 8192 };
    if chain.final_w > max_dim || chain.final_h > max_dim {
        report(PlanTarget::Models, true, if en {
            format!(
                "Target size {}×{} exceeds the {max_dim}px encoder limit.",
                chain.final_w, chain.final_h
            )
        } else {
            format!(
                "Итоговый размер {}×{} превышает допустимый предел {max_dim} пикс.",
                chain.final_w, chain.final_h
            )
        });
    }

    // Frames
    let (mut fnum, mut fden) = v.as_ref().map(|v| (v.fps_num, v.fps_den)).unwrap_or((0, 1));
    if r.deinterlace == "ivtc" {
        fnum *= 4;
        fden *= 5;
    }
    let (rife_eff_active, rife_skipped_high_fps) = rife_active_for_media(r, media);
    if rife_skipped_high_fps {
        report(PlanTarget::Frames, false, tr(
            en,
            "Интерполяция автоматически пропущена для этого файла: частота кадров источника уже ≥ 50 кадр/с.",
            "Interpolation skipped automatically for this file: source frame rate is already ≥ 50 fps.",
        ));
    }
    let external_active = rife_eff_active && uses_external_interpolation(r);
    let (rnum, rden) = rife_fraction(&r.rife);
    if rife_eff_active {
        if external_active {
            if !crate::vsdrba::is_installed(paths) {
                let name = interpolation_name(r);
                report(PlanTarget::Components, true, if en {
                    format!("Install {name} in the Components tab to use this interpolation engine.")
                } else {
                    format!("Установите {name} во вкладке «Компоненты», чтобы использовать этот движок интерполяции.")
                });
            }
            if let Some(v) = &v {
                if v.vfr {
                    report(PlanTarget::Frames, true, tr(
                        en,
                        "Для VS-DRBA нужна постоянная частота кадров (CFR). Для VFR используйте встроенный RIFE.",
                        "VS-DRBA requires a constant frame rate. Use built-in RIFE for VFR sources.",
                    ));
                }
            }
            if rnum <= rden || rnum > rden * 8 {
                report(PlanTarget::Frames, true, tr(
                    en,
                    "Множитель интерполяции должен быть строго больше 1× и не более 8× (например ×2, ×2,5 = 5/2 или ×3).",
                    "Interpolation multiplier must be strictly above 1× and at most 8× (for example ×2, ×2.5 = 5/2, or ×3).",
                ));
            }
        } else {
            match models::rife_file(&r.rife.model) {
                None => report(PlanTarget::Frames, true, tr(en, "Неизвестная модель RIFE.", "Unknown RIFE model.")),
                Some(file) => {
                    if !paths.rife_models.join(format!("{file}.onnx")).is_file() {
                        report(PlanTarget::Frames, true, if en {
                            format!("File {file}.onnx was not found in data/models/rife.")
                        } else {
                            format!("Файл {file}.onnx не найден в data/models/rife.")
                        });
                    }
                }
            }
            if rnum <= rden || rnum > rden * 8 {
                report(PlanTarget::Frames, true, tr(
                    en,
                    "Множитель интерполяции RIFE должен быть строго больше 1× и не более 8× (например ×2, ×2,5 = 5/2 или ×3).",
                    "RIFE multiplier must be strictly above 1× and at most 8× (for example ×2, ×2.5 = 5/2, or ×3).",
                ));
            }
        }
        fnum *= rnum as i64;
        fden *= rden as i64;
        if !external_active {
            if let Some(v) = &v {
                if v.vfr {
                    report(PlanTarget::Frames, false, tr(
                        en,
                        "Источник с переменной частотой кадров (VFR): RIFE рассчитывает промежуточные кадры между соседними, длинные паузы будут сглажены неравномерно. Для VFR лучше выключить RIFE.",
                        "Variable frame rate (VFR) source detected: RIFE interpolates evenly between neighboring frames, which may smooth long holds unevenly. Disabling RIFE is recommended for VFR.",
                    ));
                }
            }
        }
        if r.rife.exclude_enabled && r.rife.exclude_zones.is_empty() && !r.rife.auto_exclude_chapters
            && r.rife.exclude_end_sec <= r.rife.exclude_start_sec + 0.5 {
                report(PlanTarget::Frames, true, tr(
                    en,
                    "Зона исключения: укажите конец участка минимум на 0,5 с больше начала.",
                    "Exclusion zone: end timestamp must exceed start timestamp by at least 0.5 s.",
                ));
        }
        if r.rife.preserve_rhythm && !external_active && r.temporal.enabled {
            report(PlanTarget::Frames, false, tr(
                en,
                "С Temporal Fix RIFE сохраняет склейки, а обработка повторов зависит от цепочки.",
                "With Temporal Fix, RIFE preserves cuts and handling of repeated frames depends on the chain.",
            ));
        }
    }
    if r.mastering.color_profile == "custom_cube" && !r.mastering.lut_path.trim().is_empty() {
        let lp = Path::new(r.mastering.lut_path.trim());
        if !lp.is_file() {
            report(PlanTarget::Frames, true, if en {
                format!("3D LUT (.cube) file was not found: {}", r.mastering.lut_path)
            } else {
                format!("Файл 3D LUT (.cube) не найден: {}", r.mastering.lut_path)
            });
        }
    }
    if r.temporal.enabled {
        match models::by_id(&r.temporal.model) {
            Some((file, _, "temporal")) => {
                if !paths.models.join(format!("{file}.onnx")).is_file() {
                    report(PlanTarget::Frames, true, if en {
                        format!("File {file}.onnx was not found in data/models.")
                    } else {
                        format!("Файл {file}.onnx не найден в data/models.")
                    });
                }
            }
            _ => report(PlanTarget::Frames, true, tr(en, "Неизвестная модель Temporal Fix.", "Unknown Temporal Fix model.")),
        }
    }
    if let Some(v) = &v {
        if v.interlaced && r.deinterlace == "off" {
            report(PlanTarget::Frames, false, tr(
                en,
                "Источник чересстрочный: включите деинтерлейсинг, иначе на движении останутся «гребёнки».",
                "Interlaced source detected: enable deinterlacing to avoid combing artifacts on motion.",
            ));
        }
        if matches!(v.color_transfer.as_deref(), Some("smpte2084" | "arib-std-b67"))
            && r.color_mode != "tonemap_sdr"
            && !r.encode.pix_fmt.ends_with("10")
        {
            report(PlanTarget::Frames, false, tr(
                en,
                "Источник в HDR (PQ/HLG), но выбран 8-битный формат кадра: переключите глубину цвета на 10 бит или включите Tone Mapping HDR → SDR.",
                "HDR (PQ/HLG) source with 8-bit pixel format selected: switch bit depth to 10-bit or enable HDR → SDR Tone Mapping.",
            ));
        }
    }
    let g = gcd(fnum, fden).max(1);
    fnum /= g;
    fden /= g;

    // Native kernels, FP8 precision (RTX 40 / RTX 50 SM >= 8.9), & Held-Frame Reuse transparency
    let native_kernels = backend == "cuda" || ((app.backend == "cuda" || app.native_kernels) && backend != "directml");
    let fp8_hw_ok = supports_fp8(hw, device_arg.as_deref());
    let native_fp8 = r.upscale_enabled
        && native_kernels
        && app.native_fp8
        && matches!(backend.as_str(), "cuda" | "tensorrt" | "tensorrt-rtx")
        && fp8_hw_ok;
    let held_frames_mode = if rife_eff_active && reuse_held_during_rife(r) {
        "rife".into()
    } else if !r.reuse_held_frames {
        "off_user".into()
    } else if r.temporal.enabled {
        "off_temporal".into()
    } else if external_active {
        "off_vsdrba".into()
    } else if rife_eff_active {
        "off_rife".into()
    } else if !r.upscale_enabled {
        "off_no_upscale".into()
    } else {
        "upscale".into()
    };

    // Encoder compatibility (skipped for static PNG/WebP image export)
    let e = &r.encode;
    if !media.is_image {
        let enc = hw.encoders.iter().find(|x| x.name == e.encoder);
        match enc {
            None => report(PlanTarget::Encoder, true, if en {
                format!("Encoder {} is not available on this PC.", e.encoder)
            } else {
                format!("Кодер {} недоступен на этом компьютере.", e.encoder)
            }),
            Some(enc) => {
                let is444 = e.pix_fmt.starts_with("yuv444");
                let is10 = e.pix_fmt.ends_with("10");
                if is444 && !enc.yuv444 {
                    report(PlanTarget::Color, true, tr(
                        en,
                        "Субдискретизацию 4:4:4 поддерживают только x265, x264, ProRes 4444, DNxHR 444 и FFV1 (аппаратные кодеры и SVT-AV1 кодируют 4:2:0).",
                        "4:4:4 chroma is supported by x265, x264, ProRes 4444, DNxHR 444, and FFV1 only (hardware encoders and SVT-AV1 use 4:2:0).",
                    ));
                }
                if is444 && (backend == "directml" || backend == "vulkan") {
                    report(PlanTarget::Color, true, tr(
                        en,
                        "DirectML и Vulkan не выдают 4:4:4: выберите 4:2:0 или бэкенд TensorRT.",
                        "DirectML and Vulkan do not output 4:4:4: choose 4:2:0 or switch to TensorRT.",
                    ));
                }
                if is10 && !enc.bit10 {
                    report(PlanTarget::Color, true, if en {
                        format!("{} does not support 10-bit encoding on this PC: choose 8-bit.", e.encoder)
                    } else {
                        format!("{} не кодирует 10 бит на этом компьютере: выберите 8 бит.", e.encoder)
                    });
                }
                if !is10 && !enc.bit8 {
                    report(PlanTarget::Color, true, if en {
                        format!("{} does not support 8-bit encoding (select 10-bit).", e.encoder)
                    } else {
                        format!("{} не кодирует 8 бит (выберите глубину цвета 10 бит).", e.encoder)
                    });
                }
                if r.container == "mp4" && !video_container_supported(&r.container, &e.encoder) {
                    report(PlanTarget::Container, true, tr(
                        en,
                        "Для FFV1, ProRes и DNxHR проверьте контейнер MKV. Для ProRes и DNxHR также доступен MOV.",
                        "Try MKV for FFV1, ProRes, or DNxHR. MOV also supports ProRes and DNxHR.",
                    ));
                }
                if r.container == "mov" && !video_container_supported(&r.container, &e.encoder) {
                    report(PlanTarget::Container, true, tr(
                        en,
                        "Для FFV1 и SVT-AV1 выберите контейнер MKV.",
                        "Select MKV container for FFV1 or SVT-AV1.",
                    ));
                }
            }
        }
    }

    if preserve_source_tracks {
        for (target, message) in crate::passthrough::plan_problems(r, media, en) {
            report(target, true, message);
        }
    }

    let est_video_kbps = if media.is_image { None } else { compute_target_video_kbps(r, media) };
    if let Some(vkbps) = est_video_kbps {
        if vkbps < 350 {
            report(PlanTarget::Quality, false, if en {
                format!(
                    "Target size {} MB leaves only ~{} kbps for video over this duration; visual quality may suffer.",
                    r.encode.target_size_mb, vkbps
                )
            } else {
                format!(
                    "Целевой размер {} МБ оставляет лишь ~{} кбит/с на видео для такой длительности: возможна заметная потеря качества.",
                    r.encode.target_size_mb, vkbps
                )
            });
        }
    }

    let needs_remux = crate::passthrough::is_video_export(r, media)
        || matches!(r.container.as_str(), "seq_png" | "seq_webp");

    let (blocking, advisory): (Vec<_>, Vec<_>) = issues.iter().partition(|issue| issue.blocking);
    let errors = blocking.into_iter().map(|issue| issue.message.clone()).collect();
    let warnings = advisory.into_iter().map(|issue| issue.message.clone()).collect();
    Plan {
        backend,
        backend_label,
        device_arg,
        native_kernels,
        native_fp8,
        held_frames_mode,
        chain,
        model_files,
        needs_remux,
        rife_skipped_high_fps,
        est_video_kbps,
        errors,
        warnings,
        issues,
        out_fps_num: fnum,
        out_fps_den: fden,
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

/// Reduced (numerator, denominator) for RIFE factor.
pub fn rife_fraction(rife: &crate::settings::RifeSettings) -> (u32, u32) {
    let n = rife.factor.max(1) as i64;
    let d = rife.factor_den.max(1) as i64;
    let g = gcd(n, d).max(1);
    ((n / g) as u32, (d / g) as u32)
}

/// Human-friendly RIFE factor label, e.g. "2" for 2/1 or "2,5 (5/2)" for 5/2.
pub fn format_rife_factor(rife: &crate::settings::RifeSettings) -> String {
    let (n, d) = rife_fraction(rife);
    if d == 1 {
        format!("{n}")
    } else {
        let val = format!("{:.2}", n as f64 / d as f64)
            .trim_end_matches('0')
            .trim_end_matches('.')
            .replace('.', ",");
        format!("{val} ({n}/{d})")
    }
}

/// The per-job conf, slot 1, one chain active for every size and frame rate.
pub fn conf_ini(r: &RenderSettings, app: &AppSettings, media: &MediaInfo, backend: &str, native_fp8: bool) -> String {
    let mut s = String::new();
    let be = match backend {
        "cuda" => "CUDA",
        "tensorrt" => "TensorRT",
        "tensorrt-rtx" => "TensorRT-RTX",
        "vulkan" => "Vulkan",
        _ => "DirectML",
    };
    let native = backend == "cuda" || ((app.backend == "cuda" || app.native_kernels) && backend != "directml");
    let native_val = if native { "yes" } else { "off" };
    let (rife_eff_active, _) = rife_active_for_media(r, media);
    let held_global = r.reuse_held_frames || (rife_eff_active && reuse_held_during_rife(r));
    let _ = writeln!(
        s,
        "[global]\nconfig_version=2\nbackend={be}\nnative={native_val}\nreuse_held_frames={}\nlogging=yes",
        yn(held_global)
    );
    if backend == "tensorrt" || backend == "tensorrt-rtx" {
        let _ = writeln!(s, "trt_engine_settings={TRT_ENGINE_SETTINGS}");
    }
    let _ = writeln!(s, "\n[slot_1]\nprofile_name=Anime Upscale Studio");
    if native_fp8 {
        let _ = writeln!(s, "native_span_precision=fp8");
    }
    let c = "chain_1";
    let _ = writeln!(s, "{c}_min_resolution=0x0\n{c}_max_resolution=0x0\n{c}_min_fps=0\n{c}_max_fps=0");
    if r.upscale_enabled {
        let steps = effective_chain(r, media);
        for (i, st) in steps.iter().enumerate() {
            let m = i + 1;
            let file = models::resolve_model(&st.model, Path::new(""))
                .map(|x| x.0)
                .unwrap_or_default();
            let _ = writeln!(s, "{c}_model_{m}_name={file}");
            if st.resize_mode == "height" && st.resize_height > 0 {
                let _ = writeln!(s, "{c}_model_{m}_resize_height_before_upscale={}", st.resize_height);
                let _ = writeln!(s, "{c}_model_{m}_resize_factor_before_upscale=100");
            } else {
                let _ = writeln!(s, "{c}_model_{m}_resize_height_before_upscale=0");
                let _ = writeln!(s, "{c}_model_{m}_resize_factor_before_upscale={}", st.resize_pct.clamp(10, 200));
            }
        }
        let _ = writeln!(s, "{c}_upscale=yes");
    } else {
        let _ = writeln!(s, "{c}_upscale=no");
    }
    if r.temporal.enabled && !media.is_image {
        if let Some((file, _, _)) = models::by_id(&r.temporal.model) {
            let _ = writeln!(s, "{c}_temporal_fix_model={file}");
            let _ = writeln!(s, "{c}_temporal_fix_scene_threshold={:.3}", r.temporal.scene_threshold);
            let _ = writeln!(s, "{c}_temporal_fix_before_upscale={}", yn(r.temporal.before_upscale));
        }
    }
    if rife_eff_active && !uses_external_interpolation(r) {
        let (rnum, rden) = rife_fraction(&r.rife);
        let rcode = models::normalize_rife_code(&r.rife.model);
        let _ = writeln!(s, "{c}_rife=yes\n{c}_rife_model={rcode}");
        let _ = writeln!(s, "{c}_rife_factor_numerator={rnum}\n{c}_rife_factor_denominator={rden}");
        let _ = writeln!(s, "{c}_rife_ensemble=no");
        let _ = writeln!(s, "{c}_rife_scene_detect_threshold={:.3}", r.rife.scene_threshold);
        let _ = writeln!(s, "{c}_rife_scene_detect_enhanced={}", yn(r.rife.scene_detect_enhanced || r.rife.preserve_rhythm));
        let _ = writeln!(s, "{c}_rife_before_upscale={}", yn(r.rife.before_upscale));
    } else {
        let _ = writeln!(s, "{c}_rife=no");
    }
    s
}

fn yn(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// Speed presets per encoder family: (value, label)
pub fn presets(encoder: &str, en: bool) -> Vec<(&'static str, &'static str)> {
    if encoder.ends_with("nvenc") {
        if en {
            vec![("p1", "P1 fastest"), ("p2", "P2"), ("p3", "P3"), ("p4", "P4 medium"), ("p5", "P5"), ("p6", "P6"), ("p7", "P7 highest quality")]
        } else {
            vec![("p1", "P1 самый быстрый"), ("p2", "P2"), ("p3", "P3"), ("p4", "P4 средний"), ("p5", "P5"), ("p6", "P6"), ("p7", "P7 самый качественный")]
        }
    } else if encoder.ends_with("qsv") {
        if en {
            vec![("veryfast", "Very fast"), ("faster", "Faster"), ("fast", "Fast"), ("medium", "Medium"), ("slow", "Slow"), ("slower", "Slower"), ("veryslow", "Very slow")]
        } else {
            vec![("veryfast", "Очень быстро"), ("faster", "Быстрее"), ("fast", "Быстро"), ("medium", "Средне"), ("slow", "Медленно"), ("slower", "Медленнее"), ("veryslow", "Очень медленно")]
        }
    } else if encoder.ends_with("amf") {
        if en {
            vec![("speed", "Speed"), ("balanced", "Balanced"), ("quality", "Quality")]
        } else {
            vec![("speed", "Скорость"), ("balanced", "Баланс"), ("quality", "Качество")]
        }
    } else if encoder == "libsvtav1" {
        if en {
            vec![
                ("10", "10 Fast"),
                ("8", "8 Balanced-Fast"),
                ("6", "6 Balanced (recommended)"),
                ("4", "4 High Quality"),
                ("2", "2 Archival"),
            ]
        } else {
            vec![
                ("10", "10 Быстрый"),
                ("8", "8 Ускоренный"),
                ("6", "6 Баланс (рекомендуется)"),
                ("4", "4 Высокое качество"),
                ("2", "2 Архивный"),
            ]
        }
    } else if matches!(encoder, "ffv1" | "prores_ks" | "dnxhd") {
        vec![]
    } else {
        vec![("ultrafast", "Ultrafast"), ("superfast", "Superfast"), ("veryfast", "Veryfast"), ("faster", "Faster"), ("fast", "Fast"), ("medium", "Medium"), ("slow", "Slow"), ("slower", "Slower"), ("veryslow", "Veryslow")]
    }
}

/// Quality-parameter name shown in the UI for an encoder.
pub fn quality_label(encoder: &str) -> &'static str {
    if encoder.ends_with("nvenc") { "CQ" }
    else if encoder.ends_with("qsv") { "ICQ" }
    else if encoder.ends_with("amf") { "QP" }
    else if matches!(encoder, "ffv1" | "prores_ks" | "dnxhd") { "" }
    else { "CRF" }
}

fn clean_token(t: &str) -> String {
    t.chars().filter(|c| !c.is_whitespace()).collect()
}

#[cfg(test)]
pub fn vquality(e: &crate::settings::EncodeSettings) -> String {
    vquality_ex(e, None, None)
}

#[cfg(test)]
pub fn vquality_ex(
    e: &crate::settings::EncodeSettings,
    target_kbps: Option<u32>,
    hdr10_x265: Option<&str>,
) -> String {
    vquality_with_grain(e, 0, target_kbps, hdr10_x265)
}

pub fn vquality_with_grain(
    e: &crate::settings::EncodeSettings,
    av1_grain: u32,
    target_kbps: Option<u32>,
    hdr10_x265: Option<&str>,
) -> String {
    let enc = e.encoder.as_str();
    let q = e.quality.min(63);
    let preset = clean_token(&e.preset);
    let mbps = e.bitrate_mbps.clamp(1, 1000);
    let mut v: Vec<String> = Vec::new();
    let bitrate = e.rate_mode == "bitrate";
    let target_sz = e.rate_mode == "target_size";
    let kbps = target_kbps.unwrap_or(2500).clamp(100, 500_000);

    if enc.ends_with("nvenc") {
        let q51 = q.min(51);
        let p = if preset.starts_with('p') { preset } else { "p5".into() };
        v.extend([format!("-preset {p}"), "-tune hq".into(), "-rc vbr".into()]);
        if target_sz {
            v.push(format!("-b:v {kbps}k -maxrate {}k -bufsize {}k", kbps * 115 / 100, kbps * 2));
        } else if bitrate {
            v.push(format!("-b:v {mbps}M -maxrate {}M -bufsize {}M", mbps * 3 / 2, mbps * 2));
        } else {
            v.push(format!("-cq {} -b:v 0", q51.max(1)));
        }
        v.push("-spatial-aq 1 -rc-lookahead 32".into());
    } else if enc.ends_with("qsv") {
        let q51 = q.min(51);
        v.push(format!("-preset {}", if preset.is_empty() { "slow".into() } else { preset }));
        if target_sz {
            v.push(format!("-b:v {kbps}k -maxrate {}k", kbps * 115 / 100));
        } else if bitrate {
            v.push(format!("-b:v {mbps}M -maxrate {}M", mbps * 3 / 2));
        } else {
            v.push(format!("-global_quality {}", q51.max(1)));
        }
    } else if enc.ends_with("amf") {
        let q51 = q.min(51);
        v.push(format!("-quality {}", if preset.is_empty() { "quality".into() } else { preset }));
        if target_sz {
            v.push(format!("-rc vbr_peak -b:v {kbps}k -maxrate {}k", kbps * 115 / 100));
        } else if bitrate {
            v.push(format!("-rc vbr_peak -b:v {mbps}M -maxrate {}M", mbps * 3 / 2));
        } else {
            v.push(format!("-rc cqp -qp_i {q51} -qp_p {q51}"));
            if !enc.starts_with("av1") {
                v.push(format!("-qp_b {q51}"));
            }
        }
    } else if enc == "libsvtav1" {
        let svt_preset = preset
            .parse::<u32>()
            .ok()
            .filter(|&p| p <= 13)
            .unwrap_or(6);
        v.push(format!("-preset {svt_preset}"));
        if target_sz {
            v.push(format!("-rc 1 -b:v {kbps}k"));
        } else if bitrate {
            v.push(format!("-rc 1 -b:v {mbps}M"));
        } else {
            v.push(format!("-crf {}", q.clamp(1, 63)));
        }
        let mut svt_p = Vec::new();
        if e.anime_tune {
            svt_p.push("tune=0:enable-qm=1:qm-min=0".to_string());
        }
        if av1_grain > 0 {
            svt_p.push(format!("film-grain={}", av1_grain.min(50)));
        }
        if !svt_p.is_empty() {
            v.push(format!("-svtav1-params {}", svt_p.join(":")));
        }
    } else if enc == "prores_ks" {
        if e.pix_fmt.starts_with("yuv444") {
            v.push("-profile:v 4 -vendor apl0".into());
        } else {
            v.push("-profile:v 3 -vendor apl0".into());
        }
    } else if enc == "dnxhd" {
        v.push(format!("-profile:v {}", dnxhr_profile(&e.pix_fmt)));
    } else if enc == "ffv1" {
        v.push("-level 3 -slicecrc 1".into());
    } else {
        let q51 = q.min(51);
        let sw_preset = if preset.is_empty() || preset.starts_with('p') && preset.len() <= 2 || preset.parse::<u32>().is_ok() {
            "slow".to_string()
        } else {
            preset
        };
        v.push(format!("-preset {sw_preset}"));
        if target_sz {
            v.push(format!("-b:v {kbps}k -maxrate {}k -bufsize {}k", kbps * 115 / 100, kbps * 2));
        } else if bitrate {
            v.push(format!("-b:v {mbps}M"));
        } else {
            v.push(format!("-crf {q51}"));
        }
        if enc == "libx265" {
            let mut x265_p = Vec::new();
            if e.anime_tune {
                x265_p.push("sao=0:bframes=8:psy-rd=1.5:psy-rdoq=2:aq-mode=3:ref=6".to_string());
            }
            if let Some(hdr) = hdr10_x265 {
                x265_p.push(hdr.to_string());
            }
            if !x265_p.is_empty() {
                v.push(format!("-x265-params {}", x265_p.join(":")));
            }
        } else if e.anime_tune {
            v.push("-tune animation".into());
        }
    }
    let extra = e.extra.trim();
    if !extra.is_empty() {
        v.push(extra.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    v.join(" ")
}

pub struct Invocation {
    pub args: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
/// Selects a safe `--decoder` argument for `aji_encode`.
///
/// When the user configures strict `"nvdec"` in Settings, `aji_encode` aborts with
/// `video decoding failed: Invalid argument` (`exit code 1`) if fed an intermediate
/// lossless `FFV1` stream (e.g. 10s Test Render, Trim, Crop, Restore, Descaling, VS-DRBA,
/// Hybrid RIFE, Image/Manga staging) or a `Hi10P` (`10-bit H.264`) / `4:4:4` stream that
/// NVIDIA NVDEC hardware physically does not decode. This helper preserves `"nvdec"` for
/// hardware-supported H.264/HEVC streams while cleanly routing FFV1 intermediates to `"cpu"`
/// and unsupported/ambiguous profiles to `"auto"`.
pub fn effective_decoder(
    app_decoder: &str,
    backend: &str,
    media: &MediaInfo,
    input: &Path,
) -> String {
    if app_decoder != "nvdec" {
        return app_decoder.to_string();
    }
    if backend == "directml" || backend == "vulkan" {
        return "auto".into();
    }
    if media.is_image || media.is_cbz || media.is_sequence {
        return "cpu".into();
    }

    let fname = input
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if fname.ends_with("_drba.mkv")
        || fname.ends_with("_in.mkv")
        || fname.ends_with("_prep.mkv")
        || fname.starts_with("prev_src_")
        || fname.starts_with("lwp_in_")
        || fname.starts_with("prewarm_in_")
        || fname.starts_with("bench_in_")
        || fname.starts_with("img_in_")
        || fname.starts_with("split_pre_")
    {
        return "cpu".into();
    }

    let Some(v) = media.video.as_ref() else {
        return "auto".into();
    };
    let codec = v.codec.to_ascii_lowercase();
    let pix = v.pix_fmt.to_ascii_lowercase();
    let bd = if v.bit_depth > 0 {
        v.bit_depth
    } else if pix.contains("12") {
        12
    } else if pix.contains("10") {
        10
    } else {
        8
    };

    if matches!(
        codec.as_str(),
        "ffv1"
            | "png"
            | "webp"
            | "utvideo"
            | "rawvideo"
            | "huffyuv"
            | "prores"
            | "dnxhd"
            | "bmp"
            | "tiff"
            | "gif"
    ) {
        return "cpu".into();
    }

    if fname.ends_with(".pre.mkv") {
        return "auto".into();
    }

    let is_420_yuv = !pix.contains("444")
        && !pix.contains("422")
        && !pix.contains("rgb")
        && !pix.contains("gbr");

    match codec.as_str() {
        // NVIDIA NVDEC has no hardware support for 10-bit H.264 (Hi10P) or 4:4:4 H.264 on any GPU
        "h264" if bd <= 8 && is_420_yuv => "nvdec".into(),
        "hevc" if bd <= 12 && !pix.contains("422") && !pix.contains("rgb") && !pix.contains("gbr") => {
            "nvdec".into()
        }
        // For AV1/VP9/MPEG-2/Hi10P/etc., "auto" uses NVDEC whenever supported by this GPU generation
        // (e.g. AV1 on RTX 30/40/50) and seamlessly falls back to CPU on GPUs without it (e.g. RTX 20).
        _ => "auto".into(),
    }
}

pub fn aji_args(
    r: &RenderSettings,
    app: &AppSettings,
    media: &MediaInfo,
    plan: &Plan,
    paths: &PortablePaths,
    input: &Path,
    output: &Path,
    conf: &Path,
    remux: bool,
) -> Invocation {
    let p = |x: &Path| x.to_string_lossy().into_owned();
    let ffv1_interm = needs_ffv1_intermediate(r, media);
    let hdr_x265 = hdr10_x265_params(r, media);
    let (vcodec_val, vqual_val, pix_val) = if ffv1_interm {
        // Lossless intermediate so post-filters (Deband, Grain) or external FFmpeg
        // codecs (SVT-AV1, ProRes, DNxHR, PNG/WebP) encode cleanly in a single generation.
        let pf = if r.encode.pix_fmt == "yuv444p10" {
            "yuv444p10".into()
        } else if r.encode.pix_fmt == "yuv444p" {
            "yuv444p".into()
        } else if r.encode.pix_fmt.ends_with("10") || r.encode.encoder == "prores_ks" {
            "yuv420p10".into()
        } else {
            "yuv420p".into()
        };
        ("ffv1".to_string(), "-level 3 -slicecrc 1".to_string(), pf)
    } else {
        (
            r.encode.encoder.clone(),
            vquality_with_grain(&r.encode, r.mastering.av1_film_grain, plan.est_video_kbps, hdr_x265.as_deref()),
            r.encode.pix_fmt.clone(),
        )
    };
    let (rife_eff_active, _) = rife_active_for_media(r, media);
    let mut a: Vec<String> = vec![
        "--input".into(), p(input),
        "--output".into(), p(output),
        "--conf".into(), p(conf),
        "--slot".into(), "1".into(),
        "--model-dir".into(), p(&paths.models),
        "--vcodec".into(), vcodec_val,
        "--vquality".into(), vqual_val,
        "--pix-fmt".into(), pix_val,
        "--backend".into(), plan.backend.clone(),
        "--decoder".into(), effective_decoder(&app.decoder, &plan.backend, media, input),
        "--deinterlace".into(), r.deinterlace.clone(),
        "--square-pixels".into(), r.square_pixels.clone(),
        "--progress".into(), "line".into(),
        "--overwrite".into(),
    ];
    if r.on_damage == "continue" {
        a.extend(["--on-damage".into(), "continue".into()]);
    }
    if rife_eff_active && reuse_held_during_rife(r) {
        a.push("--reuse-held-frames-rife".into());
    } else if !r.reuse_held_frames {
        a.push("--no-reuse-held-frames".into());
    }
    if r.held_frame_profile == "careful" && !r.temporal.enabled
        && (r.reuse_held_frames || reuse_held_during_rife(r))
    {
        a.extend(["--reuse-held-threshold".into(), "1.25".into(),
            "--reuse-held-fade-threshold".into(), "0.075".into()]);
    }
    if rife_eff_active && !uses_external_interpolation(r) {
        a.extend(["--rife-model-dir".into(), p(&paths.rife_models)]);
    }
    if let Some(d) = &plan.device_arg {
        a.extend(["--device".into(), d.clone()]);
    }
    if let Some(h) = plan.chain.final_height_arg {
        a.extend(["--final-resize-height".into(), h.to_string()]);
    } else if let Some(f) = plan.chain.final_factor_arg {
        a.extend(["--final-resize-factor".into(), f.to_string()]);
    }
    a.extend(["--no-audio".into(), "--no-subs".into(), "--no-chapters".into()]);
    let _ = remux;
    Invocation { args: a }
}

/// Human-readable command line (for the optional "copy command" action).
pub fn display_command(exe: &Path, args: &[String]) -> String {
    let q = |s: &str| {
        if s.is_empty() || s.contains([' ', '"', '\t']) {
            format!("\"{}\"", s.replace('"', "\\\""))
        } else {
            s.to_string()
        }
    };
    std::iter::once(q(&exe.to_string_lossy())).chain(args.iter().map(|a| q(a))).collect::<Vec<_>>().join(" ")
}

fn resolve_base_output_stem_and_ext(r: &RenderSettings, media: &MediaInfo, plan: &Plan) -> Result<(PathBuf, String, &'static str), String> {
    let input = Path::new(&media.path);
    let mut dir = if r.output_dir.trim().is_empty() {
        input.parent().map(Path::to_path_buf).ok_or("Missing source folder")?
    } else {
        PathBuf::from(r.output_dir.trim())
    };
    if !r.output_dir.trim().is_empty() && r.preserve_subfolders {
        if let (Some(root_raw), Some(inp_parent)) = (media.source_root.as_deref(), input.parent()) {
            let root_path = Path::new(root_raw);
            if let Ok(rel) = inp_parent.strip_prefix(root_path) {
                if !rel.as_os_str().is_empty() {
                    dir = dir.join(rel);
                }
            }
        }
    }
    let stem = input.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
    let model = if r.upscale_enabled {
        effective_chain(r, media)
            .first()
            .map(|s| {
                if let Some(rel) = s.model.strip_prefix("custom:") {
                    Path::new(rel)
                        .file_stem()
                        .map(|x| x.to_string_lossy().into_owned())
                        .unwrap_or_else(|| rel.to_string())
                } else {
                    crate::models::catalog(Path::new(""), false)
                        .into_iter()
                        .find(|m| m.id == s.model)
                        .map(|m| m.name)
                        .unwrap_or_default()
                }
            })
            .unwrap_or_default()
    } else if r.rife.enabled {
        interpolation_name(r).into()
    } else if r.temporal.enabled {
        "TemporalFix".into()
    } else {
        String::new()
    };
    let fps_tag = if !media.is_image && plan.out_fps_num > 0 && plan.out_fps_den > 0 {
        let f = plan.out_fps_num as f64 / plan.out_fps_den as f64;
        if (f - f.round()).abs() < 0.01 {
            format!("{}fps", f.round() as i64)
        } else {
            format!("{:.2}fps", f)
        }
    } else {
        String::new()
    };
    let s00e00 = crate::sidecar::format_s00e00(media.season_episode);
    let raw_tpl = if r.name_template.trim().is_empty() { "{name} [{res}]" } else { r.name_template.trim() };
    let default_no_up_tpl = format!("{{name}} [{{res}} {fps_tag}]");
    let tpl = if !r.upscale_enabled && r.rife.enabled && raw_tpl == "{name} [{res}]" && !fps_tag.is_empty() {
        default_no_up_tpl.as_str()
    } else {
        raw_tpl
    };
    let codec_tag = if media.is_image {
        r.image_format.as_str()
    } else {
        r.encode.encoder.as_str()
    };
    let name = tpl
        .replace("{name}", &stem)
        .replace("{s00e00}", &s00e00)
        .replace("{res}", &format!("{}p", plan.chain.final_h))
        .replace("{size}", &format!("{}x{}", plan.chain.final_w, plan.chain.final_h))
        .replace("{fps}", &fps_tag)
        .replace("{model}", &model)
        .replace("{codec}", codec_tag)
        .replace("{date}", &jiff::Zoned::now().strftime("%Y-%m-%d").to_string());
    let mut name: String = name
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || c.is_control() { '_' } else { c })
        .collect();
    name = name.trim().trim_end_matches('.').to_string();
    if name.is_empty() {
        name = stem;
    }
    let ext = if media.is_cbz {
        if r.manga_format == "pdf" { "pdf" } else { "cbz" }
    } else if media.is_image {
        if r.image_format == "webp" { "webp" } else { "png" }
    } else if r.container == "seq_png" || r.container == "seq_webp" {
        "seq"
    } else if r.container == "mp4" {
        "mp4"
    } else if r.container == "mov" {
        "mov"
    } else {
        "mkv"
    };
    Ok((dir, name, ext))
}

pub(crate) fn dnxhr_profile(pixel_format: &str) -> &'static str {
    match pixel_format {
        "yuv444p" | "yuv444p10" => "dnxhr_444",
        "yuv420p10" | "yuv422p10" => "dnxhr_hqx",
        _ => "dnxhr_hq",
    }
}

/// Ideal target output path without numeric `(2)` collision suffix (used for `skip_existing_outputs`).
pub fn ideal_output_path(r: &RenderSettings, media: &MediaInfo, plan: &Plan) -> Result<PathBuf, String> {
    let input = Path::new(&media.path);
    let (dir, name, ext) = resolve_base_output_stem_and_ext(r, media, plan)?;
    if ext == "seq" {
        return Ok(dir.join(format!("{name}_seq")));
    }
    let candidate = dir.join(format!("{name}.{ext}"));
    if candidate.as_os_str().eq_ignore_ascii_case(input.as_os_str()) {
        Ok(dir.join(format!("{name} [upscaled].{ext}")))
    } else {
        Ok(candidate)
    }
}

/// Output file name from the template. Never equal to the input path; never
/// an existing file (a numeric suffix is added).
pub fn output_path(r: &RenderSettings, media: &MediaInfo, plan: &Plan, reserved: &[PathBuf]) -> Result<PathBuf, String> {
    let input = Path::new(&media.path);
    let (dir, name, ext) = resolve_base_output_stem_and_ext(r, media, plan)?;
    let taken = |p: &Path| {
        p.exists()
            || reserved.iter().any(|x| x.as_os_str().eq_ignore_ascii_case(p.as_os_str()))
            || p.as_os_str().eq_ignore_ascii_case(input.as_os_str())
    };
    if ext == "seq" {
        let mut candidate = dir.join(format!("{name}_seq"));
        let mut n = 2;
        while taken(&candidate) {
            candidate = dir.join(format!("{name}_seq ({n})"));
            n += 1;
        }
        return Ok(candidate);
    }
    let mut candidate = dir.join(format!("{name}.{ext}"));
    let mut n = 2;
    while taken(&candidate) {
        candidate = dir.join(format!("{name} ({n}).{ext}"));
        n += 1;
    }
    Ok(candidate)
}

/// "X.mkv" -> "X.partial.mkv" (the extension stays last so the muxer is chosen correctly).
pub fn partial_path(out: &Path) -> PathBuf {
    let stem = out.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = out.extension().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "mkv".into());
    out.with_file_name(format!("{stem}.partial.{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::EncodeSettings;

    fn enc(name: &str, preset: &str) -> EncodeSettings {
        EncodeSettings { encoder: name.into(), preset: preset.into(), quality: 18, ..Default::default() }
    }

    #[test]
    fn vquality_has_no_quotes_and_right_param() {
        let x = vquality(&enc("libx265", "slow"));
        assert_eq!(x, "-preset slow -crf 18 -x265-params sao=0:bframes=8:psy-rd=1.5:psy-rdoq=2:aq-mode=3:ref=6");
        assert!(!x.contains('"'));
        assert!(vquality(&enc("hevc_nvenc", "p7")).contains("-cq 18 -b:v 0"));
        assert!(vquality(&enc("hevc_qsv", "slow")).contains("-global_quality 18"));
        let a = vquality(&enc("av1_amf", "quality"));
        assert!(a.contains("-qp_i 18") && !a.contains("qp_b"));
        let mut b = enc("hevc_nvenc", "p5");
        b.rate_mode = "bitrate".into();
        b.bitrate_mbps = 40;
        assert!(vquality(&b).contains("-b:v 40M -maxrate 60M -bufsize 80M"));
        let svt = vquality_with_grain(&enc("libsvtav1", "p5"), 12, None, None);
        assert!(svt.contains("-preset 6 -crf 18"));
        assert!(svt.contains("film-grain=12"));
        assert_eq!(vquality(&enc("prores_ks", "")), "-profile:v 3 -vendor apl0");
    }

    #[test]
    fn extra_params_whitespace_normalised() {
        let mut e = enc("libx264", "slow");
        e.anime_tune = false;
        e.extra = "  -g   240 ".into();
        assert_eq!(vquality(&e), "-preset slow -crf 18 -g 240");
    }

    #[test]
    fn partial_keeps_extension() {
        assert_eq!(partial_path(Path::new("C:/v/Ep 01 [2160p].mkv")), PathBuf::from("C:/v/Ep 01 [2160p].partial.mkv"));
    }

    #[test]
    fn fractional_rife_and_v032_conf() {
        let mut r = RenderSettings::default();
        r.rife.enabled = true;
        r.rife.factor = 10;
        r.rife.factor_den = 4;
        r.rife.scene_detect_enhanced = true;
        assert_eq!(rife_fraction(&r.rife), (5, 2));
        assert_eq!(format_rife_factor(&r.rife), "2,5 (5/2)");

        let mut app = AppSettings::default();
        app.native_kernels = true;
        let media = MediaInfo {
            path: "ep.mkv".into(),
            file_name: "ep.mkv".into(),
            container: "matroska".into(),
            size_bytes: 100,
            duration_ms: Some(1000),
            ..Default::default()
        };
        let ini = conf_ini(&r, &app, &media, "vulkan", false);
        assert!(ini.contains("backend=Vulkan\n"));
        assert!(ini.contains("native=yes\n"));
        assert!(ini.contains("chain_1_rife_factor_numerator=5\nchain_1_rife_factor_denominator=2\n"));
        assert!(ini.contains("chain_1_rife_scene_detect_enhanced=yes\n"));
        assert!(!ini.contains("trt_engine_settings="));
        assert!(!ini.contains("native_span_precision=fp8"));

        app.native_fp8 = true;
        let ini_trt = conf_ini(&r, &app, &media, "tensorrt", true);
        assert!(ini_trt.contains("[slot_1]\nprofile_name=Anime Upscale Studio\nnative_span_precision=fp8\n"));

        // Interpolation-only (no upscaling): chain_1_upscale=no, no model_1_name, no native_span_precision
        r.upscale_enabled = false;
        assert!(effective_chain(&r, &media).is_empty());
        let ini_no_up = conf_ini(&r, &app, &media, "tensorrt", false);
        assert!(ini_no_up.contains("chain_1_upscale=no\n"));
        assert!(!ini_no_up.contains("chain_1_model_1_name="));
        assert!(!ini_no_up.contains("native_span_precision=fp8"));
        assert!(ini_no_up.contains("chain_1_rife=yes\nchain_1_rife_model=426\n"));
    }

    #[test]
    fn no_upscale_plan_validation_and_output_name() {
        let tmp = std::env::temp_dir().join(format!("aus-noup-test-{}", uuid::Uuid::new_v4()));
        let paths = PortablePaths {
            root: tmp.clone(),
            data: tmp.join("data"),
            components: tmp.join("data/components"),
            engine: tmp.join("data/components/engine"),
            vsdrba: tmp.join("data/components/vsdrba"),
            models: tmp.join("data/models"),
            rife_models: tmp.join("data/models/rife"),
            runtime: tmp.join("data/runtime"),
            cache: tmp.join("data/cache"),
            downloads: tmp.join("data/downloads"),
            settings_dir: tmp.join("data/settings"),
            queue_dir: tmp.join("data/queue"),
            logs: tmp.join("data/logs"),
            previews: tmp.join("data/previews"),
            temp: tmp.join("data/temp"),
            webview: tmp.join("data/webview"),
            error: None,
        };
        std::fs::create_dir_all(&paths.engine).unwrap();
        std::fs::create_dir_all(&paths.rife_models).unwrap();
        std::fs::write(paths.aji_exe(), b"x").unwrap();
        std::fs::write(paths.engine.join("aji_dml.dll"), b"x").unwrap();
        std::fs::write(paths.rife_models.join("rife_v4.26.onnx"), b"x").unwrap();

        let hw = Hardware {
            gpus: vec![],
            encoders: vec![crate::hw::Encoder {
                name: "libx265".into(),
                family: "HEVC".into(),
                vendor: "cpu".into(),
                hardware: false,
                bit8: true,
                bit10: true,
                yuv444: true,
            }],
            error: None,
        };
        let media = MediaInfo {
            path: tmp.join("Ep 01.mkv").to_string_lossy().into_owned(),
            file_name: "Ep 01.mkv".into(),
            container: "matroska".into(),
            size_bytes: 1000,
            duration_ms: Some(10000),
            season_episode: Some((1, 1)),
            video: Some(crate::probe::VideoInfo {
                index: 0,
                codec: "h264".into(),
                width: 1920,
                height: 1080,
                pix_fmt: "yuv420p".into(),
                bit_depth: 8,
                fps_num: 24,
                fps_den: 1,
                avg_fps_num: 24,
                avg_fps_den: 1,
                field_order: "progressive".into(),
                frames: Some(240),
                ..Default::default()
            }),
            audio_bitrate_kbps: 192,
            ..Default::default()
        };

        let mut app = AppSettings::default();
        app.backend = "directml".into();

        // 1. Legacy JSON without `upscale_enabled` deserializes with `upscale_enabled == true`
        let legacy: RenderSettings = serde_json::from_str("{}").unwrap();
        assert!(legacy.upscale_enabled);

        // 2. Disabling upscaling without RIFE or Temporal Fix yields a validation error
        let mut r = RenderSettings::default();
        r.upscale_enabled = false;
        let p_err = plan(&r, &app, &media, &paths, &hw);
        assert_eq!(p_err.errors.len(), 1);
        assert!(matches!(p_err.issues[0].target, PlanTarget::Models));
        assert!(p_err.issues[0].blocking);
        assert_eq!((p_err.chain.final_w, p_err.chain.final_h), (1920, 1080));

        // 3. Enabling RIFE 2.5x without upscaling succeeds at 1920×1080 @ 60 fps with zero upscale models required
        r.rife.enabled = true;
        r.rife.factor = 5;
        r.rife.factor_den = 2;
        r.container = "mp4".into();
        let p_ok = plan(&r, &app, &media, &paths, &hw);
        assert!(p_ok.errors.is_empty(), "errors: {:?}", p_ok.errors);
        assert_eq!((p_ok.chain.final_w, p_ok.chain.final_h), (1920, 1080));
        assert_eq!((p_ok.out_fps_num, p_ok.out_fps_den), (60, 1));
        assert!(p_ok.model_files.is_empty());
        assert!(p_ok.needs_remux);

        let out = output_path(&r, &media, &p_ok, &[]).unwrap();
        assert_eq!(out.file_name().unwrap().to_string_lossy(), "Ep 01 [1080p 60fps].mp4");

        // 4. Anamorphic DVD (720×480 SAR 8:9 & 32:27) + IVTC (30000/1001 -> 24000/1001)
        let mut dvd = media.clone();
        if let Some(v) = dvd.video.as_mut() {
            v.width = 720;
            v.height = 480;
            v.fps_num = 30000;
            v.fps_den = 1001;
            v.sar = Some("8:9".into());
        }
        let mut r_dvd = RenderSettings::default();
        r_dvd.upscale_enabled = false;
        r_dvd.rife.enabled = true;
        r_dvd.rife.factor = 5;
        r_dvd.rife.factor_den = 2;
        r_dvd.deinterlace = "ivtc".into();
        r_dvd.square_pixels = "before".into();
        let p_dvd = plan(&r_dvd, &app, &dvd, &paths, &hw);
        assert_eq!((p_dvd.chain.source_w, p_dvd.chain.source_h), (720, 480));
        assert_eq!((p_dvd.chain.final_w, p_dvd.chain.final_h), (720, 540));
        assert_eq!((p_dvd.out_fps_num, p_dvd.out_fps_den), (60000, 1001));

        // 5. Auto-skip RIFE on 60fps source when `skip_high_fps` is enabled
        let mut op60 = media.clone();
        if let Some(v) = op60.video.as_mut() {
            v.fps_num = 60000;
            v.fps_den = 1001;
        }
        let p_skip = plan(&r, &app, &op60, &paths, &hw);
        assert!(p_skip.rife_skipped_high_fps);
        assert_eq!((p_skip.out_fps_num, p_skip.out_fps_den), (60000, 1001));

        // 6. Target file size calculation with copied audio
        let mut r_sz = RenderSettings::default();
        r_sz.upscale_enabled = false;
        r_sz.rife.enabled = true;
        r_sz.encode.rate_mode = "target_size".into();
        r_sz.encode.target_size_mb = 10;
        let kbps = compute_target_video_kbps(&r_sz, &media).unwrap();
        assert!(kbps > 7000 && kbps < 8000, "kbps={kbps}");

        // 7. Subfolder preservation in output_path
        let mut sub_media = media.clone();
        sub_media.source_root = Some(tmp.to_string_lossy().into_owned());
        sub_media.path = tmp.join("Season 1").join("Ep 01.mkv").to_string_lossy().into_owned();
        let mut r_sub = r.clone();
        r_sub.output_dir = tmp.join("Out").to_string_lossy().into_owned();
        r_sub.preserve_subfolders = true;
        let out_sub = output_path(&r_sub, &sub_media, &p_ok, &[]).unwrap();
        assert!(out_sub.to_string_lossy().contains("Season 1"));

        // 8. Crop dimensions & Jellyfin {s00e00} template token
        let mut r_crop = r.clone();
        r_crop.crop.enabled = true;
        r_crop.crop.w = 1920;
        r_crop.crop.h = 800;
        r_crop.crop.x = 0;
        r_crop.crop.y = 140;
        r_crop.name_template = "Anime - {s00e00} [{size}]".into();
        let p_crop = plan(&r_crop, &app, &media, &paths, &hw);
        assert_eq!((p_crop.chain.source_w, p_crop.chain.source_h), (1920, 800));
        assert_eq!((p_crop.chain.final_w, p_crop.chain.final_h), (1920, 800));
        let ideal = ideal_output_path(&r_crop, &media, &p_crop).unwrap();
        assert_eq!(ideal.file_name().unwrap().to_string_lossy(), "Anime - S01E01 [1920x800].mp4");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn device_selection_uses_luid_not_zero_in_v032() {
        let tmp = std::env::temp_dir().join(format!("aus-dev-test-{}", uuid::Uuid::new_v4()));
        let paths = PortablePaths {
            root: tmp.clone(),
            data: tmp.join("data"),
            components: tmp.join("data/components"),
            engine: tmp.join("data/components/engine"),
            vsdrba: tmp.join("data/components/vsdrba"),
            models: tmp.join("data/models"),
            rife_models: tmp.join("data/models/rife"),
            runtime: tmp.join("data/runtime"),
            cache: tmp.join("data/cache"),
            downloads: tmp.join("data/downloads"),
            settings_dir: tmp.join("data/settings"),
            queue_dir: tmp.join("data/queue"),
            logs: tmp.join("data/logs"),
            previews: tmp.join("data/previews"),
            temp: tmp.join("data/temp"),
            webview: tmp.join("data/webview"),
            error: None,
        };
        std::fs::create_dir_all(&paths.engine).unwrap();
        std::fs::create_dir_all(paths.pack_dir("trt-runtime")).unwrap();
        std::fs::write(paths.engine.join("aji_trt.dll"), b"x").unwrap();
        std::fs::write(paths.engine.join("aji_vk.dll"), b"x").unwrap();
        std::fs::write(paths.engine.join("aji_dml.dll"), b"x").unwrap();
        std::fs::write(paths.pack_dir("trt-runtime").join("nvinfer_11.dll"), b"x").unwrap();

        let hw = Hardware {
            gpus: vec![
                crate::hw::Gpu {
                    index: 0,
                    vendor: "nvidia".into(),
                    name: "NVIDIA GeForce RTX 4070 Laptop GPU".into(),
                    id: "9223372036854776064".into(),
                    default: true,
                    integrated: false,
                    compute_cap: Some("8.9".into()),
                    cuda_index: Some(0),
                    trt_builder_pack: Some("trt-sm89".into()),
                },
                crate::hw::Gpu {
                    index: 1,
                    vendor: "intel".into(),
                    name: "Intel(R) UHD Graphics".into(),
                    id: "9223372036854775810".into(),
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

        // Existing installations without the CUDA DLL retain the TensorRT path.
        let mut app = AppSettings::default();
        app.device = "9223372036854776064".into();
        assert_eq!(
            resolve_backend(&app, &paths, &hw).unwrap(),
            ("tensorrt".into(), "TensorRT".into(), Some("9223372036854776064".into()))
        );
        app.backend = "tensorrt".into();
        assert_eq!(
            resolve_backend(&app, &paths, &hw).unwrap(),
            ("tensorrt".into(), "TensorRT".into(), Some("9223372036854776064".into()))
        );

        // 2. Explicit Intel GPU selection with Auto -> falls back to DirectML on Intel LUID
        app.backend = "auto".into();
        app.device = "9223372036854775810".into();
        assert_eq!(
            resolve_backend(&app, &paths, &hw).unwrap(),
            ("directml".into(), "DirectML".into(), Some("9223372036854775810".into()))
        );

        // 3. Vulkan uses None for index 0 and "1" for index 1
        app.backend = "vulkan".into();
        app.device = "9223372036854776064".into();
        assert_eq!(
            resolve_backend(&app, &paths, &hw).unwrap(),
            ("vulkan".into(), "Vulkan".into(), None)
        );
        app.device = "9223372036854775810".into();
        assert_eq!(
            resolve_backend(&app, &paths, &hw).unwrap(),
            ("vulkan".into(), "Vulkan".into(), Some("1".into()))
        );

        // 4. Legacy "0" device string resolves to GPU #0 LUID (never "0")
        app.backend = "tensorrt".into();
        app.device = "0".into();
        assert_eq!(
            resolve_backend(&app, &paths, &hw).unwrap(),
            ("tensorrt".into(), "TensorRT".into(), Some("9223372036854776064".into()))
        );

        std::fs::write(paths.engine.join("aji_cuda.dll"), b"x").unwrap();
        app.backend = "auto".into();
        app.device = "auto".into();
        assert_eq!(
            resolve_backend(&app, &paths, &hw).unwrap(),
            ("cuda".into(), "CUDA".into(), Some("9223372036854776064".into()))
        );
        app.device = "9223372036854775810".into();
        assert_eq!(resolve_backend(&app, &paths, &hw).unwrap().0, "directml");

        app.device = "0".into();
        assert_eq!(resolve_backend(&app, &paths, &hw).unwrap().0, "cuda");
        let mut turing_hw = hw.clone();
        turing_hw.gpus[0].compute_cap = Some("7.5".into());
        assert_eq!(resolve_backend(&app, &paths, &turing_hw).unwrap().0, "tensorrt");

        let mut render = RenderSettings::default();
        render.auto_model = false;
        let backend = |app: &AppSettings| plan(&render, app, &MediaInfo::default(), &paths, &hw).backend;
        assert_eq!(backend(&app), "cuda");
        for pack in ["trt-sm89", "trtrtx-runtime"] {
            std::fs::create_dir_all(paths.pack_dir(pack)).unwrap();
            std::fs::write(paths.pack_dir(pack).join("file"), b"x").unwrap();
        }
        assert_eq!(backend(&app), "tensorrt");
        let dll = paths.engine.join("aji_trtrtx.dll");
        std::fs::write(&dll, b"x").unwrap();
        assert_eq!(backend(&app), "tensorrt-rtx");
        app.cuda_fallback = "tensorrt".into();
        assert_eq!(backend(&app), "tensorrt");
        app.cuda_fallback = "auto".into();
        std::fs::remove_file(dll).unwrap();
        std::fs::remove_file(paths.pack_dir("trt-runtime").join("nvinfer_11.dll")).unwrap();
        assert_eq!(resolve_backend(&app, &paths, &hw).unwrap().0, "cuda");
        app.native_kernels = false;
        assert_eq!(resolve_backend(&app, &paths, &hw).unwrap().0, "directml");

        app.native_kernels = true;
        let mut cugan = RenderSettings::default();
        cugan.auto_model = false;
        cugan.chain[0].model = "cugan-conservative".into();
        assert_eq!(plan(&cugan, &app, &MediaInfo::default(), &paths, &hw).backend, "directml");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn effective_decoder_guards_ffv1_intermediates_and_hi10p_from_strict_nvdec() {
        let mk_media = |codec: &str, pix_fmt: &str, bit_depth: u32| MediaInfo {
            path: "E:/Anime/Ep01.mp4".into(),
            file_name: "Ep01.mp4".into(),
            container: "mp4".into(),
            size_bytes: 100_000_000,
            duration_ms: Some(1_420_000),
            video: Some(crate::probe::VideoInfo {
                index: 0,
                codec: codec.into(),
                pix_fmt: pix_fmt.into(),
                bit_depth,
                width: 1920,
                height: 1080,
                fps_num: 24000,
                fps_den: 1001,
                avg_fps_num: 24000,
                avg_fps_den: 1001,
                field_order: "progressive".into(),
                frames: Some(34046),
                ..Default::default()
            }),
            ..Default::default()
        };

        // 1. FFV1 10s Test Render / Trim `.pre.mkv` with strict `nvdec` -> switches cleanly to `cpu`
        let ffv1_pre = mk_media("ffv1", "yuv420p10le", 10);
        assert_eq!(
            effective_decoder("nvdec", "tensorrt", &ffv1_pre, Path::new("E:/temp/job.pre.mkv")),
            "cpu"
        );

        // 2. VS-DRBA / Hybrid RIFE / Preview staged FFV1 file even if `media.video` still says `hevc` -> `cpu`
        let hevc10 = mk_media("hevc", "yuv420p10le", 10);
        assert_eq!(
            effective_decoder("nvdec", "tensorrt", &hevc10, Path::new("E:/temp/job_drba.mkv")),
            "cpu"
        );
        assert_eq!(
            effective_decoder("nvdec", "tensorrt", &hevc10, Path::new("E:/temp/prev_src_1234.mkv")),
            "cpu"
        );

        // 3. Direct HEVC 10-bit and H.264 8-bit 4:2:0 preserve `nvdec`
        assert_eq!(
            effective_decoder("nvdec", "tensorrt", &hevc10, Path::new("E:/Anime/Ep01.mp4")),
            "nvdec"
        );
        let h264_8 = mk_media("h264", "yuv420p", 8);
        assert_eq!(
            effective_decoder("nvdec", "tensorrt", &h264_8, Path::new("E:/Anime/Ep01.mp4")),
            "nvdec"
        );

        // 4. Anime Hi10P (10-bit H.264) has no NVDEC hardware -> routes to `auto` instead of crashing
        let hi10p = mk_media("h264", "yuv420p10le", 10);
        assert_eq!(
            effective_decoder("nvdec", "tensorrt", &hi10p, Path::new("E:/Anime/Ep01.mkv")),
            "auto"
        );
    }
}

// Map a point in the concatenated output back to the original timeline.
// Never let a comparison window straddle a cut.
pub(crate) fn metric_window(job: &crate::jobs::Job, mut at: f64) -> Option<(f64, f64)> {
    if !job.settings.trim_enabled { return Some((at, 0.6)); }
    let duration = job.media.duration_ms.unwrap_or(0) as f64 / 1000.0;
    for (a,b) in effective_trim_segments(&job.settings, duration) {
        if at < b-a { return Some((a+at, (b-a-at).min(0.6))); }
        at -= b-a;
    }
    None
}

pub(crate) fn metric_fps(media: &MediaInfo) -> String {
    media.video.as_ref().filter(|v| v.fps_num > 0 && v.fps_den > 0)
        .map(|v| format!("{}/{}", v.fps_num, v.fps_den)).unwrap_or_else(|| "24".into())
}

fn supports_fp8(hw: &Hardware, device: Option<&str>) -> bool {
    hw.gpus.iter().any(|gpu| gpu.vendor == "nvidia" && device.is_none_or(|id| id == gpu.id)
        && gpu.compute_cap.as_deref().and_then(|v| v.parse::<f32>().ok()).is_some_and(|sm| sm >= 8.9))
}

#[test]
fn fp8_respects_selected_adapter() {
    let hw=Hardware { gpus: ["8.6","8.9"].into_iter().map(|cc| crate::hw::Gpu {
        id:cc.into(), vendor:"nvidia".into(), compute_cap:Some(cc.into()), ..Default::default()
    }).collect(), ..Default::default() };
    let mut app=AppSettings::default();
    app.native_fp8=true;
    for (cc,expected) in [("8.6",false),("8.9",true)] {
        let enabled=supports_fp8(&hw,Some(cc));
        assert_eq!(enabled,expected);
        assert_eq!(conf_ini(&RenderSettings::default(),&app,&MediaInfo::default(),"cuda",enabled)
            .contains("native_span_precision=fp8"),expected);
    }
}
