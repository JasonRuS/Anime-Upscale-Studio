//! Wave 3 & Wave 4 studio media intelligence & creative exporters:
//! - #26 Smart Auto-CRF / CQ Bitrate Optimizer (`optimize_crf_quality`)
//! - #29 Standalone `NCOP` / `NCED` Chapter Extractor (`extract_oped_clips`)
//! - #34 Pre-Flight Season Batch Matrix & Corruption Scanner (`preflight_batch_check`)
//! - #35 1-Click Release Sheet Generator (`Markdown` / `BBCode` / `HTML`)
//! - #38 Best-Frame 4K/8K Wallpaper Hunter (`hunt_best_wallpapers`)
//! - #39 Seamless Loop Live Wallpaper Exporter (`Wallpaper Engine` + `Lively Wallpaper`)

use crate::advisor::parse_ssim_psnr_stderr;
use crate::components::sha256_file;
use crate::engine;
use crate::hw::Hardware;
use crate::jobs::Job;
use crate::models;
use crate::portable::{atomic_write, PortablePaths};
use crate::probe::{self, MediaInfo};
use crate::proc;
use crate::settings::{AppSettings, RenderSettings};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

// ── #26: Smart Auto-CRF / CQ Bitrate Optimizer ──

#[derive(Debug, Clone, Serialize)]
pub struct CrfOptimizationResult {
    pub recommended_quality: u32,
    pub est_kbps: u32,
    pub ssim: f64,
    pub psnr_db: f64,
    pub vmaf: Option<f64>,
    pub summary: String,
}

pub fn optimize_crf_quality(
    paths: &PortablePaths,
    media: &MediaInfo,
    render: &RenderSettings,
    target_vmaf: Option<f64>,
    en: bool,
) -> Result<CrfOptimizationResult, String> {
    let ffmpeg = paths.ffmpeg_exe();
    if !ffmpeg.is_file() {
        return Err(if en { "FFmpeg not installed.".into() } else { "FFmpeg не установлен.".into() });
    }
    if media.is_image {
        return Err(if en {
            "Auto-CRF applies to video files only.".into()
        } else {
            "Автоподбор CRF/CQ применяется только к видеофайлам.".into()
        });
    }
    let enc_name = render.encode.encoder.as_str();
    if matches!(enc_name, "ffv1" | "prores_ks" | "dnxhd") {
        return Err(if en {
            "Selected editing/archival codec uses fixed studio quality.".into()
        } else {
            "Выбранный монтажный/архивный кодек использует фиксированный профиль качества.".into()
        });
    }

    let dur_s = (media.duration_ms.unwrap_or(60_000) as f64 / 1000.0).max(2.0);
    let seeks: Vec<f64> = if dur_s >= 18.0 {
        vec![dur_s * 0.22, dur_s * 0.52, dur_s * 0.78]
    } else {
        vec![(dur_s * 0.25).max(0.0)]
    };

    let work_dir = paths.temp.join(format!("autocrf_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&work_dir).map_err(|e| e.to_string())?;

    // Extract 1.2s representative reference clip(s) concatenated into ref.mkv (scaled to target or 1080p max for speed)
    let mut parts = Vec::new();
    for (idx, ss) in seeks.iter().enumerate() {
        let seg = work_dir.join(format!("ref_{idx}.mkv"));
        let res = proc::std_command(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-ss",
                &format!("{ss:.2}"),
                "-t",
                "1.2",
                "-i",
                &media.path,
                "-map",
                "0:v:0",
                "-an",
                "-sn",
                "-vf",
                "scale='min(1920,trunc(iw/2)*2)':-2:flags=lanczos,format=yuv420p10le",
                "-c:v",
                "ffv1",
                "-level",
                "3",
                &seg.to_string_lossy(),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if res.status.success() && seg.is_file() {
            parts.push(seg);
        }
    }
    if parts.is_empty() {
        let _ = fs::remove_dir_all(&work_dir);
        return Err(if en {
            "Failed to sample video scenes for CRF probe.".into()
        } else {
            "Не удалось извлечь тестовые сцены для подбора качества.".into()
        });
    }

    let ref_mkv = if parts.len() == 1 {
        parts[0].clone()
    } else {
        let list_txt = work_dir.join("list.txt");
        let body: String = parts
            .iter()
            .map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''")))
            .collect();
        let _ = fs::write(&list_txt, body);
        let merged = work_dir.join("ref_merged.mkv");
        let _ = proc::std_command(&ffmpeg)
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
                &merged.to_string_lossy(),
            ])
            .output();
        if merged.is_file() {
            merged
        } else {
            parts[0].clone()
        }
    };

    let sample_dur_s = 1.2 * (parts.len() as f64);
    let is_av1 = enc_name.contains("av1");
    let candidates: &[u32] = if is_av1 {
        &[18, 22, 25, 28, 31]
    } else {
        &[14, 17, 19, 21, 24]
    };

    let pix_ff = if render.encode.pix_fmt.ends_with("10") {
        "yuv420p10le"
    } else {
        "yuv420p"
    };

    let mut chosen = None;
    let vmaf_goal = target_vmaf;

    for &q in candidates {
        let mut test_enc = render.encode.clone();
        test_enc.rate_mode = "quality".into();
        test_enc.quality = q;
        // Use fast representative preset for CPU encoders so probe finishes in ~2 seconds
        if test_enc.encoder == "libx265" || test_enc.encoder == "libx264" {
            test_enc.preset = "fast".into();
        } else if test_enc.encoder == "libsvtav1" {
            test_enc.preset = "8".into();
        }
        let vq = engine::vquality_with_grain(&test_enc, 0, None, None);
        let probe_out = work_dir.join(format!("probe_q{q}.mkv"));
        let mut ff_args: Vec<String> = vec![
            "-hide_banner".into(),
            "-loglevel".into(),
            "error".into(),
            "-y".into(),
            "-i".into(),
            ref_mkv.to_string_lossy().into_owned(),
            "-c:v".into(),
            test_enc.encoder.clone(),
            "-pix_fmt".into(),
            pix_ff.into(),
        ];
        ff_args.extend(vq.split_whitespace().map(str::to_string));
        ff_args.push(probe_out.to_string_lossy().into_owned());

        let Ok(enc_out) = proc::std_command(&ffmpeg).args(&ff_args).output() else {
            continue;
        };
        if !enc_out.status.success() || !probe_out.is_file() {
            continue;
        }
        let sz = fs::metadata(&probe_out).map(|m| m.len()).unwrap_or(0);
        // Empirical estimate for an upscaled encode, independent of source dimensions.
        let scale_mult = if render.upscale_enabled { 2.4 } else { 1.0 };
        let est_kbps = (((sz as f64 * 8.0) / 1000.0 / sample_dur_s) * scale_mult).round() as u32;

        let mut measured_vmaf: Option<f64> = None;
        if vmaf_goal.is_some() {
            let vmaf_json = format!("vmaf_q{q}.json");
            let vmaf_file = work_dir.join(&vmaf_json);
            let _ = fs::remove_file(&vmaf_file);
            let lavfi = format!(
                "[0:v]format=yuv420p,setpts=PTS-STARTPTS[d];[1:v]format=yuv420p,setpts=PTS-STARTPTS[r];[d][r]libvmaf=n_threads=4:log_fmt=json:log_path={vmaf_json}"
            );
            if proc::std_command(&ffmpeg)
                .current_dir(&work_dir)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-i",
                    &probe_out.to_string_lossy(),
                    "-i",
                    &ref_mkv.to_string_lossy(),
                    "-lavfi",
                    &lavfi,
                    "-f",
                    "null",
                    "-",
                ])
                .status()
                .is_ok_and(|s| s.success())
                && vmaf_file.is_file()
            {
                if let Ok(raw) = fs::read_to_string(&vmaf_file) {
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                        if let Some(vm) = val.pointer("/pooled_metrics/vmaf/mean").and_then(|x| x.as_f64()) {
                            measured_vmaf = Some((vm * 100.0).round() / 100.0);
                        }
                    }
                }
            }
        }

        let metric_out = proc::std_command(&ffmpeg)
            .args([
                "-hide_banner",
                "-nostats",
                "-i",
                &probe_out.to_string_lossy(),
                "-i",
                &ref_mkv.to_string_lossy(),
                "-filter_complex",
                "[0:v]format=yuv420p,split[a1][a2];[1:v]format=yuv420p,split[b1][b2];[a1][b1]ssim;[a2][b2]psnr",
                "-f",
                "null",
                "-",
            ])
            .output();
        if let Some(mo) = metric_out.ok().filter(|o| o.status.success()) {
            let (ssim_opt, psnr_opt) = parse_ssim_psnr_stderr(&String::from_utf8_lossy(&mo.stderr));
            if let Some((ssim, psnr)) = accepted_metrics(ssim_opt, psnr_opt, vmaf_goal, measured_vmaf) {
                chosen = Some((q, est_kbps.max(400), ssim, psnr, measured_vmaf));
            }
        }
    }

    let _ = fs::remove_dir_all(&work_dir);
    let chosen = chosen.ok_or_else(|| if en { "No valid measurement met the quality target".to_string() }
        else { "Нет успешных измерений, соответствующих заданному качеству".to_string() })?;
    let q_lbl = engine::quality_label(enc_name);
    let vmaf_tag = chosen.4.map(|v| format!("VMAF {v:.2}, ")).unwrap_or_default();
    let summary = if en {
        format!(
            "Optimal {q_lbl} {} selected ({vmaf_tag}SSIM {:.4}, PSNR {:.1} dB, est. ~{:.1} Mbps)",
            chosen.0,
            chosen.2,
            chosen.3,
            chosen.1 as f64 / 1000.0
        )
    } else {
        format!(
            "Подобран оптимум {q_lbl} {} ({vmaf_tag}SSIM {:.4}, PSNR {:.1} дБ, ~{:.1} Мбит/с)",
            chosen.0,
            chosen.2,
            chosen.3,
            chosen.1 as f64 / 1000.0
        )
    };
    Ok(CrfOptimizationResult {
        recommended_quality: chosen.0,
        est_kbps: chosen.1,
        ssim: chosen.2,
        psnr_db: chosen.3,
        vmaf: chosen.4,
        summary,
    })
}

// ── #29: Standalone OP / ED (`NCOP` / `NCED`) Extractor ──

#[derive(Debug, Clone, Serialize)]
pub struct OpEdExtractItem {
    pub source_file: String,
    pub role: String,
    pub output_path: String,
    pub duration_sec: f64,
}

pub fn extract_oped_clips(
    ffmpeg: &Path,
    media_list: &[MediaInfo],
    out_dir_override: &str,
    en: bool,
) -> Result<Vec<OpEdExtractItem>, String> {
    if !ffmpeg.is_file() {
        return Err(if en { "FFmpeg not installed.".into() } else { "FFmpeg не установлен.".into() });
    }
    let mut extracted = Vec::new();
    for m in media_list {
        if m.is_image {
            continue;
        }
        let opeds = probe::detect_oped_chapters(&m.chapters_list);
        if opeds.is_empty() {
            continue;
        }
        let src_path = Path::new(&m.path);
        let stem = src_path.file_stem().and_then(|s| s.to_str()).unwrap_or("Episode");
        let dst_dir = if !out_dir_override.trim().is_empty() {
            PathBuf::from(out_dir_override.trim())
        } else {
            src_path.parent().unwrap_or_else(|| Path::new(".")).join("OP_ED")
        };
        fs::create_dir_all(&dst_dir).map_err(|e| e.to_string())?;

        for (s0, s1, role) in opeds {
            if role == "Preview" {
                continue;
            }
            let dur = (s1 - s0).max(1.0);
            let out_file = clip_path(&dst_dir, &stem, &role);
            let res = proc::std_command(ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-n",
                    "-ss",
                    &format!("{s0:.3}"),
                    "-t",
                    &format!("{dur:.3}"),
                    "-i",
                    &m.path,
                    "-map",
                    "0:v:0",
                    "-map",
                    "0:a?",
                    "-map",
                    "0:s?",
                    "-map",
                    "0:t?",
                    "-c",
                    "copy",
                    "-avoid_negative_ts",
                    "make_zero",
                    &out_file.to_string_lossy(),
                ])
                .output()
                .map_err(|e| e.to_string())?;
            if !res.status.success() || !out_file.is_file() { return Err(String::from_utf8_lossy(&res.stderr).into_owned()); }
            {
                extracted.push(OpEdExtractItem {
                    source_file: m.file_name.clone(),
                    role: role.to_string(),
                    output_path: out_file.to_string_lossy().into_owned(),
                    duration_sec: dur,
                });
            }
        }
    }

    if extracted.is_empty() {
        return Err(if en {
            "No named OP / Opening or ED / Ending chapters were found in the selected MKV files.".into()
        } else {
            "В выбранных файлах не найдено размеченных глав OP / Opening или ED / Ending.".into()
        });
    }
    Ok(extracted)
}

// ── #34: Pre-Flight Season Batch Matrix & Source Corruption Scanner ──

#[derive(Debug, Clone, Serialize)]
pub struct PreflightRow {
    pub file_name: String,
    pub episode_tag: String,
    pub source_res: String,
    pub target_output: String,
    pub exists_will_skip: bool,
    pub audio_count: usize,
    pub subtitle_count: usize,
    pub attachment_count: usize,
    pub oped_chapters: Vec<String>,
    pub integrity_ok: bool,
    pub integrity_error: Option<String>,
}

pub fn preflight_batch_check(
    paths: &PortablePaths,
    hw: &Hardware,
    app_cfg: &AppSettings,
    render: &RenderSettings,
    media_list: &[MediaInfo],
    scan_corruption: bool,
) -> Vec<PreflightRow> {
    let ffmpeg = paths.ffmpeg_exe();
    let en = crate::settings::is_english(&app_cfg.language);
    let profiles = crate::settings::load_profiles(paths, en);
    let mut reserved = Vec::new();
    let mut rows = Vec::with_capacity(media_list.len());

    for m in media_list {
        let base_r = crate::settings::match_routing_rule(m, app_cfg, &profiles, render)
            .map(|(_, r)| r)
            .unwrap_or_else(|| render.clone());
        let eff_r = crate::settings::apply_episode_override(&base_r, m);
        let pl = engine::plan(&eff_r, app_cfg, m, paths, hw);
        let existing = crate::jobs::existing_output(paths, &eff_r, m, &pl, en);
        let exists_will_skip = existing.is_some();
        let out_path = if let Some(path) = existing {
            path
        } else {
            let p = engine::output_path(&eff_r, m, &pl, &reserved)
                .unwrap_or_else(|_| PathBuf::from(&m.file_name));
            reserved.push(p.clone());
            p
        };

        let oped_chapters: Vec<String> = probe::detect_oped_chapters(&m.chapters_list)
            .into_iter()
            .map(|(s0, s1, role)| format!("{role} ({:.0}..{:.0}s)", s0, s1))
            .collect();

        let (mut integrity_ok, mut integrity_error) = (pl.errors.is_empty(), None);
        if !pl.errors.is_empty() {
            integrity_error = Some(pl.errors.join("; "));
        } else if scan_corruption && ffmpeg.is_file() && !m.is_cbz && !m.is_sequence {
            // Fast header + tail stream demux check
            let head_chk = proc::std_command(&ffmpeg)
                .args([
                    "-v",
                    "error",
                    "-xerror",
                    "-t",
                    "5",
                    "-i",
                    &m.path,
                    "-map",
                    "0:v:0",
                    "-map",
                    "0:a?",
                    "-c",
                    "copy",
                    "-f",
                    "null",
                    "-",
                ])
                .output();
            if let Ok(ho) = head_chk {
                if !ho.status.success() {
                    integrity_ok = false;
                    integrity_error = Some(
                        String::from_utf8_lossy(&ho.stderr)
                            .lines()
                            .next()
                            .unwrap_or("Corrupt container header")
                            .to_string(),
                    );
                }
            }
            if integrity_ok {
                if let Some(dur_ms) = m.duration_ms.filter(|&d| d > 12_000) {
                    let tail_ss = (dur_ms as f64 / 1000.0 - 4.0).max(0.0);
                    if let Ok(to) = proc::std_command(&ffmpeg)
                        .args([
                            "-v",
                            "error",
                            "-xerror",
                            "-ss",
                            &format!("{tail_ss:.2}"),
                            "-i",
                            &m.path,
                            "-map",
                            "0:v:0",
                            "-c",
                            "copy",
                            "-f",
                            "null",
                            "-",
                        ])
                        .output()
                    {
                        if !to.status.success() {
                            integrity_ok = false;
                            integrity_error = Some(
                                String::from_utf8_lossy(&to.stderr)
                                    .lines()
                                    .next()
                                    .unwrap_or("Truncated end of file")
                                    .to_string(),
                            );
                        }
                    }
                }
            }
        }

        let source_res = if let Some(v) = &m.video {
            if m.is_cbz {
                format!("{}×{} ({}p)", v.width, v.height, m.pages_count.unwrap_or(0))
            } else {
                format!("{}×{}", v.width, v.height)
            }
        } else {
            "-".into()
        };

        rows.push(PreflightRow {
            file_name: m.file_name.clone(),
            episode_tag: if m.is_image {
                if m.is_cbz { "CBZ".into() } else { "IMG".into() }
            } else {
                crate::sidecar::format_s00e00(m.season_episode)
            },
            source_res,
            target_output: out_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| out_path.to_string_lossy().into_owned()),
            exists_will_skip,
            audio_count: m.audio.len(),
            subtitle_count: m.subtitles.len(),
            attachment_count: m.attachments as usize,
            oped_chapters,
            integrity_ok,
            integrity_error,
        });
    }
    rows
}

// ── #35: 1-Click Release Sheet Generator (`Markdown` / `BBCode` / `HTML`) ──

pub fn generate_release_sheet(
    paths: &PortablePaths,
    job: &Job,
    format: &str, // "markdown" | "bbcode" | "html"
    en: bool,
) -> Result<String, String> {
    let out_path = Path::new(&job.output);
    if !out_path.is_file() {
        return Err(if en { "Output file not found.".into() } else { "Готовый файл не найден.".into() });
    }
    let ffprobe = paths.ffprobe_exe();
    let insp = crate::advisor::inspect_job_output(&job, &ffprobe, Path::new(&job.input), out_path, en)?;
    let sha = sha256_file(out_path).unwrap_or_else(|_| "-".into());
    let size_mb = insp.output_bytes as f64 / 1_048_576.0;
    let file_title = out_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| job.file_name.clone());

    let models_str = if job.settings.upscale_enabled {
        job.settings
            .chain
            .iter()
            .map(|c| c.model.as_str())
            .collect::<Vec<_>>()
            .join(" -> ")
    } else {
        "1x Native".into()
    };
    let quality_metrics = match (insp.ssim_score, insp.psnr_db) {
        (Some(s), Some(p)) => format!("SSIM {s:.4} / PSNR {p:.2} dB"),
        _ => "-".into(),
    };

    match format {
        "bbcode" => Ok(format!(
            "[b]{file_title}[/b]\n\
             [hr]\n\
             [b]{lbl_vid}:[/b] {vid}\n\
             [b]{lbl_br}:[/b] {avg} kbps (peak {peak} kbps)\n\
             [b]{lbl_aud}:[/b] {aud}\n\
             [b]{lbl_sub}:[/b] {subs}\n\
             [b]{lbl_pipe}:[/b] {summary} ({models_str}, {be})\n\
             [b]{lbl_qm}:[/b] {quality_metrics}\n\
             [b]{lbl_sz}:[/b] {size_mb:.1} MB | SHA-256: [font=Courier New]{sha}[/font]\n",
            lbl_vid = if en { "Video" } else { "Видео" },
            vid = insp.video_summary,
            lbl_br = if en { "Bitrate" } else { "Битрейт" },
            avg = insp.avg_video_kbps,
            peak = insp.peak_video_kbps,
            lbl_aud = if en { "Audio" } else { "Аудио" },
            aud = insp.audio_summary,
            lbl_sub = if en { "Subtitles" } else { "Субтитры" },
            subs = insp.subs_count,
            lbl_pipe = if en { "Neural Pipeline" } else { "Нейроконвейер" },
            summary = job.summary,
            be = job.backend,
            lbl_qm = if en { "Fidelity" } else { "Метрики" },
            lbl_sz = if en { "File Size" } else { "Размер" },
        )),
        "html" => {
            use base64::Engine as _;
            let escape = |v: &str| v.replace('&', "&amp;").replace('<', "&lt;")
                .replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;");
            let file_title = escape(&file_title);
            let models_str = escape(&models_str);
            let quality_metrics = escape(&quality_metrics);
            let mut img_tag = String::new();
            let ff = paths.ffmpeg_exe();
            if ff.is_file() && !insp.is_image {
                if let Ok(jpg) = crate::preview::extract_ffmpeg_jpeg(&ff, out_path, insp.duration_sec * 0.35, 1280, en) {
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&jpg);
                    img_tag = format!(
                        "<img src=\"data:image/jpeg;base64,{b64}\" style=\"width:100%;border-radius:8px;margin:14px 0;border:1px solid #2c293d\" alt=\"Preview\"/>"
                    );
                }
            }
            Ok(format!(
                "<!doctype html><html lang=\"{lang}\"><head><meta charset=\"utf-8\"><title>{file_title}</title>\
                 <style>body{{background:#0e0d14;color:#f3effb;font:14px/1.55 system-ui,sans-serif;max-width:860px;margin:32px auto;padding:24px}}\
                 .card{{background:#161421;border:1px solid #2b273c;border-radius:10px;padding:22px}}\
                 h1{{font-size:18px;margin:0 0 12px;color:#f4e6b2}}dt{{color:#9c95b0;font-size:12px}}dd{{margin:0 0 10px;font-weight:600}}\
                 .grid{{display:grid;grid-template-columns:1fr 1fr;gap:10px 20px}}code{{font-size:12px;color:#ff4b6e;word-break:break-all}}</style></head>\
                 <body><div class=\"card\"><h1>{file_title}</h1>{img_tag}<dl class=\"grid\">\
                 <div><dt>{lbl_vid}</dt><dd>{vid}</dd></div>\
                 <div><dt>{lbl_br}</dt><dd>{avg} kbps (peak {peak} kbps)</dd></div>\
                 <div><dt>{lbl_aud}</dt><dd>{aud}</dd></div>\
                 <div><dt>{lbl_sub}</dt><dd>{subs}</dd></div>\
                 <div><dt>{lbl_pipe}</dt><dd>{summary} · {models_str} ({be})</dd></div>\
                 <div><dt>{lbl_qm}</dt><dd>{quality_metrics}</dd></div>\
                 <div><dt>{lbl_sz}</dt><dd>{size_mb:.1} MB</dd></div>\
                 <div><dt>SHA-256</dt><dd><code>{sha}</code></dd></div>\
                 </dl></div></body></html>",
                lang = if en { "en" } else { "ru" },
                lbl_vid = if en { "Video" } else { "Видео" },
                vid = escape(&insp.video_summary),
                lbl_br = if en { "Video Bitrate" } else { "Видеобитрейт" },
                avg = insp.avg_video_kbps,
                peak = insp.peak_video_kbps,
                lbl_aud = if en { "Audio Tracks" } else { "Аудиодорожки" },
                aud = escape(&insp.audio_summary),
                lbl_sub = if en { "Subtitle Tracks" } else { "Субтитры" },
                subs = insp.subs_count,
                lbl_pipe = if en { "Studio Pipeline" } else { "Конвейер апскейла" },
                summary = escape(&job.summary),
                be = escape(&job.backend),
                lbl_qm = if en { "Metrics" } else { "Метрики" },
                lbl_sz = if en { "Output Size" } else { "Размер файла" },
            ))
        }
        _ => Ok(format!(
            "## {file_title}\n\n\
             - **{lbl_vid}:** {vid}\n\
             - **{lbl_br}:** {avg} kbps (peak {peak} kbps)\n\
             - **{lbl_aud}:** {aud}\n\
             - **{lbl_sub}:** {subs}\n\
             - **{lbl_pipe}:** {summary} (`{models_str}`, {be})\n\
             - **{lbl_qm}:** {quality_metrics}\n\
             - **{lbl_sz}:** {size_mb:.1} MB\n\
             - **SHA-256:** `{sha}`\n",
            lbl_vid = if en { "Video" } else { "Видео" },
            vid = insp.video_summary,
            lbl_br = if en { "Bitrate" } else { "Битрейт" },
            avg = insp.avg_video_kbps,
            peak = insp.peak_video_kbps,
            lbl_aud = if en { "Audio" } else { "Аудио" },
            aud = insp.audio_summary,
            lbl_sub = if en { "Subtitles" } else { "Субтитры" },
            subs = insp.subs_count,
            lbl_pipe = if en { "Pipeline" } else { "Конвейер" },
            summary = job.summary,
            be = job.backend,
            lbl_qm = if en { "Metrics" } else { "Метрики" },
            lbl_sz = if en { "Size" } else { "Размер" },
        )),
    }
}

// ── #38: Best-Frame 4K/8K Wallpaper Hunter ──

#[derive(Debug, Clone, Serialize)]
pub struct WallpaperHuntResult {
    pub files: Vec<String>,
    pub out_dir: String,
    pub model_used: String,
}

fn score_thumbnail_rgb24(rgb: &[u8], w: usize, h: usize) -> Option<(f64, [f32; 16])> {
    if rgb.len() < w * h * 3 || w < 16 || h < 16 {
        return None;
    }
    let total_px = (w * h) as f64;
    let mut luma = vec![0.0f32; w * h];
    let mut sum_y = 0.0f64;
    let mut sum_y2 = 0.0f64;
    let mut sum_sat = 0.0f64;
    let mut hist = [0.0f32; 16];

    for (idx, c) in rgb.chunks_exact(3).enumerate() {
        let r = c[0] as f64;
        let g = c[1] as f64;
        let b = c[2] as f64;
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        luma[idx] = y as f32;
        sum_y += y;
        sum_y2 += y * y;
        let hi = r.max(g).max(b);
        let lo = r.min(g).min(b);
        sum_sat += hi - lo;
        let bin = (((r as u32 >> 6) << 2) | (g as u32 >> 6)) as usize;
        hist[bin.min(15)] += 1.0;
    }

    let mean_y = sum_y / total_px;
    let var_y = (sum_y2 / total_px - mean_y * mean_y).max(0.0);
    // Reject black fades, whiteouts, or flat credit screens
    if !(24.0..=232.0).contains(&mean_y) || var_y < 420.0 {
        return None;
    }
    for bin in &mut hist {
        *bin /= total_px as f32;
    }

    // Laplacian edge sharpness
    let mut edge_sum = 0.0f64;
    for y in 1..(h - 1) {
        let row = y * w;
        for x in 1..(w - 1) {
            let c = luma[row + x] as f64;
            let lap = (4.0 * c
                - luma[row + x - 1] as f64
                - luma[row + x + 1] as f64
                - luma[row - w + x] as f64
                - luma[row + w + x] as f64)
                .abs();
            edge_sum += lap;
        }
    }
    let sharpness = edge_sum / ((w - 2) * (h - 2)) as f64;
    let vibrancy = sum_sat / total_px;
    let contrast = var_y.sqrt();
    let score = sharpness * 1.8 + vibrancy * 0.9 + contrast * 0.45;
    Some((score, hist))
}

fn hist_distance(a: &[f32; 16], b: &[f32; 16]) -> f32 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).sum()
}

pub async fn hunt_best_wallpapers(
    paths: &PortablePaths,
    hw: &Hardware,
    app_cfg: &AppSettings,
    render: &RenderSettings,
    media: &MediaInfo,
    count: usize,
    out_dir: &Path,
    cancel: Arc<AtomicBool>,
) -> Result<WallpaperHuntResult, String> {
    let en = crate::settings::is_english(&app_cfg.language);
    let ffmpeg = paths.ffmpeg_exe();
    let ffprobe = paths.ffprobe_exe();
    if !ffmpeg.is_file() || !paths.aji_exe().is_file() {
        return Err(if en {
            "FFmpeg and the neural engine must be installed.".into()
        } else {
            "Для генерации обоев нужны установленные FFmpeg и нейросетевой движок.".into()
        });
    }
    if media.is_image {
        return Err(if en {
            "Wallpaper Hunter scans video episodes; use regular Start Processing for single images.".into()
        } else {
            "Охотник за обоями предназначен для видеосерий; для одиночных картинок нажмите «Начать обработку».".into()
        });
    }

    let dur_s = (media.duration_ms.unwrap_or(60_000) as f64 / 1000.0).max(2.0);
    let target_count = count.clamp(2, 12);
    let sample_n = 28usize;

    let mp = PathBuf::from(&media.path);
    let ff_cl = ffmpeg.clone();
    let stop = cancel.clone();
    let winners = tokio::task::spawn_blocking(move || -> Vec<f64> {
        let mut scored: Vec<(f64, f64, [f32; 16])> = Vec::new();
        for i in 0..sample_n {
            if stop.load(std::sync::atomic::Ordering::SeqCst) { break; }
            let ratio = 0.04 + 0.90 * ((i as f64 + 0.5) / sample_n as f64);
            let sec = (dur_s * ratio).clamp(0.1, (dur_s - 0.2).max(0.1));
            if let Ok(out) = proc::std_command(&ff_cl)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-ss",
                    &format!("{sec:.2}"),
                    "-i",
                    &mp.to_string_lossy(),
                    "-frames:v",
                    "1",
                    "-vf",
                    "scale=320:180:flags=fast_bilinear",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgb24",
                    "pipe:1",
                ])
                .output()
            {
                if let Some((sc, hist)) = score_thumbnail_rgb24(&out.stdout, 320, 180) {
                    scored.push((sec, sc, hist));
                }
            }
        }
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        let min_gap = (dur_s / (target_count as f64 * 2.2)).max(3.0);
        let mut picked: Vec<(f64, [f32; 16])> = Vec::new();
        for (sec, _, hist) in &scored {
            if picked.len() >= target_count {
                break;
            }
            let distinct = picked
                .iter()
                .all(|(ps, ph)| (ps - sec).abs() >= min_gap && hist_distance(ph, hist) >= 0.14);
            if distinct {
                picked.push((*sec, *hist));
            }
        }
        if picked.is_empty() && !scored.is_empty() {
            picked.push((scored[0].0, scored[0].2));
        }
        let mut secs: Vec<f64> = picked.into_iter().map(|x| x.0).collect();
        secs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        secs
    })
    .await
    .map_err(|e| e.to_string())?;

    if cancel.load(std::sync::atomic::Ordering::SeqCst) { return Err("cancelled".into()); }
    if winners.is_empty() {
        return Err(if en {
            "Could not extract candidate frames from this video.".into()
        } else {
            "Не удалось отобрать подходящие кадры из этого видео.".into()
        });
    }

    fs::create_dir_all(out_dir).map_err(|e| e.to_string())?;
    let base_model = render
        .chain
        .first()
        .map(|s| s.model.clone())
        .unwrap_or_else(|| "hd-sharp-balanced".into());
    let chosen_model = models::best_art_or_manga_model(&paths.models, true, &base_model);

    let mut wp_render = render.clone();
    wp_render.upscale_enabled = true;
    wp_render.auto_model = false;
    wp_render.image_format = "png".into();
    wp_render.chain = vec![crate::settings::ChainStep {
        model: chosen_model.clone(),
        resize_mode: "percent".into(),
        resize_pct: 100,
        resize_height: 0,
    }];

    let stem = Path::new(&media.path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Episode");

    let work_dir = paths.temp.join(format!("hunt_{}",uuid::Uuid::new_v4()));
    fs::create_dir(&work_dir).map_err(|e| e.to_string())?;
    let _scratch = crate::render_probe::Scratch(work_dir.clone());
    let mut out_files = Vec::with_capacity(winners.len());

    for (idx, sec) in winners.iter().enumerate() {
        if cancel.load(std::sync::atomic::Ordering::SeqCst) { return Err("cancelled".into()); }
        let tmp_src = work_dir.join(format!("wp_src_{}_{idx}.png", uuid::Uuid::new_v4()));
        let ext_res = proc::command(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-ss",
                &format!("{sec:.3}"),
                "-i",
                &media.path,
                "-frames:v",
                "1",
                &tmp_src.to_string_lossy(),
            ])
            .output()
            .await
            .map_err(|e| e.to_string())?;
        if !ext_res.status.success() || !tmp_src.is_file() {
            let _ = fs::remove_file(&tmp_src);
            continue;
        }
        let fp = ffprobe.clone();
        let ts = tmp_src.clone();
        let Ok(Ok(img_media)) = tokio::task::spawn_blocking(move || probe::probe(&fp, &ts, en)).await else {
            let _ = fs::remove_file(&tmp_src);
            continue;
        };
        let pl = engine::plan(&wp_render, app_cfg, &img_media, paths, hw);
        if !pl.errors.is_empty() {
            let _ = fs::remove_file(&tmp_src);
            return Err(pl.errors.join("; "));
        }
        let dst_png = out_dir.join(format!(
            "{stem}_Wallpaper_{:02}_{}x{}.png",
            idx + 1,
            pl.chain.final_w,
            pl.chain.final_h
        ));
        crate::jobs::run_standalone_image(
            paths,
            &wp_render,
            app_cfg,
            &img_media,
            &pl,
            &dst_png,
            None,
            Some(&cancel),
        )
        .await?;
        let _ = fs::remove_file(&tmp_src);
        out_files.push(dst_png.to_string_lossy().into_owned());
    }

    Ok(WallpaperHuntResult {
        files: out_files,
        out_dir: out_dir.to_string_lossy().into_owned(),
        model_used: chosen_model,
    })
}

// ── #39: Seamless Loop Live Wallpaper Exporter (`Wallpaper Engine` + `Lively Wallpaper`) ──

#[derive(Debug, Clone, Serialize)]
pub struct LiveWallpaperResult {
    pub folder: String,
    pub video_path: String,
    pub project_json: String,
}

#[allow(clippy::too_many_arguments)]
pub fn export_live_wallpaper(
    paths: &PortablePaths,
    app_cfg: &AppSettings,
    hw: &Hardware,
    media: &MediaInfo,
    render: &RenderSettings,
    start_sec: f64,
    duration_sec: f64,
    parent_dir: &Path,
    en: bool,
    cancel: &AtomicBool,
) -> Result<LiveWallpaperResult, String> {
    let ffmpeg = paths.ffmpeg_exe();
    let ffprobe = paths.ffprobe_exe();
    let aji = paths.aji_exe();
    if !ffmpeg.is_file() || !ffprobe.is_file() || !aji.is_file() {
        return Err(if en {
            "FFmpeg and the neural engine must be installed.".into()
        } else {
            "Для создания живых обоев нужны установленные FFmpeg и нейросетевой движок.".into()
        });
    }

    let raw_dur = duration_sec.clamp(4.0, 12.0);
    let fade_d = 0.8_f64;
    let uid = uuid::Uuid::new_v4().to_string();
    let work_dir = paths.temp.join(format!("wallpaper_{uid}"));
    fs::create_dir(&work_dir).map_err(|e| e.to_string())?;
    let _scratch = crate::render_probe::Scratch(work_dir.clone());
    let seg_in = work_dir.join("input.mkv");
    let seg_aji = work_dir.join("stage.mkv");
    let conf = work_dir.join("stage.conf");

    let mut pre_vfs = crate::jobs::pre_vf_parts(render, media, render.color_mode == "tonemap_sdr" && engine::is_hdr_media(media));
    pre_vfs.push("format=yuv420p10le".into());

    let cut = proc::cancellable_status(proc::std_command(&ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-ss",
            &format!("{:.3}", start_sec.max(0.0)),
            "-t",
            &format!("{:.3}", raw_dur + fade_d),
            "-i",
            &media.path,
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-vf",
            &pre_vfs.join(","),
            "-c:v",
            "ffv1",
            "-level",
            "3",
            &seg_in.to_string_lossy(),
        ])
        , cancel)?;
    if !cut.success() {
        return Err("FFmpeg wallpaper cut failed".into());
    }

    let sub_media = probe::probe(&ffprobe, &seg_in, en).map_err(|e| {
        let _ = fs::remove_file(&seg_in);
        e
    })?;

    let mut wp_render = render.clone();
    wp_render.trim_enabled = false;
    wp_render.crop.enabled = false;
    wp_render.restore.enabled = false;
    wp_render.encode.encoder = "ffv1".into();
    // Enable smooth RIFE 2x/2.5x to 60fps automatically if RIFE models are installed!
    if !wp_render.rife.enabled && paths.rife_models.join("rife_v4.26.onnx").is_file() {
        wp_render.rife.enabled = true;
        wp_render.rife.engine = "rife".into();
        wp_render.rife.model = "426".into();
        wp_render.rife.factor = 5;
        wp_render.rife.factor_den = 2;
    }

    let pl = engine::plan(&wp_render, app_cfg, &sub_media, paths, hw);
    if !pl.errors.is_empty() {
        let _ = fs::remove_file(&seg_in);
        return Err(pl.errors.join("; "));
    }
    let _ = fs::write(&conf, engine::conf_ini(&wp_render, app_cfg, &sub_media, &pl.backend, pl.native_fp8));
    let inv = engine::aji_args(&wp_render, app_cfg, &sub_media, &pl, paths, &seg_in, &seg_aji, &conf, true);
    crate::components::require_runtime(&aji, en)?;
    let aji_res = proc::cancellable_status(proc::std_command(&aji).args(&inv.args), cancel);
    let _ = fs::remove_file(&seg_in);
    let _ = fs::remove_file(&conf);
    if !aji_res.as_ref().is_ok_and(|s| s.success()) {
        let _ = fs::remove_file(&seg_aji);
        return Err(aji_res.err().unwrap_or_else(|| "aji_encode failed".into()));
    }

    let stem = Path::new(&media.path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("AnimeWallpaper");
    let clean_title: String = stem
        .chars()
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let pack_dir = parent_dir.join(format!("{clean_title}_LiveWallpaper"));
    fs::create_dir_all(&pack_dir).map_err(|e| e.to_string())?;

    let out_mp4 = pack_dir.join("wallpaper.mp4");
    let preview_jpg = pack_dir.join("preview.jpg");
    let project_json = pack_dir.join("project.json");
    let lively_json = pack_dir.join("LivelyInfo.json");

    // Seamless loop filter: crossfades the tail (`raw_dur - fade_d`) back into the first `fade_d` seconds!
    let offset = (raw_dur - fade_d).max(1.5);
    let total_clip = raw_dur + fade_d;
    let loop_fc = format!(
        "[0:v]split=2[v0][v1];\
         [v0]trim=0:{fade_d:.2},setpts=PTS-STARTPTS[head];\
         [v1]trim={fade_d:.2}:{total_clip:.2},setpts=PTS-STARTPTS[body];\
         [body][head]xfade=transition=fade:duration={fade_d:.2}:offset={offset:.2},format=yuv420p[vout]"
    );

    let use_nvenc = hw.encoders.iter().any(|e| e.name == "h264_nvenc")
        && pl.chain.final_w <= 4096
        && pl.chain.final_h <= 4096;
    let mut enc_args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        seg_aji.to_string_lossy().into_owned(),
        "-filter_complex".into(),
        loop_fc,
        "-map".into(),
        "[vout]".into(),
        "-an".into(),
    ];
    if use_nvenc {
        enc_args.extend(["-c:v".into(), "h264_nvenc".into(), "-preset".into(), "p6".into(), "-cq".into(), "17".into()]);
    } else {
        enc_args.extend(["-c:v".into(), "libx264".into(), "-preset".into(), "slow".into(), "-crf".into(), "16".into()]);
    }
    enc_args.extend(["-movflags".into(), "+faststart".into(), out_mp4.to_string_lossy().into_owned()]);

    let mux = proc::cancellable_status(proc::std_command(&ffmpeg).args(&enc_args), cancel);
    let _ = fs::remove_file(&seg_aji);
    if !mux?.success() {
        return Err("FFmpeg wallpaper export failed".into());
    }

    if let Ok(jpg) = crate::preview::extract_ffmpeg_jpeg(&ffmpeg, &out_mp4, 1.0, 640, en) {
        let _ = atomic_write(&preview_jpg, &jpg);
    }

    let we_proj = serde_json::json!({
        "contentrating": "Everyone",
        "description": "Generated by Anime Upscale Studio (4K Neural Seamless Loop)",
        "file": "wallpaper.mp4",
        "general": { "properties": { "schemecolor": { "order": 0, "text": "ui_browse_properties_scheme_color", "type": "color", "value": "0.95 0.14 0.29" } } },
        "preview": "preview.jpg",
        "tags": ["Anime"],
        "title": clean_title,
        "type": "video",
        "visibility": "public"
    });
    let _ = atomic_write(&project_json, serde_json::to_string_pretty(&we_proj).unwrap_or_default().as_bytes());

    let lively = serde_json::json!({
        "AppVersion": env!("CARGO_PKG_VERSION"),
        "Title": clean_title,
        "Thumbnail": "preview.jpg",
        "Preview": "wallpaper.mp4",
        "Desc": "4K Seamless Loop Live Wallpaper — Anime Upscale Studio",
        "Author": "Anime Upscale Studio",
        "Type": 3,
        "FileName": "wallpaper.mp4"
    });
    let _ = atomic_write(&lively_json, serde_json::to_string_pretty(&lively).unwrap_or_default().as_bytes());

    Ok(LiveWallpaperResult {
        folder: pack_dir.to_string_lossy().into_owned(),
        video_path: out_mp4.to_string_lossy().into_owned(),
        project_json: project_json.to_string_lossy().into_owned(),
    })
}


fn clip_path(dir: &Path, stem: &str, role: &str) -> std::path::PathBuf {
    for index in 1u64.. {
        let suffix = if index == 1 { String::new() } else { format!("_{index}") };
        let path = dir.join(format!("{stem} [{role}{suffix}].mkv"));
        if !path.exists() { return path; }
    }
    unreachable!()
}

fn accepted_metrics(ssim: Option<f64>, psnr: Option<f64>, goal: Option<f64>, vmaf: Option<f64>) -> Option<(f64, f64)> {
    let pair = (ssim.filter(|x| x.is_finite())?, psnr.filter(|x| x.is_finite())?);
    match goal {
        Some(target) => (vmaf.filter(|x| x.is_finite())? >= target).then_some(pair),
        None => (pair.0 >= 0.985 && pair.1 >= 41.5).then_some(pair),
    }
}

#[test]
fn missing_metrics_never_pass() {
    assert!(accepted_metrics(None,Some(43.),None,None).is_none());
    assert!(accepted_metrics(Some(1.),None,None,None).is_none());
    assert!(accepted_metrics(Some(1.),Some(45.),Some(95.),None).is_none());
    assert!(accepted_metrics(Some(1.),Some(45.),Some(95.),Some(96.)).is_some());
}

#[test]
fn oped_names_are_independent() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::write(clip_path(&dir,"a","OP"),b"1").unwrap();
    assert_eq!(clip_path(&dir,"a","OP"),dir.join("a [OP_2].mkv"));
    assert_eq!(clip_path(&dir,"a","ED"),dir.join("a [ED].mkv"));
    let _=fs::remove_dir_all(dir);
}
