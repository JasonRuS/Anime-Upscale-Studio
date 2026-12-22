//! Component manager: status, SHA-256 checksum verification, disk space guard,
//! resumable HTTP downloads with retry, safe ZIP/7z extraction (zip-slip safe),
//! and portable `aji-runtime.json` generation with relative paths.

use crate::hw::Hardware;
use crate::portable::{atomic_write, PortablePaths};
use crate::proc::{self, KillJob};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

const FILES_JSON: &str = include_str!("../resources/files.json");
const PACKS_JSON: &str = include_str!("../resources/packs-windows-x64.json");
const ENGINE_KEYS: &[&str] = &[
    "engine/aji_encode.exe", "engine/aji.dll", "engine/aji_cuda.dll", "engine/aji_dml.dll", "engine/aji_trt.dll",
    "engine/aji_trtrtx.dll", "engine/aji_vk.dll", "engine/onnxruntime.dll", "engine/DirectML.dll",
];

#[derive(Debug, Clone, Deserialize)]
struct FileHashEntry {
    sha256: String,
    bytes: u64,
}

#[derive(Debug, Clone, Deserialize)]
struct PacksIndex {
    packs: Vec<PackEntry>,
}

#[derive(Debug, Clone, Deserialize)]
struct PackEntry {
    name: String,
    version: String,
    kind: String,
    #[serde(default)]
    sm: Option<String>,
    asset: String,
    url: String,
    sha256: String,
    bytes: u64,
    installed_bytes: u64,
    files: Vec<PackFile>,
}

#[derive(Debug, Clone, Deserialize)]
struct PackFile {
    path: String,
    sha256: String,
    #[serde(default)]
    #[allow(dead_code)]
    bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ComponentStatus {
    pub id: String,
    pub name: String,
    pub purpose: String,
    pub version: String,
    pub category: String, // "core" | "tensorrt" | "optional"
    pub recommended: bool,
    pub state: String, // "installed" | "missing" | "partial" | "busy" | "error"
    pub can_remove: bool,
    pub checksum_state: String, // "unchecked" | "verified" | "mismatch"
    pub download_bytes: u64,
    pub installed_bytes: u64,
    pub path: String,
    pub source_url: String,
    pub sha256: String,
    pub progress_pct: Option<f64>,
    pub stage_label: Option<String>,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct ComponentManager {
    pub(crate) removal_gate: Mutex<()>,
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
    verified: Mutex<HashMap<String, Result<(), String>>>,
    progress: Mutex<HashMap<String, (Option<f64>, String)>>,
    errors: Mutex<HashMap<String, String>>,
}

impl ComponentManager {
    pub fn engine_busy(&self) -> bool {self.active.lock().unwrap().contains_key("engine")}
    pub fn has_active(&self) -> bool {
        !self.active.lock().unwrap().is_empty()
    }
}

struct ArchiveSpec {
    asset: &'static str,
    url: &'static str,
    sha256: &'static str,
    bytes: u64,
    kind: ExtractKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExtractKind {
    AjiZip,
    AjiTrtRtxZip,
    Dml7z,
    Ffmpeg7z,
    ModelsZip,
    Rife7z,
    CustomOnnxFlat,
    Cugan2x,
    AnimeJaNaiCompact,
    SingleOnnx,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ExtraManifestFile {
    name: String,
    sha256: String,
}

struct ExtraModelSpec {
    id: &'static str,
    version: &'static str,
    name_ru: &'static str,
    name_en: &'static str,
    purpose_ru: &'static str,
    purpose_en: &'static str,
    asset: &'static str,
    url: &'static str,
    sha256: &'static str,
    bytes: u64,
    installed_bytes: u64,
    kind: ExtractKind,
}

const EXTRA_MODELS: &[ExtraModelSpec] = &[
    ExtraModelSpec {
        id: "extra-animejanai-compact",
        version: "AnimeJaNai HD V3 (2× ONNX)",
        name_ru: "AnimeJaNai UltraCompact и SuperUltraCompact ×2",
        name_en: "AnimeJaNai UltraCompact and SuperUltraCompact ×2",
        purpose_ru: "Две лёгкие модели для апскейла HD-аниме. Оригинальные веса AnimeJaNai HD V3, CC BY-NC-SA 4.0.",
        purpose_en: "Two lightweight HD anime upscalers. Original AnimeJaNai HD V3 weights, CC BY-NC-SA 4.0.",
        asset: "2x_AnimeJaNai_HD_V3_ModelsOnly.zip",
        url: "https://github.com/the-database/mpv-AnimeJaNai/releases/download/3.0.0/2x_AnimeJaNai_HD_V3_ModelsOnly.zip",
        sha256: "50eefb2b657a19934f33ca002ab8f701b5c960566bd54b23f658bdeb19d7788f",
        bytes: 24_674_026,
        installed_bytes: 1_408_249,
        kind: ExtractKind::AnimeJaNaiCompact,
    },
    ExtraModelSpec {
        id: "extra-real-cugan-2x",
        version: "Real-CUGAN V2 (2× FP32)",
        name_ru: "Real-CUGAN ×2 для аниме",
        name_en: "Real-CUGAN 2× for anime",
        purpose_ru: "Консервативная версия и версия с мягким шумоподавлением. ONNX-пакет vs-mlrt. Проверено на DirectML.",
        purpose_en: "Conservative and light-denoise variants. ONNX pack by vs-mlrt. Tested on DirectML.",
        asset: "cugan_v2.7z",
        url: "https://github.com/AmusementClub/vs-mlrt/releases/download/model-20211209/cugan_v2.7z",
        sha256: "1bd3f8bce70956c9c2963cc42cd8383fa9e91e596a6520236324ec1c54638836",
        bytes: 53_776_727,
        installed_bytes: 10_297_118,
        kind: ExtractKind::Cugan2x,
    },
    ExtraModelSpec {
        id: "extra-realesrgan-anime-6b",
        version: "Real-ESRGAN v0.2.2.4 (4× FP32)",
        name_ru: "Real-ESRGAN Anime 6B ×4",
        name_en: "Real-ESRGAN Anime 6B ×4",
        purpose_ru: "RRDBNet на официальных весах Anime 6B для рисованного аниме и иллюстраций. При ×4 из 540p получается 2160p. BSD 3-Clause.",
        purpose_en: "RRDBNet using the official Anime 6B weights for drawn anime and illustrations. At 4×, 540p becomes 2160p. BSD 3-Clause.",
        asset: "4x_RealESRGAN_Anime_6B_fp32.onnx",
        url: "https://huggingface.co/skillsafe-ai/realesrgan-x4plus-anime-6b/resolve/c001be50fae1c7a2bae8b2b4dec5e6fcbdbcca96/model.onnx",
        sha256: "9a029dae374b2cd4c3eb2dbbed857e22e6d785687c767aa12828e7356b9fb378",
        bytes: 17_939_975,
        installed_bytes: 17_939_975,
        kind: ExtractKind::SingleOnnx,
    },
    ExtraModelSpec {
        id: "extra-denoise-v3",
        version: "V3.0.0 (1×/2× ONNX)",
        name_ru: "IllustrationJaNai V3 Denoise (1× очистка и 2× апскейл)",
        name_en: "IllustrationJaNai V3 Denoise (1× Cleanup & 2× ONNX)",
        purpose_ru: "Нейросетевая очистка JPEG/MPEG-блоков и шума без смены разрешения (1×) и мягкий 2× апскейл аниме-арта.",
        purpose_en: "Neural 1× compression/noise cleanup without changing resolution plus clean 2× anime art upscaling.",
        asset: "IllustrationJaNai_V3denoise_onnx.zip",
        url: "https://github.com/the-database/MangaJaNai/releases/download/3.0.0/IllustrationJaNai_V3denoise_onnx.zip",
        sha256: "86d393d5c55a7ac0df986cd42e79a0351ecf89b370752f79d4fd0a9cf3f2aa58",
        bytes: 72_377_257,
        installed_bytes: 95_000_000,
        kind: ExtractKind::CustomOnnxFlat,
    },
    ExtraModelSpec {
        id: "extra-illust-v3-fp16",
        version: "V3.0.0 FP16 (4× ONNX)",
        name_ru: "IllustrationJaNai V3 FP16 (4× иллюстрации и обои)",
        name_en: "IllustrationJaNai V3 FP16 (4× Anime Art & Wallpapers)",
        purpose_ru: "Прямой 4× апскейл аниме-иллюстраций, постеров, фонов и ключевых кадров в FP16.",
        purpose_en: "Direct 4× FP16 neural upscaling for anime illustrations, key visuals, and wallpapers.",
        asset: "IllustrationJaNai_V3_ONNX_fp16.7z",
        url: "https://github.com/the-database/MangaJaNai/releases/download/3.0.0/IllustrationJaNai_V3_ONNX_fp16.7z",
        sha256: "bd7db0632b37b95b06410e99f95347980010b2ccc54730e2d68501f25bae898c",
        bytes: 112_554_037,
        installed_bytes: 150_000_000,
        kind: ExtractKind::CustomOnnxFlat,
    },
    ExtraModelSpec {
        id: "extra-illust-v3-detail",
        version: "V3.0.0 Detail (2×/4×)",
        name_ru: "IllustrationJaNai V3 Detail (2× / 4× чёткий контур)",
        name_en: "IllustrationJaNai V3 Detail (2× / 4× Crisp Linework)",
        purpose_ru: "Модели повышенной чёткости текстур и тонкой штриховки (2× и 4×) в data/models/custom.",
        purpose_en: "High-definition texture and fine linework models (2× and 4×) installed into data/models/custom.",
        asset: "IllustrationJaNai_V3detail_onnx.zip",
        url: "https://github.com/the-database/MangaJaNai/releases/download/3.0.0/IllustrationJaNai_V3detail_onnx.zip",
        sha256: "839277aca3b3a0ed1e2ea972331622354ef31d214a563f68e08ae42e1067c53c",
        bytes: 139_136_442,
        installed_bytes: 185_000_000,
        kind: ExtractKind::CustomOnnxFlat,
    },
    ExtraModelSpec {
        id: "extra-manga-v1-fp16",
        version: "V1.0.0 FP16 (2×/4×)",
        name_ru: "MangaJaNai V1 FP16 (2× / 4× манга и скринтоны)",
        name_en: "MangaJaNai V1 FP16 (2× / 4× Manga & Screentones)",
        purpose_ru: "Специализированный набор 2×/4× моделей для чёрно-белой и цветной манги без муара на скринтонах.",
        purpose_en: "Dedicated 2×/4× FP16 model suite for black-and-white & color manga without screentone moire.",
        asset: "MangaJaNai_V1_ONNX_fp16.7z",
        url: "https://github.com/the-database/MangaJaNai/releases/download/1.0.0/MangaJaNai_V1_ONNX_fp16.7z",
        sha256: "2c3809d712e3e96d107e2a59802186c284fac49d91a211435c8c896432ba27ab",
        bytes: 421_712_283,
        installed_bytes: 540_000_000,
        kind: ExtractKind::CustomOnnxFlat,
    },
];

const ENGINE_ARCHIVES: &[ArchiveSpec] = &[
    ArchiveSpec {
        asset: "aji-0.35.1-windows-x64.zip",
        url: "https://github.com/the-database/animejanai-inference/releases/download/v0.35.1/aji-windows-x64.zip",
        sha256: "e113f45eb0d651941aa2c949f06954613dcc0a948227951467b9d54a8d47fed7",
        bytes: 58_482_592,
        kind: ExtractKind::AjiZip,
    },
    ArchiveSpec {
        asset: "aji-0.35.1-trtrtx-backend-windows-x64.zip",
        url: "https://github.com/the-database/animejanai-inference/releases/download/v0.35.1/aji-trtrtx-backend-windows-x64.zip",
        sha256: "80a10d96b797981bfe3d2d71358a68e7841139e2f76756a32246a78c20f76c3e",
        bytes: 24_617_241,
        kind: ExtractKind::AjiTrtRtxZip,
    },
    ArchiveSpec {
        asset: "dml-runtime-windows-x64.7z",
        url: "https://github.com/the-database/animejanai-inference/releases/download/runtime-2/dml-runtime-windows-x64.7z",
        sha256: "c53692042bdaca616044834b87f9c126634f0e397c12dc7b4c0709917de1e3d4",
        bytes: 13_056_557,
        kind: ExtractKind::Dml7z,
    },
];

const FFMPEG_ARCHIVE: ArchiveSpec = ArchiveSpec {
    asset: "ffmpeg-9.1-full_build-shared.7z",
    url: "https://github.com/GyanD/codexffmpeg/releases/download/9.1/ffmpeg-9.1-full_build-shared.7z",
    sha256: "6bc6f09cd4379ed914489728044c1e0115861a9d47f7a1c07d71b8bec02708d7",
    bytes: 62_725_208,
    kind: ExtractKind::Ffmpeg7z,
};

const MODELS_ARCHIVE: ArchiveSpec = ArchiveSpec {
    asset: "videojanai-windows-x64.zip",
    url: "https://github.com/the-database/VideoJaNai/releases/download/2.14.3/videojanai-windows-x64.zip",
    sha256: "0ef66b706f1a4865c69790d372cb9f6ecc7a392a236ddcd8e50ef2b058380858",
    bytes: 204_039_863,
    kind: ExtractKind::ModelsZip,
};

const RIFE_ARCHIVE: ArchiveSpec = ArchiveSpec {
    asset: "rife-fp16-2.7z",
    url: "https://github.com/the-database/animejanai-inference/releases/download/models-rife-fp16-2/rife-fp16-2.7z",
    sha256: "85fa8aa7408f82636f53a3179998e021708746ff85c7468ae11a0d3157af1451",
    bytes: 322_128_549,
    kind: ExtractKind::Rife7z,
};

fn ref_files() -> BTreeMap<String, FileHashEntry> {
    serde_json::from_str(FILES_JSON.trim_start_matches('\u{feff}')).unwrap_or_default()
}

fn complete_file(path: &Path, expected: &FileHashEntry) -> bool {
    path.metadata().is_ok_and(|m| m.is_file() && m.len() == expected.bytes)
}

// The engine and the shared FFmpeg runtime are installed separately in Light.
// Check the local files even on a restart between packages or after removal.
pub fn require_runtime(aji: &Path, en: bool) -> Result<(), String> {
    let dir = aji.parent().ok_or("Invalid engine directory")?;
    let files = ref_files();
    if files.is_empty() { return Err("Missing runtime manifest".into()); }
    for (key, entry) in files {
        let Some(name) = key.strip_prefix("engine/") else { continue };
        if !complete_file(&dir.join(name), &entry) {
            let package = if ENGINE_KEYS.contains(&key.as_str()) { "AnimeJaNai" } else { "FFmpeg" };
            return Err(if en {
                format!("Missing or incomplete {name}. Install or repair {package} in Components.")
            } else {
                format!("Файл {name} отсутствует или загружен не полностью. Установите или восстановите {package} в разделе «Компоненты».")
            });
        }
    }
    Ok(())
}

fn packs_index() -> PacksIndex {
    serde_json::from_str(PACKS_JSON.trim_start_matches('\u{feff}')).unwrap_or(PacksIndex { packs: vec![] })
}

/// Write `data/components/engine/aji-runtime.json` with relative paths so that
/// moving the portable folder to another drive/folder never breaks TensorRT.
pub fn sync_aji_runtime_json(paths: &PortablePaths) {
    if !paths.engine.is_dir() {
        return;
    }
    let trt_present = paths.pack_dir("trt-runtime").join("nvinfer_11.dll").is_file();
    let rtx_present = paths.pack_dir("trtrtx-runtime").is_dir()
        && fs::read_dir(paths.pack_dir("trtrtx-runtime"))
            .map(|mut d| d.next().is_some())
            .unwrap_or(false);

    let mut builders = Vec::new();
    for sm in [
        "trt-sm75",
        "trt-sm80",
        "trt-sm86",
        "trt-sm89",
        "trt-sm90",
        "trt-sm100",
        "trt-sm120",
        "trt-ptx",
    ] {
        let dir = paths.pack_dir(sm);
        if dir.is_dir()
            && fs::read_dir(&dir)
                .map(|mut d| d.next().is_some())
                .unwrap_or(false)
        {
            builders.push(format!("../../runtime/{sm}"));
        }
    }

    let json_path = paths.aji_runtime_json();
    if !trt_present && !rtx_present && builders.is_empty() {
        let _ = fs::remove_file(json_path);
        return;
    }

    let mut map = serde_json::Map::new();
    map.insert("format".into(), serde_json::json!(1));
    if trt_present {
        map.insert("trt".into(), serde_json::json!("../../runtime/trt-runtime"));
    }
    if !builders.is_empty() {
        map.insert("trt_builder".into(), serde_json::json!(builders));
    }
    if rtx_present {
        map.insert("trtrtx".into(), serde_json::json!("../../runtime/trtrtx-runtime"));
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(&serde_json::Value::Object(map)) {
        let _ = atomic_write(&json_path, &bytes);
    }
}

pub fn list(paths: &PortablePaths, hw: &Hardware, mgr: &ComponentManager, en: bool) -> Vec<ComponentStatus> {
    sync_aji_runtime_json(paths);
    let rf = ref_files();
    let packs = packs_index();

    let nvidia_sm: Option<&'static str> = hw
        .gpus
        .iter()
        .find(|g| g.vendor == "nvidia")
        .and_then(|g| g.compute_cap.as_deref())
        .map(crate::hw::sm_pack);

    let mut out = Vec::new();

    // 1. Engine (aji + DirectML + Vulkan + ORT)
    let engine_inst_bytes: u64 = ENGINE_KEYS.iter().filter_map(|k| rf.get(*k)).map(|e| e.bytes).sum();
    let engine_present = ENGINE_KEYS
        .iter()
        .filter(|k| rf.get(**k).is_some_and(|e| complete_file(&paths.engine.join(k.trim_start_matches("engine/")), e)))
        .count();
    out.push(make_status(
        "engine",
        if en {
            "AnimeJaNai Engine v0.35.1 (CUDA + Vulkan + DirectML)"
        } else {
            "Движок AnimeJaNai v0.35.1 (CUDA + Vulkan + DirectML)"
        },
        if en {
            "Neural pipeline with native GPU kernels (-42% VRAM, FP8 on RTX 40/50, 2.7x TemporalFix), held-frame reuse, and TensorRT / Vulkan / DirectML backends."
        } else {
            "Нейросетевой конвейер с нативными GPU-ядрами (−42% VRAM, FP8 на RTX 40/50, 2,7× TemporalFix), пропуском дублей и бэкендами TensorRT / Vulkan / DirectML."
        },
        "v0.35.1 + ORT 1.24.4",
        "core",
        true,
        state_from_counts(engine_present, ENGINE_KEYS.len()),
        ENGINE_ARCHIVES.iter().map(|a| a.bytes).sum(),
        engine_inst_bytes,
        &paths.engine,
        ENGINE_ARCHIVES[0].url,
        ENGINE_ARCHIVES[0].sha256,
        mgr,
    ));

    // 2. FFmpeg & FFprobe 9.1
    let ff_keys: Vec<&String> = rf
        .keys()
        .filter(|k| k.starts_with("engine/") && !ENGINE_KEYS.contains(&k.as_str()))
        .collect();
    let ff_inst_bytes: u64 = ff_keys.iter().filter_map(|k| rf.get(*k)).map(|e| e.bytes).sum();
    let ff_present = ff_keys
        .iter()
        .filter(|k| rf.get(k.as_str()).is_some_and(|e| complete_file(&paths.engine.join(k.trim_start_matches("engine/")), e)))
        .count();
    out.push(make_status(
        "ffmpeg",
        if en { "FFmpeg & FFprobe (shared)" } else { "FFmpeg и FFprobe (shared)" },
        if en {
            "Video stream probing, lossless stream remuxing, and shared media runtime libraries."
        } else {
            "Анализ видеодорожек, точный ремукс выбранных дорожек и общие медиабиблиотеки движка."
        },
        "9.1 (gyan GPL)",
        "core",
        true,
        state_from_counts(ff_present, ff_keys.len()),
        FFMPEG_ARCHIVE.bytes,
        ff_inst_bytes,
        &paths.engine,
        FFMPEG_ARCHIVE.url,
        FFMPEG_ARCHIVE.sha256,
        mgr,
    ));

    // Both setup and Components use this order. Install shared DLLs first.
    out.swap(0, 1);

    // 3. Models AnimeJaNai + Temporal Fix
    let model_keys: Vec<&String> = rf.keys().filter(|k| k.starts_with("models/")).collect();
    let model_inst_bytes: u64 = model_keys.iter().filter_map(|k| rf.get(*k)).map(|e| e.bytes).sum();
    let model_present = model_keys
        .iter()
        .filter(|k| rf.get(k.as_str()).is_some_and(|e| complete_file(&paths.models.join(k.trim_start_matches("models/")), e)))
        .count();
    out.push(make_status(
        "models",
        if en {
            "AnimeJaNai V3.1 / SD V1β34 + Temporal Fix Models"
        } else {
            "Модели AnimeJaNai V3.1 / SD V1β34 + Temporal Fix"
        },
        if en {
            "Five 2x neural upscaling models for HD & SD anime plus three temporal anti-flicker models."
        } else {
            "Пять нейросетевых моделей 2× для HD и SD аниме и три модели подавления мерцания."
        },
        "HD V3.1 / SD V1β34",
        "core",
        true,
        state_from_counts(model_present, model_keys.len()),
        MODELS_ARCHIVE.bytes,
        model_inst_bytes,
        &paths.models,
        MODELS_ARCHIVE.url,
        MODELS_ARCHIVE.sha256,
        mgr,
    ));

    // 4. RIFE 4.26, 4.26 Heavy & 4.22 Lite
    let rife_keys = [
        "rife/rife_v4.26.onnx",
        "rife/rife_v4.26_heavy.onnx",
        "rife/rife_v4.22_lite.onnx",
    ];
    let rife_inst_bytes: u64 = rife_keys.iter().filter_map(|k| rf.get(*k)).map(|e| e.bytes).sum();
    let rife_present = rife_keys
        .iter()
        .filter(|k| rf.get(**k).is_some_and(|e| complete_file(&paths.rife_models.join(k.trim_start_matches("rife/")), e)))
        .count();
    out.push(make_status(
        "rife",
        if en {
            "RIFE 4.26, 4.26 Heavy & 4.22 Lite Interpolation Models"
        } else {
            "Модели интерполяции RIFE 4.26, 4.26 Heavy и 4.22 Lite"
        },
        if en {
            "Official FP16 optical-flow RIFE models supported by Native GPU Kernels for smooth 60fps anime motion."
        } else {
            "Официальные fp16-модели RIFE с поддержкой нативных GPU-ядер для плавных 60 кадр/с без размытия контуров."
        },
        "4.26 / Heavy / 4.22 Lite (fp16)",
        "core",
        true,
        state_from_counts(rife_present, rife_keys.len()),
        RIFE_ARCHIVE.bytes,
        rife_inst_bytes,
        &paths.rife_models,
        RIFE_ARCHIVE.url,
        RIFE_ARCHIVE.sha256,
        mgr,
    ));

    // 5. TensorRT packs from official index
    let trt_order = [
        ("trt-runtime", "NVIDIA TensorRT + CUDA Runtime", "Среда TensorRT 11.4 и CUDA 13.4 для выбранного бэкенда TensorRT.", "TensorRT 11.4 and CUDA 13.4 runtime for the TensorRT backend."),
        ("trt-sm75", "TensorRT Builder SM 7.5 (RTX 20 / GTX 16)", "Ресурсы компиляции движков для архитектуры Turing.", "Engine builder resources for NVIDIA Turing GPUs."),
        ("trt-sm80", "TensorRT Builder SM 8.0 (A100 / A30)", "Ресурсы компиляции движков для Ampere GA100.", "Engine builder resources for Ampere GA100 GPUs."),
        ("trt-sm86", "TensorRT Builder SM 8.6 (RTX 30)", "Ресурсы компиляции движков для видеокарт серии GeForce RTX 30.", "Engine builder resources for GeForce RTX 30 series GPUs."),
        ("trt-sm89", "TensorRT Builder SM 8.9 (RTX 40)", "Ресурсы компиляции движков для видеокарт серии GeForce RTX 40 (Ada Lovelace).", "Engine builder resources for GeForce RTX 40 (Ada Lovelace) GPUs."),
        ("trt-sm90", "TensorRT Builder SM 9.0 (H100)", "Ресурсы компиляции движков для архитектуры Hopper.", "Engine builder resources for NVIDIA Hopper GPUs."),
        ("trt-sm100", "TensorRT Builder SM 10.0 (B100/B200)", "Ресурсы компиляции движков для серверных карт Blackwell.", "Engine builder resources for Blackwell datacenter GPUs."),
        ("trt-sm120", "TensorRT Builder SM 12.0 (RTX 50)", "Ресурсы компиляции движков для видеокарт серии GeForce RTX 50.", "Engine builder resources for GeForce RTX 50 series GPUs."),
        ("trt-ptx", "TensorRT Builder PTX (Universal Fallback)", "JIT-ресурсы для нестандартных вычислительных архитектур NVIDIA.", "Universal PTX JIT compiler fallback for older or custom compute capabilities."),
        ("trtrtx-runtime", "NVIDIA TensorRT-RTX Runtime", "Альтернативный облегчённый бэкенд TensorRT for RTX с быстрой JIT-компиляцией.", "Alternative lightweight TensorRT for RTX runtime with fast JIT graph compilation."),
    ];

    for (pack_id, title, purpose_ru, purpose_en) in trt_order {
        let Some(p) = packs.packs.iter().find(|x| x.name == pack_id) else { continue };
        let dir = paths.pack_dir(pack_id);
        let present = p.files.iter().filter(|f| dir.join(&f.path).is_file()).count();
        let rec = (pack_id == "trt-runtime" && nvidia_sm.is_some()) || nvidia_sm == Some(pack_id);
        let _ = (&p.kind, &p.sm, &p.asset);
        out.push(make_status(
            pack_id,
            if pack_id == "trt-ptx" && !en { "TensorRT Builder PTX (универсальный резерв)" } else { title },
            if en { purpose_en } else { purpose_ru },
            &p.version,
            "tensorrt",
            rec,
            state_from_counts(present, p.files.len()),
            p.bytes,
            p.installed_bytes,
            &dir,
            &p.url,
            &p.sha256,
            mgr,
        ));
    }

    // 6. Optional VS-DRBA portable environment
    let vsdrba_state = if crate::vsdrba::is_installed(paths) {
        "installed"
    } else if paths.vsdrba.exists()
        && fs::read_dir(&paths.vsdrba).map(|mut d| d.next().is_some()).unwrap_or(false)
    {
        "partial"
    } else {
        "missing"
    };
    out.push(make_status(
        "vsdrba",
        if en {
            "VS-DRBA Runtime (VapourSynth + PyTorch CUDA)"
        } else {
            "Окружение VS-DRBA (VapourSynth + PyTorch CUDA)"
        },
        if en {
            "Optional distance-aware RIFE interpolation via portable Python 3.12.10 + VapourSynth R82 + PyTorch CUDA."
        } else {
            "Опциональная интерполяция Distance-aware RIFE через портативный Python 3.12.10 + VapourSynth R82 + PyTorch CUDA."
        },
        "vsdrba 1.0.2 + VS R82",
        "optional",
        false,
        vsdrba_state,
        2_850_000_000,
        4_600_000_000,
        &paths.vsdrba,
        "https://github.com/routineLife1/VS-DRBA",
        "official-pypi-wheels",
        mgr,
    ));

    // 7. Curated Extra ONNX Model Showcase (extracted into data/models/custom)
    let custom_dir = paths.models.join("custom");
    for ex in EXTRA_MODELS {
        let manifest_path = custom_dir.join(format!(".{}.manifest.json", ex.id));
        let disk_state = if let Ok(raw) = fs::read_to_string(&manifest_path) {
            let entries: Vec<ExtraManifestFile> = serde_json::from_str(&raw).unwrap_or_default();
            if entries.is_empty() {
                "missing"
            } else {
                let present = entries.iter().filter(|f| custom_dir.join(&f.name).is_file()).count();
                state_from_counts(present, entries.len())
            }
        } else {
            "missing"
        };
        out.push(make_status(
            ex.id,
            if en { ex.name_en } else { ex.name_ru },
            if en { ex.purpose_en } else { ex.purpose_ru },
            ex.version,
            "models_extra",
            false,
            disk_state,
            ex.bytes,
            ex.installed_bytes,
            &custom_dir,
            ex.url,
            ex.sha256,
            mgr,
        ));
    }

    out
}

fn state_from_counts(present: usize, total: usize) -> &'static str {
    if total > 0 && present == total {
        "installed"
    } else if present > 0 {
        "partial"
    } else {
        "missing"
    }
}

#[allow(clippy::too_many_arguments)]
fn make_status(
    id: &str,
    name: &str,
    purpose: &str,
    version: &str,
    category: &str,
    recommended: bool,
    disk_state: &str,
    download_bytes: u64,
    installed_bytes: u64,
    path: &Path,
    source_url: &str,
    sha256: &str,
    mgr: &ComponentManager,
) -> ComponentStatus {
    let busy = mgr.active.lock().unwrap().contains_key(id);
    let prog = mgr.progress.lock().unwrap().get(id).cloned();
    let err = mgr.errors.lock().unwrap().get(id).cloned();
    let ver = mgr.verified.lock().unwrap().get(id).cloned();

    let checksum_state = match &ver {
        Some(Ok(())) => "verified",
        Some(Err(_)) => "mismatch",
        None => "unchecked",
    };
    let state = if busy {
        "busy"
    } else if matches!(ver, Some(Err(_))) || (err.is_some() && disk_state != "installed") {
        "error"
    } else {
        disk_state
    };
    let error_msg = err.or_else(|| match ver {
        Some(Err(e)) => Some(e),
        _ => None,
    });

    ComponentStatus {
        id: id.into(),
        name: name.into(),
        purpose: purpose.into(),
        version: version.into(),
        category: category.into(),
        recommended,
        state: state.into(),
        can_remove: matches!(disk_state, "installed" | "partial"),
        checksum_state: checksum_state.into(),
        download_bytes,
        installed_bytes,
        path: path.to_string_lossy().into_owned(),
        source_url: source_url.into(),
        sha256: sha256.into(),
        progress_pct: prog.as_ref().and_then(|p| p.0),
        stage_label: prog.map(|p| p.1),
        error: error_msg,
    }
}

fn emit_components(app: &AppHandle) {
    let paths = app.state::<PortablePaths>();
    let mgr = app.state::<ComponentManager>();
    let hw = app
        .state::<crate::jobs::Queue>()
        .hw
        .lock()
        .unwrap()
        .clone()
        .unwrap_or_default();
    let app_settings = crate::settings::load(&paths);
    let en = crate::settings::is_english(&app_settings.language);
    let _ = app.emit("components-changed", list(&paths, &hw, &mgr, en));
}

fn set_prog(app: &AppHandle, id: &str, pct: Option<f64>, label: impl Into<String>) {
    let mgr = app.state::<ComponentManager>();
    mgr.progress.lock().unwrap().insert(id.to_string(), (pct, label.into()));
    emit_components(app);
}

/// Verify SHA-256 checksums of all installed files belonging to component `id`.
pub async fn verify_component(app: AppHandle, id: String) -> Result<String, String> {
    let paths = app.state::<PortablePaths>().inner().clone();
    let en = crate::settings::is_english(&crate::settings::load(&paths).language);
    {
        let mgr = app.state::<ComponentManager>();
        let mut active = mgr.active.lock().unwrap();
        if active.contains_key(&id) {
            return Err(if en { "An operation on this component is already in progress." }
                else { "Операция с этим компонентом уже выполняется." }.into());
        }
        active.insert(id.clone(), Arc::new(AtomicBool::new(false)));
        mgr.errors.lock().unwrap().remove(&id);
    }
    set_prog(
        &app,
        &id,
        None,
        if en { "Verifying SHA-256 checksums…" } else { "Проверка контрольных сумм SHA-256…" },
    );
    let id_cl = id.clone();
    let res = tokio::task::spawn_blocking(move || verify_component_blocking(&paths, &id_cl, en))
        .await
        .unwrap_or_else(|e| Err(e.to_string()));

    {
        let mgr = app.state::<ComponentManager>();
        mgr.active.lock().unwrap().remove(&id);
        mgr.progress.lock().unwrap().remove(&id);
        mgr.verified
            .lock()
            .unwrap()
            .insert(id.clone(), res.as_ref().map(|_| ()).map_err(Clone::clone));
    }
    emit_components(&app);
    res
}

fn core_component_files(paths: &PortablePaths, id: &str) -> Vec<(PathBuf, String)> {
    ref_files().into_iter().filter_map(|(key, entry)| {
        let (prefix, dir) = match id {
            "engine" if ENGINE_KEYS.contains(&key.as_str()) => ("engine/", &paths.engine),
            "ffmpeg" if !ENGINE_KEYS.contains(&key.as_str()) => ("engine/", &paths.engine),
            "models" => ("models/", &paths.models),
            "rife" => ("rife/", &paths.rife_models),
            _ => return None,
        };
        Some((dir.join(key.strip_prefix(prefix)?), entry.sha256))
    }).collect()
}

fn verify_component_blocking(paths: &PortablePaths, id: &str, en: bool) -> Result<String, String> {
    if id == "vsdrba" {
        return crate::vsdrba::verify(paths, en);
    }
    let packs = packs_index();

    let mut targets: Vec<(PathBuf, String)> = Vec::new();
    match id {
        "engine" | "ffmpeg" | "models" | "rife" => targets = core_component_files(paths, id),
        extra_id if EXTRA_MODELS.iter().any(|x| x.id == extra_id) => {
            let custom_dir = paths.models.join("custom");
            let manifest_path = custom_dir.join(format!(".{extra_id}.manifest.json"));
            let raw = fs::read_to_string(&manifest_path).map_err(|_| {
                if en {
                    "Extra model manifest not found; reinstall the pack.".to_string()
                } else {
                    "Манифест дополнительного пакета не найден; переустановите пакет.".to_string()
                }
            })?;
            let entries: Vec<ExtraManifestFile> = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            for f in entries {
                let path = custom_model_path(&custom_dir, &f.name)?;
                checked_component_path(&paths.data, &path)?;
                targets.push((path, f.sha256));
            }
        }
        pack_id => {
            let p = packs
                .packs
                .iter()
                .find(|x| x.name == pack_id)
                .ok_or_else(|| {
                    if en {
                        format!("Unknown component: {pack_id}")
                    } else {
                        format!("Неизвестный компонент: {pack_id}")
                    }
                })?;
            let dir = paths.pack_dir(pack_id);
            for f in &p.files {
                targets.push((dir.join(&f.path), f.sha256.clone()));
            }
        }
    }

    if targets.is_empty() {
        return Err(if en { "Empty component manifest. Reinstall the package." }
            else { "Список файлов пуст. Переустановите пакет." }.into());
    }
    for (path, expected) in &targets {
        if !path.is_file() {
            return Err(if en {
                format!("Missing file {}", path.display())
            } else {
                format!("Отсутствует файл {}", path.display())
            });
        }
        let actual = sha256_file(path)?;
        if !actual.eq_ignore_ascii_case(expected) {
            let fname = path.file_name().unwrap_or_default().to_string_lossy();
            return Err(if en {
                format!("SHA-256 mismatch for {}: got {}, expected {}", fname, &actual[..12], &expected[..12])
            } else {
                format!("Несовпадение SHA-256 для {}: получен {}, ожидался {}", fname, &actual[..12], &expected[..12])
            });
        }
    }
    Ok(if en {
        format!("Verified {} files: all SHA-256 checksums match.", targets.len())
    } else {
        format!("Проверено файлов: {}, все контрольные суммы совпадают.", targets.len())
    })
}

fn checked_component_path(root: &Path, path: &Path) -> Result<Option<fs::Metadata>, String> {
    let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
    let mut current = root.to_path_buf();
    let mut metadata = fs::symlink_metadata(root).map_err(|e| e.to_string())?;
    for part in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(Component::Normal(name)) = part {
            current.push(name);
            metadata = match fs::symlink_metadata(&current) {
                Ok(metadata) => metadata,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(format!("{}: {e}", current.display())),
            };
        } else if part.is_some() {
            return Err(format!("Invalid component path: {}", path.display()));
        }
        #[cfg(windows)]
        let reparse = {
            use std::os::windows::fs::MetadataExt;
            metadata.file_attributes() & 0x400 != 0
        };
        #[cfg(not(windows))]
        let reparse = metadata.file_type().is_symlink();
        if reparse {
            return Err(format!("Symbolic link or junction: {}", current.display()));
        }
    }
    Ok(Some(metadata))
}

fn extra_manifest_files(paths: &PortablePaths, manifest: &Path) -> Result<Vec<PathBuf>, String> {
    if checked_component_path(&paths.data, manifest)?.is_none() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(manifest).map_err(|e| format!("{}: {e}", manifest.display()))?;
    let files: Vec<ExtraManifestFile> = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let custom = paths.models.join("custom");
    files.into_iter().map(|file| custom_model_path(&custom, &file.name)).collect()
}

fn custom_model_path(custom: &Path, file: &str) -> Result<PathBuf, String> {
    let name = safe_rel_path(file)?;
    if name.components().count() != 1
        || !name.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("onnx"))
    {
        return Err(format!("Invalid model filename: {file}"));
    }
    Ok(custom.join(name))
}

/// Move the installed files out of the live layout before freeing their disk space.
fn detach_component(paths: &PortablePaths, id: &str, en: bool) -> Result<Option<PathBuf>, String> {
    let (files, directory) = match id {
        "engine" | "ffmpeg" | "models" | "rife" => {
            let mut files: Vec<_> = core_component_files(paths, id).into_iter().map(|(path, _)| path).collect();
            match id {
                "engine" => files.push(paths.engine.join("DirectML_LICENSE.txt")),
                "ffmpeg" => files.push(paths.engine.join("ffmpeg_LICENSE.txt")),
                _ => {}
            }
            (files, false)
        }
        "vsdrba" => (vec![paths.vsdrba.clone()], true),
        extra if EXTRA_MODELS.iter().any(|entry| entry.id == extra) => {
            let custom = paths.models.join("custom");
            let manifest = custom.join(format!(".{extra}.manifest.json"));
            let mut files = extra_manifest_files(paths, &manifest)?;
            for other in EXTRA_MODELS.iter().filter(|entry| entry.id != extra) {
                let shared = extra_manifest_files(paths, &custom.join(format!(".{}.manifest.json", other.id)))?;
                files.retain(|file| !shared.iter().any(|shared| file.as_os_str().eq_ignore_ascii_case(shared.as_os_str())));
            }
            files.push(manifest);
            (files, false)
        }
        pack if packs_index().packs.iter().any(|entry| entry.name == pack) => (vec![paths.pack_dir(pack)], true),
        _ => return Err(if en { format!("Unknown component: {id}") } else { format!("Неизвестный компонент: {id}") }),
    };

    let mut present = Vec::<PathBuf>::new();
    for path in files {
        if let Some(metadata) = checked_component_path(&paths.data, &path)? {
            if (directory && !metadata.is_dir()) || (!directory && !metadata.is_file()) {
                return Err(format!("Unexpected file type: {}", path.display()));
            }
            if !present.iter().any(|entry| entry.as_os_str().eq_ignore_ascii_case(path.as_os_str())) {
                present.push(path);
            }
        }
    }
    if present.is_empty() {
        return Ok(None);
    }
    let staging = paths.data.join(format!(".uninstall-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&staging).map_err(|e| format!("{}: {e}", staging.display()))?;
    for (index, path) in present.iter().enumerate() {
        if let Err(error) = fs::rename(path, staging.join(index.to_string())) {
            for (previous, original) in present[..index].iter().enumerate().rev() {
                fs::rename(staging.join(previous.to_string()), original)
                    .map_err(|restore| format!("{}: {error}. {}: {restore}", path.display(), staging.display()))?;
            }
            let _ = fs::remove_dir(&staging);
            return Err(format!("{}: {error}", path.display()));
        }
    }
    Ok(Some(staging))
}

pub async fn remove_component(app: AppHandle, id: String) -> Result<(), String> {
    let paths = app.state::<PortablePaths>().inner().clone();
    let en = crate::settings::is_english(&crate::settings::load(&paths).language);
    let preview = app.state::<crate::preview::PreviewState>();
    let _preview_guard = preview.op_lock.lock().await;
    preview.cancel();
    *preview.session.lock().unwrap() = None;
    let worker_app = app.clone();
    let res = tokio::task::spawn_blocking(move || {
        let mgr = worker_app.state::<ComponentManager>();
        let queue = worker_app.state::<crate::jobs::Queue>();
        let hardware_changed = id == "engine" || id == "ffmpeg" || id.starts_with("trt");
        let staging = {
            let _gate = mgr.removal_gate.lock().unwrap();
            let active = mgr.active.lock().unwrap();
            if !active.is_empty() || queue.snapshot().running {
                return Err(if en { "Wait for rendering and component operations to finish before removing a component." }
                    else { "Дождитесь окончания рендера и операций с компонентами перед удалением." }.into());
            }
            let staging = detach_component(&paths, &id, en)?;
            sync_aji_runtime_json(&paths);
            let mut verified = mgr.verified.lock().unwrap();
            verified.remove(&id);
            mgr.errors.lock().unwrap().remove(&id);
            if hardware_changed {
                *queue.hw.lock().unwrap() = None;
            }
            staging
        };
        let cleanup = staging.map_or(Ok(()), |path| fs::remove_dir_all(&path)
            .map_err(|e| format!("{}: {e}", path.display())));
        if hardware_changed {
            let hw = crate::hw::detect(&paths.aji_exe(), en);
            *queue.hw.lock().unwrap() = Some(hw.clone());
            let _ = worker_app.emit("hardware-changed", &hw);
        }
        if id == "models" || id.starts_with("extra-") {
            let _ = worker_app.emit("models-changed", crate::models::catalog(&paths.models, en));
        }
        if id == "rife" {
            let _ = worker_app.emit("rife-models-changed", crate::models::rife(&paths.rife_models, en));
        }
        cleanup
    }).await.unwrap_or_else(|e| Err(e.to_string()));
    emit_components(&app);
    res
}

pub fn cancel_install(app: &AppHandle, id: &str) {
    let mgr = app.state::<ComponentManager>();
    let guard = mgr.active.lock().unwrap();
    if let Some(flag) = guard.get(id) {
        flag.store(true, Ordering::SeqCst);
    }
}

pub async fn install_component(app: AppHandle, id: String) -> Result<(), String> {
    let en = crate::settings::is_english(&crate::settings::load(&app.state::<PortablePaths>()).language);
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mgr = app.state::<ComponentManager>();
        let _gate = mgr.removal_gate.lock().unwrap();
        let mut act = mgr.active.lock().unwrap();
        if (id=="engine" && (!act.is_empty() || app.state::<crate::jobs::Queue>().is_running()))
            || act.contains_key("engine") || act.contains_key(&id) {
            return Err(if en {
                "Component installation is already in progress.".into()
            } else {
                "Компонент уже устанавливается.".into()
            });
        }
        act.insert(id.clone(), cancel.clone());
        mgr.errors.lock().unwrap().remove(&id);
        mgr.verified.lock().unwrap().remove(&id);
    }
    set_prog(
        &app,
        &id,
        Some(0.0),
        if en { "Preparing download…" } else { "Подготовка к загрузке…" },
    );

    let res = do_install(&app, &id, &cancel, en).await;

    {
        let mgr = app.state::<ComponentManager>();
        mgr.active.lock().unwrap().remove(&id);
        mgr.progress.lock().unwrap().remove(&id);
        match &res {
            Ok(()) => {
                mgr.verified.lock().unwrap().insert(id.clone(), Ok(()));
                // Refresh hardware probe if engine or TensorRT changed
                let paths = app.state::<PortablePaths>().inner().clone();
                sync_aji_runtime_json(&paths);
                if id == "engine" || id == "ffmpeg" || id.starts_with("trt") {
                    let aji = paths.aji_exe();
                    let hw = tokio::task::spawn_blocking(move || crate::hw::detect(&aji, en))
                        .await
                        .unwrap_or_default();
                    let _ = app.emit("hardware-changed", &hw);
                    *app.state::<crate::jobs::Queue>().hw.lock().unwrap() = Some(hw);
                }
                if id == "models" || id.starts_with("extra-") {
                    let _ = app.emit("models-changed", crate::models::catalog(&paths.models, en));
                }
                if id == "rife" {
                    let _ = app.emit("rife-models-changed", crate::models::rife(&paths.rife_models, en));
                }
            }
            Err(e) if e == "cancelled" => {}
            Err(e) => {
                mgr.errors.lock().unwrap().insert(id.clone(), e.clone());
            }
        }
    }
    emit_components(&app);
    res.map_err(|e| {
        if e == "cancelled" {
            if en { "Installation cancelled.".into() } else { "Установка отменена.".into() }
        } else {
            e
        }
    })
}

struct EngineStage(PathBuf);
impl Drop for EngineStage {
    fn drop(&mut self) {let _ = fs::remove_dir_all(&self.0);}
}

fn commit_engine(stage: &Path, target: &Path) -> Result<(),String> {
    let files=ref_files();
    for &key in ENGINE_KEYS {
        let path=stage.join(key.trim_start_matches("engine/"));
        let entry=files.get(key).ok_or("Missing engine manifest")?;
        if !complete_file(&path,entry) || !sha256_file(&path)?.eq_ignore_ascii_case(&entry.sha256) {
            return Err(format!("Invalid engine file: {key}"));
        }
    }
    fs::create_dir_all(target).map_err(|e|e.to_string())?;
    let backup=target.with_file_name(format!("engine-backup-{}",uuid::Uuid::new_v4()));
    fs::create_dir(&backup).map_err(|e|e.to_string())?;
    let mut changed=Vec::new();
    let result=(||->Result<(),String>{
        for item in fs::read_dir(stage).map_err(|e|e.to_string())? {
            let item=item.map_err(|e|e.to_string())?;
            if !item.file_type().map_err(|e|e.to_string())?.is_file(){return Err("Unexpected engine directory".into());}
            let dst=target.join(item.file_name());
            let old=backup.join(item.file_name());
            if dst.exists() {
                if !dst.is_file(){return Err("Engine file conflict".into());}
                fs::rename(&dst,&old).map_err(|e|format!("{}: {e}",dst.display()))?;
            }
            changed.push((dst.clone(),old));
            fs::rename(item.path(),dst).map_err(|e|e.to_string())?;
        }
        Ok(())
    })();
    if let Err(error)=result {
        let mut failed=false;
        for (dst,old) in changed.iter().rev(){
            if dst.exists() && fs::remove_file(dst).is_err(){failed=true;continue;}
            if old.exists() && fs::rename(old,dst).is_err(){failed=true;}
        }
        if failed { return Err(format!("{error}; backup: {}",backup.display())); }
        let _=fs::remove_dir(&backup);
        return Err(error);
    }
    let _=fs::remove_dir_all(backup);
    Ok(())
}

#[tauri::command]
pub async fn update_managed_engine(app:AppHandle)->Result<bool,String>{
    let paths=app.state::<PortablePaths>().inner().clone();
    if !paths.aji_exe().is_file() {return Ok(false);}
    let exe = paths.aji_exe();
    let hash = tokio::task::spawn_blocking(move || sha256_file(&exe)).await.map_err(|e| e.to_string())??;
    let known=paths.engine.join(".studio-engine.version");
    let version=ENGINE_ARCHIVES[0].url.split_once("/download/v").and_then(|(_,v)|v.split('/').next())
        .and_then(|v|semver::Version::parse(v).ok()).ok_or("Invalid engine version")?;
    let expected=ref_files().get("engine/aji_encode.exe").ok_or("Missing manifest")?.sha256.clone();
    if hash.eq_ignore_ascii_case(&expected) {
        let check = paths.clone();
        if tokio::task::spawn_blocking(move || verify_component_blocking(&check,"engine",true)).await.map_err(|e| e.to_string())?.is_ok() {
            atomic_write(&known,format!("{version} {hash}").as_bytes())?;
        } else {return Err("Incomplete engine. Run repair.".into());}
        return Ok(false);
    }
    // Never replace an unrelated external engine or an unrecognised custom build.
    let managed=fs::read_to_string(&known).unwrap_or_default();
    let prior=managed.split_once(' ').filter(|(_,digest)| *digest==hash)
        .and_then(|(v,_)|semver::Version::parse(v).ok());
    if prior.as_ref().is_some_and(|v|v>=&version){return Ok(false);}
    if prior.is_none() && !["5e1ef8cf596e5ed8b4818d37d1c871097a5dc1a8d805e0bac9af80bfc755260f",
        "86cbe7d3b794ef5e206bb0e31268c6e3152b2b5ce2f6ebfd92e6b738d3294a5f"].contains(&hash.as_str()){
        return Err("Unknown engine build. Use manual repair.".into());
    }
    install_component(app.clone(),"engine".into()).await?;
    atomic_write(&known,format!("{version} {}",expected.to_ascii_lowercase()).as_bytes())?;
    Ok(true)
}

async fn do_install(app: &AppHandle, id: &str, cancel: &Arc<AtomicBool>, en: bool) -> Result<(), String> {
    let paths = app.state::<PortablePaths>().inner().clone();
    if id == "vsdrba" {
        return install_vsdrba(app, &paths, cancel, en).await;
    }

    let stage_engine = paths.temp.join(format!("engine-update-{}", uuid::Uuid::new_v4()));
    let _cleanup = EngineStage(stage_engine.clone());
    let packs = packs_index();
    let specs: Vec<(String, String, String, u64, u64, PathBuf, Option<ExtractKind>)> = match id {
        "engine" => ENGINE_ARCHIVES
            .iter()
            .map(|a| {
                (
                    a.asset.to_string(),
                    a.url.to_string(),
                    a.sha256.to_string(),
                    a.bytes,
                    198_000_000,
                    stage_engine.clone(),
                    Some(a.kind),
                )
            })
            .collect(),
        "ffmpeg" => vec![(
            FFMPEG_ARCHIVE.asset.into(),
            FFMPEG_ARCHIVE.url.into(),
            FFMPEG_ARCHIVE.sha256.into(),
            FFMPEG_ARCHIVE.bytes,
            260_000_000,
            paths.engine.clone(),
            Some(FFMPEG_ARCHIVE.kind),
        )],
        "models" => vec![(
            MODELS_ARCHIVE.asset.into(),
            MODELS_ARCHIVE.url.into(),
            MODELS_ARCHIVE.sha256.into(),
            MODELS_ARCHIVE.bytes,
            12_000_000,
            paths.models.clone(),
            Some(MODELS_ARCHIVE.kind),
        )],
        "rife" => vec![(
            RIFE_ARCHIVE.asset.into(),
            RIFE_ARCHIVE.url.into(),
            RIFE_ARCHIVE.sha256.into(),
            RIFE_ARCHIVE.bytes,
            30_000_000,
            paths.rife_models.clone(),
            Some(RIFE_ARCHIVE.kind),
        )],
        extra_id if EXTRA_MODELS.iter().any(|x| x.id == extra_id) => {
            let ex = EXTRA_MODELS.iter().find(|x| x.id == extra_id).unwrap();
            vec![(
                ex.asset.into(),
                ex.url.into(),
                ex.sha256.into(),
                ex.bytes,
                ex.installed_bytes,
                paths.models.join("custom"),
                Some(ex.kind),
            )]
        }
        pack_id => {
            let p = packs
                .packs
                .iter()
                .find(|x| x.name == pack_id)
                .ok_or_else(|| {
                    if en {
                        format!("Unknown component: {pack_id}")
                    } else {
                        format!("Неизвестный компонент: {pack_id}")
                    }
                })?;
            vec![(
                p.asset.clone(),
                p.url.clone(),
                p.sha256.clone(),
                p.bytes,
                p.installed_bytes,
                paths.pack_dir(pack_id),
                None,
            )]
        }
    };

    let need_bytes: u64 = specs.iter().map(|s| s.3 + s.4).sum::<u64>() + (128 << 20);
    if let Some(free) = proc::free_space(&paths.data) {
        if free < need_bytes {
            return Err(if en {
                format!(
                    "Insufficient disk space: {:.2} GB available, {:.2} GB required.",
                    free as f64 / 1e9,
                    need_bytes as f64 / 1e9
                )
            } else {
                format!(
                    "Недостаточно свободного места на диске: доступно {:.2} ГБ, требуется {:.2} ГБ.",
                    free as f64 / 1e9,
                    need_bytes as f64 / 1e9
                )
            });
        }
    }

    let total_dl: u64 = specs.iter().map(|s| s.3).sum();
    let mut done_dl = 0u64;

    for (asset, url, sha, bytes, _, target_dir, kind) in specs {
        let archive_path = paths.downloads.join(&asset);
        let need_fetch = if archive_path.is_file() {
            let p = archive_path.clone();
            let s = sha.clone();
            !tokio::task::spawn_blocking(move || sha256_file(&p).map(|h| h.eq_ignore_ascii_case(&s)).unwrap_or(false))
                .await
                .unwrap_or(false)
        } else {
            true
        };

        if need_fetch {
            download_with_resume(Some(app), id, &url, &archive_path, bytes, done_dl, total_dl, cancel, en).await?;
        }
        done_dl += bytes;

        set_prog(
            app,
            id,
            Some(92.0),
            if en {
                format!("Verifying SHA-256 ({asset})…")
            } else {
                format!("Проверка SHA-256 ({asset})…")
            },
        );
        {
            let p = archive_path.clone();
            let expected = sha.clone();
            let ok = tokio::task::spawn_blocking(move || sha256_file(&p))
                .await
                .map_err(|e| e.to_string())??;
            if !ok.eq_ignore_ascii_case(&expected) {
                let _ = fs::remove_file(&archive_path);
                return Err(if en {
                    format!(
                        "SHA-256 checksum mismatch for downloaded archive {asset} (got {}, expected {}). Retry download.",
                        &ok[..12],
                        &expected[..12]
                    )
                } else {
                    format!(
                        "Контрольная сумма загруженного архива {asset} не совпала (получен {}, ожидался {}). Повторите загрузку.",
                        &ok[..12],
                        &expected[..12]
                    )
                });
            }
        }

        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }

        set_prog(
            app,
            id,
            Some(96.0),
            if en {
                format!("Unpacking {asset}…")
            } else {
                format!("Распаковка {asset}…")
            },
        );
        let stage = paths.temp.join(format!("extract-{id}-{}", uuid::Uuid::new_v4()));
        let ap = archive_path.clone();
        let td = target_dir.clone();
        let st = stage.clone();
        let comp_id = id.to_string();
        let res = tokio::task::spawn_blocking(move || {
            extract_archive(&ap, &st, &td, kind, Some(&comp_id))
        })
        .await
        .map_err(|e| e.to_string())?;
        let _ = fs::remove_dir_all(&stage);
        res?;
        // Remove verified download archive once unpacked to save portable space
        let _ = fs::remove_file(&archive_path);
    }
    if id=="engine" {
        if cancel.load(Ordering::SeqCst) {return Err("cancelled".into());}
        commit_engine(&stage_engine,&paths.engine)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn download_with_resume(
    app: Option<&AppHandle>,
    comp_id: &str,
    url: &str,
    dest: &Path,
    expected_bytes: u64,
    offset_before: u64,
    grand_total: u64,
    cancel: &Arc<AtomicBool>,
    en: bool,
) -> Result<(), String> {
    let part = dest.with_extension("part");
    let client = reqwest::Client::builder()
        .user_agent(concat!("AnimeUpscaleStudio/", env!("CARGO_PKG_VERSION")))
        .read_timeout(std::time::Duration::from_secs(90))
        .connect_timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| if en { format!("HTTP client: {e}") } else { format!("HTTP клиент: {e}") })?;

    let mut last_err = String::new();
    for attempt in 1..=4 {
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        let mut have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if expected_bytes > 0 && have > expected_bytes {
            let _ = fs::remove_file(&part);
            have = 0;
        }
        let mut req = client.get(url);
        if have > 0 {
            req = req.header("Range", format!("bytes={have}-"));
        }
        let resp = match req.send().await {
            Ok(r) => r,
            Err(e) => {
                last_err = if en {
                    format!("Network (attempt {attempt}/4): {e}")
                } else {
                    format!("Сеть (попытка {attempt}/4): {e}")
                };
                tokio::time::sleep(std::time::Duration::from_millis(1500 * attempt as u64)).await;
                continue;
            }
        };
        let status = resp.status();
        let code = status.as_u16();
        if !status.is_success() && code != 206 {
            if code == 416 {
                let _ = fs::remove_file(&part);
                continue;
            }
            if code == 408 || code == 429 || code >= 500 {
                last_err = if en {
                    format!("Server returned HTTP {code} (attempt {attempt}/4) while downloading {url}")
                } else {
                    format!("Сервер вернул HTTP {code} (попытка {attempt}/4) при загрузке {url}")
                };
                tokio::time::sleep(std::time::Duration::from_millis(1500 * attempt as u64)).await;
                continue;
            }
            return Err(if en {
                format!("Server returned HTTP {code} while downloading {url}")
            } else {
                format!("Сервер вернул HTTP {code} при загрузке {url}")
            });
        }
        if code == 206 && !valid_resume_range(
            resp.headers().get(reqwest::header::CONTENT_RANGE).and_then(|v| v.to_str().ok()),
            have, expected_bytes,
        ) {
            last_err = if en { "Unexpected server byte range" } else { "Сервер вернул неверный диапазон байтов" }.into();
            fs::remove_file(&part).or_else(|e| if e.kind()==std::io::ErrorKind::NotFound {Ok(())} else {Err(e)})
                .map_err(|e|e.to_string())?;
            continue;
        }
        let append = code == 206 && have > 0;
        if !append {
            have = 0;
        }
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(!append)
            .append(append)
            .open(&part)
            .map_err(|e| if en { format!("Write {}: {e}", part.display()) } else { format!("Запись {}: {e}", part.display()) })?;

        let mut stream = resp.bytes_stream();
        let mut stream_err = None;
        let mut last_emit = std::time::Instant::now();
        while let Some(chunk) = stream.next().await {
            if cancel.load(Ordering::SeqCst) {
                return Err("cancelled".into());
            }
            match chunk {
                Ok(bytes) => {
                    file.write_all(&bytes).map_err(|e| if en { format!("Disk write error: {e}") } else { format!("Ошибка записи на диск: {e}") })?;
                    have += bytes.len() as u64;
                    if let Some(app) = app.filter(|_| last_emit.elapsed().as_millis() >= 120) {
                        last_emit = std::time::Instant::now();
                        let pct = if grand_total > 0 {
                            Some(((offset_before + have) as f64 / grand_total as f64 * 90.0).min(90.0))
                        } else {
                            None
                        };
                        set_prog(
                            app,
                            comp_id,
                            pct,
                            if en {
                                format!(
                                    "Downloading {:.1} / {:.1} MB",
                                    (offset_before + have) as f64 / 1_048_576.0,
                                    grand_total as f64 / 1_048_576.0
                                )
                            } else {
                                format!(
                                    "Загрузка {:.1} / {:.1} МБ",
                                    (offset_before + have) as f64 / 1_048_576.0,
                                    grand_total as f64 / 1_048_576.0
                                )
                            },
                        );
                    }
                }
                Err(e) => {
                    stream_err = Some(if en {
                        format!("Download interrupted (attempt {attempt}/4): {e}")
                    } else {
                        format!("Обрыв загрузки (попытка {attempt}/4): {e}")
                    });
                    break;
                }
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        drop(file);
        if let Some(e) = stream_err {
            last_err = e;
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            continue;
        }
        if expected_bytes > 0 && have != expected_bytes {
            last_err = if en { format!("Incomplete download: {have}/{expected_bytes} bytes") }
                else { format!("Загрузка неполная: {have}/{expected_bytes} байт") };
            continue;
        }
        fs::rename(&part, dest).map_err(|e| {
            if en {
                format!("Rename {}: {e}", dest.display())
            } else {
                format!("Переименование {}: {e}", dest.display())
            }
        })?;
        return Ok(());
    }
    Err(last_err)
}

fn valid_resume_range(header: Option<&str>, offset: u64, size: u64) -> bool {
    let Some((range, total)) = header.and_then(|s| s.strip_prefix("bytes ")).and_then(|s| s.split_once('/')) else {return false};
    let Some((start, end)) = range.split_once('-') else {return false};
    matches!((start.parse::<u64>(),end.parse::<u64>(),total.parse::<u64>()),
        (Ok(a),Ok(b),Ok(n)) if a == offset && a <= b && b < n && (size == 0 || size == n))
}

/// Rejects absolute paths, drive prefixes, and `..` traversal (zip-slip protection).
pub fn safe_rel_path(raw: &str) -> Result<PathBuf, String> {
    let norm = raw.replace('\\', "/");
    let p = Path::new(&norm);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(seg) => {
                let name = seg.to_string_lossy();
                let stem = name.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
                let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
                    || stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"))
                        .is_some_and(|suffix| matches!(suffix, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"));
                if reserved || name.ends_with(['.', ' '])
                    || name.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
                {
                    return Err(format!("Unsafe archive entry path rejected: {raw}"));
                }
                out.push(seg);
            }
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(format!("Unsafe archive entry path rejected: {raw}"));
            }
        }
    }
    if out.as_os_str().is_empty() {
        return Err("Empty archive entry path".into());
    }
    Ok(out)
}

fn extract_archive(
    archive: &Path,
    stage: &Path,
    target_dir: &Path,
    kind: Option<ExtractKind>,
    extra_id: Option<&str>,
) -> Result<(), String> {
    fs::create_dir_all(stage).map_err(|e| e.to_string())?;
    fs::create_dir_all(target_dir).map_err(|e| e.to_string())?;

    let is_zip = archive
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("zip") || e.eq_ignore_ascii_case("whl"))
        .unwrap_or(false);

    let filter = |rel: &Path| -> Option<PathBuf> {
        let name = rel.file_name()?.to_str()?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        match kind {
            None => Some(rel.to_path_buf()), // runtime pack: keep structure
            Some(ExtractKind::AjiZip) => {
                if matches!(name, "aji_encode.exe" | "aji.dll" | "aji_cuda.dll" | "aji_dml.dll" | "aji_trt.dll" | "aji_vk.dll") {
                    Some(PathBuf::from(name))
                } else {
                    None
                }
            }
            Some(ExtractKind::AjiTrtRtxZip) => {
                if name == "aji_trtrtx.dll" {
                    Some(PathBuf::from(name))
                } else {
                    None
                }
            }
            Some(ExtractKind::Dml7z) => Some(PathBuf::from(name)),
            Some(ExtractKind::Ffmpeg7z) => {
                if rel_str.contains("/bin/") && name != "ffplay.exe" {
                    Some(PathBuf::from(name))
                } else if name == "LICENSE" {
                    Some(PathBuf::from("ffmpeg_LICENSE.txt"))
                } else {
                    None
                }
            }
            Some(ExtractKind::ModelsZip) => {
                if rel_str.contains("onnx/") && (name.ends_with(".onnx") || name.ends_with("LICENSE.txt")) {
                    Some(PathBuf::from(name))
                } else {
                    None
                }
            }
            Some(ExtractKind::Rife7z) => {
                if matches!(
                    name,
                    "rife_v4.26.onnx" | "rife_v4.26_heavy.onnx" | "rife_v4.22_lite.onnx"
                ) {
                    Some(PathBuf::from(name))
                } else {
                    None
                }
            }
            Some(ExtractKind::CustomOnnxFlat) => {
                if name.to_ascii_lowercase().ends_with(".onnx") {
                    Some(PathBuf::from(name))
                } else {
                    None
                }
            }
            Some(ExtractKind::Cugan2x) => match rel_str.as_str() {
                "cugan/up2x-latest-conservative.onnx" => Some("2x_RealCUGAN_Conservative_fp32.onnx".into()),
                "cugan/up2x-latest-denoise1x.onnx" => Some("2x_RealCUGAN_Denoise1_fp32.onnx".into()),
                _ => None,
            },
            Some(ExtractKind::AnimeJaNaiCompact) => match rel_str.as_str() {
                "2x_AnimeJaNai_HD_V3_ModelsOnly/2x_AnimeJaNai_HD_V3_UltraCompact.onnx"
                | "2x_AnimeJaNai_HD_V3_ModelsOnly/2x_AnimeJaNai_HD_V3_SuperUltraCompact.onnx" => Some(PathBuf::from(name)),
                _ => None,
            },
            Some(ExtractKind::SingleOnnx) => None,
        }
    };

    if kind == Some(ExtractKind::SingleOnnx) {
        let name = archive.file_name().ok_or("Missing ONNX filename")?;
        fs::copy(archive, stage.join(name)).map_err(|e| e.to_string())?;
    } else if is_zip {
        let f = fs::File::open(archive).map_err(|e| e.to_string())?;
        let mut z = zip::ZipArchive::new(f).map_err(|e| format!("ZIP archive error: {e}"))?;
        z.validate_header_consistency().map_err(|e| format!("ZIP archive error: {e}"))?;
        for i in 0..z.len() {
            let mut entry = z.by_index(i).map_err(|e| e.to_string())?;
            if entry.is_dir() {
                continue;
            }
            let name = entry.name().map_err(|e| e.to_string())?;
            let rel = safe_rel_path(&name)?;
            let Some(mapped) = filter(&rel) else { continue };
            let out_path = stage.join(&mapped);
            if let Some(p) = out_path.parent() {
                fs::create_dir_all(p).map_err(|e| e.to_string())?;
            }
            let mut out = fs::File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        }
    } else {
        let f = fs::File::open(archive).map_err(|e| e.to_string())?;
        let mut r = sevenz_rust2::ArchiveReader::new(f, sevenz_rust2::Password::empty())
            .map_err(|e| format!("7z archive error: {e}"))?;
        let mut extract_err: Option<String> = None;
        r.for_each_entries(|entry, reader| {
            if entry.is_directory() {
                return Ok(true);
            }
            let rel = match safe_rel_path(entry.name()) {
                Ok(p) => p,
                Err(e) => {
                    extract_err = Some(e);
                    return Ok(false);
                }
            };
            if let Some(mapped) = filter(&rel) {
                let out_path = stage.join(&mapped);
                if let Some(p) = out_path.parent() {
                    let _ = fs::create_dir_all(p);
                }
                match fs::File::create(&out_path).and_then(|mut out| std::io::copy(reader, &mut out)) {
                    Ok(_) => {}
                    Err(e) => {
                        extract_err = Some(format!("Write error {}: {e}", out_path.display()));
                        return Ok(false);
                    }
                }
            }
            Ok(true)
        })
        .map_err(|e| format!("7z extraction error: {e}"))?;
        if let Some(e) = extract_err {
            return Err(e);
        }
    }

    if matches!(kind, Some(ExtractKind::CustomOnnxFlat | ExtractKind::Cugan2x | ExtractKind::AnimeJaNaiCompact | ExtractKind::SingleOnnx)) {
        if let Some(eid) = extra_id {
            let mut manifest = Vec::new();
            if let Ok(rd) = fs::read_dir(stage) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_file() && p.to_string_lossy().to_ascii_lowercase().ends_with(".onnx") {
                        let name = e.file_name().to_string_lossy().into_owned();
                        let sha256 = sha256_file(&p)?;
                        manifest.push(ExtraManifestFile { name, sha256 });
                    }
                }
            }
            manifest.sort_by(|a, b| a.name.cmp(&b.name));
            if manifest.is_empty() || (matches!(kind, Some(ExtractKind::Cugan2x | ExtractKind::AnimeJaNaiCompact)) && manifest.len() != 2) {
                return Err("The model archive is missing the selected ONNX files".into());
            }
            let json = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
            atomic_write(&stage.join(format!(".{eid}.manifest.json")), &json)?;
        }
    }

    // Move staged files into target_dir
    move_tree(stage, target_dir)
}

fn move_tree(src: &Path, dst: &Path) -> Result<(), String> {
    if src == dst {
        return Ok(());
    }
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    for e in fs::read_dir(src).map_err(|e| e.to_string())? {
        let e = e.map_err(|e| e.to_string())?;
        let p = e.path();
        let out = dst.join(e.file_name());
        if p == out {
            continue;
        }
        if p.is_dir() {
            move_tree(&p, &out)?;
        } else {
            if out.exists() {
                let _ = fs::remove_file(&out);
            }
            if fs::rename(&p, &out).is_err() {
                fs::copy(&p, &out).map_err(|e| format!("Копирование {}: {e}", out.display()))?;
                let _ = fs::remove_file(&p);
            }
        }
    }
    Ok(())
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    let mut f = fs::File::open(path).map_err(|e| format!("Чтение {}: {e}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

struct VsdrbaAsset {
    name: &'static str,
    url: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const VSDRBA_ASSETS: &[VsdrbaAsset] = &[
    VsdrbaAsset {
        name: "python-3.12.10-embed-amd64.zip",
        url: "https://www.python.org/ftp/python/3.12.10/python-3.12.10-embed-amd64.zip",
        bytes: 11_133_606,
        sha256: "4acbed6dd1c744b0376e3b1cf57ce906f9dc9e95e68824584c8099a63025a3c3",
    },
    VsdrbaAsset {
        name: "VapourSynth64-Portable-R82.zip",
        url: "https://github.com/vapoursynth/vapoursynth/releases/download/R82/VapourSynth64-Portable-R82.zip",
        bytes: 31_801_679,
        sha256: "f97ea50c4c9f778eeac4bc4e3e43f86fb3b71787371d06e584e0c47f396874ca",
    },
    VsdrbaAsset {
        name: "ffms2-5.0-msvc.7z",
        url: "https://github.com/FFMS/ffms2/releases/download/5.0/ffms2-5.0-msvc.7z",
        bytes: 8_588_155,
        sha256: "e867a3df7262865107df40f230f5b8e1455905eba9b8852e6f35b1227537caeb",
    },
    VsdrbaAsset {
        name: "pip-26.0.1-py3-none-any.whl",
        url: "https://files.pythonhosted.org/packages/de/f0/c81e05b613866b76d2d1066490adf1a3dbc4ee9d9c839961c3fc8a6997af/pip-26.0.1-py3-none-any.whl",
        bytes: 1_787_723,
        sha256: "bdb1b08f4274833d62c1aa29e20907365a2ceb950410df15fc9521bad440122b",
    },
];

const VSDRBA_WEIGHTS: &[VsdrbaAsset] = &[
    VsdrbaAsset {
        name: "flownet_v4.26.heavy.pkl",
        url: "https://github.com/HolyWu/vs-rife/releases/download/model/flownet_v4.26.heavy.pkl",
        bytes: 24_925_133,
        sha256: "4cc518e172156ad6207b9c7a43364f518832d83a4325d484240493a9e2980537",
    },
    VsdrbaAsset {
        name: "flownet_v4.26.pkl",
        url: "https://github.com/HolyWu/vs-rife/releases/download/model/flownet_v4.26.pkl",
        bytes: 24_636_301,
        sha256: "45c7f74156704769dc9f85cfcaf8552e1e926f9399dcfa3a553dee88fac6f53f",
    },
    VsdrbaAsset {
        name: "flownet_v4.22.lite.pkl",
        url: "https://github.com/HolyWu/vs-rife/releases/download/model/flownet_v4.22.lite.pkl",
        bytes: 21_429_303,
        sha256: "8f6fb9105ba9e946762ee7190acbca3ca1cf14193eb81ca0955d492fb8558692",
    },
    VsdrbaAsset {
        name: "flownet_v4.25.heavy.pkl",
        url: "https://github.com/HolyWu/vs-rife/releases/download/model/flownet_v4.25.heavy.pkl",
        bytes: 92_644_749,
        sha256: "5b761e18073f37f018ca498efc9d170b2a0fc81a6448bb95798d7327fcaa16ad",
    },
];

const VSDRBA_TORCH: VsdrbaAsset = VsdrbaAsset {
    name: "torch-2.9.1+cu128-cp312-cp312-win_amd64.whl",
    url: "https://download-r2.pytorch.org/whl/cu128/torch-2.9.1%2Bcu128-cp312-cp312-win_amd64.whl",
    bytes: 2_862_033_275,
    sha256: "3a01f0b64c10a82d444d9fd06b3e8c567b1158b76b2764b8f51bfd8f535064b0",
};

async fn download_torch(
    app: &AppHandle,
    asset: &VsdrbaAsset,
    destination: &Path,
    cancel: &Arc<AtomicBool>,
    en: bool,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt as _;

    // Keep retries and cached bytes bounded even for the multi-gigabyte CUDA wheel.
    const CHUNK_BYTES: u64 = 32 * 1024 * 1024;
    let part = destination.with_extension("part");
    if tokio::fs::metadata(&part).await.is_ok_and(|meta| meta.len() > asset.bytes) {
        tokio::fs::remove_file(&part).await.map_err(|e| e.to_string())?;
    }
    let mut file = tokio::fs::OpenOptions::new().create(true).append(true).open(&part)
        .await.map_err(|e| e.to_string())?;
    let mut offset = file.metadata().await.map_err(|e| e.to_string())?.len();

    let client = reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(15))
        .read_timeout(std::time::Duration::from_secs(90))
        .build().map_err(|e| e.to_string())?;
    while offset < asset.bytes {
        let end = (offset + CHUNK_BYTES).min(asset.bytes) - 1;
        let size = end - offset + 1;
        let mut last_error = String::new();
        let mut downloaded = None;
        for attempt in 0..3 {
            if cancel.load(Ordering::SeqCst) {
                return Err("cancelled".into());
            }
            let request = async {
                let response = client.get(asset.url)
                    .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"))
                    .send().await.map_err(|e| e.to_string())?;
                let range = format!("bytes {offset}-{end}/{}", asset.bytes);
                if response.status() != reqwest::StatusCode::PARTIAL_CONTENT
                    || response.content_length() != Some(size)
                    || response.headers().get(reqwest::header::CONTENT_RANGE)
                        .and_then(|value| value.to_str().ok()) != Some(range.as_str())
                {
                    return Err(format!("Unexpected PyTorch download response at byte {offset}: {}", response.status()));
                }
                let bytes = response.bytes().await.map_err(|e| e.to_string())?;
                if bytes.len() as u64 != size {
                    return Err("Incomplete PyTorch download segment.".into());
                }
                Ok(bytes)
            };
            let result = tokio::select! {
                result = request => result,
                _ = async {
                    while !cancel.load(Ordering::SeqCst) {
                        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
                    }
                } => return Err("cancelled".into()),
            };
            match result {
                Ok(bytes) => {
                    downloaded = Some(bytes);
                    break;
                }
                Err(error) => {
                    last_error = error;
                    if attempt < 2 {
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                }
            }
        }
        if cancel.load(Ordering::SeqCst) {
            return Err("cancelled".into());
        }
        let bytes = downloaded.ok_or(last_error)?;
        file.write_all(&bytes).await.map_err(|e| e.to_string())?;
        offset += size;
        let label = if en { "Downloading verified PyTorch" } else { "Загрузка проверяемого PyTorch" };
        set_prog(app, "vsdrba", Some(30.0 + 55.0 * offset as f64 / asset.bytes as f64),
            format!("{label} · {:.0} / {:.0} MB", offset as f64 / 1e6, asset.bytes as f64 / 1e6));
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    tokio::fs::rename(part, destination).await.map_err(|e| e.to_string())
}

async fn verify_vsdrba_asset(path: PathBuf, asset: &VsdrbaAsset) -> Result<(), String> {
    let actual = tokio::task::spawn_blocking(move || sha256_file(&path))
        .await
        .map_err(|e| e.to_string())??;
    if actual.eq_ignore_ascii_case(asset.sha256) {
        Ok(())
    } else {
        Err(format!("{}: SHA-256 mismatch", asset.name))
    }
}

async fn get_vsdrba_asset(
    app: &AppHandle,
    paths: &PortablePaths,
    asset: &VsdrbaAsset,
    cancel: &Arc<AtomicBool>,
    en: bool,
) -> Result<PathBuf, String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    let archive = paths.downloads.join(asset.name);
    if archive.is_file() {
        if verify_vsdrba_asset(archive.clone(), asset).await.is_ok() {
            return Ok(archive);
        }
        fs::remove_file(&archive).map_err(|e| e.to_string())?;
    }
    if asset.name == VSDRBA_TORCH.name {
        download_torch(app, asset, &archive, cancel, en).await?;
    } else {
        download_with_resume(Some(app), "vsdrba", asset.url, &archive, asset.bytes, 0, asset.bytes, cancel, en).await?;
    }
    if let Err(error) = verify_vsdrba_asset(archive.clone(), asset).await {
        let _ = fs::remove_file(&archive);
        return Err(error);
    }
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    Ok(archive)
}

async fn install_vsdrba(
    app: &AppHandle,
    paths: &PortablePaths,
    cancel: &Arc<AtomicBool>,
    en: bool,
) -> Result<(), String> {
    if proc::free_space(&paths.components).is_some_and(|free| free < 9_000_000_000) {
        return Err(if en {
            "At least 9 GB of free disk space is required for the VS-DRBA installation.".into()
        } else {
            "Для установки VS-DRBA требуется не менее 9 ГБ свободного места.".into()
        });
    }

    let id = uuid::Uuid::new_v4();
    let work = paths.components.join(format!(".vsdrba-install-{id}"));
    let mut staged = paths.clone();
    staged.vsdrba = work.join("vsdrba");
    let result = prepare_vsdrba(app, &staged, &work, cancel, en).await;
    if let Err(error) = result {
        let _ = fs::remove_dir_all(&work);
        return Err(error);
    }
    if cancel.load(Ordering::SeqCst) {
        let _ = fs::remove_dir_all(&work);
        return Err("cancelled".into());
    }

    let backup = work.join("previous");
    if paths.vsdrba.exists() {
        if let Err(error) = fs::rename(&paths.vsdrba, &backup) {
            let _ = fs::remove_dir_all(&work);
            return Err(error.to_string());
        }
    }
    if let Err(error) = fs::rename(&staged.vsdrba, &paths.vsdrba) {
        if backup.exists() {
            if let Err(restore) = fs::rename(&backup, &paths.vsdrba) {
                return Err(format!("{error}; could not restore {}: {restore}", backup.display()));
            }
        }
        let _ = fs::remove_dir_all(&work);
        return Err(error.to_string());
    }
    let _ = fs::remove_dir_all(&work);
    let _ = app.emit("vsdrba-changed", true);
    Ok(())
}

async fn prepare_vsdrba(
    app: &AppHandle,
    paths: &PortablePaths,
    work: &Path,
    cancel: &Arc<AtomicBool>,
    en: bool,
) -> Result<(), String> {
    let dir = &paths.vsdrba;
    let site_packages = dir.join("Lib").join("site-packages");
    let plugins = dir.join("vs-plugins");
    for folder in [&site_packages, &plugins] {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }

    for (index, asset) in VSDRBA_ASSETS.iter().enumerate() {
        let archive = get_vsdrba_asset(app, paths, asset, cancel, en).await?;
        let stage = work.join(format!("extract-{index}"));
        let target = match asset.name {
            "ffms2-5.0-msvc.7z" => work.join("ffms2"),
            name if name.ends_with(".whl") => site_packages.clone(),
            _ => dir.clone(),
        };
        let destination = target.clone();
        tokio::task::spawn_blocking(move || {
            extract_archive(&archive, &stage, &destination, None, None)
        })
        .await
        .map_err(|e| e.to_string())??;

        if asset.name == "ffms2-5.0-msvc.7z" {
            fs::copy(target.join("ffms2-5.0-msvc/x64/ffms2.dll"), plugins.join("ffms2.dll"))
                .map_err(|e| e.to_string())?;
        }
    }

    fs::write(dir.join("python312._pth"), "python312.zip\r\n.\r\nLib\\site-packages\r\nimport site\r\n")
        .map_err(|e| e.to_string())?;
    let wheel = dir.join("wheel/vapoursynth-82-cp312-abi3-win_amd64.whl");
    let torch = get_vsdrba_asset(app, paths, &VSDRBA_TORCH, cancel, en).await?;
    let torch_url = reqwest::Url::from_file_path(torch).map_err(|_| "Invalid local PyTorch wheel path")?;
    let requirements = work.join("requirements.txt");
    let locked_wheels = format!(
        "{}\ntorch @ {torch_url} --hash=sha256:{}\n",
        include_str!("../resources/vsdrba-requirements.txt"),
        VSDRBA_TORCH.sha256
    );
    fs::write(&requirements, locked_wheels)
        .map_err(|e| e.to_string())?;
    let wheel_arg = wheel.to_string_lossy();
    let requirements_arg = requirements.to_string_lossy();

    set_prog(app, "vsdrba", None, if en {
        "Installing verified Python wheels, including PyTorch CUDA 12.8…"
    } else {
        "Установка проверенных колёс Python, включая PyTorch CUDA 12.8…"
    });
    let args = ["-m", "pip", "--isolated", "--disable-pip-version-check", "--no-input", "install", "--no-index", "--no-deps", "--only-binary=:all:", "--no-cache-dir"];
    let mut local = args.to_vec();
    local.push(&wheel_arg);
    run_py_step(dir, work, &local, cancel, en).await?;
    let mut pinned = args.to_vec();
    pinned.extend(["--require-hashes", "-r", &requirements_arg]);
    run_py_step(dir, work, &pinned, cancel, en).await?;
    run_py_step(dir, work, &["-m", "pip", "--isolated", "check"], cancel, en).await?;

    let weights = site_packages.join("vsdrba").join("models");
    fs::create_dir_all(&weights).map_err(|e| e.to_string())?;
    for asset in VSDRBA_WEIGHTS {
        let archive = get_vsdrba_asset(app, paths, asset, cancel, en).await?;
        fs::copy(archive, weights.join(asset.name)).map_err(|e| e.to_string())?;
    }

    let verify_paths = paths.clone();
    tokio::task::spawn_blocking(move || crate::vsdrba::verify(&verify_paths, en))
        .await
        .map_err(|e| e.to_string())??;
    fs::write(dir.join(".vsdrba-ready"), crate::vsdrba::INSTALL_VERSION).map_err(|e| e.to_string())
}

async fn run_py_step(
    dir: &Path,
    temp_dir: &Path,
    args: &[&str],
    cancel: &Arc<AtomicBool>,
    en: bool,
) -> Result<(), String> {
    let kill = KillJob::new().map_err(|e| e.to_string())?;
    let base_path = std::env::var("PATH").unwrap_or_default();
    let py_path = format!(
        "{};{};{};{};{}",
        dir.join("Lib").join("site-packages").join("vapoursynth").display(),
        dir.display(),
        dir.join("Lib").join("site-packages").display(),
        dir.join("Scripts").display(),
        base_path
    );
    let _ = fs::create_dir_all(temp_dir);
    let mut cmd = proc::command(&dir.join("python.exe"));
    cmd.current_dir(dir)
        .env("PATH", py_path)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .env("PIP_DISABLE_PIP_VERSION_CHECK", "1")
        .env("PIP_NO_INPUT", "1")
        .env("PIP_CONFIG_FILE", "NUL")
        .env("TMP", temp_dir)
        .env("TEMP", temp_dir)
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("Python: {e}"))?;
    let _ = kill.assign(&child);

    // Drain stderr continuously in a background task so pipe buffers never deadlock pip
    let stderr_handle = child.stderr.take().map(|stderr| {
        tokio::spawn(async move {
            use tokio::io::{AsyncBufReadExt, BufReader};
            let mut lines = BufReader::new(stderr).lines();
            let mut last_non_empty = String::new();
            while let Ok(Some(line)) = lines.next_line().await {
                let t = line.trim();
                if !t.is_empty() {
                    last_non_empty = t.to_string();
                }
            }
            last_non_empty
        })
    });

    loop {
        if cancel.load(Ordering::SeqCst) {
            kill.terminate();
            let _ = child.kill().await;
            child.wait().await.map_err(|e| e.to_string())?;
            if let Some(h) = stderr_handle { let _ = h.await; }
            return Err("cancelled".into());
        }
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            let tail = if let Some(h) = stderr_handle {
                h.await.unwrap_or_default()
            } else {
                String::new()
            };
            if !st.success() {
                return Err(if en {
                    format!("Python package step failed: {tail}")
                } else {
                    format!("Ошибка установки Python-пакетов: {tail}")
                });
            }
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkCheckItem {
    pub id: String,
    pub asset: String,
    pub url: String,
    pub ok: bool,
    pub http_status: u16,
    pub remote_bytes: Option<u64>,
    pub error: Option<String>,
}

/// One check per URL, including dependencies normally fetched by pip.
fn download_targets() -> Vec<(String, String, String, u64)> {
    let mut targets = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut add = |id: &str, name: &str, url: &str, bytes: u64| {
        if seen.insert(url.to_owned()) {
            targets.push((id.to_owned(), name.to_owned(), url.to_owned(), bytes));
        }
    };
    for a in ENGINE_ARCHIVES {
        add("engine", a.asset, a.url, a.bytes);
    }
    for (id, a) in [("ffmpeg", &FFMPEG_ARCHIVE), ("models", &MODELS_ARCHIVE), ("rife", &RIFE_ARCHIVE)] {
        add(id, a.asset, a.url, a.bytes);
    }
    for p in packs_index().packs {
        add(&p.name, &p.asset, &p.url, p.bytes);
    }
    for ex in EXTRA_MODELS {
        add(ex.id, ex.asset, ex.url, ex.bytes);
    }
    for asset in VSDRBA_ASSETS.iter().chain(VSDRBA_WEIGHTS).chain([&VSDRBA_TORCH]) {
        add("vsdrba", asset.name, asset.url, asset.bytes);
    }
    for line in include_str!("../resources/vsdrba-requirements.txt").lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        let url = line.split_once(" @ ").and_then(|(_, s)| s.split_once(" --hash=sha256:"))
            .map(|(url, _)| url).expect("pinned VS-DRBA wheel");
        add("vsdrba", url.rsplit('/').next().unwrap(), url, 0);
    }
    targets
}

pub async fn check_all_links(en: bool) -> Result<Vec<LinkCheckItem>, String> {
    let targets = download_targets();

    let client = reqwest::Client::builder()
        .user_agent(concat!("AnimeUpscaleStudio/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(std::time::Duration::from_secs(12))
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| if en { format!("HTTP client: {e}") } else { format!("HTTP клиент: {e}") })?;

    let out = futures_util::stream::iter(targets).map(|(id, asset, url, expected)| {
        let client = client.clone();
        async move {
        match client.get(&url).header("Range", "bytes=0-0").send().await {
            Ok(resp) => {
                let code = resp.status().as_u16();
                let remote_bytes = resp
                    .headers()
                    .get("content-range")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.rsplit_once('/').map(|(_, tot)| tot))
                    .and_then(|tot| tot.parse::<u64>().ok())
                    .or_else(|| resp.content_length());
                let ok = match code {
                    206 => valid_resume_range(resp.headers().get("content-range")
                        .and_then(|v| v.to_str().ok()), 0, expected),
                    200 => url != VSDRBA_TORCH.url && remote_bytes != Some(0)
                        && (expected == 0 || remote_bytes.is_none() || remote_bytes == Some(expected)),
                    _ => false,
                };
                let error = if ok { None } else if code == 200 || code == 206 {
                    Some(if en { "Unexpected file size or byte range" } else { "Неверный размер файла или диапазон байтов" }.into())
                } else { Some(format!("HTTP {code}")) };
                LinkCheckItem {
                    id,
                    asset,
                    url,
                    ok,
                    http_status: code,
                    remote_bytes,
                    error,
                }
            }
            Err(e) => {
                LinkCheckItem {
                    id,
                    asset,
                    url,
                    ok: false,
                    http_status: 0,
                    remote_bytes: None,
                    error: Some(e.to_string()),
                }
            }
        }
        }
    }).buffered(5).collect().await;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_engine_stage_preserves_old_install() {
        let root=std::env::temp_dir().join(format!("studio-{}",uuid::Uuid::new_v4()));
        let target=root.join("engine");
        fs::create_dir_all(&target).unwrap();
        let exe=target.join("aji_encode.exe");
        fs::write(&exe,b"old").unwrap();
        assert!(commit_engine(&root.join("missing"),&target).is_err());
        assert_eq!(fs::read(&exe).unwrap(),b"old");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn check_catalog_includes_all_installers() {
        let targets = download_targets();
        assert_eq!(targets.len(), 52);
        for url in [EXTRA_MODELS[0].url, EXTRA_MODELS[2].url, VSDRBA_TORCH.url, VSDRBA_WEIGHTS[3].url] {
            assert_eq!(targets.iter().filter(|t| t.2 == url).count(), 1);
        }
    }

    #[test]
    fn resume_requires_matching_offset_and_length() {
        assert!(valid_resume_range(Some("bytes 8-11/12"), 8, 12));
        assert!(!valid_resume_range(Some("bytes 0-11/12"), 8, 12));
        assert!(!valid_resume_range(Some("bytes 8-12/12"), 8, 12));
        assert!(!valid_resume_range(Some("bytes 8-11/19"), 8, 12));
        assert!(!valid_resume_range(None, 8, 12));
    }

    #[tokio::test]
    async fn truncated_download_resumes_and_publishes_only_complete_file() {
        use tokio::io::{AsyncReadExt,AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/file",listener.local_addr().unwrap());
        let dest = std::env::temp_dir().join(format!("studio-{}.zip",uuid::Uuid::new_v4()));
        let output = dest.clone();
        let server = tokio::spawn(async move {
            for (index,response) in [
                "200 OK\r\nContent-Length: 3\r\n\r\nabc",
                "206 Partial Content\r\nContent-Length: 3\r\nContent-Range: bytes 3-5/6\r\n\r\ndef",
            ].iter().enumerate() {
                let (mut socket,_) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {request.push(socket.read_u8().await.unwrap());}
                if index == 1 {
                    assert!(!output.exists());
                    assert!(String::from_utf8_lossy(&request).to_lowercase().contains("range: bytes=3-"));
                }
                socket.write_all(format!("HTTP/1.1 {response}").as_bytes()).await.unwrap();
            }
        });
        let cancel = Arc::new(AtomicBool::new(false));
        tokio::time::timeout(std::time::Duration::from_secs(8),
            download_with_resume(None,"test",&url,&dest,6,0,6,&cancel,true)).await.unwrap().unwrap();
        server.await.unwrap();
        assert_eq!(fs::read(&dest).unwrap(),b"abcdef");
        assert!(!dest.with_extension("part").exists());
        fs::remove_file(dest).unwrap();
    }

    #[tokio::test]
    #[ignore = "requires network access to public component hosts"]
    async fn live_catalog() {
        let results = check_all_links(true).await.unwrap();
        let mut failed = 0;
        for item in &results {
            println!("{} {} {:?} {:?}", item.asset, item.http_status, item.remote_bytes, item.error);
            failed += usize::from(!item.ok);
        }
        assert_eq!(failed, 0);
    }

    #[test]
    #[ignore = "requires verified Light installer archives in STUDIO_TEST_DOWNLOADS"]
    fn light_core_install() {
        let downloads = PathBuf::from(std::env::var_os("STUDIO_TEST_DOWNLOADS").unwrap());
        let dir = std::env::temp_dir().join(format!("studio-light-{}", uuid::Uuid::new_v4()));
        let paths = PortablePaths::resolve_at(dir.clone());
        assert_eq!(paths.error, None);
        let core = || list(&paths, &Hardware::default(), &ComponentManager::default(), true)
            .into_iter().filter(|c| c.category == "core" && c.state != "installed")
            .map(|c| c.id).collect::<Vec<_>>();
        assert_eq!(core(), ["ffmpeg", "engine", "models", "rife"]);
        for spec in [&FFMPEG_ARCHIVE].into_iter().chain(ENGINE_ARCHIVES).chain([&MODELS_ARCHIVE, &RIFE_ARCHIVE]) {
            let mut file = downloads.join(spec.asset);
            if spec.kind == ExtractKind::ModelsZip {file = downloads.join("videojanai-2.14.3-windows-x64.zip");}
            assert_eq!(sha256_file(&file).unwrap(),spec.sha256);
            let target = match spec.kind {
                ExtractKind::ModelsZip => &paths.models,
                ExtractKind::Rife7z => &paths.rife_models,
                _ => &paths.engine,
            };
            extract_archive(&file, &paths.temp.join(spec.asset), target, Some(spec.kind), None).unwrap();
        }
        for id in ["engine","ffmpeg","models","rife"] {
            println!("{id} {}",verify_component_blocking(&paths,id,true).unwrap());
        }
        assert!(core().is_empty());
        require_runtime(&paths.aji_exe(), true).unwrap();
        for name in ["avformat-63.dll","avcodec-63.dll","avutil-61.dll","avfilter-12.dll"] {
            let dll = paths.engine.join(name);
            let backup = dll.with_extension("bak");
            fs::rename(&dll,&backup).unwrap();
            assert_eq!(core(), ["ffmpeg"]);
            assert!(crate::hw::detect(&paths.aji_exe(), false).error.unwrap().contains(name));
            fs::write(&dll,b"incomplete").unwrap();
            assert_eq!(core(), ["ffmpeg"]);
            assert!(require_runtime(&paths.aji_exe(),true).is_err());
            fs::remove_file(&dll).unwrap();
            fs::rename(backup,dll).unwrap();
        }
        assert!(core().is_empty());
        let custom = paths.models.join("custom");
        fs::create_dir_all(&custom).unwrap();
        fs::write(custom.join(".extra-animejanai-compact.manifest.json"),"[]").unwrap();
        assert!(verify_component_blocking(&paths,"extra-animejanai-compact",true).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    #[ignore = "requires a directory with the two verified optional packages"]
    fn optional_install() {
        let downloads = PathBuf::from(std::env::var_os("STUDIO_TEST_DOWNLOADS").unwrap());
        let dir = std::env::temp_dir().join(format!("studio-extra-{}", uuid::Uuid::new_v4()));
        for (spec, count) in [(&EXTRA_MODELS[0], 2), (&EXTRA_MODELS[2], 1)] {
            let file = downloads.join(spec.asset);
            assert_eq!(sha256_file(&file).unwrap(), spec.sha256);
            let target = dir.join("custom");
            extract_archive(&file, &dir.join(spec.id), &target, Some(spec.kind), Some(spec.id)).unwrap();
            let manifest = fs::read(target.join(format!(".{}.manifest.json",spec.id))).unwrap();
            let files: Vec<ExtraManifestFile> = serde_json::from_slice(&manifest).unwrap();
            assert_eq!(files.len(),count);
            for entry in files {
                assert_eq!(sha256_file(&target.join(entry.name)).unwrap(),entry.sha256);
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn zip_slip_rejected() {
        assert!(safe_rel_path("../evil.dll").is_err());
        assert!(safe_rel_path("a/../../evil.dll").is_err());
        assert!(safe_rel_path("/abs/evil.dll").is_err());
        assert!(safe_rel_path("C:\\Windows\\evil.dll").is_err());
        assert_eq!(
            safe_rel_path("animejanai/onnx/model.onnx").unwrap(),
            PathBuf::from("animejanai").join("onnx").join("model.onnx")
        );
    }

    #[test]
    fn embedded_manifests_parse() {
        let rf = ref_files();
        assert!(rf.contains_key("engine/aji_encode.exe"));
        assert!(rf.contains_key("engine/aji_vk.dll"));
        assert!(rf.contains_key("rife/rife_v4.26.onnx"));
        assert!(rf.contains_key("rife/rife_v4.26_heavy.onnx"));
        assert!(rf.contains_key("rife/rife_v4.22_lite.onnx"));
        let p = packs_index();
        assert!(p.packs.iter().any(|x| x.name == "trt-sm89"));
    }

    #[test]
    fn uninstall_keeps_neighbors_and_downloads_in_shared_folders() {
        let paths = PortablePaths::resolve_at(std::env::temp_dir().join(format!("aus-remove-{}", uuid::Uuid::new_v4())));
        let ffmpeg = paths.ffmpeg_exe();
        let aji = paths.aji_exe();
        let runtime = paths.engine.join("msvcp140.dll");
        let cached = paths.downloads.join(FFMPEG_ARCHIVE.asset);
        for file in [&ffmpeg, &aji, &runtime, &cached] {
            fs::write(file, b"fixture").unwrap();
        }
        let staged = detach_component(&paths, "ffmpeg", true).unwrap().unwrap();
        fs::remove_dir_all(staged).unwrap();
        assert!(!ffmpeg.exists());
        assert!(aji.is_file() && runtime.is_file() && cached.is_file());
        assert!(detach_component(&paths, "ffmpeg", true).unwrap().is_none());
        fs::remove_dir_all(paths.root).unwrap();
    }

    #[test]
    fn extra_models_uninstall_preserves_shared_models_and_rejects_traversal() {
        let paths = PortablePaths::resolve_at(std::env::temp_dir().join(format!("aus-remove-{}", uuid::Uuid::new_v4())));
        let custom = paths.models.join("custom");
        let first = custom.join(".extra-real-cugan-2x.manifest.json");
        let other = custom.join(".extra-illust-v3-detail.manifest.json");
        let shared = custom.join("shared.onnx");
        let own = custom.join("owned.onnx");
        for model in [&shared, &own] {
            fs::write(model, b"fixture").unwrap();
        }
        fs::write(&first, r#"[{"name":"owned.onnx","sha256":""},{"name":"shared.onnx","sha256":""}]"#).unwrap();
        fs::write(&other, r#"[{"name":"shared.onnx","sha256":""}]"#).unwrap();
        let staged = detach_component(&paths, "extra-real-cugan-2x", true).unwrap().unwrap();
        fs::remove_dir_all(staged).unwrap();
        assert!(!first.exists() && !own.exists());
        assert!(shared.is_file() && other.is_file());
        fs::write(&first, r#"[{"name":"../foreign.onnx","sha256":""}]"#).unwrap();
        assert!(detach_component(&paths, "extra-real-cugan-2x", true).is_err());
        assert!(first.is_file() && shared.is_file());
        fs::remove_dir_all(paths.root).unwrap();
    }

    #[test]
    fn move_tree_handles_same_dir_and_nested_move() {
        let base = std::env::temp_dir().join(format!("aus_mt_{}", uuid::Uuid::new_v4()));
        let sub = base.join("ffms2-5.0-msvc");
        fs::create_dir_all(&sub).unwrap();
        let gpl = sub.join("COPYING.GPLv3");
        fs::write(&gpl, b"GPLv3").unwrap();

        // Same src and dst must be a safe no-op and never delete files in-place
        move_tree(&base, &base).unwrap();
        assert!(gpl.is_file());

        let dst = std::env::temp_dir().join(format!("aus_mt_dst_{}", uuid::Uuid::new_v4()));
        move_tree(&base, &dst).unwrap();
        assert!(dst.join("ffms2-5.0-msvc").join("COPYING.GPLv3").is_file());

        let _ = fs::remove_dir_all(&base);
        let _ = fs::remove_dir_all(&dst);
    }
}
fn release_version(repo: &str, location: &str) -> Option<semver::Version> {
    let tag = location.strip_prefix(&format!("https://github.com/the-database/{repo}/releases/tag/"))?;
    semver::Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()
}

#[tauri::command]
pub async fn check_upstream_versions() -> Result<Vec<serde_json::Value>, String> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("AnimeUpscaleStudio")
        .timeout(std::time::Duration::from_secs(15))
        .build().map_err(|e| e.to_string())?;
    let check = |repo: &'static str, url: &'static str| {
        let client = client.clone();
        async move {
            // VideoJaNai 2.15.0 ships byte-identical ONNX files to the smaller 2.14.3 archive.
            let pinned = url.split_once("/download/").unwrap().1.split('/').next().unwrap().trim_start_matches('v');
            let current = if repo == "VideoJaNai" && pinned == "2.14.3" { "2.15.0" } else { pinned };
            let latest = client.get(format!("https://github.com/the-database/{repo}/releases/latest"))
                .send().await.ok().filter(|r| r.status().is_redirection())
                .and_then(|r| release_version(repo, r.headers().get(reqwest::header::LOCATION)?.to_str().ok()?));
            let newer = latest.as_ref().is_some_and(|v| semver::Version::parse(current).is_ok_and(|c| v > &c));
            serde_json::json!({"name":repo,"current":current,"latest":latest.map(|v|v.to_string()),"newer":newer})
        }
    };
    let (engine, models) = tokio::join!(
        check("animejanai-inference", ENGINE_ARCHIVES[0].url),
        check("VideoJaNai", MODELS_ARCHIVE.url)
    );
    Ok(vec![engine, models])
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires GitHub"]
async fn live_upstream_versions() {
    let rows = check_upstream_versions().await.unwrap();
    println!("{rows:?}");
    assert!(rows.iter().all(|row| row["latest"].is_string()));
}

// Emit the exact typed catalog used by the installer, without contacting any host.
#[test]
#[ignore = "offline catalog export for tools/audit-downloads.py"]
fn export_download_catalog() {
    let mut rows = Vec::new();
    for a in ENGINE_ARCHIVES.iter().chain([&FFMPEG_ARCHIVE, &MODELS_ARCHIVE, &RIFE_ARCHIVE]) {
        rows.push((a.asset, a.url, a.sha256, a.bytes));
    }
    for a in EXTRA_MODELS { rows.push((a.asset, a.url, a.sha256, a.bytes)); }
    for a in VSDRBA_ASSETS.iter().chain(VSDRBA_WEIGHTS).chain([&VSDRBA_TORCH]) {
        rows.push((a.name, a.url, a.sha256, a.bytes));
    }
    println!("AUS_CATALOG={}", serde_json::to_string(&rows).unwrap());
}
