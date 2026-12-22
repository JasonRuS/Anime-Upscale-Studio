//! Bundled & user-supplied ONNX model catalog.
//! Built-in AnimeJaNai V3.1 / SD V1β34 / Temporal Fix models are complemented by
//! automatic discovery and drag-and-drop inspection of custom `.onnx` files placed in
//! `data/models/custom/` or `data/models/` (inferring `1× / 2× / 3× / 4×` scale and FP16/FP32 precision).

use serde::Serialize;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub name: String,
    pub file: String,
    pub scale: i64,
    pub kind: String,   // "upscale" | "temporal"
    pub target: String, // "sd" | "hd" | "any"
    pub note: String,
    pub installed: bool,
    pub custom: bool,
    pub precision: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct OnnxModelReport {
    pub id: String,
    pub name: String,
    pub file_name: String,
    pub scale: i64,
    pub precision: String,
    pub ir_version: u32,
    pub bytes: u64,
}

const CATALOG: &[(&str, &str, &str, i64, &str, &str, &str, &str)] = &[
    (
        "hd-balanced",
        "HD V3.1 Balanced",
        "2x_AnimeJaNai_HD_V3.1_Balanced_SPANF3_b8f64_unshuffle_fp16",
        2,
        "upscale",
        "hd",
        "Для источников 720p и выше. Эти веса используются в профиле Quality для HD.",
        "For 720p and higher sources. These weights are used by the Quality profile for HD.",
    ),
    (
        "hd-performance",
        "HD V3.1 Performance",
        "2x_AnimeJaNai_HD_V3.1_Performance_SPANF3_b5f48_unshuffle_fp16",
        2,
        "upscale",
        "hd",
        "Для источников 720p и выше. Быстрее Balanced, немного мягче.",
        "For 720p and higher sources. Faster than Balanced, slightly softer lines.",
    ),
    (
        "hd-sharp-balanced",
        "HD V3.1 Sharp Balanced",
        "2x_AnimeJaNai_HD_V3.1Sharp1_Balanced_SPANF3_b8f64_unshuffle_fp16",
        2,
        "upscale",
        "hd",
        "Вариант Balanced с более резкими линиями.",
        "Balanced variant with extra crisp linework.",
    ),
    (
        "hd-sharp-performance",
        "HD V3.1 Sharp Performance",
        "2x_AnimeJaNai_HD_V3.1Sharp1_Performance_SPANF3_b5f48_unshuffle_fp16",
        2,
        "upscale",
        "hd",
        "Вариант Performance с более резкими линиями.",
        "Performance variant with extra crisp linework.",
    ),
    (
        "hd-ultracompact",
        "HD V3 UltraCompact ×2",
        "custom/2x_AnimeJaNai_HD_V3_UltraCompact",
        2,
        "upscale",
        "hd",
        "Лёгкая модель для HD-аниме. Сравните контуры и фактуру с HD V3.1 на своём видео. CC BY-NC-SA 4.0.",
        "Lightweight model for HD anime. Compare linework and texture with HD V3.1 on your source. CC BY-NC-SA 4.0.",
    ),
    (
        "hd-superultracompact",
        "HD V3 SuperUltraCompact ×2",
        "custom/2x_AnimeJaNai_HD_V3_SuperUltraCompact",
        2,
        "upscale",
        "hd",
        "Самая компактная модель HD V3 для быстрого апскейла. CC BY-NC-SA 4.0.",
        "The smallest HD V3 model for fast upscaling. CC BY-NC-SA 4.0.",
    ),
    (
        "sd-compact",
        "SD V1β34 Compact",
        "2x_AnimeJaNai_SD_V1beta34_Compact_1x3xHxW_dyn-HW_strong_fp16_op21_dynamo",
        2,
        "upscale",
        "sd",
        "Для DVD и других источников ниже 720p.",
        "For DVD and lower-resolution sources below 720p.",
    ),
    (
        "cugan-conservative",
        "Real-CUGAN ×2 Conservative",
        "custom/2x_RealCUGAN_Conservative_fp32",
        2,
        "upscale",
        "any",
        "Бережный апскейл рисованного аниме. Устанавливается во вкладке «Компоненты». Проверено на DirectML.",
        "Conservative anime upscaling. Available in Components. Tested on DirectML.",
    ),
    (
        "cugan-denoise1",
        "Real-CUGAN ×2 Denoise 1",
        "custom/2x_RealCUGAN_Denoise1_fp32",
        2,
        "upscale",
        "any",
        "Апскейл с мягким шумоподавлением для пережатых исходников. Проверено на DirectML.",
        "Light denoising with upscaling for compressed sources. Tested on DirectML.",
    ),
    (
        "realesrgan-anime-6b",
        "Real-ESRGAN Anime 6B ×4",
        "custom/4x_RealESRGAN_Anime_6B_fp32",
        4,
        "upscale",
        "sd",
        "Пространственная модель RRDBNet для рисованного аниме и иллюстраций. При ×4 из 540p получается 2160p. BSD 3-Clause.",
        "Spatial RRDBNet model for drawn anime and illustrations. At 4×, 540p becomes 2160p. BSD 3-Clause.",
    ),
    (
        "tf-s1",
        "Temporal Fix S1",
        "temporalfix_s1_v1.1_op18_fp16",
        1,
        "temporal",
        "any",
        "Слабое подавление мерцания между кадрами.",
        "Light temporal flicker and grain stabilization.",
    ),
    (
        "tf-s2",
        "Temporal Fix S2",
        "temporalfix_s2_v1_op18_fp16",
        1,
        "temporal",
        "any",
        "Среднее подавление мерцания.",
        "Medium temporal stabilization.",
    ),
    (
        "tf-s3",
        "Temporal Fix S3",
        "temporalfix_s3_v1_op18_fp16",
        1,
        "temporal",
        "any",
        "Сильное подавление мерцания, медленнее.",
        "Strong temporal stabilization (slower).",
    ),
];

/// Infer upscale factor (`1..=4`) from standard model filename tokens (`2x_`, `_x4`, etc.)
/// or by scanning ONNX `DepthToSpace` `blocksize` attributes (`pixelshuffle`).
pub fn detect_onnx_scale(stem: &str, onnx_path: &Path) -> i64 {
    let low = stem.to_ascii_lowercase();
    for s in [4i64, 3, 2, 1] {
        let p1 = format!("{s}x_");
        let p2 = format!("{s}x-");
        let s1 = format!("_{s}x");
        let s2 = format!("-{s}x");
        let s3 = format!("_x{s}");
        let s4 = format!("-x{s}");
        let mid1 = format!("_{s}x_");
        let mid2 = format!("-{s}x-");
        if low.starts_with(&p1)
            || low.starts_with(&p2)
            || low.ends_with(&s1)
            || low.ends_with(&s2)
            || low.ends_with(&s3)
            || low.ends_with(&s4)
            || low.contains(&mid1)
            || low.contains(&mid2)
        {
            return s;
        }
    }

    if let Ok(mut f) = std::fs::File::open(onnx_path) {
        let mut buf = Vec::with_capacity(262_144);
        let _ = (&mut f).take(262_144).read_to_end(&mut buf);
        if let Some(pos) = find_subslice(&buf, b"blocksize") {
            let window = &buf[pos + 9..buf.len().min(pos + 28)];
            for w in window.windows(2) {
                if w[0] == 0x18 && (1..=4).contains(&w[1]) {
                    let bs = w[1] as i64;
                    if low.contains("unshuffle") && bs == 4 {
                        return 2;
                    }
                    return bs;
                }
            }
        }
    }

    2
}

/// Detects tensor precision (`FP16`, `FP32`, `FP8`, `BF16`) from filename or ONNX `TypeProto.Tensor`.
pub fn detect_onnx_precision(stem: &str, onnx_path: &Path) -> (String, u32) {
    let low = stem.to_ascii_lowercase();
    let mut ir_ver = 0u32;
    let mut buf = Vec::new();
    if let Ok(mut f) = std::fs::File::open(onnx_path) {
        let _ = (&mut f).take(65_536).read_to_end(&mut buf);
        if buf.len() >= 2 && buf[0] == 0x08 && (1..=20).contains(&buf[1]) {
            ir_ver = buf[1] as u32;
        }
    }
    if low.contains("fp8") {
        return ("FP8".into(), ir_ver);
    }
    if low.contains("bf16") {
        return ("BF16".into(), ir_ver);
    }
    if low.contains("fp16") || low.contains("float16") {
        return ("FP16".into(), ir_ver);
    }
    if low.contains("fp32") || low.contains("float32") {
        return ("FP32".into(), ir_ver);
    }

    // In ONNX `ValueInfoProto` -> `TypeProto` (`0x12`) -> `tensor_type` (`0x0A`) -> `elem_type` (`0x08 <val>`):
    // `0x0A` = FLOAT16 (10), `0x01` = FLOAT (1), `0x10` = BFLOAT16 (16).
    for w in buf.windows(4) {
        if w[0] == 0x0A && (4..=64).contains(&w[1]) && w[2] == 0x08 {
            match w[3] {
                10 => return ("FP16".into(), ir_ver),
                16 => return ("BF16".into(), ir_ver),
                1 => return ("FP32".into(), ir_ver),
                _ => {}
            }
        }
    }
    ("FP16".into(), ir_ver)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn is_builtin_file(stem: &str) -> bool {
    CATALOG.iter().any(|m| m.2.eq_ignore_ascii_case(stem))
}

pub fn is_retired_model(id_or_file: &str) -> bool {
    let path = id_or_file.strip_prefix("custom:").unwrap_or(id_or_file);
    let stem = path.rsplit('/').next().unwrap_or(path);
    stem.eq_ignore_ascii_case("animefilm-v3-tfdat")
        || stem.eq_ignore_ascii_case("2x_bndl_animefilm_v3_1x27xHxW_dyn-HW_fp32_op20")
}

// Only cache display metadata. Installation and integrity checks still read the file.
fn onnx_info(stem:&str, path:&Path) -> (i64,String,u64) {
    use std::{collections::HashMap, sync::{LazyLock,Mutex},time::SystemTime};
    type Entry=(SystemTime,u64,i64,String);
    static CACHE:LazyLock<Mutex<HashMap<PathBuf,Entry>>>=LazyLock::new(Default::default);
    let meta=std::fs::metadata(path).ok();
    let size=meta.as_ref().map_or(0,|m|m.len());
    let modified=meta.and_then(|m|m.modified().ok());
    if let Some(time)=modified {
        if let Some((t,n,scale,precision))=CACHE.lock().unwrap().get(path) {
            if time==*t && size==*n {return (*scale,precision.clone(),size);}
        }
    }
    let scale=detect_onnx_scale(stem,path);
    let (precision,_)=detect_onnx_precision(stem,path);
    if let Some(time)=modified {
        let mut cache=CACHE.lock().unwrap();
        if cache.len()>=512 {cache.clear();}
        cache.insert(path.to_owned(),(time,size,scale,precision.clone()));
    }
    (scale,precision,size)
}

fn scan_custom_dir(base_models: &Path, sub: Option<&str>, en: bool, out: &mut Vec<ModelInfo>) {
    let dir = match sub {
        Some(s) => base_models.join(s),
        None => base_models.to_path_buf(),
    };
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let mut found: Vec<(String, String, PathBuf)> = Vec::new();
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() {
            continue;
        }
        let is_onnx = p
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| x.eq_ignore_ascii_case("onnx"));
        if !is_onnx {
            continue;
        }
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
        if sub.is_none() && stem.to_ascii_lowercase().starts_with("rife_") {
            continue;
        }
        let rel_file = match sub {
            Some(s) => format!("{s}/{stem}"),
            None => stem.to_string(),
        };
        if is_builtin_file(&rel_file) || is_retired_model(stem) { continue; }
        found.push((stem.to_string(), rel_file, p));
    }
    found.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));

    for (stem, rel_file, full_path) in found {
        let (scale,precision,size_bytes)=onnx_info(&stem,&full_path);
        let note = if en {
            format!("Custom ONNX model ({scale}× {precision}, {rel_file}.onnx).")
        } else {
            format!("Пользовательская модель ONNX ({scale}× {precision}, {rel_file}.onnx).")
        };
        out.push(ModelInfo {
            id: format!("custom:{rel_file}"),
            name: format!("{stem} [Custom]"),
            file: rel_file,
            scale,
            kind: "upscale".into(),
            target: "any".into(),
            note,
            installed: true,
            custom: true,
            precision,
            size_bytes,
        });
    }
}

pub fn catalog(models_dir: &Path, en: bool) -> Vec<ModelInfo> {
    let mut out: Vec<ModelInfo> = CATALOG
        .iter()
        .map(|&(id, name, file, scale, kind, target, note_ru, note_en)| {
            let p = models_dir.join(format!("{file}.onnx"));
            let installed = !models_dir.as_os_str().is_empty() && p.is_file();
            let size_bytes = if installed {
                std::fs::metadata(&p).map(|m| m.len()).unwrap_or(0)
            } else {
                0
            };
            ModelInfo {
                id: id.into(),
                name: name.into(),
                file: file.into(),
                scale,
                kind: kind.into(),
                target: target.into(),
                note: if en { note_en.into() } else { note_ru.into() },
                installed,
                custom: false,
                precision: if file.contains("fp32") { "FP32" } else { "FP16" }.into(),
                size_bytes,
            }
        })
        .collect();

    if !models_dir.as_os_str().is_empty() && models_dir.is_dir() {
        scan_custom_dir(models_dir, Some("custom"), en, &mut out);
        scan_custom_dir(models_dir, None, en, &mut out);
    }
    out
}

/// Validates and installs one or more external `.onnx` model files (or folders containing `.onnx`)
/// into `data/models/custom/`, returning an inspection report for each imported model.
pub fn install_custom_onnx(
    models_dir: &Path,
    raw_paths: &[String],
    en: bool,
) -> Result<Vec<OnnxModelReport>, String> {
    let custom_dir = models_dir.join("custom");
    std::fs::create_dir_all(&custom_dir).map_err(|e| e.to_string())?;

    let mut candidates: Vec<PathBuf> = Vec::new();
    for raw in raw_paths {
        let p = PathBuf::from(raw);
        if p.is_dir() {
            if let Ok(rd) = std::fs::read_dir(&p) {
                for e in rd.flatten() {
                    let ep = e.path();
                    if ep.is_file()
                        && ep
                            .extension()
                            .and_then(|x| x.to_str())
                            .is_some_and(|x| x.eq_ignore_ascii_case("onnx"))
                    {
                        candidates.push(ep);
                    }
                }
            }
        } else if p.is_file()
            && p.extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| x.eq_ignore_ascii_case("onnx"))
        {
            candidates.push(p);
        }
    }

    if candidates.is_empty() {
        return Err(if en {
            "No .onnx model files were found in the selected items.".into()
        } else {
            "Среди выбранных элементов не найдено файлов моделей .onnx.".into()
        });
    }

    let mut reports = Vec::with_capacity(candidates.len());
    for src in candidates {
        let meta = std::fs::metadata(&src).map_err(|e| e.to_string())?;
        if meta.len() < 64 {
            return Err(if en {
                format!("File {} is too small to be a valid ONNX model.", src.display())
            } else {
                format!("Файл {} слишком мал и не является корректной моделью ONNX.", src.display())
            });
        }
        // Check ONNX ModelProto header
        let mut head = [0u8; 16];
        {
            let mut f = std::fs::File::open(&src).map_err(|e| e.to_string())?;
            let _ = f.read(&mut head);
        }
        // Valid ONNX protobuf starts with field 1 varint `0x08` (ir_version) or field 2/3/7 string/graph tags
        if !matches!(head[0], 0x08 | 0x12 | 0x1A | 0x3A | 0x42) {
            return Err(if en {
                format!(
                    "File {} does not have a valid ONNX protobuf header.",
                    src.file_name().unwrap_or_default().to_string_lossy()
                )
            } else {
                format!(
                    "Файл {} не содержит заголовка графа ONNX.",
                    src.file_name().unwrap_or_default().to_string_lossy()
                )
            });
        }

        let raw_stem = src
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("custom_model");
        if is_retired_model(raw_stem) {
            return Err(if en {
                "This model has been removed from the studio.".into()
            } else {
                "Эта модель удалена из студии.".into()
            });
        }
        let clean_stem: String = raw_stem
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || matches!(c, '_' | '-' | '.') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let stem = if clean_stem.is_empty() {
            "custom_model".to_string()
        } else {
            clean_stem
        };
        let mut index = 1u32;
        let (stem, file_name, dst) = loop {
            let name = if index == 1 { stem.clone() } else { format!("{stem}_{index}") };
            let file = format!("{name}.onnx");
            let path = custom_dir.join(&file);
            if !src.as_os_str().eq_ignore_ascii_case(path.as_os_str()) {
                let mut input = std::fs::File::open(&src).map_err(|e| e.to_string())?;
                let mut output = match std::fs::File::create_new(&path) {
                    Ok(file) => file,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => { index += 1; continue; }
                    Err(e) => return Err(e.to_string()),
                };
                if let Err(e) = std::io::copy(&mut input, &mut output) {
                    drop(output);
                    let _ = std::fs::remove_file(path);
                    return Err(e.to_string());
                }
            }
            break (name, file, path);
        };
        let scale = detect_onnx_scale(&stem, &dst);
        let (precision, ir_version) = detect_onnx_precision(&stem, &dst);
        reports.push(OnnxModelReport {
            id: format!("custom:custom/{stem}"),
            name: stem,
            file_name,
            scale,
            precision,
            ir_version,
            bytes: meta.len(),
        });
    }

    Ok(reports)
}

pub fn remove_custom_onnx(models_dir: &Path, model_id: &str, en: bool) -> Result<(), String> {
    let Some(rel) = model_id.strip_prefix("custom:") else {
        return Err(if en {
            "Built-in studio models cannot be deleted.".into()
        } else {
            "Встроенные модели студии нельзя удалить.".into()
        });
    };
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') || rel.starts_with('/') {
        return Err(if en { "Invalid custom model path.".into() } else { "Некорректный путь модели.".into() });
    }
    let stem = Path::new(rel).file_stem().and_then(|s| s.to_str()).unwrap_or(rel);
    if !rel.starts_with("custom/") && is_builtin_file(stem) {
        return Err(if en {
            "Built-in studio models cannot be deleted.".into()
        } else {
            "Встроенные модели студии нельзя удалить.".into()
        });
    }
    let target = models_dir.join(format!("{rel}.onnx"));
    if target.is_file() {
        std::fs::remove_file(&target).map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn by_id(id: &str) -> Option<(&'static str, i64, &'static str)> {
    CATALOG.iter().find(|m| m.0 == id).map(|m| (m.2, m.3, m.4))
}

/// Resolve either a built-in model ID or `"custom:<rel_stem>"` against `models_dir`.
pub fn resolve_model(id: &str, models_dir: &Path) -> Option<(String, i64, &'static str)> {
    if is_retired_model(id) {
        return None;
    }
    if let Some((file, scale, kind)) = by_id(id) {
        return Some((file.to_string(), scale, kind));
    }
    let rel = id.strip_prefix("custom:")?;
    if rel.is_empty() || rel.contains("..") || rel.contains('\\') || rel.starts_with('/') {
        return None;
    }
    let onnx_path = models_dir.join(format!("{rel}.onnx"));
    let stem = Path::new(rel).file_stem().and_then(|s| s.to_str()).unwrap_or(rel);
    let scale = detect_onnx_scale(stem, &onnx_path);
    Some((rel.to_string(), scale, "upscale"))
}

/// Picks the best installed model ID for color anime art (`IllustrationJaNai` -> `hd-sharp-balanced` -> `hd-balanced`)
/// vs black-and-white screentone manga (`MangaJaNai` -> active fallback).
pub fn best_art_or_manga_model(models_dir: &Path, is_color: bool, fallback_id: &str) -> String {
    let all = catalog(models_dir, true);
    if is_color {
        if let Some(m) = all.iter().find(|m| {
            m.installed
                && m.custom
                && m.file.to_ascii_lowercase().contains("illustrationjanai")
                && m.scale == 4
        }) {
            return m.id.clone();
        }
        if let Some(m) = all.iter().find(|m| {
            m.installed && m.custom && m.file.to_ascii_lowercase().contains("illustrationjanai")
        }) {
            return m.id.clone();
        }
    } else {
        if let Some(m) = all.iter().find(|m| {
            m.installed
                && m.custom
                && m.file.to_ascii_lowercase().contains("mangajanai")
                && (m.file.to_ascii_lowercase().contains("1200p")
                    || m.file.to_ascii_lowercase().contains("1400p")
                    || m.file.to_ascii_lowercase().contains("1600p")
                    || m.scale == 2)
        }) {
            return m.id.clone();
        }
        if let Some(m) = all
            .iter()
            .find(|m| m.installed && m.custom && m.file.to_ascii_lowercase().contains("mangajanai"))
        {
            return m.id.clone();
        }
    }
    fallback_id.to_string()
}

#[derive(Debug, Clone, Serialize)]
pub struct RifeInfo {
    pub code: &'static str,
    pub name: &'static str,
    pub file: &'static str,
    pub note: &'static str,
    pub installed: bool,
}

const RIFE: &[(&str, &str, &str, &str, &str)] = &[
    (
        "426",
        "RIFE 4.26",
        "rife_v4.26",
        "Основная модель: отличный баланс чёткости движения и скорости (Native GPU).",
        "Primary model: optimal balance of motion clarity and speed (Native GPU).",
    ),
    (
        "4262",
        "RIFE 4.26 Heavy",
        "rife_v4.26_heavy",
        "Усиленная модель v0.33 (16 каналов): максимум точности на сложных панорамах.",
        "Enhanced v0.33 Heavy model (16 channels): peak accuracy on complex anime pans.",
    ),
    (
        "4221",
        "RIFE 4.22 Lite",
        "rife_v4.22_lite",
        "Облегчённая модель (4 блока): максимальная скорость и минимум видеопамяти (Native GPU).",
        "Lightweight 4-block model: highest speed and lowest VRAM footprint (Native GPU).",
    ),
];

/// Upgrade legacy RIFE model codes (e.g. "4251" -> "4221").
pub fn normalize_rife_code(code: &str) -> &str {
    if code == "4251" {
        "4221"
    } else {
        code
    }
}

pub fn rife(rife_dir: &Path, en: bool) -> Vec<RifeInfo> {
    RIFE.iter()
        .map(|&(code, name, file, note_ru, note_en)| RifeInfo {
            code,
            name,
            file,
            note: if en { note_en } else { note_ru },
            installed: rife_dir.join(format!("{file}.onnx")).is_file(),
        })
        .collect()
}

pub fn rife_file(code: &str) -> Option<&'static str> {
    let norm = normalize_rife_code(code);
    RIFE.iter().find(|r| r.0 == norm).map(|r| r.2)
}

/// Default model for a source height: below 720p the SD model, else HD Balanced.
pub fn default_for_height(h: i64) -> &'static str {
    if h > 0 && h < 720 { "sd-compact" } else { "hd-balanced" }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_and_imports_custom_onnx_models() {
        let tmp = std::env::temp_dir().join(format!("aus-models-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(tmp.join("custom")).unwrap();
        let mut fake_onnx = vec![0x08, 0x09, 0x12, 0x07];
        fake_onnx.extend_from_slice(&[0u8; 80]);
        let ext_src = tmp.join("4x_CustomIllust_fp16.onnx");
        std::fs::write(&ext_src, &fake_onnx).unwrap();

        let rep = install_custom_onnx(&tmp, &[ext_src.to_string_lossy().into_owned()], true).unwrap();
        assert_eq!(rep.len(), 1);
        assert_eq!(rep[0].scale, 4);
        assert_eq!(rep[0].precision, "FP16");
        assert_eq!(rep[0].ir_version, 9);

        std::fs::write(tmp.join("1x_CleanDenoise_fp32.onnx"), &fake_onnx).unwrap();

        let cat = catalog(&tmp, true);
        let c4 = cat.iter().find(|m| m.id == "custom:custom/4x_CustomIllust_fp16").unwrap();
        assert_eq!(c4.scale, 4);
        assert_eq!(c4.precision, "FP16");
        assert!(c4.custom && c4.installed);

        let c1 = cat.iter().find(|m| m.id == "custom:1x_CleanDenoise_fp32").unwrap();
        assert_eq!(c1.scale, 1);
        assert_eq!(c1.precision, "FP32");

        remove_custom_onnx(&tmp, "custom:custom/4x_CustomIllust_fp16", true).unwrap();
        assert!(!tmp.join("custom/4x_CustomIllust_fp16.onnx").exists());
        assert!(resolve_model("custom:../outside", &tmp).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }
    #[test]
    fn custom_names_never_overwrite() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let names = ["мир", "кот", "мир"].map(|n| {
            let file = dir.join(format!("{n}.onnx"));
            let mut data = vec![8,9,18,7];
            data.resize(84,0);
            std::fs::write(&file,data).unwrap();
            file.to_string_lossy().into_owned()
        });
        let result=install_custom_onnx(&dir,&names,true).unwrap();
        assert_eq!(result.iter().map(|r| &r.id).collect::<std::collections::HashSet<_>>().len(),3);
        let _=std::fs::remove_dir_all(dir);
    }

}
