//! The processing queue. Each job carries a snapshot of its settings. Jobs
//! run one at a time in a background task; the UI is never blocked.
//!
//! Safety rules:
//! - output is written as "<name>.partial.<ext>", verified with ffprobe, then
//!   renamed; existing files (sources, earlier results) are never overwritten;
//! - cancelling terminates only the job object holding our child processes;
//! - progress comes only from the engine's PROGRESS lines and ffmpeg's
//!   -progress output; ETA is shown only once a real speed is measured;
//! - after a restart the queue is loaded paused; nothing starts by itself.

mod memory;
use crate::engine::{self, Plan};
use crate::hw::Hardware;
use crate::portable::{atomic_write, PortablePaths};
use crate::probe::{self, MediaInfo};
use crate::proc::{self, KillJob};
use crate::settings::RenderSettings;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Progress {
    /// "preflight" | "prepare" | "build_engine" | "vsdrba" | "encode" | "remux" | "verify"
    pub stage: String,
    pub stage_label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub processing: Option<ProcessingMode>,
    /// 0..=100 for the current stage, None while unknown
    pub pct: Option<f64>,
    pub frame: i64,
    pub total: i64,
    pub fps: Option<f64>,
    pub eta_secs: Option<f64>,
    pub elapsed_secs: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingMode {
    Encode,
    Upscale,
    Interpolation,
    UpscaleInterpolation,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenderSegment {
    pub start_ms: Option<i64>,
    pub end_ms: Option<i64>,
    pub saved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub input: String,
    pub file_name: String,
    pub output: String,
    pub created_at: String,
    pub started_at: Option<String>,
    pub finished_at: Option<String>,
    pub status: Status,
    pub settings: RenderSettings,
    #[serde(default)]
    pub(crate) prepared_tracks: Option<crate::passthrough::PreparedTracks>,
    pub media: MediaInfo,
    /// summary for the list: "1280×720 → 2560×1440"
    pub summary: String,
    pub backend: String,
    #[serde(default)]
    pub backend_override: Option<String>,
    pub progress: Option<Progress>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub segments: Vec<RenderSegment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_segment: Option<usize>,
    pub error: Option<String>,
    pub note: Option<String>,
    pub log_path: Option<String>,
    pub output_size: Option<u64>,
    #[serde(default,skip_deserializing,skip_serializing_if="Option::is_none")]
    pub output_warning: Option<String>,
    #[serde(default,skip_deserializing)]
    pub resume_status: Option<String>,
    #[serde(default)]
    pub verified_output: Option<VerifiedOutput>,
    #[serde(default)]
    pub peak_vram_bytes: Option<u64>,
    #[serde(default)]
    pub comparison: bool,
    #[serde(default)]
    pub preview_clip: bool,
    #[serde(default)]
    pub native_status: Option<String>,
    #[serde(default)]
    pub reused_frames: Option<(i64, i64)>,
    #[serde(default)]
    pub damage_spots: u32,
    #[serde(default)]
    pub paused: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifiedOutput {
    width: i64, height: i64, fps: f64, audio: usize, subtitles: usize,
    chapters: u32, attachments: u32, deep: bool,
}

pub fn resume_status(r: &RenderSettings, m: &MediaInfo) -> &'static str {
    if m.is_image || m.is_cbz { return "unsupported"; }
    if !r.chunked_resume { return "off"; }
    let duration = engine::effective_duration_ms(r, m).unwrap_or_default();
    if duration < 120_000 { return "short"; }
    if engine::rife_active_for_media(r, m).0 && !engine::uses_external_interpolation(r)
        && !(r.trim_enabled && !r.multi_trim_ranges.is_empty()) {
        let start = if r.trim_enabled { r.trim_start_sec.max(0.0) } else { 0.0 };
        let end = duration as f64 / 1000.0;
        let zones: Vec<_> = engine::effective_rife_exclude_zones(r, m).into_iter()
            .map(|(a,b)| ((a-start).clamp(0.0,end), (b-start).clamp(0.0,end)))
            .filter(|(a,b)| b-a > 0.5).collect();
        if !zones.is_empty() && !(zones.len()==1 && zones[0].0<=0.25 && zones[0].1+0.25>=end) {
            return "zones";
        }
    }
    "available"
}

impl Job {
    fn counts_in_batch(&self, cancelled: bool) -> bool {
        !cancelled && !self.is_preview()
    }

    fn is_preview(&self) -> bool {
        self.comparison || self.preview_clip
    }
}

#[derive(Default)]
pub(crate) struct Current {
    pub id: String,
    pub kill: Option<Arc<KillJob>>,
    pub cancelled: Arc<AtomicBool>,
    pub paused: Arc<AtomicBool>,
    pub paused_accum_ms: Arc<AtomicU64>,
    pub resume_gen: Arc<AtomicU64>,
    pub pause_started: Option<Instant>,
    pub pids: Vec<u32>,
    pub active_media_path: Option<PathBuf>,
    pub preview_jpg_path: Option<PathBuf>,
    pub texture_token: Option<String>,
    pub texture_encoding: bool,
    pub out_fps: (i64, i64),
    pub duration_ms: i64,
}

struct PreparedSource {
    path: PathBuf,
    stamp: (u64, std::time::SystemTime),
    media: MediaInfo,
}
fn source_stamp(path:&Path)->Option<(u64,std::time::SystemTime)>{
    let meta=std::fs::metadata(path).ok()?;
    Some((meta.len(),meta.modified().ok()?))
}

pub struct Queue {
    prepared: Mutex<Option<PreparedSource>>,
    pub jobs: Mutex<Vec<Job>>,
    running: AtomicBool,
    running_secondary: AtomicBool,
    holds: Mutex<std::collections::BTreeSet<String>>,
    stop_after_current: AtomicBool,
    pub(crate) current: Mutex<Option<Current>>,
    pub(crate) current_secondary: Mutex<Option<Current>>,
    pub hw: Mutex<Option<Hardware>>,
    pub live_frames: Mutex<std::collections::HashMap<String, crate::preview::LiveJobFrame>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QueueSnapshot {
    pub pause_reasons: Vec<String>,
    pub jobs: Vec<Job>,
    pub running: bool,
    pub paused: bool,
    pub stop_after_current: bool,
}

impl Queue {
    pub fn load(paths: &PortablePaths) -> Self {
        let en = crate::settings::is_english(&crate::settings::load(paths).language);
        let mut jobs: Vec<Job> = std::fs::read_to_string(paths.queue_file())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        for j in jobs.iter_mut() {
            crate::settings::normalize_render(&mut j.settings);
            j.paused = false;
            // Preserve history when a result has been moved or edited outside Studio.
            if j.status == Status::Done && !j.output.is_empty() && !j.settings.container.starts_with("seq_")
                && !j.output.starts_with(r"\\") && !j.output.starts_with("//") {
                j.output_warning = match std::fs::metadata(&j.output) {
                    Ok(info) if info.is_file() && j.output_size.is_none_or(|n| n == info.len()) => None,
                    Ok(_) => Some(if en {"Output changed since verification"} else {"После проверки файл изменился"}.into()),
                    Err(_) => Some(if en {"Output unavailable at the saved path"} else {"Результат недоступен по сохранённому пути"}.into()),
                };
            }
            if j.status == Status::Running {
                j.status = Status::Queued;
                j.progress = None;
                j.note = Some(if resume_status(&j.settings, &j.media) == "available" {
                    if en {
                        "Interrupted on exit; compatible checkpoints will be verified before reuse.".into()
                    } else {
                        "Прервано при закрытии; сохранённые сегменты будут проверены перед продолжением.".into()
                    }
                } else if en {
                    "Interrupted when the app closed; will restart from the beginning.".into()
                } else {
                    "Прервано при закрытии приложения; запустится заново с начала.".into()
                });
            }
        }
        Self {
            jobs: Mutex::new(jobs),
            running: AtomicBool::new(false),
            running_secondary: AtomicBool::new(false),
            holds: Mutex::default(),
            stop_after_current: AtomicBool::new(false),
            current: Mutex::new(None),
            current_secondary: Mutex::new(None),
            hw: Mutex::new(None),
            prepared: Mutex::new(None),
            live_frames: Mutex::new(std::collections::HashMap::new()),
        }
    }

    pub fn snapshot(&self) -> QueueSnapshot {
        let paused = self
            .current
            .lock()
            .unwrap()
            .as_ref()
            .map(|c| c.paused.load(Ordering::SeqCst))
            .or_else(|| {
                self.current_secondary
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|c| c.paused.load(Ordering::SeqCst))
            })
            .unwrap_or(false);
        let any_running = self.running.load(Ordering::SeqCst) || self.running_secondary.load(Ordering::SeqCst);
        let pause_reasons = self.holds.lock().unwrap().iter()
            .map(|s| s.split(':').next().unwrap_or(s).to_owned()).collect();
        QueueSnapshot {
            pause_reasons,
            jobs: self.jobs.lock().unwrap().iter().cloned().map(|mut j| {
                if matches!(j.status, Status::Running | Status::Queued) {
                    j.resume_status = Some(resume_status(&j.settings,&j.media).to_owned());
                }
                j
            }).collect(),
            running: any_running,
            paused,
            stop_after_current: self.stop_after_current.load(Ordering::SeqCst),
        }
    }

    pub fn persist(&self, paths: &PortablePaths) {
        let jobs = self.jobs.lock().unwrap().clone();
        if let Ok(json) = serde_json::to_vec_pretty(&jobs) {
            let _ = atomic_write(&paths.queue_file(), &json);
        }
    }

    fn update<F: FnOnce(&mut Job)>(&self, id: &str, f: F) {
        if let Some(j) = self.jobs.lock().unwrap().iter_mut().find(|j| j.id == id) {
            f(j);
        }
    }

    pub(crate) fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst) || self.running_secondary.load(Ordering::SeqCst)
    }

    pub fn reserved_outputs(&self) -> Vec<PathBuf> {
        self.jobs
            .lock()
            .unwrap()
            .iter()
            .filter(|j| matches!(j.status, Status::Queued | Status::Running))
            .map(|j| PathBuf::from(&j.output))
            .collect()
    }

    pub(crate) fn update_current_slot<F: FnOnce(&mut Current)>(&self, job_id: &str, f: F) {
        for slot in [&self.current, &self.current_secondary] {
            let mut guard = slot.lock().unwrap();
            if let Some(c) = guard.as_mut().filter(|c| c.id == job_id) {
                f(c);
                return;
            }
        }
    }

    pub fn find_current_media_info(
        &self,
        job_id: &str,
    ) -> Option<(Option<PathBuf>, Option<PathBuf>, (i64, i64), i64)> {
        for slot in [&self.current, &self.current_secondary] {
            let guard = slot.lock().unwrap();
            if let Some(c) = guard.as_ref().filter(|c| c.id == job_id) {
                return Some((
                    c.active_media_path.clone(),
                    c.preview_jpg_path.clone(),
                    c.out_fps,
                    c.duration_ms,
                ));
            }
        }
        None
    }

    pub fn texture_stream(&self, job_id: &str) -> Option<(String, bool)> {
        [&self.current, &self.current_secondary].into_iter().find_map(|slot| {
            let slot = slot.lock().unwrap();
            let current = slot.as_ref().filter(|current| current.id == job_id)?;
            Some((current.texture_token.clone()?, current.texture_encoding))
        })
    }
}

pub fn set_taskbar_progress(app: &AppHandle, status: ProgressBarStatus, pct: Option<f64>) {
    if let Some(win) = app.get_webview_window("main") {
        let progress = pct.map(|p| (p.round() as i64).clamp(0, 100) as u64);
        let _ = win.set_progress_bar(ProgressBarState {
            status: Some(status),
            progress,
        });
    }
}

fn register_stage_pids(app: &AppHandle, id: &str, kill: Arc<KillJob>, pids: &[u32]) {
    attach_stage(&app.state::<Queue>(), id, kill, pids);
}

fn attach_stage(q: &Queue, id: &str, kill: Arc<KillJob>, pids: &[u32]) {
    q.update_current_slot(id, |c| {
        c.pids = pids.to_vec();
        if c.cancelled.load(Ordering::SeqCst) {
            kill.terminate();
        } else if c.paused.load(Ordering::SeqCst) && !pids.is_empty() {
            proc::set_process_tree_suspended(pids, true);
        }
        c.kill = Some(kill);
    });
}

pub fn emit_queue(app: &AppHandle) {
    let q = app.state::<Queue>();
    let _ = app.emit("queue-changed", q.snapshot());
}

pub(crate) fn save_and_emit(app: &AppHandle) {
    let q = app.state::<Queue>();
    q.persist(&app.state::<PortablePaths>());
    let _ = app.emit("queue-changed", q.snapshot());
}

fn now() -> String {
    jiff::Zoned::now().strftime("%Y-%m-%dT%H:%M:%S%.f%:z").to_string()
}

fn fmt_tc_short(sec: f64) -> String {
    let total = sec.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

pub fn job_summary(settings: &RenderSettings, plan: &Plan) -> String {
    let c = &plan.chain;
    let mut summary = if !settings.upscale_enabled && c.source_w == c.final_w && c.source_h == c.final_h {
        format!("{}×{} (1×)", c.final_w, c.final_h)
    } else {
        format!("{}×{} → {}×{}", c.source_w, c.source_h, c.final_w, c.final_h)
    };
    if settings.rife.enabled && !plan.rife_skipped_high_fps {
        let rtag = engine::interpolation_name(settings);
        summary.push_str(&format!(", {rtag} ×{}", engine::format_rife_factor(&settings.rife)));
    }
    if settings.temporal.enabled {
        summary.push_str(", Temporal Fix");
    }
    if settings.trim_enabled && !settings.multi_trim_ranges.is_empty() {
        summary.push_str(&format!(", Highlights ({})", settings.multi_trim_ranges.len()));
    } else if settings.trim_enabled && (settings.trim_start_sec > 0.001 || settings.trim_end_sec > 0.001) {
        let start_s = fmt_tc_short(settings.trim_start_sec);
        let end_s = if settings.trim_end_sec > 0.001 {
            fmt_tc_short(settings.trim_end_sec)
        } else {
            "end".into()
        };
        summary.push_str(&format!(", [{start_s}..{end_s}]"));
    }
    if settings.crop.enabled && settings.crop.w >= 16 && settings.crop.h >= 16 {
        summary.push_str(", Crop");
    }
    if settings.descaling_height >= 360 {
        summary.push_str(&format!(", Descale {}p", settings.descaling_height));
    }
    if settings.restore.enabled {
        summary.push_str(", Restore");
    }
    if settings.mastering.deband {
        summary.push_str(", Deband");
    }
    if crate::lut::has_active_color_grade(&settings.mastering) {
        summary.push_str(", LUT");
    }
    summary
}

pub fn make_job(
    input: &str,
    media: MediaInfo,
    settings: RenderSettings,
    plan: &Plan,
    output: PathBuf,
) -> Job {
    let summary = job_summary(&settings, plan);
    Job {
        id: uuid::Uuid::new_v4().to_string(),
        input: input.to_string(),
        file_name: media.file_name.clone(),
        output: output.to_string_lossy().into_owned(),
        created_at: now(),
        started_at: None,
        finished_at: None,
        status: Status::Queued,
        settings,
        prepared_tracks: None,
        media,
        summary,
        backend: plan.backend_label.clone(),
        backend_override: None,
        progress: None,
        segments: Vec::new(),
        active_segment: None,
        error: None,
        note: None,
        log_path: None,
        output_size: None, output_warning: None, verified_output: None, resume_status: None,
        peak_vram_bytes: None,
        comparison: false,
        preview_clip: false,
        native_status: None,
        reused_frames: None,
        damage_spots: 0,
        paused: false,
    }
}

// ---- control ------------------------------------------------------------

pub fn start(app: &AppHandle) {
    start_workers(app, true);
}

pub fn start_comparison(app: &AppHandle) {
    start_workers(app, false);
}

fn start_workers(app: &AppHandle, allow_parallel: bool) {
    let components = app.state::<crate::components::ComponentManager>();
    let _gate = components.removal_gate.lock().unwrap();
    if components.engine_busy() {return;}
    let q = app.state::<Queue>();
    let bench = app.state::<crate::commands::BenchmarkState>();
    let gpu_gate = bench.cancel.lock().unwrap();
    if bench.running.load(Ordering::SeqCst) { return; }
    q.stop_after_current.store(false, Ordering::SeqCst);
    let start_primary = !q.running.swap(true, Ordering::SeqCst);
    drop(gpu_gate);
    if start_primary {
        emit_queue(app);
        let app_p = app.clone();
        tauri::async_runtime::spawn(async move {
            worker(app_p, false, None).await;
        });
    } else {
        emit_queue(app);
    }

    // Feature #40: Spawn parallel secondary GPU worker when `multi_gpu_mode == "dual_workers"` and >= 2 GPUs exist
    let paths = app.state::<PortablePaths>();
    let cfg = crate::settings::load(&paths);
    if allow_parallel && cfg.multi_gpu_mode == "dual_workers" {
        let sec_gpu_id = q
            .hw
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|hw| {
                if hw.gpus.len() >= 2 {
                    hw.gpus
                        .iter()
                        .find(|g| g.id != cfg.device && !g.default)
                        .or_else(|| hw.gpus.get(1))
                        .map(|g| g.id.clone())
                } else {
                    None
                }
            });
        let queued_cnt = q.jobs.lock().unwrap().iter().filter(|j| j.status == Status::Queued).count();
        if let Some(gpu2_id) = sec_gpu_id {
            if queued_cnt >= 2 && !q.running_secondary.swap(true, Ordering::SeqCst) {
                let app_s = app.clone();
                tauri::async_runtime::spawn(async move {
                    worker(app_s, true, Some(gpu2_id)).await;
                });
            }
        }
    }
}

/// Automatically pauses/resumes active GPU rendering when a game is detected (`Feature #41`).
pub fn set_game_pause(app: &AppHandle, game_active: bool) {
    let _ = change_hold(app, "game", Some(game_active));
}

pub fn toggle_pause(app: &AppHandle) -> Result<bool, String> {
    change_hold(app, "manual", None)
}

fn change_hold(app: &AppHandle, reason: &str, state: Option<bool>) -> Result<bool, String> {
    let q = app.state::<Queue>();
    let mut holds = q.holds.lock().unwrap();
    let enabled = state.unwrap_or_else(|| !holds.contains(reason));
    if enabled == holds.contains(reason) { return Ok(!holds.is_empty()); }
    if enabled { holds.insert(reason.to_string()); } else { holds.remove(reason); }
    let paused = !holds.is_empty();
    let mut toggled_slots: Vec<(String, Vec<u32>)> = Vec::new();
    let mut next_paused_opt: Option<bool> = None;

    for slot in [&q.current, &q.current_secondary] {
        let mut guard = slot.lock().unwrap();
        if let Some(c) = guard.as_mut() {
            let next = *next_paused_opt.get_or_insert(paused);
            if c.paused.load(Ordering::SeqCst) == next { continue; }
            c.paused.store(next, Ordering::SeqCst);
            if next {
                if c.pause_started.is_none() {
                    c.pause_started = Some(Instant::now());
                }
            } else {
                if let Some(ps) = c.pause_started.take() {
                    c.paused_accum_ms
                        .fetch_add(ps.elapsed().as_millis() as u64, Ordering::SeqCst);
                }
                c.resume_gen.fetch_add(1, Ordering::SeqCst);
            }
            toggled_slots.push((c.id.clone(), c.pids.clone()));
        }
    }

    let Some(next_paused) = next_paused_opt else {
        holds.clear();
        let en = crate::settings::is_english(&crate::settings::load(&app.state::<PortablePaths>()).language);
        return Err(if en {
            "No active render job to pause.".into()
        } else {
            "Нет активного задания для паузы.".into()
        });
    };


    let mut cur_pct = None;
    for (id, pids) in toggled_slots {
        if !pids.is_empty() {
            proc::set_process_tree_suspended(&pids, next_paused);
        }
        q.update(&id, |j| {
            j.paused = next_paused;
            if cur_pct.is_none() {
                cur_pct = j.progress.as_ref().and_then(|p| p.pct);
            }
        });
    }

    drop(holds);
    if next_paused {
        set_taskbar_progress(app, ProgressBarStatus::Paused, Some(cur_pct.unwrap_or(5.0).max(1.0)));
    } else if cur_pct.is_some() {
        set_taskbar_progress(app, ProgressBarStatus::Normal, cur_pct);
    } else {
        set_taskbar_progress(app, ProgressBarStatus::Indeterminate, None);
    }

    save_and_emit(app);
    Ok(next_paused)
}

pub fn stop_after_current(app: &AppHandle) {
    let q = app.state::<Queue>();
    let has_current = q.current.lock().unwrap().is_some() || q.current_secondary.lock().unwrap().is_some();
    if has_current {
        q.stop_after_current.store(true, Ordering::SeqCst);
    } else {
        q.running.store(false, Ordering::SeqCst);
        q.running_secondary.store(false, Ordering::SeqCst);
    }
    emit_queue(app);
}

fn cancel_active(q: &Queue, id: &str) -> bool {
    let mut matched = false;
    q.update_current_slot(id, |c| {
        matched = true;
        c.cancelled.store(true, Ordering::SeqCst);
        if c.paused.swap(false, Ordering::SeqCst) && !c.pids.is_empty() {
            proc::set_process_tree_suspended(&c.pids, false);
        }
        if let Some(kill) = &c.kill { kill.terminate(); }
    });
    matched
}

pub fn cancel(app: &AppHandle, id: &str) {
    let q = app.state::<Queue>();
    if cancel_active(&q, id) { return; }
    q.update(id, |j| {
        if j.status == Status::Queued {
            j.status = Status::Cancelled;
            j.finished_at = Some(now());
        }
    });
    save_and_emit(app);
}

pub fn retry(app: &AppHandle, id: &str) {
    let q = app.state::<Queue>();
    let reserved = q.reserved_outputs();
    let paths = app.state::<PortablePaths>();
    let hw = q.hw.lock().unwrap().clone().unwrap_or_default();
    let app_settings = crate::settings::load(&paths);
    q.update(id, |j| {
        if matches!(j.status, Status::Failed | Status::Cancelled | Status::Done) {
            let mut cfg = app_settings.clone();
            if let Some(backend) = &j.backend_override {
                cfg.backend.clone_from(backend);
            }
            // a new output name: the earlier result (if any) is kept untouched
            let plan = if j.is_preview() {
                engine::plan_preview(&j.settings, &cfg, &j.media, &paths, &hw)
            } else {
                engine::plan(&j.settings, &cfg, &j.media, &paths, &hw)
            };
            if let Ok(out) = engine::output_path(&j.settings, &j.media, &plan, &reserved) {
                j.output = out.to_string_lossy().into_owned();
            }
            j.backend = plan.backend_label.clone();
            j.summary = job_summary(&j.settings, &plan);
            j.status = Status::Queued;
            j.paused = false;
            j.error = None;
            j.note = None;
            j.segments.clear();
            j.active_segment = None;
            j.progress = None;
            j.started_at = None;
            j.finished_at = None;
            j.output_size = None;
            j.output_warning = None;
            j.verified_output = None;
            j.peak_vram_bytes = None;
            j.native_status = None;
            j.reused_frames = None;
            j.damage_spots = 0;
        }
    });
    if !q.running.load(Ordering::SeqCst) {
        set_taskbar_progress(app, ProgressBarStatus::None, None);
    }
    save_and_emit(app);
}

pub(crate) fn chunk_dir_for_job(paths: &PortablePaths, job: &Job) -> PathBuf {
    use sha2::{Digest, Sha256};
    let hash_hex = hex::encode(Sha256::digest(job.id.as_bytes()));
    paths.temp.join(format!("chunks_v2_{}", &hash_hex[..24]))
}

fn matching_checkpoint(file:&Path, marker:&Path) -> bool {
    let Ok(digest)=std::fs::read_to_string(marker) else {return false;};
    digest.len()==64 && crate::components::sha256_file(file).is_ok_and(|hash|hash==digest)
}

fn checkpoint_source_hash(source: &Path) -> Result<String, String> {
    if !source.is_dir() {
        return crate::components::sha256_file(source);
    }
    use sha2::{Digest, Sha256};
    let sequence = crate::manga::detect_folder_sequence(source)
        .ok_or_else(|| format!("Image sequence unavailable: {}", source.display()))?;
    let mut hash = Sha256::new();
    hash.update(sequence.pattern.as_bytes());
    hash.update(sequence.start_number.to_le_bytes());
    for frame in sequence.files {
        hash.update(crate::components::sha256_file(&frame)?.as_bytes());
    }
    Ok(hex::encode(hash.finalize()))
}

pub fn remove(app: &AppHandle, id: &str) {
    let q = app.state::<Queue>();
    let paths = app.state::<PortablePaths>();
    let eff_paths = paths.with_effective_temp(&crate::settings::load(&paths).custom_temp_dir);
    let mut removed_dirs = Vec::new();
    q.jobs.lock().unwrap().retain(|j| {
        if j.id == id && j.status != Status::Running {
            removed_dirs.push(chunk_dir_for_job(&paths, j));
            removed_dirs.push(chunk_dir_for_job(&eff_paths, j));
            false
        } else {
            true
        }
    });
    for d in removed_dirs {
        let _ = std::fs::remove_dir_all(d);
    }
    if !q.running.load(Ordering::SeqCst) {
        set_taskbar_progress(app, ProgressBarStatus::None, None);
    }
    save_and_emit(app);
}

pub fn clear_finished(app: &AppHandle) {
    let q = app.state::<Queue>();
    let paths = app.state::<PortablePaths>();
    let eff_paths = paths.with_effective_temp(&crate::settings::load(&paths).custom_temp_dir);
    let mut removed_dirs = Vec::new();
    q.jobs.lock().unwrap().retain(|j| {
        if matches!(j.status, Status::Queued | Status::Running) {
            true
        } else {
            removed_dirs.push(chunk_dir_for_job(&paths, j));
            removed_dirs.push(chunk_dir_for_job(&eff_paths, j));
            false
        }
    });
    for d in removed_dirs {
        let _ = std::fs::remove_dir_all(d);
    }
    if !q.running.load(Ordering::SeqCst) {
        set_taskbar_progress(app, ProgressBarStatus::None, None);
    }
    save_and_emit(app);
}

pub(crate) fn move_queued_in_slice(jobs: &mut [Job], id: &str, delta: i32) -> bool {
    if delta == 0 {
        return false;
    }
    let Some(i) = jobs.iter().position(|j| j.id == id) else {
        return false;
    };
    if jobs[i].status != Status::Queued {
        return false;
    }
    let target = if delta < 0 {
        (0..i).rev().find(|&k| jobs[k].status == Status::Queued)
    } else {
        ((i + 1)..jobs.len()).find(|&k| jobs[k].status == Status::Queued)
    };
    if let Some(t) = target {
        jobs.swap(i, t);
        true
    } else {
        false
    }
}

pub fn move_job(app: &AppHandle, id: &str, delta: i32) {
    let q = app.state::<Queue>();
    let moved = {
        let mut jobs = q.jobs.lock().unwrap();
        move_queued_in_slice(&mut jobs, id, delta)
    };
    if moved {
        save_and_emit(app);
    }
}

pub fn update_queued_job(app: &AppHandle, id: &str, mut new_render: RenderSettings) -> Result<(), String> {
    crate::settings::normalize_render(&mut new_render);
    let q = app.state::<Queue>();
    let paths = app.state::<PortablePaths>();
    let app_settings = crate::settings::load(&paths);
    let en = crate::settings::is_english(&app_settings.language);
    let hw = q.hw.lock().unwrap().clone().unwrap_or_default();

    let existing_media = {
        let jobs = q.jobs.lock().unwrap();
        let Some(j) = jobs.iter().find(|j| j.id == id) else {
            return Err(if en { "Job not found.".into() } else { "Задание не найдено.".into() });
        };
        if j.status != Status::Queued {
            return Err(if en {
                "Only queued jobs can be edited.".into()
            } else {
                "Изменять настройки можно только у ожидающих заданий в очереди.".into()
            });
        }
        (j.media.clone(), PathBuf::from(&j.output), j.is_preview())
    };

    let plan = if existing_media.2 {
        engine::plan_preview(&new_render, &app_settings, &existing_media.0, &paths, &hw)
    } else {
        engine::plan(&new_render, &app_settings, &existing_media.0, &paths, &hw)
    };
    if !plan.errors.is_empty() {
        return Err(plan.errors.join("\n"));
    }

    let others: Vec<PathBuf> = q
        .reserved_outputs()
        .into_iter()
        .filter(|p| !p.as_os_str().eq_ignore_ascii_case(existing_media.1.as_os_str()))
        .collect();
    let out_path = engine::output_path(&new_render, &existing_media.0, &plan, &others)?;

    q.update(id, |j| {
        if j.status == Status::Queued {
            j.summary = job_summary(&new_render, &plan);
            j.backend = plan.backend_label.clone();
            j.output = out_path.to_string_lossy().into_owned();
            j.backend_override = None;
            if j.settings.container != new_render.container {
                j.prepared_tracks = None;
            }
            j.settings = new_render;
        }
    });
    save_and_emit(app);
    Ok(())
}

pub fn add(app: &AppHandle, new_jobs: Vec<Job>) {
    let q = app.state::<Queue>();
    q.jobs.lock().unwrap().extend(new_jobs);
    save_and_emit(app);
}

// ---- worker ---------------------------------------------------------------

async fn worker(app: AppHandle, is_secondary: bool, device_override: Option<String>) {
    let mut done_in_batch = 0usize;
    let mut failed_in_batch = 0usize;
    let mut stopped_early = false;
    let mut last_done_output: Option<PathBuf> = None;

    // Lightweight GPU thermal limiter loop (Feature #23: Quiet Night Mode — primary worker)
    let thermal_stop = Arc::new(AtomicBool::new(false));
    if !is_secondary {
        let app_th = app.clone();
        let th_stop = thermal_stop.clone();
        tauri::async_runtime::spawn(async move {
            loop {
                tokio::time::sleep(std::time::Duration::from_millis(2000)).await;
                if th_stop.load(Ordering::SeqCst) {
                    break;
                }
                let q_state = app_th.state::<Queue>();
                if !q_state.current.lock().unwrap().as_ref().is_some_and(|c|
                    !c.paused.load(Ordering::SeqCst) && !c.cancelled.load(Ordering::SeqCst) && !c.pids.is_empty()) {
                    continue;
                }
                let cfg=crate::settings::load(app_th.state::<PortablePaths>().inner());
                if !cfg.thermal_limit_enabled {continue;}
                let Some(hw) = q_state.hw.lock().unwrap().clone() else { continue };
                let dev = cfg.device.clone();
                let temp_opt = tokio::task::spawn_blocking(move || crate::gpu_telemetry::sample(&hw, &dev))
                    .await
                    .ok()
                    .flatten()
                    .and_then(|t| t.temp_c);
                if let Some(temp_c) = temp_opt {
                    let limit = cfg.thermal_limit_c.clamp(60, 92);
                    if temp_c >= limit {
                        if change_hold(&app_th,"thermal",Some(true)).is_ok() {
                            let delay=750+u64::from(temp_c.saturating_sub(limit).min(6))*250;
                            tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                            let _ = change_hold(&app_th,"thermal",Some(false));
                        }
                    }
                }
            }
        });
    }

    loop {
        let q = app.state::<Queue>();
        let flag_active = if is_secondary {
            q.running_secondary.load(Ordering::SeqCst)
        } else {
            q.running.load(Ordering::SeqCst)
        };
        if !flag_active {
            stopped_early = true;
            break;
        }
        let paths_chk = app.state::<PortablePaths>().inner().clone();
        let cfg_chk = crate::settings::load(&paths_chk);
        let en = crate::settings::is_english(&cfg_chk.language);

        // Feature #56: Low-Disk Auto-Pause Guard before starting the next queued job
        if cfg_chk.low_disk_guard_gb > 0 {
            let next_out_opt = q
                .jobs
                .lock()
                .unwrap()
                .iter()
                .find(|j| j.status == Status::Queued)
                .map(|j| PathBuf::from(&j.output));
            if let Some(next_out) = next_out_opt {
                let threshold_bytes = (cfg_chk.low_disk_guard_gb as u64) * 1_000_000_000;
                let temp_dir = paths_chk.effective_temp(&cfg_chk.custom_temp_dir);
                let out_parent = next_out.parent().unwrap_or(&paths_chk.data).to_path_buf();
                let low_hit = [temp_dir, out_parent]
                    .into_iter()
                    .find_map(|d| proc::free_space(&d).filter(|&b| b < threshold_bytes).map(|b| (d, b)));
                if let Some((low_dir, free_b)) = low_hit {
                    if is_secondary {
                        q.running_secondary.store(false, Ordering::SeqCst);
                    } else {
                        q.running.store(false, Ordering::SeqCst);
                        set_taskbar_progress(&app, ProgressBarStatus::Paused, Some(100.0));
                    }
                    stopped_early = true;
                    let free_gb = (free_b as f64 / 1e9 * 10.0).round() / 10.0;
                    let warn_msg = if en {
                        format!(
                            "Queue auto-paused: low free disk space ({free_gb:.1} GB < {} GB guard) on {}",
                            cfg_chk.low_disk_guard_gb,
                            low_dir.display()
                        )
                    } else {
                        format!(
                            "Очередь автоматически остановлена: мало места на диске ({free_gb:.1} ГБ < порога {} ГБ) в {}",
                            cfg_chk.low_disk_guard_gb,
                            low_dir.display()
                        )
                    };
                    let _ = app.emit(
                        "low-disk-warning",
                        serde_json::json!({
                            "path": low_dir.to_string_lossy(),
                            "free_gb": free_gb,
                            "threshold_gb": cfg_chk.low_disk_guard_gb,
                            "message": warn_msg,
                        }),
                    );
                    if !is_secondary && cfg_chk.webhook_enabled {
                        let p_wh = paths_chk.clone();
                        let c_wh = cfg_chk.clone();
                        let m_wh = warn_msg.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = crate::analytics::send_completion_webhooks(&p_wh, &c_wh, &m_wh, None, en).await;
                        });
                    }
                    emit_queue(&app);
                    break;
                }
            }
        }

        // Atomically claim next Queued job so Dual-GPU workers never grab the same item
        let next = {
            let mut guard = q.jobs.lock().unwrap();
            if let Some(j) = guard.iter_mut().find(|j| j.status == Status::Queued && (!is_secondary || !j.is_preview())) {
                j.status = Status::Running;
                j.paused = false;
                j.started_at = Some(now());
                j.note = None;
                j.error = None;
                j.native_status = None;
                j.reused_frames = None;
                j.damage_spots = 0;
                j.segments.clear();
                j.active_segment = None;
                j.progress = Some(Progress {
                    stage: "prepare".into(),
                    stage_label: if en { "Preparing".into() } else { "Подготовка".into() },
                    ..Default::default()
                });
                Some(j.clone())
            } else {
                None
            }
        };
        let Some(job) = next else {
            if is_secondary {
                q.running_secondary.store(false, Ordering::SeqCst);
            } else {
                q.running.store(false, Ordering::SeqCst);
            }
            break;
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let paused = Arc::new(AtomicBool::new(false));
        let paused_accum_ms = Arc::new(AtomicU64::new(0));
        let resume_gen = Arc::new(AtomicU64::new(0));
        let held = {
        let holds = q.holds.lock().unwrap();
        let held = !holds.is_empty();
        paused.store(held, Ordering::SeqCst);
        let cur_entry = Current {
            pause_started: held.then(Instant::now),
            id: job.id.clone(),
            kill: None,
            cancelled: cancelled.clone(),
            paused: paused.clone(),
            paused_accum_ms: paused_accum_ms.clone(),
            resume_gen: resume_gen.clone(),
            ..Default::default()
        };
        if is_secondary {
            *q.current_secondary.lock().unwrap() = Some(cur_entry);
        } else {
            *q.current.lock().unwrap() = Some(cur_entry);
        }
        held
        };
        q.update(&job.id, |j| { j.paused = held; j.verified_output = None; });
        q.live_frames.lock().unwrap().remove(&job.id);
        if !is_secondary {
            set_taskbar_progress(&app, ProgressBarStatus::Indeterminate, None);
        }
        save_and_emit(&app);

        let started_inst = Instant::now();
        while paused.load(Ordering::SeqCst) && !cancelled.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
        let result = run_job(
            &app,
            &job,
            device_override.as_deref(),
            cancelled.clone(),
            paused,
            paused_accum_ms.clone(),
            resume_gen,
        )
        .await;
        let active_elapsed = (started_inst.elapsed().as_secs_f64() - paused_accum_ms.load(Ordering::SeqCst) as f64 / 1000.0).max(0.1);

        let paths_ref = app.state::<PortablePaths>().inner().clone();
        let cfg_now = crate::settings::load(&paths_ref);
        let en = crate::settings::is_english(&cfg_now.language);
        let q = app.state::<Queue>();
        if is_secondary {
            *q.current_secondary.lock().unwrap() = None;
        } else {
            *q.current.lock().unwrap() = None;
        }
        q.live_frames.lock().unwrap().remove(&job.id);
        {
            let mut holds = q.holds.lock().unwrap();
            if q.current.lock().unwrap().is_none() && q.current_secondary.lock().unwrap().is_none() {
                holds.clear();
            }
        }
        let was_cancelled = cancelled.load(Ordering::SeqCst);
        let mut stats_frames = 0u64;
        let mut stats_reused = 0u64;
        let mut stats_out_sz = 0u64;
        q.update(&job.id, |j| {
            j.paused = false;
            j.finished_at = Some(now());
            match &result {
                Ok(out) => {
                    j.status = Status::Done;
                    j.output = out.to_string_lossy().into_owned();
                    let sz = std::fs::metadata(out).ok().map(|m| m.len()).unwrap_or(0);
                    j.output_size = Some(sz);
                    stats_out_sz = sz;
                    stats_reused = j.reused_frames.map(|(r, _)| r.max(0) as u64).unwrap_or(0);
                    if let Some(p) = j.progress.as_mut() {
                        stats_frames = p.total.max(p.frame).max(0) as u64;
                        p.stage = "done".into();
                        p.stage_label = if en { "Completed".into() } else { "Готово".into() };
                        p.pct = Some(100.0);
                        p.eta_secs = None;
                    }
                }
                Err(e) if was_cancelled => {
                    let _ = e;
                    j.status = Status::Cancelled;
                    j.note = Some(if en {
                        "Cancelled. Incomplete partial file was removed.".into()
                    } else {
                        "Отменено. Незавершённый файл удалён.".into()
                    });
                }
                Err(e) => {
                    j.status = Status::Failed;
                    j.error = Some(e.clone());
                }
            }
        });
        match &result {
            Ok(out_p) if job.counts_in_batch(was_cancelled) => {
                done_in_batch += 1;
                last_done_output = Some(out_p.clone());
                // Feature #47: Record job in Studio Analytics & GPU Speedbook
                let hw_snap = q.hw.lock().unwrap().clone().unwrap_or_default();
                let gpu_name = hw_snap
                    .gpus
                    .iter()
                    .find(|g| Some(g.id.as_str()) == device_override.as_deref() || g.id == cfg_now.device)
                    .or_else(|| hw_snap.gpus.first())
                    .map(|g| g.name.clone())
                    .unwrap_or_else(|| "GPU".into());
                let model_lbl = if job.settings.upscale_enabled {
                    engine::effective_chain(&job.settings,&job.media).iter().map(|c|c.model.as_str()).collect::<Vec<_>>().join("+")
                } else {
                    "1x".into()
                };
                let src_h = job.media.video.as_ref().map(|v| v.height).unwrap_or(0);
                let out_h = engine::plan(&job.settings, &cfg_now, &job.media, &paths_ref, &hw_snap).chain.final_h;
                let media_s = engine::effective_duration_ms(&job.settings,&job.media).unwrap_or(0) as f64 / 1000.0;
                let measured = q.jobs.lock().unwrap().iter().find(|j| j.id==job.id).and_then(|j|j.verified_output.clone());
                if let Some(output) = measured {
                    if output.fps > 0.0 {stats_frames=(output.fps*media_s).round() as u64;}
                }
                let updated_analytics = crate::analytics::record_completed_job(
                    &paths_ref,
                    &gpu_name,
                    &job.backend,
                    &model_lbl,
                    &job.settings.encode.encoder,
                    src_h,
                    out_h,
                    job.settings.rife.enabled,
                    stats_frames,
                    stats_reused,
                    media_s,
                    active_elapsed,
                    stats_out_sz,
                );
                let _ = app.emit("analytics-changed", updated_analytics);
            }
            Ok(_) => {}
            Err(_) if !job.counts_in_batch(was_cancelled) => {}
            Err(_) => failed_in_batch += 1,
        }
        save_and_emit(&app);

        if q.stop_after_current.load(Ordering::SeqCst) {
            if is_secondary {
                q.running_secondary.store(false, Ordering::SeqCst);
            } else {
                q.running.store(false, Ordering::SeqCst);
                q.stop_after_current.store(false, Ordering::SeqCst);
            }
            stopped_early = true;
            emit_queue(&app);
            break;
        }
    }

    thermal_stop.store(true, Ordering::SeqCst);
    let q = app.state::<Queue>();
    let other_still_running = if is_secondary {
        q.running.load(Ordering::SeqCst)
    } else {
        q.running_secondary.load(Ordering::SeqCst)
    };
    if !other_still_running {
        crate::automation::update_tray_tooltip(&app, "Anime Upscale Studio");
        if failed_in_batch > 0 && done_in_batch == 0 {
            set_taskbar_progress(&app, ProgressBarStatus::Error, Some(100.0));
        } else {
            set_taskbar_progress(&app, ProgressBarStatus::None, None);
        }
    }
    emit_queue(&app);

    if !other_still_running && !stopped_early && (done_in_batch > 0 || failed_in_batch > 0) {
        let paths_fin = app.state::<PortablePaths>().inner().clone();
        let cfg_fin = crate::settings::load(&paths_fin);
        let en = crate::settings::is_english(&cfg_fin.language);

        // Feature #32: Telegram Bot & Discord Webhook notification with 4K frame
        if cfg_fin.webhook_enabled {
            let p_wh = paths_fin.clone();
            let c_wh = cfg_fin.clone();
            let last_out = last_done_output.clone();
            let summary_msg = if en {
                format!(
                    "Queue finished: {} succeeded, {} failed.{}",
                    done_in_batch,
                    failed_in_batch,
                    last_out
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| format!(" Latest: {}", n.to_string_lossy()))
                        .unwrap_or_default()
                )
            } else {
                format!(
                    "Очередь завершена: успешно {}, ошибок {}.{}",
                    done_in_batch,
                    failed_in_batch,
                    last_out
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .map(|n| format!(" Файл: {}", n.to_string_lossy()))
                        .unwrap_or_default()
                )
            };
            tauri::async_runtime::spawn(async move {
                let _ = crate::analytics::send_completion_webhooks(
                    &p_wh,
                    &c_wh,
                    &summary_msg,
                    last_out.as_deref(),
                    en,
                )
                .await;
            });
        }

        if done_in_batch > 0 && cfg_fin.post_queue_action != "none" && !cfg_fin.post_queue_action.is_empty() {
            let _ = app.emit(
                "queue-batch-finished",
                serde_json::json!({
                    "action": cfg_fin.post_queue_action,
                    "done": done_in_batch,
                    "failed": failed_in_batch,
                }),
            );
        }
    }
}

pub(crate) struct Ctx<'a> {
    app: &'a AppHandle,
    id: &'a str,
    started: Instant,
    paused: Arc<AtomicBool>,
    paused_accum_ms: Arc<AtomicU64>,
    resume_gen: Arc<AtomicU64>,
    log: std::sync::Mutex<std::fs::File>,
    en: bool,
}

impl Ctx<'_> {
    fn active_elapsed_secs(&self) -> f64 {
        let raw = self.started.elapsed().as_secs_f64();
        let paused_s = self.paused_accum_ms.load(Ordering::SeqCst) as f64 / 1000.0;
        (raw - paused_s).max(0.0)
    }

    fn set(&self, stage: &str, label: &str, pct: Option<f64>, frame: i64, total: i64, fps: Option<f64>, eta: Option<f64>) {
        self.set_processing(stage, label, pct, frame, total, fps, eta, None);
    }

    fn set_processing(&self, stage: &str, label: &str, pct: Option<f64>, frame: i64, total: i64,
        fps: Option<f64>, eta: Option<f64>, processing: Option<ProcessingMode>) {
        let q = self.app.state::<Queue>();
        let elapsed = self.active_elapsed_secs();
        q.update(self.id, |j| {
            let processing = processing.or_else(|| {
                if matches!(stage, "remux" | "verify") {
                    j.progress.as_ref().and_then(|progress| progress.processing)
                } else {
                    None
                }
            });
            j.progress = Some(Progress {
                stage: stage.into(),
                stage_label: label.into(),
                processing,
                pct,
                frame,
                total,
                fps,
                eta_secs: eta,
                elapsed_secs: elapsed,
            });
        });
        if self.paused.load(Ordering::SeqCst) {
            set_taskbar_progress(self.app, ProgressBarStatus::Paused, Some(pct.unwrap_or(5.0).max(1.0)));
        } else if stage == "prepare" || stage == "build_engine" || stage == "verify" || pct.is_none() {
            set_taskbar_progress(self.app, ProgressBarStatus::Indeterminate, None);
        } else {
            set_taskbar_progress(self.app, ProgressBarStatus::Normal, pct);
        }
        let tip = match (pct, fps) {
            (Some(p_val), Some(f_val)) => format!("Anime Upscale Studio — {:.0}% · {:.1} fps", p_val, f_val),
            (Some(p_val), None) => format!("Anime Upscale Studio — {:.0}% ({label})", p_val),
            _ => format!("Anime Upscale Studio — {label}"),
        };
        crate::automation::update_tray_tooltip(self.app, &tip);
        let p = q.jobs.lock().unwrap().iter().find(|j| j.id == self.id).and_then(|j| j.progress.clone());
        let _ = self.app.emit("job-progress", serde_json::json!({ "id": self.id, "progress": p }));
    }

    fn log(&self, line: &str) {
        use std::io::Write;
        if let Ok(mut f) = self.log.lock() {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn cleanup(paths: &[&Path]) {
    for p in paths {
        let _ = std::fs::remove_file(p);
    }
}

async fn run_job(
    app: &AppHandle,
    job: &Job,
    device_override: Option<&str>,
    cancelled: Arc<AtomicBool>,
    paused: Arc<AtomicBool>,
    paused_accum_ms: Arc<AtomicU64>,
    resume_gen: Arc<AtomicU64>,
) -> Result<PathBuf, String> {
    let raw_paths = app.state::<PortablePaths>().inner().clone();
    let mut app_settings = crate::settings::load(&raw_paths);
    if let Some(backend) = &job.backend_override {
        app_settings.backend = backend.clone();
    }
    let paths = raw_paths.with_effective_temp(&app_settings.custom_temp_dir);
    let en = crate::settings::is_english(&app_settings.language);
    let hw = {
        let q = app.state::<Queue>();
        let cached = q.hw.lock().unwrap().clone();
        match cached {
            Some(h) => h,
            None => {
                let aji = paths.aji_exe();
                let h = tokio::task::spawn_blocking(move || crate::hw::detect(&aji, en)).await.unwrap_or_default();
                *q.hw.lock().unwrap() = Some(h.clone());
                h
            }
        }
    };
    if let Some(dev_id) = device_override {
        app_settings.device = dev_id.to_string();
        if hw.gpus.iter().find(|g| g.id == dev_id).is_some_and(|g| g.vendor != "nvidia")
            && matches!(app_settings.backend.as_str(), "tensorrt" | "tensorrt-rtx")
        {
            app_settings.backend = "auto".into();
        }
    }

    struct StopSampling(tokio::task::JoinHandle<()>);
    impl Drop for StopSampling {
        fn drop(&mut self) { self.0.abort(); }
    }
    app.state::<Queue>().update(&job.id, |current| current.peak_vram_bytes = None);
    let _vram_sampling = {
        let app = app.clone();
        let id = job.id.clone();
        let hw = hw.clone();
        let device = app_settings.device.clone();
        let paused = paused.clone();
        StopSampling(tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_millis(350));
            loop {
                tick.tick().await;
                if paused.load(Ordering::SeqCst) { continue; }
                if let Some(stats) = crate::gpu_telemetry::sample(&hw, &device) {
                    if stats.vram_total_bytes == 0 { continue; }
                    app.state::<Queue>().update(&id, |current| {
                        if current.status == Status::Running {
                            current.peak_vram_bytes = Some(current.peak_vram_bytes.unwrap_or(0).max(stats.vram_used_bytes));
                        }
                    });
                }
            }
        }))
    };

    let log_path = paths.logs.join(format!(
        "{}_{}.log",
        jiff::Zoned::now().strftime("%Y%m%d-%H%M%S"),
        &job.id[..8]
    ));
    let log_file = std::fs::File::create(&log_path)
        .map_err(|e| if en { format!("Log file: {e}") } else { format!("Лог: {e}") })?;
    app.state::<Queue>().update(&job.id, |j| j.log_path = Some(log_path.to_string_lossy().into_owned()));
    let ctx = Ctx {
        app,
        id: &job.id,
        started: Instant::now(),
        paused,
        paused_accum_ms,
        resume_gen,
        log: std::sync::Mutex::new(log_file),
        en,
    };
    ctx.log(&format!("Anime Upscale Studio {}", env!("CARGO_PKG_VERSION")));
    ctx.log(&format!("input: {}", job.input));

    // Re-probe: the file or sequence folder may have changed since it was queued.
    let input = PathBuf::from(&job.input);
    let is_seq_in = job.media.is_sequence;
    if is_seq_in {
        if !input.is_dir() {
            return Err(if en { "Image sequence folder was not found.".into() } else { "Папка секвенции кадров не найдена.".into() });
        }
    } else if !input.is_file() {
        return Err(if en { "Source file was not found.".into() } else { "Исходный файл не найден.".into() });
    }
    let ffprobe = paths.ffprobe_exe();
    let seq_fps = job.settings.sequence_fps;
    let prepared=app.state::<Queue>().prepared.lock().unwrap().take()
        .filter(|item| !is_seq_in && item.path==input && source_stamp(&input)==Some(item.stamp));
    let mut media = if let Some(item)=prepared {
        ctx.log("Using preflight metadata from background probe");
        item.media
    } else {
        let (fp, inp) = (ffprobe.clone(), input.clone());
        tokio::task::spawn_blocking(move || {
            if is_seq_in {
                crate::manga::probe_image_sequence(&fp, &inp, seq_fps, en)
            } else {
                probe::probe(&fp, &inp, en)
            }
        })
        .await
        .map_err(|e| e.to_string())??
    };
    media.source_root = job.media.source_root.clone();
    let next=app.state::<Queue>().jobs.lock().unwrap().iter()
        .find(|j|j.status==Status::Queued&&!j.media.is_sequence&&!j.media.is_image&&!j.media.is_cbz)
        .map(|j|(PathBuf::from(&j.input),j.settings.clone(),j.media.clone()));
    if let Some((path,next_render,next_media))=next {
        let models = paths.models.clone();
        let fp=ffprobe.clone();
        let handle=app.clone();
        tokio::task::spawn_blocking(move||{
            // Read only the leading model into the OS page cache. No GPU allocation.
            if next_render.upscale_enabled {
                if let Some(step)=engine::effective_chain(&next_render,&next_media).first() {
                    if let Some((file,_,_))=crate::models::resolve_model(&step.model,&models) {
                        crate::portable::warm_engine(&models,&file);
                    }
                }
            }
            if let Some(stamp)=source_stamp(&path){
                if let Ok(media)=probe::probe(&fp,&path,en){
                    if source_stamp(&path)==Some(stamp) {
                        *handle.state::<Queue>().prepared.lock().unwrap()=Some(PreparedSource{path,stamp,media});
                    }
                }
            }
        });
    }

    let plan_render = |settings: &RenderSettings, media: &MediaInfo| {
        if job.is_preview() {
            engine::plan_preview(settings, &app_settings, media, &paths, &hw)
        } else {
            engine::plan(settings, &app_settings, media, &paths, &hw)
        }
    };
    let plan = plan_render(&job.settings, &media);
    app.state::<Queue>().update(&job.id, |current| current.backend.clone_from(&plan.backend_label));
    for w in &plan.warnings {
        ctx.log(&format!("warning: {w}"));
    }
    if !plan.errors.is_empty() {
        return Err(plan.errors.join("\n"));
    }

    let mut final_out = PathBuf::from(&job.output);
    if crate::passthrough::is_video_export(&job.settings, &media)
        && !final_out.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case(&job.settings.container))
    {
        return Err(if en {
            format!("The queued output path does not match the {} container. Add this job again with the desired export format.", job.settings.container.to_uppercase())
        } else {
            format!("Расширение файла в очереди не соответствует контейнеру {}. Добавьте задание заново с нужным форматом экспорта.", job.settings.container.to_uppercase())
        });
    }

    let manifest = if !job.is_preview() && !is_seq_in && crate::passthrough::is_video_export(&job.settings, &media) {
        ctx.set("preflight", if en { "Checking source tracks" } else { "Проверка дорожек источника" }, None, 0, 0, None, None);
        let (p, r, m, approved) = (paths.clone(), job.settings.clone(), media.clone(), job.prepared_tracks.clone());
        Some(tokio::task::spawn_blocking(move || crate::passthrough::preflight(&p, &r, &m, approved.as_ref(), en))
            .await.map_err(|e| e.to_string())??)
    } else { None };
    if cancelled.load(Ordering::SeqCst) { return Err("cancelled".into()); }

    // Final name: keep the queued name unless something appeared there since.
    if final_out.exists() || final_out.as_os_str().eq_ignore_ascii_case(input.as_os_str()) {
        let others: Vec<PathBuf> = app.state::<Queue>().reserved_outputs().into_iter().filter(|p| p != &final_out).collect();
        final_out = engine::output_path(&job.settings, &media, &plan, &others)?;
        app.state::<Queue>().update(&job.id, |j| j.output = final_out.to_string_lossy().into_owned());
    }
    let out_dir = final_out
        .parent()
        .ok_or(if en { "Invalid output folder" } else { "Неверная папка результата" })?
        .to_path_buf();
    std::fs::create_dir_all(&out_dir).map_err(|e| {
        if en {
            format!("Output folder is inaccessible: {e}")
        } else {
            format!("Папка результата недоступна: {e}")
        }
    })?;
    let partial = engine::partial_path(&final_out);
    if partial.exists() {
        // a leftover of an earlier failed run of ours
        let _ = std::fs::remove_file(&partial);
    }
    let budget = crate::commands::disk_budget(&paths.temp, &out_dir, &job.settings, &media, &plan);
    if budget.temp_free.is_some_and(|free| free < budget.temp_estimate) {
        return Err(format!("{} {} ({:.2} GB)", if en { "Insufficient working space in" } else { "Недостаточно места для обработки в" },
            paths.temp.display(), budget.temp_estimate as f64 / 1e9));
    }
    // Rough free-space check: scaled by trimmed duration when trimming is active.
    if let Some(free) = proc::free_space(&out_dir) {
        let ratio = match (engine::effective_duration_ms(&job.settings, &media), media.duration_ms) {
            (Some(eff), Some(full)) if full > 0 => (eff as f64 / full as f64).clamp(0.05, 1.0),
            _ => 1.0,
        };
        let need = ((media.size_bytes as f64 * ratio) as u64).max(256 << 20);
        if free < need {
            return Err(if en {
                format!(
                    "Low disk space on output drive: {:.1} GB free, at least {:.1} GB required.",
                    free as f64 / 1e9,
                    need as f64 / 1e9
                )
            } else {
                format!(
                    "Мало места на диске результата: свободно {:.1} ГБ, нужно хотя бы {:.1} ГБ.",
                    free as f64 / 1e9,
                    need as f64 / 1e9
                )
            });
        }
    }

    if media.is_cbz {
        if let Err(e) = crate::manga::run_cbz_volume(
            &paths,
            &hw,
            &job.settings,
            &app_settings,
            &input,
            &partial,
            Some((app, ctx.id)),
            &cancelled,
            |cur_p, tot_p| {
                let pct = Some((cur_p as f64 / tot_p.max(1) as f64 * 100.0).min(99.0));
                let lbl = if en {
                    format!("Upscaling manga page {cur_p} / {tot_p}")
                } else {
                    format!("Апскейл страницы манги {cur_p} / {tot_p}")
                };
                ctx.set_processing("encode", &lbl, pct, cur_p as i64, tot_p as i64,
                    None, None, Some(ProcessingMode::Upscale));
            },
        )
        .await
        {
            cleanup(&[&partial]);
            return Err(e);
        }
        if cancelled.load(Ordering::SeqCst) {
            cleanup(&[&partial]);
            return Err("cancelled".into());
        }
        let mut target = final_out.clone();
        if target.exists() {
            let others = app.state::<Queue>().reserved_outputs();
            target = engine::output_path(&job.settings, &media, &plan, &others)?;
        }
        std::fs::rename(&partial, &target).map_err(|e| e.to_string())?;
        crate::automation::mark_watched_output(app, &target);
        ctx.log(&format!("manga output: {}", target.display()));
        return Ok(target);
    }

    if media.is_image {
        ctx.set_processing(
            "encode",
            if en { "Upscaling image & alpha channel" } else { "Апскейл изображения и альфа-канала" },
            Some(25.0),
            0,
            1,
            None,
            None,
            Some(ProcessingMode::Upscale),
        );
        if let Err(e) = run_standalone_image(
            &paths,
            &job.settings,
            &app_settings,
            &media,
            &plan,
            &partial,
            Some((app, ctx.id)),
            Some(&cancelled),
        )
        .await
        {
            cleanup(&[&partial]);
            return Err(e);
        }
        if cancelled.load(Ordering::SeqCst) {
            cleanup(&[&partial]);
            return Err("cancelled".into());
        }
        let mut target = final_out.clone();
        if target.exists() {
            let others = app.state::<Queue>().reserved_outputs();
            target = engine::output_path(&job.settings, &media, &plan, &others)?;
        }
        std::fs::rename(&partial, &target).map_err(|e| e.to_string())?;
        crate::automation::mark_watched_output(app, &target);
        if job.settings.media_server_ready {
            crate::sidecar::copy_media_server_assets_with_ffmpeg(&input, &target, Some(&paths.ffmpeg_exe()));
        }
        ctx.log(&format!("image output: {}", target.display()));
        return Ok(target);
    }

    // Optional pre-stage: sequence assembly, time trimming (incl. multi-trim), auto-crop, restoration, or HDR -> SDR
    let raw_ex_zones = engine::effective_rife_exclude_zones(&job.settings, &media);
    let trim_active = job.settings.trim_enabled
        && (job.settings.trim_start_sec > 0.001
            || job.settings.trim_end_sec > 0.001
            || !job.settings.multi_trim_ranges.is_empty());
    let multi_trim_active = job.settings.trim_enabled && !job.settings.multi_trim_ranges.is_empty();
    let tonemap_active = job.settings.color_mode == "tonemap_sdr" && engine::is_hdr_media(&media);
    let (raw_sw, raw_sh) = media.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
    let orig_crop_opt = engine::effective_crop_rect(&job.settings, raw_sw, raw_sh);
    let crop_active = orig_crop_opt.is_some();
    let (cropped_sw, cropped_sh) = orig_crop_opt.map(|(w, h, _, _)| (w, h)).unwrap_or((raw_sw, raw_sh));
    let orig_descale_dims = if !media.is_image {
        crate::wave5::effective_descaling_dims(job.settings.descaling_height, cropped_sw, cropped_sh)
    } else {
        None
    };
    let descale_active = orig_descale_dims.is_some();
    let credit_mask_active = descale_active
        && job.settings.protect_1080p_credits
        && !multi_trim_active
        && !media.is_sequence;
    let restore_active = has_active_restore(&job.settings);
    let orig_trim_offset_sec = if trim_active && !multi_trim_active {
        job.settings.trim_start_sec.max(0.0)
    } else {
        0.0
    };
    let pre_mkv = paths.temp.join(format!("{}.pre.mkv", job.id));

    let (stage_input, work_media, mut stage_settings, mut work_plan) =
        if media.is_sequence || trim_active || tonemap_active || crop_active || restore_active || descale_active {
            let pre_filtered = tonemap_active || crop_active || restore_active || descale_active;
            if let Err(e) = run_pre_stage(
                Some(&ctx), en,
                &paths,
                &input,
                &pre_mkv,
                &job.settings,
                &media,
                trim_active,
                tonemap_active,
                &cancelled,
            )
            .await
            {
                cleanup(&[&pre_mkv, &partial]);
                return Err(e);
            }
            let fp = ffprobe.clone();
            let pm = pre_mkv.clone();
            let mut probed = match tokio::task::spawn_blocking(move || probe::probe(&fp, &pm, en))
                .await
                .map_err(|e| e.to_string())?
            {
                Ok(m) => m,
                Err(e) => {
                    cleanup(&[&pre_mkv, &partial]);
                    return Err(e);
                }
            };
            probed.source_root = media.source_root.clone();
            probed.season_episode = media.season_episode;
            let mut st_set = job.settings.clone();
            if trim_active && st_set.rife.exclude_enabled {
                st_set.rife.exclude_start_sec = (st_set.rife.exclude_start_sec - orig_trim_offset_sec).max(0.0);
                st_set.rife.exclude_end_sec = (st_set.rife.exclude_end_sec - orig_trim_offset_sec).max(0.0);
            }
            st_set.trim_enabled = false;
            st_set.trim_start_sec = 0.0;
            st_set.trim_end_sec = 0.0;
            st_set.multi_trim_ranges.clear();
            st_set.crop.enabled = false;
            st_set.restore.enabled = false;
            st_set.descaling_height = 0;
            st_set.internal_force_ffv1 = credit_mask_active;
            if pre_filtered {
                st_set.deinterlace = "off".into();
            }
            if tonemap_active {
                st_set.color_mode = "preserve".into();
            }
            let wplan = plan_render(&st_set, &probed);
            (pre_mkv.clone(), probed, st_set, wplan)
        } else {
            let m_cl = media.clone();
            let wplan = plan_render(&job.settings, &m_cl);
            (input.clone(), m_cl, job.settings.clone(), wplan)
        };

    let dur_ms = work_media.duration_ms.unwrap_or(0) as i64;
    let dur_s = dur_ms as f64 / 1000.0;
    let ex_zones: Vec<(f64, f64)> = if multi_trim_active && engine::uses_external_interpolation(&stage_settings) {
        let original = media.duration_ms.unwrap_or(0) as f64 / 1000.0;
        engine::project_interpolation_zones(&raw_ex_zones, &engine::effective_trim_segments(&job.settings, original))
    } else if multi_trim_active || dur_s <= 0.5 {
        Vec::new()
    } else {
        raw_ex_zones
            .into_iter()
            .filter_map(|(s, e)| {
                let s2 = (s - orig_trim_offset_sec).clamp(0.0, dur_s);
                let e2 = (e - orig_trim_offset_sec).clamp(0.0, dur_s);
                if e2 > s2 && (engine::uses_external_interpolation(&stage_settings) || e2 > s2 + 0.5) {
                    Some((s2, e2))
                } else {
                    None
                }
            })
            .collect()
    };

    // If RIFE exclusion zone covers the entire active clip, disable RIFE cleanly instead of running it
    if stage_settings.rife.enabled
        && !engine::uses_external_interpolation(&stage_settings)
        && ex_zones.len() == 1
        && ex_zones[0].0 <= 0.25
        && ex_zones[0].1 + 0.25 >= dur_s
        && (stage_settings.upscale_enabled || stage_settings.temporal.enabled)
    {
        stage_settings.rife.enabled = false;
        work_plan = plan_render(&stage_settings, &work_media);
    }

    let conf = paths.temp.join(format!("{}.conf", job.id));
    if let Err(e) = std::fs::write(&conf, engine::conf_ini(&stage_settings, &app_settings, &work_media, &work_plan.backend, work_plan.native_fp8)) {
        cleanup(&[&pre_mkv]);
        return Err(if en { format!("Configuration write error: {e}") } else { format!("Конфигурация: {e}") });
    }

    let preview_jpg = paths.previews.join(format!("{}_live.jpg", job.id));
    let preview_jpg_tmp = paths.previews.join(format!("{}_live.jpg.tmp", job.id));
    cleanup(&[&preview_jpg, &preview_jpg_tmp]);
    let out_fps = (work_plan.out_fps_num.max(1), work_plan.out_fps_den.max(1));

    // VapourSynth sends lossless Y4M directly to the encoder.
    let (rife_eff_active, _) = engine::rife_active_for_media(&stage_settings, &work_media);
    let external_active = rife_eff_active && engine::uses_external_interpolation(&stage_settings);
    let interpolation = if external_active {
        match crate::vsdrba::InterpolationScript::new(
            &paths, &stage_input, &job.id, &stage_settings,
            &ex_zones,
        ) {
            Ok(script) => Some(script),
            Err(error) => {
                cleanup(&[&conf, &pre_mkv, &partial, &preview_jpg, &preview_jpg_tmp]);
                return Err(error);
            }
        }
    } else {
        None
    };
    let aji_input = if external_active { Path::new("pipe:0") } else { stage_input.as_path() };
    let mut stream_settings = app_settings.clone();
    if external_active { stream_settings.decoder = "cpu".into(); }

    let dur_s = dur_ms as f64 / 1000.0;
    let hybrid_exclude_active = rife_eff_active
        && !engine::uses_external_interpolation(&stage_settings)
        && dur_s > 1.5
        && !ex_zones.is_empty()
        && !(ex_zones.len() == 1 && ex_zones[0].0 <= 0.25 && ex_zones[0].1 + 0.25 >= dur_s);
    let adaptive = stage_settings.adaptive_scenes && stage_settings.upscale_enabled
        && !rife_eff_active && !stage_settings.temporal.enabled && !external_active
        && work_media.video.as_ref().is_some_and(|v| v.height>=720 && !v.vfr && !v.interlaced)
        && !engine::is_hdr_media(&work_media) && dur_ms>=15_000
        && matches!(engine::effective_chain(&stage_settings,&work_media).as_slice(), [step] if matches!(step.model.as_str(),"hd-balanced"|"hd-sharp-balanced"));
    if !stage_settings.qc_balanced_seconds.is_empty() && (!adaptive || hybrid_exclude_active) {
        cleanup(&[&pre_mkv, &conf]);
        return Err("QC repair needs compatible adaptive HD video".into());
    }
    let chunked_active = !hybrid_exclude_active
        && (adaptive || (stage_settings.chunked_resume && dur_ms >= 120_000));
    let is_seq_out = matches!(job.settings.container.as_str(), "seq_png" | "seq_webp");

    let force_remux = work_plan.needs_remux || external_active || hybrid_exclude_active || chunked_active || is_seq_out || credit_mask_active;
    let aji_out = if force_remux {
        paths.temp.join(format!("{}.aji.mkv", job.id))
    } else {
        partial.clone()
    };

    let mut chunks_cleanup_dir: Option<PathBuf> = None;

    if hybrid_exclude_active {
        let r = run_hybrid_rife_exclude(
            &ctx,
            &paths,
            &stage_settings,
            &app_settings,
            &work_media,
            &work_plan,
            &ex_zones,
            aji_input,
            &aji_out,
            &preview_jpg,
            out_fps,
            dur_ms,
            &cancelled,
        )
        .await;
        let _ = std::fs::remove_file(&conf);
        cleanup(&[&preview_jpg, &preview_jpg_tmp]);
        if let Err(e) = r {
            cleanup(&[&pre_mkv, &aji_out, &partial]);
            return Err(e);
        }
    } else if chunked_active {
        let r = run_chunked_aji(
            adaptive,
            &ctx,
            &paths,
            job,
            &stage_settings,
            &stream_settings,
            &work_media,
            &work_plan,
            aji_input,
            &aji_out,
            &conf,
            &preview_jpg,
            out_fps,
            dur_ms,
            rife_eff_active,
            &cancelled,
            interpolation.as_ref(),
        )
        .await;
        let _ = std::fs::remove_file(&conf);
        cleanup(&[&preview_jpg, &preview_jpg_tmp]);
        match r {
            Ok(cdir) => chunks_cleanup_dir = Some(cdir),
            Err(e) => {
                cleanup(&[&pre_mkv, &aji_out, &partial]);
                return Err(e);
            }
        }
    } else {
        let inv = engine::aji_args(
            &stage_settings,
            &stream_settings,
            &work_media,
            &work_plan,
            &paths,
            aji_input,
            &aji_out,
            &conf,
            force_remux,
        );
        ctx.log(&format!("conf:\n{}", std::fs::read_to_string(&conf).unwrap_or_default()));
        ctx.log(&format!("command: {}", engine::display_command(&paths.aji_exe(), &inv.args)));

        app.state::<Queue>().update_current_slot(&job.id, |c| {
            c.active_media_path = Some(aji_out.clone());
            c.preview_jpg_path = Some(preview_jpg.to_path_buf());
            c.out_fps = out_fps;
            c.duration_ms = dur_ms;
        });

        let mut exec_args = inv.args.clone();
        exec_args.extend([
            "--preview".into(),
            preview_jpg.to_string_lossy().into_owned(),
            "--preview-width".into(),
            "1920".into(),
        ]);

        // ---- engine run ----
        let estimated_frames = (dur_ms as f64 * out_fps.0 as f64 / (1000.0 * out_fps.1 as f64)).round() as i64;
        let r = if let Some(script) = interpolation.as_ref() {
            run_streamed_aji(&ctx, &paths, &exec_args, &cancelled, &stage_settings, &preview_jpg,
                out_fps, dur_ms, None, script, None, estimated_frames).await
        } else { run_aji(
            &ctx,
            &paths,
            &exec_args,
            &cancelled,
            &stage_settings,
            &preview_jpg,
            out_fps,
            dur_ms,
            rife_eff_active,
            None,
        )
        .await };
        let r = match r {
            Err(error) if force_remux && interpolation.is_none() && !is_seq_out && !cancelled.load(Ordering::SeqCst)
                && crate::vsdrba::should_spool(&error) => {
                let free=crate::gpu_telemetry::sample(&hw,&app_settings.device)
                    .map(|s|s.vram_total_bytes.saturating_sub(s.vram_used_bytes)/(1024*1024)).unwrap_or(1024);
                memory::recover(&ctx,&paths,&work_media,&work_plan,&stage_settings,&inv.args,&aji_out,
                    &preview_jpg,&cancelled,out_fps,dur_ms,free,error,(0.,100.)).await
            }
            result=>result,
        };
        let _ = std::fs::remove_file(&conf);
        cleanup(&[&preview_jpg, &preview_jpg_tmp]);
        if let Err(e) = r {
            cleanup(&[&pre_mkv, &aji_out, &partial]);
            return Err(e);
        }
    }

    if cancelled.load(Ordering::SeqCst) {
        cleanup(&[&pre_mkv, &aji_out, &partial]);
        return Err("cancelled".into());
    }

    // ---- Feature #43: Numbered frame sequence output (`seq_png` / `seq_webp`) ----
    if is_seq_out {
        ctx.set(
            "remux",
            if en { "Exporting numbered frame sequence" } else { "Экспорт нумерованной секвенции кадров" },
            Some(50.0),
            0,
            0,
            None,
            None,
        );
        let mut target = final_out.clone();
        if target.exists() {
            let others = app.state::<Queue>().reserved_outputs();
            target = engine::output_path(&job.settings, &media, &plan, &others)?;
        }
        let sequence = write_sequence(&paths, &stage_settings, &aji_out, &target).await;
        cleanup(&[&aji_out, &pre_mkv, &partial]);
        if let Some(cdir) = chunks_cleanup_dir {
            let _ = std::fs::remove_dir_all(cdir);
        }
        sequence?;
        crate::automation::mark_watched_output(app, &target);
        ctx.log(&format!("sequence output: {}", target.display()));
        return Ok(target);
    }

    // ---- final container and video post-processing ----
    if force_remux {
        let remux_lbl = if en { "Muxing container" } else { "Сборка файла" };
        ctx.set("remux", remux_lbl, Some(0.0), 0, 0, None, None);
        let trim_dur_opt = if trim_active {
            Some((dur_ms as f64 / 1000.0).max(0.1))
        } else {
            None
        };
        let credit_mask_info = if credit_mask_active {
            orig_descale_dims.map(|d| (d, (cropped_sw, cropped_sh), orig_crop_opt))
        } else {
            None
        };
        let r = run_remux(
            &ctx,
            &paths,
            &stage_settings,
            &work_media,
            &work_plan,
            &aji_out,
            &input,
            manifest.as_ref(),
            orig_trim_offset_sec,
            trim_dur_opt,
            credit_mask_info,
            &partial,
            &cancelled,
        )
        .await;
        cleanup(&[&aji_out, &pre_mkv]);
        if let Err(e) = r {
            cleanup(&[&partial]);
            return Err(e);
        }
        if cancelled.load(Ordering::SeqCst) {
            cleanup(&[&partial]);
            return Err("cancelled".into());
        }
    } else {
        cleanup(&[&pre_mkv]);
    }

    // ---- verify ----
    ctx.set("verify", if en { "Verifying output" } else { "Проверка результата" }, None, 0, 0, None, None);
    let (fp, pp) = (ffprobe.clone(), partial.clone());
    let out_media = tokio::task::spawn_blocking(move || probe::probe(&fp, &pp, en)).await.map_err(|e| e.to_string())?;
    let out_media = match out_media {
        Ok(m) => m,
        Err(e) => {
            cleanup(&[&partial]);
            return Err(if en {
                format!("Output failed ffprobe verification: {e}")
            } else {
                format!("Результат не прошёл проверку ffprobe: {e}")
            });
        }
    };
    let checked = verify(&work_media, &out_media, &work_plan, &stage_settings, en).and_then(|_| {
        if let Some(source) = &manifest {
            let output = crate::passthrough::Manifest::read(&ffprobe, &partial)?;
            crate::passthrough::verify(source, &output, en)?;
        }
        Ok(())
    });
    let checked = match checked {
        Ok(()) => decode_check(Some((&ctx,&cancelled)), &paths.ffmpeg_exe(), &partial, app_settings.deep_verify,
            en, out_media.duration_ms.unwrap_or(0)).await,
        Err(e) => Err(e),
    };
    if let Err(e) = checked {
        ctx.log(&format!("verify failed: {e}"));
        cleanup(&[&partial]);
        return Err(if en {
            format!("Output failed verification: {e}")
        } else {
            format!("Результат не прошёл проверку: {e}")
        });
    }
    if cancelled.load(Ordering::SeqCst) { cleanup(&[&partial]); return Err("cancelled".into()); }
    ctx.log("verify: ok");

    // ---- publish ----
    let mut target = final_out.clone();
    if target.exists() {
        let others = app.state::<Queue>().reserved_outputs();
        target = engine::output_path(&job.settings, &media, &plan, &others)?;
    }
    std::fs::rename(&partial, &target).map_err(|e| {
        if en {
            format!("Failed to finalize output file: {e}")
        } else {
            format!("Не удалось переименовать результат: {e}")
        }
    })?;
    if let Some(v) = &out_media.video {
        app.state::<Queue>().update(&job.id, |j| j.verified_output = Some(VerifiedOutput {
            width: v.width as i64, height: v.height as i64,
            fps: v.avg_fps_num as f64 / v.avg_fps_den.max(1) as f64,
            audio: out_media.audio.len(), subtitles: out_media.subtitles.len(),
            chapters: out_media.chapters, attachments: out_media.attachments, deep: app_settings.deep_verify,
        }));
    }
    if let Some(cdir) = chunks_cleanup_dir {
        let _ = std::fs::remove_dir_all(cdir);
    }
    crate::automation::mark_watched_output(app, &target);
    if job.settings.media_server_ready {
        crate::sidecar::copy_media_server_assets_with_ffmpeg(&input, &target, Some(&paths.ffmpeg_exe()));
    }
    if job.settings.preserve_vfr
        && media.video.as_ref().is_some_and(|v| v.vfr)
        && !rife_eff_active
        && job.settings.deinterlace == "off"
    {
        if crate::wave5::export_vfr_timecodes_v2(&paths.ffprobe_exe(), &target).is_some() {
            app.state::<Queue>().update(&job.id, |j| {
                let add = if en { "VFR + .timecodes.v2.txt" } else { "Сохранён VFR + .timecodes.v2.txt" };
                j.note = Some(match j.note.take() {
                    Some(prev) if !prev.is_empty() => format!("{prev}; {add}"),
                    _ => add.into(),
                });
            });
        }
    }
    if matches!(job.settings.scene_cut_mode.as_str(), "markers" | "clips") {
        let ff = paths.ffmpeg_exe();
        let tgt = target.clone();
        let mode = job.settings.scene_cut_mode.clone();
        let out_dur_ms = out_media.duration_ms;
        let fps_val = out_fps.0.max(1) as f64 / out_fps.1.max(1) as f64;
        let result = tokio::task::spawn_blocking(move || {
            crate::advisor::process_scene_cuts(&ff, &tgt, out_dur_ms, fps_val, &mode)
        }).await.map_err(|e| e.to_string()).and_then(|r| r);
        let add = match result {
            Ok(0) => None,
            Ok(n) if job.settings.scene_cut_mode == "clips" => Some(if en {
                format!("Approximate keyframe cuts: {} of {n} (limit 200)", n.min(200))
            } else {
                format!("Нарезка по ключевым кадрам, границы приблизительные. Сохранено {} из {n} (лимит 200)", n.min(200))
            }),
            Ok(n) => Some(if en { format!("Scene markers: {n}") } else { format!("Маркеры сцен: {n}") }),
            Err(e) => Some(if en { format!("Scene export failed: {e}") } else { format!("Ошибка экспорта сцен: {e}") }),
        };
        if let Some(add) = add {
            app.state::<Queue>().update(&job.id, |j| {
                j.note = Some(match j.note.take() {
                    Some(prev) if !prev.is_empty() => format!("{prev}; {add}"),
                    _ => add,
                });
            });
        }
    }
    ctx.log(&format!("output: {}", target.display()));
    ctx.log(&format!("elapsed: {:.1}s", ctx.active_elapsed_secs()));
    Ok(target)
}

pub fn has_active_restore(r: &RenderSettings) -> bool {
    r.restore.enabled
        && (r.restore.deblock || r.restore.stabilize || r.restore.denoise > 0.
            || r.restore.exposure != 0. || r.restore.contrast != 1. || r.restore.dedot
            || r.restore.fix_black_level
            || r.restore.dehalo
            || r.restore.line_darken > 0.02
            || (r.restore.saturation - 1.0).abs() > 0.02)
}

pub fn pre_vf_parts(r: &RenderSettings, media: &MediaInfo, tonemap_active: bool) -> Vec<String> {
    pre_vf_parts_ex(r, media, tonemap_active, false)
}

pub fn pre_vf_parts_ex(
    r: &RenderSettings,
    media: &MediaInfo,
    tonemap_active: bool,
    include_deinterlace: bool,
) -> Vec<String> {
    let mut vfs = Vec::new();
    let (raw_sw, raw_sh) = media.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
    if r.restore.enabled && r.restore.dedot && !media.is_image {
        vfs.push("dedot".into());
    }
    if include_deinterlace && !media.is_image {
        match r.deinterlace.as_str() {
            "ivtc" => vfs.push("fieldmatch,bwdif=mode=send_frame:deint=interlaced,decimate".into()),
            "bwdif" => vfs.push("bwdif=mode=send_frame".into()),
            _ => {}
        }
    }
    if let Some((cw, ch, cx, cy)) = engine::effective_crop_rect(r, raw_sw, raw_sh) {
        vfs.push(format!("crop={cw}:{ch}:{cx}:{cy}"));
    }
    if tonemap_active && !media.is_image {
        vfs.push("zscale=t=linear:npl=100,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=hable:desat=0,zscale=t=bt709:m=bt709:r=tv,format=yuv420p10le".into());
    }
    if r.restore.enabled {
        let tune = &r.restore;
        if tune.deblock {
            vfs.push("deblock=filter=weak:block=8".into());
        }
        if tune.stabilize && !media.is_image {
            vfs.push("deshake=rx=16:ry=16:edge=mirror".into());
        }
        if tune.denoise > 0. {
            let strength = tune.denoise.clamp(0.1, 4.);
            if media.path==tune.curve_source && media.size_bytes==tune.curve_size
                && !r.trim_enabled && !media.is_image && !tune.noise_curve.is_empty() {
                let mut updates=Vec::new();
                let mut prev=-1.;
                for &(t,amount) in tune.noise_curve.iter().take(600) {
                    if !(0.0..=14400.0).contains(&t) || t<=prev || !amount.is_finite(){continue;}
                    prev=t;
                    updates.push(format!("{t:.2} bilateral sigmaR {:.4}",amount.clamp(0.1,4.)*0.012));
                }
                let commands=updates.join(";");
                if !commands.is_empty() {vfs.push(format!("sendcmd=c='{commands}'"));}
            }
            let smooth=format!("bilateral=sigmaS=2:sigmaR={:.4}:planes=1,hqdn3d=0.01:0.01:0.01:{strength:.2}", strength * 0.012);
            if tune.protect_lines {
                // Use a soft per-frame mask, not a fixed rectangle at the sampled face.
                vfs.push(format!("split=3[raw][line][bg];[line]sobel=planes=1:scale=2,dilation,boxblur=1:1[mask];[bg]{smooth}[clean];[clean][raw][mask]maskedmerge=planes=1"));
            } else {
                vfs.push(smooth);
            }
        }
        if tune.exposure != 0. || tune.contrast != 1. {
            vfs.push(format!("eq=brightness={:.3}:contrast={:.3}",tune.exposure.clamp(-0.15,0.15),tune.contrast.clamp(0.7,1.3)));
        }
        if r.restore.fix_black_level {
            let mat = if raw_sh >= 600 || raw_sw >= 1024 { "bt709" } else { "smpte170m" };
            vfs.push(format!(
                "format=gbrp10le,colorlevels=rimin=0.058:gimin=0.058:bimin=0.058:romax=1:gomax=1:bomax=1,zscale=m={mat}:r=tv,format=yuv420p10le"
            ));
        }
        if r.restore.dehalo {
            vfs.push("hqdn3d=1.5:1.5:2.0:2.0".into());
        }
        if r.restore.line_darken > 0.02 {
            let amt = (r.restore.line_darken * 0.85).clamp(0.05, 1.2);
            vfs.push(format!("unsharp=3:3:{amt:.2}:3:3:0.0"));
        }
        if (r.restore.saturation - 1.0).abs() > 0.02 {
            let sat = r.restore.saturation.clamp(0.5, 1.8);
            vfs.push(format!("eq=saturation={sat:.2}"));
        }
    }
    if !media.is_image {
        let (cur_w, cur_h) = engine::effective_crop_rect(r, raw_sw, raw_sh)
            .map(|(cw, ch, _, _)| (cw, ch))
            .unwrap_or((raw_sw, raw_sh));
        if let Some((dw, dh)) = crate::wave5::effective_descaling_dims(r.descaling_height, cur_w, cur_h) {
            vfs.push(format!("scale={dw}:{dh}:flags=bicubic"));
        }
    }
    vfs
}

/// Upscales a static image (`.png`, `.jpg`, `.webp`, `.bmp`) through `aji_encode`,
/// preserving full alpha transparency via Lanczos alpha scaling + `alphamerge` when present.
#[allow(clippy::too_many_arguments)]
pub async fn run_standalone_image(
    paths: &PortablePaths,
    render: &RenderSettings,
    app_cfg: &crate::settings::AppSettings,
    media: &MediaInfo,
    plan: &Plan,
    out_partial: &Path,
    app_opt: Option<(&AppHandle, &str)>,
    cancelled_opt: Option<&Arc<AtomicBool>>,
) -> Result<(), String> {
    let en = crate::settings::is_english(&app_cfg.language);
    let uid = uuid::Uuid::new_v4().to_string();
    let img_in = paths.temp.join(format!("img_{uid}_in.mkv"));
    let img_aji = paths.temp.join(format!("img_{uid}_aji.mkv"));
    let img_conf = paths.temp.join(format!("img_{uid}.conf"));

    let mut pre_vfs = pre_vf_parts(render, media, false);
    pre_vfs.push("scale=trunc(iw/2)*2:trunc(ih/2)*2:flags=lanczos".into());
    pre_vfs.push("format=yuv420p10le".into());

    let prep_out = proc::command(&paths.ffmpeg_exe())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            &media.path,
            "-vf",
            &pre_vfs.join(","),
            "-frames:v",
            "1",
            "-c:v",
            "ffv1",
            "-level",
            "3",
            &img_in.to_string_lossy(),
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !prep_out.status.success() {
        let _ = std::fs::remove_file(&img_in);
        return Err(String::from_utf8_lossy(&prep_out.stderr).trim().to_string());
    }
    if cancelled_opt.is_some_and(|c| c.load(Ordering::SeqCst)) {
        cleanup(&[&img_in]);
        return Err("cancelled".into());
    }

    let mut img_render = render.clone();
    img_render.crop.enabled = false;
    img_render.restore.enabled = false;
    std::fs::write(&img_conf, engine::conf_ini(&img_render, app_cfg, media, &plan.backend, plan.native_fp8))
        .map_err(|e| e.to_string())?;

    let inv = engine::aji_args(
        &img_render,
        app_cfg,
        media,
        plan,
        paths,
        &img_in,
        &img_aji,
        &img_conf,
        true,
    );
    crate::components::require_runtime(&paths.aji_exe(), en)?;
    let mut aji_cmd = proc::command(&paths.aji_exe());
    aji_cmd
        .args(&inv.args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let kill = Arc::new(KillJob::new().map_err(|e| e.to_string())?);
    let child = aji_cmd.spawn().map_err(|e| e.to_string())?;
    let _ = kill.assign(&child);
    if let Some((app, id)) = app_opt {
        let pid_vec: Vec<u32> = child.id().into_iter().collect();
        register_stage_pids(app, id, kill.clone(), &pid_vec);
    }
    if cancelled_opt.is_some_and(|c| c.load(Ordering::SeqCst)) {
        kill.terminate();
    }
    let output = child.wait_with_output();
    tokio::pin!(output);
    let aji_res = loop {
        tokio::select! {
            result = &mut output => break result.map_err(|e| e.to_string())?,
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {
                if cancelled_opt.is_some_and(|c| c.load(Ordering::SeqCst)) { kill.terminate(); }
            }
        }
    };
    cleanup(&[&img_in, &img_conf]);
    if cancelled_opt.is_some_and(|c| c.load(Ordering::SeqCst)) {
        cleanup(&[&img_aji]);
        return Err("cancelled".into());
    }
    if !aji_res.status.success() {
        cleanup(&[&img_aji]);
        let tail = String::from_utf8_lossy(&aji_res.stderr)
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_default()
            .to_string();
        return Err(if en {
            format!("Image neural upscale failed: {tail}")
        } else {
            format!("Ошибка нейросетевого апскейла изображения: {tail}")
        });
    }

    let ffprobe = paths.ffprobe_exe();
    let aji_cl = img_aji.clone();
    let (fw, fh) = tokio::task::spawn_blocking(move || probe::probe(&ffprobe, &aji_cl, en))
        .await
        .ok()
        .and_then(|r| r.ok())
        .and_then(|m| m.video)
        .map(|v| (v.width.max(2), v.height.max(2)))
        .unwrap_or((plan.chain.final_w.max(2), plan.chain.final_h.max(2)));

    let mut post_vfs = Vec::new();
    if render.mastering.deband {
        post_vfs.push("deband=1thr=0.02:2thr=0.02:3thr=0.02:blur=1".to_string());
    }
    if render.mastering.grain_strength > 0 {
        post_vfs.push(format!("noise=alls={}:allf=u", render.mastering.grain_strength.min(25)));
    }
    if let Ok(Some(lvf)) = crate::lut::mastering_color_vf(&render.mastering, &paths.temp) {
        post_vfs.push(lvf);
    }

    let mut ff_args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        img_aji.to_string_lossy().into_owned(),
    ];

    if media.has_alpha {
        ff_args.extend(["-i".into(), media.path.clone()]);
        let (raw_sw, raw_sh) = media.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
        let alpha_crop = engine::effective_crop_rect(render, raw_sw, raw_sh)
            .map(|(cw, ch, cx, cy)| format!("crop={cw}:{ch}:{cx}:{cy},"))
            .unwrap_or_default();
        let rgb_post = if post_vfs.is_empty() {
            String::new()
        } else {
            format!("{},", post_vfs.join(","))
        };
        let fc = format!(
            "[1:v]format=rgba,{alpha_crop}alphaextract,scale={fw}:{fh}:flags=lanczos,format=gray[a];[0:v]{rgb_post}format=rgba[rgb];[rgb][a]alphamerge"
        );
        ff_args.extend(["-filter_complex".into(), fc]);
    } else if !post_vfs.is_empty() {
        ff_args.extend(["-vf".into(), post_vfs.join(",")]);
    }

    ff_args.extend(["-frames:v".into(), "1".into()]);
    if render.image_format == "webp" {
        ff_args.extend(["-c:v".into(), "libwebp".into(), "-lossless".into(), if media.has_alpha { "1" } else { "0" }.into(), "-q:v".into(), "95".into()]);
    } else {
        ff_args.extend(["-c:v".into(), "png".into()]);
    }
    ff_args.push(out_partial.to_string_lossy().into_owned());

    let enc_res = proc::command(&paths.ffmpeg_exe())
        .args(&ff_args)
        .output()
        .await
        .map_err(|e| e.to_string())?;
    cleanup(&[&img_aji]);
    if !enc_res.status.success() {
        return Err(String::from_utf8_lossy(&enc_res.stderr).trim().to_string());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_hybrid_rife_exclude(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    stage_settings: &RenderSettings,
    app_settings: &crate::settings::AppSettings,
    work_media: &MediaInfo,
    work_plan: &Plan,
    ex_zones: &[(f64, f64)],
    aji_input: &Path,
    aji_out: &Path,
    preview_jpg: &Path,
    out_fps: (i64, i64),
    dur_ms: i64,
    cancelled: &Arc<AtomicBool>,
) -> Result<(), String> {
    let dur_s = (dur_ms as f64 / 1000.0).max(1.0);
    let mut ranges: Vec<(f64, f64, bool)> = Vec::new();
    let mut cursor = 0.0f64;
    for &(z_raw_s, z_raw_e) in ex_zones {
        let z0 = z_raw_s.clamp(cursor, dur_s);
        let z1 = z_raw_e.clamp(z0, dur_s);
        if z0 > cursor + 0.25 {
            ranges.push((cursor, z0, true));
        }
        if z1 > z0 + 0.25 {
            ranges.push((z0, z1, false));
        }
        cursor = z1;
    }
    if dur_s > cursor + 0.25 {
        ranges.push((cursor, dur_s, true));
    }

    let work_dir = paths.temp.join(format!("hybrid_{}", ctx.id));
    std::fs::create_dir_all(&work_dir).map_err(|e| e.to_string())?;

    let mut seg_outputs = Vec::with_capacity(ranges.len());
    for (idx, (s0, s1, use_rife)) in ranges.iter().enumerate() {
        if cancelled.load(Ordering::SeqCst) {
            let _ = std::fs::remove_dir_all(&work_dir);
            return Err("cancelled".into());
        }
        let seg_in = work_dir.join(format!("seg_{idx}_in.mkv"));
        let seg_raw = work_dir.join(format!("seg_{idx}_raw.mkv"));
        let seg_final = work_dir.join(format!("seg_{idx}_final.mkv"));
        let seg_conf = work_dir.join(format!("seg_{idx}.conf"));

        let slice_res = proc::command(&paths.ffmpeg_exe())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-ss",
                &format!("{s0:.3}"),
                "-t",
                &format!("{:.3}", (s1 - s0).max(0.2)),
                "-i",
                &aji_input.to_string_lossy(),
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-c:v",
                "ffv1",
                "-level",
                "3",
                &seg_in.to_string_lossy(),
            ])
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !slice_res.status.success() {
            let _ = std::fs::remove_dir_all(&work_dir);
            return Err(String::from_utf8_lossy(&slice_res.stderr).trim().to_string());
        }

        let mut seg_set = stage_settings.clone();
        seg_set.rife.enabled = *use_rife;
        if stage_settings.encode.encoder == "prores_ks" && !seg_set.encode.pix_fmt.ends_with("10") {
            seg_set.encode.pix_fmt = "yuv420p10".into();
        }
        seg_set.encode.encoder = "ffv1".into();

        std::fs::write(&seg_conf, engine::conf_ini(&seg_set, app_settings, work_media, &work_plan.backend, work_plan.native_fp8))
            .map_err(|e| e.to_string())?;
        let mut seg_plan = work_plan.clone();
        seg_plan.needs_remux = true;
        let inv = engine::aji_args(
            &seg_set,
            app_settings,
            work_media,
            &seg_plan,
            paths,
            &seg_in,
            &seg_raw,
            &seg_conf,
            true,
        );
        let mut exec_args = inv.args.clone();
        exec_args.extend([
            "--preview".into(),
            preview_jpg.to_string_lossy().into_owned(),
            "--preview-width".into(),
            "1920".into(),
        ]);
        ctx.app.state::<Queue>().update_current_slot(ctx.id, |c| {
            c.active_media_path = Some(seg_raw.clone());
            c.preview_jpg_path = Some(preview_jpg.to_path_buf());
            c.out_fps = out_fps;
            c.duration_ms = dur_ms;
        });
        let seg_dur_ms = ((s1 - s0) * 1000.0).round() as i64;
        let base_pct = (*s0 / dur_s * 100.0).clamp(0.0, 100.0);
        let span_pct = ((*s1 - *s0) / dur_s * 100.0).clamp(1.0, 100.0);
        if let Err(e) = run_aji(
            ctx,
            paths,
            &exec_args,
            cancelled,
            &seg_set,
            preview_jpg,
            out_fps,
            seg_dur_ms,
            *use_rife,
            Some((base_pct, span_pct)),
        )
        .await
        {
            let _ = std::fs::remove_dir_all(&work_dir);
            return Err(e);
        }
        let _ = std::fs::remove_file(&seg_in);

        if *use_rife {
            let _ = std::fs::rename(&seg_raw, &seg_final);
        } else {
            let cfr_res = proc::command(&paths.ffmpeg_exe())
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-i",
                    &seg_raw.to_string_lossy(),
                    "-vf",
                    &format!("fps={}/{}", out_fps.0.max(1), out_fps.1.max(1)),
                    "-c:v",
                    "ffv1",
                    "-level",
                    "3",
                    "-slicecrc",
                    "1",
                    &seg_final.to_string_lossy(),
                ])
                .output()
                .await
                .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_file(&seg_raw);
            if !cfr_res.status.success() {
                let _ = std::fs::remove_dir_all(&work_dir);
                return Err(String::from_utf8_lossy(&cfr_res.stderr).trim().to_string());
            }
        }
        seg_outputs.push(seg_final);
    }

    let list_txt = work_dir.join("concat.txt");
    let list_body: String = seg_outputs
        .iter()
        .map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''")))
        .collect();
    std::fs::write(&list_txt, list_body).map_err(|e| e.to_string())?;

    let cat_res = proc::command(&paths.ffmpeg_exe())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            &list_txt.to_string_lossy(),
            "-c",
            "copy",
            &aji_out.to_string_lossy(),
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_dir_all(&work_dir);
    if !cat_res.status.success() {
        return Err(String::from_utf8_lossy(&cat_res.stderr).trim().to_string());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn run_chunked_aji(
    adaptive: bool,
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    job: &Job,
    stage_settings: &RenderSettings,
    app_settings: &crate::settings::AppSettings,
    work_media: &MediaInfo,
    work_plan: &Plan,
    aji_input: &Path,
    aji_out: &Path,
    conf: &Path,
    preview_jpg: &Path,
    out_fps: (i64, i64),
    dur_ms: i64,
    rife_eff_active: bool,
    cancelled: &Arc<AtomicBool>,
    interpolation: Option<&crate::vsdrba::InterpolationScript>,
) -> Result<PathBuf, String> {
    enum Chunk {
        File(PathBuf),
        Stream { context: std::ops::Range<u64>, visible: std::ops::Range<u64> },
    }
    let checkpoint_seconds = if dur_ms < 600_000 { 60 } else { 300 };
    let mut shared_identity=String::new();
    if adaptive {
        for id in ["hd-balanced","hd-sharp-balanced"] {
            let path=paths.models.join(format!("{}.onnx",crate::models::by_id(id).unwrap().0));
            shared_identity.push_str(&crate::components::sha256_file(&path).map_err(|e|format!("{id}: {e}"))?);
        }
        shared_identity.push_str(&crate::components::sha256_file(&paths.aji_exe())?);
    }
    let base_dir = chunk_dir_for_job(paths, job);
    let chunks_dir = {
        use sha2::{Digest, Sha256};
        ctx.set("prepare", if ctx.en { "Checking checkpoint source" } else { "Проверка исходника для чекпоинтов" },
            None, 0, 0, None, None);
        let input = PathBuf::from(&job.input);
        let source = tokio::task::spawn_blocking(move || checkpoint_source_hash(&input))
            .await.map_err(|error| error.to_string())??;
        if cancelled.load(Ordering::SeqCst) { return Err("cancelled".into()); }
        let mut hash = Sha256::new();
        hash.update(b"verified-segments-v2");
        if adaptive {hash.update(b"adaptive-v7-frame-metrics");hash.update(shared_identity.as_bytes());}
        hash.update(source.as_bytes());
        hash.update(serde_json::to_vec(&job.settings).map_err(|error| error.to_string())?);
        hash.update(serde_json::to_vec(stage_settings).map_err(|error| error.to_string())?);
        hash.update(std::fs::read(conf).map_err(|error| error.to_string())?);
        hash.update(app_settings.decoder.as_bytes());
        hash.update(out_fps.0.to_le_bytes());
        hash.update(out_fps.1.to_le_bytes());
        hash.update(work_plan.backend.as_bytes());
        if let Ok(engine) = std::fs::metadata(paths.aji_exe()) {
            hash.update(engine.len().to_le_bytes());
            if let Ok(modified) = engine.modified() {
                hash.update(format!("{modified:?}").as_bytes());
            }
        }
        hash.update(serde_json::to_vec(&work_plan.device_arg).map_err(|error| error.to_string())?);
        hash.update([u8::from(work_plan.native_kernels), u8::from(work_plan.native_fp8), u8::from(interpolation.is_some())]);
        for model in &work_plan.model_files {
            if let Ok(meta) = std::fs::metadata(paths.models.join(format!("{model}.onnx"))) {
                hash.update(meta.len().to_le_bytes());
                if let Ok(modified) = meta.modified() {
                    hash.update(format!("{modified:?}").as_bytes());
                }
            }
        }
        base_dir.join(&hex::encode(hash.finalize())[..32])
    };
    std::fs::create_dir_all(&chunks_dir).map_err(|e| e.to_string())?;

    let in_done = chunks_dir.join(".split_done");
    let segment_list = chunks_dir.join("segments.csv");
    if interpolation.is_none() && !in_done.is_file() {
        ctx.set(
            "prepare",
            if adaptive {if ctx.en {"Finding scene boundaries"}else{"Поиск границ сцен"}} else if ctx.en { "Preparing checkpoints" } else { "Подготовка контрольных точек" },
            Some(0.0),
            0,
            0,
            None,
            None,
        );
        let times=if adaptive {crate::lab::cuts(&paths.ffmpeg_exe(),aji_input,cancelled).await?}else{None};
        let pat = chunks_dir.join("in_%04d.mkv");
        let split_res = proc::command(&paths.ffmpeg_exe())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-i",
                &aji_input.to_string_lossy(),
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-c:v",
                "copy",
                "-f",
                "segment",
                if times.is_some() {"-segment_times"}else{"-segment_time"},
                times.as_deref().unwrap_or(if adaptive {"86400"}else if checkpoint_seconds == 60 {"60"}else{"300"}),
                "-segment_list_type",
                "csv",
                "-segment_list",
                &segment_list.to_string_lossy(),
                "-reset_timestamps",
                "1",
                &pat.to_string_lossy(),
            ])
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !split_res.status.success() {
            return Err(String::from_utf8_lossy(&split_res.stderr).trim().to_string());
        }
        let _ = std::fs::write(&in_done, b"ok");
    }

    let seg_inputs = if let Some(script) = interpolation {
        let total = script.frame_count().await?;
        let len = (checkpoint_seconds * out_fps.0 / out_fps.1.max(1)).max(1) as u64;
        // The input remains indexed as one clip. These output-frame margins
        // also cover the temporal upscaler and Temporal Fix at segment edges.
        let margin = if stage_settings.temporal.enabled || stage_settings.upscale_enabled { 16 } else { 0 };
        (0..total).step_by(len as usize).map(|start| {
            let end = (start + len).min(total);
            Chunk::Stream {
                context: start.saturating_sub(margin)..(end + margin).min(total),
                visible: start..end,
            }
        }).collect()
    } else {
    let mut files: Vec<PathBuf> = std::fs::read_dir(&chunks_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("in_") && n.ends_with(".mkv"))
        })
        .collect();
    files.sort();
    files.into_iter().map(Chunk::File).collect::<Vec<_>>()
    };
    if seg_inputs.is_empty() {
        return Err("No video chunks produced".into());
    }

    let mut seg_outputs = Vec::with_capacity(seg_inputs.len());
    let total_segs = seg_inputs.len();
    let file_ranges = std::fs::read_to_string(&segment_list).unwrap_or_default();
    let file_ranges: std::collections::HashMap<&str, (i64, i64)> = file_ranges.lines().filter_map(|line| {
        let (file, times) = line.split_once(',')?;
        let (start, end) = times.split_once(',')?;
        let start = start.parse::<f64>().ok()?;
        let end = end.parse::<f64>().ok()?;
        if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start { return None; }
        Some((file.trim_matches('"'), ((start * 1000.0).round() as i64, (end * 1000.0).round() as i64)))
    }).collect();
    let q = ctx.app.state::<Queue>();
    let timeline = seg_inputs.iter().map(|chunk| {
        let range = match chunk {
            Chunk::File(file) => file.file_name().and_then(|name| name.to_str()).and_then(|name| file_ranges.get(name)).copied(),
            Chunk::Stream { visible, .. } => {
                let millis = |frame| ((frame as f64) * out_fps.1 as f64 * 1000.0 / out_fps.0.max(1) as f64).round() as i64;
                Some((millis(visible.start), millis(visible.end)))
            }
        };
        RenderSegment {
            start_ms: range.map(|(start, _)| start),
            end_ms: range.map(|(_, end)| end),
            saved: false,
        }
    }).collect();
    q.update(ctx.id, |current| current.segments = timeline);
    emit_queue(ctx.app);

    for (idx, segment) in seg_inputs.iter().enumerate() {
        if cancelled.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        let seg_out = chunks_dir.join(format!("out_{idx:04}.mkv"));
        let seg_done = chunks_dir.join(format!("out_{idx:04}.done"));
        let guard_path = chunks_dir.join(format!("context_{idx:04}.mkv"));
        let (file, marker) = (seg_out.clone(),seg_done.clone());
        if tokio::task::spawn_blocking(move || matching_checkpoint(&file,&marker)).await.map_err(|e|e.to_string())? {
            q.update(ctx.id, |current| {
                if let Some(segment)=current.segments.get_mut(idx) {segment.saved=true;}
            });
            emit_queue(ctx.app);
            ctx.log(&format!("checkpoint {}/{total_segs}: resumed existing segment", idx + 1));
            seg_outputs.push(seg_out);
            continue;
        }
        q.update(ctx.id, |current| current.active_segment = Some(idx));
        emit_queue(ctx.app);
        if app_settings.low_disk_guard_gb > 0 {
            let threshold_b = (app_settings.low_disk_guard_gb as u64) * 1_000_000_000;
            let out_parent = Path::new(&job.output).parent().unwrap_or(&paths.data).to_path_buf();
            if proc::free_space(&paths.temp).is_some_and(|b| b < threshold_b)
                || proc::free_space(&out_parent).is_some_and(|b| b < threshold_b)
            {
                let warn_msg = if ctx.en {
                    format!("Auto-paused at movie checkpoint {}/{total_segs}: low disk space (< {} GB).", idx + 1, app_settings.low_disk_guard_gb)
                } else {
                    format!("Авто-пауза на чекпоинте {}/{total_segs}: мало места на диске (< {} ГБ).", idx + 1, app_settings.low_disk_guard_gb)
                };
                let _ = ctx.app.emit("low-disk-warning", serde_json::json!({ "message": warn_msg }));
                let reason = format!("disk:{}", ctx.id);
                change_hold(ctx.app, &reason, Some(true))?;
                while !cancelled.load(Ordering::SeqCst)
                    && [&paths.temp, &out_parent].iter().any(|d| proc::free_space(d).is_some_and(|b| b < threshold_b)) {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
                change_hold(ctx.app, &reason, Some(false))?;
                while ctx.paused.load(Ordering::SeqCst) && !cancelled.load(Ordering::SeqCst) {
                    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                }
                if cancelled.load(Ordering::SeqCst) {
                    return Err("cancelled".into());
                }
            }
        }
        let _ = std::fs::remove_file(&seg_out);
        let mut seg_set = stage_settings.clone();
        let has_margin = matches!(segment, Chunk::Stream { context, visible } if context != visible);
        let output = if has_margin { &guard_path } else { &seg_out };
        let input = match segment {
            Chunk::File(file) => file.as_path(),
            Chunk::Stream { .. } => {
                seg_set.encode.encoder = "ffv1".into();
                Path::new("pipe:0")
            }
        };
        let scene_conf = chunks_dir.join(format!("scene_{idx:04}.ini"));
        let mut cached=None;
        let conf=if adaptive {
            let length=input.file_name().and_then(|n|n.to_str()).and_then(|n|file_ranges.get(n))
                .map(|(from,to)| (*to-*from) as f64/1000.).unwrap_or(0.);
            let mut offsets=vec![0.25];
            if length>=4. { offsets.extend([length/2.,length-0.8]); }
            let mut model="hd-sharp-balanced";
            for offset in offsets {
                let sample=crate::lab::read(&paths.ffmpeg_exe(),input,offset).await;
                model=sample.as_ref().map(|r|r.model).unwrap_or("hd-balanced");
                ctx.log(&format!("scene {idx} at {offset:.2}: {sample:?} -> {model}"));
                if model=="hd-balanced" {break;}
            }
            if !seg_set.qc_balanced_seconds.is_empty() {
                let range=input.file_name().and_then(|n|n.to_str()).and_then(|n|file_ranges.get(n));
                if needs_qc_balance(range.copied(),&seg_set.qc_balanced_seconds) {
                    ctx.log(&format!("scene {idx}: QC -> hd-balanced"));
                    model="hd-balanced";
                }
            }
            seg_set.chain=engine::effective_chain(&seg_set,work_media);
            seg_set.auto_model=false;
            seg_set.chain[0].model=model.into();
            let ini=engine::conf_ini(&seg_set,app_settings,work_media,&work_plan.backend, work_plan.native_fp8);
            std::fs::write(&scene_conf,&ini).map_err(|e|e.to_string())?;
            if let Some((from,to))=input.file_name().and_then(|n|n.to_str()).and_then(|n|file_ranges.get(n)) {
                if to > from && !needs_qc_balance(Some((*from,*to)), &seg_set.qc_balanced_seconds) {
                    let key=format!("v7|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{}{}{:?}{:?}{:?}{:?}{:?}{:?}",(&seg_set.held_frame_profile,&seg_set.square_pixels,&seg_set.deinterlace,&seg_set.on_damage,&app_settings.decoder),work_plan.device_arg,work_plan.backend,seg_set.reuse_held_frames,seg_set.restore,seg_set.internal_force_ffv1,shared_identity,ini,seg_set.encode,out_fps,work_plan.est_video_kbps,seg_set.final_size,seg_set.mastering,work_media.video.as_ref().map(|v|(v.width,v.height,&v.pix_fmt,&v.color_space,&v.color_primaries,&v.color_transfer,&v.color_range)));
                    cached=crate::lab::reusable(&paths.ffmpeg_exe(),input,&paths.cache,&key).await;
                }
            }
            if let Some(path)=&cached {
                let marker=path.with_extension("sha256");
                if matching_checkpoint(path,&marker) && std::fs::copy(path,&seg_out).is_ok() {
                    let digest=crate::components::sha256_file(&seg_out)?;
                    atomic_write(&seg_done,digest.as_bytes())?;
                    q.update(ctx.id,|j|{if let Some(s)=j.segments.get_mut(idx){s.saved=true;}});
                    ctx.log("Reused verified scene without inference");
                    seg_outputs.push(seg_out);
                    continue;
                }
            }
            scene_conf.as_path()
        } else {conf};
        let _ = std::fs::remove_file(output);
        let inv = engine::aji_args(
            &seg_set,
            app_settings,
            work_media,
            work_plan,
            paths,
            input,
            output,
            conf,
            true,
        );
        let mut exec_args = inv.args.clone();
        exec_args.extend([
            "--preview".into(),
            preview_jpg.to_string_lossy().into_owned(),
            "--preview-width".into(),
            "1920".into(),
        ]);
        ctx.app.state::<Queue>().update_current_slot(ctx.id, |c| {
            c.active_media_path = Some(output.to_path_buf());
            c.preview_jpg_path = Some(preview_jpg.to_path_buf());
            c.out_fps = out_fps;
            c.duration_ms = dur_ms;
        });
        let span_pct = 100.0 / (total_segs.max(1) as f64);
        let base_pct = idx as f64 * span_pct;
        ctx.log(&format!("checkpoint {}/{total_segs}: encoding", idx + 1));
        let window_ms = input.file_name().and_then(|n| n.to_str())
            .and_then(|n| file_ranges.get(n)).map(|(a,b)| b-a).filter(|ms| *ms>0)
            .unwrap_or(dur_ms / total_segs.max(1) as i64);
        if let (Some(script), Chunk::Stream { context, visible }) = (interpolation, segment) {
            run_streamed_aji(
                ctx, paths, &exec_args, cancelled, &seg_set, preview_jpg, out_fps, window_ms,
                Some((base_pct, span_pct)), script, Some(context.clone()), (context.end - context.start) as i64,
            ).await?;
            if has_margin {
                let keep_start = visible.start - context.start;
                let keep_end = visible.end - context.start;
                let vf = format!("trim=start_frame={keep_start}:end_frame={keep_end},setpts=PTS-STARTPTS");
                let mut ffmpeg = proc::command(&paths.ffmpeg_exe());
                ffmpeg.args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
                    .arg(&guard_path).args(["-vf", &vf, "-an", "-c:v", "ffv1", "-level", "3"])
                    .arg(&seg_out).stderr(std::process::Stdio::piped());
                let child = ffmpeg.spawn().map_err(|error| error.to_string())?;
                let kill = Arc::new(KillJob::new().map_err(|error| error.to_string())?);
                let _ = kill.assign(&child);
                register_stage_pids(ctx.app, ctx.id, kill.clone(), &child.id().into_iter().collect::<Vec<_>>());
                if cancelled.load(Ordering::SeqCst) { kill.terminate(); }
                let result = child.wait_with_output().await.map_err(|error| error.to_string())?;
                let _ = std::fs::remove_file(&guard_path);
                if !result.status.success() {
                    return Err(String::from_utf8_lossy(&result.stderr).trim().to_string());
                }
            }
        } else {
        let result = run_aji(
            ctx,
            paths,
            &exec_args,
            cancelled,
            &seg_set,
            preview_jpg,
            out_fps,
            window_ms,
            rife_eff_active,
            Some((base_pct, span_pct)),
        ).await;
        if let Err(error) = result {
            // Concat uses stream copy. Never mix FFV1 rescue segments with another codec.
            if cancelled.load(Ordering::SeqCst) || !crate::vsdrba::should_spool(&error)
                || !exec_args.windows(2).any(|p| p[0]=="--vcodec" && p[1]=="ffv1") {
                return Err(error);
            }
            let hw = q.hw.lock().unwrap().clone().unwrap_or_default();
            let free = crate::gpu_telemetry::sample(&hw, &app_settings.device)
                .map(|s|s.vram_total_bytes.saturating_sub(s.vram_used_bytes)/(1024*1024)).unwrap_or(1024);
            let flags = &inv.args;
            memory::recover(ctx,paths,work_media,work_plan,&seg_set,flags,output,preview_jpg,
                cancelled,out_fps,window_ms,free,error,(base_pct,span_pct)).await?;
        }
        }
        if cancelled.load(Ordering::SeqCst) { return Err("cancelled".into()); }
        let file=seg_out.clone();
        let digest=tokio::task::spawn_blocking(move || crate::components::sha256_file(&file)).await.map_err(|e|e.to_string())??;
        atomic_write(&seg_done, digest.as_bytes())?;
        if let Some(path)=cached {
            if !path.exists() && (std::fs::hard_link(&seg_out,&path).is_ok() || std::fs::copy(&seg_out,&path).is_ok()) {
                let _=atomic_write(&path.with_extension("sha256"),digest.as_bytes());
            }
        }
        seg_outputs.push(seg_out);
        q.update(ctx.id, |current| {
            if let Some(segment) = current.segments.get_mut(idx) { segment.saved = true; }
            current.active_segment = None;
        });
        emit_queue(ctx.app);
    }

    let list_txt = chunks_dir.join("concat.txt");
    let list_body: String = seg_outputs
        .iter()
        .zip(&seg_inputs)
        .map(|(p, segment)| {
            let file = format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''"));
            if let Chunk::Stream { visible, .. } = segment {
                let duration = (visible.end - visible.start) as f64 * out_fps.1 as f64 / out_fps.0.max(1) as f64;
                format!("{file}duration {duration:.6}\n")
            } else {
                file
            }
        })
        .collect();
    std::fs::write(&list_txt, list_body).map_err(|e| e.to_string())?;

    let cat_res = proc::command(&paths.ffmpeg_exe())
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "concat",
            "-safe",
            "0",
            "-i",
            &list_txt.to_string_lossy(),
            "-c",
            "copy",
            &aji_out.to_string_lossy(),
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !cat_res.status.success() {
        return Err(String::from_utf8_lossy(&cat_res.stderr).trim().to_string());
    }
    Ok(base_dir)
}

pub(crate) fn add_pre_stage_input(args: &mut Vec<String>, input: &Path, trim: Option<(f64, f64)>) {
    if let Some((start, _)) = trim.filter(|(start, _)| *start > 0.001) {
        args.extend(["-ss".into(), format!("{start:.6}")]);
    }
    args.extend(["-i".into(), input.to_string_lossy().into_owned()]);
    if let Some((start, end)) = trim.filter(|(start, end)| *end > start.max(0.0) + 0.001) {
        args.extend(["-t".into(), format!("{:.6}", end - start.max(0.0))]);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn run_pre_stage(
    ctx: Option<&Ctx<'_>>,
    en: bool,
    paths: &PortablePaths,
    input: &Path,
    out_mkv: &Path,
    r: &RenderSettings,
    media: &MediaInfo,
    trim_active: bool,
    tonemap_active: bool,
    cancelled: &Arc<AtomicBool>,
) -> Result<(), String> {
    let base_vfs = pre_vf_parts(r, media, tonemap_active);
    let mut pre_vfs = if !base_vfs.is_empty() {
        let mut full = pre_vf_parts_ex(r, media, tonemap_active, true);
        let target_fmt = if r.encode.pix_fmt.starts_with("yuv444") {
            "format=yuv444p10le"
        } else {
            "format=yuv420p10le"
        };
        full.push(target_fmt.into());
        full
    } else {
        Vec::new()
    };

    // Feature #43: Numbered image sequence assembly into intermediate lossless FFV1 MKV
    if media.is_sequence {
        let pat = media
            .sequence_pattern
            .clone()
            .ok_or_else(|| if en { "Missing image sequence pattern." } else { "Не найден шаблон секвенции кадров." })?;
        let fps = r.sequence_fps.clamp(1, 240);
        let start_num = media.sequence_start.unwrap_or(0);
        let lbl = if en { "Assembling frame sequence" } else { "Сборка секвенции кадров" };
        if let Some(ctx) = ctx { ctx.set("pre_stage", lbl, Some(10.0), 0, 0, None, None); }
        if pre_vfs.is_empty() {
            pre_vfs.push("scale=trunc(iw/2)*2:trunc(ih/2)*2:flags=lanczos".into());
            pre_vfs.push("format=yuv420p10le".into());
        } else {
            pre_vfs.insert(0, "scale=trunc(iw/2)*2:trunc(ih/2)*2:flags=lanczos".into());
        }
        let seq_args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-y".into(),
            "-framerate".into(),
            fps.to_string(),
            "-start_number".into(),
            start_num.to_string(),
            "-i".into(),
            pat,
            "-vf".into(),
            pre_vfs.join(","),
            "-c:v".into(),
            "ffv1".into(),
            "-level".into(),
            "3".into(),
            out_mkv.to_string_lossy().into_owned(),
        ];
        let res = proc::command(&paths.ffmpeg_exe())
            .args(&seq_args)
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !res.status.success() {
            return Err(String::from_utf8_lossy(&res.stderr).trim().to_string());
        }
        return Ok(());
    }

    // Feature #29: Multi-Trim Highlights Concatenation when >= 2 time segments are selected
    let full_dur_s = media.duration_ms.unwrap_or(0) as f64 / 1000.0;
    let trim_segs = if trim_active {
        engine::effective_trim_segments(r, full_dur_s)
    } else {
        Vec::new()
    };
    if trim_active && trim_segs.is_empty() { return Err("Invalid trim range".into()); }
    if trim_segs.len() >= 2 {
        let lbl = if en {
            "Extracting & concatenating highlight segments"
        } else {
            "Нарезка и склейка выбранных фрагментов (Multi-Trim)"
        };
        if let Some(ctx) = ctx { ctx.set("pre_stage", lbl, Some(0.0), 0, 0, None, None); }
        let work_dir = paths.temp.join(format!("mtrim_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&work_dir).map_err(|e| e.to_string())?;
        let vf_joined = if !pre_vfs.is_empty() {
            Some(pre_vfs.join(","))
        } else {
            None
        };
        let _scratch = crate::render_probe::Scratch(work_dir.clone());
        let mut seg_files = Vec::with_capacity(trim_segs.len());
        for (idx, (s0, s1)) in trim_segs.iter().enumerate() {
            if cancelled.load(Ordering::SeqCst) {
                let _ = std::fs::remove_dir_all(&work_dir);
                return Err("cancelled".into());
            }
            let seg_out = work_dir.join(format!("seg_{idx:03}.mkv"));
            let mut s_args: Vec<String> = vec![
                "-hide_banner".into(),
                "-loglevel".into(),
                "error".into(),
                "-y".into(),
            ];
            add_pre_stage_input(&mut s_args, input, Some((*s0, *s1)));
            s_args.extend(["-map".into(), "0:V:0".into()]);
            if let Some(ref vfj) = vf_joined {
                s_args.extend(["-vf".into(), vfj.clone()]);
            }
            s_args.extend([
                "-c:v".into(),
                "ffv1".into(),
                "-level".into(),
                "3".into(),
                seg_out.to_string_lossy().into_owned(),
            ]);
            let sr = proc::command(&paths.ffmpeg_exe())
                .args(&s_args)
                .output()
                .await
                .map_err(|e| e.to_string())?;
            if !sr.status.success() {
                let _ = std::fs::remove_dir_all(&work_dir);
                return Err(String::from_utf8_lossy(&sr.stderr).trim().to_string());
            }
            let pct = ((idx + 1) as f64 / trim_segs.len() as f64 * 90.0).min(95.0);
            if let Some(ctx) = ctx { ctx.set("pre_stage", lbl, Some(pct), (idx + 1) as i64, trim_segs.len() as i64, None, None); }
            seg_files.push(seg_out);
        }
        let list_txt = work_dir.join("concat.txt");
        let list_body: String = seg_files
            .iter()
            .map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''")))
            .collect();
        std::fs::write(&list_txt, list_body).map_err(|e| e.to_string())?;
        let cr = proc::command(&paths.ffmpeg_exe())
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "concat",
                "-safe",
                "0",
                "-i",
                &list_txt.to_string_lossy(),
                "-c",
                "copy",
                &out_mkv.to_string_lossy(),
            ])
            .output()
            .await
            .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_dir_all(&work_dir);
        if !cr.status.success() {
            return Err(String::from_utf8_lossy(&cr.stderr).trim().to_string());
        }
        return Ok(());
    }

    let label = if !pre_vfs.is_empty() && trim_active {
        if en { "Trimming & pre-restoring video" } else { "Обрезка и пред-обработка (кадрирование / реставрация)" }
    } else if tonemap_active {
        if en { "Tone mapping HDR → SDR (BT.709)" } else { "Тонмаппинг HDR → SDR (BT.709)" }
    } else if !pre_vfs.is_empty() {
        if en { "Cropping & restoring source frame" } else { "Кадрирование полей и реставрация кадра" }
    } else if en {
        "Extracting selected time range"
    } else {
        "Подготовка выбранного фрагмента"
    };

    let eff_ms = engine::effective_duration_ms(r, media).unwrap_or(10_000);
    if let Some(ctx) = ctx { ctx.set("pre_stage", label, Some(0.0), 0, 0, None, None); }

    let mut args: Vec<String> = [
        "-hide_banner",
        "-nostdin",
        "-nostats",
        "-loglevel",
        "warning",
        "-progress",
        "pipe:1",
        "-y",
    ]
    .iter()
    .map(|x| x.to_string())
    .collect();

    let (single_s, single_e) = trim_segs
        .first()
        .copied()
        .unwrap_or((r.trim_start_sec, r.trim_end_sec));
    add_pre_stage_input(&mut args, input, trim_active.then_some((single_s, single_e)));
    args.extend([
        "-map".into(),
        "0:V:0".into(),
        "-map_metadata".into(),
        "0".into(),
        "-map_chapters".into(),
        "-1".into(),
    ]);

    let vfr_passthrough = r.preserve_vfr
        && media.video.as_ref().is_some_and(|v| v.vfr)
        && !engine::rife_active_for_media(r, media).0
        && r.deinterlace == "off";

    if !pre_vfs.is_empty() {
        let vf_joined = std::mem::take(&mut pre_vfs).join(",");
        args.extend(["-vf".into(), vf_joined]);
    }
    if vfr_passthrough {
        args.extend(["-fps_mode".into(), "passthrough".into()]);
    }
    args.extend(["-c:v".into(), "ffv1".into(), "-level".into(), "3".into()]);
    args.extend([
        out_mkv.to_string_lossy().into_owned(),
    ]);

    if let Some(ctx) = ctx { ctx.log(&format!("pre_stage: {}", engine::display_command(&paths.ffmpeg_exe(), &args))); }

    let mut cmd = proc::command(&paths.ffmpeg_exe());
    cmd.args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let kill = Arc::new(KillJob::new().map_err(|e| e.to_string())?);
    let mut child = cmd.spawn().map_err(|e| {
        if en {
            format!("Failed to start ffmpeg: {e}")
        } else {
            format!("Не удалось запустить ffmpeg: {e}")
        }
    })?;
    let _ = kill.assign(&child);
    let pid_vec: Vec<u32> = child.id().into_iter().collect();
    if let Some(ctx) = ctx { register_stage_pids(ctx.app, ctx.id, kill.clone(), &pid_vec); }
    if cancelled.load(Ordering::SeqCst) {
        kill.terminate();
    }

    let mut stdin = child.stdin.take();
    let stderr = child.stderr.take().unwrap();
    let err_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let el = err_lines.clone();
    let et = tokio::spawn(async move {
        let mut l = BufReader::new(stderr).lines();
        while let Ok(Some(x)) = l.next_line().await {
            el.lock().unwrap().push(x);
        }
    });

    let dur_us = eff_ms as f64 * 1000.0;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        if cancelled.load(Ordering::SeqCst) {
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(b"q").await;
            }
            kill.terminate();
        }
        if let Some(v) = l.strip_prefix("out_time_us=") {
            if let (Ok(us), true) = (v.trim().parse::<f64>(), dur_us > 0.0) {
                if let Some(ctx) = ctx { ctx.set("pre_stage", label, Some((us / dur_us * 100.0).clamp(0.0, 100.0)), 0, 0, None, None); }
            }
        }
    }
    let st = child.wait().await.map_err(|e| e.to_string())?;
    let _ = et.await;
    let errs = err_lines.lock().unwrap().clone();
    for e in &errs {
        if let Some(ctx) = ctx { ctx.log(e); }
    }
    if cancelled.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    if !st.success() {
        let tail_err = errs.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default();
        return Err(if en {
            format!("Pre-processing (ffmpeg) failed: {tail_err}")
        } else {
            format!("Подготовка фрагмента (ffmpeg) не удалась: {tail_err}")
        });
    }
    Ok(())
}

/// Throughput from (time, frame) samples over the last ~5 s.
struct Speed {
    samples: VecDeque<(f64, i64)>,
}

impl Speed {
    fn push(&mut self, t: f64, frame: i64) -> Option<f64> {
        self.samples.push_back((t, frame));
        while self.samples.len() > 2 && t - self.samples.front().unwrap().0 > 5.0 {
            self.samples.pop_front();
        }
        let (t0, f0) = *self.samples.front()?;
        if t - t0 < 1.0 || frame <= f0 {
            return None;
        }
        Some((frame - f0) as f64 / (t - t0))
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_aji(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    args: &[String],
    cancelled: &Arc<AtomicBool>,
    settings: &RenderSettings,
    preview_jpg: &Path,
    out_fps: (i64, i64),
    duration_ms: i64,
    rife_eff_active: bool,
    seg_progress: Option<(f64, f64)>,
) -> Result<(), String> {
    // Re-evaluate the preview budget before each job or scene.
    let hw=ctx.app.state::<Queue>().hw.lock().unwrap().clone();
    let mut budget_args=args.to_vec();
    if let Some(width)=budget_args.iter().position(|v|v=="--preview-width"){
        let cfg=crate::settings::load(paths);
        let device=args.windows(2).find(|a|a[0]=="--device").map(|a|a[1].as_str()).unwrap_or(&cfg.device);
        if let Some(sample)=hw.and_then(|h|crate::gpu_telemetry::sample(&h,device)).filter(|s|s.vram_total_bytes>0){
            let available=sample.vram_total_bytes.saturating_sub(sample.vram_used_bytes)/(1024*1024);
            if available<1536 {
                budget_args[width+1]=if available<768 {"480"}else{"960"}.into();
                ctx.log(&format!("VRAM {available} MiB available, preview limited to {} px",budget_args[width+1]));
            }
        }
    }
    let args=&budget_args[..];
    let first = run_aji_once(
        ctx,
        paths,
        args,
        cancelled,
        settings,
        preview_jpg,
        out_fps,
        duration_ms,
        rife_eff_active,
        seg_progress,
        None,
    )
    .await;

    let Err(err_msg) = &first else {
        return first;
    };
    if cancelled.load(Ordering::SeqCst) {
        return first;
    }

    if crate::vsdrba::should_spool(err_msg) && !args.windows(2).any(|p|p[0]=="--input" && p[1].starts_with("pipe:")) {
        let mut retry=args.to_vec();
        if let Some(idx)=retry.iter().position(|v|v=="--decoder"){retry[idx+1]="cpu".into();}
        for flag in ["--preview","--preview-width"]{
            if let Some(idx)=retry.iter().position(|v|v==flag){retry.drain(idx..idx+2);}
        }
        ctx.log("Memory limit: retrying once with CPU decode and no live preview");
        ctx.set("encode",if ctx.en {"Retrying without GPU decode"}else{"Повтор с декодированием на CPU"},None,0,0,None,None);
        return run_aji_once(ctx,paths,&retry,cancelled,settings,preview_jpg,out_fps,duration_ms,rife_eff_active,seg_progress,None).await;
    }
    let dec_idx = args
        .windows(2)
        .position(|w| w[0] == "--decoder" && w[1] == "nvdec");
    let lower_err = err_msg.to_ascii_lowercase();
    let is_hwdec_err = lower_err.contains("video decoding failed")
        || lower_err.contains("hwaccel initialisation")
        || lower_err.contains("lacking required capabilities")
        || lower_err.contains("no video frames produced");

    if let (Some(idx), true) = (dec_idx, is_hwdec_err) {
        ctx.log("NVDEC hardware decode failed on this stream; retrying automatically with --decoder auto");
        let mut fallback_args = args.to_vec();
        fallback_args[idx + 1] = "auto".into();
        return run_aji_once(
            ctx,
            paths,
            &fallback_args,
            cancelled,
            settings,
            preview_jpg,
            out_fps,
            duration_ms,
            rife_eff_active,
            seg_progress,
            None,
        )
        .await;
    }

    first
}

#[allow(clippy::too_many_arguments)]
async fn run_streamed_aji(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    args: &[String],
    cancelled: &Arc<AtomicBool>,
    settings: &RenderSettings,
    preview_jpg: &Path,
    out_fps: (i64, i64),
    duration_ms: i64,
    seg_progress: Option<(f64, f64)>,
    script: &crate::vsdrba::InterpolationScript,
    range: Option<std::ops::Range<u64>>,
    estimated_frames: i64,
) -> Result<(), String> {
    let stream = script.stream(range.clone())?;
    let result = run_aji_once(ctx, paths, args, cancelled, settings, preview_jpg, out_fps,
        duration_ms, true, seg_progress, Some((stream, estimated_frames))).await;
    if !result.as_ref().is_err_and(|error| crate::vsdrba::should_spool(error)) || cancelled.load(Ordering::SeqCst) {
        return result;
    }

    let Some(input_index) = args.windows(2).position(|pair| pair[0] == "--input" && pair[1] == "pipe:0") else {
        return result;
    };
    let spool_path = paths.temp.join(format!("{}.interpolation-fallback.mkv", ctx.id));
    let guard = crate::settings::load(paths).low_disk_guard_gb as u64 * 1_000_000_000;
    if proc::free_space(&paths.temp).is_some_and(|free|free < guard.max(256<<20)) {
        return Err(if ctx.en { "Not enough working space for separate interpolation." }
            else {"Недостаточно места для раздельной интерполяции."}.into());
    }
    ctx.app.state::<Queue>().update(ctx.id, |job| {
        let message=if ctx.en {"Separate interpolation after a memory limit."} else {"Раздельная интерполяция из-за нехватки видеопамяти."};
        job.note=Some(format!("{} {}",job.note.take().unwrap_or_default(),message).trim().to_owned());
    });
    ctx.log("Concurrent interpolation and encoding exceeded available memory; retrying with separate lossless stages.");
    ctx.set("vsdrba", if ctx.en { "Interpolating separately to save VRAM" } else { "Интерполяция отдельно для экономии видеопамяти" },
        None, 0, estimated_frames, None, None);
    let result = async {
        let stream = script.stream(range)?;
        let kill = Arc::new(KillJob::new().map_err(|error| error.to_string())?);
        crate::vsdrba::spool(paths, stream, &spool_path, |producer, consumer| {
            let _ = kill.assign(producer);
            let _ = kill.assign(consumer);
            let pids: Vec<_> = [producer.id(), consumer.id()].into_iter().flatten().collect();
            register_stage_pids(ctx.app, ctx.id, kill.clone(), &pids);
            if cancelled.load(Ordering::SeqCst) { kill.terminate(); }
            Ok(())
        }).await?;
        if cancelled.load(Ordering::SeqCst) { return Err("cancelled".into()); }
        let mut file_args = args.to_vec();
        file_args[input_index + 1] = spool_path.to_string_lossy().into_owned();
        run_aji(ctx, paths, &file_args, cancelled, settings, preview_jpg, out_fps,
            duration_ms, true, seg_progress).await
    }.await;
    let _ = std::fs::remove_file(spool_path);
    result
}

#[allow(clippy::too_many_arguments)]
async fn run_aji_once(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    args: &[String],
    cancelled: &Arc<AtomicBool>,
    settings: &RenderSettings,
    preview_jpg: &Path,
    out_fps: (i64, i64),
    duration_ms: i64,
    rife_eff_active: bool,
    seg_progress: Option<(f64, f64)>,
    interpolation: Option<(crate::vsdrba::InterpolationPipe, i64)>,
) -> Result<(), String> {
    let en = ctx.en;
    let mut interpolation = interpolation;
    let handles_interpolation = interpolation.is_some()
        || (rife_eff_active && !engine::uses_external_interpolation(settings));
    let processing = Some(match (settings.upscale_enabled, handles_interpolation) {
        (true, true) => ProcessingMode::UpscaleInterpolation,
        (true, false) => ProcessingMode::Upscale,
        (false, true) => ProcessingMode::Interpolation,
        (false, false) => ProcessingMode::Encode,
    });
    let encode_label = if interpolation.is_some() {
        if en { "Interpolation & final processing" } else { "Интерполяция и обработка видео" }
    } else if !settings.upscale_enabled {
        if rife_eff_active && !engine::uses_external_interpolation(settings) {
            if en { "Frame interpolation & encoding" } else { "Интерполяция кадров и кодирование" }
        } else if settings.temporal.enabled {
            if en { "Temporal stabilization & encoding" } else { "Подавление мерцания и кодирование" }
        } else {
            if en { "Video encoding" } else { "Кодирование видео" }
        }
    } else if rife_eff_active && !engine::uses_external_interpolation(settings) {
        if en { "Neural upscaling, RIFE & encoding" } else { "Апскейл, интерполяция и кодирование" }
    } else {
        if en { "Neural upscaling & encoding" } else { "Нейросетевая обработка и кодирование" }
    };
    crate::components::require_runtime(&paths.aji_exe(), en)?;
    let official = paths.aji_exe();
    let preview_encoder = args.iter().any(|arg| arg == "--preview").then(|| crate::texture_preview::encoder(paths, args)).flatten();
    let preview_token = preview_encoder.as_ref().map(|_| uuid::Uuid::new_v4().simple().to_string());
    let tracks_texture = preview_token.is_some();
    let program = preview_encoder.as_ref().unwrap_or(&official);
    let mut cmd = proc::command(program);
    if let Some(token) = preview_token.as_ref() {
        ctx.log("Preview output: direct D3D11 texture channel available.");
        let inherited_path = std::env::var_os("PATH").unwrap_or_default();
        let runtime_path = std::env::join_paths(std::iter::once(paths.engine.clone())
            .chain(std::env::split_paths(&inherited_path)));
        if let Ok(runtime_path) = runtime_path {
            cmd.env("PATH", runtime_path);
        }
        cmd.env("STUDIO_D3D11_PREVIEW", token);
    } else {
        cmd.env_remove("STUDIO_D3D11_PREVIEW");
    }
    cmd.args(args)
        .stdin(interpolation.as_mut().and_then(|(stream, _)| stream.input.take())
            .unwrap_or_else(std::process::Stdio::null))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let kill = Arc::new(KillJob::new().map_err(|e| format!("Job Object: {e}"))?);
    let mut child = cmd.spawn().map_err(|e| {
        if en {
            format!("Failed to start engine: {e}")
        } else {
            format!("Не удалось запустить движок: {e}")
        }
    })?;
    drop(cmd);
    let queue = ctx.app.state::<Queue>();
    queue.update_current_slot(ctx.id, |current| {
        current.texture_token = preview_token;
        current.texture_encoding = false;
    });
    let _ = kill.assign(&child);
    let mut pid_vec: Vec<u32> = child.id().into_iter().collect();
    if let Some((stream, _)) = interpolation.as_ref() {
        let _ = kill.assign(&stream.child);
        pid_vec.extend(stream.child.id());
    }
    register_stage_pids(ctx.app, ctx.id, kill.clone(), &pid_vec);
    if cancelled.load(Ordering::SeqCst) {
        kill.terminate();
    } else if let Some((_, estimate)) = &interpolation {
        ctx.set_processing("encode", encode_label, None, 0, *estimate, None, None, processing);
    }

    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let passthrough = Arc::new(AtomicBool::new(false));
    let tail: Arc<Mutex<VecDeque<String>>> = Arc::new(Mutex::new(VecDeque::new()));
    let held_stat: Arc<Mutex<Option<(i64, i64)>>> = Arc::new(Mutex::new(None));
    let native_info: Arc<Mutex<(usize, usize, Option<String>)>> = Arc::new(Mutex::new((0, 0, None)));

    let err_task = {
        let passthrough = passthrough.clone();
        let tail = tail.clone();
        let held_stat = held_stat.clone();
        let native_info = native_info.clone();
        let app_cl = ctx.app.clone();
        let job_id = ctx.id.to_string();
        let log_lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let ll = log_lines.clone();
        let h = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if l.contains("no chain active for") && l.contains("passthrough") {
                    passthrough.store(true, Ordering::SeqCst);
                }
                if let Some((reused, frames)) = parse_held_frames(&l) {
                    *held_stat.lock().unwrap() = Some((reused, frames));
                }
                if let Some((used, why)) = parse_native_kernel(&l) {
                    let badge = {
                        let mut ni = native_info.lock().unwrap();
                        ni.0 += 1;
                        if used {
                            ni.1 += 1;
                        } else if ni.2.is_none() {
                            ni.2 = Some(why);
                        }
                        if ni.1 == ni.0 {
                            if en { "Native GPU kernels".to_string() } else { "Native GPU-ядра".to_string() }
                        } else if let Some(reason) = &ni.2 {
                            format!("JIT/TRT ({reason})")
                        } else {
                            "JIT/TRT".to_string()
                        }
                    };
                    app_cl.state::<Queue>().update(&job_id, |j| j.native_status = Some(badge));
                    emit_queue(&app_cl);
                }
                let mut t = tail.lock().unwrap();
                t.push_back(l.clone());
                if t.len() > 12 {
                    t.pop_front();
                }
                ll.lock().unwrap().push(l);
            }
        });
        (h, log_lines)
    };

    let mut speed = Speed { samples: VecDeque::new() };
    let mut last_resume_gen = ctx.resume_gen.load(Ordering::SeqCst);
    let mut lines = BufReader::new(stdout).lines();
    let mut built_engine = false;
    let mut damage_count = 0u32;
    let mut texture_encoding = false;
    while let Ok(Some(l)) = lines.next_line().await {
        // drain stderr lines collected so far into the log, keeping order roughly
        for e in std::mem::take(&mut *err_task.1.lock().unwrap()) {
            ctx.log(&e);
        }
        if parse_damage_line(&l).is_some() {
            damage_count += 1;
            ctx.log(&l);
            ctx.app.state::<Queue>().update(ctx.id, |j| j.damage_spots = damage_count);
            emit_queue(ctx.app);
            continue;
        }
        if let Some(pframe) = parse_preview_line(&l) {
            if let Ok(bytes) = std::fs::read(preview_jpg) {
                if !bytes.is_empty() {
                    use base64::Engine as _;
                    let (ow, oh) = crate::preview::jpeg_size(&bytes);
                    let total = ctx
                        .app
                        .state::<Queue>()
                        .jobs
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|j| j.id == ctx.id)
                        .and_then(|j| j.progress.as_ref().map(|p| p.total))
                        .unwrap_or(0);
                    let raw_pts = if out_fps.0 > 0 {
                        (pframe.max(0) * 1000 * out_fps.1.max(1)) / out_fps.0
                    } else {
                        0
                    };
                    let pts_ms = if duration_ms > 0 { raw_pts.min(duration_ms) } else { raw_pts };
                    let payload = crate::preview::LiveJobFrame {
                        job_id: ctx.id.to_string(),
                        stage: "encode".into(),
                        frame: pframe,
                        total,
                        pts_ms,
                        duration_ms,
                        out_width: ow,
                        out_height: oh,
                        out_fps_num: out_fps.0,
                        out_fps_den: out_fps.1,
                        output: format!(
                            "data:image/jpeg;base64,{}",
                            base64::engine::general_purpose::STANDARD.encode(&bytes)
                        ),
                    };
                    ctx.app
                        .state::<Queue>()
                        .live_frames
                        .lock()
                        .unwrap()
                        .insert(ctx.id.to_string(), payload.clone());
                    let _ = ctx.app.emit("job-live-frame", &payload);
                }
            }
            continue;
        }
        let Some(mut p) = parse_progress(&l) else {
            ctx.log(&l);
            continue;
        };
        if p.total <= 0 {
            if let Some((_, estimate)) = interpolation.as_ref() {
                p.total = (*estimate).max(p.frame);
            }
        }
        let cur_gen = ctx.resume_gen.load(Ordering::SeqCst);
        if cur_gen != last_resume_gen {
            speed.samples.clear();
            last_resume_gen = cur_gen;
        }
        let t = ctx.active_elapsed_secs();
        match p.phase.as_str() {
            "build_engine" => {
                built_engine = true;
                ctx.set_processing(
                    "build_engine",
                    if en {
                        "Building TensorRT engine (once per resolution)"
                    } else {
                        "Сборка движка TensorRT (один раз для этого размера)"
                    },
                    Some(p.pct as f64),
                    0,
                    0,
                    None,
                    None,
                    processing,
                );
            }
            _ => {
                if tracks_texture && !texture_encoding && p.frame > 0 {
                    texture_encoding = true;
                    queue.update_current_slot(ctx.id, |current| current.texture_encoding = true);
                }
                let measured = speed.push(t, p.frame);
                let fps = measured.or(if p.fps > 0.0 { Some(p.fps) } else { None });
                let raw_pct = if p.total > 0 {
                    Some((p.frame as f64 / p.total as f64 * 100.0).min(100.0))
                } else {
                    None
                };
                let pct = match (raw_pct, seg_progress) {
                    (Some(rp), Some((base, span))) => Some((base + rp / 100.0 * span).clamp(0.0, 100.0)),
                    (rp, _) => rp,
                };
                let eta = match (fps, p.total > 0, seg_progress) {
                    (Some(f), true, Some((_, span))) if f > 0.0 && span > 0.5 => {
                        let rem_in_seg = ((p.total - p.frame).max(0)) as f64 / f;
                        let rem_after_segs = ((100.0 - pct.unwrap_or(0.0)).max(0.0) / span - (1.0 - raw_pct.unwrap_or(0.0) / 100.0)).max(0.0) * (p.total as f64 / f);
                        Some(rem_in_seg + rem_after_segs)
                    }
                    (Some(f), true, None) if f > 0.0 => Some(((p.total - p.frame).max(0)) as f64 / f),
                    _ => None,
                };
                ctx.set_processing(
                    "encode",
                    encode_label,
                    pct,
                    p.frame,
                    p.total,
                    fps,
                    eta,
                    processing,
                );
            }
        }
    }
    let status = child.wait().await;
    queue.update_current_slot(ctx.id, |current| current.texture_token = None);
    let status = status.map_err(|e| e.to_string())?;
    let input_status = if let Some((mut stream, _)) = interpolation {
        if !status.success() { let _ = stream.child.start_kill(); }
        stream.finish().await
    } else {
        Ok(())
    };
    let _ = err_task.0.await;
    for e in std::mem::take(&mut *err_task.1.lock().unwrap()) {
        ctx.log(&e);
    }
    ctx.log(&format!("aji_encode exit: {:?} (engine build: {built_engine}, damage: {damage_count})", status.code()));
    if cancelled.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    if let Err(error) = input_status {
        if status.success() {
            return Err(error);
        }
        ctx.log(&error);
    }
    if settings.upscale_enabled && passthrough.load(Ordering::SeqCst) {
        return Err(if en {
            "Engine ran in passthrough mode without applying any neural model. Output discarded.".into()
        } else {
            "Движок не применил ни одной модели (режим passthrough). Нейросетевая обработка не выполнена, результат удалён.".into()
        });
    }
    if !status.success() {
        let code = status.code().unwrap_or(-1);
        if code == 3 {
            return Err(if en {
                "Corrupt frame detected in source video (exit code 3). Enable \"Continue on corrupt frames\" in Source settings to bypass damaged spots.".into()
            } else {
                "В исходном видео обнаружен повреждённый кадр (код 3). Чтобы обойти битые участки и завершить рендер, выберите режим «Продолжать при битых кадрах» в разделе «Источник».".into()
            });
        }
        let t: Vec<String> = tail.lock().unwrap().iter().cloned().collect();
        let msg = t.iter().rev().find(|l| crate::vsdrba::should_spool(l))
            .or_else(|| t.iter().rev().find(|l| !l.trim().is_empty())).cloned().unwrap_or_default();
        return Err(if en {
            format!("Engine exited with error (code {code}). {msg}")
        } else {
            format!("Движок завершился с ошибкой (код {code}). {msg}")
        });
    }

    let held = *held_stat.lock().unwrap();
    ctx.app.state::<Queue>().update(ctx.id, |j| {
        let merged_held = if seg_progress.is_some() {
            match (j.reused_frames, held) {
                (Some((r0, f0)), Some((r1, f1))) => Some((r0 + r1, f0 + f1)),
                (None, h) => h,
                (prev, None) => prev,
            }
        } else {
            held
        };
        let merged_damage = if seg_progress.is_some() {
            j.damage_spots + damage_count
        } else {
            damage_count
        };
        j.reused_frames = merged_held;
        j.damage_spots = merged_damage;
        let mut notes = Vec::new();
        if let Some((reused, frames)) = merged_held {
            if reused > 0 && frames > 0 {
                let pct = (reused as f64 / frames as f64 * 100.0).round() as i64;
                let pct_str = if pct == 0 { "<1%".into() } else { format!("{pct}%") };
                notes.push(if en {
                    format!("Held-frame reuse: {pct_str} ({reused} of {frames} frames)")
                } else {
                    format!("Повтор статики: {pct_str} ({reused} из {frames} кадр.)")
                });
            }
        }
        if merged_damage > 0 {
            notes.push(if en {
                format!("Concealed corrupt spots: {merged_damage}")
            } else {
                format!("Скрыто повреждённых участков: {merged_damage}")
            });
        }
        if !notes.is_empty() {
            j.note = Some(notes.join("; "));
        }
    });
    Ok(())
}

pub struct ProgressLine {
    pub phase: String,
    pub frame: i64,
    pub total: i64,
    pub fps: f64,
    pub pct: i32,
}

/// `PROGRESS phase=%s frame=%lld total=%lld fps=%.2f pct=%d`
pub fn parse_progress(line: &str) -> Option<ProgressLine> {
    let rest = line.trim().strip_prefix("PROGRESS ")?;
    let mut p = ProgressLine { phase: String::new(), frame: 0, total: 0, fps: 0.0, pct: 0 };
    for kv in rest.split_whitespace() {
        let (k, v) = kv.split_once('=')?;
        match k {
            "phase" => p.phase = v.to_string(),
            "frame" => p.frame = v.parse().unwrap_or(0),
            "total" => p.total = v.parse().unwrap_or(0),
            "fps" => p.fps = v.parse().unwrap_or(0.0),
            "pct" => p.pct = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    Some(p)
}

/// `held frames: reused 1055 of 3412 (30.9%)`
pub fn parse_held_frames(line: &str) -> Option<(i64, i64)> {
    let rest = line.trim().strip_prefix("held frames: reused ")?;
    let (r_str, after) = rest.split_once(" of ")?;
    let f_str = after.split_whitespace().next()?;
    let reused: i64 = r_str.parse().ok()?;
    let frames: i64 = f_str.parse().ok()?;
    if frames > 0 && reused <= frames {
        Some((reused, frames))
    } else {
        None
    }
}

/// `DAMAGE t=12.345 frame=296`
pub fn parse_damage_line(line: &str) -> Option<(f64, i64)> {
    let rest = line.trim().strip_prefix("DAMAGE ")?;
    let mut t = None;
    let mut frame = None;
    for kv in rest.split_whitespace() {
        let (k, v) = kv.split_once('=')?;
        match k {
            "t" => t = v.parse().ok(),
            "frame" => frame = v.parse().ok(),
            _ => {}
        }
    }
    Some((t?, frame?))
}

/// `PREVIEW frame=104`
pub fn parse_preview_line(line: &str) -> Option<i64> {
    let rest = line.trim().strip_prefix("PREVIEW ")?;
    for kv in rest.split_whitespace() {
        let (k, v) = kv.split_once('=')?;
        if k == "frame" {
            return v.parse().ok();
        }
    }
    None
}

/// `"3. Native kernels: <model> (<what>)"` or `"3. Native kernels not used for <model>: <why>; using TensorRT"`
pub fn parse_native_kernel(line: &str) -> Option<(bool, String)> {
    let s = line.trim();
    let idx = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    let text = if idx > 0 && s[idx..].starts_with(". ") { &s[idx + 2..] } else { s };
    if let Some(detail) = text.strip_prefix("native kernels: ") {
        return Some((true, detail.to_string()));
    }
    if let Some(rest) = text.strip_prefix("Native kernels: ") {
        let open = rest.find(" (")?;
        if rest.ends_with(')') {
            return Some((true, rest[open + 2..rest.len() - 1].to_string()));
        }
    }
    if let Some(rest) = text.strip_prefix("Native kernels not used for ") {
        let colon = rest.find(": ")?;
        let mut why = &rest[colon + 2..];
        if let Some(tail) = why.rfind("; using ") {
            why = &why[..tail];
        }
        return Some((false, why.to_string()));
    }
    None
}

#[allow(clippy::too_many_arguments)]
async fn run_remux(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    r: &RenderSettings,
    source: &MediaInfo,
    plan: &Plan,
    tmp: &Path,
    orig_input: &Path,
    manifest: Option<&crate::passthrough::Manifest>,
    orig_trim_offset_sec: f64,
    trim_dur_sec: Option<f64>,
    credit_mask_info: Option<((i64, i64), (i64, i64), Option<(i64, i64, i64, i64)>)>,
    out: &Path,
    cancelled: &Arc<AtomicBool>,
) -> Result<(), String> {
    let ffprobe = paths.ffprobe_exe();
    let t = tmp.to_path_buf();
    let en = ctx.en;
    let mid = tokio::task::spawn_blocking(move || probe::probe(&ffprobe, &t, en)).await.map_err(|e| e.to_string())??;

    let post_vfs = post_video_filters(paths, r);
    let post_vf = (!post_vfs.is_empty()).then(|| post_vfs.join(","));
    let args = remux_args(
        r, source, &mid, plan, post_vf.as_deref(), tmp, orig_input, manifest,
        &paths.ffprobe_exe(), orig_trim_offset_sec, trim_dur_sec, credit_mask_info, out,
    )?;
    ctx.log(&format!("remux: {}", engine::display_command(&paths.ffmpeg_exe(), &args)));
    let mut cmd = proc::command(&paths.ffmpeg_exe());
    cmd.args(&args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let kill = Arc::new(KillJob::new().map_err(|e| e.to_string())?);
    let mut child = match cmd.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            return Err(if ctx.en {
                format!("Failed to start ffmpeg: {e}")
            } else {
                format!("Не удалось запустить ffmpeg: {e}")
            });
        }
    };
    let _ = kill.assign(&child);
    let pid_vec: Vec<u32> = child.id().into_iter().collect();
    register_stage_pids(ctx.app, ctx.id, kill.clone(), &pid_vec);
    if cancelled.load(Ordering::SeqCst) {
        kill.terminate();
    }
    let mut stdin = child.stdin.take();
    let stderr = child.stderr.take().unwrap();
    let err_lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let el = err_lines.clone();
    let et = tokio::spawn(async move {
        let mut l = BufReader::new(stderr).lines();
        while let Ok(Some(x)) = l.next_line().await {
            el.lock().unwrap().push(x);
        }
    });
    let dur_us = mid.duration_ms.unwrap_or(0) as f64 * 1000.0;
    let remux_label = if ctx.en { "Muxing container" } else { "Сборка файла" };
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    while let Ok(Some(l)) = lines.next_line().await {
        if cancelled.load(Ordering::SeqCst) {
            if let Some(s) = stdin.as_mut() {
                let _ = s.write_all(b"q").await;
            }
            kill.terminate();
        }
        if let Some(v) = l.strip_prefix("out_time_us=") {
            if let (Ok(us), true) = (v.trim().parse::<f64>(), dur_us > 0.0) {
                ctx.set("remux", remux_label, Some((us / dur_us * 100.0).clamp(0.0, 100.0)), 0, 0, None, None);
            }
        }
    }
    let st = child.wait().await.map_err(|e| e.to_string())?;
    let _ = et.await;
    let errs = err_lines.lock().unwrap().clone();
    for e in &errs {
        ctx.log(e);
    }
    if cancelled.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    if !st.success() {
        let tail_err = errs.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or_default();
        return Err(if ctx.en {
            format!("Container muxing (ffmpeg) failed: {tail_err}")
        } else {
            format!("Сборка файла (ffmpeg) не удалась: {tail_err}")
        });
    }
    Ok(())
}

pub(crate) async fn write_sequence(paths: &PortablePaths, r: &RenderSettings, input: &Path, target: &Path) -> Result<(), String> {
    std::fs::create_dir(target).map_err(|e| e.to_string())?;
    let mut args = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into(),
        "-i".into(), input.to_string_lossy().into_owned(), "-map".into(), "0:v:0".into()];
    let filters = post_video_filters(paths, r);
    if !filters.is_empty() { args.extend(["-vf".into(), filters.join(",")]); }
    let pattern = if r.container == "seq_webp" {
        args.extend(["-c:v".into(), "libwebp".into(), "-q:v".into(), "95".into()]);
        "frame_%05d.webp"
    } else {
        args.extend(["-c:v".into(), "png".into()]);
        "frame_%05d.png"
    };
    let result = proc::command(&paths.ffmpeg_exe()).args(args).arg(target.join(pattern)).output().await
        .map_err(|e| e.to_string()).and_then(|output| {
            if output.status.success() { Ok(()) }
            else { Err(String::from_utf8_lossy(&output.stderr).trim().to_owned()) }
        });
    if result.is_err() { let _ = std::fs::remove_dir_all(target); }
    result
}

// Limit stroke closing and local contrast recovery to bright glyphs with
// a neighbouring dark outline. Keep the original chroma and upper frame.
pub(crate) fn text_reconstruction(ten_bit: bool) -> String {
    let peak = if ten_bit {1023} else {255};
    format!("split=4[txtbase][txtlight][txtdark][txtink];[txtlight]dilation=coordinates=24,erosion=coordinates=24,unsharp=5:5:0.65:5:5:0[txtfixed];[txtdark]erosion,erosion[txtlow];[txtink][txtlow]blend=all_expr='if(gte(Y,H*0.72)*gt(A,0.54*{peak})*gt(A-B,0.28*{peak}),0.75*{peak},0)',dilation=coordinates=24[txtmask];[txtbase][txtfixed][txtmask]maskedmerge=planes=1")
}

pub(crate) fn post_video_filters(paths: &PortablePaths, r: &RenderSettings) -> Vec<String> {
    let mut filters = Vec::new();
    if r.restore.enabled && r.restore.reconstruct_text {
        filters.push(text_reconstruction(r.encode.pix_fmt.ends_with("10") || r.encode.encoder=="prores_ks"));
    }
    if r.mastering.deband { filters.push("deband=1thr=0.02:2thr=0.02:3thr=0.02:blur=1".into()); }
    if r.mastering.grain_strength > 0 {
        filters.push(format!("noise=alls={}:allf=t+u", r.mastering.grain_strength.min(25)));
    }
    if let Ok(Some(lut)) = crate::lut::mastering_color_vf(&r.mastering, &paths.temp) { filters.push(lut); }
    filters
}

/// The final pass maps one processed video and every retained stream from the original.
#[allow(clippy::too_many_arguments)]
pub(crate) fn remux_args(
    r: &RenderSettings,
    source: &MediaInfo,
    mid: &MediaInfo,
    plan: &Plan,
    post_vf: Option<&str>,
    tmp: &Path,
    original: &Path,
    manifest: Option<&crate::passthrough::Manifest>,
    ffprobe: &Path,
    trim_offset: f64,
    trim_duration: Option<f64>,
    credit_mask: Option<((i64, i64), (i64, i64), Option<(i64, i64, i64, i64)>)>,
    out: &Path,
) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = ["-hide_banner", "-nostdin", "-nostats", "-loglevel", "warning",
        "-progress", "pipe:1", "-y", "-copyts"].into_iter().map(str::to_owned).collect();
    if let Some(source) = manifest.filter(|_| trim_duration.is_none()) {
        let intermediate = crate::passthrough::Manifest::read(ffprobe, tmp)?;
        args.extend(["-itsoffset".into(), format!("{:.9}", source.video_start() - intermediate.video_start())]);
    }
    args.extend(["-i".into(), tmp.to_string_lossy().into_owned()]);
    if manifest.is_some() {
        args.extend(["-i".into(), original.to_string_lossy().into_owned()]);
    }
    let mut filter = None;
    if let Some((descale, original_size, crop)) = credit_mask {
        let input = if manifest.is_some() { 2 } else { 1 };
        if trim_offset > 0.001 { args.extend(["-ss".into(), format!("{trim_offset:.3}")]); }
        if let Some(duration) = trim_duration { args.extend(["-t".into(), format!("{duration:.3}")]); }
        args.extend(["-i".into(), original.to_string_lossy().into_owned()]);
        filter = Some(crate::wave5::credit_mask_filter_complex(input, crop, descale.0, descale.1,
            original_size.0, original_size.1, plan.chain.final_w.max(2), plan.chain.final_h.max(2), post_vf));
    }
    if let Some(filter) = filter {
        args.extend(["-filter_complex".into(), filter, "-map".into(), "[vout]".into()]);
    } else {
        args.extend(["-map".into(), "0:v:0".into()]);
        if let Some(vf) = post_vf { args.extend(["-filter:v:0".into(), vf.into()]); }
    }
    if let Some(source) = manifest {
        source.add_maps(&mut args, 1, &r.container);
    } else {
        args.extend(["-map_metadata".into(), "-1".into(), "-map_chapters".into(), "-1".into()]);
    }
    args.extend(["-c".into(), "copy".into()]);
    if let Some(source) = manifest {
        source.add_conversions(&mut args);
    }
    if post_vf.is_some() || credit_mask.is_some() || engine::needs_ffv1_intermediate(r, source)
        || mid.video.as_ref().is_some_and(|v| v.codec == "ffv1" && r.encode.encoder != "ffv1")
    {
        let hdr = engine::hdr10_x265_params(r, source);
        let kbps = plan.est_video_kbps.or_else(|| engine::compute_target_video_kbps(r, source));
        let quality = engine::vquality_with_grain(&r.encode, r.mastering.av1_film_grain, kbps, hdr.as_deref());
        args.extend(["-c:v:0".into(), r.encode.encoder.clone(), "-pix_fmt:v:0".into(),
            crate::passthrough::video_pix_fmt(r).into(), "-fps_mode:v:0".into(), "passthrough".into()]);
        args.extend(quality.split_whitespace().map(str::to_owned));
    }
    args.extend(crate::passthrough::container_args(&r.container, manifest));
    args.push(out.to_string_lossy().into_owned());
    Ok(args)
}

pub(crate) fn existing_output(
    paths: &PortablePaths,
    render: &RenderSettings,
    source: &MediaInfo,
    plan: &Plan,
    en: bool,
) -> Option<PathBuf> {
    if !render.skip_existing_outputs {
        return None;
    }
    let path = engine::ideal_output_path(render, source, plan).ok()?;
    if !path.is_file() || path.as_os_str().eq_ignore_ascii_case(Path::new(&source.path).as_os_str()) {
        return None;
    }
    if source.is_cbz && render.manga_format == "pdf" {
        return crate::manga::has_pdf_trailer(&path).then_some(path);
    }

    let ffprobe = paths.ffprobe_exe();
    let output = probe::probe(&ffprobe, &path, en).ok()?;
    let valid = if source.is_cbz {
        output.is_cbz && output.pages_count.is_some() && output.pages_count == source.pages_count
    } else if source.is_image {
        output.is_image && verify(source, &output, plan, render, en).is_ok()
    } else {
        let expected_container = match render.container.as_str() {
            "mp4" | "mov" => "mov",
            "mkv" => "matroska",
            other => other,
        };
        let mut expected = source.clone();
        expected.duration_ms = engine::effective_duration_ms(render, source);
        output.container.split(',').any(|name| name == expected_container)
            && verify(&expected, &output, plan, render, en).is_ok()
            && output.duration_ms.is_some_and(|duration| {
                duration > 0 && has_video_at_end(&ffprobe, &path, output.start_ms, duration)
            })
    };
    valid.then_some(path)
}

fn has_video_at_end(ffprobe: &Path, file: &Path, start_ms: i64, duration_ms: u64) -> bool {
    let tail_ms = duration_ms.saturating_sub(2000);
    let threshold = start_ms as f64 + tail_ms as f64 - 1.0;
    // On Windows a seek near the first frame (e.g. 0.001% for a 2.001s
    // MP4) can succeed with zero packets. Read short clips sequentially.
    // On longer inputs retry from an earlier keyframe, keeping the same
    // acceptance threshold. Never accept a probe error or an empty result.
    for seek in tail_seeks(duration_ms) {
        let mut cmd = proc::std_command(ffprobe);
        cmd.args(["-v", "error", "-select_streams", "V:0"]);
        if seek > 0 {
            cmd.arg("-read_intervals").arg(format!("{}%", seek as f64 / 1000.0));
        }
        let Ok(result) = cmd.args(["-show_entries", "packet=pts_time", "-of", "csv=p=0"])
            .arg(file).output() else { return false; };
        if !result.status.success() || !result.stderr.is_empty() { return false; }
        if String::from_utf8_lossy(&result.stdout).lines()
            .filter_map(|line| line.split(',').next()?.parse::<f64>().ok())
            .any(|pts| pts.is_finite() && pts * 1000.0 >= threshold) {
            return true;
        }
    }
    false
}

fn tail_seeks(duration_ms: u64) -> impl Iterator<Item = u64> {
    let short = duration_ms <= 10_000;
    std::iter::once(if short { 0 } else { duration_ms - 2000 })
        .chain((!short).then(|| duration_ms - 10_000))
}

pub(crate) async fn decode_check(worker: Option<(&Ctx<'_>,&AtomicBool)>, ffmpeg: &Path, path: &Path, deep: bool,
    en: bool, duration: u64) -> Result<(), String> {
    let mut cmd = proc::command(ffmpeg);
    cmd.args(["-nostdin", "-v", "error", "-xerror", "-progress", "pipe:1", "-nostats"]);
    if !deep && duration > 4000 { cmd.args(["-sseof","-4"]); }
    cmd.arg("-i").arg(path).args(["-map","0:V:0"]);
    if deep { cmd.args(["-map","0:a?"]); }
    cmd.args(["-f","null","-"]).kill_on_drop(true).stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let kill = Arc::new(KillJob::new().map_err(|e| e.to_string())?);
    let child = cmd.spawn().map_err(|e| e.to_string())?;
    kill.assign(&child).map_err(|e| e.to_string())?;
    if let Some((ctx,cancelled))=worker {
        register_stage_pids(ctx.app, ctx.id, kill.clone(), &child.id().into_iter().collect::<Vec<_>>());
        if cancelled.load(Ordering::SeqCst) { kill.terminate(); }
    }
    let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
    let frames = String::from_utf8_lossy(&out.stdout).lines()
        .filter_map(|s| s.strip_prefix("frame=")?.trim().parse::<u64>().ok()).last();
    if !out.status.success() || frames.unwrap_or(0)==0 {
        if let Some((ctx,_))=worker {ctx.log(&String::from_utf8_lossy(&out.stderr));}
        return Err(if en { "Video decode check failed." } else { "Не удалось декодировать видео при проверке." }.into());
    }
    Ok(())
}

fn duration_matches(expected: u64, actual: u64) -> bool {
    expected.abs_diff(actual) <= (expected / 50).clamp(1500, 2500)
}

pub(crate) fn verify(
    src: &MediaInfo,
    out: &MediaInfo,
    plan: &Plan,
    r: &RenderSettings,
    en: bool,
) -> Result<(), String> {
    let v = out
        .video
        .as_ref()
        .ok_or(if en { "output has no video stream" } else { "в результате нет видеопотока" })?;
    let tol_px = if r.square_pixels != "off" { 2 } else { 0 };
    let size_mismatch = (v.width - plan.chain.final_w).abs() > tol_px
        || (v.height - plan.chain.final_h).abs() > tol_px;
    if size_mismatch && !plan.chain.approximate {
        return Err(if en {
            format!(
                "frame size {}×{}, expected {}×{}",
                v.width, v.height, plan.chain.final_w, plan.chain.final_h
            )
        } else {
            format!(
                "размер кадра {}×{}, ожидался {}×{}",
                v.width, v.height, plan.chain.final_w, plan.chain.final_h
            )
        });
    }
    if let (Some(a), Some(b)) = (src.duration_ms, out.duration_ms) {
        if !duration_matches(a,b) {
            return Err(if en {
                format!("duration {:.1} s, source is {:.1} s", b as f64 / 1000.0, a as f64 / 1000.0)
            } else {
                format!("длительность {:.1} с, у источника {:.1} с", b as f64 / 1000.0, a as f64 / 1000.0)
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_mp4_avoids_seek_and_long_video_has_bounded_fallback() {
        for duration in [500, 2000, 2001, 10000] {
            assert_eq!(tail_seeks(duration).collect::<Vec<_>>(), [0]);
        }
        assert_eq!(tail_seeks(1440021).collect::<Vec<_>>(), [1438021, 1430021]);
    }

    #[test]
    fn incomplete_or_changed_segment_never_resumes() {
        let path=std::env::temp_dir().join(format!("segment-{}",uuid::Uuid::new_v4()));
        let marker=path.with_extension("done");
        std::fs::write(&path,b"segment").unwrap();
        assert!(!matching_checkpoint(&path,&marker));
        std::fs::write(&marker,crate::components::sha256_file(&path).unwrap()).unwrap();
        assert!(matching_checkpoint(&path,&marker));
        std::fs::write(&path,b"changed").unwrap();
        assert!(!matching_checkpoint(&path,&marker));
        std::fs::remove_file(path).unwrap();
        std::fs::remove_file(marker).unwrap();
    }

    #[test]
    fn duration_and_resume_boundaries() {
        assert!(!duration_matches(1_440_000,1_430_000));
        assert!(duration_matches(1_440_000,1_439_900));
        let mut r = RenderSettings::default();
        r.chunked_resume = true;
        for (ms, expected) in [(119_999,"short"),(120_000,"available"),(599_000,"available"),(600_000,"available"),(601_000,"available")] {
            assert_eq!(resume_status(&r,&MediaInfo{duration_ms:Some(ms),..Default::default()}), expected);
        }
    }

    #[test]
    fn checkpoint_identity_changes_when_source_bytes_change() {
        let path = std::env::temp_dir().join(format!("aus-checkpoint-source-{}", uuid::Uuid::new_v4()));
        std::fs::write(&path, b"first").unwrap();
        let first = checkpoint_source_hash(&path).unwrap();
        assert_eq!(first, checkpoint_source_hash(&path).unwrap());
        std::fs::write(&path, b"other").unwrap();
        assert_ne!(first, checkpoint_source_hash(&path).unwrap());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn restores_interrupted_job_without_starting_it(){
        let root=std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let paths=PortablePaths::resolve_at(root.clone());
        let mut job=dummy_job("interrupted",Status::Running);
        job.paused=true;
        job.settings.chunked_resume=true;
        job.media.duration_ms=Some(1_440_000);
        std::fs::write(paths.queue_file(),serde_json::to_vec(&[job]).unwrap()).unwrap();
        let queue=Queue::load(&paths);
        let jobs=queue.jobs.lock().unwrap();
        assert_eq!(jobs.len(),1);
        assert!(jobs[0].status==Status::Queued && !jobs[0].paused);
        assert!(jobs[0].progress.is_none() && jobs[0].note.is_some());
        assert!(!queue.running.load(Ordering::SeqCst));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn checks_completed_outputs_without_requeueing() {
        let root=std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let paths=PortablePaths::resolve_at(root.clone());
        let file=root.join("episode.mp4");
        let mut job=dummy_job("episode",Status::Done);
        job.output=file.to_string_lossy().into_owned();
        job.output_size=Some(3);
        std::fs::write(paths.queue_file(),serde_json::to_vec(&[job]).unwrap()).unwrap();
        for size in [0,2,3] {
            if size>0 {std::fs::write(&file,vec![1u8;size]).unwrap();}
            let queue=Queue::load(&paths);
            let jobs=queue.jobs.lock().unwrap();
            assert!(jobs[0].status==Status::Done);
            assert_eq!(jobs[0].output_warning.is_some(),size!=3);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires two local FFmpeg video decoders"]
    async fn two_active_decoders_cancel_independently() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let q = Queue::load(&PortablePaths::resolve_at(root.clone()));
        let _scratch = crate::render_probe::Scratch(root);
        let ff = PathBuf::from(std::env::var_os("STUDIO_FF").unwrap());
        let start = |id: &str, file: &str, slot: &Mutex<Option<Current>>| {
            let child = proc::command(&ff).args(["-nostdin","-v","error","-re","-i"])
                .arg(std::env::var_os(file).unwrap()).args(["-map","0:V:0","-f","null","-"])
                .spawn().unwrap();
            let kill = Arc::new(KillJob::new().unwrap());
            kill.assign(&child).unwrap();
            *slot.lock().unwrap() = Some(Current {id:id.into(), ..Default::default()});
            attach_stage(&q, id, kill, &[child.id().unwrap()]);
            child
        };
        let mut a = start("a","STUDIO_RENDER_PROBE_VIDEO",&q.current);
        let mut b = start("b","STUDIO_LIVE_PREVIEW_VIDEO",&q.current_secondary);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        assert!(a.try_wait().unwrap().is_none() && b.try_wait().unwrap().is_none());
        assert!(!cancel_active(&q,"finished"));
        assert!(cancel_active(&q,"b"));
        assert!(!b.wait().await.unwrap().success());
        assert!(a.try_wait().unwrap().is_none());
        assert!(cancel_active(&q,"a"));
        assert!(!a.wait().await.unwrap().success());
    }

    #[test]
    fn workers_update_only_matching_slot() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let q = Queue::load(&PortablePaths::resolve_at(root.clone()));
        *q.current.lock().unwrap() = Some(Current { id:"a".into(), pids:vec![11], ..Default::default() });
        *q.current_secondary.lock().unwrap() = Some(Current { id:"b".into(), ..Default::default() });
        q.update_current_slot("b", |c| { c.pids=vec![22]; c.cancelled.store(true,Ordering::SeqCst); });
        q.update_current_slot("gone", |_| panic!("stale job"));
        let a = q.current.lock().unwrap();
        assert_eq!(a.as_ref().unwrap().pids, [11]);
        assert!(!a.as_ref().unwrap().cancelled.load(Ordering::SeqCst));
        assert_eq!(q.current_secondary.lock().unwrap().as_ref().unwrap().pids,[22]);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn previews_and_cancelled_jobs_do_not_trigger_batch_actions() {
        let mut j=dummy_job("preview",Status::Done);
        assert!(j.counts_in_batch(false));
        assert!(!j.counts_in_batch(true));
        j.preview_clip=true;
        assert!(!j.counts_in_batch(false));
        j.preview_clip=false;
        j.comparison=true;
        assert!(!j.counts_in_batch(false));
    }

    #[test]
    fn multi_trim_without_primary_maps_only_highlights() {
        let mut j=dummy_job("trim",Status::Done);
        j.media.duration_ms=Some(60_000);
        j.settings.trim_enabled=true;
        j.settings.multi_trim_ranges=vec![
            crate::settings::TimeRange { start_sec:5.,end_sec:7. },
            crate::settings::TimeRange { start_sec:20.,end_sec:23. }];
        assert_eq!(engine::effective_duration_ms(&j.settings,&j.media),Some(5000));
        assert_eq!(engine::metric_window(&j,1.75),Some((6.75,0.25)));
        assert_eq!(engine::metric_window(&j,2.),Some((20.,0.6)));
        assert!(engine::metric_window(&j,5.).is_none());
    }

    fn dummy_job(id: &str, status: Status) -> Job {
        Job {
            id: id.into(),
            input: format!("{id}.mkv"),
            file_name: format!("{id}.mkv"),
            output: format!("{id}_out.mkv"),
            created_at: "2026-01-01T00:00:00Z".into(),
            started_at: None,
            finished_at: None,
            status,
            settings: RenderSettings::default(),
            prepared_tracks: None,
            media: MediaInfo {
                path: format!("{id}.mkv"),
                file_name: format!("{id}.mkv"),
                container: "matroska".into(),
                size_bytes: 100,
                duration_ms: Some(1000),
                ..Default::default()
            },
            summary: String::new(),
            backend: "TensorRT".into(),
            backend_override: None,
            progress: None,
            segments: Vec::new(),
            active_segment: None,
            error: None,
            note: None,
            log_path: None,
            output_size: None, output_warning: None, verified_output: None, resume_status: None,
            peak_vram_bytes: None,
            comparison: false,
            preview_clip: false,
            native_status: None,
            reused_frames: None,
            damage_spots: 0,
            paused: false,
        }
    }

    #[test]
    fn legacy_queue_jobs_keep_the_container_and_default_to_full_export() {
        let job = dummy_job("legacy", Status::Queued);
        let mut data = serde_json::to_value(job).unwrap();
        data.as_object_mut().unwrap().remove("preview_clip");
        data["output"] = "legacy-out.mp4".into();
        data["settings"]["container"] = "mp4".into();
        data["settings"]["streams"] = serde_json::json!({"audio_mode": "none", "subs_mode": "none"});
        let restored: Job = serde_json::from_value(data).unwrap();
        assert_eq!(restored.output, "legacy-out.mp4");
        assert_eq!(restored.settings.container, "mp4");
        assert!(!restored.is_preview());
    }

    #[test]
    fn move_queued_never_jumps_running_or_done() {
        let mut jobs = vec![
            dummy_job("done1", Status::Done),
            dummy_job("run1", Status::Running),
            dummy_job("q1", Status::Queued),
            dummy_job("done2", Status::Done),
            dummy_job("q2", Status::Queued),
        ];
        // q1 cannot move above Running/Done
        assert!(!move_queued_in_slice(&mut jobs, "q1", -1));
        assert!(!move_queued_in_slice(&mut jobs, "run1", 1));
        // q2 swaps with q1 across done2 without disturbing done1/run1/done2
        assert!(move_queued_in_slice(&mut jobs, "q2", -1));
        let ids: Vec<&str> = jobs.iter().map(|j| j.id.as_str()).collect();
        assert_eq!(ids, vec!["done1", "run1", "q2", "done2", "q1"]);
    }

    #[test]
    fn progress_line() {
        let p = parse_progress("PROGRESS phase=encode frame=128 total=34047 fps=46.25 pct=0").unwrap();
        assert_eq!((p.phase.as_str(), p.frame, p.total), ("encode", 128, 34047));
        assert!((p.fps - 46.25).abs() < 0.001);
        let b = parse_progress("PROGRESS phase=build_engine frame=0 total=0 fps=0.00 pct=100").unwrap();
        assert_eq!(b.pct, 100);
        assert!(parse_progress("aji: something").is_none());
    }

    #[test]
    fn parses_v032_telemetry_lines() {
        assert_eq!(parse_held_frames("held frames: reused 1055 of 3412 (30.9%)"), Some((1055, 3412)));
        assert_eq!(parse_held_frames("held frames: not reused (RIFE chain)"), None);
        assert_eq!(parse_damage_line("DAMAGE t=14.014 frame=336"), Some((14.014, 336)));
        assert_eq!(parse_preview_line("PREVIEW frame=0"), Some(0));
        assert_eq!(parse_preview_line("PREVIEW frame=1042"), Some(1042));
        assert_eq!(parse_preview_line("PROGRESS phase=encode frame=10"), None);
        assert_eq!(
            parse_native_kernel("3. Native kernels: 2x_AnimeJaNai_HD_V3.1 (SPANF3 mma.sync)"),
            Some((true, "SPANF3 mma.sync".into()))
        );
        assert_eq!(
            parse_native_kernel("4. Native kernels not used for custom_model: unsupported op; using TensorRT"),
            Some((false, "unsupported op".into()))
        );
    }

    #[test]
    fn speed_needs_a_second() {
        let mut s = Speed { samples: VecDeque::new() };
        assert!(s.push(0.0, 0).is_none());
        assert!(s.push(0.5, 32).is_none());
        let f = s.push(2.0, 96).unwrap();
        assert!((f - 48.0).abs() < 0.01);
    }

}


fn needs_qc_balance(range: Option<(i64,i64)>, points: &[f64]) -> bool {
    let Some((start,end)) = range else { return !points.is_empty() };
    points.iter().any(|&sec| sec.is_finite() && sec>=0.
        && sec*1000. >= start as f64-600. && sec*1000. < end as f64)
}

#[test]
fn qc_covers_sample_across_scene_boundary() {
    assert!(needs_qc_balance(Some((3000,5000)), &[2.7]));
    assert!(!needs_qc_balance(Some((0,2500)), &[2.7]));
    assert!(!needs_qc_balance(Some((4000,6000)), &[2.7]));
    assert!(needs_qc_balance(None, &[2.7]));
}
