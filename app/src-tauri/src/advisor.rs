//! Studio media intelligence & export tools:
//! - Smart Source Advisor (`idet` telecine/interlace + black-level & bitrate diagnostics)
//! - Interactive Timeline Filmstrip thumbnail generator
//! - Split / Animated Swipe Before-vs-After Demo Video (`MP4`) exporter
//! - Completed Output Bitrate & Stream Inspector (24-bucket bitrate sparkline)
//! - `4×4` Episode Contact Sheet (`PNG`) & Animated `WebP` / `GIF` loop exporters
//! - AMV / Sakuga Scene-Cut Detector (`.scenes.csv`, CMX3600 `.edl`, and shot splitter)

use crate::engine;
use crate::hw::Hardware;
use crate::portable::{atomic_write, PortablePaths};
use crate::probe::{self, MediaInfo};
use crate::proc;
use crate::settings::{AppSettings, RenderSettings};
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct SourceAdvice {
    pub findings: Vec<String>,
    pub deinterlace: Option<String>,
    pub fix_black_level: bool,
    pub dedot: bool,
    pub deband: bool,
    pub temporal_fix: bool,
    pub suggested_model: Option<String>,
}

pub fn parse_idet_summary(stderr: &str) -> (u64, u64, u64, u64) {
    let (mut tff, mut bff, mut prog, mut rep) = (0u64, 0u64, 0u64, 0u64);
    for line in stderr.lines() {
        if line.contains("Multi frame detection:") {
            let value = |label: &str| line.split_once(label)
                .and_then(|(_, tail)| tail.split_whitespace().next())
                .and_then(|n| n.parse::<u64>().ok()).unwrap_or_default();
            (tff,bff,prog) = (value("TFF:"),value("BFF:"),value("Progressive:"));
        } else if line.contains("Repeated Fields:") {
            let nums: Vec<u64> = line
                .split(|c: char| !c.is_ascii_digit())
                .filter(|s| !s.is_empty())
                .filter_map(|s| s.parse().ok())
                .collect();
            if nums.len() >= 3 {
                // Neither, Top, Bottom -> Top + Bottom = telecine repeated fields
                rep = nums[nums.len() - 2] + nums[nums.len() - 1];
            }
        }
    }
    (tff, bff, prog, rep)
}

pub(crate) fn flat_noise(data:&[u8],w:usize,h:usize)->Option<f64>{
    if w<4||h<4{return None;}
    let mut total=0usize;
    let mut hist=[0usize;1021];
    for frame in data.chunks_exact(w*h).take(16){
        for y in (1..h-1).step_by(2){
            for x in (1..w-1).step_by(2){
                let i=y*w+x;
                let near=[frame[i-1],frame[i+1],frame[i-w],frame[i+w]];
                if near.iter().max()? - near.iter().min()? > 16 {continue;}
                let residual=(4*frame[i] as i32-near.iter().map(|&v|v as i32).sum::<i32>()).unsigned_abs();
                hist[residual as usize]+=1;
                total+=1;
            }
        }
    }
    if total<100{return None;}
    let mut sum=0;
    for (i,n) in hist.iter().enumerate(){sum+=n;if sum*2>=total{return Some(i as f64/4.0);}}
    None
}

#[test]
fn flat_noise_ignores_empty_and_measures_flat_fields(){
    assert_eq!(flat_noise(&[],32,32),None);
    assert_eq!(flat_noise(&[128;1024],32,32),Some(0.0));
    let noisy:Vec<u8>=(0..1024).map(|p|if (p%32+p/32)%2==0{130}else{126}).collect();
    assert_eq!(flat_noise(&noisy,32,32),Some(4.0));
}

static ANALYSIS: std::sync::LazyLock<tokio::sync::watch::Sender<u64>> =
    std::sync::LazyLock::new(||tokio::sync::watch::channel(0).0);

#[tauri::command]
pub fn cancel_source_analysis() {
    ANALYSIS.send_modify(|epoch|*epoch=epoch.wrapping_add(1));
}

pub async fn analyze_source(ffmpeg: &Path, media: &MediaInfo, en: bool) -> Result<SourceAdvice, String> {
    cancel_source_analysis();
    let mut cancelled=ANALYSIS.subscribe();
    let mut findings = Vec::new();
    let mut deinterlace: Option<String> = None;
    let mut fix_black_level = false;
    let dedot = false;
    let mut deband = false;
    let mut temporal_fix = false;

    let Some(v) = &media.video else {
        return Err(if en { "No video stream found.".into() } else { "Видеопоток не найден.".into() });
    };

    let mut suggested_model: Option<String> = if v.height > 0 && v.height < 720 {
        findings.push(if en {
            format!("SD resolution ({}×{}): SD V1β34 Compact model is optimal.", v.width, v.height)
        } else {
            format!("Низкое разрешение SD ({}×{}): оптимальна модель SD V1β34 Compact.", v.width, v.height)
        });
        if v.height <= 576 {

            findings.push(if en {
                "Check lines for rainbow artifacts before trying Dedot.".into()
            } else {
                "Проверьте контуры на радужный муар перед включением Dedot.".into()
            });
        }
        Some("sd-compact".into())
    } else {
        Some("hd-balanced".into())
    };

    // Bitrate-per-pixel compression check
    if !media.is_image {
        if let Some(dur_ms) = media.duration_ms.filter(|&d| d > 1000) {
            let fps = if v.fps_den > 0 { (v.fps_num as f64 / v.fps_den as f64).max(1.0) } else { 24.0 };
            let total_bps = (media.size_bytes as f64 * 8.0) / (dur_ms as f64 / 1000.0);
            let vid_bps = (total_bps - media.audio_bitrate_kbps as f64 * 1000.0).max(200_000.0);
            let bpp = vid_bps / ((v.width.max(1) * v.height.max(1)) as f64 * fps);
            if bpp < 0.045 {
                temporal_fix = true;
                deband = true;
                findings.push(if en {
                    format!("Low bits-per-pixel ({bpp:.3} bpp): Temporal Fix + Deband recommended to clean mosquito noise and sky banding.")
                } else {
                    format!("Сильное сжатие источника ({bpp:.3} бит/пикс.): рекомендуется включить Temporal Fix и Deband против шума и ступенек.")
                });
            } else if v.bit_depth == 8 {
                deband = true;
                findings.push(if en {
                    "8-bit source video: enabling post-upscale Deband + 10-bit output eliminates gradient banding.".into()
                } else {
                    "8-битный источник: фильтр Deband в сочетании с 10-битным кодированием уберёт полосы на градиентах.".into()
                });
            }
        }
    }

    // Run FFmpeg `idet` + `metadata=mode=print` on `signalstats` for 48 frames in the middle of the video
    if !media.is_image && ffmpeg.is_file() {
        let seek_s = media.duration_ms.unwrap_or(0) as f64 / 1000.0 * 0.35;
        let mut cmd = proc::command(ffmpeg);
        cmd.kill_on_drop(true).args(["-nostdin","-hide_banner", "-nostats","-threads","2"]);
        if seek_s > 2.0 {
            cmd.args(["-ss", &format!("{seek_s:.2}")]);
        }
        cmd.args([
            "-i",
            &media.path,
            "-frames:v",
            "48",
            "-vf",
            "idet,signalstats,metadata=mode=print,blurdetect,blockdetect,crop=min(iw\\,512):min(ih\\,288),format=gray",
            "-an", "-f",
            "rawvideo",
            "-",
        ]);
        let output = tokio::select! {
            _ = cancelled.changed() => return Err("cancelled".into()),
            result = tokio::time::timeout(std::time::Duration::from_secs(30),cmd.output()) => result.ok().and_then(Result::ok)
        };
        if let Some(out) = output.filter(|out|out.status.success()) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let metric = |key: &str| stderr.lines().find_map(|line|
                line.split_once(key)?.1.trim().parse::<f64>().ok().filter(|n| n.is_finite()));
            let blur = metric("blur mean:");
            let blocks = metric("block mean:");
            // Median high-frequency residual in flat neighbourhoods, in 8-bit luma levels.
            let noise = flat_noise(&out.stdout, (v.width as usize).min(512), (v.height as usize).min(288));
            if let (Some(b),Some(k),Some(n))=(blur,blocks,noise) {
                findings.push(if en {format!("Sample estimates: edge blur {b:.1} px, blocking index {k:.2}, flat-area noise {n:.1}/255.")}
                    else {format!("Оценка по выборке. Размытие границ {b:.1} пикс., индекс блочности {k:.2}, шум ровных областей {n:.1}/255.")});
                if k>1.8 || n>3.0 {
                    findings.push(if en {"Inspect flat areas for compression artifacts before sharpening."}
                        else {"Перед повышением резкости проверьте ровные участки на артефакты сжатия."}.into());
                } else if b>=6.0 && v.height>=720 {
                    suggested_model=Some("hd-sharp-balanced".into());
                }
            }
            let (tff, bff, prog, rep) = parse_idet_summary(&stderr);
            let interlaced_frames = tff + bff;
            let fps_approx = if v.fps_den > 0 { v.fps_num as f64 / v.fps_den as f64 } else { 0.0 };

            if rep >= 6 && (29.5..=30.5).contains(&fps_approx) && (interlaced_frames < 8 || prog > 2 * interlaced_frames) {
                findings.push(if en { "Mixed cadence. Inspect motion before enabling IVTC." }
                    else { "Неоднозначный ритм кадров. Проверьте движение перед включением IVTC." }.into());
            } else if rep >= 6 && (29.5..=30.5).contains(&fps_approx) {
                deinterlace = Some("ivtc".into());
                findings.push(if en {
                    format!("3:2 Telecine pattern detected ({rep} repeated fields at ~29.97 fps): enable IVTC to restore native 23.976 fps.")
                } else {
                    format!("Обнаружен телесин 3:2 ({rep} повторных полуполей при 29,97 к/с): включите IVTC для возврата чистых 23,976 к/с.")
                });
            } else if (interlaced_frames > prog && interlaced_frames >= 8) || v.interlaced {
                deinterlace = Some("bwdif".into());
                findings.push(if en {
                    "Interlaced scan combing detected: enable BWDIF deinterlacing.".into()
                } else {
                    "Обнаружена чересстрочная «гребёнка»: рекомендуется деинтерлейсинг BWDIF.".into()
                });
            }

            // Check minimum luma YMIN across sampled frames for washed-out double-limited black (YMIN >= 20 on 8-bit scale)
            let mut ymin_vals: Vec<f64> = Vec::new();
            for line in stderr.lines() {
                if let Some((_, raw)) = line.split_once("lavfi.signalstats.YMIN=") {
                    if let Ok(val) = raw.trim().parse::<f64>() {
                        // Normalize 10-bit (0..1023) to 8-bit (0..255)
                        let norm = val / 2f64.powi(v.bit_depth.clamp(8,16) as i32 - 8);
                        ymin_vals.push(norm);
                    }
                }
            }
            if !ymin_vals.is_empty() {
                let min_y = ymin_vals.iter().copied().fold(255.0_f64, f64::min);
                if (19.0..=42.0).contains(&min_y) {
                    fix_black_level = true;
                    findings.push(if en {
                        format!("Elevated black floor detected (YMIN ≈ {min_y:.0}): double-limited TV range washout can be restored with Black Level Fix.")
                    } else {
                        format!("Завышенный уровень чёрного (YMIN ≈ {min_y:.0}): выцветший серый чёрный можно исправить коррекцией уровня чёрного.")
                    });
                }
            }
        } else {
            findings.push(if en {"Frame analysis unavailable. Suggestions use metadata only."}
                else {"Анализ кадров недоступен. Советы основаны только на метаданных."}.into());
        }
    }

    if !media.is_image && !media.is_sequence && ffmpeg.is_file() {
        let sec=media.duration_ms.unwrap_or_default().max(0) as f64 * 0.00035;
        let sample=tokio::select!{
            _=cancelled.changed()=>return Err("cancelled".into()),
            result=tokio::time::timeout(std::time::Duration::from_secs(8),
                crate::lab::read(ffmpeg,Path::new(&media.path),sec))=>result.ok().flatten()
        };
        if let Some(r)=sample {
            let mut hints=Vec::new();
            if r.thin_lines {hints.push(if en {"fine lines"} else {"тонкие линии"});}
            if !r.faces.is_empty() {hints.push(if en {"faces"} else {"лица"});}
            if r.text_like {hints.push(if en {"possible text"} else {"возможный текст"});}
            if r.flicker>=3. {hints.push(if en {"brightness fluctuations"} else {"перепады яркости"});}
            if !hints.is_empty() && v.height>=720 {
                suggested_model=Some("hd-balanced".into());
                let signs=hints.join(", ");
                findings.push(if en {format!("At {sec:.1} s we found {signs}. Balanced avoids extra sharpening.")}
                    else {format!("На отметке {sec:.1} с видны {signs}. Рекомендуем Balanced без дополнительной резкости.")});
            }
        }
    }

    if v.height==1080 && v.width<=2048 && !v.interlaced && !media.is_image && ffmpeg.is_file(){
        let path=ffmpeg.to_owned();
        let item=media.clone();
        let result=tokio::select!{
            _=cancelled.changed()=>return Err("cancelled".into()),
            res=tokio::task::spawn_blocking(move||crate::wave5::detect_native_resolution(&path,&item,en))=>res
        };
        if let Ok(Ok(report))=result {findings.push(report.summary);}
    }

    if findings.is_empty() {
        findings.push(if en {
            "No scan or black level issues detected in this sample. Review motion before changing frame rate.".into()
        } else {
            "В выборке не обнаружено проблем развёртки и уровня чёрного. Проверьте движение перед изменением частоты кадров.".into()
        });
    }

    Ok(SourceAdvice {
        findings,
        deinterlace,
        fix_black_level,
        dedot,
        deband,
        temporal_fix,
        suggested_model,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct FilmstripThumb {
    pub sec: f64,
    pub data_url: String,
    pub highlight: Option<&'static str>,
}

fn frame_scores(data: &[u8]) -> Option<[f64;3]> {
    const AREA: usize = 96*54;
    if data.len()<AREA*3 {return None;}
    let (a,b,c) = (&data[..AREA],&data[AREA..2*AREA],&data[2*AREA..3*AREA]);
    let mean = b.iter().map(|&x| x as f64).sum::<f64>() / AREA as f64;
    let delta = |x:&[u8],y:&[u8]| x.iter().zip(y).map(|(i,j)| i.abs_diff(*j) as f64).sum::<f64>() / AREA as f64;
    let left = delta(a,b);
    let right = delta(b,c);
    if !(14.0..235.0).contains(&mean) || left.max(right)>42.0 {return None;}
    let edges = b.chunks_exact(96).flat_map(|row|row.windows(2)).map(|p|p[0].abs_diff(p[1]) as f64).sum::<f64>() / AREA as f64;
    if edges < 0.6 {return None;}
    let motion = left.min(right);
    Some([edges/(1.0+motion), motion, (140.0-mean).max(0.0)/(1.0+edges)])
}

fn sample_scores(ffmpeg:&Path, file:&Path, sec:f64) -> Option<[f64;3]> {
    let output = proc::std_command(ffmpeg).args(["-nostdin","-v","error","-ss",&format!("{sec:.3}"),"-i"])
        .arg(file).args(["-an","-sn","-frames:v","3","-vf","scale=96:54,format=gray","-f","rawvideo","pipe:1"])
        .output().ok()?;
    frame_scores(&output.stdout)
}

pub fn generate_filmstrip(
    ffmpeg: &Path,
    media_path: &Path,
    duration_ms: u64,
    count: usize,
    en: bool,
) -> Result<Vec<FilmstripThumb>, String> {
    use base64::Engine as _;
    if !ffmpeg.is_file() {
        return Err(if en { "FFmpeg not installed.".into() } else { "FFmpeg не установлен.".into() });
    }
    if probe::is_image_path(media_path) || duration_ms == 0 {
        let mut out = Vec::new();
        if let Ok(jpg) = crate::preview::extract_ffmpeg_jpeg(ffmpeg, media_path, 0.0, 240, en) {
            out.push(FilmstripThumb {
                highlight: None,
                sec: 0.0,
                data_url: format!(
                    "data:image/jpeg;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&jpg)
                ),
            });
        }
        return Ok(out);
    }
    let dur_s = (duration_ms as f64 / 1000.0).max(0.05);
    let n = count.clamp(4, 12);
    let mut out = Vec::with_capacity(n);
    let mut scores = Vec::new();
    for i in 0..n {
        let ratio = (i as f64 + 0.5) / (n as f64);
        let sec = (dur_s * ratio).clamp(0.0, (dur_s - 0.04).max(0.0));
        if let Ok(jpg) = crate::preview::extract_ffmpeg_jpeg(ffmpeg, media_path, sec, 240, en) {
            scores.push(sample_scores(ffmpeg,media_path,sec));
            out.push(FilmstripThumb {
                highlight: None,
                sec: (sec * 10.0).round() / 10.0,
                data_url: format!(
                    "data:image/jpeg;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(&jpg)
                ),
            });
        }
    }
    for (column,label) in [(1,"motion"),(2,"shadow"),(0,"detail")] {
        let winner = scores.iter().enumerate().filter_map(|(i,s)| {
            let value=s.as_ref()?[column];
            (out[i].highlight.is_none() && value>0.1).then_some((i,value))
        }).max_by(|a,b|a.1.total_cmp(&b.1));
        if let Some((index,_)) = winner {out[index].highlight=Some(label);}
    }
    Ok(out)
}

/// Renders a 5..10s Before/After Split or Animated-Swipe comparison MP4 video.
#[allow(clippy::too_many_arguments)]
pub fn export_comparison_video(
    paths: &PortablePaths,
    app_settings: &AppSettings,
    hw: &Hardware,
    media: &MediaInfo,
    render: &RenderSettings,
    start_sec: f64,
    duration_sec: f64,
    animated_swipe: bool,
    out_mp4: &Path,
    en: bool,
) -> Result<(), String> {
    let ffmpeg = paths.ffmpeg_exe();
    let ffprobe = paths.ffprobe_exe();
    let aji = paths.aji_exe();
    if !ffmpeg.is_file() || !ffprobe.is_file() || !aji.is_file() {
        return Err(if en {
            "FFmpeg and the neural engine must be installed.".into()
        } else {
            "Для экспорта демо-видео нужны FFmpeg и нейросетевой движок.".into()
        });
    }

    let id = uuid::Uuid::new_v4().to_string();
    let clip_in = paths.temp.join(format!("cmp_in_{id}.mkv"));
    let clip_pre = paths.temp.join(format!("cmp_pre_{id}.mkv"));
    let clip_aji = paths.temp.join(format!("cmp_aji_{id}.mkv"));
    let conf_path = paths.temp.join(format!("cmp_{id}.conf"));

    let dur = duration_sec.clamp(2.0, 15.0);
    let (raw_sw, raw_sh) = media.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
    let crop_opt = engine::effective_crop_rect(render, raw_sw, raw_sh);

    // 1. Cut clean short source segment (applying crop so Before & After share exact framing)
    let mut cut_args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-ss".into(),
        format!("{:.3}", start_sec.max(0.0)),
        "-t".into(),
        format!("{dur:.3}"),
        "-i".into(),
        media.path.clone(),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a?".into(),
    ];
    if let Some((cw, ch, cx, cy)) = crop_opt {
        cut_args.extend(["-vf".into(), format!("crop={cw}:{ch}:{cx}:{cy},format=yuv420p10le")]);
    }
    cut_args.extend([
        "-c:v".into(),
        "ffv1".into(),
        "-level".into(),
        "3".into(),
        "-c:a".into(),
        "copy".into(),
        clip_in.to_string_lossy().into_owned(),
    ]);

    let cut = proc::std_command(&ffmpeg).args(&cut_args).output().map_err(|e| e.to_string())?;
    if !cut.status.success() {
        let _ = std::fs::remove_file(&clip_in);
        return Err(String::from_utf8_lossy(&cut.stderr).trim().to_string());
    }

    let mut sub_media = probe::probe(&ffprobe, &clip_in, en).map_err(|e| {
        let _ = std::fs::remove_file(&clip_in);
        e
    })?;

    let mut cmp_render = render.clone();
    cmp_render.trim_enabled = false;
    cmp_render.crop.enabled = false;

    let tonemap_active = cmp_render.color_mode == "tonemap_sdr" && engine::is_hdr_media(media);
    let restore_active = crate::jobs::has_active_restore(&cmp_render);
    let mut aji_src_path = clip_in.clone();

    if restore_active || tonemap_active {
        let mut vfs = crate::jobs::pre_vf_parts(&cmp_render, &sub_media, tonemap_active);
        vfs.push("format=yuv420p10le".into());
        let pre_out = proc::std_command(&ffmpeg)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-i",
                &clip_in.to_string_lossy(),
                "-map",
                "0:v:0",
                "-vf",
                &vfs.join(","),
                "-c:v",
                "ffv1",
                "-level",
                "3",
                &clip_pre.to_string_lossy(),
            ])
            .output()
            .map_err(|e| e.to_string())?;
        if !pre_out.status.success() {
            let _ = std::fs::remove_file(&clip_in);
            let _ = std::fs::remove_file(&clip_pre);
            return Err(String::from_utf8_lossy(&pre_out.stderr).trim().to_string());
        }
        if let Ok(pm) = probe::probe(&ffprobe, &clip_pre, en) {
            sub_media = pm;
        }
        aji_src_path = clip_pre.clone();
        cmp_render.restore.enabled = false;
        cmp_render.deinterlace = "off".into();
        if tonemap_active {
            cmp_render.color_mode = "preserve".into();
        }
    }

    cmp_render.encode.encoder = "ffv1".into();
    cmp_render.container = "mkv".into();
    if cmp_render.rife.enabled && crate::engine::uses_external_interpolation(&cmp_render) {
        cmp_render.rife.engine = "rife".into();
        cmp_render.rife.model = "426".into();
    }

    let pl = engine::plan(&cmp_render, app_settings, &sub_media, paths, hw);
    if !pl.errors.is_empty() {
        let _ = std::fs::remove_file(&clip_in);
        let _ = std::fs::remove_file(&clip_pre);
        return Err(pl.errors.join("; "));
    }

    let _ = std::fs::write(&conf_path, engine::conf_ini(&cmp_render, app_settings, &sub_media, &pl.backend, pl.native_fp8));
    let inv = engine::aji_args(
        &cmp_render,
        app_settings,
        &sub_media,
        &pl,
        paths,
        &aji_src_path,
        &clip_aji,
        &conf_path,
        true,
    );
    crate::components::require_runtime(&aji, en)?;
    let aji_res = proc::std_command(&aji).args(&inv.args).output().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&conf_path);
    let _ = std::fs::remove_file(&clip_pre);
    if !aji_res.status.success() {
        let _ = std::fs::remove_file(&clip_in);
        let _ = std::fs::remove_file(&clip_aji);
        return Err(String::from_utf8_lossy(&aji_res.stderr).lines().last().unwrap_or("aji_encode failed").to_string());
    }

    let ow = pl.chain.final_w.max(2);
    let oh = pl.chain.final_h.max(2);
    let ofps = format!("{}/{}", pl.out_fps_num.max(1), pl.out_fps_den.max(1));

    let mut post_parts: Vec<String> = Vec::new();
    if render.mastering.deband {
        post_parts.push("deband=1thr=0.02:2thr=0.02:3thr=0.02:blur=1".into());
    }
    if render.mastering.grain_strength > 0 {
        post_parts.push(format!("noise=alls={}:allf=t+u", render.mastering.grain_strength.min(25)));
    }
    if let Ok(Some(lut_vf)) = crate::lut::mastering_color_vf(&render.mastering, &paths.temp) {
        post_parts.push(lut_vf);
    }
    let post_vf_prefix = if post_parts.is_empty() {
        String::new()
    } else {
        format!("{},", post_parts.join(","))
    };

    // Composite Before (left) and After (right) with pixel-locked alignment & crimson divider!
    let filter = if animated_swipe {
        format!(
            "[0:v]fps={ofps},scale={ow}:{oh}:flags=neighbor,setsar=1,format=yuv420p[src];\
             [1:v]{post_vf_prefix}setsar=1,format=yuva420p[ups];\
             color=c=black:s={ow}x{oh}:r={ofps}:d={dur:.3},format=gray[m0];\
             color=c=white:s={ow}x{oh}:r={ofps}:d={dur:.3},format=gray[m1];\
             [m0][m1]overlay=x='trunc(W*(0.5+0.36*sin(2*PI*t/4))/2)*2':y=0:shortest=1,format=gray[mask];\
             [ups][mask]alphamerge[ups_a];\
             color=c=#ff244a:s=4x{oh}:r={ofps}:d={dur:.3}[bar];\
             [src][ups_a]overlay=x=0:y=0:shortest=1[comp];\
             [comp][bar]overlay=x='trunc(W*(0.5+0.36*sin(2*PI*t/4))/2)*2-2':y=0:shortest=1,format=yuv420p[vout]"
        )
    } else {
        let half_w = (ow / 2) & !1;
        format!(
            "[0:v]fps={ofps},scale={ow}:{oh}:flags=neighbor,setsar=1,crop={half_w}:{oh}:0:0,format=yuv420p[left];\
             [1:v]{post_vf_prefix}setsar=1,crop={}:{oh}:{half_w}:0,format=yuv420p[right];\
             [left][right]hstack=inputs=2,drawbox=x={}-2:y=0:w=4:h={oh}:color=#ff244a:t=fill[vout]",
            ow - half_w,
            half_w
        )
    };

    let partial = engine::partial_path(out_mp4);
    let use_nvenc = hw.encoders.iter().any(|e| e.name == "h264_nvenc") && ow <= 4096 && oh <= 4096;
    let mut ff_args: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-y".into(),
        "-i".into(),
        clip_in.to_string_lossy().into_owned(),
        "-i".into(),
        clip_aji.to_string_lossy().into_owned(),
        "-filter_complex".into(),
        filter,
        "-map".into(),
        "[vout]".into(),
        "-map".into(),
        "0:a:0?".into(),
    ];
    if use_nvenc {
        ff_args.extend(["-c:v".into(), "h264_nvenc".into(), "-preset".into(), "p5".into(), "-cq".into(), "18".into()]);
    } else {
        ff_args.extend(["-c:v".into(), "libx264".into(), "-preset".into(), "medium".into(), "-crf".into(), "17".into()]);
    }
    ff_args.extend([
        "-pix_fmt".into(),
        "yuv420p".into(),
        "-c:a".into(),
        "aac".into(),
        "-b:a".into(),
        "192k".into(),
        "-movflags".into(),
        "+faststart".into(),
        partial.to_string_lossy().into_owned(),
    ]);

    let mux = proc::std_command(&ffmpeg).args(&ff_args).output().map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&clip_in);
    let _ = std::fs::remove_file(&clip_aji);

    if !mux.status.success() {
        let _ = std::fs::remove_file(&partial);
        return Err(String::from_utf8_lossy(&mux.stderr).trim().to_string());
    }
    if let Some(parent) = out_mp4.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if out_mp4.exists() {
        let _ = std::fs::remove_file(out_mp4);
    }
    std::fs::rename(&partial, out_mp4).map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputInspection {
    pub output_path: String,
    pub output_bytes: u64,
    pub source_bytes: u64,
    pub size_ratio_pct: f64,
    pub duration_sec: f64,
    pub avg_video_kbps: u32,
    pub peak_video_kbps: u32,
    pub buckets_kbps: Vec<u32>,
    pub video_summary: String,
    pub audio_summary: String,
    pub subs_count: usize,
    pub is_image: bool,
    pub ssim_score: Option<f64>,
    pub psnr_db: Option<f64>,
}

pub fn parse_ssim_psnr_stderr(stderr: &str) -> (Option<f64>, Option<f64>) {
    let mut ssim = None;
    let mut psnr = None;
    for line in stderr.lines() {
        if line.contains("SSIM") {
            if let Some(pos) = line.find("All:") {
                let tok: String = line[pos + 4..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(v) = tok.parse::<f64>() {
                    ssim = Some(v);
                }
            }
        }
        if line.contains("PSNR") {
            if let Some(pos) = line.find("average:") {
                let tok: String = line[pos + 8..]
                    .chars()
                    .take_while(|c| c.is_ascii_digit() || *c == '.')
                    .collect();
                if let Ok(v) = tok.parse::<f64>() {
                    if v.is_finite() {
                        psnr = Some(v);
                    }
                }
            }
        }
    }
    (ssim, psnr)
}

fn measure_pair_ssim_psnr(
    ffmpeg: &Path,
    src_path: &Path,
    out_path: &Path,
    out_w: i64,
    out_h: i64,
    seek_sec: f64,
    is_image: bool,
    job: &crate::jobs::Job,
) -> (Option<f64>, Option<f64>) {
    if !ffmpeg.is_file() || !src_path.is_file() || !out_path.is_file() || out_w < 16 || out_h < 16 {
        return (None, None);
    }
    let mut cmd = proc::std_command(ffmpeg);
    cmd.args(["-hide_banner", "-nostats"]);
    let mut sync = String::new();
    if !is_image {
        let Some((start, len)) = crate::engine::metric_window(job, seek_sec) else { return (None,None); };
        sync = format!("fps={},", crate::engine::metric_fps(&job.media));
        cmd.args(["-ss", &format!("{seek_sec:.6}"), "-t", &format!("{len:.6}"), "-i",
            &out_path.to_string_lossy(), "-ss", &format!("{start:.6}"), "-t", &format!("{len:.6}")]);
    } else {
        cmd.args(["-i", &out_path.to_string_lossy()]);
    }
    let crop = job.media.video.as_ref()
        .and_then(|v| crate::engine::effective_crop_rect(&job.settings,v.width,v.height))
        .map(|(w,h,x,y)| format!("crop={w}:{h}:{x}:{y},")).unwrap_or_default();
    cmd.args([
        "-i",
        &src_path.to_string_lossy(),
        "-frames:v",
        if is_image { "1" } else { "12" },
        "-filter_complex",
        &format!(
            "[0:v]setpts=PTS-STARTPTS,{sync}scale={out_w}:{out_h}:flags=lanczos,format=yuv420p,split[o1][o2];\
             [1:v]{crop}setpts=PTS-STARTPTS,{sync}scale={out_w}:{out_h}:flags=lanczos,format=yuv420p,split[s1][s2];\
             [o1][s1]ssim;[o2][s2]psnr"
        ),
        "-f",
        "null",
        "-",
    ]);
    if let Some(res) = cmd.output().ok().filter(|o| o.status.success()) {
        parse_ssim_psnr_stderr(&String::from_utf8_lossy(&res.stderr))
    } else {
        (None, None)
    }
}

pub fn inspect_job_output(
    job: &crate::jobs::Job,
    ffprobe: &Path,
    src_path: &Path,
    out_path: &Path,
    en: bool,
) -> Result<OutputInspection, String> {
    let out_m = probe::probe(ffprobe, out_path, en)?;
    let src_bytes = std::fs::metadata(src_path).map(|m| m.len()).unwrap_or(0);
    let out_bytes = out_m.size_bytes.max(std::fs::metadata(out_path).map(|m| m.len()).unwrap_or(0));

    let ffmpeg = ffprobe.with_file_name("ffmpeg.exe");
    let (ow, oh) = out_m.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));

    if out_m.is_image {
        let (ssim_score, psnr_db) = if !out_m.is_cbz {
            measure_pair_ssim_psnr(&ffmpeg, src_path, out_path, ow, oh, 0.0, true, job)
        } else {
            (None, None)
        };
        let video_summary = if let Some(v) = &out_m.video {
            format!(
                "{} {}×{} · {} bit ({})",
                v.codec.to_uppercase(),
                v.width,
                v.height,
                v.bit_depth,
                v.pix_fmt
            )
        } else {
            "-".into()
        };
        return Ok(OutputInspection {
            output_path: out_path.to_string_lossy().into_owned(),
            output_bytes: out_bytes,
            source_bytes: src_bytes,
            size_ratio_pct: if src_bytes > 0 {
                (out_bytes as f64 / src_bytes as f64) * 100.0
            } else {
                100.0
            },
            duration_sec: 0.0,
            avg_video_kbps: 0,
            peak_video_kbps: 0,
            buckets_kbps: Vec::new(),
            video_summary,
            audio_summary: if out_m.is_cbz {
                if en {
                    format!("Manga archive ({} pages)", out_m.pages_count.unwrap_or(0))
                } else {
                    format!("Архив манги ({} стр.)", out_m.pages_count.unwrap_or(0))
                }
            } else if en {
                "Static image".into()
            } else {
                "Статичное изображение".into()
            },
            subs_count: 0,
            is_image: true,
            ssim_score,
            psnr_db,
        });
    }

    let dur_s = (out_m.duration_ms.unwrap_or(1000) as f64 / 1000.0).max(0.2);
    let bin_count = 24usize;
    let mut bin_bytes = vec![0u64; bin_count];

    if let Ok(pkt) = proc::std_command(ffprobe)
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "packet=pts_time,dts_time,size",
            "-of",
            "csv=p=0",
        ])
        .arg(out_path)
        .output()
    {
        let stdout = String::from_utf8_lossy(&pkt.stdout);
        let mut last_t = 0.0f64;
        for line in stdout.lines() {
            let mut it = line.split(',');
            let pts_opt = it.next().and_then(|s| s.trim().parse::<f64>().ok());
            let dts_opt = it.next().and_then(|s| s.trim().parse::<f64>().ok());
            let sz = it.next().and_then(|s| s.trim().parse::<u64>().ok()).unwrap_or(0);
            let t = pts_opt.or(dts_opt).unwrap_or(last_t).max(0.0);
            last_t = t;
            let idx = ((t / dur_s) * bin_count as f64).floor() as usize;
            bin_bytes[idx.min(bin_count - 1)] += sz;
        }
    }

    let bin_dur = (dur_s / bin_count as f64).max(0.05);
    let mut buckets_kbps: Vec<u32> = bin_bytes
        .iter()
        .map(|&b| ((b as f64 * 8.0) / 1000.0 / bin_dur).round() as u32)
        .collect();
    let total_pkt_bytes: u64 = bin_bytes.iter().sum();
    let avg_video_kbps = if total_pkt_bytes > 0 {
        ((total_pkt_bytes as f64 * 8.0) / 1000.0 / dur_s).round() as u32
    } else {
        ((out_bytes as f64 * 8.0) / 1000.0 / dur_s).round() as u32
    };
    if buckets_kbps.iter().all(|&x| x == 0) {
        buckets_kbps.fill(avg_video_kbps);
    }
    let peak_video_kbps = buckets_kbps.iter().copied().max().unwrap_or(avg_video_kbps);

    let video_summary = if let Some(v) = &out_m.video {
        let fps = if v.fps_den > 0 { v.fps_num as f64 / v.fps_den as f64 } else { 0.0 };
        format!(
            "{} {}×{} · {} bit ({}) · {:.3} fps",
            v.codec.to_uppercase(),
            v.width,
            v.height,
            v.bit_depth,
            v.pix_fmt,
            fps
        )
    } else {
        "-".into()
    };

    let audio_summary = if out_m.audio.is_empty() {
        if en { "None".into() } else { "Нет".into() }
    } else {
        out_m
            .audio
            .iter()
            .map(|a| {
                let ch = a.channels.unwrap_or(2);
                let lang = a.language.as_deref().unwrap_or("und");
                format!("{} {}ch ({lang})", a.codec.to_uppercase(), ch)
            })
            .collect::<Vec<_>>()
            .join(", ")
    };

    let expected = crate::engine::effective_duration_ms(&job.settings, &job.media);
    let (ssim_score, psnr_db) = if expected.is_some_and(|ms| (ms as f64 / 1000.0 - dur_s).abs() < 3.0) {
        measure_pair_ssim_psnr(&ffmpeg, src_path, out_path, ow, oh, dur_s * 0.35, false, job)
    } else {
        (None, None)
    };

    Ok(OutputInspection {
        output_path: out_path.to_string_lossy().into_owned(),
        output_bytes: out_bytes,
        source_bytes: src_bytes,
        size_ratio_pct: if src_bytes > 0 {
            (out_bytes as f64 / src_bytes as f64) * 100.0
        } else {
            100.0
        },
        duration_sec: dur_s,
        avg_video_kbps,
        peak_video_kbps,
        buckets_kbps,
        video_summary,
        audio_summary,
        subs_count: out_m.subtitles.len(),
        is_image: false,
        ssim_score,
        psnr_db,
    })
}

/// Generates a 4x4 contact sheet PNG across the completed video.
pub fn export_contact_sheet(
    ffmpeg: &Path,
    ffprobe: &Path,
    video_path: &Path,
    out_png: &Path,
    en: bool,
) -> Result<(), String> {
    let m = probe::probe(ffprobe, video_path, en)?;
    let dur_s = (m.duration_ms.unwrap_or(16_000) as f64 / 1000.0).max(2.0);
    let step = (dur_s / 16.5).max(0.2);

    let out = proc::std_command(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            &video_path.to_string_lossy(),
            "-vf",
            &format!("fps=1/{step:.3},scale=640:-2:flags=lanczos,tile=4x4:padding=10:margin=16:color=#12111a"),
            "-frames:v",
            "1",
            &out_png.to_string_lossy(),
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(())
}

/// Exports a 3..6s looping Animated WebP or palette-optimized GIF from a video.
pub fn export_animated_loop(
    ffmpeg: &Path,
    video_path: &Path,
    start_sec: f64,
    dur_sec: f64,
    fmt: &str,
    out_path: &Path,
    en: bool,
) -> Result<(), String> {
    let dur = dur_sec.clamp(1.0, 10.0);
    let mut cmd = proc::std_command(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-y",
        "-ss",
        &format!("{:.2}", start_sec.max(0.0)),
        "-t",
        &format!("{dur:.2}"),
        "-i",
        &video_path.to_string_lossy(),
    ]);
    if fmt == "gif" {
        cmd.args([
            "-vf",
            "fps=20,scale=720:-2:flags=lanczos,split[s0][s1];[s0]palettegen=stats_mode=diff[p];[s1][p]paletteuse=dither=bayer:bayer_scale=3",
            "-loop",
            "0",
        ]);
    } else {
        cmd.args([
            "-vf",
            "fps=24,scale=960:-2:flags=lanczos",
            "-c:v",
            "libwebp_anim",
            "-lossless",
            "0",
            "-compression_level",
            "4",
            "-q:v",
            "82",
            "-loop",
            "0",
            "-an",
        ]);
    }
    cmd.arg(out_path);
    let out = cmd.output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if en {
            format!("Animated export failed: {err}")
        } else {
            format!("Ошибка экспорта анимации: {err}")
        });
    }
    Ok(())
}

fn sec_to_smpte(sec: f64, fps: f64) -> String {
    let f = fps.round().max(24.0) as u64;
    let total_frames = (sec.max(0.0) * fps).round() as u64;
    let ff = total_frames % f;
    let total_secs = total_frames / f;
    let ss = total_secs % 60;
    let mm = (total_secs / 60) % 60;
    let hh = total_secs / 3600;
    format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
}

pub fn format_cmx3600_edl(title: &str, ranges: &[(f64, f64)], fps: f64) -> String {
    let mut s = format!("TITLE: {title}\nFCM: NON-DROP FRAME\n\n");
    for (idx, &(st, en)) in ranges.iter().enumerate() {
        let n = idx + 1;
        let tc_in = sec_to_smpte(st, fps);
        let tc_out = sec_to_smpte(en, fps);
        s.push_str(&format!("{n:03}  AX       V     C        {tc_in} {tc_out} {tc_in} {tc_out}\n"));
    }
    s
}

/// Runs `scdet` on `video_path` to export `.scenes.csv` + `.edl`, and optionally splits shots into `<stem>_scenes/`.
pub fn process_scene_cuts(
    ffmpeg: &Path,
    video_path: &Path,
    duration_ms: Option<u64>,
    fps: f64,
    mode: &str,
) -> Result<usize, String> {
    if mode == "off" || mode.is_empty() {
        return Ok(0);
    }
    let out = proc::std_command(ffmpeg)
        .args([
            "-hide_banner",
            "-nostats",
            "-i",
            &video_path.to_string_lossy(),
            "-vf",
            "scdet=threshold=12",
            "-f",
            "null",
            "-",
        ])
        .output()
        .map_err(|e| e.to_string())?;

    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() { return Err(stderr.into_owned()); }
    let mut cuts: Vec<f64> = vec![0.0];
    for line in stderr.lines() {
        if let Some(pos) = line.find("lavfi.scd.time:") {
            if let Ok(t) = line[pos + 15..].trim().split_whitespace().next().unwrap_or("").parse::<f64>() {
                if t - cuts.last().copied().unwrap_or(0.0) >= 0.4 {
                    cuts.push(t);
                }
            }
        }
    }
    let end_s = (duration_ms.unwrap_or(0) as f64 / 1000.0).max(cuts.last().copied().unwrap_or(0.0) + 1.0);
    if end_s - cuts.last().copied().unwrap_or(0.0) > 0.2 {
        cuts.push(end_s);
    }

    let mut ranges: Vec<(f64, f64)> = Vec::new();
    for w in cuts.windows(2) {
        if w[1] > w[0] + 0.15 {
            ranges.push((w[0], w[1]));
        }
    }
    if ranges.is_empty() {
        return Ok(0);
    }

    let stem = video_path.file_stem().and_then(|s| s.to_str()).unwrap_or("video");
    let parent = video_path.parent().unwrap_or_else(|| Path::new("."));
    let ext = video_path.extension().and_then(|s| s.to_str()).unwrap_or("mkv");

    let mut csv = String::from("shot,start_sec,end_sec,duration_sec\n");
    for (i, &(a, b)) in ranges.iter().enumerate() {
        csv.push_str(&format!("{},{a:.3},{b:.3},{:.3}\n", i + 1, b - a));
    }
    atomic_write(&parent.join(format!("{stem}.scenes.csv")), csv.as_bytes()).map_err(|e| e.to_string())?;
    let edl = format_cmx3600_edl(stem, &ranges, fps.max(23.976));
    atomic_write(&parent.join(format!("{stem}.edl")), edl.as_bytes()).map_err(|e| e.to_string())?;

    if mode == "clips" {
        let shots_dir = parent.join(format!("{stem}_scenes"));
        let _ = std::fs::create_dir_all(&shots_dir);
        for (i, &(a, b)) in ranges.iter().enumerate().take(200) {
            let shot_out = shots_dir.join(format!("shot_{:03}.{ext}", i + 1));
            let result = proc::std_command(ffmpeg)
                .args([
                    "-hide_banner",
                    "-loglevel",
                    "error",
                    "-n",
                    "-ss",
                    &format!("{a:.3}"),
                    "-t",
                    &format!("{:.3}", b - a),
                    "-i",
                    &video_path.to_string_lossy(),
                    "-c",
                    "copy",
                    "-avoid_negative_ts",
                    "make_zero",
                    &shot_out.to_string_lossy(),
                ])
                .output().map_err(|e| e.to_string())?;
            if !result.status.success() { return Err(String::from_utf8_lossy(&result.stderr).into_owned()); }
        }
    }

    Ok(ranges.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_blanks_and_flashes() {
        let mut pixels = vec![0u8;96*54*3];
        assert!(frame_scores(&pixels).is_none());
        for (i,p) in pixels.iter_mut().enumerate() {*p=if i%2==0 {80} else {110};}
        let scores=frame_scores(&pixels).unwrap();
        assert!(scores[0]>20.0 && scores[1]==0.0);
        pixels[..96*54].fill(255);
        assert!(frame_scores(&pixels).is_none());
    }

    #[test]
    fn parses_idet_and_formats_edl() {
        assert_eq!(parse_idet_summary("Multi frame detection: TFF: 7 BFF: 7 Progressive: 7"),(7,7,7,0));
        assert_eq!(parse_idet_summary("Multi frame detection: TFF: 0 BFF: Progressive: 42"),(0,0,42,0));
        let log = "[Parsed_idet_0 @ 0000] Repeated Fields: Neither:    30 Top:     9 Bottom:     9\n\
                   [Parsed_idet_0 @ 0000] Multi frame detection: TFF:     2 BFF:     0 Progressive:    46 Undetermined:     0";
        let (tff, bff, prog, rep) = parse_idet_summary(log);
        assert_eq!((tff, bff, prog, rep), (2, 0, 46, 18));

        let edl = format_cmx3600_edl("Ep01", &[(0.0, 2.5), (2.5, 10.0)], 24.0);
        assert!(edl.contains("001  AX       V     C        00:00:00:00 00:00:02:12"));
        assert!(edl.contains("002  AX       V     C        00:00:02:12 00:00:10:00"));
    }
}
