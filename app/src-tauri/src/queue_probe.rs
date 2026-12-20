use crate::{commands, components, engine, jobs, portable::PortablePaths, preview::PreviewState, render_probe, settings};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager, State};

const FALLBACKS: &[&str] = &["vulkan", "tensorrt-rtx", "tensorrt", "directml"];

#[derive(Serialize, Deserialize)]
pub struct TestedJob {
    id: String,
    signature: String,
}

#[derive(Serialize)]
pub struct QueueProbeResult {
    jobs: Vec<TestedJob>,
    file_name: String,
    summary: String,
    checked: Vec<String>,
    backend: Option<String>,
    suggestion: Option<String>,
    vram_peak: Option<u64>,
    error: Option<String>,
}

fn signature(job: &jobs::Job) -> String {
    let modified = std::fs::metadata(&job.input).ok()
        .and_then(|meta| Some((meta.len(), meta.modified().ok()?)));
    let bytes = serde_json::to_vec(&(&job.input, &job.settings, &job.backend_override, modified)).unwrap_or_default();
    hex::encode(Sha256::digest(bytes))
}

fn group_key(job: &jobs::Job) -> Vec<u8> {
    let mut render = job.settings.clone();
    render.output_dir.clear();
    render.name_template.clear();
    render.episode_overrides.clear();
    let mut video = job.media.video.clone();
    if let Some(video) = &mut video { video.frames = None; }
    let zones = engine::effective_rife_exclude_zones(&render, &job.media);
    serde_json::to_vec(&(video, render, zones, job.backend_override.as_deref())).unwrap_or_default()
}

impl QueueProbeResult {
    fn new(group: &[jobs::Job]) -> Self {
        let job = &group[0];
        Self {
            jobs: group.iter().map(|job| TestedJob { id: job.id.clone(), signature: signature(job) }).collect(),
            file_name: job.file_name.clone(), summary: job.summary.clone(),
            checked: Vec::new(), backend: None, suggestion: None, vram_peak: None, error: None,
        }
    }
}

#[tauri::command]
pub async fn probe_render_queue(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, jobs::Queue>,
    preview: State<'_, PreviewState>,
    bench: State<'_, commands::BenchmarkState>,
) -> Result<Vec<QueueProbeResult>, String> {
    let cfg = settings::load(&paths);
    let en = settings::is_english(&cfg.language);
    let (_active, cancel) = render_probe::begin_probe(&queue, &bench, en)?;
    let stopped = || cancel.load(Ordering::SeqCst) || queue.snapshot().running;
    preview.cancel();
    let _preview_guard = preview.op_lock.lock().await;
    *preview.session.lock().unwrap() = None;
    let hw = commands::ensure_hw(&paths, &queue, false).await;
    components::sync_aji_runtime_json(&paths);
    let mut groups: Vec<Vec<jobs::Job>> = Vec::new();
    let mut indexes = HashMap::new();
    let mut results = Vec::new();
    for mut job in queue.snapshot().jobs.into_iter().filter(|job| job.status == jobs::Status::Queued && !job.comparison && !job.preview_clip) {
        let issue = if job.media.is_sequence || job.media.is_image || job.media.is_cbz {
            Some(if en { "The sample check is available for videos." } else { "Пробный рендер доступен для видео." })
        } else if !Path::new(&job.input).is_file() {
            Some(if en { "Source file is missing." } else { "Исходный файл не найден." })
        } else { None };
        if let Some(issue) = issue {
            let mut row = QueueProbeResult::new(&[job]);
            row.error = Some(issue.into());
            results.push(row);
            continue;
        }
        job.media.path.clone_from(&job.input);
        let index = *indexes.entry(group_key(&job)).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[index].push(job);
    }
    let total = groups.len();
    for (index, group) in groups.into_iter().enumerate() {
        if stopped() { break; }
        let job = &group[0];
        let mut row = QueueProbeResult::new(&group);
        let mut candidate = cfg.clone();
        if let Some(backend) = &job.backend_override { candidate.backend.clone_from(backend); }
        let first = candidate.backend.clone();
        let mut tried = HashSet::new();
        for preference in std::iter::once(first.as_str()).chain(FALLBACKS.iter().copied()) {
            if stopped() { break; }
            candidate.backend = preference.into();
            if engine::resolve_backend(&candidate, &paths, &hw).is_err() && preference != first {
                continue;
            }
            let plan = engine::plan_preview(&job.settings, &candidate, &job.media, &paths, &hw);
            if !plan.errors.is_empty() {
                row.error.get_or_insert_with(|| plan.errors.join("\n"));
                if plan.issues.iter().any(|issue| issue.blocking && !matches!(issue.target, engine::PlanTarget::Backend)) { break; }
                continue;
            }
            if !tried.insert(plan.backend.clone()) { continue; }
            row.checked.push(plan.backend_label.clone());
            let _ = app.emit("queue-probe-progress", serde_json::json!({
                "current": index + 1, "total": total, "file_name": job.file_name, "backend": plan.backend_label,
            }));
            match render_probe::execute(&paths, &hw, job.settings.clone(), &candidate, &job.media, &stopped).await {
                Ok(report) if report.error.is_none() => {
                    row.backend = Some(report.backend);
                    row.vram_peak = report.vram_peak;
                    row.suggestion = (preference != first).then_some(preference.to_owned());
                    row.error = None;
                    break;
                }
                Ok(report) => row.error = report.error,
                Err(error) => row.error = Some(error),
            }
        }
        if stopped() { break; }
        results.push(row);
    }
    Ok(results)
}

#[tauri::command]
pub fn apply_queue_probe_backend(
    app: AppHandle, jobs: Vec<TestedJob>, backend: String,
) -> Result<usize, String> {
    let paths = app.state::<PortablePaths>();
    let mut cfg = settings::load(&paths);
    let en = settings::is_english(&cfg.language);
    if !FALLBACKS.contains(&backend.as_str()) {
        return Err(if en { "Unsupported fallback." } else { "Неподдерживаемый резервный бэкенд." }.into());
    }
    cfg.backend.clone_from(&backend);
    let queue = app.state::<jobs::Queue>();
    let hw = queue.hw.lock().unwrap().clone().unwrap_or_default();
    let (_, label, _) = engine::resolve_backend(&cfg, &paths, &hw)?;
    let signatures: HashMap<_, _> = jobs.into_iter().map(|job| (job.id, job.signature)).collect();
    let mut applied = 0;
    {
        let mut entries = queue.jobs.lock().unwrap();
        for job in entries.iter_mut().filter(|job| job.status == jobs::Status::Queued) {
            if signatures.get(&job.id).is_some_and(|expected| *expected == signature(job)) {
                job.backend_override = Some(backend.clone());
                job.backend.clone_from(&label);
                applied += 1;
            }
        }
    }
    if applied > 0 { jobs::save_and_emit(&app); }
    Ok(applied)
}
