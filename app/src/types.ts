export interface PortablePaths {
  root: string;
  data: string;
  components: string;
  engine: string;
  vsdrba: string;
  models: string;
  rife_models: string;
  runtime: string;
  cache: string;
  downloads: string;
  settings_dir: string;
  queue_dir: string;
  logs: string;
  previews: string;
  temp: string;
  webview: string;
  error: string | null;
}

export interface Gpu {
  index: number;
  vendor: string;
  name: string;
  id: string;
  default: boolean;
  integrated: boolean;
  compute_cap: string | null;
  cuda_index: number | null;
  trt_builder_pack: string | null;
}

export interface Encoder {
  name: string;
  family: "HEVC" | "H.264" | "AV1" | "FFV1" | string;
  vendor: "nvidia" | "intel" | "amd" | "cpu" | string;
  hardware: boolean;
  bit8: boolean;
  bit10: boolean;
  yuv444: boolean;
}

export interface Hardware {
  gpus: Gpu[];
  encoders: Encoder[];
  error: string | null;
}

export interface ModelInfo {
  id: string;
  name: string;
  file: string;
  scale: number;
  kind: "upscale" | "temporal" | string;
  target: "sd" | "hd" | "any" | string;
  note: string;
  installed: boolean;
  custom?: boolean;
  precision?: string;
  size_bytes?: number;
}

export interface GpuTelemetry {
  gpu_name: string;
  vendor: string;
  vram_used_bytes: number;
  vram_total_bytes: number;
  gpu_load_pct: number | null;
  mem_load_pct: number | null;
  temp_c: number | null;
  power_w: number | null;
}

export interface BenchmarkResult {
  id: string;
  label: string;
  fps: number;
  elapsed_ms: number;
  native_status: string;
}

export interface BenchmarkProgress {
  label?: string;
  pct: number;
  current: number;
  total: number;
  done?: boolean;
}

export interface RifeInfo {
  code: string;
  name: string;
  file: string;
  note: string;
  installed: boolean;
}

export interface VideoInfo {
  index: number;
  codec: string;
  profile: string | null;
  width: number;
  height: number;
  pix_fmt: string;
  bit_depth: number;
  fps_num: number;
  fps_den: number;
  avg_fps_num: number;
  avg_fps_den: number;
  vfr: boolean;
  interlaced: boolean;
  field_order: string;
  frames: number | null;
  sar: string | null;
  color_transfer: string | null;
  color_space?: string | null;
  color_primaries?: string | null;
  color_range?: string | null;
  mastering_display?: string | null;
  max_cll?: string | null;
}

export interface ChapterInfo {
  index: number;
  start_sec: number;
  end_sec: number;
  title: string | null;
  role?: string | null;
}

export interface CropRect {
  w: number;
  h: number;
  x: number;
  y: number;
  active: boolean;
}

export interface TrackInfo {
  index: number;
  type_index: number;
  codec: string;
  language: string | null;
  title: string | null;
  default: boolean;
  forced: boolean;
  channels: number | null;
  channel_layout: string | null;
  sample_rate: number | null;
  bitmap: boolean;
  mp4_ok: boolean;
}

export interface MediaInfo {
  path: string;
  file_name: string;
  source_root?: string | null;
  container: string;
  size_bytes: number;
  duration_ms: number | null;
  start_ms: number;
  audio_bitrate_kbps?: number;
  video: VideoInfo | null;
  audio: TrackInfo[];
  subtitles: TrackInfo[];
  attachments: number;
  data_streams: number;
  chapters: number;
  chapters_list?: ChapterInfo[];
  is_image?: boolean;
  is_cbz?: boolean;
  pages_count?: number | null;
  is_sequence?: boolean;
  sequence_pattern?: string | null;
  sequence_start?: number | null;
  has_alpha?: boolean;
  attached_pics?: number;
  season_episode?: [number, number] | null;
}

export interface TimeRange {
  start_sec: number;
  end_sec: number;
}

export interface EpisodeOverride {
  enabled: boolean;
  crop?: CropSettings | null;
  model?: string | null;
  trim_start_sec?: number | null;
  trim_end_sec?: number | null;
  descaling_height?: number | null;
}

export interface RoutingRule {
  id: string;
  enabled: boolean;
  condition: "sd_video" | "hd_24fps" | "high_fps" | "image" | "manga_cbz" | string;
  profile_name: string;
}

export interface ChainStep {
  model: string;
  resize_mode: "percent" | "height";
  resize_pct: number;
  resize_height: number;
}

export type FinalSize =
  | { mode: "model" }
  | { mode: "source" }
  | { mode: "height"; height: number }
  | { mode: "percent"; percent: number };

export interface RifeSettings {
  enabled: boolean;
  engine: "rife" | "vsdrba";
  model: string;
  factor: number;
  factor_den: number;
  scene_threshold: number;
  scene_detect_enhanced: boolean;
  preserve_rhythm: boolean;
  reuse_held_in_rife: boolean;
  before_upscale: boolean;
  skip_high_fps: boolean;
  exclude_enabled: boolean;
  exclude_start_sec: number;
  exclude_end_sec: number;
  exclude_zones: TimeRange[];
  auto_exclude_chapters: boolean;
}

export interface CropSettings {
  enabled: boolean;
  w: number;
  h: number;
  x: number;
  y: number;
}

export interface RestoreSettings {
  noise_curve?: [number,number][];
  curve_source?: string;
  curve_size?: number;
  reconstruct_text?: boolean;
  protect_lines?: boolean;
  deblock?: boolean;
  stabilize?: boolean;
  denoise?: number;
  exposure?: number;
  contrast?: number;
  enabled: boolean;
  dedot: boolean;
  fix_black_level: boolean;
  dehalo: boolean;
  line_darken: number;
  saturation: number;
}

export interface MasteringSettings {
  deband: boolean;
  grain_strength: number;
  av1_film_grain: number;
  color_profile: "off" | "cel_warm" | "oled_crisp" | "pastel_soft" | "cinema_anime" | "custom_cube";
  lut_path: string;
}

export interface TemporalSettings {
  enabled: boolean;
  model: string;
  scene_threshold: number;
  before_upscale: boolean;
}

export interface EncodeSettings {
  encoder: string;
  rate_mode: "quality" | "bitrate" | "target_size";
  quality: number;
  bitrate_mbps: number;
  target_size_mb: number;
  preset: string;
  pix_fmt: string;
  anime_tune: boolean;
  extra: string;
}

export interface RenderSettings {
  upscale_enabled: boolean;
  auto_model: boolean;
  chain: ChainStep[];
  final_size: FinalSize;
  rife: RifeSettings;
  temporal: TemporalSettings;
  reuse_held_frames: boolean;
  held_frame_profile: "fast" | "careful";
  on_damage: "fail" | "continue";
  deinterlace: "off" | "ivtc" | "bwdif";
  square_pixels: "off" | "before" | "after";
  trim_enabled: boolean;
  trim_start_sec: number;
  trim_end_sec: number;
  multi_trim_ranges: TimeRange[];
  color_mode: "preserve" | "tonemap_sdr";
  crop: CropSettings;
  restore: RestoreSettings;
  mastering: MasteringSettings;
  encode: EncodeSettings;
  container: "mkv" | "mp4" | "mov" | "seq_png" | "seq_webp";
  image_format: "png" | "webp";
  manga_format: "cbz" | "pdf";
  sequence_fps: number;
  output_dir: string;
  preserve_subfolders: boolean;
  name_template: string;
  media_server_ready: boolean;
  skip_existing_outputs: boolean;
  adaptive_scenes?: boolean;
  qc_balanced_seconds?: number[];
  chunked_resume: boolean;
  scene_cut_mode: "off" | "markers" | "clips";
  descaling_height: number;
  protect_1080p_credits: boolean;
  preserve_vfr: boolean;
  episode_overrides: Record<string, EpisodeOverride>;
}

export interface AppSettings {
  language: "auto" | "ru" | "en";
  queue_live_preview: boolean;
  backend: "auto" | "cuda" | "tensorrt" | "tensorrt-rtx" | "vulkan" | "directml";
  cuda_fallback: "auto" | "tensorrt" | "tensorrt-rtx";
  device: string;
  decoder: "auto" | "nvdec" | "cpu";
  native_kernels: boolean;
  native_fp8: boolean;
  trt_prompt_dismissed: boolean;
  reduced_motion: "system" | "on" | "off";
  appearance: "wine" | "graphite";
  render: RenderSettings;
  recursive_scan: boolean;
  keep_logs_days: number;
  post_queue_action: "none" | "notify" | "sleep" | "shutdown";
  minimize_to_tray: boolean;
  watch_folder_enabled: boolean;
  watch_folder_path: string;
  deep_verify: boolean;
  thermal_limit_enabled: boolean;
  thermal_limit_c: number;
  lan_server_enabled: boolean;
  lan_server_port: number;
  schedule_enabled: boolean;
  schedule_start_hhmm: string;
  webhook_enabled: boolean;
  telegram_bot_token: string;
  telegram_chat_id: string;
  discord_webhook_url: string;
  multi_gpu_mode: "off" | "dual_workers" | "offload_aux";
  game_autopause_enabled: boolean;
  game_process_list: string;
  custom_temp_dir: string;
  low_disk_guard_gb: number;
  routing_rules_enabled: boolean;
  routing_rules: RoutingRule[];
  mpv_path: string;
}

export interface Profile {
  name: string;
  builtin: boolean;
  render: RenderSettings;
}

export interface StepOut {
  in_w: number;
  in_h: number;
  pre_w: number;
  pre_h: number;
  out_w: number;
  out_h: number;
}

export interface ChainCalc {
  source_w: number;
  source_h: number;
  steps: StepOut[];
  model_w: number;
  model_h: number;
  final_w: number;
  final_h: number;
  final_height_arg: number | null;
  final_factor_arg: number | null;
  final_upscales: boolean;
  approximate: boolean;
}

export type PlanTarget = "source" | "trim" | "models" | "frames" | "encoder" | "color" |
  "container" | "quality" | "destination" | "components" | "backend";

export interface PlanIssue {
  target: PlanTarget;
  blocking: boolean;
  message: string;
}

export interface Plan {
  backend: string;
  backend_label: string;
  device_arg: string | null;
  native_kernels: boolean;
  native_fp8: boolean;
  held_frames_mode: "upscale" | "rife" | "off_temporal" | "off_rife" | "off_vsdrba" | "off_user" | string;
  chain: ChainCalc;
  model_files: string[];
  needs_remux: boolean;
  rife_skipped_high_fps?: boolean;
  est_video_kbps?: number | null;
  errors: string[];
  warnings: string[];
  issues: PlanIssue[];
  out_fps_num: number;
  out_fps_den: number;
}

export interface FilePlanView {
  signature: string;
  resume_status?: "off" | "short" | "zones" | "available" | "unsupported";
  temp_estimate?: number;
  temp_free?: number | null;
  shared_disk?: boolean;
  input: string;
  file_name: string;
  output: string;
  output_dir: string | null;
  output_free_bytes: number | null;
  estimated_bytes: number | null;
  plan: Plan;
  effective_models: string[];
  effective_encoder?: string;
  effective_rife?: boolean;
  planned_duration_ms?: number;
  quality_label: string;
  presets: [string, string][];
  command: string;
}

export interface JobProgress {
  stage: string;
  stage_label: string;
  processing?: "encode" | "upscale" | "interpolation" | "upscale_interpolation";
  pct: number | null;
  frame: number;
  total: number;
  fps: number | null;
  eta_secs: number | null;
  elapsed_secs: number;
}

export type JobStatus = "queued" | "running" | "done" | "failed" | "cancelled";

export interface RenderSegment {
  start_ms: number | null;
  end_ms: number | null;
  saved: boolean;
}

export interface Job {
  resume_status?: FilePlanView["resume_status"];
  output_warning?: string | null;
  verified_output?: {width:number;height:number;fps:number;audio:number;subtitles:number;chapters:number;attachments:number;deep:boolean} | null;
  id: string;
  input: string;
  file_name: string;
  output: string;
  created_at: string;
  started_at: string | null;
  finished_at: string | null;
  status: JobStatus;
  settings: RenderSettings;
  media: MediaInfo;
  summary: string;
  backend: string;
  progress: JobProgress | null;
  segments?: RenderSegment[];
  active_segment?: number | null;
  error: string | null;
  note: string | null;
  log_path: string | null;
  output_size: number | null;
  peak_vram_bytes?: number | null;
  native_status?: string | null;
  comparison?: boolean;
  preview_clip?: boolean;
  backend_override?: "vulkan" | "tensorrt" | "tensorrt-rtx" | "directml" | null;
  reused_frames?: [number, number] | null;
  damage_spots?: number;
  paused?: boolean;
}

export interface QueueSnapshot {
  pause_reasons?: string[];
  jobs: Job[];
  running: boolean;
  paused?: boolean;
  stop_after_current: boolean;
}

export interface ComponentStatus {
  can_remove?: boolean;
  id: string;
  name: string;
  purpose: string;
  version: string;
  category: "core" | "tensorrt" | "optional" | string;
  recommended: boolean;
  state: "installed" | "missing" | "partial" | "busy" | "error" | string;
  checksum_state: "unchecked" | "verified" | "mismatch" | string;
  download_bytes: number;
  installed_bytes: number;
  path: string;
  source_url: string;
  sha256: string;
  progress_pct: number | null;
  stage_label: string | null;
  error: string | null;
}

export interface PreviewFrame {
  id: number;
  pts_ms: number;
  source: string | null;
  output: string;
  src_width: number;
  src_height: number;
  out_width: number;
  out_height: number;
}

export interface QueuePreviewFrame {
  pts_ms: number;
  duration_ms: number;
  source: string | null;
  output: string;
  src_width: number;
  src_height: number;
  out_width: number;
  out_height: number;
}

export interface LiveJobFrame {
  job_id: string;
  stage: string;
  frame: number;
  total: number;
  pts_ms: number;
  duration_ms: number;
  out_width: number;
  out_height: number;
  out_fps_num: number;
  out_fps_den: number;
  output: string;
}

export interface QueueSourceFrame {
  pts_ms: number;
  source: string;
  src_width: number;
  src_height: number;
}

export interface SourceAdvice {
  findings: string[];
  deinterlace: string | null;
  fix_black_level: boolean;
  dedot: boolean;
  deband: boolean;
  temporal_fix: boolean;
  suggested_model: string | null;
}

export interface FilmstripThumb {
  highlight?: "motion"|"shadow"|"detail"|null;
  sec: number;
  data_url: string;
}

export interface OutputInspection {
  output_path: string;
  output_bytes: number;
  source_bytes: number;
  size_ratio_pct: number;
  duration_sec: number;
  avg_video_kbps: number;
  peak_video_kbps: number;
  buckets_kbps: number[];
  video_summary: string;
  audio_summary: string;
  subs_count: number;
  is_image?: boolean;
  ssim_score?: number | null;
  psnr_db?: number | null;
}

export interface LinkCheckItem {
  id: string;
  asset: string;
  url: string;
  ok: boolean;
  http_status: number;
  remote_bytes: number | null;
  error: string | null;
}

export interface OnnxModelReport {
  id: string;
  file_name: string;
  scale: number;
  precision: string;
  size_bytes: number;
  ir_version: number;
}

export interface OnnxInstallResult {
  reports: OnnxModelReport[];
  models: ModelInfo[];
}

export interface QuadModelFrame {
  model_id: string;
  label: string;
  output: string;
  out_width: number;
  out_height: number;
  elapsed_ms: number;
}

export interface QuadPreviewResult {
  pts_ms: number;
  source: string | null;
  src_width: number;
  src_height: number;
  items: QuadModelFrame[];
}

export interface CrfOptimizationResult {
  recommended_quality: number;
  est_kbps: number;
  ssim: number;
  psnr_db: number;
  vmaf?: number | null;
  summary: string;
}

export interface NativeResCandidate {
  height: number;
  rel_drop_pct: number;
}

export interface NativeResReport {
  source_width: number;
  source_height: number;
  detected_height: number;
  confidence: number;
  is_upscaled: boolean;
  candidates: NativeResCandidate[];
  summary: string;
}

export interface VmafReport {
  vmaf_mean: number;
  vmaf_min: number;
  vmaf_harmonic: number;
  cambi_mean: number;
  cambi_max: number;
  timeline_vmaf: number[];
  timeline_cambi: number[];
  quality_verdict: string;
}

export interface ExternalCompareItem {
  index: number;
  path: string;
  file_name: string;
  codec: string;
  width: number;
  height: number;
  fps_label: string;
  size_bytes: number;
  avg_kbps: number;
  frame_data_url: string;
  ssim_vs_ref?: number | null;
  psnr_vs_ref?: number | null;
}

export interface ExternalCompareResult {
  sec: number;
  duration_sec: number;
  items: ExternalCompareItem[];
}

export interface TrtEngineEntry {
  file_name: string;
  path: string;
  size_bytes: number;
  modified_at: string;
}

export interface PrewarmResult {
  built_count: number;
  engines: TrtEngineEntry[];
  summary: string;
}

export interface OpEdExtractItem {
  source_file: string;
  role: string;
  output_path: string;
  duration_sec: number;
}

export interface PreflightRow {
  file_name: string;
  episode_tag: string;
  source_res: string;
  target_output: string;
  exists_will_skip: boolean;
  audio_count: number;
  subtitle_count: number;
  attachment_count: number;
  oped_chapters: string[];
  integrity_ok: boolean;
  integrity_error: string | null;
}

export interface WallpaperHuntResult {
  files: string[];
  out_dir: string;
  model_used: string;
}

export interface LiveWallpaperResult {
  folder: string;
  video_path: string;
  project_json: string;
}

export interface SpeedbookEntry {
  encoder?: string;
  min_fps?: number;
  max_fps?: number;
  gpu_name: string;
  backend: string;
  model_label: string;
  res_label: string;
  rife_active: boolean;
  avg_fps: number;
  samples: number;
  updated_at: string;
}

export interface StudioAnalytics {
  total_jobs_completed: number;
  total_frames_processed: number;
  total_reused_frames: number;
  total_media_seconds: number;
  total_render_seconds: number;
  total_output_bytes: number;
  speedbook: SpeedbookEntry[];
}

export interface LanInfo {
  enabled: boolean;
  url: string;
  qr_svg: string;
  port: number;
  certificate_sha256: string;
  error: string | null;
}

export interface BootstrapPayload {
  paths: PortablePaths;
  free_bytes: number | null;
  cache_bytes: number;
  hardware: Hardware;
  models: ModelInfo[];
  rife_models: RifeInfo[];
  vsdrba_installed: boolean;
  trt_engines?: TrtEngineEntry[];
  settings: AppSettings;
  system_language?: string;
  profiles: Profile[];
  queue: QueueSnapshot;
  components: ComponentStatus[];
  startup_inputs?: string[];
  analytics?: StudioAnalytics;
  explorer_menu_enabled?: boolean;
}
