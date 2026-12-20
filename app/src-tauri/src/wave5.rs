//! Wave 5 (`#48–#59`) Remastering, Quality Control & Studio Automation tools:
//! - `#48` Native Anime Resolution Finder (`720p..960p` inside `1080p`) + `1080p` Credit Mask Protection
//! - `#49` VFR (`Variable Frame Rate`) Timecodes v2 Exporter & Passthrough Helpers
//! - `#51` Perceptual `VMAF` + Banding Index `CAMBI` Analyzer
//! - `#52` Standalone External `2–4` Video Sync Comparator (`SSIM / PSNR` + Blind A/B)
//! - `#53` Smart Chapter Generator (`blackdetect` + `90s` OP/ED pairing) & `FFMETADATA1` Writer
//! - `#54` TensorRT `.engine` Cache Manager & Pre-Warm Builder (`aji_encode --build-only`)
//! - `#58` Fake Lossless (`Fake FLAC`) Spectral Cutoff Detector & Audio Spectrogram Exporter
//! - `#59` 1-Click External `mpv` `10-bit / HDR` Interactive Split Comparison Launcher

use crate::hw::Hardware;
use crate::jobs::Job;
use crate::portable::{atomic_write, PortablePaths};
use crate::probe::{self, MediaInfo};
use crate::proc;
use crate::settings::{AppSettings, RenderSettings};
use base64::Engine as _;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter};

// ── #48: Native Anime Resolution Finder & 1080p Credit Mask Protection ────────

#[derive(Debug, Clone, Serialize)]
pub struct NativeResCandidate {
    pub height: u32,
    pub rel_drop_pct: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct NativeResReport {
    pub source_width: u32,
    pub source_height: u32,
    pub detected_height: u32,
    pub confidence: f64,
    pub is_upscaled: bool,
    pub candidates: Vec<NativeResCandidate>,
    pub summary: String,
}

/// Even-aligned pre-descaling dimensions `(dw, dh)` when `descaling_height > 0` and strictly below source `sh`.
pub fn effective_descaling_dims(descaling_height: u32, sw: i64, sh: i64) -> Option<(i64, i64)> {
    if descaling_height < 360 || sw < 640 || sh <= 0 {
        return None;
    }
    let dh = (descaling_height as i64) & !1;
    if dh < 360 || dh >= sh - 8 {
        return None;
    }
    let dw = (((sw as f64 * dh as f64) / (sh as f64)).round() as i64).max(320) & !1;
    Some((dw, dh))
}

/// Builds an FFmpeg `-filter_complex` graph that preserves crisp native-1080p credits/overlays
/// (`[orig_v]`) over the descaled + neural-upscaled video (`[0:v:0]`) using a dilated difference mask.
#[allow(clippy::too_many_arguments)]
pub fn credit_mask_filter_complex(
    orig_in_idx: usize,
    orig_crop: Option<(i64, i64, i64, i64)>,
    descale_w: i64,
    descale_h: i64,
    orig_w: i64,
    orig_h: i64,
    out_w: i64,
    out_h: i64,
    post_vf: Option<&str>,
) -> String {
    let base_chain = if let Some(vf) = post_vf.filter(|s| !s.trim().is_empty()) {
        format!("[0:v:0]{vf},format=yuv420p10le[ups_base]")
    } else {
        "[0:v:0]format=yuv420p10le[ups_base]".to_string()
    };
    let crop_prefix = orig_crop
        .map(|(cw, ch, cx, cy)| format!("crop={cw}:{ch}:{cx}:{cy},"))
        .unwrap_or_default();
    format!(
        "{base_chain};\
         [{orig_in_idx}:v:0]{crop_prefix}format=yuv420p,split=2[orig_a][orig_b];\
         [orig_a]scale={descale_w}:{descale_h}:flags=bicubic,scale={orig_w}:{orig_h}:flags=bicubic,format=gray[reup];\
         [orig_b]split=2[orig_for_diff][orig_for_hi];\
         [orig_for_diff]format=gray[orig_g];\
         [orig_g][reup]blend=all_mode=difference,lut=y='if(gt(val,26),255,0)',dilation,dilation,boxblur=2:1,scale={out_w}:{out_h}:flags=bilinear,format=gray10le[cmask];\
         [orig_for_hi]scale={out_w}:{out_h}:flags=lanczos,format=yuv420p10le[orig_4k];\
         [ups_base][orig_4k][cmask]maskedmerge=planes=7[vout]"
    )
}

/// Fast separable bilinear downscale (`sw×sh -> dw×dh`) followed by bilinear upscale (`dw×dh -> sw×sh`)
/// on an 8-bit grayscale buffer, returning mean absolute pixel reconstruction error.
pub fn bilinear_roundtrip_mae(gray: &[u8], sw: usize, sh: usize, dw: usize, dh: usize) -> f64 {
    if sw < 16 || sh < 16 || dw < 8 || dh < 8 || gray.len() < sw * sh {
        return 0.0;
    }
    if dw == sw && dh == sh {
        return 0.0;
    }

    let resample_1d_horiz = |src: &[f32], in_w: usize, h: usize, out_w: usize| -> Vec<f32> {
        let mut dst = vec![0.0f32; out_w * h];
        let scale = in_w as f32 / out_w as f32;
        let mut x0s = Vec::with_capacity(out_w);
        let mut x1s = Vec::with_capacity(out_w);
        let mut ws = Vec::with_capacity(out_w);
        for ox in 0..out_w {
            let src_x = ((ox as f32 + 0.5) * scale - 0.5).clamp(0.0, (in_w - 1) as f32);
            let x0 = src_x.floor() as usize;
            let x1 = (x0 + 1).min(in_w - 1);
            x0s.push(x0);
            x1s.push(x1);
            ws.push(src_x - x0 as f32);
        }
        for y in 0..h {
            let row_in = &src[y * in_w..(y + 1) * in_w];
            let row_out = &mut dst[y * out_w..(y + 1) * out_w];
            for ox in 0..out_w {
                let a = row_in[x0s[ox]];
                let b = row_in[x1s[ox]];
                row_out[ox] = a + (b - a) * ws[ox];
            }
        }
        dst
    };

    let resample_1d_vert = |src: &[f32], w: usize, in_h: usize, out_h: usize| -> Vec<f32> {
        let mut dst = vec![0.0f32; w * out_h];
        let scale = in_h as f32 / out_h as f32;
        for oy in 0..out_h {
            let src_y = ((oy as f32 + 0.5) * scale - 0.5).clamp(0.0, (in_h - 1) as f32);
            let y0 = src_y.floor() as usize;
            let y1 = (y0 + 1).min(in_h - 1);
            let wy = src_y - y0 as f32;
            let r0 = &src[y0 * w..(y0 + 1) * w];
            let r1 = &src[y1 * w..(y1 + 1) * w];
            let rout = &mut dst[oy * w..(oy + 1) * w];
            for x in 0..w {
                rout[x] = r0[x] + (r1[x] - r0[x]) * wy;
            }
        }
        dst
    };

    let f_in: Vec<f32> = gray[..sw * sh].iter().map(|&b| b as f32).collect();
    let down_x = resample_1d_horiz(&f_in, sw, sh, dw);
    let down_xy = resample_1d_vert(&down_x, dw, sh, dh);
    let up_x = resample_1d_horiz(&down_xy, dw, dh, sw);
    let up_xy = resample_1d_vert(&up_x, sw, dh, sh);

    let mut diff_sum = 0.0f64;
    // Exclude 4% outer border to ignore black bars or TV overscan edges
    let x_pad = sw / 25;
    let y_pad = sh / 25;
    let mut count = 0usize;
    for y in y_pad..(sh - y_pad) {
        let off = y * sw;
        for x in x_pad..(sw - x_pad) {
            diff_sum += (f_in[off + x] - up_xy[off + x]).abs() as f64;
            count += 1;
        }
    }
    if count == 0 {
        0.0
    } else {
        diff_sum / count as f64
    }
}

/// Evaluates standard anime production heights on one or more `sw×sh` luma frames and identifies
/// whether a `1080p` video was upscaled from a lower native studio canvas (`480p..956p`).
pub fn analyze_native_res_frames(frames: &[Vec<u8>], sw: u32, sh: u32, en: bool) -> NativeResReport {
    if sh < 960 || sw < 1280 || frames.is_empty() {
        return NativeResReport {
            source_width: sw,
            source_height: sh,
            detected_height: sh,
            confidence: 0.95,
            is_upscaled: false,
            candidates: Vec::new(),
            summary: if en {
                format!("Source resolution is {sw}×{sh} (already at native SD/HD canvas).")
            } else {
                format!("Исходник {sw}×{sh} уже находится в родном разрешении без студийного апскейла.")
            },
        };
    }

    // Dense grid around standard Japanese anime production heights so neighbor comparison catches sharp valleys
    let grid: &[u32] = &[
        462, 480, 498, 522, 540, 558, 576, 594, 684, 702, 720, 738, 774, 792, 810, 828, 844, 864, 882, 900, 918, 936, 956, 974, 1008, 1044,
    ];
    let studio_targets: &[u32] = &[480, 540, 576, 720, 792, 810, 844, 864, 900, 936, 956];

    let mut errs = vec![0.0f64; grid.len()];
    for (gi, &h) in grid.iter().enumerate() {
        if h >= sh {
            continue;
        }
        let w = (((sw as f64 * h as f64) / sh as f64).round() as usize).max(16) & !1;
        let mut sum_e = 0.0;
        for fr in frames {
            sum_e += bilinear_roundtrip_mae(fr, sw as usize, sh as usize, w, h as usize);
        }
        errs[gi] = sum_e / frames.len() as f64;
    }

    // Compute relative valley drop vs linear interpolation of immediate neighbors `(errs[i-1], errs[i+1])`
    let mut candidates = Vec::new();
    let mut best_h = sh;
    let mut best_drop = 0.0f64;

    for &th in studio_targets {
        if let Some(idx) = grid.iter().position(|&x| x == th) {
            if idx > 0 && idx + 1 < grid.len() && errs[idx] > 0.001 {
                let h_prev = grid[idx - 1] as f64;
                let h_cur = grid[idx] as f64;
                let h_next = grid[idx + 1] as f64;
                let t = (h_cur - h_prev) / (h_next - h_prev);
                let expected = errs[idx - 1] + (errs[idx + 1] - errs[idx - 1]) * t;
                if expected > 0.01 {
                    let drop_pct = ((expected - errs[idx]) / expected * 100.0).max(0.0);
                    candidates.push(NativeResCandidate {
                        height: th,
                        rel_drop_pct: (drop_pct * 10.0).round() / 10.0,
                    });
                    if drop_pct > best_drop && (th >= 720 || drop_pct >= 10.) {
                        best_drop = drop_pct;
                        best_h = th;
                    }
                }
            }
        }
    }

    // Also detect very low absolute reconstruction error at 720p/844p (blurry bilinear studio upscale)
    let err_900 = grid
        .iter()
        .position(|&x| x == 900)
        .map(|i| errs[i])
        .unwrap_or(2.0);
    let is_upscaled = best_drop >= 6.5 || (err_900 < 0.72 && best_drop >= 3.2);
    let detected = if is_upscaled { best_h } else { sh };
    let conf = if is_upscaled {
        (0.55 + (best_drop / 32.0)).clamp(0.58, 0.99)
    } else {
        (0.92 - (best_drop / 20.0)).clamp(0.65, 0.96)
    };

    let summary = if is_upscaled {
        if en {
            format!(
                "Detected native studio canvas: {detected}p inside {sh}p (confidence {:.0}%, valley drop {:.1}%). Pre-descaling to {detected}p + 1080p Credit Protection recommended.",
                conf * 100.0,
                best_drop
            )
        } else {
            format!(
                "Обнаружено родное разрешение рисовки: {detected}p внутри {sh}p (уверенность {:.0}%, спад ошибки {:.1}%). Рекомендуется пре-дескейл до {detected}p с защитой 1080p-титров.",
                conf * 100.0,
                best_drop
            )
        }
    } else if en {
        format!(
            "Genuine {sh}p detail detected (confidence {:.0}%): no studio upscale artifacts found, direct 2× upscale recommended.",
            conf * 100.0
        )
    } else {
        format!(
            "Честная детализация {sh}p (уверенность {:.0}%): признаков студийного апскейла не найдено, рекомендуется прямой 2× апскейл.",
            conf * 100.0
        )
    };

    NativeResReport {
        source_width: sw,
        source_height: sh,
        detected_height: detected,
        confidence: conf,
        is_upscaled,
        candidates,
        summary,
    }
}

pub fn detect_native_resolution(
    ffmpeg: &Path,
    media: &MediaInfo,
    en: bool,
) -> Result<NativeResReport, String> {
    let v = media.video.as_ref().ok_or_else(|| {
        if en {
            "No video stream in source.".to_string()
        } else {
            "В источнике нет видеодорожки.".to_string()
        }
    })?;
    let sw = v.width.max(2) as u32;
    let sh = v.height.max(2) as u32;
    if sh < 960 {
        return Ok(analyze_native_res_frames(&[], sw, sh, en));
    }

    let dur_s = (media.duration_ms.unwrap_or(60_000) as f64 / 1000.0).max(1.0);
    let ratios: &[f64] = if media.is_image {
        &[0.0]
    } else {
        &[0.24, 0.43, 0.61, 0.76]
    };
    let expected_len = (sw * sh) as usize;
    let mut frames = Vec::new();
    for &r in ratios {
        let t = (dur_s * r).clamp(0.0, (dur_s - 0.5).max(0.0));
        let mut args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
        if !media.is_image && t > 0.05 {
            args.extend(["-ss".into(), format!("{t:.2}")]);
        }
        args.extend([
            "-i".into(),
            media.path.clone(),
            "-frames:v".into(),
            "1".into(),
            "-vf".into(),
            "format=gray".into(),
            "-f".into(),
            "rawvideo".into(),
            "pipe:1".into(),
        ]);
        if let Ok(out) = proc::std_command(ffmpeg).args(&args).output() {
            if out.status.success() && out.stdout.len() >= expected_len {
                frames.push(out.stdout[..expected_len].to_vec());
            }
        }
    }
    if frames.is_empty() {
        return Err(if en {
            "Could not decode frames from source to analyze native resolution.".into()
        } else {
            "Не удалось декодировать кадры исходника для анализа нативного разрешения.".into()
        });
    }
    Ok(analyze_native_res_frames(&frames, sw, sh, en))
}

// ── #49: VFR Timecodes v2 Sidecar Exporter ───────────────────────────────────

/// Exports exact per-frame presentation timestamps (`# timecode format v2`, in milliseconds)
/// alongside a finished VFR encode so container muxers and archive releases keep frame-accurate timing.
pub fn export_vfr_timecodes_v2(ffprobe: &Path, video_path: &Path) -> Option<PathBuf> {
    let out = proc::std_command(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time",
            "-of",
            "csv=p=0",
        ])
        .arg(video_path)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut pts_ms: Vec<f64> = text
        .lines()
        .filter_map(|l| l.trim().trim_end_matches(',').parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|s| s * 1000.0)
        .collect();
    if pts_ms.len() < 4 {
        return None;
    }
    pts_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    // Enforce strictly monotonic timestamps (+0.01ms epsilon on ties) per Matroska timecode v2 spec
    for i in 1..pts_ms.len() {
        if pts_ms[i] <= pts_ms[i - 1] {
            pts_ms[i] = pts_ms[i - 1] + 0.01;
        }
    }
    let mut body = String::from("# timecode format v2\n");
    for ms in pts_ms {
        body.push_str(&format!("{ms:.3}\n"));
    }
    let stem = video_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "video".into());
    let tc_path = video_path.with_file_name(format!("{stem}.timecodes.v2.txt"));
    atomic_write(&tc_path, body.as_bytes()).ok()?;
    Some(tc_path)
}

// ── #51: Perceptual VMAF + Banding Index CAMBI ───────────────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct VmafReport {
    pub vmaf_mean: f64,
    pub vmaf_min: f64,
    pub vmaf_harmonic: f64,
    pub cambi_mean: f64,
    pub cambi_max: f64,
    pub timeline_vmaf: Vec<f64>,
    pub timeline_cambi: Vec<f64>,
    pub quality_verdict: String,
}

pub fn compute_vmaf_cambi(paths: &PortablePaths, job: &Job, en: bool) -> Result<VmafReport, String> {
    let ffmpeg = paths.ffmpeg_exe();
    let ffprobe = paths.ffprobe_exe();
    let out_path = Path::new(&job.output);
    let src_path = Path::new(&job.input);
    if !out_path.is_file() {
        return Err(if en {
            "Output video file not found on disk.".into()
        } else {
            "Готовый видеофайл не найден на диске.".into()
        });
    }
    if !src_path.is_file() {
        return Err(if en {
            "Original source video not found for VMAF reference.".into()
        } else {
            "Исходный файл не найден для эталонного сравнения VMAF.".into()
        });
    }

    let out_meta = probe::probe(&ffprobe, out_path, en)?;
    let ov = out_meta.video.as_ref().ok_or("No video stream in output")?;
    let ow = ov.width.max(16);
    let oh = ov.height.max(16);
    let dur_s = (out_meta.duration_ms.unwrap_or(10_000) as f64 / 1000.0).max(1.0);

    let (raw_sw, raw_sh) = job
        .media
        .video
        .as_ref()
        .map(|v| (v.width, v.height))
        .unwrap_or((ow, oh));
    let crop_opt = crate::engine::effective_crop_rect(&job.settings, raw_sw, raw_sh);
    let trim_off = if job.settings.trim_enabled && job.settings.multi_trim_ranges.is_empty() {
        job.settings.trim_start_sec.max(0.0)
    } else {
        0.0
    };

    let work_dir = paths
        .effective_temp("")
        .join(format!("vmaf_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&work_dir).map_err(|e| e.to_string())?;

    let sample_count = if dur_s < 12.0 { 3usize } else { 8usize };
    let mut seg_vmafs = Vec::new();
    let mut seg_cambis = Vec::new();
    let mut min_vmaf = 100.0f64;
    let mut max_cambi = 0.0f64;

    for i in 0..sample_count {
        let ratio = (i as f64 + 0.5) / sample_count as f64;
        let t_out = (dur_s * ratio).clamp(0.0, (dur_s - 0.8).max(0.0));
        let t_src = t_out + trim_off;
        let log_name = format!("seg_{i}.json");
        let log_file = work_dir.join(&log_name);
        let _ = fs::remove_file(&log_file);

        let mut ref_vf = Vec::new();
        if let Some((cw, ch, cx, cy)) = crop_opt {
            ref_vf.push(format!("crop={cw}:{ch}:{cx}:{cy}"));
        }
        ref_vf.push(format!("scale={ow}:{oh}:flags=lanczos,format=yuv420p,setpts=PTS-STARTPTS"));
        let lavfi = format!(
            "[0:v]format=yuv420p,setpts=PTS-STARTPTS[dist];[1:v]{}[ref];[dist][ref]libvmaf=n_threads=4:feature=name=cambi:log_fmt=json:log_path={log_name}",
            ref_vf.join(",")
        );

        let status = proc::std_command(&ffmpeg)
            .current_dir(&work_dir)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &format!("{t_out:.3}"),
                "-t",
                "0.6",
                "-i",
                &out_path.to_string_lossy(),
                "-ss",
                &format!("{t_src:.3}"),
                "-t",
                "0.6",
                "-i",
                &src_path.to_string_lossy(),
                "-frames:v",
                "8",
                "-lavfi",
                &lavfi,
                "-f",
                "null",
                "-",
            ])
            .status();

        if status.is_ok_and(|s| s.success()) && log_file.is_file() {
            if let Ok(raw) = fs::read_to_string(&log_file) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                    let vm = val
                        .pointer("/pooled_metrics/vmaf/mean")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0);
                    let vmin = val
                        .pointer("/pooled_metrics/vmaf/min")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(vm);
                    let cm = val
                        .pointer("/pooled_metrics/cambi/mean")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(0.0);
                    let cmax = val
                        .pointer("/pooled_metrics/cambi/max")
                        .and_then(|x| x.as_f64())
                        .unwrap_or(cm);
                    if vm > 1.0 {
                        seg_vmafs.push((vm * 100.0).round() / 100.0);
                        seg_cambis.push((cm * 100.0).round() / 100.0);
                        min_vmaf = min_vmaf.min(vmin);
                        max_cambi = max_cambi.max(cmax);
                    }
                }
            }
        }
    }

    let _ = fs::remove_dir_all(&work_dir);

    if seg_vmafs.is_empty() {
        return Err(if en {
            "Could not compute VMAF/CAMBI metrics on this video pair.".into()
        } else {
            "Не удалось рассчитать метрики VMAF / CAMBI для данной пары видео.".into()
        });
    }

    let vmaf_mean = seg_vmafs.iter().sum::<f64>() / seg_vmafs.len() as f64;
    let inv_sum: f64 = seg_vmafs.iter().map(|v| 1.0 / v.max(1.0)).sum();
    let vmaf_harmonic = seg_vmafs.len() as f64 / inv_sum;
    let cambi_mean = seg_cambis.iter().sum::<f64>() / seg_cambis.len() as f64;

    let banding_txt = if cambi_mean < 1.8 {
        if en { "clean gradients (zero visible banding)" } else { "чистые градиенты (бандинг отсутствует)" }
    } else if cambi_mean < 4.5 {
        if en { "mild gradient steps" } else { "слабая ступенчатость градиентов" }
    } else if en {
        "noticeable banding (enable Deband + Grain in Mastering)"
    } else {
        "заметный бандинг (рекомендуется включить Дебандинг + зерно)"
    };

    let quality_verdict = if vmaf_mean >= 96.0 {
        if en {
            format!("Archival visual transparency (VMAF {vmaf_mean:.2}, {banding_txt})")
        } else {
            format!("Архивная визуальная прозрачность (VMAF {vmaf_mean:.2}, {banding_txt})")
        }
    } else if vmaf_mean >= 92.0 {
        if en {
            format!("High perceptual quality (VMAF {vmaf_mean:.2}, {banding_txt})")
        } else {
            format!("Высокое визуальное качество (VMAF {vmaf_mean:.2}, {banding_txt})")
        }
    } else if en {
        format!("Moderate compression loss (VMAF {vmaf_mean:.2}, {banding_txt})")
    } else {
        format!("Заметные потери сжатия (VMAF {vmaf_mean:.2}, {banding_txt})")
    };

    Ok(VmafReport {
        vmaf_mean: (vmaf_mean * 100.0).round() / 100.0,
        vmaf_min: (min_vmaf * 100.0).round() / 100.0,
        vmaf_harmonic: (vmaf_harmonic * 100.0).round() / 100.0,
        cambi_mean: (cambi_mean * 100.0).round() / 100.0,
        cambi_max: (max_cambi * 100.0).round() / 100.0,
        timeline_vmaf: seg_vmafs,
        timeline_cambi: seg_cambis,
        quality_verdict,
    })
}

// ── #52: Standalone External 2–4 Video Sync Comparator ───────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct ExternalCompareItem {
    pub index: usize,
    pub path: String,
    pub file_name: String,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub fps_label: String,
    pub size_bytes: u64,
    pub avg_kbps: u32,
    pub frame_data_url: String,
    pub ssim_vs_ref: Option<f64>,
    pub psnr_vs_ref: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ExternalCompareResult {
    pub sec: f64,
    pub duration_sec: f64,
    pub items: Vec<ExternalCompareItem>,
}

pub fn compare_external_videos(
    paths: &PortablePaths,
    file_paths: &[String],
    sec: f64,
    max_width: u32,
    en: bool,
) -> Result<ExternalCompareResult, String> {
    if file_paths.len() < 2 {
        return Err(if en {
            "Select 2 to 4 video files on disk to compare.".into()
        } else {
            "Выберите от 2 до 4 видеофайлов на диске для сравнения.".into()
        });
    }
    let ffmpeg = paths.ffmpeg_exe();
    let ffprobe = paths.ffprobe_exe();
    let b64 = base64::engine::general_purpose::STANDARD;

    let mut items = Vec::new();
    let mut ref_dims = (1920i64, 1080i64);
    let mut ref_path = PathBuf::new();
    let mut min_dur_s = f64::MAX;

    for (idx, raw_p) in file_paths.iter().take(4).enumerate() {
        let p = PathBuf::from(raw_p.trim());
        if !p.is_file() {
            return Err(if en {
                format!("File not found: {}", p.display())
            } else {
                format!("Файл не найден: {}", p.display())
            });
        }
        let meta = probe::probe(&ffprobe, &p, en)?;
        let v = meta.video.as_ref().ok_or_else(|| {
            if en {
                format!("No video stream in {}", meta.file_name)
            } else {
                format!("Нет видеодорожки в {}", meta.file_name)
            }
        })?;
        let dur_s = (meta.duration_ms.unwrap_or(60_000) as f64 / 1000.0).max(0.5);
        min_dur_s = min_dur_s.min(dur_s);
        let clamped_sec = sec.clamp(0.0, (dur_s - 0.1).max(0.0));

        if idx == 0 {
            ref_dims = (v.width.max(16), v.height.max(16));
            ref_path = p.clone();
        }

        let mut args: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into()];
        if clamped_sec > 0.005 {
            args.extend(["-ss".into(), format!("{clamped_sec:.3}")]);
        }
        args.extend([
            "-i".into(),
            p.to_string_lossy().into_owned(),
            "-frames:v".into(),
            "1".into(),
        ]);
        if max_width > 0 {
            args.extend(["-vf".into(), format!("scale='min({max_width},iw)':-2:flags=lanczos")]);
        }
        args.extend([
            "-q:v".into(),
            "2".into(),
            "-f".into(),
            "image2pipe".into(),
            "-vcodec".into(),
            "mjpeg".into(),
            "pipe:1".into(),
        ]);
        let out = proc::std_command(&ffmpeg)
            .args(&args)
            .output()
            .map_err(|e| e.to_string())?;
        if out.stdout.is_empty() {
            return Err(if en {
                format!("Failed to decode frame from {}", meta.file_name)
            } else {
                format!("Не удалось декодировать кадр из {}", meta.file_name)
            });
        }
        let data_url = format!("data:image/jpeg;base64,{}", b64.encode(&out.stdout));

        let (ssim_vs_ref, psnr_vs_ref) = if idx > 0 {
            let (rw, rh) = ref_dims;
            let lavfi = format!(
                "[0:v]scale={rw}:{rh}:flags=lanczos,format=yuv420p[d];[1:v]scale={rw}:{rh}:flags=lanczos,format=yuv420p[r];[d][r]ssim;[0:v]scale={rw}:{rh}:flags=lanczos,format=yuv420p[d2];[1:v]scale={rw}:{rh}:flags=lanczos,format=yuv420p[r2];[d2][r2]psnr"
            );
            let mut m_args = vec!["-hide_banner".to_string(), "-loglevel".to_string(), "info".to_string()];
            if clamped_sec > 0.005 {
                m_args.extend(["-ss".into(), format!("{clamped_sec:.3}")]);
            }
            m_args.extend(["-i".into(), p.to_string_lossy().into_owned()]);
            if clamped_sec > 0.005 {
                m_args.extend(["-ss".into(), format!("{clamped_sec:.3}")]);
            }
            m_args.extend([
                "-i".into(),
                ref_path.to_string_lossy().into_owned(),
                "-frames:v".into(),
                "1".into(),
                "-lavfi".into(),
                lavfi,
                "-f".into(),
                "null".into(),
                "-".into(),
            ]);
            if let Ok(mo) = proc::std_command(&ffmpeg).args(&m_args).output() {
                let stderr = String::from_utf8_lossy(&mo.stderr);
                (parse_ssim_all(&stderr), parse_psnr_avg(&stderr))
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };

        let avg_kbps = if dur_s > 0.5 {
            ((meta.size_bytes as f64 * 8.0 / 1000.0) / dur_s).round() as u32
        } else {
            0
        };
        let fps_val = v.fps_num as f64 / v.fps_den.max(1) as f64;
        items.push(ExternalCompareItem {
            index: idx,
            path: p.to_string_lossy().into_owned(),
            file_name: meta.file_name,
            codec: v.codec.to_uppercase(),
            width: v.width.max(0) as u32,
            height: v.height.max(0) as u32,
            fps_label: format!("{fps_val:.3}").trim_end_matches('0').trim_end_matches('.').to_string(),
            size_bytes: meta.size_bytes,
            avg_kbps,
            frame_data_url: data_url,
            ssim_vs_ref,
            psnr_vs_ref,
        });
    }

    Ok(ExternalCompareResult {
        sec,
        duration_sec: if min_dur_s.is_finite() { min_dur_s } else { 60.0 },
        items,
    })
}

fn parse_ssim_all(stderr: &str) -> Option<f64> {
    for line in stderr.lines().rev() {
        if line.contains("SSIM") {
            if let Some(pos) = line.find("All:") {
                let tail = &line[pos + 4..];
                let num: String = tail
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(v) = num.parse::<f64>() {
                    return Some((v * 10000.0).round() / 10000.0);
                }
            }
        }
    }
    None
}

fn parse_psnr_avg(stderr: &str) -> Option<f64> {
    for line in stderr.lines().rev() {
        if line.contains("PSNR") {
            if let Some(pos) = line.find("average:") {
                let tail = &line[pos + 8..];
                if tail.trim_start().starts_with("inf") {
                    return Some(99.0);
                }
                let num: String = tail
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(v) = num.parse::<f64>() {
                    return Some((v * 100.0).round() / 100.0);
                }
            }
        }
    }
    None
}

// ── #54: TensorRT Engine Cache Manager & Pre-Warm Builder ────────────────────

#[derive(Debug, Clone, Serialize)]
pub struct TrtEngineEntry {
    pub file_name: String,
    pub path: String,
    pub size_bytes: u64,
    pub modified_at: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrewarmResult {
    pub built_count: usize,
    pub engines: Vec<TrtEngineEntry>,
    pub summary: String,
}

pub fn list_trt_engines(paths: &PortablePaths) -> Vec<TrtEngineEntry> {
    let mut out = Vec::new();
    let dirs = [
        paths.models.clone(),
        paths.models.join("custom"),
        paths.rife_models.clone(),
        paths.cache.clone(),
    ];
    for dir in dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() {
                continue;
            }
            let fname = e.file_name().to_string_lossy().into_owned();
            let low = fname.to_ascii_lowercase();
            if low.ends_with(".engine") || low.ends_with(".rtxengine") || low.ends_with(".jitcache") {
                let meta = e.metadata().ok();
                let size_bytes = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                let modified_at = meta
                    .and_then(|m| m.modified().ok())
                    .map(|t| {
                        jiff::Timestamp::try_from(t).map_or_else(
                            |_| String::new(),
                            |timestamp| timestamp.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d %H:%M").to_string(),
                        )
                    })
                    .unwrap_or_default();
                out.push(TrtEngineEntry {
                    file_name: fname,
                    path: p.to_string_lossy().into_owned(),
                    size_bytes,
                    modified_at,
                });
            }
        }
    }
    out.sort_by(|a, b| a.file_name.cmp(&b.file_name));
    out
}

pub fn delete_trt_engine(paths: &PortablePaths, target_path: &str, en: bool) -> Result<Vec<TrtEngineEntry>, String> {
    let canon_data = fs::canonicalize(&paths.data).map_err(|e| e.to_string())?;
    let canon_target = fs::canonicalize(target_path).map_err(|_| {
        if en {
            "Engine cache file not found.".to_string()
        } else {
            "Файл кэша движка не найден.".to_string()
        }
    })?;
    if !canon_target.starts_with(&canon_data) {
        return Err(if en {
            "Refused to delete file outside portable data folder.".into()
        } else {
            "Удаление файлов за пределами папки data запрещено.".into()
        });
    }
    let low = canon_target.to_string_lossy().to_ascii_lowercase();
    if !(low.ends_with(".engine") || low.ends_with(".rtxengine") || low.ends_with(".jitcache")) {
        return Err("Not an engine cache file".into());
    }
    fs::remove_file(&canon_target).map_err(|e| e.to_string())?;
    Ok(list_trt_engines(paths))
}

pub fn prewarm_trt_engines(
    app: &AppHandle,
    paths: &PortablePaths,
    hw: &Hardware,
    app_cfg: &AppSettings,
    resolutions: &[String],
    model_ids: &[String],
    en: bool,
) -> Result<PrewarmResult, String> {
    let ffmpeg = paths.ffmpeg_exe();
    let ffprobe = paths.ffprobe_exe();
    let aji = paths.aji_exe();
    if !aji.is_file() || !ffmpeg.is_file() {
        return Err(if en {
            "Install Engine and FFmpeg on the Components tab first.".into()
        } else {
            "Сначала установите Движок и FFmpeg на вкладке «Компоненты».".into()
        });
    }

    let work_dir = paths
        .effective_temp(&app_cfg.custom_temp_dir)
        .join(format!("prewarm_{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&work_dir).map_err(|e| e.to_string())?;

    let mut pairs = Vec::new();
    for res in resolutions {
        if let Some((ws, hs)) = res.split_once('x') {
            if let (Ok(w), Ok(h)) = (ws.trim().parse::<u32>(), hs.trim().parse::<u32>()) {
                for mid in model_ids {
                    pairs.push((w.max(64) & !1, h.max(64) & !1, mid.clone()));
                }
            }
        }
    }
    if pairs.is_empty() {
        let _ = fs::remove_dir_all(&work_dir);
        return Err(if en {
            "Select at least one resolution and model to pre-warm.".into()
        } else {
            "Выберите хотя бы одно разрешение и модель для компиляции.".into()
        });
    }

    let total = pairs.len();
    let mut built_count = 0usize;

    for (idx, (w, h, model_id)) in pairs.iter().enumerate() {
        let _ = app.emit(
            "prewarm-progress",
            serde_json::json!({
                "current": idx + 1,
                "total": total,
                "label": format!("{model_id} @ {w}×{h}"),
                "pct": ((idx as f64 / total as f64) * 100.0).round(),
            }),
        );

        let dummy_in = work_dir.join(format!("in_{w}x{h}.mkv"));
        if !dummy_in.is_file() {
            let _ = proc::std_command(&ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-y",
                    "-f",
                    "lavfi",
                    "-i",
                    &format!("testsrc2=s={w}x{h}:r=24:d=0.1"),
                    "-frames:v",
                    "2",
                    "-pix_fmt",
                    "yuv420p10le",
                    "-c:v",
                    "ffv1",
                ])
                .arg(&dummy_in)
                .status();
        }
        let Ok(media) = probe::probe(&ffprobe, &dummy_in, en) else { continue };
        let mut r = RenderSettings::default();
        r.auto_model = false;
        r.chain[0].model = model_id.clone();
        let mut warm_app = app_cfg.clone();
        // Force TensorRT / TRT-RTX compilation so `.engine` / `.rtxengine` is materialized even if native_kernels is on
        warm_app.native_kernels = false;
        if warm_app.backend != "tensorrt-rtx" {
            warm_app.backend = "tensorrt".into();
        }
        let plan = crate::engine::plan(&r, &warm_app, &media, paths, hw);
        if !plan.errors.is_empty() {
            continue;
        }
        let conf_path = work_dir.join(format!("warm_{idx}.conf"));
        let dummy_out = work_dir.join(format!("out_{idx}.mkv"));
        let _ = fs::write(&conf_path, crate::engine::conf_ini(&r, &warm_app, &media, &plan.backend));
        let mut inv = crate::engine::aji_args(&r, &warm_app, &media, &plan, paths, &dummy_in, &dummy_out, &conf_path, true);
        inv.args.push("--build-only".into());
        crate::components::require_runtime(&aji, en)?;
        if let Ok(st) = proc::std_command(&aji).args(&inv.args).status() {
            if st.success() {
                built_count += 1;
            }
        }
    }

    let _ = fs::remove_dir_all(&work_dir);
    let _ = app.emit(
        "prewarm-progress",
        serde_json::json!({ "current": total, "total": total, "pct": 100.0, "done": true }),
    );
    let engines = list_trt_engines(paths);
    let summary = if en {
        format!("Pre-warmed {built_count} of {total} TensorRT engine target(s).")
    } else {
        format!("Скомпилировано заранее движков TensorRT: {built_count} из {total}.")
    };
    Ok(PrewarmResult {
        built_count,
        engines,
        summary,
    })
}

// ── #59: 1-Click External `mpv` 10-bit / HDR Sync Split Comparison ───────────

pub fn find_mpv_executable(paths: &PortablePaths, configured: &str) -> Option<PathBuf> {
    if !configured.trim().is_empty() {
        let p = PathBuf::from(configured.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let mut candidates = vec![
        paths.components.join("mpv").join("mpv.exe"),
        paths.root.join("mpv.exe"),
        PathBuf::from(r"C:\Program Files\mpv\mpv.exe"),
        PathBuf::from(r"C:\ProgramData\chocolatey\bin\mpv.exe"),
    ];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(PathBuf::from(&local).join("Programs").join("mpv").join("mpv.exe"));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        candidates.push(
            PathBuf::from(&profile)
                .join("scoop")
                .join("apps")
                .join("mpv")
                .join("current")
                .join("mpv.exe"),
        );
    }
    for c in candidates {
        if c.is_file() {
            return Some(c);
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for dir in std::env::split_paths(&path_var) {
            let exe = dir.join("mpv.exe");
            if exe.is_file() {
                return Some(exe);
            }
        }
    }
    None
}

pub fn open_mpv_compare(
    paths: &PortablePaths,
    app_cfg: &AppSettings,
    job: &Job,
    en: bool,
) -> Result<String, String> {
    let mpv = find_mpv_executable(paths, &app_cfg.mpv_path).ok_or_else(|| {
        if en {
            "mpv.exe was not found in PATH or Settings. Specify the path to mpv.exe in Settings -> OS & Player Integration.".to_string()
        } else {
            "Плеер mpv.exe не найден в системе. Укажите путь к mpv.exe на вкладке «Настройки».".to_string()
        }
    })?;

    let out_p = Path::new(&job.output);
    let src_p = Path::new(&job.input);
    if !out_p.is_file() || !src_p.is_file() {
        return Err(if en {
            "Both source and completed output video files must exist on disk.".into()
        } else {
            "Для запуска сравнения в mpv на диске должны существовать и исходник, и готовый файл.".into()
        });
    }

    let ffprobe = paths.ffprobe_exe();
    let out_meta = probe::probe(&ffprobe, out_p, en)?;
    let (ow, oh) = out_meta
        .video
        .as_ref()
        .map(|v| (v.width.max(640), v.height.max(360)))
        .unwrap_or((3840, 2160));
    let half_w = (ow / 2) & !1;

    let split_graph = format!(
        "[vid2]scale={ow}:{oh}:flags=lanczos,crop={half_w}:{oh}:0:0,drawbox=x={}:y=0:w=2:h={oh}:color=white@0.85:t=fill[left];\
         [vid1]crop={half_w}:{oh}:{half_w}:0[right];\
         [left][right]hstack=inputs=2[vo]",
        (half_w - 2).max(0)
    );
    let src_only_graph = format!("[vid2]scale={ow}:{oh}:flags=lanczos[vo]");
    let out_only_graph = "[vid1]null[vo]";

    let temp_dir = paths.effective_temp(&app_cfg.custom_temp_dir);
    let input_conf = temp_dir.join("aus_mpv_compare_input.conf");
    let conf_body = format!(
        "1 set lavfi-complex \"{src_only_graph}\"; show-text \"[1] Source (scaled to {ow}x{oh})\"\n\
         2 set lavfi-complex \"{out_only_graph}\"; show-text \"[2] Upscaled Output ({ow}x{oh})\"\n\
         3 set lavfi-complex \"{split_graph}\"; show-text \"[3] 50/50 Split: Left = Source | Right = Upscaled\"\n"
    );
    let _ = atomic_write(&input_conf, conf_body.as_bytes());

    let mut cmd = std::process::Command::new(&mpv);
    cmd.args([
        &job.output,
        &format!("--external-file={}", job.input),
        &format!("--lavfi-complex={split_graph}"),
        &format!("--input-conf={}", input_conf.display()),
        "--osd-playing-msg=Keys [1]=Source  [2]=Upscaled  [3]=50/50 Split",
        "--keep-open=yes",
    ]);
    cmd.spawn().map_err(|e| format!("mpv launch error: {e}"))?;

    Ok(if en {
        "Launched mpv 10-bit Split Comparison (press keys 1 / 2 / 3 inside mpv to switch views).".into()
    } else {
        "Запущено 10-битное сравнение в mpv (клавиши 1 / 2 / 3 внутри mpv переключают Исходник / Апскейл / Сплит 50/50).".into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_upscaled_844p_canvas_vs_genuine_1080p() {
        verify_canvas(1500,844);
    }
    #[test]
    fn detects_upscaled_sd_canvas() {
        verify_canvas(1024,576);
    }
    fn verify_canvas(nw:usize,nh:usize) {
        let sw = 1920usize;
        let sh = 1080usize;

        // Synthesize crisp 1px anime line-art on a test canvas, then bilinear-upscale to 1080p
        let mut native = vec![28u8; nw * nh];
        for y in 40..(nh - 40) {
            for x in 40..(nw - 40) {
                if (x * 7 + y * 3) % 19 == 0 || (x.abs_diff(y * 16 / 9) <= 1) {
                    native[y * nw + x] = 235;
                }
            }
        }
        // Bilinear upscale `native` -> `upscaled` (`1920×1080`)
        let mut upscaled = vec![0u8; sw * sh];
        for oy in 0..sh {
            let sy = ((oy as f32 + 0.5) * (nh as f32 / sh as f32) - 0.5).clamp(0.0, (nh - 1) as f32);
            let y0 = sy.floor() as usize;
            let y1 = (y0 + 1).min(nh - 1);
            let wy = sy - y0 as f32;
            for ox in 0..sw {
                let sx = ((ox as f32 + 0.5) * (nw as f32 / sw as f32) - 0.5).clamp(0.0, (nw - 1) as f32);
                let x0 = sx.floor() as usize;
                let x1 = (x0 + 1).min(nw - 1);
                let wx = sx - x0 as f32;
                let p00 = native[y0 * nw + x0] as f32;
                let p10 = native[y0 * nw + x1] as f32;
                let p01 = native[y1 * nw + x0] as f32;
                let p11 = native[y1 * nw + x1] as f32;
                let top = p00 + (p10 - p00) * wx;
                let bot = p01 + (p11 - p01) * wx;
                upscaled[oy * sw + ox] = (top + (bot - top) * wy).round() as u8;
            }
        }

        let rep = analyze_native_res_frames(&[upscaled], sw as u32, sh as u32, true);
        assert!(rep.is_upscaled, "Expected upscaled detection, got {:?}", rep);
        assert_eq!(rep.detected_height, nh as u32);

        // Genuine crisp 1px checkerboard/line pattern at native 1080p must NOT trigger false positive
        let mut genuine = vec![24u8; sw * sh];
        for y in 20..(sh - 20) {
            for x in 20..(sw - 20) {
                if (x + y) % 2 == 0 && (x * 5 + y * 11) % 13 == 0 {
                    genuine[y * sw + x] = 240;
                }
            }
        }
        let rep_gen = analyze_native_res_frames(&[genuine], sw as u32, sh as u32, false);
        assert!(!rep_gen.is_upscaled);
        assert_eq!(rep_gen.detected_height, 1080);
    }


    #[test]
    fn effective_descaling_and_credit_mask_graph_valid() {
        assert_eq!(effective_descaling_dims(844, 1920, 1080), Some((1500, 844)));
        assert_eq!(effective_descaling_dims(1080, 1920, 1080), None);
        assert_eq!(effective_descaling_dims(0, 1920, 1080), None);
        let fc = credit_mask_filter_complex(1, None, 1500, 844, 1920, 1080, 3840, 2160, Some("deband"));
        assert!(fc.contains("maskedmerge"));
        assert!(fc.contains("[vout]"));
    }
}
