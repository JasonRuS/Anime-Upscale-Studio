//! Render settings (snapshotted into every queue job), app settings and
//! named profiles. All persisted as JSON under data/settings.

use crate::portable::{atomic_write, PortablePaths};
use crate::sizecalc::FinalSize;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct TimeRange {
    pub start_sec: f64,
    pub end_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct EpisodeOverride {
    pub enabled: bool,
    pub crop: Option<CropSettings>,
    pub model: Option<String>,
    pub trim_start_sec: Option<f64>,
    pub trim_end_sec: Option<f64>,
    pub descaling_height: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct RoutingRule {
    pub id: String,
    pub enabled: bool,
    /// "sd_video" | "hd_24fps" | "high_fps" | "image" | "manga_cbz"
    pub condition: String,
    pub profile_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ChainStep {
    pub model: String,
    /// "percent" | "height"
    pub resize_mode: String,
    pub resize_pct: u32,
    pub resize_height: u32,
}

impl Default for ChainStep {
    fn default() -> Self {
        Self {
            model: "hd-balanced".into(),
            resize_mode: "percent".into(),
            resize_pct: 100,
            resize_height: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RifeSettings {
    pub enabled: bool,
    /// "rife" | "vsdrba"
    pub engine: String,
    /// "426" | "4262" | "4221" for RIFE; "4.26" | "4.26.heavy" | "4.22.lite" for VS-DRBA
    pub model: String,
    pub factor: u32,
    pub factor_den: u32,
    pub scene_threshold: f64,
    pub scene_detect_enhanced: bool,
    pub preserve_rhythm: bool,
    pub reuse_held_in_rife: bool,
    pub before_upscale: bool,
    /// Skip RIFE automatically when the input video is already >= 50 fps (e.g. 60fps OP/ED in mixed folders).
    pub skip_high_fps: bool,
    /// Optional zone(s) (e.g. scrolling OP/ED credits) where RIFE optical flow is bypassed.
    pub exclude_enabled: bool,
    pub exclude_start_sec: f64,
    pub exclude_end_sec: f64,
    pub exclude_zones: Vec<TimeRange>,
    /// Automatically detect and exclude `OP` / `ED` / `Preview` MKV chapters individually per episode.
    pub auto_exclude_chapters: bool,
}

impl Default for RifeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            engine: "rife".into(),
            model: "426".into(),
            factor: 2,
            factor_den: 1,
            scene_threshold: 0.15,
            scene_detect_enhanced: false,
            preserve_rhythm: false,
            reuse_held_in_rife: false,
            before_upscale: true,
            skip_high_fps: true,
            exclude_enabled: false,
            exclude_start_sec: 0.0,
            exclude_end_sec: 0.0,
            exclude_zones: Vec::new(),
            auto_exclude_chapters: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CropSettings {
    pub enabled: bool,
    pub w: i64,
    pub h: i64,
    pub x: i64,
    pub y: i64,
}

impl Default for CropSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            w: 0,
            h: 0,
            x: 0,
            y: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RestoreSettings {
    pub noise_curve: Vec<(f64, f64)>,
    pub curve_source: String,
    pub curve_size: u64,
    pub reconstruct_text: bool,
    pub protect_lines: bool,
    pub deblock: bool,
    pub stabilize: bool,
    pub denoise: f64,
    pub exposure: f64,
    pub contrast: f64,
    pub enabled: bool,
    /// Remove DVD cross-luminance / rainbowing (`dedot`).
    pub dedot: bool,
    /// Suppress ringing / oversharpening halos before neural upscale.
    pub dehalo: bool,
    /// Fix double-compressed TV limited black level (`16..235` -> `0..255` black crush/washout fix).
    pub fix_black_level: bool,
    /// 0.5..=1.5 (1.0 = neutral).
    pub saturation: f64,
    /// 0.0..=1.0 subtle anime line darkening / crispness.
    pub line_darken: f64,
}

impl Default for RestoreSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            noise_curve: Vec::new(),
            curve_source: String::new(),
            curve_size: 0,
            reconstruct_text: false,
            protect_lines: true,
            deblock: false,
            stabilize: false,
            denoise: 0.,
            exposure: 0.,
            contrast: 1.,
            dedot: false,
            dehalo: false,
            fix_black_level: false,
            saturation: 1.0,
            line_darken: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct MasteringSettings {
    /// Post-upscale smooth gradient debanding (`deband` filter).
    pub deband: bool,
    /// Subtle post-upscale temporal micro-grain (`0..=20`, 0 = off).
    pub grain_strength: u32,
    /// AV1 hardware-decoded film grain synthesis table (`0..=30`, for `libsvtav1`).
    pub av1_film_grain: u32,
    /// Color grading profile: "off" | "cel_warm" | "oled_crisp" | "pastel_soft" | "cinema_anime" | "custom_cube".
    pub color_profile: String,
    /// Path to external `.cube` 3D LUT file when `color_profile == "custom_cube"`.
    pub lut_path: String,
}

impl Default for MasteringSettings {
    fn default() -> Self {
        Self {
            deband: false,
            grain_strength: 0,
            av1_film_grain: 0,
            color_profile: "off".into(),
            lut_path: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct TemporalSettings {
    pub enabled: bool,
    pub model: String,
    pub scene_threshold: f64,
    pub before_upscale: bool,
}

impl Default for TemporalSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            model: "tf-s1".into(),
            scene_threshold: 0.15,
            before_upscale: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct EncodeSettings {
    pub encoder: String,
    /// "quality" | "bitrate" | "target_size"
    pub rate_mode: String,
    pub quality: u32,
    pub bitrate_mbps: u32,
    /// Target total output file size in megabytes when `rate_mode == "target_size"`.
    pub target_size_mb: u32,
    pub preset: String,
    pub pix_fmt: String,
    pub anime_tune: bool,
    pub extra: String,
}

impl Default for EncodeSettings {
    fn default() -> Self {
        Self {
            encoder: "libx265".into(),
            rate_mode: "quality".into(),
            quality: 16,
            bitrate_mbps: 40,
            target_size_mb: 50,
            preset: "slow".into(),
            pix_fmt: "yuv420p10".into(),
            anime_tune: true,
            extra: String::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RenderSettings {
    /// Enable neural super-resolution upscaling. When false, keeps 1× source size (or Spline36 final_size)
    /// so RIFE / VS-DRBA frame interpolation or Temporal Fix can run standalone.
    pub upscale_enabled: bool,
    /// Optional start/end clip trimming in seconds.
    pub trim_enabled: bool,
    pub trim_start_sec: f64,
    /// 0.0 = until end of video.
    pub trim_end_sec: f64,
    /// Optional additional highlight segments concatenated into a single output clip.
    pub multi_trim_ranges: Vec<TimeRange>,
    /// Black-bar cropping before neural upscaling.
    pub crop: CropSettings,
    /// DVD / broadcast color & line-art restoration pre-stage.
    pub restore: RestoreSettings,
    /// Post-upscale debanding, grain synthesis, and 3D LUT / anime color grading.
    pub mastering: MasteringSettings,
    /// When true, the first model is picked per file from its height.
    pub auto_model: bool,
    pub chain: Vec<ChainStep>,
    pub final_size: FinalSize,
    pub rife: RifeSettings,
    pub temporal: TemporalSettings,
    /// Reuse the neural upscale of unchanged consecutive anime drawings (aji v0.32.0).
    pub reuse_held_frames: bool,
    /// "fast" uses defaults, "careful" tightens both difference thresholds.
    pub held_frame_profile: String,
    /// "fail" | "continue" — how aji_encode handles damaged frames in the source.
    pub on_damage: String,
    /// "off" | "ivtc" | "bwdif"
    pub deinterlace: String,
    /// "off" | "before" | "after"
    pub square_pixels: String,
    /// "preserve" (HDR10 metadata passthrough) | "tonemap_sdr" (HDR PQ/HLG -> BT.709 SDR)
    pub color_mode: String,
    pub encode: EncodeSettings,
    /// "mkv" | "mp4" | "mov" | "seq_png" | "seq_webp"
    pub container: String,
    /// Output format when upscaling single images ("png" | "webp").
    pub image_format: String,
    /// Output archive format when upscaling `.cbz` manga volumes ("cbz" | "pdf").
    pub manga_format: String,
    /// Frame rate assumed when reading numbered image sequences (`1..=120`, default `24`).
    pub sequence_fps: u32,
    /// Empty: next to the source file.
    pub output_dir: String,
    /// Recreate nested season/subfolder structure inside `output_dir` when scanning folders.
    pub preserve_subfolders: bool,
    /// Copy cover art, `.nfo`, and posters for Jellyfin / Plex / Kodi libraries.
    pub media_server_ready: bool,
    /// Skip episodes whose target output file already exists and is valid when enqueuing a batch.
    pub skip_existing_outputs: bool,
    /// Crash recovery for compatible videos (>= 2 min).
    pub chunked_resume: bool,
    #[serde(default)]
    pub adaptive_scenes: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub qc_balanced_seconds: Vec<f64>,
    /// AMV / Sakuga scene-cut export: "off" | "markers" (.edl/.csv) | "clips" (split shot files).
    pub scene_cut_mode: String,
    pub name_template: String,
    /// Pre-downscale native anime production height (e.g. `720`, `810`, `844`, `900`; `0` = off).
    pub descaling_height: u32,
    /// Preserve crisp `1080p` text/credit overlays by high-contrast difference mask when descaling.
    pub protect_1080p_credits: bool,
    /// Preserve variable frame rate (`VFR`) packet timestamps and export `.timecodes.v2.txt` when RIFE is off.
    pub preserve_vfr: bool,
    /// Per-episode overrides inside a season batch, keyed by input path or file_name.
    pub episode_overrides: std::collections::BTreeMap<String, EpisodeOverride>,
    /// Internal transient flag forcing lossless `ffv1` output from `aji_encode` when post-stage compositing runs.
    #[serde(skip)]
    pub internal_force_ffv1: bool,
}

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            upscale_enabled: true,
            trim_enabled: false,
            trim_start_sec: 0.0,
            trim_end_sec: 0.0,
            multi_trim_ranges: Vec::new(),
            crop: CropSettings::default(),
            restore: RestoreSettings::default(),
            mastering: MasteringSettings::default(),
            auto_model: true,
            chain: vec![ChainStep::default()],
            final_size: FinalSize::Model,
            rife: RifeSettings::default(),
            temporal: TemporalSettings::default(),
            reuse_held_frames: true,
            held_frame_profile: "fast".into(),
            on_damage: "fail".into(),
            deinterlace: "off".into(),
            square_pixels: "off".into(),
            color_mode: "preserve".into(),
            encode: EncodeSettings::default(),
            container: "mkv".into(),
            image_format: "png".into(),
            manga_format: "cbz".into(),
            sequence_fps: 24,
            output_dir: String::new(),
            preserve_subfolders: true,
            media_server_ready: false,
            skip_existing_outputs: true,
            chunked_resume: false,
            adaptive_scenes: false,
            qc_balanced_seconds: Vec::new(),
            scene_cut_mode: "off".into(),
            name_template: "{name} [{res}]".into(),
            descaling_height: 0,
            protect_1080p_credits: true,
            preserve_vfr: true,
            episode_overrides: std::collections::BTreeMap::new(),
            internal_force_ffv1: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    /// "auto" | "ru" | "en"
    pub language: String,
    /// Enable real-time live preview in the Queue tab (during active encoding and for completed outputs).
    pub queue_live_preview: bool,
    /// "none" | "notify" | "sleep" | "shutdown"
    pub post_queue_action: String,
    /// "auto" | "cuda" | "tensorrt" | "tensorrt-rtx" | "vulkan" | "directml"
    pub backend: String,
    /// Runtime for models without a native CUDA kernel.
    pub cuda_fallback: String,
    /// "auto" or a GPU id from --probe-encoders (DXGI LUID / Vulkan adapter)
    pub device: String,
    /// "auto" | "nvdec" | "cpu"
    pub decoder: String,
    /// Native pre-compiled GPU tensor-core / SPIR-V kernels.
    pub native_kernels: bool,
    /// FP8 SPANF3 precision for HD V3.1 models on RTX 40 / RTX 50 GPUs (+31-37% faster than FP16).
    pub native_fp8: bool,
    /// Whether the user dismissed the startup TensorRT Builder / RTX Runtime prompt.
    pub trt_prompt_dismissed: bool,
    /// "system" | "on" | "off"
    pub reduced_motion: String,
    pub appearance: String,
    pub render: RenderSettings,
    pub recursive_scan: bool,
    pub keep_logs_days: u32,
    /// Hide window to Windows 11 system tray when closed during active render.
    pub minimize_to_tray: bool,
    /// Background Watch Folder auto-ingest mode.
    pub watch_folder_enabled: bool,
    pub watch_folder_path: String,
    /// Quiet Night Mode / GPU thermal limiter.
    pub thermal_limit_enabled: bool,
    pub deep_verify: bool,
    pub thermal_limit_c: u32,
    /// Optional LAN mobile monitor HTTP server (disabled by default).
    pub lan_server_enabled: bool,
    pub lan_server_port: u16,
    /// Scheduled Night Start window (e.g. "01:00").
    pub schedule_enabled: bool,
    pub schedule_start_hhmm: String,
    /// Telegram Bot & Discord Webhook completion notifications with 4K frame preview.
    pub webhook_enabled: bool,
    pub telegram_bot_token: String,
    pub telegram_chat_id: String,
    pub discord_webhook_url: String,
    /// Multi-GPU execution mode: "off" | "dual_workers" | "offload_aux".
    pub multi_gpu_mode: String,
    /// Pause GPU rendering automatically when a game or fullscreen 3D app is running.
    pub game_autopause_enabled: bool,
    pub game_process_list: String,
    /// Optional fast NVMe scratch directory for heavy temporary files (`pre.mkv`, `rife.mkv`, chunks).
    pub custom_temp_dir: String,
    /// Auto-pause queue when free disk space on output or temp drive drops below this GB threshold (`0` = off).
    pub low_disk_guard_gb: u32,
    /// Smart auto-preset routing rules for mixed Drag-and-Drop batches & Watch Folder.
    pub routing_rules_enabled: bool,
    pub routing_rules: Vec<RoutingRule>,
    /// Optional explicit path to `mpv.exe` for 1-click 10-bit/HDR sync comparison.
    pub mpv_path: String,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            language: "auto".into(),
            queue_live_preview: true,
            post_queue_action: "none".into(),
            backend: "auto".into(),
            cuda_fallback: "auto".into(),
            device: "auto".into(),
            decoder: "auto".into(),
            native_kernels: true,
            native_fp8: false,
            trt_prompt_dismissed: false,
            reduced_motion: "system".into(),
            appearance: "wine".into(),
            render: RenderSettings::default(),
            recursive_scan: false,
            keep_logs_days: 30,
            minimize_to_tray: true,
            watch_folder_enabled: false,
            watch_folder_path: String::new(),
            thermal_limit_enabled: false,
            deep_verify: false,
            thermal_limit_c: 75,
            lan_server_enabled: false,
            lan_server_port: 7842,
            schedule_enabled: false,
            schedule_start_hhmm: "01:00".into(),
            webhook_enabled: false,
            telegram_bot_token: String::new(),
            telegram_chat_id: String::new(),
            discord_webhook_url: String::new(),
            multi_gpu_mode: "off".into(),
            game_autopause_enabled: false,
            game_process_list: String::new(),
            custom_temp_dir: String::new(),
            low_disk_guard_gb: 10,
            routing_rules_enabled: false,
            routing_rules: Vec::new(),
            mpv_path: String::new(),
        }
    }
}

/// Detect OS UI language ("ru" if Russian, else "en").
pub fn system_language() -> &'static str {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
        let lang_id = unsafe { GetUserDefaultUILanguage() };
        let primary = lang_id & 0x03FF;
        if primary == 0x19 {
            return "ru";
        }
        return "en";
    }
    #[cfg(not(windows))]
    {
        let lang = std::env::var("LANG").unwrap_or_default().to_ascii_lowercase();
        if lang.starts_with("ru") { "ru" } else { "en" }
    }
}

pub fn resolved_language(setting: &str) -> &'static str {
    match setting {
        "ru" => "ru",
        "en" => "en",
        _ => system_language(),
    }
}

pub fn is_english(setting: &str) -> bool {
    resolved_language(setting) == "en"
}

pub fn normalize_render(r: &mut RenderSettings) {
    if r.held_frame_profile != "careful" {
        r.held_frame_profile = "fast".into();
    }
    match r.mastering.color_profile.as_str() {
        "" | "none" => r.mastering.color_profile = "off".into(),
        "custom" => r.mastering.color_profile = "custom_cube".into(),
        _ => {}
    }
    if r.rife.engine == "rife" && r.rife.model == "4251" {
        r.rife.model = "4221".into();
    } else if r.rife.engine == "vsdrba" {
        r.rife.model = crate::vsdrba::normalize_model(&r.rife.model).into();
    } else if r.rife.engine == "gmfss" {
        r.rife.engine = "rife".into();
        r.rife.model = "426".into();
        r.rife.before_upscale = true;
    }
    for step in &mut r.chain {
        if crate::models::is_retired_model(&step.model) {
            step.model = "hd-sharp-performance".into();
        }
    }
    for episode in r.episode_overrides.values_mut() {
        if episode.model.as_deref().is_some_and(crate::models::is_retired_model) {
            episode.model = Some("hd-sharp-performance".into());
        }
    }
    if r.sequence_fps == 0 || r.sequence_fps > 240 {
        r.sequence_fps = 24;
    }
}

pub fn load(paths: &PortablePaths) -> AppSettings {
    let mut s: AppSettings = std::fs::read_to_string(paths.settings_file())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    normalize_render(&mut s.render);
    s
}

pub fn save(paths: &PortablePaths, s: &AppSettings) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?;
    atomic_write(&paths.settings_file(), &json)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub builtin: bool,
    pub render: RenderSettings,
}

pub fn builtin_profiles(en: bool) -> Vec<Profile> {
    let mut anime_quality = RenderSettings::default();
    anime_quality.auto_model = false;
    // The upstream Quality profile uses the Balanced weights for HD input.
    anime_quality.chain[0].model = "hd-balanced".into();

    let mut qual = RenderSettings::default();
    qual.encode.encoder = "libx265".into();
    qual.encode.quality = 15;
    qual.encode.preset = "slow".into();

    let mut bal = RenderSettings::default();
    bal.encode.encoder = "hevc_nvenc".into();
    bal.encode.quality = 19;
    bal.encode.preset = "p6".into();

    let mut fast = RenderSettings::default();
    fast.auto_model = false;
    fast.chain[0].model = "hd-performance".into();
    fast.encode.encoder = "hevc_nvenc".into();
    fast.encode.quality = 22;
    fast.encode.preset = "p4".into();

    let mut smooth = RenderSettings::default();
    smooth.encode.encoder = "hevc_nvenc".into();
    smooth.encode.quality = 19;
    smooth.encode.preset = "p5".into();
    smooth.rife.enabled = true;
    smooth.rife.factor = 5;
    smooth.rife.factor_den = 2;

    let mut interp_only = RenderSettings::default();
    interp_only.upscale_enabled = false;
    interp_only.encode.encoder = "hevc_nvenc".into();
    interp_only.encode.quality = 19;
    interp_only.encode.preset = "p5".into();
    interp_only.rife.enabled = true;
    interp_only.rife.factor = 5;
    interp_only.rife.factor_den = 2;
    interp_only.rife.scene_detect_enhanced = true;

    if en {
        vec![
            Profile { name: "Archive Quality (x265 CRF 15)".into(), builtin: true, render: qual },
            Profile { name: "Balanced (HEVC NVENC CQ 19)".into(), builtin: true, render: bal },
            Profile { name: "Fast (Performance + NVENC P4)".into(), builtin: true, render: fast },
            Profile { name: "Smooth 60 fps (RIFE 2.5x + NVENC)".into(), builtin: true, render: smooth },
            Profile { name: "Interpolation Only 60 fps (RIFE 2.5x, no upscale)".into(), builtin: true, render: interp_only },
            Profile { name: "AnimeJaNai HD V3.1 Quality ×2".into(), builtin: true, render: anime_quality },
        ]
    } else {
        vec![
            Profile { name: "Архивное качество (x265 CRF 15)".into(), builtin: true, render: qual },
            Profile { name: "Баланс (HEVC NVENC CQ 19)".into(), builtin: true, render: bal },
            Profile { name: "Быстро (Performance + NVENC P4)".into(), builtin: true, render: fast },
            Profile { name: "Плавные 60 к/с (RIFE ×2,5 + NVENC)".into(), builtin: true, render: smooth },
            Profile { name: "Только интерполяция 60 к/с (RIFE ×2,5 без апскейла)".into(), builtin: true, render: interp_only },
            Profile { name: "AnimeJaNai HD V3.1 Quality ×2".into(), builtin: true, render: anime_quality },
        ]
    }
}

pub fn load_profiles(paths: &PortablePaths, en: bool) -> Vec<Profile> {
    let mut out = builtin_profiles(en);
    if let Ok(s) = std::fs::read_to_string(paths.profiles_file()) {
        if let Ok(user) = serde_json::from_str::<Vec<Profile>>(&s) {
            out.extend(user.into_iter().map(|mut p| {
                p.builtin = false;
                normalize_render(&mut p.render);
                p
            }));
        }
    }
    out
}

pub fn save_user_profiles(paths: &PortablePaths, profiles: &[Profile]) -> Result<(), String> {
    let user: Vec<&Profile> = profiles.iter().filter(|p| !p.builtin).collect();
    let json = serde_json::to_vec_pretty(&user).map_err(|e| e.to_string())?;
    atomic_write(&paths.profiles_file(), &json)
}

/// Applies per-episode overrides (`#55`) when present and enabled for `media`.
pub fn apply_episode_override(base: &RenderSettings, media: &crate::probe::MediaInfo) -> RenderSettings {
    let ov = base
        .episode_overrides
        .get(&media.path)
        .or_else(|| base.episode_overrides.get(&media.file_name));
    let Some(ov) = ov.filter(|o| o.enabled) else {
        return base.clone();
    };
    let mut out = base.clone();
    if let Some(ref c) = ov.crop {
        out.crop = c.clone();
    }
    if let Some(ref m) = ov.model.as_ref().filter(|s| !s.trim().is_empty()) {
        out.auto_model = false;
        if out.chain.is_empty() {
            out.chain.push(ChainStep::default());
        }
        out.chain[0].model = (*m).clone();
    }
    if ov.trim_start_sec.is_some() || ov.trim_end_sec.is_some() {
        let s0 = ov.trim_start_sec.unwrap_or(out.trim_start_sec).max(0.0);
        let e0 = ov.trim_end_sec.unwrap_or(out.trim_end_sec).max(0.0);
        if s0 > 0.001 || e0 > 0.001 {
            out.trim_enabled = true;
            out.trim_start_sec = s0;
            out.trim_end_sec = e0;
        }
    }
    if let Some(dh) = ov.descaling_height {
        out.descaling_height = dh;
    }
    out
}

/// Evaluates Smart Auto-Preset Routing Rules (`#57`) for `media`, returning a cloned `RenderSettings`
/// from the first matching enabled rule's target profile (while preserving `output_dir`, `episode_overrides`,
/// and `skip_existing_outputs` from `fallback`).
pub fn match_routing_rule(
    media: &crate::probe::MediaInfo,
    app: &AppSettings,
    profiles: &[Profile],
    fallback: &RenderSettings,
) -> Option<(String, RenderSettings)> {
    if !app.routing_rules_enabled || app.routing_rules.is_empty() {
        return None;
    }
    for rule in app.routing_rules.iter().filter(|r| r.enabled && !r.profile_name.trim().is_empty()) {
        let matched = match rule.condition.as_str() {
            "manga_cbz" => media.is_cbz,
            "image" => media.is_image && !media.is_cbz,
            "sd_video" => {
                !media.is_image
                    && !media.is_cbz
                    && media.video.as_ref().is_some_and(|v| v.height > 0 && v.height < 720)
            }
            "high_fps" => {
                !media.is_image
                    && !media.is_cbz
                    && media.video.as_ref().is_some_and(|v| {
                        (v.fps_num as f64 / v.fps_den.max(1) as f64) >= 48.0
                    })
            }
            "hd_24fps" => {
                !media.is_image
                    && !media.is_cbz
                    && media.video.as_ref().is_some_and(|v| {
                        v.height >= 720 && (v.fps_num as f64 / v.fps_den.max(1) as f64) < 48.0
                    })
            }
            _ => false,
        };
        if matched {
            if let Some(prof) = profiles.iter().find(|p| p.name.eq_ignore_ascii_case(rule.profile_name.trim())) {
                let mut routed = prof.render.clone();
                if routed.output_dir.trim().is_empty() && !fallback.output_dir.trim().is_empty() {
                    routed.output_dir = fallback.output_dir.clone();
                }
                routed.preserve_subfolders = fallback.preserve_subfolders;
                routed.skip_existing_outputs = fallback.skip_existing_outputs;
                routed.episode_overrides = fallback.episode_overrides.clone();
                normalize_render(&mut routed);
                return Some((prof.name.clone(), routed));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retired_models_migrate_without_changing_render_geometry_or_fps() {
        let mut render = RenderSettings::default();
        render.chain[0].model = "animefilm-v3-tfdat".into();
        render.chain[0].resize_pct = 75;
        render.rife.enabled = true;
        render.rife.engine = "gmfss".into();
        render.rife.model = "fortuna".into();
        render.episode_overrides.insert("episode.mp4".into(), EpisodeOverride {
            enabled: true,
            model: Some("custom:custom/2x_bndl_animefilm_v3_1x27xHxW_dyn-HW_fp32_op20".into()),
            ..Default::default()
        });
        let fraction = crate::engine::rife_fraction(&render.rife);
        normalize_render(&mut render);
        assert_eq!(render.chain[0].model, "hd-sharp-performance");
        assert_eq!(render.chain[0].resize_pct, 75);
        assert_eq!(render.episode_overrides["episode.mp4"].model.as_deref(), Some("hd-sharp-performance"));
        assert!(render.rife.enabled && render.rife.before_upscale);
        assert_eq!((render.rife.engine.as_str(), render.rife.model.as_str()), ("rife", "426"));
        assert_eq!(crate::engine::rife_fraction(&render.rife), fraction);
    }

    #[test]
    fn episode_override_and_routing_rules_apply_cleanly() {
        let mut base = RenderSettings::default();
        base.output_dir = "D:/Out".into();
        base.episode_overrides.insert(
            "Ep 05.mkv".into(),
            EpisodeOverride {
                enabled: true,
                crop: Some(CropSettings {
                    enabled: true,
                    w: 1920,
                    h: 800,
                    x: 0,
                    y: 140,
                }),
                model: Some("hd-sharp-balanced".into()),
                trim_start_sec: None,
                trim_end_sec: None,
                descaling_height: Some(844),
            },
        );

        let m_sd = crate::probe::MediaInfo {
            path: "D:/In/Ep 05.mkv".into(),
            file_name: "Ep 05.mkv".into(),
            video: Some(crate::probe::VideoInfo {
                width: 720,
                height: 480,
                fps_num: 24000,
                fps_den: 1001,
                ..Default::default()
            }),
            ..Default::default()
        };

        let profiles = builtin_profiles(true);
        let mut app = AppSettings::default();
        app.routing_rules_enabled = true;
        app.routing_rules.push(RoutingRule {
            id: "r1".into(),
            enabled: true,
            condition: "sd_video".into(),
            profile_name: "Fast (Performance + NVENC P4)".into(),
        });

        let (pname, routed) = match_routing_rule(&m_sd, &app, &profiles, &base).unwrap();
        assert_eq!(pname, "Fast (Performance + NVENC P4)");
        assert_eq!(routed.output_dir, "D:/Out");
        assert_eq!(routed.encode.quality, 22);

        let eff = apply_episode_override(&routed, &m_sd);
        assert!(eff.crop.enabled);
        assert_eq!(eff.crop.h, 800);
        assert_eq!(eff.chain[0].model, "hd-sharp-balanced");
        assert_eq!(eff.descaling_height, 844);
    }
}
