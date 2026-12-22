//! Media analysis with ffprobe (JSON). Exact frame-rate fractions are kept as
//! integers (24000/1001), never rounded through floats.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ChapterInfo {
    #[serde(default)]
    pub role: Option<String>,
    pub index: u32,
    pub title: Option<String>,
    pub start_sec: f64,
    pub end_sec: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CropRect {
    pub w: i64,
    pub h: i64,
    pub x: i64,
    pub y: i64,
    #[serde(default)]
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MediaInfo {
    pub path: String,
    pub file_name: String,
    #[serde(default)]
    pub source_root: Option<String>,
    pub container: String,
    pub size_bytes: u64,
    pub duration_ms: Option<u64>,
    pub start_ms: i64,
    pub video: Option<VideoInfo>,
    pub audio: Vec<TrackInfo>,
    pub subtitles: Vec<TrackInfo>,
    #[serde(default)]
    pub audio_bitrate_kbps: u32,
    pub attachments: u32,
    pub data_streams: u32,
    pub chapters: u32,
    #[serde(default)]
    pub chapters_list: Vec<ChapterInfo>,
    #[serde(default)]
    pub is_image: bool,
    #[serde(default)]
    pub has_alpha: bool,
    #[serde(default)]
    pub attached_pics: u32,
    #[serde(default)]
    pub season_episode: Option<(u32, u32)>,
    #[serde(default)]
    pub is_cbz: bool,
    #[serde(default)]
    pub pages_count: Option<u32>,
    #[serde(default)]
    pub is_sequence: bool,
    #[serde(default)]
    pub sequence_pattern: Option<String>,
    #[serde(default)]
    pub sequence_start: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct VideoInfo {
    pub index: u32,
    pub codec: String,
    pub profile: Option<String>,
    pub width: i64,
    pub height: i64,
    pub pix_fmt: String,
    pub bit_depth: u32,
    pub fps_num: i64,
    pub fps_den: i64,
    pub avg_fps_num: i64,
    pub avg_fps_den: i64,
    pub vfr: bool,
    pub interlaced: bool,
    pub field_order: String,
    pub frames: Option<i64>,
    pub sar: Option<String>,
    #[serde(default)]
    pub color_range: Option<String>,
    #[serde(default)]
    pub color_space: Option<String>,
    #[serde(default)]
    pub color_primaries: Option<String>,
    pub color_transfer: Option<String>,
    #[serde(default)]
    pub mastering_display: Option<String>,
    #[serde(default)]
    pub max_cll: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TrackInfo {
    /// Absolute stream index in the source file.
    pub index: u32,
    /// Index among streams of the same type (0-based), as in `-map 0:a:N`.
    pub type_index: u32,
    pub codec: String,
    pub language: Option<String>,
    pub title: Option<String>,
    pub default: bool,
    pub forced: bool,
    pub channels: Option<u32>,
    pub channel_layout: Option<String>,
    pub sample_rate: Option<u32>,
    pub bitmap: bool,
    pub mp4_ok: bool,
}

pub fn probe(ffprobe: &Path, file: &Path, en: bool) -> Result<MediaInfo, String> {
    if crate::manga::is_cbz_path(file) {
        return crate::manga::probe_cbz(ffprobe, file, en);
    }
    let out = crate::proc::std_command(ffprobe)
        .args(["-v", "error", "-print_format", "json", "-show_format", "-show_streams", "-show_chapters"])
        .arg(file)
        .output()
        .map_err(|e| {
            if en {
                format!("Failed to run ffprobe: {e}")
            } else {
                format!("Не удалось запустить ffprobe: {e}")
            }
        })?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if msg.is_empty() {
            if en { "ffprobe could not read the file".into() } else { "ffprobe не смог прочитать файл".into() }
        } else {
            msg
        });
    }
    let v: Value = serde_json::from_slice(&out.stdout).map_err(|e| {
        if en {
            format!("Failed to parse ffprobe output: {e}")
        } else {
            format!("Ответ ffprobe не разобран: {e}")
        }
    })?;
    parse(&v, file, en)
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(|x| x.as_str()).map(str::to_string)
}
fn n_str<T: std::str::FromStr>(v: &Value, k: &str) -> Option<T> {
    match v.get(k) {
        Some(Value::String(x)) => x.parse().ok(),
        Some(Value::Number(x)) => x.to_string().parse().ok(),
        _ => None,
    }
}

pub fn parse_rate(r: &str) -> (i64, i64) {
    match r.split_once('/') {
        Some((a, b)) => {
            let (n, d) = (a.trim().parse().unwrap_or(0), b.trim().parse().unwrap_or(1));
            if d == 0 { (0, 1) } else { reduce(n, d) }
        }
        None => (r.trim().parse::<f64>().map(|f| (f * 1000.0).round() as i64).unwrap_or(0), 1000),
    }
}

fn gcd(a: i64, b: i64) -> i64 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}
fn reduce(n: i64, d: i64) -> (i64, i64) {
    let g = gcd(n, d).max(1);
    (n / g, d / g)
}

const MP4_AUDIO: &[&str] = &["aac", "mp3", "ac3", "eac3", "opus", "flac", "alac", "mp2"];
const BITMAP_SUBS: &[&str] = &["hdmv_pgs_subtitle", "dvd_subtitle", "dvb_subtitle", "xsub"];

fn parse_frac_scaled(raw: &str, scale: f64) -> Option<i64> {
    if let Some((a, b)) = raw.split_once('/') {
        let num: f64 = a.trim().parse().ok()?;
        let den: f64 = b.trim().parse().ok()?;
        if den == 0.0 {
            return None;
        }
        Some(((num / den) * scale).round() as i64)
    } else {
        let val: f64 = raw.trim().parse().ok()?;
        Some((val * scale).round() as i64)
    }
}

fn parse_hdr_side_data(st: &Value) -> (Option<String>, Option<String>) {
    let Some(list) = st.get("side_data_list").and_then(|x| x.as_array()) else {
        return (None, None);
    };
    let mut md_out = None;
    let mut cll_out = None;
    for sd in list {
        let sd_type = sd.get("side_data_type").and_then(|x| x.as_str()).unwrap_or("");
        if sd_type.eq_ignore_ascii_case("Mastering display metadata") {
            let get_ch = |k: &str| sd.get(k).and_then(|x| x.as_str()).and_then(|v| parse_frac_scaled(v, 50_000.0));
            let get_lum = |k: &str| sd.get(k).and_then(|x| x.as_str()).and_then(|v| parse_frac_scaled(v, 10_000.0));
            if let (Some(gx), Some(gy), Some(bx), Some(by), Some(rx), Some(ry), Some(wx), Some(wy), Some(max_l), Some(min_l)) = (
                get_ch("green_x"),
                get_ch("green_y"),
                get_ch("blue_x"),
                get_ch("blue_y"),
                get_ch("red_x"),
                get_ch("red_y"),
                get_ch("white_point_x"),
                get_ch("white_point_y"),
                get_lum("max_luminance"),
                get_lum("min_luminance"),
            ) {
                md_out = Some(format!(
                    "G({gx},{gy})B({bx},{by})R({rx},{ry})WP({wx},{wy})L({max_l},{min_l})"
                ));
            }
        } else if sd_type.eq_ignore_ascii_case("Content light level metadata") {
            let max_c = n_str::<u32>(sd, "max_content").unwrap_or(0);
            let max_a = n_str::<u32>(sd, "max_average").unwrap_or(0);
            if max_c > 0 || max_a > 0 {
                cll_out = Some(format!("{max_c},{max_a}"));
            }
        }
    }
    (md_out, cll_out)
}

fn parse(v: &Value, file: &Path, en: bool) -> Result<MediaInfo, String> {
    let fmt = v.get("format").ok_or(if en {
        "ffprobe returned no container format info"
    } else {
        "ffprobe не вернул описание контейнера"
    })?;
    let streams = v.get("streams").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    let mut video = None;
    let (mut audio, mut subs) = (Vec::new(), Vec::new());
    let (mut attachments, mut data_streams, mut attached_pics) = (0u32, 0u32, 0u32);
    let (mut ai, mut si) = (0u32, 0u32);

    let mut audio_bps_sum = 0u64;

    for st in &streams {
        let kind = st.get("codec_type").and_then(|x| x.as_str()).unwrap_or("");
        let disp = st.get("disposition").cloned().unwrap_or(Value::Null);
        let tags = st.get("tags").cloned().unwrap_or(Value::Null);
        let attached_pic = disp.get("attached_pic").and_then(|x| x.as_i64()) == Some(1);
        let index = st.get("index").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
        let codec = s(st, "codec_name").unwrap_or_else(|| "unknown".into());
        let flag = |k: &str| disp.get(k).and_then(|x| x.as_i64()) == Some(1);
        let tag = |k: &str| {
            tags.get(k).or_else(|| tags.get(&k.to_uppercase())).and_then(|x| x.as_str()).map(str::to_string)
        };
        let track_title = || tag("title").or_else(|| tag("name")).or_else(|| {
            tag("handler_name").filter(|value| !matches!(value.as_str(), "SoundHandler" | "SubtitleHandler"))
        });
        match kind {
            "video" if attached_pic => {
                attached_pics += 1;
            }
            "video" if video.is_none() => {
                let (fn_, fd) = parse_rate(&s(st, "r_frame_rate").unwrap_or_default());
                let (an, ad) = parse_rate(&s(st, "avg_frame_rate").unwrap_or_default());
                let r = if fd > 0 { fn_ as f64 / fd as f64 } else { 0.0 };
                let a = if ad > 0 { an as f64 / ad as f64 } else { 0.0 };
                let vfr = r > 0.0 && a > 0.0 && ((r - a).abs() / r) > 0.005;
                let field_order = s(st, "field_order").unwrap_or_else(|| "unknown".into());
                let interlaced = matches!(field_order.as_str(), "tt" | "bb" | "tb" | "bt");
                let pix_fmt = s(st, "pix_fmt").unwrap_or_default();
                let bit_depth = n_str::<u32>(st, "bits_per_raw_sample")
                    .unwrap_or(if pix_fmt.contains("10") { 10 } else if pix_fmt.contains("12") { 12 } else if pix_fmt.contains("16") { 16 } else { 8 });
                let (mastering_display, max_cll) = parse_hdr_side_data(st);
                video = Some(VideoInfo {
                    index,
                    codec,
                    profile: s(st, "profile"),
                    width: st.get("width").and_then(|x| x.as_i64()).unwrap_or(0),
                    height: st.get("height").and_then(|x| x.as_i64()).unwrap_or(0),
                    pix_fmt,
                    bit_depth,
                    fps_num: fn_,
                    fps_den: fd,
                    avg_fps_num: an,
                    avg_fps_den: ad,
                    vfr,
                    interlaced,
                    field_order,
                    frames: n_str(st, "nb_frames"),
                    sar: s(st, "sample_aspect_ratio").filter(|x| x != "1:1" && x != "0:1"),
                    color_range: s(st, "color_range"),
                    color_space: s(st, "color_space"),
                    color_primaries: s(st, "color_primaries"),
                    color_transfer: s(st, "color_transfer"),
                    mastering_display,
                    max_cll,
                });
            }
            "audio" => {
                let ch = st.get("channels").and_then(|x| x.as_u64()).map(|x| x as u32);
                let br = n_str::<u64>(st, "bit_rate").filter(|&v| v > 0)
                    .or_else(|| tag("BPS").and_then(|v| v.parse::<u64>().ok()).filter(|&v| v > 0))
                    .unwrap_or_else(|| {
                        let channels = u64::from(ch.unwrap_or(2)).clamp(1,64);
                        if !codec.starts_with("pcm_") && codec != "flac" { return channels * 128_000; }
                        let bits = ["bits_per_raw_sample","bits_per_sample"].iter()
                            .filter_map(|k| n_str::<u64>(st,k)).find(|&v| v>0).unwrap_or(16).min(64);
                        let rate = n_str::<u64>(st,"sample_rate").unwrap_or(48000).clamp(1,768000);
                        let pcm = channels * rate * bits;
                        if codec == "flac" { pcm * 2 / 3 } else { pcm }
                    });
                audio_bps_sum += br;
                audio.push(TrackInfo {
                    index,
                    type_index: ai,
                    mp4_ok: MP4_AUDIO.contains(&codec.as_str()),
                    codec,
                    language: tag("language"),
                    title: track_title(),
                    default: flag("default"),
                    forced: flag("forced"),
                    channels: st.get("channels").and_then(|x| x.as_u64()).map(|x| x as u32),
                    channel_layout: s(st, "channel_layout"),
                    sample_rate: n_str(st, "sample_rate"),
                    bitmap: false,
                });
                ai += 1;
            }
            "subtitle" => {
                let bitmap = BITMAP_SUBS.contains(&codec.as_str());
                subs.push(TrackInfo {
                    index,
                    type_index: si,
                    mp4_ok: codec == "mov_text",
                    bitmap,
                    codec,
                    language: tag("language"),
                    title: track_title(),
                    default: flag("default"),
                    forced: flag("forced"),
                    channels: None,
                    channel_layout: None,
                    sample_rate: None,
                });
                si += 1;
            }
            "attachment" => attachments += 1,
            "data" => data_streams += 1,
            _ => {}
        }
    }

    let is_img = is_image_path(file)
        || s(fmt, "format_name")
            .as_deref()
            .is_some_and(|fnm| fnm.contains("image2") || fnm.ends_with("_pipe"));
    let has_alpha = video.as_ref().is_some_and(|vi| {
        let pf = vi.pix_fmt.as_str();
        pf.contains("rgba")
            || pf.contains("bgra")
            || pf.contains("argb")
            || pf.contains("abgr")
            || pf.contains("gbrap")
            || pf.contains("yuva")
            || pf.contains("ya8")
            || pf.contains("ya16")
            || pf == "pal8"
    });

    let mut chapters_list = Vec::new();
    if let Some(ch_arr) = v.get("chapters").and_then(|x| x.as_array()) {
        for (idx, ch) in ch_arr.iter().enumerate() {
            let st_s = n_str::<f64>(ch, "start_time").unwrap_or(0.0);
            let en_s = n_str::<f64>(ch, "end_time").unwrap_or(0.0);
            let title = ch
                .get("tags")
                .and_then(|t| t.get("title").or_else(|| t.get("TITLE")))
                .and_then(|x| x.as_str())
                .map(str::to_string);
            if en_s > st_s {
                chapters_list.push(ChapterInfo {
                    role: title.as_deref().and_then(classify_chapter_role).map(str::to_owned),
                    index: idx as u32,
                    title,
                    start_sec: st_s,
                    end_sec: en_s,
                });
            }
        }
    }

    let dur: Option<f64> = if is_img { None } else { n_str(fmt, "duration") };
    let start: Option<f64> = n_str(fmt, "start_time");
    Ok(MediaInfo {
        path: file.to_string_lossy().into_owned(),
        file_name: file.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default(),
        source_root: None,
        container: s(fmt, "format_name").unwrap_or_default(),
        size_bytes: n_str(fmt, "size").unwrap_or(0),
        duration_ms: dur.map(|d| (d * 1000.0).round() as u64),
        start_ms: start.map(|d| (d * 1000.0).round() as i64).unwrap_or(0),
        video,
        audio,
        subtitles: subs,
        audio_bitrate_kbps: (audio_bps_sum / 1000) as u32,
        attachments,
        data_streams,
        chapters: v.get("chapters").and_then(|x| x.as_array()).map(|a| a.len() as u32).unwrap_or(0),
        chapters_list,
        is_image: is_img,
        has_alpha,
        attached_pics,
        season_episode: (!is_img).then(|| file.file_stem().and_then(|name| name.to_str()).and_then(crate::sidecar::parse_season_episode)).flatten(),
        is_cbz: false,
        pages_count: None,
        is_sequence: false,
        sequence_pattern: None,
        sequence_start: None,
    })
}

pub const VIDEO_EXTS: &[&str] = &[
    "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mts", "wmv", "flv", "mpg", "mpeg", "vob", "ogv",
];
pub const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff"];

pub fn is_video(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| VIDEO_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn is_image_path(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.contains(&e.to_ascii_lowercase().as_str()))
        .unwrap_or(false)
}

pub fn is_media(p: &Path) -> bool {
    is_video(p) || is_image_path(p) || crate::manga::is_cbz_path(p)
}

/// Returns `"OP"`, `"ED"`, or `"Preview"` when a chapter title matches anime opening/ending/preview conventions.
pub fn classify_chapter_role(title: &str) -> Option<&'static str> {
    let low = title.trim().to_lowercase();
    if low.is_empty() {
        return None;
    }
    if low == "op"
        || low.starts_with("op ")
        || low.starts_with("op-")
        || low.contains("opening")
        || low.contains("ncop")
        || low.contains("опенинг")
        || low.contains("заставка")
        || low == "avant/op"
    {
        return Some("OP");
    }
    if low == "ed"
        || low.starts_with("ed ")
        || low.starts_with("ed-")
        || low.contains("ending")
        || low.contains("nced")
        || low.contains("credits")
        || low.contains("эндинг")
        || low.contains("титры")
    {
        return Some("ED");
    }
    if low.contains("preview") || low.contains("next ep") || low.contains("превью") || low.contains("анонс") {
        return Some("Preview");
    }
    None
}

/// Extracts all `(start_sec, end_sec, role)` chapters matching `OP` / `ED` / `Preview`.
pub fn detect_oped_chapters(chapters: &[ChapterInfo]) -> Vec<(f64, f64, &'static str)> {
    let mut out = Vec::new();
    for ch in chapters {
        if ch.end_sec > ch.start_sec + 1.0 {
            if let Some(title) = ch.title.as_deref() {
                if let Some(role) = classify_chapter_role(title) {
                    out.push((ch.start_sec, ch.end_sec, role));
                }
            }
        }
    }
    out
}

/// Auto-detect letterbox / pillarbox black bars using FFmpeg `cropdetect`.
pub fn detect_crop(
    ffmpeg: &Path,
    ffprobe: &Path,
    file: &Path,
    duration_ms: Option<u64>,
    en: bool,
) -> Result<CropRect, String> {
    let is_img = is_image_path(file);
    let src_v = if ffprobe.is_file() {
        probe(ffprobe, file, en).ok().and_then(|m| m.video)
    } else {
        None
    };
    let dur_s = if is_img { 0.0 } else { duration_ms.unwrap_or(0) as f64 / 1000.0 };
    let seeks: Vec<f64> = if !is_img && dur_s >= 12.0 {
        vec![dur_s * 0.2, dur_s * 0.5, dur_s * 0.78]
    } else {
        vec![0.0]
    };

    let mut best: Option<CropRect> = None;
    for ss in seeks {
        let mut cmd = crate::proc::std_command(ffmpeg);
        cmd.args(["-hide_banner", "-nostats"]);
        if !is_img && ss > 0.1 {
            cmd.args(["-ss", &format!("{ss:.2}")]);
        }
        cmd.args(["-i", &file.to_string_lossy()]);
        cmd.args([
            "-frames:v",
            if is_img { "1" } else { "18" },
            "-vf",
            "cropdetect=limit=24:round=2:reset=0:skip=0",
            "-f",
            "null",
            "-",
        ]);
        if let Ok(out) = cmd.output() {
            let stderr = String::from_utf8_lossy(&out.stderr);
            for line in stderr.lines() {
                if let Some(pos) = line.find("crop=") {
                    let parts: Vec<i64> = line[pos + 5..]
                        .split_whitespace()
                        .next()
                        .unwrap_or("")
                        .split(':')
                        .filter_map(|x| x.parse::<i64>().ok())
                        .collect();
                    if parts.len() == 4 && parts[0] >= 16 && parts[1] >= 16 {
                        let cand = CropRect {
                            w: parts[0] & !1,
                            h: parts[1] & !1,
                            x: parts[2] & !1,
                            y: parts[3] & !1,
                            active: false,
                        };
                        best = match best {
                            None => Some(cand),
                            Some(prev) => {
                                // Take union so momentary dark scenes never over-crop active picture
                                let x0 = prev.x.min(cand.x);
                                let y0 = prev.y.min(cand.y);
                                let x1 = (prev.x + prev.w).max(cand.x + cand.w);
                                let y1 = (prev.y + prev.h).max(cand.y + cand.h);
                                Some(CropRect {
                                    w: (x1 - x0) & !1,
                                    h: (y1 - y0) & !1,
                                    x: x0 & !1,
                                    y: y0 & !1,
                                    active: false,
                                })
                            }
                        };
                    }
                }
            }
        }
    }

    let mut rect = best.ok_or_else(|| -> String {
        if en {
            "Could not detect crop bounds on this file.".into()
        } else {
            "Не удалось определить границы кадра для этого файла.".into()
        }
    })?;
    rect.active = if let Some(vi) = src_v {
        let fw = (vi.width as i64) & !1;
        let fh = (vi.height as i64) & !1;
        rect.w < fw || rect.h < fh || rect.x > 0 || rect.y > 0
    } else {
        rect.x > 0 || rect.y > 0
    };
    Ok(rect)
}

/// Collect video files from a folder (or image files if it is an image/manga folder), sorted naturally.
pub fn scan_folder(dir: &Path, recursive: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if recursive {
                    stack.push(p);
                }
            } else if !p.to_string_lossy().contains(".partial.") && is_media(&p) {
                out.push(p.to_string_lossy().into_owned());
            }
        }
    }
    out.sort_by(|a, b| natural_cmp(&a.to_lowercase(), &b.to_lowercase()));
    out
}

pub fn natural_cmp_pub(a: &str, b: &str) -> std::cmp::Ordering {
    natural_cmp(a, b)
}

fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, _) => return std::cmp::Ordering::Less,
            (_, None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(char::is_ascii_digit) { na.push(c); ai.next(); }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(char::is_ascii_digit) { nb.push(c); bi.next(); }
                let o = na.trim_start_matches('0').len().cmp(&nb.trim_start_matches('0').len())
                    .then(na.trim_start_matches('0').cmp(nb.trim_start_matches('0')));
                if o != std::cmp::Ordering::Equal { return o; }
            }
            (Some(x), Some(y)) => {
                if x != y { return x.cmp(&y); }
                ai.next();
                bi.next();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_scan_keeps_video_manga_and_images_together() {
        let folder = std::env::temp_dir().join(format!("aus-folder-scan-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&folder).unwrap();
        for name in ["1.mkv", "2.png", "3.cbz", "4.partial.mkv", "5.txt"] {
            std::fs::File::create(folder.join(name)).unwrap();
        }
        let names = scan_folder(&folder, false).iter()
            .map(|path| Path::new(path).file_name().unwrap().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert_eq!(names, ["1.mkv", "2.png", "3.cbz"]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn rates_stay_exact() {
        assert_eq!(parse_rate("24000/1001"), (24000, 1001));
        assert_eq!(parse_rate("48000/2002"), (24000, 1001));
        assert_eq!(parse_rate("25/1"), (25, 1));
        assert_eq!(parse_rate("0/0"), (0, 1));
    }

    #[test]
    fn natural_sort() {
        let mut v = vec!["ep10.mkv", "ep2.mkv", "ep1.mkv"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["ep1.mkv", "ep2.mkv", "ep10.mkv"]);
    }

    #[test]
    fn parses_tracks() {
        let j: Value = serde_json::from_str(r#"{
          "format": {"format_name":"matroska,webm","duration":"10.010000","size":"1000","start_time":"0.000"},
          "streams": [
            {"index":0,"codec_type":"video","codec_name":"h264","width":1280,"height":720,
             "r_frame_rate":"24000/1001","avg_frame_rate":"24000/1001","pix_fmt":"yuv420p","field_order":"progressive"},
            {"index":1,"codec_type":"audio","codec_name":"flac","channels":2,"tags":{"language":"jpn"},"disposition":{"default":1}},
            {"index":2,"codec_type":"audio","codec_name":"truehd","channels":8},
            {"index":3,"codec_type":"subtitle","codec_name":"ass","tags":{"language":"rus","title":"Надписи"},"disposition":{"forced":1}},
            {"index":4,"codec_type":"subtitle","codec_name":"hdmv_pgs_subtitle"},
            {"index":5,"codec_type":"attachment","codec_name":"ttf"}
          ],
          "chapters":[{},{}]
        }"#).unwrap();
        let m = parse(&j, Path::new("x.mkv"), false).unwrap();
        let v = m.video.unwrap();
        assert_eq!((v.fps_num, v.fps_den, v.vfr, v.interlaced), (24000, 1001, false, false));
        assert_eq!(m.audio.len(), 2);
        assert!(m.audio[0].mp4_ok && !m.audio[1].mp4_ok);
        assert_eq!(m.audio[1].type_index, 1);
        assert!(m.subtitles[0].forced && !m.subtitles[0].bitmap && m.subtitles[1].bitmap);
        assert_eq!(m.subtitles[0].title.as_deref(), Some("Надписи"));
        assert_eq!((m.attachments, m.chapters), (1, 2));
    }
}
