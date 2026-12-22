import { readPreference, savePreference } from "../lib/storage";
import { create } from "zustand";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { computeChainLocal, formatDurationMs, reduceFraction } from "../lib/format";
import { detectBrowserLanguage, resolveUiLanguage } from "../i18n";
import type {
  AppSettings,
  BootstrapPayload,
  ComponentStatus,
  Encoder,
  FilePlanView,
  Hardware,
  Job,
  JobProgress,
  LiveJobFrame,
  MediaInfo,
  ModelInfo,
  PortablePaths,
  Profile,
  QueueSnapshot,
  RenderSettings,
  RifeInfo,
  StudioAnalytics,
  TrtEngineEntry,
} from "../types";

export type StudioTab = "render" | "queue" | "components" | "settings" | "guide";
export type SettingsPageId = "general" | "export" | "gpu" | "automation" | "notifications" | "storage" | "analytics" | "licenses";

type TrackApproval = {
  token: string;
  startNow: boolean;
  files: {
    file_name: string;
    input: string;
    container: string;
    tracks: { index: number; kind: string; from: string; to: string; name: string | null; language: string | null }[];
  }[];
};

type EnqueueOutcome = { status: "queued"; queue: QueueSnapshot }
  | ({ status: "approval_required" } & Omit<TrackApproval, "startNow">);

export function episodeOrder(items:MediaInfo[]){
  const collator=new Intl.Collator(undefined,{numeric:true,sensitivity:"base"});
  return [...items].sort((a,b)=>{
    const x=a.season_episode,y=b.season_episode;
    if(x&&y)return x[0]-y[0]||x[1]-y[1]||collator.compare(a.file_name,b.file_name);
    if(x||y)return x?-1:1;
    return collator.compare(a.file_name,b.file_name);
  });
}

export function isTauriEnv(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export const DEFAULT_RENDER: RenderSettings = {
  upscale_enabled: true,
  auto_model: true,
  chain: [{ model: "hd-balanced", resize_mode: "percent", resize_pct: 100, resize_height: 0 }],
  final_size: { mode: "model" },
  rife: {
    enabled: false,
    engine: "rife",
    model: "426",
    factor: 2,
    factor_den: 1,
    scene_threshold: 0.15,
    scene_detect_enhanced: false,
    preserve_rhythm: false,
    reuse_held_in_rife: false,
    before_upscale: true,
    skip_high_fps: true,
    exclude_enabled: false,
    exclude_start_sec: 0,
    exclude_end_sec: 0,
    exclude_zones: [],
    auto_exclude_chapters: false,
  },
  temporal: { enabled: false, model: "tf-s1", scene_threshold: 0.15, before_upscale: false },
  reuse_held_frames: true,
  held_frame_profile: "fast",
  on_damage: "fail",
  deinterlace: "off",
  square_pixels: "off",
  trim_enabled: false,
  trim_start_sec: 0,
  trim_end_sec: 0,
  multi_trim_ranges: [],
  color_mode: "preserve",
  crop: { enabled: false, w: 0, h: 0, x: 0, y: 0 },
  restore: {
    enabled: false,
    dedot: false,
    fix_black_level: false,
    dehalo: false,
    line_darken: 0,
    saturation: 1.0,
  },
  mastering: {
    deband: false,
    grain_strength: 0,
    av1_film_grain: 0,
    color_profile: "off",
    lut_path: "",
  },
  encode: {
    encoder: "libx265",
    rate_mode: "quality",
    quality: 16,
    bitrate_mbps: 40,
    target_size_mb: 50,
    preset: "slow",
    pix_fmt: "yuv420p10",
    anime_tune: true,
    extra: "",
  },
  container: "mkv",
  image_format: "png",
  manga_format: "cbz",
  sequence_fps: 24,
  output_dir: "",
  preserve_subfolders: true,
  name_template: "{name} [{res}]",
  media_server_ready: false,
  skip_existing_outputs: true,
  chunked_resume: false,
  scene_cut_mode: "off",
  descaling_height: 0,
  protect_1080p_credits: true,
  preserve_vfr: true,
  episode_overrides: {},
};

export function keepExportSettings(next: RenderSettings, current: RenderSettings): RenderSettings {
  const { encode, container, image_format, manga_format, output_dir, name_template,
    preserve_subfolders, skip_existing_outputs, media_server_ready, chunked_resume, mastering, color_mode } = current;
  return {
    ...next, encode, container, image_format, manga_format, output_dir, name_template,
    preserve_subfolders, skip_existing_outputs, media_server_ready, chunked_resume, mastering, color_mode,
  };
}

export function normalizeRenderSettings(
  raw: Partial<RenderSettings>,
  _media: MediaInfo[],
  encoders: Encoder[],
): RenderSettings {
  const base = structuredClone(DEFAULT_RENDER);
  const next: RenderSettings = {
    ...base,
    ...structuredClone(raw),
    chain:
      raw.chain && raw.chain.length > 0
        ? structuredClone(raw.chain)
        : structuredClone(base.chain),
    final_size: raw.final_size ? structuredClone(raw.final_size) : structuredClone(base.final_size),
    multi_trim_ranges: raw.multi_trim_ranges ? structuredClone(raw.multi_trim_ranges) : [],
    rife: { ...base.rife, ...(raw.rife ? structuredClone(raw.rife) : {}) },
    temporal: { ...base.temporal, ...(raw.temporal ? structuredClone(raw.temporal) : {}) },
    crop: { ...base.crop, ...(raw.crop ? structuredClone(raw.crop) : {}) },
    restore: { ...base.restore, ...(raw.restore ? structuredClone(raw.restore) : {}) },
    mastering: { ...base.mastering, ...(raw.mastering ? structuredClone(raw.mastering) : {}) },
    encode: { ...base.encode, ...(raw.encode ? structuredClone(raw.encode) : {}) },
    qc_balanced_seconds: [],
    episode_overrides: raw.episode_overrides ? structuredClone(raw.episode_overrides) : {},
  };
  if (!next.episode_overrides || typeof next.episode_overrides !== "object") {
    next.episode_overrides = {};
  }
  if (!Array.isArray(next.rife.exclude_zones)) {
    next.rife.exclude_zones = [];
  }
  if (!Array.isArray(next.multi_trim_ranges)) {
    next.multi_trim_ranges = [];
  }
  if ((next.rife.model as string) === "4251") {
    next.rife.model = "4221";
  }
  if (!next.upscale_enabled && next.final_size.mode === "source") {
    next.final_size = { mode: "model" };
  }
  if (encoders.length > 0 && !encoders.some((e) => e.name === next.encode.encoder)) {
    const bestHw = encoders.find(
      (e) => e.name === "hevc_nvenc" || e.name === "hevc_qsv" || e.name === "hevc_amf",
    );
    if (bestHw) {
      next.encode.encoder = bestHw.name;
      next.encode.preset = bestHw.name.endsWith("nvenc")
        ? "p5"
        : bestHw.name.endsWith("amf")
          ? "quality"
          : "slow";
      next.encode.quality = 19;
    } else {
      next.encode.encoder = "libx265";
      next.encode.preset = "slow";
      next.encode.quality = 16;
    }
  }
  return next;
}

function makeFallbackModels(en: boolean): ModelInfo[] {
  return [
    {
      id: "hd-balanced",
      name: "HD V3.1 Balanced",
      file: "2x_AnimeJaNai_HD_V3.1_Balanced_SPANF3_b8f64_unshuffle_fp16",
      scale: 2,
      kind: "upscale",
      target: "hd",
      note: en
        ? "For 720p+ sources. Best balance of line detail and speed."
        : "Для источников 720p и выше. Лучший баланс качества и скорости.",
      installed: true,
    },
    {
      id: "hd-performance",
      name: "HD V3.1 Performance",
      file: "2x_AnimeJaNai_HD_V3.1_Performance_SPANF3_b5f48_unshuffle_fp16",
      scale: 2,
      kind: "upscale",
      target: "hd",
      note: en
        ? "For 720p+ sources. Faster than Balanced, slightly softer."
        : "Для источников 720p и выше. Быстрее Balanced, немного мягче.",
      installed: true,
    },
    {
      id: "hd-sharp-balanced",
      name: "HD V3.1 Sharp Balanced",
      file: "2x_AnimeJaNai_HD_V3.1Sharp1_Balanced_SPANF3_b8f64_unshuffle_fp16",
      scale: 2,
      kind: "upscale",
      target: "hd",
      note: en ? "Balanced variant with crisper line art." : "Вариант Balanced с более резкими линиями.",
      installed: true,
    },
    {
      id: "hd-sharp-performance",
      name: "HD V3.1 Sharp Performance",
      file: "2x_AnimeJaNai_HD_V3.1Sharp1_Performance_SPANF3_b5f48_unshuffle_fp16",
      scale: 2,
      kind: "upscale",
      target: "hd",
      note: en
        ? "Performance variant with crisper line art."
        : "Вариант Performance с более резкими линиями.",
      installed: true,
    },
    {
      id: "sd-compact",
      name: "SD V1β34 Compact",
      file: "2x_AnimeJaNai_SD_V1beta34_Compact_1x3xHxW_dyn-HW_strong_fp16_op21_dynamo",
      scale: 2,
      kind: "upscale",
      target: "sd",
      note: en
        ? "For DVD and broadcast sources below 720p."
        : "Для DVD и других источников ниже 720p.",
      installed: true,
    },
    {
      id: "tf-s1",
      name: "Temporal Fix S1",
      file: "temporalfix_s1_v1.1_op18_fp16",
      scale: 1,
      kind: "temporal",
      target: "any",
      note: en
        ? "Mild temporal grain and flicker stabilization."
        : "Слабое подавление мерцания между кадрами.",
      installed: true,
    },
    {
      id: "tf-s2",
      name: "Temporal Fix S2",
      file: "temporalfix_s2_v1_op18_fp16",
      scale: 1,
      kind: "temporal",
      target: "any",
      note: en ? "Medium temporal flicker stabilization." : "Среднее подавление мерцания.",
      installed: true,
    },
    {
      id: "tf-s3",
      name: "Temporal Fix S3",
      file: "temporalfix_s3_v1_op18_fp16",
      scale: 1,
      kind: "temporal",
      target: "any",
      note: en
        ? "Strong temporal stabilization, slower."
        : "Сильное подавление мерцания, медленнее.",
      installed: true,
    },
  ];
}

function makeFallbackRife(en: boolean): RifeInfo[] {
  return [
    {
      code: "426",
      name: "RIFE 4.26",
      file: "rife_v4.26",
      note: en
        ? "Primary model: optimal balance of motion clarity and speed (Native GPU)."
        : "Основная модель: отличный баланс чёткости движения и скорости (Native GPU).",
      installed: true,
    },
    {
      code: "4262",
      name: "RIFE 4.26 Heavy",
      file: "rife_v4.26_heavy",
      note: en
        ? "Enhanced v0.33 Heavy model (16 channels): peak accuracy on complex anime pans."
        : "Усиленная модель v0.33 (16 каналов): максимум точности на сложных панорамах.",
      installed: true,
    },
    {
      code: "4221",
      name: "RIFE 4.22 Lite",
      file: "rife_v4.22_lite",
      note: en
        ? "Lightweight 4-block model: highest speed and lowest VRAM footprint (Native GPU)."
        : "Облегчённая модель (4 блока): максимальная скорость и минимум видеопамяти (Native GPU).",
      installed: true,
    },
  ];
}

function makeFallbackComponents(en: boolean): ComponentStatus[] {
  return [
    {
      id: "trt-runtime",
      name: "NVIDIA TensorRT + CUDA Runtime",
      purpose: en
        ? "Core TensorRT 11.4 and CUDA 13.4 runtime for NVIDIA RTX GPUs."
        : "Основная среда выполнения TensorRT 11.4 и CUDA 13.4 для видеокарт NVIDIA RTX.",
      version: "11.4.0.106",
      category: "tensorrt",
      recommended: true,
      state: "missing",
      checksum_state: "unchecked",
      download_bytes: 167_328_448,
      installed_bytes: 412_000_000,
      path: "data/runtime/trt-runtime",
      source_url: "https://github.com/the-database/animejanai-inference",
      sha256: "e90ecfce92ff35af",
      progress_pct: null,
      stage_label: null,
      error: null,
    },
    {
      id: "trt-sm89",
      name: "TensorRT Builder SM 8.9 (RTX 40)",
      purpose: en
        ? "Engine builder resources tailored for GeForce RTX 40 (Ada Lovelace) GPUs."
        : "Ресурсы компиляции движков для видеокарт серии GeForce RTX 40 (Ada Lovelace).",
      version: "11.4.0.106",
      category: "tensorrt",
      recommended: true,
      state: "missing",
      checksum_state: "unchecked",
      download_bytes: 151_608_988,
      installed_bytes: 345_000_000,
      path: "data/runtime/trt-sm89",
      source_url: "https://github.com/the-database/animejanai-inference",
      sha256: "0983741bb6fc64a7",
      progress_pct: null,
      stage_label: null,
      error: null,
    },
    {
      id: "trtrtx-runtime",
      name: "NVIDIA TensorRT-RTX Runtime",
      purpose: en
        ? "Optional lightweight TensorRT for RTX runtime with fast JIT graph compilation."
        : "Альтернативный облегчённый бэкенд TensorRT for RTX с быстрой JIT-компиляцией.",
      version: "1.7.1.116",
      category: "tensorrt",
      recommended: false,
      state: "missing",
      checksum_state: "unchecked",
      download_bytes: 64_238_886,
      installed_bytes: 148_000_000,
      path: "data/runtime/trtrtx-runtime",
      source_url: "https://github.com/the-database/animejanai-inference",
      sha256: "b2bcc091c399b0e3",
      progress_pct: null,
      stage_label: null,
      error: null,
    },
    {
      id: "extra-denoise-v3",
      name: en
        ? "IllustrationJaNai V3 Denoise (1× Cleanup & 2× ONNX)"
        : "IllustrationJaNai V3 Denoise (1× очистка и 2× апскейл)",
      purpose: en
        ? "Neural 1× compression/noise cleanup without changing resolution plus clean 2× anime art upscaling."
        : "Нейросетевая очистка JPEG/MPEG-блоков и шума без смены разрешения (1×) и мягкий 2× апскейл аниме-арта.",
      version: "V3.0.0 (1×/2× ONNX)",
      category: "models_extra",
      recommended: false,
      state: "missing",
      checksum_state: "unchecked",
      download_bytes: 72_377_257,
      installed_bytes: 95_000_000,
      path: "data/models/custom",
      source_url: "https://github.com/the-database/MangaJaNai",
      sha256: "86d393d5c55a7ac0df986cd42e79a0351ecf89b370752f79d4fd0a9cf3f2aa58",
      progress_pct: null,
      stage_label: null,
      error: null,
    },
    {
      id: "extra-illust-v3-fp16",
      name: en
        ? "IllustrationJaNai V3 FP16 (4× Anime Art & Wallpapers)"
        : "IllustrationJaNai V3 FP16 (4× иллюстрации и обои)",
      purpose: en
        ? "Direct 4× FP16 neural upscaling for anime illustrations, key visuals, and wallpapers."
        : "Прямой 4× апскейл аниме-иллюстраций, постеров, фонов и ключевых кадров в FP16.",
      version: "V3.0.0 FP16 (4× ONNX)",
      category: "models_extra",
      recommended: false,
      state: "missing",
      checksum_state: "unchecked",
      download_bytes: 112_554_037,
      installed_bytes: 150_000_000,
      path: "data/models/custom",
      source_url: "https://github.com/the-database/MangaJaNai",
      sha256: "bd7db0632b37b95b06410e99f95347980010b2ccc54730e2d68501f25bae898c",
      progress_pct: null,
      stage_label: null,
      error: null,
    },
    {
      id: "extra-illust-v3-detail",
      name: en
        ? "IllustrationJaNai V3 Detail (2× / 4× Fine Line Art)"
        : "IllustrationJaNai V3 Detail (2× / 4× тонкий контур)",
      purpose: en
        ? "Detail-preserving anime art and CG upscaling with crisp line edges."
        : "Апскейл иллюстраций и CG с максимальным сохранением тонкой штриховки и текстур.",
      version: "V3.0.0 Detail (ONNX)",
      category: "models_extra",
      recommended: false,
      state: "missing",
      checksum_state: "unchecked",
      download_bytes: 241_631_631,
      installed_bytes: 310_000_000,
      path: "data/models/custom",
      source_url: "https://github.com/the-database/MangaJaNai",
      sha256: "534dcbe8b24dfcc50dc7f1889ba37940f921bb36d313ef964b8dd0279884122a",
      progress_pct: null,
      stage_label: null,
      error: null,
    },
    {
      id: "extra-manga-v1-fp16",
      name: en
        ? "MangaJaNai V1 FP16 (2× / 4× Manga & Screentones)"
        : "MangaJaNai V1 FP16 (2× / 4× манга и скринтоны)",
      purpose: en
        ? "Dedicated 2×/4× FP16 model suite for black-and-white & color manga without screentone moire."
        : "Специализированный набор 2×/4× моделей для чёрно-белой и цветной манги без муара на скринтонах.",
      version: "V1.0.0 FP16 (2×/4×)",
      category: "models_extra",
      recommended: false,
      state: "missing",
      checksum_state: "unchecked",
      download_bytes: 421_712_283,
      installed_bytes: 540_000_000,
      path: "data/models/custom",
      source_url: "https://github.com/the-database/MangaJaNai",
      sha256: "2c3809d712e3e96d107e2a59802186c284fac49d91a211435c8c896432ba27ab",
      progress_pct: null,
      stage_label: null,
      error: null,
    },
  ];
}

function makeFallbackProfiles(en: boolean): Profile[] {
  const fast = structuredClone(DEFAULT_RENDER);
  fast.auto_model = false;
  fast.chain[0].model = "hd-performance";
  fast.encode.encoder = "hevc_nvenc";
  fast.encode.preset = "p5";
  fast.encode.quality = 19;

  const smooth = structuredClone(DEFAULT_RENDER);
  smooth.rife.enabled = true;
  smooth.rife.factor = 5;
  smooth.rife.factor_den = 2;
  smooth.rife.scene_detect_enhanced = true;

  const interpOnly = structuredClone(DEFAULT_RENDER);
  interpOnly.upscale_enabled = false;
  interpOnly.encode.encoder = "hevc_nvenc";
  interpOnly.encode.preset = "p5";
  interpOnly.encode.quality = 19;
  interpOnly.rife.enabled = true;
  interpOnly.rife.factor = 5;
  interpOnly.rife.factor_den = 2;
  interpOnly.rife.scene_detect_enhanced = true;

  return [
    {
      name: en ? "Anime 1080p to 4K (Balanced, x265 10-bit)" : "Аниме 1080p в 4K (баланс, x265 10 бит)",
      builtin: true,
      render: structuredClone(DEFAULT_RENDER),
    },
    {
      name: en ? "Fast GPU NVENC (HEVC 10-bit)" : "Быстрый GPU NVENC (HEVC 10 бит)",
      builtin: true,
      render: fast,
    },
    {
      name: en ? "Smooth 60 fps (RIFE ×2.5 from 23.976)" : "Плавные 60 кадр/с (RIFE ×2,5 из 23,976)",
      builtin: true,
      render: smooth,
    },
    {
      name: en
        ? "Interpolation Only 60 fps (RIFE 2.5x, no upscale)"
        : "Только интерполяция 60 к/с (RIFE ×2,5 без апскейла)",
      builtin: true,
      render: interpOnly,
    },
    {
      name: "AnimeJaNai HD V3.1 Quality ×2",
      builtin: true,
      render: { ...structuredClone(DEFAULT_RENDER), auto_model: false, chain: [{ ...DEFAULT_RENDER.chain[0], model: "hd-balanced" }] },
    },
  ];
}

function shouldAutoOpenTrtModal(comps: ComponentStatus[], settings: AppSettings): boolean {
  return !settings.trt_prompt_dismissed && comps.some(c => c.category === "core" && c.state !== "installed");
}

function readHashTab(): StudioTab {
  if (typeof window === "undefined") return "render";
  const h = window.location.hash.replace(/^#/, "");
  if (h === "queue" || h === "components" || h === "settings" || h === "guide" || h === "render") return h;
  return "render";
}

function applyHtmlLang(setting?: string, sysLang?: string) {
  if (typeof document !== "undefined") {
    document.documentElement.lang = resolveUiLanguage(setting, sysLang);
  }
}

interface StudioState {
  booting: boolean;
  bootError: string | null;
  activeTab: StudioTab;
  paths: PortablePaths | null;
  freeBytes: number | null;
  cacheBytes: number;
  hardware: Hardware;
  models: ModelInfo[];
  rifeModels: RifeInfo[];
  vsdrbaInstalled: boolean;
  trtEngines: TrtEngineEntry[];
  settings: AppSettings;
  systemLanguage: string;
  profiles: Profile[];

  media: MediaInfo[];
  excluded: ReadonlySet<string>;
  setExcluded: (paths: ReadonlySet<string>) => void;
  selectedIdx: number;
  probing: boolean;
  probeErrors: string[];
  pendingInputs: string[];

  render: RenderSettings;
  plans: FilePlanView[];
  quickPlan: FilePlanView | null;
  planning: boolean;
  wizardStep: number;
  setWizardStep: (step: number) => void;
  settingsPage: SettingsPageId;
  exportFocus: string | null;
  openSettingsPage: (page: SettingsPageId, field?: string) => void;
  enqueueError: string | null;
  skippedNotice: string | null;

  queue: QueueSnapshot;
  liveFrames: Record<string, LiveJobFrame>;
  components: ComponentStatus[];
  trtModalOpen: boolean;
  analytics: StudioAnalytics;
  explorerMenuEnabled: boolean;

  setTab: (tab: StudioTab) => void;
  setTrtModalOpen: (open: boolean) => void;
  clearSkippedNotice: () => void;
  loadRenderSettings: (next: RenderSettings) => void;
  setProfilesList: (profiles: Profile[]) => void;
  setModelsList: (models: ModelInfo[]) => void;
  setAnalytics: (analytics: StudioAnalytics) => void;
  setExplorerMenuEnabled: (enabled: boolean) => void;
  setTrtEngines: (engines: TrtEngineEntry[]) => void;
  init: () => Promise<void>;
  probePaths: (inputs: string[], append?: boolean) => Promise<void>;
  probeSequenceFolder: (folderPath: string, fps?: number) => Promise<void>;
  clearMedia: () => void;
  sortEpisodes: () => void;
  removeMediaAt: (idx: number) => void;
  setSelectedIdx: (idx: number) => void;
  updateRender: (patch: Partial<RenderSettings> | ((prev: RenderSettings) => RenderSettings), persist?: boolean) => void;
  settingsWriteError: string | null;
  resetRenderDefaults: () => void;
  replan: () => Promise<void>;
  enqueue: (startNow: boolean) => Promise<boolean>;
  enqueueCustom: (renderOverride: RenderSettings, mediaOverride: MediaInfo[], startNow: boolean, previewClip?: boolean, signatures?: string[]) => Promise<boolean>;
  trackApproval: TrackApproval | null;
  resolveTrackApproval: (accepted: boolean) => Promise<boolean>;
  toggleQueuePause: () => Promise<void>;
  refreshModels: () => Promise<void>;
  updateAppSettings: (next: AppSettings) => Promise<void>;
  saveProfile: (name: string) => Promise<void>;
  deleteProfile: (name: string) => Promise<void>;
  refreshComponents: () => Promise<void>;
  refreshHardware: () => Promise<void>;
  refreshStorageStats: () => Promise<void>;
  clearCaches: () => Promise<number>;
}

let eventsBound = false;
let planTimer: ReturnType<typeof setTimeout> | null = null;
let quickPlanTimer: ReturnType<typeof setTimeout> | null = null;
let planRequest = 0;
let quickPlanRequest = 0;
let fullPlanner: Promise<void> | null = null;

function planSelection() {
  const { media, render, selectedIdx, planning } = useStudioStore.getState();
  const request = ++quickPlanRequest;
  const selected = media[selectedIdx];
  if (!isTauriEnv() || !planning || media.length < 2 || !selected) return;
  void invoke<FilePlanView[]>("plan_render", { render, media: [selected] })
    .then(([quickPlan]) => {
      const current = useStudioStore.getState();
      if (request === quickPlanRequest && current.planning && current.media === media &&
          current.render === render && current.selectedIdx === selectedIdx) {
        useStudioStore.setState({ quickPlan: quickPlan ?? null });
      }
    }).catch(() => { /* The full plan still provides errors and launch status. */ });
}
let watchSaveTimer: ReturnType<typeof setTimeout> | null = null;
let settingsWrites: Promise<void> = Promise.resolve();

function writeSettings(settings: AppSettings): Promise<void> {
  const write = settingsWrites.then(() => invoke<void>("save_app_settings", { settings }));
  settingsWrites = write.catch(() => {});
  return write;
}

export function flushSettingsWrites(): Promise<void> {
  return settingsWrites;
}
let demoRunTimer: ReturnType<typeof setInterval> | null = null;
const initialSysLang = detectBrowserLanguage();
const initialIsEn = initialSysLang === "en";

function buildDemoLiveFrame(job: Job, frameNum: number, totalFrames: number, en: boolean): LiveJobFrame {
  const sw = job.media.video?.width ?? 1920;
  const sh = job.media.video?.height ?? 1080;
  const effChain = job.settings.upscale_enabled ? job.settings.chain : [];
  const calc = computeChainLocal(sw, sh, effChain, job.settings.final_size);
  const [rn, rd] = job.settings.rife.enabled
    ? reduceFraction(job.settings.rife.factor || 2, job.settings.rife.factor_den || 1)
    : [1, 1];
  const srcFpsNum = job.media.video?.fps_num ?? 24000;
  const srcFpsDen = job.media.video?.fps_den ?? 1001;
  const [outFpsNum, outFpsDen] = reduceFraction(srcFpsNum * rn, srcFpsDen * rd);
  const durMs = job.media.duration_ms ?? 1_420_000;
  const ptsMs = Math.min(durMs, Math.round((frameNum * 1000 * outFpsDen) / Math.max(1, outFpsNum)));
  const tStr = formatDurationMs(ptsMs, en);
  const phaseAngle = ((frameNum % 120) / 120) * Math.PI * 2;
  const orbitX = Math.round(480 + Math.cos(phaseAngle) * 110);
  const orbitY = Math.round(248 + Math.sin(phaseAngle) * 44);
  const modeTitle = !job.settings.upscale_enabled && job.settings.rife.enabled
    ? en
      ? `LIVE RIFE ${calc.final_w}×${calc.final_h} (1×) · Frame ${frameNum}`
      : `LIVE RIFE ${calc.final_w}×${calc.final_h} (1×) · Кадр ${frameNum}`
    : en
      ? `LIVE Neural ${calc.final_w}×${calc.final_h} · Frame ${frameNum}`
      : `LIVE Нейросеть ${calc.final_w}×${calc.final_h} · Кадр ${frameNum}`;

  const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="${calc.final_w}" height="${calc.final_h}" viewBox="0 0 960 540">
    <defs>
      <linearGradient id="lbg" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color="#171625"/>
        <stop offset="100%" stop-color="#2a1a2e"/>
      </linearGradient>
    </defs>
    <rect width="960" height="540" fill="url(#lbg)"/>
    <circle cx="480" cy="248" r="132" fill="none" stroke="#fff0c9" stroke-width="4.2"/>
    <path d="M325 382 L480 124 L635 382 Z" fill="none" stroke="#ff244a" stroke-width="4.8"/>
    <circle cx="${orbitX}" cy="${orbitY}" r="16" fill="#ff244a" stroke="#fff0c9" stroke-width="3"/>
    <text x="480" y="458" text-anchor="middle" fill="#ffffff" font-family="sans-serif" font-size="25" font-weight="700">${modeTitle}</text>
    <text x="480" y="492" text-anchor="middle" fill="#f4e6b2" font-family="sans-serif" font-size="19">${tStr}</text>
  </svg>`;

  return {
    job_id: job.id,
    stage: "encode",
    frame: frameNum,
    total: totalFrames,
    pts_ms: ptsMs,
    duration_ms: durMs,
    out_width: calc.final_w,
    out_height: calc.final_h,
    out_fps_num: outFpsNum,
    out_fps_den: outFpsDen,
    output: `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`,
  };
}

export const useStudioStore = create<StudioState>((set, get) => ({
  booting: true,
  bootError: null,
  activeTab: readHashTab(),
  paths: null,
  freeBytes: null,
  cacheBytes: 0,
  hardware: import.meta.env.PROD ? {gpus: [], encoders: [], error: null} : {
    gpus: [
      {
        index: 0,
        vendor: "nvidia",
        name: "NVIDIA GeForce RTX 4070 Laptop GPU",
        id: "9223372036854776064",
        default: true,
        integrated: false,
        compute_cap: "8.9",
        cuda_index: 0,
        trt_builder_pack: "trt-sm89",
      },
      {
        index: 1,
        vendor: "intel",
        name: "Intel(R) UHD Graphics",
        id: "9223372036854775810",
        default: false,
        integrated: true,
        compute_cap: null,
        cuda_index: null,
        trt_builder_pack: null,
      },
    ],
    encoders: [
      { name: "hevc_nvenc", family: "HEVC", vendor: "nvidia", hardware: true, bit8: true, bit10: true, yuv444: false },
      { name: "libx265", family: "HEVC", vendor: "cpu", hardware: false, bit8: true, bit10: true, yuv444: true },
      { name: "libsvtav1", family: "AV1", vendor: "cpu", hardware: false, bit8: true, bit10: true, yuv444: false },
      { name: "libx264", family: "H.264", vendor: "cpu", hardware: false, bit8: true, bit10: true, yuv444: true },
      { name: "prores_ks", family: "ProRes", vendor: "cpu", hardware: false, bit8: false, bit10: true, yuv444: true },
      { name: "dnxhd", family: "DNxHR", vendor: "cpu", hardware: false, bit8: true, bit10: true, yuv444: true },
      { name: "ffv1", family: "FFV1", vendor: "cpu", hardware: false, bit8: true, bit10: true, yuv444: true },
    ],
    error: null,
  },
  models: import.meta.env.DEV ? makeFallbackModels(initialIsEn) : [],
  rifeModels: import.meta.env.DEV ? makeFallbackRife(initialIsEn) : [],
  vsdrbaInstalled: false,
  trtEngines: [],
  settings: {
    language: "auto",
    queue_live_preview: true,
    backend: "auto",
    cuda_fallback: "auto",
    device: "auto",
    decoder: "auto",
    native_kernels: true,
    native_fp8: false,
    trt_prompt_dismissed: false,
    reduced_motion: "system",
    appearance: "graphite",
    render: structuredClone(DEFAULT_RENDER),
    recursive_scan: false,
    keep_logs_days: 30,
    post_queue_action: "none",
    minimize_to_tray: true,
    watch_folder_enabled: false,
    watch_folder_path: "",
    thermal_limit_enabled: false,
    deep_verify: false,
    thermal_limit_c: 75,
    lan_server_enabled: false,
    lan_server_port: 7842,
    schedule_enabled: false,
    schedule_start_hhmm: "01:00",
    webhook_enabled: false,
    telegram_bot_token: "",
    telegram_chat_id: "",
    discord_webhook_url: "",
    multi_gpu_mode: "off",
    game_autopause_enabled: false,
    game_process_list: "",
    custom_temp_dir: "",
    low_disk_guard_gb: 10,
    routing_rules_enabled: false,
    routing_rules: [],
    mpv_path: "",
  },
  systemLanguage: initialSysLang,
  profiles: import.meta.env.DEV ? makeFallbackProfiles(initialIsEn) : [],

  media: [],
  excluded: new Set(),
  setExcluded: excluded => set({excluded, enqueueError:null}),
  selectedIdx: 0,
  probing: false,
  probeErrors: [],
  pendingInputs: [],

  render: structuredClone(DEFAULT_RENDER),
  plans: [],
  quickPlan: null,
  planning: false,
  wizardStep: 0,
  setWizardStep: (wizardStep) => set({ wizardStep: Math.max(0, Math.min(2, wizardStep)) }),
  settingsPage: "general",
  exportFocus: null,
  settingsWriteError: null,
  openSettingsPage: (settingsPage, field) => {
    set({ settingsPage, exportFocus: field ?? null });
    get().setTab("settings");
  },
  enqueueError: null,
  trackApproval: null,
  skippedNotice: null,

  queue: { jobs: [], running: false, paused: false, stop_after_current: false },
  liveFrames: {},
  components: import.meta.env.DEV ? makeFallbackComponents(initialIsEn) : [],
  trtModalOpen: false,
  analytics: import.meta.env.PROD ? {
    total_jobs_completed: 0, total_frames_processed: 0, total_reused_frames: 0,
    total_media_seconds: 0, total_render_seconds: 0, total_output_bytes: 0, speedbook: [],
  } : {
    total_jobs_completed: 14,
    total_frames_processed: 476_644,
    total_reused_frames: 152_810,
    total_media_seconds: 19_880,
    total_render_seconds: 9_840,
    total_output_bytes: 18_420_000_000,
    speedbook: [
      {
        gpu_name: "NVIDIA GeForce RTX 4070 Laptop GPU",
        backend: "TensorRT",
        model_label: "HD V3.1 Balanced",
        res_label: "1080p → 2160p",
        rife_active: false,
        avg_fps: 48.4,
        samples: 10,
        updated_at: "2026-12-01 09:00",
      },
    ],
  },
  explorerMenuEnabled: false,

  setTab: (tab) => {
    if (typeof window !== "undefined" && window.location.hash !== `#${tab}`) {
      window.history.replaceState(null, "", `#${tab}`);
    }
    set({ activeTab: tab });
  },

  setTrtModalOpen: (open) => {
    set({ trtModalOpen: open });
  },

  clearSkippedNotice: () => set({ skippedNotice: null }),

  loadRenderSettings: (next) => {
    const normalized = normalizeRenderSettings(next, get().media, get().hardware.encoders);
    set((st) => ({
      render: normalized,
      settings: { ...st.settings, render: structuredClone(normalized) },
      enqueueError: null,
    }));
    get().setTab("render");
    void get().replan();
  },

  setProfilesList: (profiles) => {
    set({ profiles });
  },

  setModelsList: (models) => {
    set({ models });
    void get().replan();
  },

  setAnalytics: (analytics) => {
    set({ analytics });
  },

  setExplorerMenuEnabled: (enabled) => {
    set({ explorerMenuEnabled: enabled });
  },

  setTrtEngines: (engines) => {
    set({ trtEngines: engines });
  },

  init: async () => {
    if (typeof window !== "undefined") {
      window.addEventListener("hashchange", () => {
        set({ activeTab: readHashTab() });
      });
    }
    if (import.meta.env.DEV && !isTauriEnv()) {
      applyHtmlLang(get().settings.language, get().systemLanguage);
      const autoOpen = shouldAutoOpenTrtModal(
        get().components,
        get().settings,
      );
      set({ booting: false, trtModalOpen: autoOpen });
      return;
    }
    try {
      const payload = await invoke<BootstrapPayload>("bootstrap");
      if (!readPreference("aus.workspace")) {
        savePreference("aus.workspace", "Graphite");
      }
      const sysLang = payload.system_language ?? initialSysLang;
      document.documentElement.dataset.reducedMotion = payload.settings.reduced_motion;
      document.documentElement.dataset.appearance = payload.settings.appearance ?? "graphite";
      applyHtmlLang(payload.settings.language, sysLang);
      const autoOpen = !payload.paths.error && !payload.queue.running &&
        shouldAutoOpenTrtModal(payload.components, payload.settings);
      set({
        booting: false,
        bootError: payload.paths.error,
        paths: payload.paths,
        freeBytes: payload.free_bytes,
        cacheBytes: payload.cache_bytes,
        hardware: payload.hardware,
        models: payload.models,
        rifeModels: payload.rife_models,
        vsdrbaInstalled: payload.vsdrba_installed,
        trtEngines: payload.trt_engines ?? [],
        settings: payload.settings,
        systemLanguage: sysLang,
        render: structuredClone(payload.settings.render),
        profiles: payload.profiles,
        queue: payload.queue,
        components: payload.components,
        trtModalOpen: autoOpen,
        analytics: payload.analytics ?? get().analytics,
        explorerMenuEnabled: payload.explorer_menu_enabled ?? false,
      });

      if (!eventsBound) {
        eventsBound = true;
        await listen<QueueSnapshot>("queue-changed", (ev) => {
          set((st) => {
            const runningIds = new Set(
              ev.payload.jobs.filter((j) => j.status === "running").map((j) => j.id),
            );
            const nextLive: Record<string, LiveJobFrame> = {};
            for (const [k, v] of Object.entries(st.liveFrames)) {
              if (runningIds.has(k)) nextLive[k] = v;
            }
            return { queue: ev.payload, liveFrames: nextLive };
          });
        });
        await listen<LiveJobFrame>("job-live-frame", (ev) => {
          set((st) => ({
            liveFrames: { ...st.liveFrames, [ev.payload.job_id]: ev.payload },
          }));
        });
        await listen<{ id: string; progress: JobProgress | null }>("job-progress", (ev) => {
          set((st) => ({
            queue: {
              ...st.queue,
              jobs: st.queue.jobs.map((j) =>
                j.id === ev.payload.id ? { ...j, progress: ev.payload.progress } : j,
              ),
            },
          }));
        });
        await listen<ComponentStatus[]>("components-changed", (ev) => {
          const prevInstalled = get()
            .components.filter((c) => c.state === "installed")
            .map((c) => c.id)
            .sort()
            .join("|");
          const nextInstalled = ev.payload
            .filter((c) => c.state === "installed")
            .map((c) => c.id)
            .sort()
            .join("|");
          const vsOk = ev.payload.some((c) => c.id === "vsdrba" && c.state === "installed");
          set({ components: ev.payload, vsdrbaInstalled: vsOk });
          if (prevInstalled !== nextInstalled) {
            void get().refreshStorageStats();
            void get().replan();
          }
        });
        await listen<ModelInfo[]>("models-changed", (ev) => {
          set({ models: ev.payload });
          void get().replan();
        });
        await listen<RifeInfo[]>("rife-models-changed", (ev) => {
          set({ rifeModels: ev.payload });
          void get().replan();
        });
        await listen<Hardware>("hardware-changed", (ev) => {
          set({ hardware: ev.payload });
          void get().replan();
        });
        await listen<boolean>("vsdrba-changed", (ev) => {
          set({ vsdrbaInstalled: Boolean(ev.payload) });
          void get().replan();
        });
        await listen<StudioAnalytics>("analytics-changed", (ev) => {
          set({ analytics: ev.payload });
        });
        await listen<string>("lan-post-action", (ev) => {
          set((st) => ({
            settings: {
              ...st.settings,
              post_queue_action: ev.payload as AppSettings["post_queue_action"],
            },
          }));
        });
        await listen<{ count: number }>("batch-skipped", (ev) => {
          const en = resolveUiLanguage(get().settings.language, get().systemLanguage) === "en";
          set({
            skippedNotice: en
              ? `Skipped ${ev.payload.count} episode(s): upscaled output already exists on disk.`
              : `Пропущено серий (${ev.payload.count}): готовый файл уже есть на диске.`,
          });
        });
      }
      if (payload.startup_inputs && payload.startup_inputs.length > 0) {
        void get().probePaths(payload.startup_inputs, false);
      }
    } catch (e) {
      set({ booting: false, bootError: String(e) });
    }
  },

  probePaths: async (inputs, append = false) => {
    if (!inputs.length) return;
    if(isTauriEnv() && get().components.some(c=>c.id==="ffmpeg" && c.state!=="installed")){
      set(s=>({
        pendingInputs:append?[...s.pendingInputs,...inputs]:inputs,
        trtModalOpen:s.trtModalOpen || (!s.settings.trt_prompt_dismissed && !s.queue.running),
        probeErrors:[],probing:false,
      }));
      return;
    }
    if(get().pendingInputs.length)set({pendingInputs:[]});
    if (import.meta.env.DEV && !isTauriEnv()) {
      const demoMedia: MediaInfo = {
        path: inputs[0],
        file_name: "Frieren_EP01_1080p.mkv",
        container: "matroska,webm",
        size_bytes: 1_482_910_208,
        duration_ms: 1_420_000,
        start_ms: 0,
        video: {
          index: 0,
          codec: "hevc",
          profile: "Main 10",
          width: 1920,
          height: 1080,
          pix_fmt: "yuv420p10le",
          bit_depth: 10,
          fps_num: 24000,
          fps_den: 1001,
          avg_fps_num: 24000,
          avg_fps_den: 1001,
          vfr: false,
          interlaced: false,
          field_order: "progressive",
          frames: 34046,
          sar: "1:1",
          color_transfer: "bt709",
        },
        audio: [
          {
            index: 1,
            type_index: 0,
            codec: "flac",
            language: "jpn",
            title: "Japanese 2.0",
            default: true,
            forced: false,
            channels: 2,
            channel_layout: "stereo",
            sample_rate: 48000,
            bitmap: false,
            mp4_ok: true,
          },
        ],
        subtitles: [],
        attachments: 2,
        data_streams: 0,
        chapters: 4,
        season_episode: [1, 1],
        chapters_list: [
          { index: 0, start_sec: 0, end_sec: 89.9, title: "Intro / OP", role: "OP" },
          { index: 1, start_sec: 89.9, end_sec: 712.4, title: "Part A", role: null },
          { index: 2, start_sec: 712.4, end_sec: 1325.0, title: "Part B", role: null },
          { index: 3, start_sec: 1325.0, end_sec: 1420.0, title: "ED & Preview", role: "ED" },
        ],
      };
      set({ media: [demoMedia], excluded:new Set(), selectedIdx: 0, probing: false, probeErrors: [] });
      return;
    }
    set({ probing: true, probeErrors: [], enqueueError: null });
    try {
      const res = await invoke<{ media: MediaInfo[]; errors: string[] }>("probe_paths", {
        inputs,
        recursive: get().settings.recursive_scan,
      });
      const existing = append ? get().media : [];
      const seen = new Set(existing.map((m) => m.path.toLowerCase()));
      const merged = [...existing];
      for (const m of res.media) {
        const key=m.path.toLowerCase();
        if (seen.has(key)) continue;
        seen.add(key);
        merged.push(m);
      }

      const ordered=merged.length>1 && merged.every(m=>!m.is_image&&!m.is_sequence&&!m.is_cbz) ? episodeOrder(merged) : merged;
      set({
        media: ordered,
        excluded: append ? get().excluded : new Set(),
        selectedIdx: append ? Math.max(0,ordered.indexOf(existing[get().selectedIdx])) : 0,
        probing: false,
        probeErrors: res.errors,
      });
      await get().replan();
    } catch (e) {
      set({ probing: false, probeErrors: [String(e)] });
    }
  },

  probeSequenceFolder: async (folderPath, fps) => {
    const seqFps = Math.max(1, Math.round(fps ?? get().render.sequence_fps ?? 24));
    if (import.meta.env.DEV && !isTauriEnv()) {
      const demoSeq: MediaInfo = {
        path: folderPath,
        file_name: "Sakuga_Cut_042_seq (144 frames)",
        container: "image2",
        size_bytes: 280_000_000,
        duration_ms: 6000,
        start_ms: 0,
        is_sequence: true,
        sequence_pattern: `${folderPath}\\frame_%04d.png`,
        sequence_start: 1,
        video: {
          index: 0,
          codec: "png",
          profile: null,
          width: 1920,
          height: 1080,
          pix_fmt: "rgb24",
          bit_depth: 8,
          fps_num: seqFps,
          fps_den: 1,
          avg_fps_num: seqFps,
          avg_fps_den: 1,
          vfr: false,
          interlaced: false,
          field_order: "progressive",
          frames: 144,
          sar: "1:1",
          color_transfer: "bt709",
        },
        audio: [],
        subtitles: [],
        attachments: 0,
        data_streams: 0,
        chapters: 0,
      };
      set({ media: [demoSeq], excluded:new Set(), selectedIdx: 0, probing: false, probeErrors: [] });
      return;
    }
    set({ probing: true, probeErrors: [], enqueueError: null });
    try {
      const m = await invoke<MediaInfo>("probe_sequence_folder", {
        folderPath,
        fps: seqFps,
      });
      set({
        media: [m],
        excluded:new Set(),
        selectedIdx: 0,
        probing: false,
        probeErrors: [],
      });
      await get().replan();
    } catch (e) {
      set({ probing: false, probeErrors: [String(e)] });
    }
  },

  clearMedia: () => {
    if (isTauriEnv()) {
      void invoke("close_preview").catch(() => {});
    }
    set({ media: [], pendingInputs:[], excluded:new Set(), selectedIdx: 0, plans: [], quickPlan: null, planning: false, probeErrors: [], enqueueError: null });
  },

  sortEpisodes: () => {
    const {media,selectedIdx}=get();
    const sorted=episodeOrder(media);
    set({media:sorted,selectedIdx:Math.max(0,sorted.indexOf(media[selectedIdx])),plans:[],quickPlan:null});
    void get().replan();
  },

  removeMediaAt: (idx) => {
    const next = get().media.filter((_, i) => i !== idx);
    if (next.length === 0 && isTauriEnv()) {
      void invoke("close_preview").catch(() => {});
    }
    set({
      media: next,
      excluded:new Set(next.filter(m=>get().excluded.has(m.path)).map(m=>m.path)),
      selectedIdx: Math.max(0, Math.min(get().selectedIdx - Number(idx < get().selectedIdx), next.length - 1)),
    });
    void get().replan();
  },

  setSelectedIdx: (idx) => {
    if (get().selectedIdx === idx) return;
    set({ selectedIdx: idx, quickPlan: null });
    if (quickPlanTimer) clearTimeout(quickPlanTimer);
    quickPlanTimer = setTimeout(planSelection, 60);
  },

  updateRender: (patch, persist = false) => {
    const prev = get().render;
    const next = typeof patch === "function" ? patch(prev) : { ...prev, ...patch };
    set((st) => ({
      render: next,
      settings: { ...st.settings, render: structuredClone(next) },
      enqueueError: null,
      quickPlan: null,
      planning: isTauriEnv() && st.media.length > 0,
    }));
    if (planTimer) clearTimeout(planTimer);
    if (quickPlanTimer) clearTimeout(quickPlanTimer);
    const batch = get().media.length > 1;
    if (batch) quickPlanTimer = setTimeout(planSelection, 60);
    planTimer = setTimeout(() => void get().replan(), batch ? 450 : 90);
    if (isTauriEnv() && persist) {
      if (watchSaveTimer) clearTimeout(watchSaveTimer);
      set({ settingsWriteError: null });
      void writeSettings(get().settings).catch((error) => set({ settingsWriteError: String(error) }));
    } else if (isTauriEnv() && get().settings.watch_folder_enabled) {
      if (watchSaveTimer) clearTimeout(watchSaveTimer);
      watchSaveTimer = setTimeout(() => {
        void writeSettings(get().settings).catch(() => {});
      }, 450);
    }
  },

  resetRenderDefaults: () => {
    const hw = get().hardware;
    get().updateRender((current) => keepExportSettings(
      normalizeRenderSettings(DEFAULT_RENDER, get().media, hw.encoders), current,
    ));
  },

  replan: async () => {
    planRequest++;
    if (!get().media.length || !isTauriEnv()) {
      set({ plans: [], quickPlan: null, planning: false });
      return;
    }
    set({ planning: true });
    if (fullPlanner) return fullPlanner;
    fullPlanner = (async () => {
      let completed = 0;
      while (completed !== planRequest) {
        const { media, render } = get();
        completed = planRequest;
        if (!media.length) break;
        const plans = await invoke<FilePlanView[]>("plan_render", { render, media }).catch(() => []);
        const now = get();
        if (completed === planRequest && now.media === media && now.render === render) {
          set({ plans, quickPlan: null, planning: false });
        }
      }
    })().finally(() => { fullPlanner = null; });
    return fullPlanner;
  },

  enqueue: async (startNow) => {
    const { render, media } = get();
    return get().enqueueCustom(render, media, startNow);
  },

  enqueueCustom: async (render, media, startNow, previewClip = false, signatures) => {
    if (!media.length) return false;
    if (import.meta.env.DEV && !isTauriEnv()) {
      const en = resolveUiLanguage(get().settings.language, get().systemLanguage) === "en";
      const demoJobs: Job[] = media.map((m, idx) => {
        const sw = m.video?.width ?? 1920;
        const sh = m.video?.height ?? 1080;
        const effChain = render.upscale_enabled ? render.chain : [];
        const calc = computeChainLocal(sw, sh, effChain, render.final_size);
        const [rn, rd] = render.rife.enabled
          ? reduceFraction(render.rife.factor || 2, render.rife.factor_den || 1)
          : [1, 1];
        const totalFrames = Math.round(((m.video?.frames ?? 34046) * rn) / rd);
        const isFirstRun = startNow && idx === 0;
        const baseSummary =
          !render.upscale_enabled && sw === calc.final_w && sh === calc.final_h
            ? `${calc.final_w}×${calc.final_h} (1×)`
            : `${sw}×${sh} → ${calc.final_w}×${calc.final_h}`;
        const rifeSuffix = render.rife.enabled
          ? `, RIFE ×${rd === 1 ? rn : (rn / rd).toFixed(1)}`
          : "";
        const tfSuffix = render.temporal.enabled ? ", Temporal Fix" : "";
        const trimSuffix =
          render.trim_enabled && (render.trim_start_sec > 0 || render.trim_end_sec > 0)
            ? `, [${Math.round(render.trim_start_sec)}s..${render.trim_end_sec > 0 ? `${Math.round(render.trim_end_sec)}s` : "end"}]`
            : "";
        const stageLabel = !render.upscale_enabled && render.rife.enabled
          ? en
            ? "Frame interpolation & encoding"
            : "Интерполяция кадров и кодирование"
          : en
            ? "Neural upscaling & encoding"
            : "Нейросетевая обработка и кодирование";

        return {
          id: `demo-job-${Date.now()}-${idx}`,
          input: m.path,
          file_name: m.file_name,
          output: m.path.replace(
            /\.[^.]+$/,
            !render.upscale_enabled && render.rife.enabled
              ? ` [${calc.final_h}p 60fps].${render.container}`
              : ` [${calc.final_h}p].${render.container}`,
          ),
          created_at: new Date().toISOString(),
          started_at: isFirstRun ? new Date().toISOString() : null,
          finished_at: null,
          status: isFirstRun ? "running" : "queued",
          settings: structuredClone(render),
          media: m,
          summary: `${baseSummary}${rifeSuffix}${tfSuffix}${trimSuffix}`,
          backend: "TensorRT",
          progress: isFirstRun
            ? {
                stage: "encode",
                stage_label: stageLabel,
                pct: 34.2,
                frame: Math.round(totalFrames * 0.342),
                total: totalFrames,
                fps: !render.upscale_enabled ? 98.6 : 48.4,
                eta_secs: !render.upscale_enabled ? 560 : 460,
                elapsed_secs: 184,
              }
            : null,
          error: null,
          note: null,
          log_path: null,
          output_size: null,
          native_status: isFirstRun ? (en ? "Native GPU kernels" : "Native GPU-ядра") : null,
          reused_frames: null,
          damage_spots: 0,
          paused: false,
        };
      });

      const firstRunning = demoJobs.find((j) => j.status === "running") ?? null;
      set((st) => ({
        queue: {
          ...st.queue,
          running: startNow || st.queue.running,
          paused: false,
          jobs: [...st.queue.jobs, ...demoJobs],
        },
        liveFrames: firstRunning
          ? {
              ...st.liveFrames,
              [firstRunning.id]: buildDemoLiveFrame(
                firstRunning,
                firstRunning.progress?.frame ?? 1200,
                firstRunning.progress?.total ?? 34046,
                en,
              ),
            }
          : st.liveFrames,
      }));

      if (firstRunning) {
        if (demoRunTimer) clearInterval(demoRunTimer);
        demoRunTimer = setInterval(() => {
          const st = get();
          if (st.queue.paused) return;
          const curJob = st.queue.jobs.find((j) => j.id === firstRunning.id && j.status === "running");
          if (!curJob || !curJob.progress) {
            if (demoRunTimer) {
              clearInterval(demoRunTimer);
              demoRunTimer = null;
            }
            return;
          }
          const curEn = resolveUiLanguage(st.settings.language, st.systemLanguage) === "en";
          const step = !curJob.settings.upscale_enabled ? 96 : 48;
          const nextFrame = Math.min(curJob.progress.total, curJob.progress.frame + step);
          const nextPct = Math.min(99.4, (nextFrame / Math.max(1, curJob.progress.total)) * 100);
          const updatedProg: JobProgress = {
            ...curJob.progress,
            frame: nextFrame,
            pct: nextPct,
            elapsed_secs: curJob.progress.elapsed_secs + 1,
            eta_secs: Math.max(1, (curJob.progress.total - nextFrame) / (curJob.progress.fps || 60)),
          };
          const updatedLive = buildDemoLiveFrame(curJob, nextFrame, curJob.progress.total, curEn);
          set((prev) => ({
            queue: {
              ...prev.queue,
              jobs: prev.queue.jobs.map((j) =>
                j.id === curJob.id ? { ...j, progress: updatedProg } : j,
              ),
            },
            liveFrames: { ...prev.liveFrames, [curJob.id]: updatedLive },
          }));
        }, 1100);
      }

      if (startNow) {
        get().setTab("queue");
      }
      return true;
    }
    set({ enqueueError: null });
    try {
      const result = await invoke<EnqueueOutcome>("enqueue_jobs", {
        render,
        media,
        startNow,
        previewClip,
        signatures: signatures ?? (!previewClip && render===get().render && media===get().media ? get().plans.map(p=>p.signature) : null),
      });
      if (result.status === "approval_required") {
        set({ trackApproval: { token: result.token, files: result.files, startNow } });
        return false;
      }
      // The worker can emit a newer queue before the command reply arrives.
      if (startNow) {
        get().setTab("queue");
      }
      return true;
    } catch (e) {
      set({ enqueueError: String(e) });
      return false;
    }
  },

  resolveTrackApproval: async (accepted) => {
    const approval = get().trackApproval;
    if (!approval) return false;
    set({ trackApproval: null });
    try {
      const queue = await invoke<QueueSnapshot | null>("resolve_track_approval", {
        token: approval.token,
        accepted,
      });
      if (!queue) return false;
      if (approval.startNow) get().setTab("queue");
      return true;
    } catch (e) {
      set({ enqueueError: String(e) });
      return false;
    }
  },

  toggleQueuePause: async () => {
    if (import.meta.env.DEV && !isTauriEnv()) {
      set((st) => {
        const nextPaused = !st.queue.paused;
        return {
          queue: {
            ...st.queue,
            paused: nextPaused,
            jobs: st.queue.jobs.map((j) =>
              j.status === "running" ? { ...j, paused: nextPaused } : j,
            ),
          },
        };
      });
      return;
    }
    await invoke("queue_toggle_pause");
  },

  refreshModels: async () => {
    if (!isTauriEnv()) return;
    const models = await invoke<ModelInfo[]>("refresh_models");
    set({ models });
    await get().replan();
  },

  updateAppSettings: async (next) => {
    const merged: AppSettings = {
      ...next,
      render: structuredClone(get().render),
    };
    const prevLang = resolveUiLanguage(get().settings.language, get().systemLanguage);
    const nextLang = resolveUiLanguage(merged.language, get().systemLanguage);
    document.documentElement.dataset.reducedMotion = merged.reduced_motion;
    document.documentElement.dataset.appearance = merged.appearance;
    applyHtmlLang(merged.language, get().systemLanguage);
    set({ settings: merged });

    if (import.meta.env.DEV && !isTauriEnv()) {
      if (prevLang !== nextLang) {
        const en = nextLang === "en";
        const customProfiles = get().profiles.filter((p) => !p.builtin);
        set({
          models: makeFallbackModels(en),
          rifeModels: makeFallbackRife(en),
          components: makeFallbackComponents(en),
          profiles: [...makeFallbackProfiles(en), ...customProfiles],
        });
      }
      return;
    }

    await writeSettings(merged);
    if (prevLang !== nextLang) {
      try {
        const payload = await invoke<BootstrapPayload>("bootstrap");
        set({
          models: payload.models,
          rifeModels: payload.rife_models,
          profiles: payload.profiles,
          components: payload.components,
        });
      } catch {
        /* ignore */
      }
    }
    await get().replan();
  },

  saveProfile: async (name) => {
    const trimmed = name.trim();
    if (!trimmed) return;
    if (import.meta.env.DEV && !isTauriEnv()) {
      const existing = get().profiles.filter(
        (p) => p.builtin || p.name.toLowerCase() !== trimmed.toLowerCase(),
      );
      set({
        profiles: [
          ...existing,
          { name: trimmed, builtin: false, render: structuredClone(get().render) },
        ],
      });
      return;
    }
    const profiles = await invoke<Profile[]>("save_profile", { name: trimmed, render: get().render });
    set({ profiles });
  },

  deleteProfile: async (name) => {
    if (import.meta.env.DEV && !isTauriEnv()) {
      set({
        profiles: get().profiles.filter((p) => p.builtin || p.name.toLowerCase() !== name.toLowerCase()),
      });
      return;
    }
    const profiles = await invoke<Profile[]>("delete_profile", { name });
    set({ profiles });
  },

  refreshComponents: async () => {
    if (!isTauriEnv()) return;
    const components = await invoke<ComponentStatus[]>("get_components");
    const vsOk = components.some((c) => c.id === "vsdrba" && c.state === "installed");
    set({ components, vsdrbaInstalled: vsOk });
  },

  refreshHardware: async () => {
    if (!isTauriEnv()) return;
    const hardware = await invoke<Hardware>("refresh_hardware");
    set({ hardware });
    await get().replan();
  },

  refreshStorageStats: async () => {
    if (!isTauriEnv()) return;
    try {
      const stats = await invoke<{ cache_bytes: number; free_bytes: number | null }>(
        "get_storage_stats",
      );
      set({ cacheBytes: stats.cache_bytes, freeBytes: stats.free_bytes });
    } catch {
      /* ignore */
    }
  },

  clearCaches: async () => {
    if (!isTauriEnv()) return 0;
    const freed = await invoke<number>("clear_caches");
    await get().refreshStorageStats();
    return freed;
  },
}));
