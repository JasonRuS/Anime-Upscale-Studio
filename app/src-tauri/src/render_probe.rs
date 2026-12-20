use crate::{automation, commands, components, engine, gpu_telemetry, hw::Hardware, jobs, portable::PortablePaths, preview::PreviewState, probe, proc, settings};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use std::time::{Duration, Instant};
use tauri::State;

#[derive(Serialize)]
pub struct RenderProbeResult {
    pub(crate) backend: String,
    gpu: Option<String>,
    precision: Option<String>,
    execution: String,
    details: Vec<String>,
    vram_before: Option<u64>,
    pub(crate) vram_peak: Option<u64>,
    vram_total: Option<u64>,
    elapsed_ms: u64,
    sample_bytes_per_second: Option<f64>,
    size_range: Option<(u64,u64)>,
    pub(crate) error: Option<String>,
}

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(crate) struct ActiveProbe<'a>(&'a commands::BenchmarkState);

pub(crate) fn begin_probe<'a>(
    queue: &jobs::Queue, bench: &'a commands::BenchmarkState, en: bool,
) -> Result<(ActiveProbe<'a>, Arc<AtomicBool>), String> {
    if queue.snapshot().running || bench.running.swap(true, Ordering::SeqCst) {
        return Err(if en { "The GPU is already busy." } else { "Видеокарта уже занята рендером или проверкой." }.into());
    }
    let cancel = Arc::new(AtomicBool::new(false));
    *bench.cancel.lock().unwrap() = Some(cancel.clone());
    Ok((ActiveProbe(bench), cancel))
}

impl Drop for ActiveProbe<'_> {
    fn drop(&mut self) {
        *self.0.cancel.lock().unwrap() = None;
        self.0.running.store(false, Ordering::SeqCst);
    }
}

fn logged_execution(log: &str) -> (String, Option<String>, Vec<String>) {
    let kernels: Vec<_> = log.lines().filter_map(jobs::parse_native_kernel).collect();
    let native_count = kernels.iter().filter(|(native, _)| *native).count();
    let precision = [
        ("FP8", "FP8"),
        ("FP16", "FP16"),
        ("cm16", "FP16"),
    ].into_iter().find(|(marker, _)| {
        kernels.iter().any(|(native, detail)| *native && detail.contains(marker))
    }).map(|(_, label)| label.to_string());
    let execution = if kernels.is_empty() {
        "unreported"
    } else if native_count == kernels.len() {
        "native"
    } else if native_count > 0 {
        "mixed"
    } else {
        "fallback"
    };
    let mut details: Vec<_> = kernels.into_iter().map(|(_, detail)| detail).collect();
    for line in log.lines().filter(|line| {
        line.contains("using TensorRT") || line.contains("using the CUDA native kernels alone")
            || line.contains("aji_configure:") || line.contains("Out of memory")
    }) {
        if !details.iter().any(|detail| detail == line.trim()) {
            details.push(line.trim().chars().take(500).collect());
        }
    }
    details.truncate(8);
    (execution.into(), precision, details)
}

fn sample_memory(hw: &Hardware, device: &str) -> Option<gpu_telemetry::GpuTelemetry> {
    // The non-NVML DXGI counter is process-local. The inference runs in a child.
    gpu_telemetry::sample(hw, device)
        .filter(|value| value.vendor == "nvidia" && value.gpu_load_pct.is_some())
}

async fn make_sample(
    paths: &PortablePaths,
    media: &probe::MediaInfo,
    render: &settings::RenderSettings,
    sample: &Path,
) -> Result<(), String> {
    let start = if render.trim_enabled { render.trim_start_sec.max(0.0) } else { 0.0 };
    let duration = if render.trim_enabled && render.trim_end_sec > start {
        (render.trim_end_sec - start).min(2.0)
    } else {
        2.0
    };
    let capture = proc::command(&paths.ffmpeg_exe())
        .args(["-hide_banner", "-loglevel", "error", "-ss", &format!("{start:.3}"), "-i"])
        .arg(&media.path)
        .args(["-map", "0:V:0", "-map_chapters", "-1", "-map_metadata", "0", "-an", "-sn", "-dn",
            "-frames:v", "24", "-t", &format!("{duration:.3}"), "-fps_mode:v", "passthrough",
            "-c:v", "ffv1", "-level", "3", "-y"])
        .arg(sample)
        .output().await.map_err(|error| error.to_string())?;
    if capture.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&capture.stderr).trim().to_owned())
    }
}

pub(crate) async fn execute(
    paths: &PortablePaths,
    hw: &Hardware,
    mut render: settings::RenderSettings,
    cfg: &settings::AppSettings,
    original: &probe::MediaInfo,
    should_stop: impl Fn() -> bool,
) -> Result<RenderProbeResult, String> {
    let en = settings::is_english(&cfg.language);
    if original.is_image || original.is_cbz || original.is_sequence || original.video.is_none() {
        return Err(if en { "Select a video to test the render." } else { "Выберите видео для пробного рендера." }.into());
    }
    let original_plan = engine::plan_preview(&render, cfg, original, paths, hw);
    if !original_plan.errors.is_empty() { return Err(original_plan.errors.join("\n")); }

    let dir = paths.temp.join(format!("render-probe-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).map_err(|error| error.to_string())?;
    let scratch = Scratch(dir);
    let mut local = paths.clone();
    local.temp = scratch.0.clone();
    let input = scratch.0.join("probe-input.mkv");
    let log_file = scratch.0.join("engine.log");
    let output = scratch.0.join("probe-result.mkv");
    let offset = if render.trim_enabled { render.trim_start_sec.max(0.0) } else { 0.0 };
    let zones = engine::effective_rife_exclude_zones(&render, original);
    let run = async {
        make_sample(&local, original, &render, &input).await?;
        let sample = probe::probe(&local.ffprobe_exe(), &input, en)?;
        render.trim_enabled = false;
        render.trim_start_sec = 0.0;
        render.trim_end_sec = 0.0;
        render.multi_trim_ranges.clear();
        render.container = "mkv".into();
        render.media_server_ready = false;
        render.scene_cut_mode = "off".into();
        render.rife.auto_exclude_chapters = false;
        render.rife.exclude_start_sec = 0.0;
        render.rife.exclude_end_sec = 0.0;
        render.rife.exclude_zones = zones.into_iter().filter_map(|(start, end)| {
            let start = (start - offset).max(0.0);
            let end = end - offset;
            (end > start).then_some(settings::TimeRange { start_sec: start, end_sec: end })
        }).collect();
        render.rife.exclude_enabled = !render.rife.exclude_zones.is_empty();
        let plan = engine::plan(&render, cfg, &sample, &local, hw);
        if !plan.errors.is_empty() { return Err(plan.errors.join("\n")); }
        automation::run_cli_single(&local, hw, &render, cfg, &sample, &plan, &output, None, Some(&log_file)).await
    };
    let selection = original_plan.device_arg.as_deref().unwrap_or(&cfg.device);
    let before = sample_memory(hw, selection);
    let mut peak = before.as_ref().map(|memory| memory.vram_used_bytes);
    let start = Instant::now();
    let mut timer = tokio::time::interval(Duration::from_millis(50));
    let result = {
        tokio::pin!(run);
        loop {
            tokio::select! {
                result = &mut run => break result,
                _ = timer.tick() => {
                    if should_stop() {
                        return Err(if en { "Test cancelled." } else { "Пробный рендер остановлен." }.into());
                    }
                    if start.elapsed() >= Duration::from_secs(30) {
                        break Err(if en { "The test reached 30 seconds. The selected engine may need to build a cache." }
                            else { "Проверка заняла больше 30 секунд. Выбранному движку может требоваться сборка кэша." }.into());
                    }
                    if let Some(memory) = sample_memory(hw, selection) {
                        peak = Some(peak.unwrap_or(0).max(memory.vram_used_bytes));
                    }
                }
            }
        }
    };
    let log = std::fs::read_to_string(&log_file).unwrap_or_default();
    let (execution, precision, details) = logged_execution(&log);
    let gpu = log.lines().find_map(|line| line.trim().strip_prefix("GPU: "))
        .map(str::to_owned).or_else(|| before.as_ref().map(|memory| memory.gpu_name.clone()));
    let sample_bytes_per_second = if result.is_ok() {
        probe::probe(&local.ffprobe_exe(),&output,en).ok().and_then(|m| {
            m.duration_ms.filter(|&d|d>=250).map(|d| m.size_bytes as f64 * 1000.0/d as f64)
        })
    } else {None};
    Ok(RenderProbeResult {
        sample_bytes_per_second,
        size_range: None,
        backend: original_plan.backend_label,
        gpu,
        precision,
        execution,
        details,
        vram_before: before.as_ref().map(|memory| memory.vram_used_bytes),
        vram_peak: peak,
        vram_total: before.map(|memory| memory.vram_total_bytes),
        elapsed_ms: start.elapsed().as_millis() as u64,
        error: result.err(),
    })
}

#[tauri::command]
pub async fn run_render_probe(
    paths: State<'_, PortablePaths>,
    queue: State<'_, jobs::Queue>,
    preview: State<'_, PreviewState>,
    bench: State<'_, commands::BenchmarkState>,
    media: probe::MediaInfo,
    mut render: settings::RenderSettings,
    multi_sample: Option<bool>,
    probe_backend: Option<String>,
) -> Result<RenderProbeResult, String> {
    let mut cfg = settings::load(&paths);
    if let Some(id)=probe_backend {
        if !matches!(id.as_str(),"cuda"|"directml"|"vulkan"|"tensorrt"|"tensorrt-rtx"|"fp8"){return Err("Invalid test backend".into());}
        cfg.native_fp8=id=="fp8";
        cfg.native_kernels=id=="cuda" || id=="fp8";
        cfg.cuda_fallback="auto".into();
        cfg.backend=if id=="fp8" {"tensorrt".into()}else{id};
    }
    let en = settings::is_english(&cfg.language);
    let (_active, cancel) = begin_probe(&queue, &bench, en)?;
    preview.cancel();
    let _preview_guard = preview.op_lock.lock().await;
    *preview.session.lock().unwrap() = None;
    let hw = commands::ensure_hw(&paths, &queue, false).await;
    if queue.snapshot().running || cancel.load(Ordering::SeqCst) {
        return Err(if en { "Test cancelled." } else { "Пробный рендер остановлен." }.into());
    }
    components::sync_aji_runtime_json(&paths);
    settings::normalize_render(&mut render);
    let profiles = settings::load_profiles(&paths, en);
    let base = settings::match_routing_rule(&media, &cfg, &profiles, &render).map_or(render, |(_, routed)| routed);
    let effective = settings::apply_episode_override(&base, &media);
    let stop = || cancel.load(Ordering::SeqCst) || queue.snapshot().running;
    let duration = engine::effective_duration_ms(&effective,&media).unwrap_or(0) as f64/1000.0;
    if !multi_sample.unwrap_or(false) {
        return execute(&paths,&hw,effective,&cfg,&media,stop).await;
    }
    if duration<6.0 || !effective.multi_trim_ranges.is_empty() || effective.encode.rate_mode!="quality" {
        return Err(if en {"Select one continuous clip of at least 6 seconds in quality mode."}
            else {"Выберите непрерывный фрагмент от 6 секунд и режим постоянного качества."}.into());
    }
    let base = if effective.trim_enabled {effective.trim_start_sec.max(0.0)} else {0.0};
    let mut sizes=Vec::new();
    let mut peak=None;
    let mut elapsed=0;
    let mut last=None;
    for fraction in [0.15,0.5,0.85] {
        if stop() { return Err(if en {"Test cancelled."} else {"Проверка отменена."}.into()); }
        let mut clip=effective.clone();
        clip.trim_enabled=true;
        clip.trim_start_sec=base+(duration-2.0)*fraction;
        clip.trim_end_sec=clip.trim_start_sec+2.0;
        let sample=execute(&paths,&hw,clip,&cfg,&media,stop).await?;
        if sample.error.is_some() {return Ok(sample);}
        peak=std::cmp::max(peak,sample.vram_peak);
        elapsed+=sample.elapsed_ms;
        if let Some(rate)=sample.sample_bytes_per_second {
            sizes.push(((rate+media.audio_bitrate_kbps as f64*125.0)*duration) as u64);
        }
        last=Some(sample);
    }
    let mut report=last.expect("three sample points");
    report.elapsed_ms=elapsed;
    report.vram_peak=peak;
    if sizes.len()==3 {sizes.sort_unstable(); report.size_range=Some((sizes[0],sizes[2]));}
    Ok(report)
}

#[cfg(test)]
mod tests {
    #[test]
    fn recognises_current_engine_precision_and_fallback() {
        let (mode, precision, _) = super::logged_execution(
            "   native kernels: 17 kernels, FP8 SPANF3 body\n2. Native kernels not used for Custom: unknown graph; using TensorRT"
        );
        assert_eq!(mode, "mixed");
        assert_eq!(precision.as_deref(), Some("FP8"));
    }

    #[test]
    #[ignore = "requires bundled Windows engine and video fixtures; see app/README.md"]
    fn probes_real_video_without_touching_export() {
        use super::*;
        let fixtures = PathBuf::from(std::env::var_os("STUDIO_PASSTHROUGH_FIXTURES").unwrap());
        let root = PathBuf::from(std::env::var_os("STUDIO_PASSTHROUGH_COMPONENTS").unwrap());
        let mut paths = PortablePaths::resolve_at(root);
        let temp = std::env::temp_dir().join(format!("aus-probe-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&temp).unwrap();
        let scratch = Scratch(temp);
        paths.temp = scratch.0.clone();
        let hw = crate::hw::detect(&paths.aji_exe(), true);
        let real_video = std::env::var_os("STUDIO_RENDER_PROBE_VIDEO").map(PathBuf::from);
        let source = real_video.clone().unwrap_or_else(|| fixtures.join("named.mkv"));
        let media = probe::probe(&paths.ffprobe_exe(), &source, true).unwrap();
        let backend = if real_video.is_some() { "auto" } else { "vulkan" };
        let cfg = settings::AppSettings { language: "en".into(), backend: backend.into(), ..Default::default() };
        let mut render = settings::RenderSettings::default();
        if real_video.is_some() { render.encode.encoder = "hevc_nvenc".into(); }
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let report = rt.block_on(execute(&paths, &hw, render, &cfg, &media, || false)).unwrap();
        assert!(report.error.is_none(), "{:?}", report.error);
        assert_eq!(report.backend, if real_video.is_some() { "CUDA" } else { "Vulkan" });
        assert_eq!(report.execution, "native");
        if real_video.is_some() { assert!(report.vram_peak.is_some()); }
        println!("{}", serde_json::to_string(&report).unwrap());
        assert!(std::fs::read_dir(&scratch.0).unwrap().next().is_none());
    }
}
