//! Feature #42: Direct `.cbz` manga volume upscaling (`CBZ` -> `CBZ` / `PDF`) with automatic
//! color-cover (`IllustrationJaNai`) vs grayscale-screentone (`MangaJaNai`) model routing
//! and `ComicInfo.xml` metadata preservation.
//! Feature #43: Numbered `PNG / WebP / TIFF` image sequence detection and output packaging.

use crate::components::safe_rel_path;
use crate::engine;
use crate::hw::Hardware;
use crate::models;
use crate::portable::PortablePaths;
use crate::probe::{self, MediaInfo};
use crate::proc;
use crate::settings::{AppSettings, RenderSettings};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tauri::AppHandle;

pub fn is_cbz_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cbz"))
}

pub(crate) fn has_pdf_trailer(path: &Path) -> bool {
    use std::io::{Seek, SeekFrom};
    let check = || -> Option<()> {
        let mut file = fs::File::open(path).ok()?;
        let size = file.metadata().ok()?.len();
        let mut signature = [0; 5];
        file.read_exact(&mut signature).ok()?;
        if &signature != b"%PDF-" { return None; }
        file.seek(SeekFrom::Start(size.saturating_sub(1024))).ok()?;
        let mut tail = Vec::new();
        file.take(1024).read_to_end(&mut tail).ok()?;
        let trailer = String::from_utf8_lossy(&tail);
        let (_, offset) = trailer.trim_end().strip_suffix("%%EOF")?.rsplit_once("startxref")?;
        let offset: u64 = offset.trim().parse().ok()?;
        (offset > 5 && offset < size).then_some(())
    };
    check().is_some()
}

fn is_archive_image(rel: &Path) -> bool {
    probe::is_image_path(rel)
}

const MAX_CBZ_ENTRIES: usize = 10_000;
const MAX_CBZ_ENTRY_BYTES: u64 = 128 * 1024 * 1024;
const MAX_CBZ_TOTAL_BYTES: u64 = 8 * 1024 * 1024 * 1024;

struct CbzEntry {
    index: usize,
    path: PathBuf,
    size: u64,
}

fn open_cbz(mut file: fs::File) -> Result<zip::ZipArchive<fs::File>, String> {
    let entries = zip::unstable::read::ZipIterable::try_new(&mut file, Default::default())
        .map_err(|e| e.to_string())?
        .len();
    if entries > MAX_CBZ_ENTRIES {
        return Err(format!("CBZ exceeds the limit of {MAX_CBZ_ENTRIES} entries."));
    }
    let archive = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
    if archive.len() != entries {
        return Err("CBZ contains duplicate or inconsistent directory entries.".into());
    }
    Ok(archive)
}

fn inspect_cbz(archive: &mut zip::ZipArchive<fs::File>) -> Result<Vec<CbzEntry>, String> {
    let mut entries = Vec::new();
    let mut names = HashSet::new();
    let mut total = 0u64;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().map_err(|e| e.to_string())?;
        let path = safe_rel_path(&name)?;
        if entry.unix_mode().is_some_and(|mode| mode & 0o170000 == 0o120000)
            || !names.insert(path.to_string_lossy().to_lowercase())
        {
            return Err(format!("CBZ contains a link or duplicate path: {}", path.display()));
        }
        let size = entry.size();
        total = total.saturating_add(size);
        if size > MAX_CBZ_ENTRY_BYTES || total > MAX_CBZ_TOTAL_BYTES {
            return Err(format!("CBZ exceeds the unpacked size limit at {}.", path.display()));
        }
        entries.push(CbzEntry { index, path, size });
    }
    entries.sort_by(|a, b| {
        probe::natural_cmp_pub(
            &a.path.to_string_lossy().to_lowercase(),
            &b.path.to_string_lossy().to_lowercase(),
        )
    });
    Ok(entries)
}

fn extract_cbz_entry(
    archive: &mut zip::ZipArchive<fs::File>,
    entry: &CbzEntry,
    destination: &Path,
) -> Result<(), String> {
    let source = archive
        .by_index_with_options(entry.index, zip::read::ZipReadOptions::new().enforce_header_consistency(true))
        .map_err(|e| e.to_string())?;
    let mut output = fs::File::create_new(destination).map_err(|e| e.to_string())?;
    let result = std::io::copy(&mut source.take(entry.size + 1), &mut output)
        .map_err(|e| e.to_string())
        .and_then(|written| {
            if written == entry.size {
                Ok(())
            } else {
                Err(format!("CBZ entry has an incorrect unpacked size: {}", entry.path.display()))
            }
        });
    drop(output);
    if result.is_err() {
        let _ = fs::remove_file(destination);
    }
    result
}

pub fn extract_cbz_preview_page(
    file: &Path,
    temp_dir: &Path,
) -> Result<PathBuf, String> {
    let mut archive = open_cbz(fs::File::open(file).map_err(|e| e.to_string())?)?;
    let entries = inspect_cbz(&mut archive)?;
    let first = entries.iter().find(|entry| is_archive_image(&entry.path))
        .ok_or("No image pages found inside CBZ archive.")?;
    let ext = first.path.extension().and_then(|x| x.to_str()).unwrap_or("jpg");
    let destination = temp_dir.join(format!("cbz_prev_{}.{ext}", uuid::Uuid::new_v4()));
    extract_cbz_entry(&mut archive, first, &destination)?;
    Ok(destination)
}

/// Probes a `.cbz` manga archive, reading page count and dimensions of the first page.
pub fn probe_cbz(ffprobe: &Path, file: &Path, en: bool) -> Result<MediaInfo, String> {
    let meta = fs::metadata(file).map_err(|e| e.to_string())?;
    let f = fs::File::open(file).map_err(|e| {
        if en {
            format!("Failed to open CBZ archive: {e}")
        } else {
            format!("Не удалось открыть архив CBZ: {e}")
        }
    })?;
    let mut zip = open_cbz(f).map_err(|e| {
        if en {
            format!("Invalid CBZ/ZIP archive: {e}")
        } else {
            format!("Повреждённый архив CBZ/ZIP: {e}")
        }
    })?;

    let entries = inspect_cbz(&mut zip)?;
    let mut images = entries.iter().filter(|entry| is_archive_image(&entry.path));
    let Some(first) = images.next() else {
        return Err(if en {
            "CBZ archive contains no supported manga pages (PNG/JPG/WebP/BMP/TIFF).".into()
        } else {
            "В архиве CBZ не найдено страниц манги (PNG/JPG/WebP/BMP/TIFF).".into()
        });
    };

    let ext = first.path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("jpg");
    let tmp_page = std::env::temp_dir().join(format!("aus_cbz_probe_{}.{ext}", uuid::Uuid::new_v4()));
    extract_cbz_entry(&mut zip, first, &tmp_page)?;
    let page_probe = probe::probe(ffprobe, &tmp_page, en);
    let _ = fs::remove_file(&tmp_page);
    let mut m = page_probe?;

    m.path = file.to_string_lossy().into_owned();
    m.file_name = file
        .file_name()
        .map(|x| x.to_string_lossy().into_owned())
        .unwrap_or_default();
    m.container = "cbz".into();
    m.size_bytes = meta.len();
    m.duration_ms = None;
    m.is_image = true;
    m.is_cbz = true;
    m.pages_count = Some(1 + images.count() as u32);
    Ok(m)
}

/// Classifies an RGB buffer (`rgb24`, `3 * N` bytes) as colorful (`true`) vs grayscale/screentone (`false`).
pub fn is_rgb24_colorful(rgb: &[u8]) -> bool {
    let pixels = rgb.len() / 3;
    if pixels == 0 {
        return false;
    }
    let mut colorful_px = 0usize;
    for chunk in rgb.chunks_exact(3) {
        let r = chunk[0] as i32;
        let g = chunk[1] as i32;
        let b = chunk[2] as i32;
        let hi = r.max(g).max(b);
        let lo = r.min(g).min(b);
        if hi - lo >= 26 && hi >= 32 {
            colorful_px += 1;
        }
    }
    (colorful_px * 100) / pixels >= 4
}

fn classify_page_color(ffmpeg: &Path, page_path: &Path) -> bool {
    let Ok(out) = proc::std_command(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-i",
            &page_path.to_string_lossy(),
            "-frames:v",
            "1",
            "-vf",
            "scale=64:64:flags=fast_bilinear",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgb24",
            "pipe:1",
        ])
        .output()
    else {
        return false;
    };
    is_rgb24_colorful(&out.stdout)
}

/// Upscales a `.cbz` archive page-by-page into either `.cbz` or `.pdf`.
#[allow(clippy::too_many_arguments)]
pub async fn run_cbz_volume<F>(
    paths: &PortablePaths,
    hw: &Hardware,
    render: &RenderSettings,
    app_cfg: &AppSettings,
    cbz_input: &Path,
    out_partial: &Path,
    app_opt: Option<(&AppHandle, &str)>,
    cancelled: &Arc<AtomicBool>,
    mut on_page: F,
) -> Result<(), String>
where
    F: FnMut(usize, usize),
{
    let en = crate::settings::is_english(&app_cfg.language);
    let work_dir = paths.temp.join(format!("cbz_{}", uuid::Uuid::new_v4()));
    let in_dir = work_dir.join("in");
    let out_dir = work_dir.join("out");
    fs::create_dir_all(&in_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;

    // 1. Unpack CBZ safely
    let (page_rels, meta_rels) = {
        let cbz_in = cbz_input.to_path_buf();
        let in_d = in_dir.clone();
        let cancelled = cancelled.clone();
        let extracted = tokio::task::spawn_blocking(move || -> Result<(Vec<PathBuf>, Vec<PathBuf>), String> {
            let f = fs::File::open(&cbz_in).map_err(|e| e.to_string())?;
            let mut z = open_cbz(f).map_err(|e| format!("CBZ error: {e}"))?;
            let mut imgs = Vec::new();
            let mut metas = Vec::new();
            let entries = inspect_cbz(&mut z)?;
            let total_bytes = entries.iter().map(|entry| entry.size).sum();
            if proc::free_space(&in_d).is_some_and(|available| available < total_bytes) {
                return Err("Not enough disk space to unpack the CBZ.".into());
            }
            for entry in entries {
                if cancelled.load(Ordering::SeqCst) {
                    return Err("cancelled".into());
                }
                let rel = &entry.path;
                let dst = in_d.join(&rel);
                if let Some(p) = dst.parent() {
                    fs::create_dir_all(p).map_err(|e| e.to_string())?;
                }
                extract_cbz_entry(&mut z, &entry, &dst)?;
                if is_archive_image(&rel) {
                    imgs.push(entry.path);
                } else {
                    metas.push(entry.path);
                }
            }
            Ok((imgs, metas))
        })
        .await
        .map_err(|e| e.to_string())?;

        match extracted {
            Ok((imgs, metas)) => (imgs, metas),
            Err(e) => {
                let _ = fs::remove_dir_all(&work_dir);
                return Err(e);
            }
        }
    };

    let total = page_rels.len();
    let base_fallback_model = render
        .chain
        .first()
        .map(|s| s.model.clone())
        .unwrap_or_else(|| "hd-balanced".into());

    let want_pdf = render.manga_format == "pdf";
    let page_ext = if want_pdf {
        "png"
    } else if render.image_format == "webp" {
        "webp"
    } else {
        "png"
    };

    let mut out_pages: Vec<(PathBuf, PathBuf)> = Vec::with_capacity(total);
    for (idx, rel) in page_rels.iter().enumerate() {
        if cancelled.load(Ordering::SeqCst) {
            let _ = fs::remove_dir_all(&work_dir);
            return Err("cancelled".into());
        }
        on_page(idx + 1, total);

        let src_page = in_dir.join(rel);
        let ff = paths.ffmpeg_exe();
        let fp = paths.ffprobe_exe();
        let sp_cl = src_page.clone();
        let probed_res = tokio::task::spawn_blocking(move || {
            let pm = probe::probe(&fp, &sp_cl, en)?;
            let is_col = classify_page_color(&ff, &sp_cl);
            Ok::<(bool, MediaInfo), String>((is_col, pm))
        })
        .await
        .map_err(|e| e.to_string())?;

        let (is_color, page_media) = match probed_res {
            Ok(v) => v,
            Err(e) => {
                let _ = fs::remove_dir_all(&work_dir);
                return Err(e);
            }
        };

        let mut page_render = render.clone();
        page_render.image_format = page_ext.into();
        if page_render.auto_model && !page_render.chain.is_empty() {
            let picked = models::best_art_or_manga_model(&paths.models, is_color, &base_fallback_model);
            page_render.auto_model = false;
            page_render.chain[0].model = picked;
        }
        let page_plan = engine::plan(&page_render, app_cfg, &page_media, paths, hw);
        if !page_plan.errors.is_empty() {
            let _ = fs::remove_dir_all(&work_dir);
            return Err(page_plan.errors.join("; "));
        }

        let rel_with_ext = rel.with_extension(page_ext);
        let dst_page = out_dir.join(&rel_with_ext);
        if let Some(parent) = dst_page.parent() {
            let _ = fs::create_dir_all(parent);
        }

        if let Err(e) = crate::jobs::run_standalone_image(
            paths,
            &page_render,
            app_cfg,
            &page_media,
            &page_plan,
            &dst_page,
            app_opt,
            Some(cancelled),
        )
        .await
        {
            let _ = fs::remove_dir_all(&work_dir);
            return Err(e);
        }
        out_pages.push((rel_with_ext, dst_page));
    }

    // 2. Package output into CBZ or PDF
    let ff = paths.ffmpeg_exe();
    let out_p = out_partial.to_path_buf();
    let in_d = in_dir.clone();
    let pack_res = tokio::task::spawn_blocking(move || -> Result<(), String> {
        if want_pdf {
            write_pages_to_pdf(&ff, &out_pages, &out_p)
        } else {
            write_pages_to_cbz(&out_pages, &in_d, &meta_rels, &out_p)
        }
    })
    .await
    .map_err(|e| e.to_string())?;

    let _ = fs::remove_dir_all(&work_dir);
    pack_res
}

fn write_pages_to_cbz(
    pages: &[(PathBuf, PathBuf)],
    in_dir: &Path,
    meta_rels: &[PathBuf],
    out_cbz: &Path,
) -> Result<(), String> {
    let f = fs::File::create(out_cbz).map_err(|e| e.to_string())?;
    let mut zw = zip::ZipWriter::new(f);
    let stored = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    for rel in meta_rels {
        let src = in_dir.join(rel);
        if src.is_file() {
            let name = rel.to_string_lossy().replace('\\', "/");
            zw.start_file(name, deflated).map_err(|e| e.to_string())?;
            let mut rf = fs::File::open(src).map_err(|e| e.to_string())?;
            std::io::copy(&mut rf, &mut zw).map_err(|e| e.to_string())?;
        }
    }
    for (rel, path) in pages {
        let name = rel.to_string_lossy().replace('\\', "/");
        zw.start_file(name, stored).map_err(|e| e.to_string())?;
        let mut rf = fs::File::open(path).map_err(|e| e.to_string())?;
        std::io::copy(&mut rf, &mut zw).map_err(|e| e.to_string())?;
    }
    zw.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Converts each upscaled page to high-quality JPEG (`-q:v 2`) and writes a standard PDF 1.4 file
/// with direct `/DCTDecode` image streams (zero external PDF library dependencies).
pub fn write_jpeg_buffers_to_pdf(jpegs: &[(u32, u32, Vec<u8>)], out_pdf: &Path) -> Result<(), String> {
    if jpegs.is_empty() {
        return Err("No pages to write to PDF.".into());
    }
    // Object layout:
    // 1 = Catalog, 2 = Pages
    // For page i (0..N): img_obj = 3 + i*3, content_obj = 4 + i*3, page_obj = 5 + i*3
    let n = jpegs.len();
    let total_objs = 2 + n * 3;
    let mut buf: Vec<u8> = Vec::with_capacity(jpegs.iter().map(|j| j.2.len() + 512).sum());
    buf.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let mut offsets = vec![0usize; total_objs + 1];

    // Obj 1: Catalog
    offsets[1] = buf.len();
    buf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    // Obj 2: Pages
    offsets[2] = buf.len();
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 5 + i * 3)).collect();
    let pages_str = format!(
        "2 0 obj\n<< /Type /Pages /Count {n} /Kids [{}] >>\nendobj\n",
        kids.join(" ")
    );
    buf.extend_from_slice(pages_str.as_bytes());

    for (i, (w, h, jpg)) in jpegs.iter().enumerate() {
        let img_id = 3 + i * 3;
        let cnt_id = 4 + i * 3;
        let pg_id = 5 + i * 3;
        let pw = 595.28_f64;
        let ph = (pw * (*h as f64 / (*w).max(1) as f64)).max(72.0);

        // Image XObject
        offsets[img_id] = buf.len();
        let img_hdr = format!(
            "{img_id} 0 obj\n<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n",
            jpg.len()
        );
        buf.extend_from_slice(img_hdr.as_bytes());
        buf.extend_from_slice(jpg);
        buf.extend_from_slice(b"\nendstream\nendobj\n");

        // Content stream
        let content = format!("q {pw:.2} 0 0 {ph:.2} 0 0 cm /Im0 Do Q\n");
        offsets[cnt_id] = buf.len();
        let cnt_hdr = format!(
            "{cnt_id} 0 obj\n<< /Length {} >>\nstream\n{content}endstream\nendobj\n",
            content.len()
        );
        buf.extend_from_slice(cnt_hdr.as_bytes());

        // Page object
        offsets[pg_id] = buf.len();
        let pg_str = format!(
            "{pg_id} 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {pw:.2} {ph:.2}] /Resources << /XObject << /Im0 {img_id} 0 R >> >> /Contents {cnt_id} 0 R >>\nendobj\n"
        );
        buf.extend_from_slice(pg_str.as_bytes());
    }

    let xref_pos = buf.len();
    buf.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", total_objs + 1).as_bytes());
    for off in offsets.iter().skip(1) {
        buf.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    buf.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref_pos}\n%%EOF\n",
            total_objs + 1
        )
        .as_bytes(),
    );

    let mut f = fs::File::create(out_pdf).map_err(|e| e.to_string())?;
    f.write_all(&buf).map_err(|e| e.to_string())
}

fn write_pages_to_pdf(ffmpeg: &Path, pages: &[(PathBuf, PathBuf)], out_pdf: &Path) -> Result<(), String> {
    let mut jpegs = Vec::with_capacity(pages.len());
    for (_, p) in pages {
        let out = proc::std_command(ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-i",
                &p.to_string_lossy(),
                "-frames:v",
                "1",
                "-pix_fmt",
                "yuvj420p",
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
        if !out.status.success() || out.stdout.is_empty() {
            return Err("Failed to encode manga page for PDF.".into());
        }
        let (w, h) = crate::preview::jpeg_size(&out.stdout);
        jpegs.push((w.max(1), h.max(1), out.stdout));
    }
    write_jpeg_buffers_to_pdf(&jpegs, out_pdf)
}

// ── Feature #43: Numbered Image Sequence Detection (`frame_0001.png .. frame_1500.png`) ──

#[derive(Debug, Clone)]
pub struct SequenceSpec {
    pub pattern: String,
    pub start_number: u32,
    pub frame_count: u32,
    pub first_file: PathBuf,
    pub files: Vec<PathBuf>,
    pub total_bytes: u64,
    pub display_name: String,
}

fn split_stem_trailing_digits(stem: &str) -> Option<(&str, usize, u32)> {
    let bytes = stem.as_bytes();
    let mut d_start = bytes.len();
    while d_start > 0 && bytes[d_start - 1].is_ascii_digit() {
        d_start -= 1;
    }
    let digits = &stem[d_start..];
    if digits.len() < 2 || digits.len() > 8 {
        return None;
    }
    let num: u32 = digits.parse().ok()?;
    Some((&stem[..d_start], digits.len(), num))
}

pub fn detect_folder_sequence(dir: &Path) -> Option<SequenceSpec> {
    let rd = fs::read_dir(dir).ok()?;
    // Key: (prefix, digit_width, ext_lower) -> Vec<(num, PathBuf, bytes)>
    let mut groups: HashMap<(String, usize, String), Vec<(u32, PathBuf, u64)>> = HashMap::new();
    for e in rd.flatten() {
        let p = e.path();
        if !p.is_file() || !probe::is_image_path(&p) {
            continue;
        }
        let Some(ext) = p.extension().and_then(|x| x.to_str()) else { continue };
        let Some(stem) = p.file_stem().and_then(|x| x.to_str()) else { continue };
        let Some((prefix, width, num)) = split_stem_trailing_digits(stem) else { continue };
        let sz = e.metadata().map(|m| m.len()).unwrap_or(0);
        groups
            .entry((prefix.to_string(), width, ext.to_ascii_lowercase()))
            .or_default()
            .push((num, p, sz));
    }

    let ((prefix, width, ext), mut items) = groups
        .into_iter()
        .filter(|(_, v)| v.len() >= 4)
        .max_by_key(|(_, v)| v.len())?;
    items.sort_by_key(|(n, _, _)| *n);

    // Check contiguous run from the first frame
    let start_number = items[0].0;
    let mut contiguous = 0u32;
    let mut total_bytes = 0u64;
    for (idx, (num, _, sz)) in items.iter().enumerate() {
        if *num == start_number + idx as u32 {
            contiguous += 1;
            total_bytes += *sz;
        } else {
            break;
        }
    }
    if contiguous < 4 {
        return None;
    }

    let first_file = items[0].1.clone();
    let escaped_prefix = prefix.replace('%', "%%");
    let pattern_file = if width >= 2 {
        format!("{escaped_prefix}%0{width}d.{ext}")
    } else {
        format!("{escaped_prefix}%d.{ext}")
    };
    let pattern = dir.join(&pattern_file).to_string_lossy().into_owned();
    let folder_name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Sequence");
    let display_name = format!("{folder_name} [{pattern_file}, {contiguous}f]");

    Some(SequenceSpec {
        pattern,
        start_number,
        frame_count: contiguous,
        first_file,
        files: items.into_iter().take(contiguous as usize).map(|(_, path, _)| path).collect(),
        total_bytes,
        display_name,
    })
}

pub fn probe_image_sequence(
    ffprobe: &Path,
    dir: &Path,
    fps: u32,
    en: bool,
) -> Result<MediaInfo, String> {
    let spec = detect_folder_sequence(dir).ok_or_else(|| {
        if en {
            "No contiguous numbered image sequence (e.g. frame_0001.png .. frame_0100.png) was found in this folder.".to_string()
        } else {
            "В выбранной папке не найдено непрерывной нумерованной секвенции кадров (например frame_0001.png .. frame_0100.png).".to_string()
        }
    })?;
    let mut m = probe::probe(ffprobe, &spec.first_file, en)?;
    let fps_clamped = fps.clamp(1, 240) as i64;
    m.path = dir.to_string_lossy().into_owned();
    m.file_name = spec.display_name;
    m.container = "image2".into();
    m.size_bytes = spec.total_bytes;
    m.duration_ms = Some(((spec.frame_count as f64 / fps_clamped as f64) * 1000.0).round() as u64);
    m.is_image = false;
    m.is_sequence = true;
    m.sequence_pattern = Some(spec.pattern);
    m.sequence_start = Some(spec.start_number);
    if let Some(v) = m.video.as_mut() {
        v.fps_num = fps_clamped;
        v.fps_den = 1;
        v.avg_fps_num = fps_clamped;
        v.avg_fps_den = 1;
        v.frames = Some(spec.frame_count as i64);
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cbz_preview_selects_first_natural_page_and_rejects_duplicate_paths() {
        let tmp = std::env::temp_dir().join(format!("aus_cbz_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        let archive = tmp.join("pages.cbz");
        let options = zip::write::SimpleFileOptions::default();
        let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        writer.start_file("pages/10.png", options).unwrap();
        writer.write_all(b"second page").unwrap();
        writer.start_file("pages/2.png", options).unwrap();
        writer.write_all(b"first page").unwrap();
        writer.finish().unwrap();
        let preview = extract_cbz_preview_page(&archive, &tmp).unwrap();
        assert_eq!(fs::read(preview).unwrap(), b"first page");

        let mut writer = zip::ZipWriter::new(fs::File::create(&archive).unwrap());
        writer.start_file("pages/2.png", options).unwrap();
        writer.start_file("Pages/2.png", options).unwrap();
        writer.finish().unwrap();
        assert!(extract_cbz_preview_page(&archive, &tmp).unwrap_err().contains("duplicate"));
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn classifies_color_vs_grayscale_and_writes_valid_pdf() {
        // Grayscale pixels
        let gray = vec![120u8, 120, 120, 40, 42, 41, 220, 220, 220];
        assert!(!is_rgb24_colorful(&gray));
        // Vivid RGB pixels
        let mut vivid = Vec::new();
        for _ in 0..20 {
            vivid.extend_from_slice(&[240, 40, 80]);
        }
        assert!(is_rgb24_colorful(&vivid));

        let tmp = std::env::temp_dir().join(format!("aus_pdf_{}.pdf", uuid::Uuid::new_v4()));
        write_jpeg_buffers_to_pdf(&[(800, 1200, vec![0xFF, 0xD8, 0xFF, 0xD9])], &tmp).unwrap();
        let bytes = fs::read(&tmp).unwrap();
        assert!(bytes.starts_with(b"%PDF-1.4"));
        assert!(String::from_utf8_lossy(&bytes).contains("%%EOF"));
        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn detects_numbered_frame_sequences() {
        let tmp = std::env::temp_dir().join(format!("aus_seq_{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&tmp).unwrap();
        for i in 1..=6 {
            fs::write(tmp.join(format!("cutA_{i:04}.png")), b"1234").unwrap();
        }
        let spec = detect_folder_sequence(&tmp).unwrap();
        assert_eq!(spec.start_number, 1);
        assert_eq!(spec.frame_count, 6);
        assert!(spec.pattern.ends_with("cutA_%04d.png"));
        let _ = fs::remove_dir_all(&tmp);
    }
}
