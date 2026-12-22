//! Tauri IPC commands connecting the React studio UI to the Rust engine.

use crate::components::{self, ComponentManager, ComponentStatus};
use crate::engine::{self, Plan};
use crate::hw::Hardware;
use crate::jobs::{self, Job, Queue, QueueSnapshot};
use crate::models::{self, ModelInfo, RifeInfo};
use crate::portable::PortablePaths;
use crate::preview::{self, Frame as PreviewFrame, LiveJobFrame, PreviewState, QueuePreviewFrame};
use crate::probe::{self, MediaInfo};
use crate::proc;
use crate::settings::{self, AppSettings, Profile, RenderSettings};
use serde::Serialize;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager, State};

#[derive(Serialize)]
pub struct BootstrapPayload {
    pub existing_setup: bool,
    pub paths: PortablePaths,
    pub free_bytes: Option<u64>,
    pub cache_bytes: u64,
    pub hardware: Hardware,
    pub models: Vec<ModelInfo>,
    pub rife_models: Vec<RifeInfo>,
    pub vsdrba_installed: bool,
    pub trt_engines: Vec<crate::wave5::TrtEngineEntry>,
    pub settings: AppSettings,
    pub system_language: String,
    pub profiles: Vec<Profile>,
    pub queue: QueueSnapshot,
    pub components: Vec<ComponentStatus>,
    pub startup_inputs: Vec<String>,
    pub analytics: crate::analytics::StudioAnalytics,
    pub explorer_menu_enabled: bool,
}

pub(crate) async fn ensure_hw(paths: &PortablePaths, queue: &Queue, force: bool) -> Hardware {
    let stale = queue
        .hw
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|h| h.error.is_some() && paths.aji_exe().is_file());
    if !force && !stale {
        if let Some(hw) = queue.hw.lock().unwrap().clone() {
            return hw;
        }
    }
    components::sync_aji_runtime_json(paths);
    let en = settings::is_english(&settings::load(paths).language);
    let aji = paths.aji_exe();
    let hw = tokio::task::spawn_blocking(move || crate::hw::detect(&aji, en))
        .await
        .unwrap_or_default();
    *queue.hw.lock().unwrap() = Some(hw.clone());
    hw
}

#[tauri::command]
pub async fn bootstrap(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    mgr: State<'_, ComponentManager>,
    startup_args: State<'_, crate::automation::StartupArgsState>,
) -> Result<BootstrapPayload, String> {
    let p = paths.inner().clone();
    let hw = ensure_hw(&p, &queue, false).await;
    let mut app_settings = settings::load(&p);

    // If stored encoder isn't available on this machine (e.g. moved portable folder to non-NVIDIA PC),
    // pick the best available hardware HEVC encoder or libx265.
    if !hw.encoders.iter().any(|e| e.name == app_settings.render.encode.encoder) {
        if let Some(best) = hw
            .encoders
            .iter()
            .find(|e| e.name == "hevc_nvenc" || e.name == "hevc_qsv" || e.name == "hevc_amf")
        {
            app_settings.render.encode.encoder = best.name.clone();
            app_settings.render.encode.preset = if best.name.ends_with("nvenc") {
                "p5".into()
            } else if best.name.ends_with("amf") {
                "quality".into()
            } else {
                "slow".into()
            };
            app_settings.render.encode.quality = 19;
        } else {
            app_settings.render.encode.encoder = "libx265".into();
            app_settings.render.encode.preset = "slow".into();
            app_settings.render.encode.quality = 16;
        }
    }

    if app_settings.device != "auto" && !app_settings.device.is_empty() {
        if let Some(matched) = hw
            .gpus
            .iter()
            .find(|g| g.id == app_settings.device)
            .or_else(|| hw.gpus.iter().find(|g| g.index.to_string() == app_settings.device))
        {
            app_settings.device = matched.id.clone();
        } else if !hw.gpus.is_empty() {
            app_settings.device = "auto".into();
        }
    }

    let en = settings::is_english(&app_settings.language);
    let comps = components::list(&p, &hw, &mgr, en);
    let analytics = crate::analytics::load(&p);
    let explorer_menu_enabled = crate::automation::is_explorer_menu_registered();
    Ok(BootstrapPayload {
        existing_setup: p.settings_file().exists() || p.queue_file().exists(),
        free_bytes: proc::free_space(&p.data),
        cache_bytes: p.cache_bytes(),
        models: models::catalog(&p.models, en),
        rife_models: models::rife(&p.rife_models, en),
        vsdrba_installed: crate::vsdrba::is_installed(&p),
        trt_engines: crate::wave5::list_trt_engines(&p),
        profiles: settings::load_profiles(&p, en),
        queue: queue.snapshot(),
        components: comps,
        hardware: hw,
        settings: app_settings,
        system_language: settings::system_language().to_string(),
        startup_inputs: std::mem::take(&mut *startup_args.0.lock().unwrap()),
        analytics,
        explorer_menu_enabled,
        paths: p,
    })
}

#[tauri::command]
pub async fn refresh_hardware(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
) -> Result<Hardware, String> {
    Ok(ensure_hw(&paths, &queue, true).await)
}

#[derive(Serialize)]
pub struct ProbeBatchResult {
    pub media: Vec<MediaInfo>,
    pub errors: Vec<String>,
}

#[tauri::command]
pub async fn probe_paths(
    paths: State<'_, PortablePaths>,
    inputs: Vec<String>,
    recursive: bool,
) -> Result<ProbeBatchResult, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    let ffprobe = paths.ffprobe_exe();
    if !ffprobe.is_file() {
        return Err(if en {
            "FFprobe was not found. Open the Components tab and install FFmpeg.".into()
        } else {
            "Компонент FFprobe не найден. Откройте вкладку «Компоненты» и установите FFmpeg.".into()
        });
    }
    tokio::task::spawn_blocking(move || {
        let mut items: Vec<(String, Option<String>)> = Vec::new();
        for raw in inputs {
            let p = PathBuf::from(&raw);
            if p.is_dir() {
                let root_str = Some(p.to_string_lossy().into_owned());
                for f in probe::scan_folder(&p, recursive) {
                    items.push((f, root_str.clone()));
                }
            } else if p.is_file() {
                items.push((raw, None));
            }
        }
        // Deduplicate preserving order
        let mut seen = std::collections::HashSet::new();
        items.retain(|(f, _)| seen.insert(f.to_lowercase()));

        let mut media = Vec::new();
        let mut errors = Vec::new();
        for (f, root_opt) in items {
            match probe::probe(&ffprobe, Path::new(&f), en) {
                Ok(mut m) => {
                    m.source_root = root_opt;
                    media.push(m);
                }
                Err(e) => errors.push(format!("{}: {e}", Path::new(&f).file_name().unwrap_or_default().to_string_lossy())),
            }
        }
        Ok(ProbeBatchResult { media, errors })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn plan_signature(settings:&RenderSettings, media:&MediaInfo, plan:&Plan) -> Result<String,String> {
    use sha2::{Digest,Sha256};
    let mut normalized = settings.clone();
    normalized.episode_overrides.clear();
    let file = std::fs::metadata(&media.path).ok();
    let size = file.as_ref().map(|m|m.len());
    let modified = file.and_then(|m|m.modified().ok()).and_then(|t|t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|t|t.as_nanos().to_string());
    let data=serde_json::to_vec(&(normalized,media,plan,size,modified)).map_err(|e|e.to_string())?;
    Ok(hex::encode(Sha256::digest(data)))
}

#[derive(Serialize)]
pub struct FilePlanView {
    pub signature: String,
    pub input: String,
    pub file_name: String,
    pub output: String,
    pub output_dir: Option<String>,
    pub output_free_bytes: Option<u64>,
    pub resume_status: &'static str,
    #[serde(flatten)]
    pub disk: DiskBudget,
    pub estimated_bytes: Option<u64>,
    pub plan: Plan,
    pub effective_models: Vec<String>,
    pub effective_encoder: String,
    pub effective_rife: bool,
    pub planned_duration_ms: Option<u64>,
    pub quality_label: String,
    pub presets: Vec<(String, String)>,
    pub command: String,
}

#[tauri::command]
pub async fn plan_render(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    render: RenderSettings,
    media: Vec<MediaInfo>,
) -> Result<Vec<FilePlanView>, String> {
    let p = paths.inner().clone();
    let hw = ensure_hw(&p, &queue, false).await;
    let reserved = queue.reserved_outputs();
    tokio::task::spawn_blocking(move || build_render_plans(&p, &hw, &render, &media, reserved))
        .await
        .map_err(|e| e.to_string())?
}

fn build_render_plans(
    p: &PortablePaths,
    hw: &Hardware,
    render: &RenderSettings,
    media: &[MediaInfo],
    mut reserved: Vec<PathBuf>,
) -> Result<Vec<FilePlanView>, String> {
    let app_settings = settings::load(p);
    let en = settings::is_english(&app_settings.language);
    let profiles = settings::load_profiles(p, en);
    let mut out = Vec::with_capacity(media.len());
    let mut free_by_dir = std::collections::HashMap::new();
    let working_dir=p.effective_temp(&app_settings.custom_temp_dir);
    for m in media {
        let base_r = settings::match_routing_rule(m, &app_settings, &profiles, render)
            .map(|(_, r)| r)
            .unwrap_or_else(|| render.clone());
        let eff_r = settings::apply_episode_override(&base_r, m);
        let eff_qlabel = engine::quality_label(&eff_r.encode.encoder).to_string();
        let eff_presets: Vec<(String, String)> = engine::presets(&eff_r.encode.encoder, en)
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
        let mut pl = engine::plan(&eff_r, &app_settings, m, p, hw);
        let signature=plan_signature(&eff_r,m,&pl)?;
        let out_path = match engine::output_path(&eff_r, m, &pl, &reserved) {
            Ok(path) => path,
            Err(message) => {
                pl.errors.push(message.clone());
                pl.issues.push(engine::PlanIssue { target: engine::PlanTarget::Destination, blocking: true, message });
                PathBuf::from(&m.file_name)
            }
        };
        let output_dir = out_path.parent().filter(|dir| !dir.as_os_str().is_empty());
        let output_free_bytes = output_dir.and_then(|dir| {
            *free_by_dir.entry(dir.to_path_buf()).or_insert_with(|| proc::free_space(dir))
        });
        let estimated_bytes = estimated_output_bytes(&eff_r, m);
        let disk = disk_budget(&working_dir,
            output_dir.unwrap_or(&p.data), &eff_r, m, &pl);
        if disk.temp_free.is_some_and(|free| free < disk.temp_estimate) {
            let message = if en { "Insufficient working space on the temporary drive." }
                else { "Недостаточно места на диске временных файлов." }.to_string();
            pl.errors.push(message.clone());
            pl.issues.push(engine::PlanIssue {target: engine::PlanTarget::Destination, blocking: true, message});
        }
        if let (Some(estimated), Some(free)) = (estimated_bytes, output_free_bytes) {
            if estimated > free {
                let message = if en {
                    "Estimated file size exceeds the free space in the destination folder."
                } else {
                    "Ожидаемый размер файла превышает свободное место в папке сохранения."
                }.to_string();
                pl.warnings.push(message.clone());
                pl.issues.push(engine::PlanIssue { target: engine::PlanTarget::Destination, blocking: false, message });
            }
        }
        reserved.push(out_path.clone());
        let conf_path = working_dir.join("preview.conf");
        let stage_path = working_dir.join("video-stage.mkv");
        let inv = engine::aji_args(
            &eff_r,
            &app_settings,
            m,
            &pl,
            p,
            Path::new(&m.path),
            if pl.needs_remux { &stage_path } else { &out_path },
            &conf_path,
            pl.needs_remux,
        );
        let cmd = engine::display_command(&p.aji_exe(), &inv.args);
        let eff: Vec<String> = engine::effective_chain(&eff_r, m)
            .into_iter()
            .map(|s| s.model)
            .collect();
        out.push(FilePlanView {
            signature,
            input: m.path.clone(),
            file_name: m.file_name.clone(),
            output: out_path.to_string_lossy().into_owned(),
            output_dir: output_dir.map(|dir| dir.to_string_lossy().into_owned()),
            output_free_bytes,
            resume_status: jobs::resume_status(&eff_r,m), disk,
            estimated_bytes,
            plan: pl,
            effective_models: eff,
            effective_encoder: eff_r.encode.encoder.clone(),
            effective_rife: eff_r.rife.enabled,
            planned_duration_ms: engine::effective_duration_ms(&eff_r,m),
            quality_label: eff_qlabel,
            presets: eff_presets,
            command: cmd,
        });
    }
    Ok(out)
}

#[derive(Serialize)]
pub struct DiskBudget {
    pub temp_estimate: u64,
    pub temp_free: Option<u64>,
    pub shared_disk: bool,
}

pub fn disk_budget(temp: &Path, out: &Path, r: &RenderSettings, m: &MediaInfo, plan: &Plan) -> DiskBudget {
    let same = temp.components().next().zip(out.components().next())
        .is_some_and(|(a,b)| a.as_os_str().eq_ignore_ascii_case(b.as_os_str()));
    let output = estimated_output_bytes(r,m).unwrap_or_default();
    let chunks = jobs::resume_status(r,m) == "available";
    let external = engine::uses_external_interpolation(r) && engine::rife_active_for_media(r,m).0;
    let mut working = if plan.needs_remux || chunks || external { output } else { 0 };
    if chunks { working = working.saturating_add(output); }
    if external { working = working.saturating_add(m.size_bytes); }
    if same { working = working.saturating_add(output); }
    DiskBudget {temp_estimate: working, temp_free: proc::free_space(temp), shared_disk: same}
}

fn estimated_output_bytes(render: &RenderSettings, media: &MediaInfo) -> Option<u64> {
    let enc = &render.encode;
    if media.is_image || render.container.starts_with("seq_") ||
        matches!(enc.encoder.as_str(), "ffv1" | "prores_ks" | "dnxhd") {
        return None;
    }
    match enc.rate_mode.as_str() {
        "target_size" => Some(u64::from(enc.target_size_mb) * 1024 * 1024),
        "bitrate" => {
            let duration = engine::effective_duration_ms(render, media)?;
            let audio_kbps = u64::from(media.audio_bitrate_kbps);
            let kbps = u64::from(enc.bitrate_mbps) * 1000 + audio_kbps;
            Some(duration.saturating_mul(kbps) / 8)
        }
        _ => None,
    }
}

#[tauri::command]
pub fn encoder_meta(paths: State<'_, PortablePaths>, encoder: String) -> serde_json::Value {
    let en = settings::is_english(&settings::load(&paths).language);
    let presets: Vec<serde_json::Value> = engine::presets(&encoder, en)
        .into_iter()
        .map(|(v, l)| serde_json::json!({ "value": v, "label": l }))
        .collect();
    serde_json::json!({
        "quality_label": engine::quality_label(&encoder),
        "presets": presets,
    })
}

struct PendingBatch {
    token: String,
    jobs: Vec<Job>,
    skipped: usize,
    saved_render: Option<RenderSettings>,
    start_now: bool,
}

#[derive(Default)]
pub struct ExportApprovals(std::sync::Mutex<Option<PendingBatch>>);

#[derive(Serialize)]
pub struct FileConversion {
    file_name: String,
    input: String,
    container: String,
    tracks: Vec<crate::passthrough::TrackConversion>,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum EnqueueOutcome {
    Queued { queue: QueueSnapshot },
    ApprovalRequired { token: String, files: Vec<FileConversion> },
}

#[tauri::command]
pub async fn enqueue_jobs(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    preview_state: State<'_, PreviewState>,
    approvals: State<'_, ExportApprovals>,
    render: RenderSettings,
    media: Vec<MediaInfo>,
    start_now: bool,
    preview_clip: Option<bool>,
    signatures: Option<Vec<String>>,
) -> Result<EnqueueOutcome, String> {
    let p = paths.inner().clone();
    let app_settings = settings::load(&p);
    let en = settings::is_english(&app_settings.language);
    if media.is_empty() {
        return Err(if en {
            "Select at least one video file first.".into()
        } else {
            "Сначала выберите хотя бы одно видео.".into()
        });
    }
    let hw = ensure_hw(&p, &queue, false).await;
    let profiles = settings::load_profiles(&p, en);
    let mut reserved = queue.reserved_outputs();
    let mut new_jobs: Vec<Job> = Vec::with_capacity(media.len());
    let mut skipped_count = 0usize;
    let mut errors = Vec::new();
    let preview_clip = preview_clip.unwrap_or_default();

    for (index,m) in media.into_iter().enumerate() {
        let route = if preview_clip { None } else {
            settings::match_routing_rule(&m, &app_settings, &profiles, &render)
        };
        let mut eff_r = if preview_clip {
            let mut clip = render.clone();
            clip.multi_trim_ranges.clear();
            clip.media_server_ready = false;
            clip.scene_cut_mode = "off".into();
            clip.skip_existing_outputs = false;
            clip
        } else {
            settings::apply_episode_override(route.as_ref().map_or(&render, |(_, r)| r), &m)
        };
        eff_r.episode_overrides.clear();

        let pl = if preview_clip {
            engine::plan_preview(&eff_r, &app_settings, &m, &p, &hw)
        } else {
            engine::plan(&eff_r, &app_settings, &m, &p, &hw)
        };
        if !pl.errors.is_empty() {
            errors.push(format!("{}: {}", m.file_name, pl.errors.join("\n")));
            continue;
        }
        if let Some(expected)=&signatures {
            let actual=plan_signature(&eff_r,&m,&pl)?;
            if expected.get(index)!=Some(&actual) {
                return Err(if en {"The input or settings changed. Refresh the source and review the plan."}
                    else {"Изменился исходник или параметры. Обновите файл и проверьте сводку."}.into());
            }
        }
        if eff_r.skip_existing_outputs {
            let (paths, render, media, plan) = (p.clone(), eff_r.clone(), m.clone(), pl.clone());
            let existing = tokio::task::spawn_blocking(move || jobs::existing_output(&paths, &render, &media, &plan, en))
                .await.map_err(|error| error.to_string())?;
            if existing.is_some() {
                skipped_count += 1;
                continue;
            }
        }
        let out_path = engine::output_path(&eff_r, &m, &pl, &reserved)?;
        reserved.push(out_path.clone());
        let mut job = jobs::make_job(&m.path.clone(), m, eff_r, &pl, out_path);
        job.preview_clip = preview_clip;
        if let Some((pname, _)) = route {
            job.note = Some(if en {
                format!("Auto-routed: {pname}")
            } else {
                format!("Автоправило: {pname}")
            });
        }
        new_jobs.push(job);
    }

    if !errors.is_empty() {
        return Err(errors.join("\n\n"));
    }
    let mut files = Vec::new();
    if !preview_clip {
        let path = p.clone();
        (new_jobs, files) = tokio::task::spawn_blocking(move || {
            let mut found = Vec::new();
            let mut errors = Vec::new();
            for job in &mut new_jobs {
                if job.media.is_sequence || !crate::passthrough::is_video_export(&job.settings, &job.media) {
                    continue;
                }
                match crate::passthrough::prepare(&path, &job.settings, &job.media, en) {
                    Ok(prepared) => {
                        if !prepared.changes.is_empty() {
                            found.push(FileConversion {
                                file_name: job.file_name.clone(), input: job.input.clone(),
                                container: job.settings.container.clone(), tracks: prepared.changes.clone(),
                            });
                        }
                        job.prepared_tracks = Some(prepared);
                    }
                    Err(error) => errors.push(format!("{}: {error}", job.file_name)),
                }
            }
            if errors.is_empty() { Ok((new_jobs, found)) } else { Err(errors.join("\n\n")) }
        }).await.map_err(|e| e.to_string())??;
    }

    let batch = PendingBatch { token: uuid::Uuid::new_v4().to_string(), jobs: new_jobs,
        skipped: skipped_count, saved_render: (!preview_clip).then_some(render), start_now };
    if !files.is_empty() {
        let token = batch.token.clone();
        *approvals.0.lock().unwrap() = Some(batch);
        return Ok(EnqueueOutcome::ApprovalRequired { token, files });
    }
    Ok(EnqueueOutcome::Queued { queue: commit_batch(&app, &p, &preview_state, batch) })
}

#[tauri::command]
pub fn resolve_track_approval(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    preview_state: State<'_, PreviewState>,
    approvals: State<'_, ExportApprovals>,
    token: String,
    accepted: bool,
) -> Result<Option<QueueSnapshot>, String> {
    let batch = {
        let mut pending = approvals.0.lock().unwrap();
        if pending.as_ref().is_some_and(|batch| batch.token == token) {
            pending.take()
        } else {
            None
        }
    };
    if !accepted {
        return Ok(None);
    }
    let batch = batch.ok_or_else(|| {
        if settings::is_english(&settings::load(&paths).language) {
            "The export check expired. Start the check again."
        } else {
            "Проверка экспорта устарела. Запустите её ещё раз."
        }.to_owned()
    })?;
    Ok(Some(commit_batch(&app, &paths, &preview_state, batch)))
}

fn commit_batch(app: &AppHandle, paths: &PortablePaths, preview_state: &PreviewState, batch: PendingBatch) -> QueueSnapshot {
    if batch.skipped > 0 {
        let _ = app.emit("batch-skipped", serde_json::json!({ "count": batch.skipped }));
    }
    if let Some(render) = batch.saved_render {
        let mut saved = settings::load(paths);
        saved.render = render;
        let _ = settings::save(paths, &saved);
    }
    if !batch.jobs.is_empty() {
        jobs::add(app, batch.jobs);
        if batch.start_now {
            preview_state.cancel();
            *preview_state.session.lock().unwrap() = None;
            jobs::start(app);
        }
    }
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub fn queue_start(app: AppHandle, preview_state: State<'_, PreviewState>) -> QueueSnapshot {
    preview_state.cancel();
    *preview_state.session.lock().unwrap() = None;
    jobs::start(&app);
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub async fn enqueue_model_comparison(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    preview_state: State<'_, PreviewState>,
    media: MediaInfo,
    first: RenderSettings,
    second: RenderSettings,
    sec: f64,
) -> Result<Vec<String>, String> {
    let p = paths.inner().clone();
    let app_settings = settings::load(&p);
    let en = settings::is_english(&app_settings.language);
    let duration = media.duration_ms.unwrap_or(0) as f64 / 1000.0;
    if media.is_image || media.is_cbz || media.is_sequence || media.video.is_none() || duration < 0.25 {
        return Err(if en { "Select a video for comparison." } else { "Выберите видео для сравнения." }.into());
    }
    let hw = ensure_hw(&p, &queue, false).await;
    let start = sec.max(0.0).min((duration - 3.0).max(0.0));
    let end = (start + 3.0).min(duration);
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let mut reserved = queue.reserved_outputs();
    let mut variants = Vec::new();
    for (name, mut render) in [("A", first), ("B", second)] {
        settings::normalize_render(&mut render);
        render.trim_enabled = true;
        render.trim_start_sec = start;
        render.trim_end_sec = end;
        render.multi_trim_ranges.clear();
        render.episode_overrides.clear();
        render.chunked_resume = false;
        render.scene_cut_mode = "off".into();
        render.media_server_ready = false;
        render.container = "mkv".into();
        render.output_dir = p.previews.to_string_lossy().into_owned();
        render.name_template = format!("{{name}} [AB-{}-{name}]", &suffix[..8]);
        let plan = engine::plan_preview(&render, &app_settings, &media, &p, &hw);
        if !plan.errors.is_empty() {
            return Err(format!("{name}: {}", plan.errors.join("\n")));
        }
        let output = engine::output_path(&render, &media, &plan, &reserved)?;
        reserved.push(output.clone());
        let mut job = jobs::make_job(&media.path, media.clone(), render, &plan, output);
        job.comparison = true;
        variants.push(job);
    }
    let snapshot = queue.snapshot();
    if snapshot.running || snapshot.jobs.iter().any(|job| job.status == jobs::Status::Queued) {
        return Err(if en {
            "Finish or clear the pending queue before starting the A/B comparison."
        } else {
            "Дождитесь окончания очереди перед запуском сравнения A/B."
        }.into());
    }
    let ids = variants.iter().map(|job| job.id.clone()).collect();
    jobs::add(&app, variants);
    preview_state.cancel();
    *preview_state.session.lock().unwrap() = None;
    jobs::start_comparison(&app);
    Ok(ids)
}

#[tauri::command]
pub async fn scan_interpolation_motion(
    paths: State<'_, PortablePaths>,
    input: String,
    sec: f64,
    threshold: f64,
) -> Result<crate::vsdrba::MotionScan, String> {
    if !sec.is_finite() || !threshold.is_finite() {
        return Err("Invalid motion scan settings".into());
    }
    crate::vsdrba::scan_motion(&paths, Path::new(&input), sec, threshold).await
}

#[tauri::command]
pub fn queue_stop_after_current(app: AppHandle) -> QueueSnapshot {
    jobs::stop_after_current(&app);
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub fn queue_cancel(app: AppHandle, id: String) -> QueueSnapshot {
    jobs::cancel(&app, &id);
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub fn queue_retry(app: AppHandle, id: String) -> QueueSnapshot {
    jobs::retry(&app, &id);
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub fn queue_remove(app: AppHandle, id: String) -> QueueSnapshot {
    jobs::remove(&app, &id);
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub fn queue_clear_finished(app: AppHandle) -> QueueSnapshot {
    jobs::clear_finished(&app);
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub fn queue_move(app: AppHandle, id: String, delta: i32) -> QueueSnapshot {
    jobs::move_job(&app, &id, delta);
    app.state::<Queue>().snapshot()
}

#[tauri::command]
pub fn read_job_log(paths: State<'_, PortablePaths>, log_path: String) -> Result<String, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    let p = PathBuf::from(&log_path);
    // Ensure path stays within our portable logs folder
    let canon_logs = fs::canonicalize(&paths.logs).map_err(|e| e.to_string())?;
    let canon_file = fs::canonicalize(&p).map_err(|_| {
        if en { "Log file not found.".to_string() } else { "Файл журнала не найден.".to_string() }
    })?;
    if !canon_file.starts_with(&canon_logs) {
        return Err(if en { "Access denied.".into() } else { "Доступ запрещён.".into() });
    }
    let mut f = fs::File::open(&canon_file).map_err(|e| e.to_string())?;
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    if len > 48 * 1024 {
        let _ = f.seek(SeekFrom::End(-(48 * 1024)));
    }
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).map_err(|e| e.to_string())?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

// ── Real neural preview (--preview-session) ──

fn pick_sequence_preview_frame(seq_dir: &Path, sec: f64, fps: f64) -> Result<PathBuf, String> {
    let mut files: Vec<PathBuf> = fs::read_dir(seq_dir)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|x| x.to_str())
                    .is_some_and(|x| matches!(x.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "webp" | "bmp" | "tif" | "tiff"))
        })
        .collect();
    files.sort_by(|a, b| probe::natural_cmp_pub(&a.to_string_lossy(), &b.to_string_lossy()));
    if files.is_empty() {
        return Err("No frames found in sequence directory.".into());
    }
    let idx = ((sec.max(0.0) * fps.max(1.0)).round() as usize).min(files.len() - 1);
    Ok(files.swap_remove(idx))
}

#[allow(clippy::too_many_arguments)]
async fn render_preview_frame_locked(
    app: &AppHandle,
    p: &PortablePaths,
    hw: &Hardware,
    state_arc: &PreviewState,
    app_settings: &AppSettings,
    media: &MediaInfo,
    render: &RenderSettings,
    sec: f64,
    max_width: u32,
    request: Option<preview::PreviewRequest>,
) -> Result<PreviewFrame, String> {
    let en = settings::is_english(&app_settings.language);
    let p = &p.with_effective_temp(&app_settings.custom_temp_dir);
    if render.rife.enabled && engine::uses_external_interpolation(render) && !render.upscale_enabled && !render.temporal.enabled {
        let name = engine::interpolation_name(render);
        return Err(if en {
            format!("Start a test render to preview {name} motion in the Queue.")
        } else {
            format!("Запустите тестовый рендер, чтобы посмотреть движение с {name} во вкладке «Очередь».")
        });
    }
    let mut orig_check_render = render.clone();
    if orig_check_render.rife.enabled && engine::uses_external_interpolation(&orig_check_render) {
        orig_check_render.rife.enabled = false;
    }
    let orig_pl = engine::plan_preview(&orig_check_render, app_settings, media, p, hw);
    if !orig_pl.errors.is_empty() {
        return Err(orig_pl.errors.join("\n"));
    }

    let mut preview_render = orig_check_render;
    let mut preview_media = media.clone();
    let orig_sec = sec.max(0.0);
    let mut eff_sec = orig_sec;

    if preview_media.is_cbz {
        let cbz_p = PathBuf::from(&preview_media.path);
        let tmp_d = p.temp.clone();
        let extracted = tokio::task::spawn_blocking(move || crate::manga::extract_cbz_preview_page(&cbz_p, &tmp_d))
            .await
            .map_err(|e| e.to_string())??;
        preview_media.path = extracted.to_string_lossy().into_owned();
        preview_media.is_image = true;
        preview_media.is_cbz = false;
    } else if preview_media.is_sequence {
        let seq_d = PathBuf::from(&preview_media.path);
        let fps = render.sequence_fps as f64;
        let picked = tokio::task::spawn_blocking(move || pick_sequence_preview_frame(&seq_d, orig_sec, fps))
            .await
            .map_err(|e| e.to_string())??;
        preview_media.path = picked.to_string_lossy().into_owned();
        preview_media.is_image = true;
        preview_media.is_sequence = false;
    }

    let resolved_src_path = PathBuf::from(&preview_media.path);
    let resolved_is_img = preview_media.is_image;
    if request.as_ref().is_some_and(preview::PreviewRequest::cancelled) {
        return Err("Preview cancelled".into());
    }

    let (raw_sw, raw_sh) = preview_media.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
    let tonemap_active = preview_render.color_mode == "tonemap_sdr" && engine::is_hdr_media(&preview_media);
    let restore_active = jobs::has_active_restore(&preview_render);
    let lut_vf_opt = crate::lut::mastering_color_vf(&render.mastering, &p.temp).ok().flatten();
    let pre_vfs = jobs::pre_vf_parts(&preview_render, &preview_media, tonemap_active);
    let need_staging = preview_media.is_image || !pre_vfs.is_empty() || !preview_render.upscale_enabled;

    if need_staging {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(preview_media.path.as_bytes());
        h.update(preview_media.size_bytes.to_le_bytes());
        h.update(format!("{:.3}", if preview_media.is_image { 0.0 } else { eff_sec }).as_bytes());
        h.update(pre_vfs.join(",").as_bytes());
        let hex_h = hex::encode(h.finalize());
        let staged_mkv = p.temp.join(format!("prev_src_{}.mkv", &hex_h[..14]));
        if !staged_mkv.is_file() {
            let mut vfs = pre_vfs.clone();
            vfs.push("scale=trunc(iw/2)*2:trunc(ih/2)*2:flags=lanczos".into());
            vfs.push("format=yuv420p10le".into());
            let mut ff_args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into()];
            if !preview_media.is_image && eff_sec > 0.001 {
                ff_args.extend(["-ss".into(), format!("{eff_sec:.3}")]);
            }
            ff_args.extend([
                "-i".into(),
                preview_media.path.clone(),
                "-vf".into(),
                vfs.join(","),
                "-frames:v".into(),
                "1".into(),
                "-c:v".into(),
                "ffv1".into(),
                "-level".into(),
                "3".into(),
                staged_mkv.to_string_lossy().into_owned(),
            ]);
            let out = proc::command(&p.ffmpeg_exe())
                .args(&ff_args)
                .output()
                .await
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
        }
        let (cw, ch) = engine::effective_crop_rect(&preview_render, raw_sw, raw_sh)
            .map(|(w, h, _, _)| (w, h))
            .unwrap_or((raw_sw & !1, raw_sh & !1));

        if !preview_render.upscale_enabled {
            use base64::Engine as _;
            let b64 = base64::engine::general_purpose::STANDARD;
            let ffmpeg = p.ffmpeg_exe();
            let orig_path = resolved_src_path.clone();
            let crop_only = engine::effective_crop_rect(render, raw_sw, raw_sh);
            let out_w = orig_pl.chain.final_w.max(2) as u32;
            let out_h = orig_pl.chain.final_h.max(2) as u32;
            let disp_w = if max_width > 0 { max_width.min(out_w) } else { out_w };
            let deband = render.mastering.deband;
            let grain = render.mastering.grain_strength;
            let lvf_cl = lut_vf_opt.clone();

            return tokio::task::spawn_blocking(move || {
                let mut src_args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
                if !resolved_is_img && orig_sec > 0.001 {
                    src_args.extend(["-ss".into(), format!("{orig_sec:.3}")]);
                }
                src_args.extend(["-i".into(), orig_path.to_string_lossy().into_owned(), "-frames:v".into(), "1".into()]);
                let mut s_vfs = Vec::new();
                if let Some((w, h, x, y)) = crop_only {
                    s_vfs.push(format!("crop={w}:{h}:{x}:{y}"));
                }
                if max_width > 0 {
                    s_vfs.push(format!("scale='min({max_width},iw)':-2"));
                }
                if !s_vfs.is_empty() {
                    src_args.extend(["-vf".into(), s_vfs.join(",")]);
                }
                src_args.extend(["-q:v".into(), "2".into(), "-f".into(), "image2pipe".into(), "-vcodec".into(), "mjpeg".into(), "pipe:1".into()]);
                let src_bytes = proc::std_command(&ffmpeg).args(&src_args).output().ok().map(|o| o.stdout).unwrap_or_default();

                let mut o_vfs = vec![format!("scale={out_w}:{out_h}:flags=lanczos")];
                if deband {
                    o_vfs.push("deband=1thr=0.02:2thr=0.02:3thr=0.02:blur=1".into());
                }
                if grain > 0 {
                    o_vfs.push(format!("noise=alls={}:allf=u", grain.min(25)));
                }
                if let Some(lvf) = lvf_cl {
                    o_vfs.push(lvf);
                }
                if disp_w < out_w {
                    o_vfs.push(format!("scale={disp_w}:-2:flags=lanczos"));
                }
                let out_res = proc::std_command(&ffmpeg)
                    .args([
                        "-hide_banner",
                        "-loglevel",
                        "error",
                        "-i",
                        &staged_mkv.to_string_lossy(),
                        "-frames:v",
                        "1",
                        "-vf",
                        &o_vfs.join(","),
                        "-q:v",
                        "2",
                        "-f",
                        "image2pipe",
                        "-vcodec",
                        "mjpeg",
                        "pipe:1",
                    ])
                    .output()
                    .map_err(|e| e.to_string())?;
                if out_res.stdout.is_empty() {
                    return Err(String::from_utf8_lossy(&out_res.stderr).trim().to_string());
                }
                Ok(preview::Frame {
                    id: 1,
                    pts_ms: (orig_sec * 1000.0).round() as i64,
                    source: if src_bytes.is_empty() {
                        None
                    } else {
                        Some(format!("data:image/jpeg;base64,{}", b64.encode(&src_bytes)))
                    },
                    output: format!("data:image/jpeg;base64,{}", b64.encode(&out_res.stdout)),
                    src_width: cw.max(2) as u32,
                    src_height: ch.max(2) as u32,
                    out_width: out_w,
                    out_height: out_h,
                })
            })
            .await
            .map_err(|e| e.to_string())?;
        }

        preview_media.path = staged_mkv.to_string_lossy().into_owned();
        preview_media.is_image = false;
        if let Some(v) = preview_media.video.as_mut() {
            v.width = cw.max(2);
            v.height = ch.max(2);
            v.codec = "ffv1".into();
        }
        preview_render.crop.enabled = false;
        preview_render.restore.enabled = false;
        preview_render.rife.enabled = false;
        preview_render.temporal.enabled = false;
        if tonemap_active {
            preview_render.color_mode = "preserve".into();
        }
        eff_sec = 0.0;
    }

    let pl = engine::plan_preview(&preview_render, app_settings, &preview_media, p, hw);
    if !pl.errors.is_empty() {
        return Err(pl.errors.join("\n"));
    }

    let eff_decoder = engine::effective_decoder(
        &app_settings.decoder,
        &pl.backend,
        &preview_media,
        Path::new(&preview_media.path),
    );

    let conf_text = engine::conf_ini(&preview_render, app_settings, &preview_media, &pl.backend, pl.native_fp8);
    let key = format!(
        "{}|{}|{:?}|{:?}|{}|{}|{}|{}|{:?}",
        preview_media.path,
        conf_text,
        pl.chain.final_height_arg,
        pl.chain.final_factor_arg,
        preview_render.deinterlace,
        preview_render.square_pixels,
        pl.backend,
        eff_decoder,
        pl.device_arg
    );

    let app_cl = app.clone();
    let p_cl = p.clone();
    let media_path = preview_media.path.clone();
    let deint = preview_render.deinterlace.clone();
    let sq = preview_render.square_pixels.clone();
    let rife_on = preview_render.rife.enabled;
    let backend = pl.backend.clone();
    let device_arg = pl.device_arg.clone();
    let fh = pl.chain.final_height_arg;
    let ff = pl.chain.final_factor_arg;

    let mut sess_opt = state_arc.session.lock().unwrap().take();
    let worker_request = request.clone();

    let (mut sess_back, frame_res) = tokio::task::spawn_blocking(move || {
        if worker_request.as_ref().is_some_and(preview::PreviewRequest::cancelled) {
            return (None, Err("Preview cancelled".into()));
        }
        let need_open = sess_opt.as_ref().map(|s| s.key != key).unwrap_or(true);
        if need_open {
            drop(sess_opt.take());
            let conf_path = p_cl.temp.join(format!("preview-{}.conf", uuid::Uuid::new_v4()));
            if let Err(e) = fs::write(&conf_path, &conf_text) {
                return (
                    None,
                    Err(if en {
                        format!("Preview config write error: {e}")
                    } else {
                        format!("Запись конфигурации предпросмотра: {e}")
                    }),
                );
            }
            let mut args: Vec<String> = vec![
                "--input".into(),
                media_path,
                "--conf".into(),
                conf_path.to_string_lossy().into_owned(),
                "--slot".into(),
                "1".into(),
                "--model-dir".into(),
                p_cl.models.to_string_lossy().into_owned(),
                "--backend".into(),
                backend,
                "--decoder".into(),
                eff_decoder,
                "--deinterlace".into(),
                deint,
                "--square-pixels".into(),
                sq,
                "--progress".into(),
                "line".into(),
                "--preview-session".into(),
            ];
            if rife_on {
                args.extend(["--rife-model-dir".into(), p_cl.rife_models.to_string_lossy().into_owned()]);
            }
            if let Some(d) = device_arg {
                args.extend(["--device".into(), d]);
            }
            if let Some(h) = fh {
                args.extend(["--final-resize-height".into(), h.to_string()]);
            } else if let Some(f) = ff {
                args.extend(["--final-resize-factor".into(), f.to_string()]);
            }
            match preview::open(&app_cl, key, p_cl.aji_exe(), args, conf_path.clone(), en, worker_request.as_ref()) {
                Ok(s) => sess_opt = Some(s),
                Err(e) => {
                    let _ = fs::remove_file(conf_path);
                    return (None, Err(e));
                }
            }
        }
        let s = sess_opt.as_mut().unwrap();
        match s.frame(eff_sec, max_width, en, worker_request.as_ref()) {
            Ok(Some(fr)) => (sess_opt, Ok(fr)),
            Ok(None) => (
                sess_opt,
                Err(if en {
                    "Selected timestamp is past the end of the video. Move the scrubber earlier.".into()
                } else {
                    "Выбранная позиция находится за концом видео. Сдвиньте ползунок ближе к началу.".into()
                }),
            ),
            Err(e) => (None, Err(e)),
        }
    })
    .await
    .map_err(|e| e.to_string())?;

    {
        let mut session = state_arc.session.lock().unwrap();
        if request.as_ref().is_some_and(preview::PreviewRequest::cancelled) {
            return Err("Preview cancelled".into());
        }
        *session = sess_back.take();
    }
    let mut fr = frame_res?;

    let want_raw_before = (restore_active || tonemap_active) && p.ffmpeg_exe().is_file();
    let want_mastering =
        (render.mastering.deband || render.mastering.grain_strength > 0 || lut_vf_opt.is_some())
            && p.ffmpeg_exe().is_file();
    if want_raw_before || want_mastering {
        let ffmpeg = p.ffmpeg_exe();
        let orig_path = resolved_src_path;
        let is_img = resolved_is_img;
        let crop_only = engine::effective_crop_rect(render, raw_sw, raw_sh);
        let deband = render.mastering.deband;
        let grain = render.mastering.grain_strength;
        fr = tokio::task::spawn_blocking(move || -> Result<preview::Frame, String> {
            use base64::Engine as _;
            let b64 = base64::engine::general_purpose::STANDARD;
            if want_raw_before {
                let mut src_args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
                if !is_img && orig_sec > 0.001 {
                    src_args.extend(["-ss".into(), format!("{orig_sec:.3}")]);
                }
                src_args.extend(["-i".into(), orig_path.to_string_lossy().into_owned(), "-frames:v".into(), "1".into()]);
                let mut s_vfs = Vec::new();
                if let Some((w, h, x, y)) = crop_only {
                    s_vfs.push(format!("crop={w}:{h}:{x}:{y}"));
                }
                if max_width > 0 {
                    s_vfs.push(format!("scale='min({max_width},iw)':-2"));
                }
                if !s_vfs.is_empty() {
                    src_args.extend(["-vf".into(), s_vfs.join(",")]);
                }
                src_args.extend(["-q:v".into(), "2".into(), "-f".into(), "image2pipe".into(), "-vcodec".into(), "mjpeg".into(), "pipe:1".into()]);
                if let Ok(so) = proc::std_command(&ffmpeg).args(&src_args).output() {
                    if !so.stdout.is_empty() {
                        fr.source = Some(format!("data:image/jpeg;base64,{}", b64.encode(&so.stdout)));
                    }
                }
            }
            if want_mastering {
                if let Some((_, raw_b64)) = fr.output.split_once(";base64,") {
                    if let Ok(in_jpg) = b64.decode(raw_b64) {
                        let mut m_vfs = Vec::new();
                        if deband {
                            m_vfs.push("deband=1thr=0.02:2thr=0.02:3thr=0.02:blur=1".to_string());
                        }
                        if grain > 0 {
                            m_vfs.push(format!("noise=alls={}:allf=u", grain.min(25)));
                        }
                        if let Some(lvf) = lut_vf_opt {
                            m_vfs.push(lvf);
                        }
                        let mut child_cmd = proc::std_command(&ffmpeg);
                        child_cmd
                            .args([
                                "-hide_banner",
                                "-loglevel",
                                "error",
                                "-f",
                                "image2pipe",
                                "-i",
                                "pipe:0",
                                "-frames:v",
                                "1",
                                "-vf",
                                &m_vfs.join(","),
                                "-q:v",
                                "2",
                                "-f",
                                "image2pipe",
                                "-vcodec",
                                "mjpeg",
                                "pipe:1",
                            ])
                            .stdin(std::process::Stdio::piped())
                            .stdout(std::process::Stdio::piped())
                            .stderr(std::process::Stdio::null());
                        if let Ok(mut ch) = child_cmd.spawn() {
                            if let Some(mut sin) = ch.stdin.take() {
                                use std::io::Write as _;
                                let _ = sin.write_all(&in_jpg);
                            }
                            if let Ok(out) = ch.wait_with_output() {
                                if !out.stdout.is_empty() {
                                    fr.output = format!("data:image/jpeg;base64,{}", b64.encode(&out.stdout));
                                }
                            }
                        }
                    }
                }
            }
            if need_staging {
                fr.pts_ms = (orig_sec * 1000.0).round() as i64;
            }
            Ok(fr)
        })
        .await
        .map_err(|e| e.to_string())??;
    } else if need_staging {
        fr.pts_ms = (orig_sec * 1000.0).round() as i64;
    }

    Ok(fr)
}

#[tauri::command]
pub async fn preview_frame(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    preview_state: State<'_, PreviewState>,
    media: MediaInfo,
    render: RenderSettings,
    sec: f64,
    max_width: u32,
) -> Result<PreviewFrame, String> {
    let request = preview_state.request();
    let p = paths.inner().clone();
    let app_settings = settings::load(&p);
    let en = settings::is_english(&app_settings.language);
    if queue.snapshot().running {
        return Err(if en {
            "Neural preview is paused while an active render job is using GPU VRAM.".into()
        } else {
            "Во время активного рендера предпросмотр приостановлен, чтобы не делить видеопамять GPU.".into()
        });
    }

    let _op_guard = preview_state.op_lock.lock().await;
    if request.cancelled() || queue.snapshot().running {
        return Err("Preview cancelled".into());
    }
    let hw = ensure_hw(&p, &queue, false).await;
    render_preview_frame_locked(
        &app,
        &p,
        &hw,
        preview_state.inner(),
        &app_settings,
        &media,
        &render,
        sec,
        max_width,
        Some(request),
    )
    .await
}

#[tauri::command]
pub fn close_preview(preview_state: State<'_, PreviewState>) {
    preview_state.cancel();
    *preview_state.session.lock().unwrap() = None;
}

#[tauri::command]
pub async fn wizard_source_frame(
    paths: State<'_, PortablePaths>,
    media: MediaInfo,
    sec: f64,
    sequence_fps: f64,
    max_width: Option<u32>,
) -> Result<String, String> {
    use base64::Engine as _;
    let p = paths.configured();
    let en = settings::is_english(&settings::load(&p).language);
    tokio::task::spawn_blocking(move || {
        let path = PathBuf::from(&media.path);
        let (input, timestamp) = if media.is_cbz {
            (crate::manga::extract_cbz_preview_page(&path, &p.temp)?, 0.0)
        } else if media.is_sequence {
            (pick_sequence_preview_frame(&path, sec, sequence_fps)?, 0.0)
        } else {
            (path, sec)
        };
        let jpg = preview::extract_ffmpeg_jpeg(&p.ffmpeg_exe(), &input, timestamp, max_width.unwrap_or(1280).clamp(160, 1280), en);
        if media.is_cbz { let _ = fs::remove_file(&input); }
        Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpg?)))
    }).await.map_err(|e| e.to_string())?
}

// ── Queue Live Preview (real-time during active encoding + completed files) ──

#[derive(Serialize)]
pub struct QueueSourceFrame {
    pub pts_ms: i64,
    pub source: String,
    pub src_width: u32,
    pub src_height: u32,
}

#[tauri::command]
pub async fn get_live_job_frame(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
) -> Result<Option<LiveJobFrame>, String> {
    let job_prog = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id)
        .and_then(|j| j.progress.clone());

    if let Some(cached) = queue.live_frames.lock().unwrap().get(&job_id).cloned() {
        let vsdrba_advanced = cached.stage == "vsdrba"
            && job_prog
                .as_ref()
                .is_some_and(|pr| pr.stage == "vsdrba" && (pr.frame - cached.frame).abs() >= 48);
        if !vsdrba_advanced {
            return Ok(Some(cached));
        }
    }

    // Fallback during VS-DRBA pre-pass or before first PREVIEW stdout line if output MKV already has flushed frames
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let cur_info = queue
        .find_current_media_info(&job_id)
        .and_then(|(active_opt, prev_opt, fps, dms)| Some((active_opt?, prev_opt, fps, dms)));
    let Some((active_path, preview_jpg_opt, out_fps, dur_ms)) = cur_info else {
        return Ok(None);
    };
    let Some(prog) = job_prog else {
        return Ok(None);
    };

    if let Some(pjpg) = preview_jpg_opt.filter(|x| x.is_file()) {
        if let Ok(bytes) = fs::read(&pjpg) {
            if !bytes.is_empty() {
                use base64::Engine as _;
                let (ow, oh) = preview::jpeg_size(&bytes);
                let raw_pts = if out_fps.0 > 0 {
                    (prog.frame.max(0) * 1000 * out_fps.1.max(1)) / out_fps.0
                } else {
                    0
                };
                let pts_ms = if dur_ms > 0 { raw_pts.min(dur_ms) } else { raw_pts };
                let fr = LiveJobFrame {
                    job_id: job_id.clone(),
                    stage: prog.stage,
                    frame: prog.frame,
                    total: prog.total,
                    pts_ms,
                    duration_ms: dur_ms,
                    out_width: ow,
                    out_height: oh,
                    out_fps_num: out_fps.0,
                    out_fps_den: out_fps.1,
                    output: format!(
                        "data:image/jpeg;base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(&bytes)
                    ),
                };
                queue.live_frames.lock().unwrap().insert(job_id, fr.clone());
                return Ok(Some(fr));
            }
        }
    }

    if prog.frame > 12 && active_path.metadata().map(|m| m.len()).unwrap_or(0) > 65536 {
        let ffmpeg = p.ffmpeg_exe();
        if ffmpeg.is_file() {
            let sec = if out_fps.0 > 0 {
                ((prog.frame as f64 * out_fps.1.max(1) as f64) / out_fps.0 as f64 - 0.5).max(0.0)
            } else {
                0.0
            };
            let stage = prog.stage.clone();
            let frame = prog.frame;
            let total = prog.total;
            let jid = job_id.clone();
            if let Ok(Ok(bytes)) =
                tokio::task::spawn_blocking(move || preview::extract_ffmpeg_jpeg(&ffmpeg, &active_path, sec, 1920, en))
                    .await
            {
                use base64::Engine as _;
                let (ow, oh) = preview::jpeg_size(&bytes);
                let pts_ms = (sec * 1000.0).round() as i64;
                let fr = LiveJobFrame {
                    job_id: jid.clone(),
                    stage,
                    frame,
                    total,
                    pts_ms,
                    duration_ms: dur_ms,
                    out_width: ow,
                    out_height: oh,
                    out_fps_num: out_fps.0,
                    out_fps_den: out_fps.1,
                    output: format!(
                        "data:image/jpeg;base64,{}",
                        base64::engine::general_purpose::STANDARD.encode(&bytes)
                    ),
                };
                queue.live_frames.lock().unwrap().insert(jid, fr.clone());
                return Ok(Some(fr));
            }
        }
    }

    Ok(None)
}

#[tauri::command]
pub async fn queue_source_frame(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
    sec: f64,
    max_width: u32,
) -> Result<QueueSourceFrame, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id)
        .cloned()
        .ok_or_else(|| if en { "Job not found in queue.".to_string() } else { "Задание не найдено в очереди.".to_string() })?;

    let src_path = PathBuf::from(&job.input);
    if !src_path.is_file() {
        return Err(if en { "Source video file is missing on disk.".into() } else { "Исходный видеофайл не найден на диске.".into() });
    }
    let ffmpeg = p.ffmpeg_exe();
    if !ffmpeg.is_file() {
        return Err(if en {
            "FFmpeg is not installed (open the Components tab).".into()
        } else {
            "Компонент FFmpeg не установлен (откройте вкладку «Компоненты»).".into()
        });
    }
    let fallback_dims = job
        .media
        .video
        .as_ref()
        .map(|v| (v.width.max(0) as u32, v.height.max(0) as u32))
        .unwrap_or((0, 0));

    tokio::task::spawn_blocking(move || {
        use base64::Engine as _;
        let jpg = preview::extract_ffmpeg_jpeg(&ffmpeg, &src_path, sec, max_width, en)?;
        let (jw, jh) = preview::jpeg_size(&jpg);
        let (sw, sh) = if fallback_dims.0 > 0 && fallback_dims.1 > 0 { fallback_dims } else { (jw, jh) };
        Ok(QueueSourceFrame {
            pts_ms: (sec.max(0.0) * 1000.0).round() as i64,
            source: format!(
                "data:image/jpeg;base64,{}",
                base64::engine::general_purpose::STANDARD.encode(&jpg)
            ),
            src_width: sw,
            src_height: sh,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn queue_live_clip(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    preview_state: State<'_, PreviewState>,
    job_id: String,
    duration_sec: Option<f64>,
    prefer_direct: Option<bool>,
) -> Result<tauri::ipc::Response, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let _guard = preview_state.live_clip_lock.try_lock().map_err(|_| if en {
        "A live preview clip is already being prepared."
    } else {
        "Фрагмент предпросмотра уже готовится."
    })?;
    let cur_info = queue
        .find_current_media_info(&job_id)
        .map(|(active_opt, _, fps, _)| (active_opt, fps));
    let Some((active_opt, out_fps)) = cur_info else {
        return Err(if en {
            "This job is no longer actively encoding.".into()
        } else {
            "Это задание уже не находится в процессе активного кодирования.".into()
        });
    };
    let prog = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id)
        .and_then(|j| j.progress.clone())
        .unwrap_or_default();

    if prog.stage == "build_engine" {
        return Err(if en {
            "Building TensorRT engine. Live motion playback will start automatically once frame encoding begins.".into()
        } else {
            "Идёт сборка движка TensorRT. Живой показ движения начнётся сразу после старта кодирования кадров.".into()
        });
    }

    let Some(active_path) = active_opt.filter(|x| x.is_file()) else {
        return Err(if en {
            "Buffering the first seconds of live encoding — motion snippet will appear shortly…".into()
        } else {
            "Набирается буфер первых секунд кодирования — фрагмент движения появится через пару секунд…".into()
        });
    };
    let file_len = fs::metadata(&active_path).map(|m| m.len()).unwrap_or(0);
    let encoded_sec = if out_fps.0 > 0 {
        (prog.frame.max(0) as f64 * out_fps.1.max(1) as f64) / (out_fps.0 as f64)
    } else {
        0.0
    };
    if file_len < 32 * 1024 || encoded_sec < 1.3 {
        return Err(if en {
            "Buffering the first seconds of live encoding — motion snippet will appear shortly…".into()
        } else {
            "Набирается буфер первых секунд кодирования — фрагмент движения появится через пару секунд…".into()
        });
    }

    let ffmpeg = p.ffmpeg_exe();
    if !ffmpeg.is_file() {
        return Err(if en {
            "FFmpeg is not installed (open the Components tab).".into()
        } else {
            "Компонент FFmpeg не установлен (откройте вкладку «Компоненты»).".into()
        });
    }

    let req_dur = duration_sec.unwrap_or(3.0).clamp(1.5, 5.0);
    let safety_margin = 0.8;
    let avail_sec = (encoded_sec - safety_margin).max(0.8);
    let clip_dur = req_dur.min(avail_sec).max(1.0);
    let start_sec = (encoded_sec - safety_margin - clip_dur).max(0.0);
    let direct = if prefer_direct.unwrap_or(false) {
        preview::copy_live_motion_clip(&ffmpeg, &active_path, start_sec, clip_dur).await
    } else { None };
    let bytes = match direct {
        Some(payload) => payload,
        None => preview::encode_live_motion_clip(&ffmpeg, &active_path, start_sec, clip_dur, en).await?,
    };
    if queue.find_current_media_info(&job_id).and_then(|(path, _, _, _)| path).as_ref() != Some(&active_path) {
        return Err(if en { "Buffering the next segment." } else { "Набирается буфер следующего сегмента." }.into());
    }
    Ok(tauri::ipc::Response::new(bytes))
}

#[tauri::command]
pub async fn queue_preview_frame(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
    sec: f64,
    with_source: bool,
    max_width: u32,
) -> Result<QueuePreviewFrame, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| {
            if en {
                "Completed job was not found in queue.".to_string()
            } else {
                "Завершённое задание не найдено в очереди.".to_string()
            }
        })?;

    let out_path = PathBuf::from(&job.output);
    if !out_path.is_file() {
        return Err(if en {
            "Upscaled output file is missing on disk.".into()
        } else {
            "Готовый файл результата не найден на диске.".into()
        });
    }
    let ffmpeg = p.ffmpeg_exe();
    if !ffmpeg.is_file() {
        return Err(if en {
            "FFmpeg is not installed (open the Components tab).".into()
        } else {
            "Компонент FFmpeg не установлен (откройте вкладку «Компоненты»).".into()
        });
    }
    let ffprobe = p.ffprobe_exe();
    let src_path = PathBuf::from(&job.input);
    let fallback_dur = job.media.duration_ms.unwrap_or(0) as i64;
    let src_dims = job
        .media
        .video
        .as_ref()
        .map(|v| (v.width.max(0) as u32, v.height.max(0) as u32))
        .unwrap_or((0, 0));

    tokio::task::spawn_blocking(move || {
        let mut dur_ms = fallback_dur;
        let mut out_dims = (0u32, 0u32);
        if ffprobe.is_file() {
            if let Ok(m) = probe::probe(&ffprobe, &out_path, en) {
                if let Some(d) = m.duration_ms {
                    dur_ms = d as i64;
                }
                if let Some(v) = m.video {
                    out_dims = (v.width.max(0) as u32, v.height.max(0) as u32);
                }
            }
        }
        let src_opt = if with_source { Some(src_path.as_path()) } else { None };
        preview::extract_queue_frame(
            &ffmpeg,
            &out_path,
            src_opt,
            sec,
            source_time(&job.settings, &job.media, sec).0-sec,
            max_width,
            dur_ms,
            out_dims,
            src_dims,
            en,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn queue_interpolation_frames(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
    sec: f64,
) -> Result<[(i64, String); 3], String> {
    use base64::Engine as _;
    let paths = paths.inner().clone();
    let en = settings::is_english(&settings::load(&paths).language);
    let unsupported = move || {
        if en {
            "A frame triplet requires a completed, untrimmed 2× interpolation at constant frame rate.".to_string()
        } else {
            "Для сравнения трёх кадров нужна завершённая интерполяция ×2 с постоянной частотой кадров и без подрезки.".to_string()
        }
    };
    let job = queue.jobs.lock().unwrap().iter().find(|job| job.id == job_id && job.status == jobs::Status::Done)
        .cloned().ok_or_else(unsupported)?;
    let render = &job.settings;
    let rife = &render.rife;
    if !sec.is_finite() || job.media.is_image || job.media.is_sequence || job.media.is_cbz ||
        !rife.enabled || rife.factor_den == 0 || rife.factor as u64 != 2 * rife.factor_den as u64 ||
        rife.preserve_rhythm || render.trim_enabled || !render.multi_trim_ranges.is_empty() {
        return Err(unsupported());
    }

    tokio::task::spawn_blocking(move || {
        let input = PathBuf::from(&job.input);
        let output = PathBuf::from(&job.output);
        let ffprobe = paths.ffprobe_exe();
        let ffmpeg = paths.ffmpeg_exe();
        let source = probe::probe(&ffprobe, &input, en)?;
        let result = probe::probe(&ffprobe, &output, en)?;
        let (Some(src), Some(dst)) = (source.video, result.video) else { return Err(unsupported()); };
        if src.fps_num <= 0 || src.fps_den <= 0 || dst.fps_num <= 0 || dst.fps_den <= 0 || src.vfr || src.interlaced {
            return Err(unsupported());
        }
        let src_step = src.fps_den as f64 / src.fps_num as f64;
        let dst_step = dst.fps_den as f64 / dst.fps_num as f64;
        if (dst_step / src_step - 0.5).abs() > 0.003 {
            return Err(unsupported());
        }
        let duration = source.duration_ms.unwrap_or(0).min(result.duration_ms.unwrap_or(0)) as f64 / 1000.0;
        let last = (duration / src_step - 1.75).floor();
        if last < 0.0 { return Err(unsupported()); }
        let before = (sec.max(0.0) / src_step).floor().min(last) * src_step;
        let extract = |path: &Path, stamp: f64| {
            // Accurate seek picks the first frame on or after the target. A small
            // lead absorbs muxer timestamp rounding without selecting the prior frame.
            let lead = (dst_step * 0.2).min(0.003);
            let bytes = preview::extract_ffmpeg_jpeg_at(&ffmpeg, path, (stamp - lead).max(0.0), 960, en)?;
            Ok::<_, String>(((stamp * 1000.0).round() as i64,
                format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes))))
        };
        Ok([extract(&input, before)?, extract(&output, before + dst_step)?, extract(&input, before + src_step)?])
    }).await.map_err(|error| error.to_string())?
}

pub(crate) fn source_time(settings: &RenderSettings, media: &MediaInfo, sec: f64) -> (f64, f64) {
    let full = media.duration_ms.unwrap_or(0) as f64 / 1000.0;
    let mut t = sec.max(0.0);
    for (start, end) in engine::effective_trim_segments(settings, full) {
        let span = end - start;
        if t < span {
            return (start + t, span - t);
        }
        t -= span;
    }
    (sec, f64::INFINITY)
}

#[test]
fn preview_maps_cut_boundaries_to_the_next_source_range() {
    let media = MediaInfo { duration_ms: Some(60_000), ..Default::default() };
    let mut settings = RenderSettings::default();
    assert_eq!(source_time(&settings, &media, 3.0).0, 3.0);
    settings.trim_enabled = true;
    settings.trim_start_sec = 10.0;
    settings.trim_end_sec = 15.0;
    settings.multi_trim_ranges.push(settings::TimeRange { start_sec: 45.0, end_sec: 70.0 });
    assert_eq!(source_time(&settings, &media, 4.5), (14.5, 0.5));
    assert_eq!(source_time(&settings, &media, 5.0), (45.0, 15.0));
    assert_eq!(source_time(&settings, &media, 19.5), (59.5, 0.5));
}

#[tauri::command]
pub async fn screening_tracks(paths:State<'_, PortablePaths>, queue:State<'_, Queue>, job_id:String, subtitle:Option<u32>)->Result<serde_json::Value,String>{
    let file=queue.jobs.lock().unwrap().iter().find(|j|j.id==job_id && j.status==jobs::Status::Done)
        .map(|j|PathBuf::from(&j.output)).ok_or("Missing video")?;
    let p=paths.inner().clone();
    if let Some(idx)=subtitle {
        let out=proc::command(&p.ffmpeg_exe()).args(["-nostdin","-v","error","-i"]).arg(&file)
            .args(["-map",&format!("0:s:{idx}"),"-fs","4000000","-f","webvtt","pipe:1"]).output().await.map_err(|e|e.to_string())?;
        if !out.status.success(){return Err(String::from_utf8_lossy(&out.stderr).into_owned())}
        return Ok(serde_json::json!(String::from_utf8_lossy(&out.stdout)));
    }
    tokio::task::spawn_blocking(move||{
        let m=probe::probe(&p.ffprobe_exe(),&file,true)?;
        Ok(serde_json::json!({"audio":m.audio,"subtitles":m.subtitles,"duration":m.duration_ms}))
    }).await.map_err(|e|e.to_string())?
}

#[tauri::command]
pub async fn queue_preview_clip(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
    sec: f64,
    duration_sec: Option<f64>,
    source: Option<bool>,
    audio_index: Option<u32>,
    paired: Option<bool>,
) -> Result<String, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| {
            if en {
                "Completed job was not found in queue.".to_string()
            } else {
                "Завершённое задание не найдено в очереди.".to_string()
            }
        })?;

    if job.media.is_image {
        return Err(if en {
            "Video snippet preview applies to video jobs only.".into()
        } else {
            "Видеофрагмент доступен только для видеозаданий.".into()
        });
    }
    let out_path = PathBuf::from(&job.output);
    if !out_path.is_file() {
        return Err(if en {
            "Upscaled output file is missing on disk.".into()
        } else {
            "Готовый файл результата не найден на диске.".into()
        });
    }
    let ffmpeg = p.ffmpeg_exe();
    if !ffmpeg.is_file() {
        return Err(if en {
            "FFmpeg is not installed (open the Components tab).".into()
        } else {
            "Компонент FFmpeg не установлен (откройте вкладку «Компоненты»).".into()
        });
    }
    let tmp_mp4 = p.previews.join(format!("queue_clip_{}.mp4", uuid::Uuid::new_v4()));
    let dur = duration_sec.unwrap_or(6.0);
    let original = source.unwrap_or(false);
    let out_path = if original { PathBuf::from(&job.input) } else { out_path };
    let (sec,dur) = if original || paired.unwrap_or(false) {
        let (position,left)=source_time(&job.settings,&job.media,sec);
        (if original {position}else{sec},dur.min(left))
    } else { (sec,dur) };
    tokio::task::spawn_blocking(move || preview::encode_ffmpeg_clip(&ffmpeg, &out_path, &tmp_mp4, sec, dur, en, audio_index))
        .await
        .map_err(|e| e.to_string())?
}

// ── Components ──

#[tauri::command]
pub async fn get_components(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    mgr: State<'_, ComponentManager>,
) -> Result<Vec<ComponentStatus>, String> {
    let hw = ensure_hw(&paths, &queue, false).await;
    let en = settings::is_english(&settings::load(&paths).language);
    Ok(components::list(&paths, &hw, &mgr, en))
}

#[tauri::command]
pub async fn install_component(app: AppHandle, id: String) -> Result<(), String> {
    components::install_component(app, id).await
}

#[tauri::command]
pub async fn remove_component(app: AppHandle, id: String) -> Result<(), String> {
    components::remove_component(app, id).await
}

#[tauri::command]
pub fn cancel_component(app: AppHandle, id: String) {
    components::cancel_install(&app, &id);
}

#[tauri::command]
pub async fn verify_component(app: AppHandle, id: String) -> Result<String, String> {
    components::verify_component(app, id).await
}

// ── Settings, Profiles, Cache & Licenses ──

#[tauri::command]
pub fn save_app_settings(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    settings: AppSettings,
) -> Result<(), String> {
    let previous = settings::load(&paths);
    settings::save(&paths, &settings)?;
    // Detecting physical adapters is relatively expensive on Windows.
    if previous.lan_server_enabled != settings.lan_server_enabled
        || previous.lan_server_port != settings.lan_server_port {
        crate::lan::sync_server(&app);
    }
    crate::automation::sync_watcher(&app);
    crate::automation::sync_scheduler(&app);
    crate::automation::sync_game_guard(&app);
    crate::automation::refresh_tray_language(&app);
    Ok(())
}

#[tauri::command]
pub fn save_profile(
    paths: State<'_, PortablePaths>,
    name: String,
    render: RenderSettings,
) -> Result<Vec<Profile>, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err(if en {
            "Enter a profile name.".into()
        } else {
            "Введите название профиля.".into()
        });
    }
    let mut all = settings::load_profiles(&paths, en);
    if let Some(existing) = all.iter_mut().find(|p| !p.builtin && p.name.eq_ignore_ascii_case(trimmed)) {
        existing.render = render;
    } else {
        all.push(Profile {
            name: trimmed.to_string(),
            builtin: false,
            render,
        });
    }
    settings::save_user_profiles(&paths, &all)?;
    Ok(settings::load_profiles(&paths, en))
}

#[tauri::command]
pub fn delete_profile(paths: State<'_, PortablePaths>, name: String) -> Result<Vec<Profile>, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    let mut all = settings::load_profiles(&paths, en);
    all.retain(|p| p.builtin || !p.name.eq_ignore_ascii_case(&name));
    settings::save_user_profiles(&paths, &all)?;
    Ok(settings::load_profiles(&paths, en))
}

#[derive(Serialize)]
pub struct StorageStats {
    pub cache_bytes: u64,
    pub free_bytes: Option<u64>,
}

#[tauri::command]
pub fn get_storage_stats(paths: State<'_, PortablePaths>) -> StorageStats {
    StorageStats {
        cache_bytes: paths.cache_bytes(),
        free_bytes: proc::free_space(&paths.data),
    }
}

#[tauri::command]
pub fn clear_caches(
    bench: State<'_, BenchmarkState>,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    mgr: State<'_, ComponentManager>,
    preview_state: State<'_, PreviewState>,
) -> Result<u64, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    let (_slot, _) = crate::render_probe::begin_probe(&queue, &bench, en)?;
    let _guard = preview_state.op_lock.try_lock().map_err(|_| "Preview busy".to_string())?;
    if mgr.has_active() {
        return Err(if en {
            "Wait for active rendering or component downloads to finish before clearing the cache.".into()
        } else {
            "Дождитесь завершения активного рендера или загрузки компонентов перед очисткой кэша.".into()
        });
    }
    *preview_state.session.lock().unwrap() = None;
    paths.clear_caches()
}

#[tauri::command]
pub fn read_notices(paths: State<'_, PortablePaths>) -> String {
    let en = settings::is_english(&settings::load(&paths).language);
    if !en {
        let notice = paths.root.join("NOTICE.txt");
        if let Ok(s) = fs::read_to_string(&notice) {
            return s;
        }
    }
    if en {
        concat!("Anime Upscale Studio v", env!("CARGO_PKG_VERSION"), " — Third-Party Licenses & Source Notices\n\
         ===================================================================\n\n\
         NON-COMMERCIAL DISTRIBUTION NOTICE:\n\
         The Full portable package bundles neural models from the AnimeJaNai project\n\
         under CC BY-NC-SA 4.0 and is intended strictly for NON-COMMERCIAL USE.\n\n\
         1. Anime Upscale Studio application (Tauri 2 / Rust / React): GPL-3.0-or-later\n\
         2. AnimeJaNai V3.1 & SD V1β34 models (the-database): CC BY-NC-SA 4.0\n\
         3. vs-temporalfix anti-flicker models (s1 / s2 / s3): Apache License 2.0\n\
         4. RIFE v4.26, v4.26 Heavy & v4.22 Lite FP16 models (Practical-RIFE / animejanai-inference): MIT License\n\
         5. FFmpeg / FFprobe 9.1 (gyan.dev shared build, incl. libvmaf & cambi): GNU GPL v3 (sources included)\n\
         6. Microsoft ONNX Runtime 1.24.4: MIT License\n\
         7. Microsoft DirectML 1.15.4: Microsoft DirectML Redistributable License\n\
         8. Microsoft Visual C++ Runtime (msvcp140*.dll, vcruntime140*.dll): App-local redistribution\n\
         9. NVIDIA TensorRT 11.4.0.106, TensorRT-RTX 1.7.1.116 & CUDA 13.4 Runtime: NVIDIA Software License & CUDA EULA\n\
         10. animejanai-inference engine (aji v0.35.1): https://github.com/the-database/animejanai-inference\n\
         License notices are located in the LICENSES folder next to AnimeUpscaleStudio.exe.")
            .into()
    } else {
        concat!("Anime Upscale Studio v", env!("CARGO_PKG_VERSION"), " — портативная студия нейросетевого апскейла аниме.\n\
         • Приложение Anime Upscale Studio: GPL-3.0-or-later\n\
         • Модели AnimeJaNai V3.1 / SD V1β34: CC BY-NC-SA 4.0 (только некоммерческое использование)\n\
         • Модели vs-temporalfix: Apache License 2.0\n\
         • Модели RIFE v4.26, v4.26 Heavy и v4.22 Lite: MIT License\n\
         • FFmpeg / FFprobe 9.1 (gyan.dev shared build, libvmaf + cambi): GNU GPL v3 (исходники прилагаются)\n\
         • ONNX Runtime: MIT License (Microsoft)\n\
         • DirectML: Microsoft DirectML Redistributable License\n\
         • NVIDIA TensorRT / CUDA Runtime: NVIDIA Software License Agreement & CUDA EULA\n\
         • Движок animejanai-inference (aji v0.35.1): https://github.com/the-database/animejanai-inference\n\
         Сведения о лицензиях находятся в папке LICENSES рядом с AnimeUpscaleStudio.exe.")
            .into()
    }
}

#[tauri::command]
pub fn reveal_path(paths: State<'_, PortablePaths>, path: String) -> Result<(), String> {
    let en = settings::is_english(&settings::load(&paths).language);
    let p = PathBuf::from(&path);
    let mut cmd = std::process::Command::new("explorer.exe");
    if p.is_file() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(format!("/select,\"{}\"", p.display()));
        }
        #[cfg(not(windows))]
        {
            cmd.arg(format!("/select,{}", p.display()));
        }
    } else if p.is_dir() {
        cmd.arg(&p);
    } else if let Some(parent) = p.parent().filter(|d| d.is_dir()) {
        cmd.arg(parent);
    } else {
        return Err(if en { "Folder does not exist.".into() } else { "Папка не существует.".into() });
    }
    cmd.spawn().map_err(|e| {
        if en {
            format!("Failed to open Explorer: {e}")
        } else {
            format!("Не удалось открыть Проводник: {e}")
        }
    })?;
    Ok(())
}

#[tauri::command]
pub fn open_path_default(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    path: String,
) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let en = settings::is_english(&settings::load(&paths).language);
    let p = PathBuf::from(&path);
    if !p.exists() {
        return Err(if en { "File does not exist.".into() } else { "Файл не существует.".into() });
    }
    app.opener()
        .open_path(&path, None::<&str>)
        .map_err(|e| if en { format!("Failed to open file: {e}") } else { format!("Не удалось открыть файл: {e}") })
}

// ── GPU Telemetry, Custom Models, GPU Pause, Lossless PNG, Power & Benchmark ──

#[tauri::command]
pub async fn get_gpu_telemetry(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
) -> Result<Option<crate::gpu_telemetry::GpuTelemetry>, String> {
    let Some(hw) = queue.hw.lock().unwrap().clone() else {
        return Ok(None);
    };
    let dev = settings::load(&paths).device;
    let res = tokio::task::spawn_blocking(move || crate::gpu_telemetry::sample(&hw, &dev))
        .await
        .ok()
        .flatten();
    Ok(res)
}

#[tauri::command]
pub fn refresh_models(paths: State<'_, PortablePaths>) -> Vec<ModelInfo> {
    let en = settings::is_english(&settings::load(&paths).language);
    models::catalog(&paths.models, en)
}

#[tauri::command]
pub fn queue_toggle_pause(app: AppHandle) -> Result<QueueSnapshot, String> {
    jobs::toggle_pause(&app)?;
    Ok(app.state::<Queue>().snapshot())
}

#[tauri::command]
pub fn save_png_bytes(
    paths: State<'_, PortablePaths>,
    path: String,
    data_url: String,
) -> Result<(), String> {
    use base64::Engine as _;
    let en = settings::is_english(&settings::load(&paths).language);
    let raw_b64 = data_url
        .split_once(";base64,")
        .map(|(_, b)| b)
        .unwrap_or(&data_url);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(raw_b64.trim())
        .map_err(|e| {
            if en {
                format!("PNG decode failed: {e}")
            } else {
                format!("Ошибка декодирования PNG: {e}")
            }
        })?;
    let out_path = PathBuf::from(&path);
    if let Some(parent) = out_path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::portable::atomic_write(&out_path, &bytes)
}

#[tauri::command]
pub fn trigger_power_action(paths: State<'_, PortablePaths>, action: String) -> Result<(), String> {
    let en = settings::is_english(&settings::load(&paths).language);
    match action.as_str() {
        "sleep" => proc::system_sleep(),
        "shutdown" => proc::system_shutdown(),
        _ => Err(if en {
            "Unsupported power action.".into()
        } else {
            "Неизвестное действие питания.".into()
        }),
    }
}

#[derive(Default)]
pub struct BenchmarkState {
    pub running: std::sync::atomic::AtomicBool,
    pub cancel: std::sync::Mutex<Option<std::sync::Arc<std::sync::atomic::AtomicBool>>>,
    pub kill: std::sync::Mutex<Option<std::sync::Arc<proc::KillJob>>>,
}

#[derive(Serialize, Clone)]
pub struct BenchmarkResult {
    pub id: String,
    pub label: String,
    pub fps: f64,
    pub elapsed_ms: u64,
    pub native_status: String,
}

#[tauri::command]
pub fn cancel_gpu_benchmark(bench: State<'_, BenchmarkState>) {
    if let Some(c) = bench.cancel.lock().unwrap().as_ref() {
        c.store(true, std::sync::atomic::Ordering::SeqCst);
    }
    if let Some(k) = bench.kill.lock().unwrap().as_ref() {
        k.terminate();
    }
}

#[tauri::command]
pub async fn run_gpu_benchmark(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    preview_state: State<'_, PreviewState>,
    bench: State<'_, BenchmarkState>,
    mode: String,
) -> Result<Vec<BenchmarkResult>, String> {
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use tokio::io::{AsyncBufReadExt, BufReader};

    let p = paths.configured();
    let app_settings = settings::load(&p);
    let en = settings::is_english(&app_settings.language);

    let (_slot, cancel) = crate::render_probe::begin_probe(&queue, &bench, en)?;
    let _guard = preview_state.op_lock.lock().await;
    // Free preview VRAM
    *preview_state.session.lock().unwrap() = None;



    let ffmpeg = p.ffmpeg_exe();
    let ffprobe = p.ffprobe_exe();
    let aji = p.aji_exe();
    if !ffmpeg.is_file() || !ffprobe.is_file() || !aji.is_file() {
        return Err(if en {
            "FFmpeg and the neural engine must be installed in Components first.".into()
        } else {
            "Сначала установите FFmpeg и нейросетевой движок во вкладке «Компоненты».".into()
        });
    }

    let catalog = models::catalog(&p.models, en);
    let bench_model = catalog
        .iter()
        .find(|m| m.id == "hd-balanced" && m.installed)
        .or_else(|| catalog.iter().find(|m| m.kind == "upscale" && m.scale == 2 && m.installed))
        .ok_or_else(|| {
            if en {
                "Install the AnimeJaNai V3.1 model pack in Components to run the 1080p → 4K benchmark.".to_string()
            } else {
                "Установите пакет моделей AnimeJaNai V3.1 во вкладке «Компоненты» для запуска теста 1080p → 4K.".to_string()
            }
        })?
        .id
        .clone();

    let hw = ensure_hw(&p, &queue, false).await;

    // Build candidate configurations
    let mut candidates: Vec<(String, String, AppSettings)> = Vec::new();
    if mode == "all" {
        let has_fp8_gpu = hw
            .gpus
            .iter()
            .filter(|g| g.vendor == "nvidia")
            .filter_map(|g| g.compute_cap.as_deref()?.parse::<f32>().ok())
            .any(|cc| cc >= 8.9);

        let mut try_add = |id: &str, lbl: &str, backend: &str, nat: bool, fp8: bool| {
            let mut s = app_settings.clone();
            s.backend = backend.into();
            if backend == "cuda" { s.cuda_fallback = "disabled".into(); }
            s.native_kernels = nat;
            s.native_fp8 = fp8;
            if engine::resolve_backend(&s, &p, &hw).is_ok() {
                candidates.push((id.into(), lbl.into(), s));
            }
        };

        try_add("cuda", "CUDA · Native FP16", "cuda", true, false);
        try_add("trt_fp16", "TensorRT · Native FP16", "tensorrt", true, false);
        if has_fp8_gpu {
            try_add("trt_fp8", "TensorRT · Native FP8 (RTX 40/50)", "tensorrt", true, true);
        }
        try_add("trtrtx", "TensorRT-RTX · Native", "tensorrt-rtx", true, false);
        try_add("vulkan", "Vulkan · Native", "vulkan", true, false);
        try_add("directml", "DirectML (ONNX)", "directml", false, false);
    } else {
        let (backend, lbl, _) = engine::resolve_backend(&app_settings, &p, &hw)?;
        let full_lbl = if backend == "cuda" || (app_settings.native_kernels && backend != "directml") {
            if app_settings.native_fp8 && matches!(backend.as_str(), "cuda" | "tensorrt" | "tensorrt-rtx") {
                format!("{lbl} · Native FP8")
            } else {
                format!("{lbl} · Native FP16")
            }
        } else {
            lbl
        };
        candidates.push(("current".into(), full_lbl, app_settings.clone()));
    }

    if candidates.is_empty() {
        return Err(if en {
            "No runnable GPU backend was found. Check the Components tab.".into()
        } else {
            "Не найдено ни одного готового GPU-бэкенда. Проверьте вкладку «Компоненты».".into()
        });
    }

    // Generate synthetic 96-frame (4.0s @ 24fps) 1080p moving clip so held-frame skip never cheats
    let _ = app.emit(
        "benchmark-progress",
        serde_json::json!({
            "label": if en { "Generating 1080p test clip (96 frames)..." } else { "Генерация тестового клипа 1080p (96 кадров)..." },
            "pct": 0.0,
            "current": 0,
            "total": candidates.len(),
        }),
    );

    let bench_in = p.temp.join("aus_bench_in.mkv");
    let ff_cl = ffmpeg.clone();
    let bin_cl = bench_in.clone();
    tokio::task::spawn_blocking(move || -> Result<(), String> {
        let out = proc::std_command(&ff_cl)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1920x1080:rate=24:duration=4",
                "-c:v",
                "ffv1",
                "-level",
                "3",
                "-pix_fmt",
                "yuv420p10le",
                &bin_cl.to_string_lossy(),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())??;

    let fp_cl = ffprobe.clone();
    let bin_cl2 = bench_in.clone();
    let bench_media = match tokio::task::spawn_blocking(move || probe::probe(&fp_cl, &bin_cl2, en))
        .await
        .map_err(|e| e.to_string())?
    {
        Ok(m) => m,
        Err(e) => {
            let _ = fs::remove_file(&bench_in);
            return Err(e);
        }
    };

    // Fastest non-bottlenecking video encoder for benchmark output
    let (fast_enc, fast_preset) = if hw.encoders.iter().any(|e| e.name == "hevc_nvenc") {
        ("hevc_nvenc", "p1")
    } else if hw.encoders.iter().any(|e| e.name == "hevc_amf") {
        ("hevc_amf", "speed")
    } else if hw.encoders.iter().any(|e| e.name == "hevc_qsv") {
        ("hevc_qsv", "veryfast")
    } else {
        ("libx264", "ultrafast")
    };

    let mut results = Vec::with_capacity(candidates.len());
    let total_cands = candidates.len();

    for (idx, (cid, clabel, cand_app)) in candidates.into_iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            let _ = fs::remove_file(&bench_in);
            return Err(if en { "Benchmark cancelled.".into() } else { "Бенчмарк отменён.".into() });
        }

        let mut r = RenderSettings::default();
        r.upscale_enabled = true;
        r.chain = vec![settings::ChainStep {
            model: bench_model.clone(),
            resize_mode: "percent".into(),
            resize_pct: 100,
            resize_height: 0,
        }];
        r.reuse_held_frames = false;
        r.rife.enabled = false;
        r.temporal.enabled = false;
        r.encode.encoder = fast_enc.into();
        r.encode.preset = fast_preset.into();
        r.encode.pix_fmt = if fast_enc == "libx264" { "yuv420p".into() } else { "yuv420p10".into() };

        let pl = engine::plan(&r, &cand_app, &bench_media, &p, &hw);
        if !pl.errors.is_empty() || (cid == "trt_fp8" && !pl.native_fp8) {
            continue;
        }

        let conf_path = p.temp.join(format!("aus_bench_{cid}.conf"));
        let out_path = p.temp.join(format!("aus_bench_{cid}.mkv"));
        let _ = fs::write(&conf_path, engine::conf_ini(&r, &cand_app, &bench_media, &pl.backend, pl.native_fp8));
        let inv = engine::aji_args(&r, &cand_app, &bench_media, &pl, &p, &bench_in, &out_path, &conf_path, false);

        let _ = app.emit(
            "benchmark-progress",
            serde_json::json!({
                "label": clabel,
                "pct": 0.0,
                "current": idx + 1,
                "total": total_cands,
            }),
        );

        crate::components::require_runtime(&aji, en)?;
        let mut cmd = proc::command(&aji);
        cmd.args(&inv.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let kill = Arc::new(proc::KillJob::new().map_err(|e| e.to_string())?);
        *bench.kill.lock().unwrap() = Some(kill.clone());
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(_) => {
                let _ = fs::remove_file(&conf_path);
                continue;
            }
        };
        let _ = kill.assign(&child);
        if cancel.load(Ordering::SeqCst) { kill.terminate(); }

        let stderr = child.stderr.take().unwrap();
        let native_badge = Arc::new( std::sync::Mutex::new(String::from("ONNX / EP")) );
        let nb_cl = native_badge.clone();
        let err_handle = tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(l)) = lines.next_line().await {
                if let Some((used, why)) = jobs::parse_native_kernel(&l) {
                    *nb_cl.lock().unwrap() = if used {
                        format!("Native ({why})")
                    } else {
                        format!("JIT/ONNX ({why})")
                    };
                }
            }
        });

        let stdout = child.stdout.take().unwrap();
        let mut lines = BufReader::new(stdout).lines();
        let pass_started = std::time::Instant::now();
        let mut warmup_point: Option<(std::time::Instant, i64)> = None;
        let mut last_point: Option<(std::time::Instant, i64)> = None;

        while let Ok(Some(l)) = lines.next_line().await {
            if cancel.load(Ordering::SeqCst) {
                kill.terminate();
                break;
            }
            if let Some(pr) = jobs::parse_progress(&l) {
                if pr.phase != "build_engine" && pr.frame > 0 {
                    let now_t = std::time::Instant::now();
                    if warmup_point.is_none() && pr.frame >= 4 {
                        warmup_point = Some((now_t, pr.frame));
                    }
                    last_point = Some((now_t, pr.frame));
                    let pct = if pr.total > 0 {
                        (pr.frame as f64 / pr.total as f64 * 100.0).min(100.0)
                    } else {
                        0.0
                    };
                    let _ = app.emit(
                        "benchmark-progress",
                        serde_json::json!({
                            "label": clabel,
                            "pct": pct,
                            "current": idx + 1,
                            "total": total_cands,
                        }),
                    );
                }
            }
        }

        let st = child.wait().await;
        let _ = err_handle.await;
        let _ = fs::remove_file(&conf_path);
        let _ = fs::remove_file(&out_path);

        if cancel.load(Ordering::SeqCst) {
            let _ = fs::remove_file(&bench_in);
            return Err(if en { "Benchmark cancelled.".into() } else { "Бенчмарк отменён.".into() });
        }

        if st.map(|s| s.success()).unwrap_or(false) {
            let total_elapsed = pass_started.elapsed();
            let fps = match (warmup_point, last_point) {
                (Some((t0, f0)), Some((t1, f1))) if f1 > f0 && (t1 - t0).as_secs_f64() > 0.05 => {
                    (f1 - f0) as f64 / (t1 - t0).as_secs_f64()
                }
                (_, Some((_, f1))) if total_elapsed.as_secs_f64() > 0.05 => {
                    f1 as f64 / total_elapsed.as_secs_f64()
                }
                _ => 0.0,
            };
            if fps > 0.0 {
                let ns = native_badge.lock().unwrap().clone();
                results.push(BenchmarkResult {
                    id: cid,
                    label: clabel,
                    fps: (fps * 100.0).round() / 100.0,
                    elapsed_ms: total_elapsed.as_millis() as u64,
                    native_status: ns,
                });
            }
        }
    }

    let _ = fs::remove_file(&bench_in);
    let _ = app.emit(
        "benchmark-progress",
        serde_json::json!({ "done": true, "pct": 100.0, "current": total_cands, "total": total_cands }),
    );
    Ok(results)
}

// ── Studio Pro Suite: Advisor, Auto-Crop, Filmstrip, Split Video, Output Inspector, Contact Sheet, LAN & CLI ──

#[tauri::command]
pub async fn detect_crop_bounds(
    paths: State<'_, PortablePaths>,
    path: String,
    duration_ms: Option<u64>,
) -> Result<probe::CropRect, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let ffmpeg = p.ffmpeg_exe();
    let ffprobe = p.ffprobe_exe();
    if !ffmpeg.is_file() {
        return Err(if en {
            "FFmpeg is not installed (open the Components tab).".into()
        } else {
            "Компонент FFmpeg не установлен (откройте вкладку «Компоненты»).".into()
        });
    }
    tokio::task::spawn_blocking(move || probe::detect_crop(&ffmpeg, &ffprobe, Path::new(&path), duration_ms, en))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn analyze_source_media(
    paths: State<'_, PortablePaths>,
    media: MediaInfo,
) -> Result<crate::advisor::SourceAdvice, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let ffmpeg = p.ffmpeg_exe();
    if !ffmpeg.is_file() {
        return Err(if en {
            "FFmpeg is not installed (open the Components tab).".into()
        } else {
            "Компонент FFmpeg не установлен (откройте вкладку «Компоненты»).".into()
        });
    }
    crate::advisor::analyze_source(&ffmpeg, &media, en).await
}

#[tauri::command]
pub async fn get_filmstrip(
    paths: State<'_, PortablePaths>,
    media_path: String,
    duration_ms: u64,
    count: usize,
) -> Result<Vec<crate::advisor::FilmstripThumb>, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let ffmpeg = p.ffmpeg_exe();
    if !ffmpeg.is_file() {
        return Err(if en {
            "FFmpeg is not installed (open the Components tab).".into()
        } else {
            "Компонент FFmpeg не установлен (откройте вкладку «Компоненты»).".into()
        });
    }
    tokio::task::spawn_blocking(move || {
        crate::advisor::generate_filmstrip(&ffmpeg, Path::new(&media_path), duration_ms, count, en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn export_split_video(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    bench: State<'_, BenchmarkState>,
    preview_state: State<'_, PreviewState>,
    media: MediaInfo,
    render: RenderSettings,
    start_sec: f64,
    duration_sec: f64,
    animated_swipe: bool,
    out_path: String,
) -> Result<(), String> {
    let p = paths.configured();
    let app_settings = settings::load(&p);
    let en = settings::is_english(&app_settings.language);
    let (_slot, _cancel) = crate::render_probe::begin_probe(&queue, &bench, en)?;
    if media.is_image {
        return Err(if en {
            "Demo video export requires a video source (use PNG export for static images).".into()
        } else {
            "Экспорт демо-видео предназначен для видеофайлов (для картинок используйте «Сохранить PNG»).".into()
        });
    }

    let _op_guard = preview_state.op_lock.lock().await;
    *preview_state.session.lock().unwrap() = None;

    let hw = ensure_hw(&p, &queue, false).await;
    let out_p = PathBuf::from(&out_path);
    if let Some(parent) = out_p.parent() {
        let _ = fs::create_dir_all(parent);
    }
    tokio::task::spawn_blocking(move || {
        crate::advisor::export_comparison_video(
            &p,
            &app_settings,
            &hw,
            &media,
            &render,
            start_sec,
            duration_sec,
            animated_swipe,
            &out_p,
            en,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn inspect_output_file(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
) -> Result<crate::advisor::OutputInspection, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| if en { "Completed job not found.".to_string() } else { "Завершённое задание не найдено.".to_string() })?;
    let ffprobe = p.ffprobe_exe();
    tokio::task::spawn_blocking(move || {
        crate::advisor::inspect_job_output(&job, &ffprobe, Path::new(&job.input), Path::new(&job.output), en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn export_job_contact_sheet(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
    out_path: String,
) -> Result<(), String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| if en { "Completed job not found.".to_string() } else { "Завершённое задание не найдено.".to_string() })?;
    if job.media.is_image {
        return Err(if en {
            "Contact sheet export applies to video episodes only.".into()
        } else {
            "Сетка превью 4×4 доступна только для видеофайлов.".into()
        });
    }
    let ffmpeg = p.ffmpeg_exe();
    let ffprobe = p.ffprobe_exe();
    tokio::task::spawn_blocking(move || {
        crate::advisor::export_contact_sheet(&ffmpeg, &ffprobe, Path::new(&job.output), Path::new(&out_path), en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn export_job_animated(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
    start_sec: f64,
    duration_sec: f64,
    format: String,
    out_path: String,
) -> Result<(), String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| if en { "Completed job not found.".to_string() } else { "Завершённое задание не найдено.".to_string() })?;
    if job.media.is_image {
        return Err(if en {
            "Animated loop export applies to video jobs only.".into()
        } else {
            "Экспорт анимированной петли доступен только для видеозаданий.".into()
        });
    }
    let ffmpeg = p.ffmpeg_exe();
    tokio::task::spawn_blocking(move || {
        crate::advisor::export_animated_loop(
            &ffmpeg,
            Path::new(&job.output),
            start_sec,
            duration_sec,
            &format,
            Path::new(&out_path),
            en,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn queue_update_job(
    app: AppHandle,
    id: String,
    render: RenderSettings,
) -> Result<QueueSnapshot, String> {
    jobs::update_queued_job(&app, &id, render)?;
    Ok(app.state::<Queue>().snapshot())
}

#[tauri::command]
pub fn export_profile_json(path: String, profile: Profile) -> Result<(), String> {
    let mut clean = profile;
    clean.builtin = false;
    let bytes = serde_json::to_vec_pretty(&clean).map_err(|e| e.to_string())?;
    let out = PathBuf::from(&path);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::portable::atomic_write(&out, &bytes)
}

#[tauri::command]
pub fn import_profile_json(
    paths: State<'_, PortablePaths>,
    path: String,
) -> Result<Vec<Profile>, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    let raw = fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let imported: Vec<Profile> = if let Ok(single) = serde_json::from_str::<Profile>(&raw) {
        vec![single]
    } else if let Ok(many) = serde_json::from_str::<Vec<Profile>>(&raw) {
        many
    } else if let Ok(render_only) = serde_json::from_str::<RenderSettings>(&raw) {
        let stem = Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "Imported Profile".into());
        vec![Profile {
            name: stem,
            builtin: false,
            render: render_only,
        }]
    } else {
        return Err(if en {
            "Invalid profile JSON file.".into()
        } else {
            "Некорректный JSON-файл профиля.".into()
        });
    };

    let mut all = settings::load_profiles(&paths, en);
    for mut imp in imported {
        imp.builtin = false;
        settings::normalize_render(&mut imp.render);
        if imp.name.trim().is_empty() {
            imp.name = "Imported".into();
        }
        if let Some(ex) = all.iter_mut().find(|p| !p.builtin && p.name.eq_ignore_ascii_case(&imp.name)) {
            ex.render = imp.render;
        } else {
            all.push(imp);
        }
    }
    settings::save_user_profiles(&paths, &all)?;
    Ok(settings::load_profiles(&paths, en))
}

#[tauri::command]
pub fn export_bat_file(
    paths: State<'_, PortablePaths>,
    path: String,
    render: RenderSettings,
    profile_name: Option<String>,
    inputs: Vec<String>,
) -> Result<(), String> {
    let content = crate::automation::generate_bat_script(&paths, &render, profile_name.as_deref(), &inputs);
    let out = PathBuf::from(&path);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::portable::atomic_write(&out, content.as_bytes())
}

#[tauri::command]
pub fn get_lan_info(app: AppHandle) -> crate::lan::LanInfo {
    crate::lan::get_info(&app)
}

#[tauri::command]
pub fn export_lan_certificate(app: AppHandle, path: String) -> Result<(), String> {
    crate::lan::export_certificate(&app, Path::new(&path))
}

// ── Wave 3 & Wave 4 Studio Expansion Commands (#26..#47 + Component Link Verifier) ──

#[tauri::command]
pub async fn check_component_links(
    paths: State<'_, PortablePaths>,
) -> Result<Vec<components::LinkCheckItem>, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    components::check_all_links(en).await
}

#[derive(Serialize)]
pub struct OnnxInstallResult {
    pub reports: Vec<models::OnnxModelReport>,
    pub models: Vec<ModelInfo>,
}

#[tauri::command]
pub async fn inspect_and_install_onnx(
    paths: State<'_, PortablePaths>,
    source_paths: Vec<String>,
) -> Result<OnnxInstallResult, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    tokio::task::spawn_blocking(move || {
        let reports = models::install_custom_onnx(&p.models, &source_paths, en)?;
        let catalog = models::catalog(&p.models, en);
        Ok(OnnxInstallResult {
            reports,
            models: catalog,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn remove_custom_onnx_cmd(
    paths: State<'_, PortablePaths>,
    model_id: String,
) -> Result<Vec<ModelInfo>, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    models::remove_custom_onnx(&paths.models, &model_id, en)?;
    Ok(models::catalog(&paths.models, en))
}

#[tauri::command]
pub async fn probe_sequence_folder(
    paths: State<'_, PortablePaths>,
    folder_path: String,
    fps: u32,
) -> Result<MediaInfo, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let ffprobe = p.ffprobe_exe();
    tokio::task::spawn_blocking(move || {
        crate::manga::probe_image_sequence(&ffprobe, Path::new(&folder_path), fps.clamp(1, 240), en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct QuadModelFrame {
    pub model_id: String,
    pub label: String,
    pub output: String,
    pub out_width: u32,
    pub out_height: u32,
    pub elapsed_ms: u64,
}

#[derive(Serialize)]
pub struct QuadPreviewResult {
    pub pts_ms: i64,
    pub source: Option<String>,
    pub src_width: u32,
    pub src_height: u32,
    pub items: Vec<QuadModelFrame>,
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn preview_quad_models(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    preview_state: State<'_, PreviewState>,
    media: MediaInfo,
    render: RenderSettings,
    model_ids: Vec<String>,
    sec: f64,
    max_width: u32,
) -> Result<QuadPreviewResult, String> {
    let p = paths.inner().clone();
    let app_settings = settings::load(&p);
    let en = settings::is_english(&app_settings.language);
    if queue.snapshot().running {
        return Err(if en {
            "Neural preview is paused while an active render job is using GPU VRAM.".into()
        } else {
            "Во время активного рендера предпросмотр приостановлен, чтобы не делить видеопамять GPU.".into()
        });
    }
    let request = preview_state.request();
    let _op_guard = preview_state.op_lock.lock().await;
    let hw = ensure_hw(&p, &queue, false).await;
    let catalog = models::catalog(&p.models, en);

    let mut source_img: Option<String> = None;
    let mut src_w = 0u32;
    let mut src_h = 0u32;
    let mut pts_ms = (sec.max(0.0) * 1000.0).round() as i64;
    let mut items = Vec::new();

    for mid in model_ids.into_iter().take(4) {
        if request.cancelled() || queue.snapshot().running { return Err("Preview cancelled".into()); }
        let label = catalog
            .iter()
            .find(|m| m.id == mid)
            .map(|m| m.name.clone())
            .unwrap_or_else(|| mid.clone());
        let mut r = render.clone();
        r.upscale_enabled = true;
        r.auto_model = false;
        r.chain = vec![settings::ChainStep {
            model: mid.clone(),
            resize_mode: "percent".into(),
            resize_pct: 100,
            resize_height: 0,
        }];
        let t0 = std::time::Instant::now();
        let fr = render_preview_frame_locked(
            &app,
            &p,
            &hw,
            preview_state.inner(),
            &app_settings,
            &media,
            &r,
            sec,
            max_width,
            Some(request.clone()),
        )
        .await?;
        let elapsed_ms = t0.elapsed().as_millis() as u64;
        if source_img.is_none() {
            source_img = fr.source;
            src_w = fr.src_width;
            src_h = fr.src_height;
            pts_ms = fr.pts_ms;
        }
        items.push(QuadModelFrame {
            model_id: mid,
            label,
            output: fr.output,
            out_width: fr.out_width,
            out_height: fr.out_height,
            elapsed_ms,
        });
    }

    Ok(QuadPreviewResult {
        pts_ms,
        source: source_img,
        src_width: src_w,
        src_height: src_h,
        items,
    })
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn preview_roi_models(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    preview_state: State<'_, PreviewState>,
    media: MediaInfo,
    render: RenderSettings,
    sec: f64,
    roi_x: i64,
    roi_y: i64,
    roi_w: i64,
    roi_h: i64,
    model_ids: Vec<String>,
) -> Result<QuadPreviewResult, String> {
    let p = paths.inner().clone();
    let app_settings = settings::load(&p);
    let en = settings::is_english(&app_settings.language);
    if queue.snapshot().running {
        return Err(if en {
            "Neural preview is paused while an active render job is using GPU VRAM.".into()
        } else {
            "Во время активного рендера предпросмотр приостановлен, чтобы не делить видеопамять GPU.".into()
        });
    }
    let (sw, sh) = media
        .video
        .as_ref()
        .map(|v| (v.width.max(64), v.height.max(64)))
        .unwrap_or((1920, 1080));
    let rw = (roi_w.clamp(64, 1024).min(sw) & !1).max(64);
    let rh = (roi_h.clamp(64, 1024).min(sh) & !1).max(64);
    let rx = (roi_x.clamp(0, (sw - rw).max(0))) & !1;
    let ry = (roi_y.clamp(0, (sh - rh).max(0))) & !1;

    let mut roi_render = render;
    roi_render.crop = settings::CropSettings {
        enabled: true,
        x: rx,
        y: ry,
        w: rw,
        h: rh,
    };
    preview_quad_models(
        app,
        paths,
        queue,
        preview_state,
        media,
        roi_render,
        model_ids,
        sec,
        0,
    )
    .await
}

#[tauri::command]
pub async fn optimize_crf_cmd(
    paths: State<'_, PortablePaths>,
    media: MediaInfo,
    render: RenderSettings,
    target_vmaf: Option<f64>,
) -> Result<crate::studio_extra::CrfOptimizationResult, String> {
    let p = paths.inner().clone();
    let cfg = settings::load(&p);
    let en = settings::is_english(&cfg.language);
    let eff_p = p.with_effective_temp(&cfg.custom_temp_dir);
    tokio::task::spawn_blocking(move || {
        crate::studio_extra::optimize_crf_quality(&eff_p, &media, &render, target_vmaf, en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn extract_oped_cmd(
    paths: State<'_, PortablePaths>,
    media_list: Vec<MediaInfo>,
    out_dir: String,
) -> Result<Vec<crate::studio_extra::OpEdExtractItem>, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let ffmpeg = p.ffmpeg_exe();
    tokio::task::spawn_blocking(move || {
        crate::studio_extra::extract_oped_clips(&ffmpeg, &media_list, &out_dir, en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn preflight_batch_cmd(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    render: RenderSettings,
    media_list: Vec<MediaInfo>,
    scan_corruption: bool,
) -> Result<Vec<crate::studio_extra::PreflightRow>, String> {
    let p = paths.inner().clone();
    let hw = ensure_hw(&p, &queue, false).await;
    let app_cfg = settings::load(&p);
    tokio::task::spawn_blocking(move || {
        crate::studio_extra::preflight_batch_check(&p, &hw, &app_cfg, &render, &media_list, scan_corruption)
    })
    .await
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn generate_release_sheet_cmd(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
    format: String,
) -> Result<String, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| {
            if en {
                "Completed job not found.".to_string()
            } else {
                "Завершённое задание не найдено.".to_string()
            }
        })?;
    tokio::task::spawn_blocking(move || {
        crate::studio_extra::generate_release_sheet(&p, &job, &format, en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn save_text_file(path: String, content: String) -> Result<(), String> {
    let out = PathBuf::from(&path);
    if let Some(parent) = out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    crate::portable::atomic_write(&out, content.as_bytes())
}

#[tauri::command]
pub async fn hunt_wallpapers_cmd(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    bench: State<'_, BenchmarkState>,
    preview_state: State<'_, PreviewState>,
    media: MediaInfo,
    render: RenderSettings,
    count: usize,
    out_dir: String,
) -> Result<crate::studio_extra::WallpaperHuntResult, String> {
    let p = paths.configured();
    let app_cfg = settings::load(&p);
    let en = settings::is_english(&app_cfg.language);
    let (_slot, cancel) = crate::render_probe::begin_probe(&queue, &bench, en)?;
    let _op_guard = preview_state.op_lock.lock().await;
    *preview_state.session.lock().unwrap() = None;
    let hw = ensure_hw(&p, &queue, false).await;
    let target_dir = if !out_dir.trim().is_empty() {
        PathBuf::from(out_dir.trim())
    } else {
        Path::new(&media.path)
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("Wallpapers_4K")
    };
    crate::studio_extra::hunt_best_wallpapers(&p, &hw, &app_cfg, &render, &media, count, &target_dir, cancel).await
}

#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn export_live_wallpaper_cmd(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    bench: State<'_, BenchmarkState>,
    preview_state: State<'_, PreviewState>,
    media: MediaInfo,
    render: RenderSettings,
    start_sec: f64,
    duration_sec: f64,
    parent_dir: String,
) -> Result<crate::studio_extra::LiveWallpaperResult, String> {
    let p = paths.configured();
    let app_cfg = settings::load(&p);
    let en = settings::is_english(&app_cfg.language);
    let (_slot, cancel) = crate::render_probe::begin_probe(&queue, &bench, en)?;
    let _op_guard = preview_state.op_lock.lock().await;
    *preview_state.session.lock().unwrap() = None;
    let hw = ensure_hw(&p, &queue, false).await;
    let target_parent = if !parent_dir.trim().is_empty() {
        PathBuf::from(parent_dir.trim())
    } else {
        Path::new(&media.path)
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .to_path_buf()
    };
    tokio::task::spawn_blocking(move || {
        crate::studio_extra::export_live_wallpaper(
            &p,
            &app_cfg,
            &hw,
            &media,
            &render,
            start_sec,
            duration_sec,
            &target_parent,
            en, &cancel,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn test_webhook_cmd(
    paths: State<'_, PortablePaths>,
    settings: AppSettings,
) -> Result<String, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings.language);
    let msg = if en {
        "✅ Anime Upscale Studio: Test notification succeeded!"
    } else {
        "✅ Anime Upscale Studio: Тестовое уведомление успешно доставлено!"
    };
    crate::analytics::send_completion_webhooks(&p, &settings, msg, None, en).await
}

#[tauri::command]
pub fn get_studio_analytics(paths: State<'_, PortablePaths>) -> crate::analytics::StudioAnalytics {
    crate::analytics::load(&paths)
}

#[tauri::command]
pub fn reset_studio_analytics(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
) -> Result<crate::analytics::StudioAnalytics, String> {
    let empty = crate::analytics::reset(&paths)?;
    let _ = app.emit("analytics-changed", &empty);
    Ok(empty)
}

#[tauri::command]
pub fn get_explorer_menu_status() -> bool {
    crate::automation::is_explorer_menu_registered()
}

#[tauri::command]
pub fn set_explorer_menu_cmd(
    paths: State<'_, PortablePaths>,
    enabled: bool,
) -> Result<bool, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    crate::automation::set_explorer_menu(&paths, enabled, en)
}

// ── Wave 5 (#48..#59) Remastering, Quality Control & Studio Automation Commands ──

#[tauri::command]
pub async fn detect_native_res_cmd(
    paths: State<'_, PortablePaths>,
    media: MediaInfo,
) -> Result<crate::wave5::NativeResReport, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    let ffmpeg = p.ffmpeg_exe();
    tokio::task::spawn_blocking(move || crate::wave5::detect_native_resolution(&ffmpeg, &media, en))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn compute_vmaf_cambi_cmd(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
) -> Result<crate::wave5::VmafReport, String> {
    let p = paths.inner().clone();
    let cfg = settings::load(&p);
    let en = settings::is_english(&cfg.language);
    let eff_p = p.with_effective_temp(&cfg.custom_temp_dir);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| {
            if en {
                "Completed job not found.".to_string()
            } else {
                "Завершённое задание не найдено.".to_string()
            }
        })?;
    tokio::task::spawn_blocking(move || crate::wave5::compute_vmaf_cambi(&eff_p, &job, en))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn compare_external_videos_cmd(
    paths: State<'_, PortablePaths>,
    file_paths: Vec<String>,
    sec: f64,
    max_width: u32,
) -> Result<crate::wave5::ExternalCompareResult, String> {
    let p = paths.inner().clone();
    let en = settings::is_english(&settings::load(&p).language);
    tokio::task::spawn_blocking(move || {
        crate::wave5::compare_external_videos(&p, &file_paths, sec, max_width, en)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn list_trt_engines_cmd(paths: State<'_, PortablePaths>) -> Vec<crate::wave5::TrtEngineEntry> {
    crate::wave5::list_trt_engines(&paths)
}

#[tauri::command]
pub fn delete_trt_engine_cmd(
    paths: State<'_, PortablePaths>,
    target_path: String,
) -> Result<Vec<crate::wave5::TrtEngineEntry>, String> {
    let en = settings::is_english(&settings::load(&paths).language);
    crate::wave5::delete_trt_engine(&paths, &target_path, en)
}

#[tauri::command]
pub async fn prewarm_trt_engines_cmd(
    app: AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    bench: State<'_, BenchmarkState>,
    preview_state: State<'_, PreviewState>,
    resolutions: Vec<String>,
    model_ids: Vec<String>,
) -> Result<crate::wave5::PrewarmResult, String> {
    let p = paths.inner().clone();
    let app_cfg = settings::load(&p);
    let en = settings::is_english(&app_cfg.language);
    let (_slot, cancel) = crate::render_probe::begin_probe(&queue, &bench, en)?;
    let _op_guard = preview_state.op_lock.lock().await;
    *preview_state.session.lock().unwrap() = None;
    let hw = ensure_hw(&p, &queue, false).await;
    tokio::task::spawn_blocking(move || {
        crate::wave5::prewarm_trt_engines(&app, &p, &hw, &app_cfg, &resolutions, &model_ids, en, &cancel)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn open_mpv_compare_cmd(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    job_id: String,
) -> Result<String, String> {
    let p = paths.inner().clone();
    let app_cfg = settings::load(&p);
    let en = settings::is_english(&app_cfg.language);
    let job = queue
        .jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.id == job_id && j.status == jobs::Status::Done)
        .cloned()
        .ok_or_else(|| {
            if en {
                "Completed job not found.".to_string()
            } else {
                "Завершённое задание не найдено.".to_string()
            }
        })?;
    tokio::task::spawn_blocking(move || crate::wave5::open_mpv_compare(&p, &app_cfg, &job, en))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn read_preferences(path:String)->Result<serde_json::Value,String>{
    let file=Path::new(&path);
    if !file.is_file() || file.extension().and_then(|v|v.to_str())!=Some("json") || file.metadata().map_err(|e|e.to_string())?.len()>8_000_000 {
        return Err("Invalid JSON file".into());
    }
    let raw:serde_json::Value=serde_json::from_slice(&fs::read(file).map_err(|e|e.to_string())?).map_err(|e|e.to_string())?;
    if raw["schema"]!="aus.preferences.1" || !raw["settings"]["render"].is_object(){return Err("Invalid preferences".into())}
    let mut cfg:AppSettings=serde_json::from_value(raw["settings"].clone()).map_err(|e|e.to_string())?;
    settings::normalize_render(&mut cfg.render);
    let mut profiles:Vec<Profile>=serde_json::from_value(raw["profiles"].clone()).map_err(|e|e.to_string())?;
    for p in &mut profiles {settings::normalize_render(&mut p.render);}
    Ok(serde_json::json!({"settings":cfg,"profiles":profiles,"desk":raw["desk"],"workspace":raw["workspace"]}))
}

#[tauri::command]
pub fn replace_user_profiles(paths:State<'_, PortablePaths>,profiles:Vec<Profile>)->Result<Vec<Profile>,String>{
    let en=settings::is_english(&settings::load(&paths).language);
    settings::save_user_profiles(&paths,&profiles)?;
    Ok(settings::load_profiles(&paths,en))
}

// Only UI data, never native settings or notification credentials.
#[tauri::command]
pub fn read_workspace(paths: State<'_, PortablePaths>) -> Result<Option<String>, String> {
    let path = paths.settings_dir.join("workspace.json");
    match fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.len() <= 8_000_000 => fs::read_to_string(path).map(Some).map_err(|e| e.to_string()),
        _ => Err("Cannot read workspace.json".into()),
    }
}

#[tauri::command]
pub fn save_workspace(paths: State<'_, PortablePaths>, content: String) -> Result<(), String> {
    if content.len() > 8_000_000 { return Err("Workspace is too large".into()); }
    let data: serde_json::Value = serde_json::from_str(&content).map_err(|e| e.to_string())?;
    if data["schema"] != "aus.workspace.1" || !data["values"].is_object() {
        return Err("Invalid workspace".into());
    }
    crate::portable::atomic_write(&paths.settings_dir.join("workspace.json"), content.as_bytes())
}
