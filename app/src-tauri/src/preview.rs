//! Real neural before/after preview through `aji_encode --preview-session`.
//! Protocol (encode.c, v0.23.1): commands on stdin `frame <id> <sec> [width]`,
//! `quit`; stdout text lines `READY duration=<ms> width= height= fps=n/d`,
//! `FRAME id= pts=<ms> src=<bytes> out=<bytes>` followed by the two JPEGs
//! (source first; src may be 0), `END id=`; PROGRESS lines while an engine
//! builds. stdout is binary mode on Windows.

use crate::proc::{self, KillJob};
use base64::Engine as _;
use serde::Serialize;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
use std::sync::{atomic::{AtomicU64, Ordering}, Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};

#[derive(Debug, Clone, Serialize)]
pub struct Ready {
    pub duration_ms: i64,
    pub width: i64,
    pub height: i64,
    pub fps: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Frame {
    pub id: i64,
    pub pts_ms: i64,
    /// data: URLs
    pub source: Option<String>,
    pub output: String,
    pub src_width: u32,
    pub src_height: u32,
    pub out_width: u32,
    pub out_height: u32,
}

enum Msg {
    Ready(Ready),
    Frame(Frame),
    End(i64),
    Progress(i32),
    Closed(String),
}

pub struct Session {
    pub key: String,
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Msg>,
    _kill: KillJob,
    #[allow(dead_code)]
    pub ready: Ready,
    next_id: i64,
    conf: PathBuf,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.stdin.write_all(b"quit\n");
        let _ = self.stdin.flush();
        std::thread::sleep(Duration::from_millis(150));
        let _ = self.child.kill();
        let _ = std::fs::remove_file(&self.conf);
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct QueuePreviewFrame {
    pub pts_ms: i64,
    pub duration_ms: i64,
    pub source: Option<String>,
    pub output: String,
    pub src_width: u32,
    pub src_height: u32,
    pub out_width: u32,
    pub out_height: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveJobFrame {
    pub job_id: String,
    pub stage: String,
    pub frame: i64,
    pub total: i64,
    pub pts_ms: i64,
    pub duration_ms: i64,
    pub out_width: u32,
    pub out_height: u32,
    pub out_fps_num: i64,
    pub out_fps_den: i64,
    pub output: String,
}

#[derive(Default)]
pub struct PreviewState {
    pub session: Mutex<Option<Session>>,
    pub op_lock: tokio::sync::Mutex<()>,
    pub live_clip_lock: tokio::sync::Mutex<()>,
    generation: Arc<AtomicU64>,
}

impl PreviewState {
    pub fn request(&self) -> PreviewRequest {
        PreviewRequest { generation: self.generation.clone(), id: self.generation.load(Ordering::Acquire) }
    }

    pub fn cancel(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
    }
}

#[derive(Clone)]
pub struct PreviewRequest {
    generation: Arc<AtomicU64>,
    id: u64,
}

impl PreviewRequest {
    pub fn cancelled(&self) -> bool {
        self.generation.load(Ordering::Acquire) != self.id
    }
}

fn receive(rx: &Receiver<Msg>, timeout: Duration, request: Option<&PreviewRequest>) -> Result<Msg, RecvTimeoutError> {
    let Some(request) = request else { return rx.recv_timeout(timeout); };
    let deadline = Instant::now() + timeout;
    while !request.cancelled() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() { return Err(RecvTimeoutError::Timeout); }
        match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Err(RecvTimeoutError::Timeout) => continue,
            result => return result,
        }
    }
    Err(RecvTimeoutError::Disconnected)
}

#[cfg(test)]
mod request_tests {
    use super::*;

    #[test]
    fn cancelling_preview_releases_the_wait_without_consuming_the_next_request() {
        let state = PreviewState::default();
        let old = state.request();
        state.cancel();
        let next = state.request();
        let (sender, receiver) = channel();
        sender.send(Msg::End(42)).unwrap();
        assert!(matches!(receive(&receiver, Duration::from_secs(10), Some(&old)), Err(RecvTimeoutError::Disconnected)));
        assert!(matches!(receive(&receiver, Duration::from_secs(1), Some(&next)), Ok(Msg::End(42))));
    }
}

fn kv(line: &str, k: &str) -> Option<String> {
    line.split_whitespace().find_map(|t| t.strip_prefix(&format!("{k}=")).map(str::to_string))
}

/// JPEG dimensions from the SOF marker.
pub fn jpeg_size(b: &[u8]) -> (u32, u32) {
    let mut i = 2;
    while i + 9 < b.len() {
        if b[i] != 0xFF {
            i += 1;
            continue;
        }
        let m = b[i + 1];
        let len = ((b[i + 2] as usize) << 8) | b[i + 3] as usize;
        if (0xC0..=0xCF).contains(&m) && m != 0xC4 && m != 0xC8 && m != 0xCC {
            let h = ((b[i + 5] as u32) << 8) | b[i + 6] as u32;
            let w = ((b[i + 7] as u32) << 8) | b[i + 8] as u32;
            return (w, h);
        }
        i += 2 + len;
    }
    (0, 0)
}

fn reader(stdout: impl Read + Send + 'static, tx: std::sync::mpsc::Sender<Msg>, en: bool) {
    std::thread::spawn(move || {
        let mut r = BufReader::new(stdout);
        let b64 = base64::engine::general_purpose::STANDARD;
        loop {
            let mut line = String::new();
            match r.read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = tx.send(Msg::Closed(if en {
                        "Preview process exited.".into()
                    } else {
                        "Процесс предпросмотра завершился.".into()
                    }));
                    return;
                }
                Ok(_) => {}
            }
            let line = line.trim_end();
            if line.starts_with("READY") {
                let _ = tx.send(Msg::Ready(Ready {
                    duration_ms: kv(line, "duration").and_then(|x| x.parse().ok()).unwrap_or(0),
                    width: kv(line, "width").and_then(|x| x.parse().ok()).unwrap_or(0),
                    height: kv(line, "height").and_then(|x| x.parse().ok()).unwrap_or(0),
                    fps: kv(line, "fps").unwrap_or_default(),
                }));
            } else if line.starts_with("FRAME") {
                let id = kv(line, "id").and_then(|x| x.parse().ok()).unwrap_or(-1);
                let pts = kv(line, "pts").and_then(|x| x.parse().ok()).unwrap_or(0);
                let sn: usize = kv(line, "src").and_then(|x| x.parse().ok()).unwrap_or(0);
                let on: usize = kv(line, "out").and_then(|x| x.parse().ok()).unwrap_or(0);
                let mut src = vec![0u8; sn];
                let mut out = vec![0u8; on];
                if r.read_exact(&mut src).is_err() || r.read_exact(&mut out).is_err() {
                    let _ = tx.send(Msg::Closed(if en {
                        "Preview stream closed unexpectedly.".into()
                    } else {
                        "Поток предпросмотра оборвался.".into()
                    }));
                    return;
                }
                let (sw, sh) = if sn > 0 { jpeg_size(&src) } else { (0, 0) };
                let (w, h) = jpeg_size(&out);
                let _ = tx.send(Msg::Frame(Frame {
                    id,
                    pts_ms: pts,
                    source: if sn > 0 { Some(format!("data:image/jpeg;base64,{}", b64.encode(&src))) } else { None },
                    output: format!("data:image/jpeg;base64,{}", b64.encode(&out)),
                    src_width: sw,
                    src_height: sh,
                    out_width: w,
                    out_height: h,
                }));
            } else if line.starts_with("END") {
                let _ = tx.send(Msg::End(kv(line, "id").and_then(|x| x.parse().ok()).unwrap_or(-1)));
            } else if let Some(p) = crate::jobs::parse_progress(line) {
                let _ = tx.send(Msg::Progress(p.pct));
            }
        }
    });
}

/// Start a session (blocking until READY or failure; engine builds can take minutes).
pub fn open(app: &AppHandle, key: String, exe: PathBuf, args: Vec<String>, conf: PathBuf, en: bool, request: Option<&PreviewRequest>) -> Result<Session, String> {
    crate::components::require_runtime(&exe, en)?;
    let mut cmd = proc::std_command(&exe);
    cmd.args(&args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let kill = KillJob::new().map_err(|e| e.to_string())?;
    let mut child = cmd.spawn().map_err(|e| {
        if en {
            format!("Failed to launch preview: {e}")
        } else {
            format!("Не удалось запустить предпросмотр: {e}")
        }
    })?;
    use std::os::windows::io::AsRawHandle;
    let _ = kill.assign_raw(child.as_raw_handle());
    let stdin = child.stdin.take().unwrap();
    let (tx, rx) = channel();
    reader(child.stdout.take().unwrap(), tx, en);
    let err_tail = Arc::new(Mutex::new(Vec::<String>::new()));
    {
        let et = err_tail.clone();
        let stderr = child.stderr.take().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(stderr).lines().map_while(Result::ok) {
                let mut t = et.lock().unwrap();
                t.push(l);
                if t.len() > 20 {
                    t.remove(0);
                }
            }
        });
    }
    loop {
        match receive(&rx, Duration::from_secs(1800), request) {
            Ok(Msg::Ready(r)) => {
                return Ok(Session { key, child, stdin, rx, _kill: kill, ready: r, next_id: 1, conf });
            }
            Ok(Msg::Progress(p)) => {
                let _ = app.emit("preview-building", p);
            }
            Ok(Msg::Closed(m)) => {
                std::thread::sleep(Duration::from_millis(200));
                let tail = err_tail.lock().unwrap();
                let last = tail.iter().rev().find(|l| !l.trim().is_empty()).cloned().unwrap_or(m);
                return Err(if en {
                    format!("Preview failed to start: {last}")
                } else {
                    format!("Предпросмотр не запустился: {last}")
                });
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(if en {
                    "Preview timed out without responding.".into()
                } else {
                    "Предпросмотр не ответил.".into()
                });
            }
        }
    }
}

impl Session {
    /// One frame at `sec`; output width `width` (0 = full size).
    pub fn frame(&mut self, sec: f64, width: u32, en: bool, request: Option<&PreviewRequest>) -> Result<Option<Frame>, String> {
        let id = self.next_id;
        self.next_id += 1;
        writeln!(self.stdin, "frame {id} {sec:.3} {width}").map_err(|e| e.to_string())?;
        self.stdin.flush().map_err(|e| e.to_string())?;
        loop {
            match receive(&self.rx, Duration::from_secs(600), request) {
                Ok(Msg::Frame(f)) if f.id == id => return Ok(Some(f)),
                Ok(Msg::End(e)) if e == id => return Ok(None),
                Ok(Msg::Closed(m)) => return Err(m),
                Ok(_) => {}
                Err(_) => {
                    return Err(if en {
                        "Preview frame was not received.".into()
                    } else {
                        "Кадр предпросмотра не получен.".into()
                    });
                }
            }
        }
    }
}

/// Extract a single JPEG frame from an already-rendered video or static image on CPU (zero GPU contention).
pub fn extract_ffmpeg_jpeg(ffmpeg: &Path, file: &Path, sec: f64, max_w: u32, en: bool) -> Result<Vec<u8>, String> {
    extract_jpeg(ffmpeg, file, sec, max_w, en, true)
}

pub fn extract_ffmpeg_jpeg_at(ffmpeg: &Path, file: &Path, sec: f64, max_w: u32, en: bool) -> Result<Vec<u8>, String> {
    extract_jpeg(ffmpeg, file, sec, max_w, en, false)
}

fn extract_jpeg(ffmpeg: &Path, file: &Path, sec: f64, max_w: u32, en: bool, fallback_to_end: bool) -> Result<Vec<u8>, String> {
    let is_img = crate::probe::is_image_path(file);
    let run_once = |seek_eof: bool| -> Result<Vec<u8>, String> {
        let mut cmd = proc::std_command(ffmpeg);
        cmd.args(["-hide_banner", "-loglevel", "error"]);
        if !is_img {
            if seek_eof {
                cmd.args(["-sseof", "-0.5"]);
            } else if sec > 0.001 {
                cmd.args(["-ss", &format!("{:.3}", sec.max(0.0))]);
            }
        }
        cmd.arg("-i").arg(file).args(["-frames:v", "1"]);
        if max_w > 0 {
            cmd.args(["-vf", &format!("scale='min({max_w},iw)':-2")]);
        }
        cmd.args(["-q:v", "2", "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"]);
        let out = cmd.output().map_err(|e| {
            if en {
                format!("Failed to run FFmpeg for frame preview: {e}")
            } else {
                format!("Не удалось запустить FFmpeg для кадра: {e}")
            }
        })?;
        if !out.status.success() && out.stdout.is_empty() {
            let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
            return Err(if err.is_empty() {
                if en { "FFmpeg returned an empty frame.".into() } else { "FFmpeg вернул пустой кадр.".into() }
            } else {
                err
            });
        }
        Ok(out.stdout)
    };

    let mut bytes = match run_once(false) {
        Ok(b) if !b.is_empty() => b,
        Err(_) | Ok(_) if fallback_to_end && !is_img && sec > 0.1 => run_once(true)?,
        Err(e) => return Err(e),
        Ok(b) => b,
    };
    if bytes.is_empty() && fallback_to_end && !is_img && sec > 0.1 {
        bytes = run_once(true)?;
    }
    if bytes.is_empty() {
        return Err(if en {
            "Could not decode video frame at this timestamp.".into()
        } else {
            "Не удалось декодировать кадр в выбранной позиции.".into()
        });
    }
    Ok(bytes)
}

#[allow(clippy::too_many_arguments)]
pub fn extract_queue_frame(
    ffmpeg: &Path,
    out_file: &Path,
    src_file: Option<&Path>,
    sec: f64,
    source_offset: f64,
    max_w: u32,
    duration_ms: i64,
    out_dims: (u32, u32),
    src_dims: (u32, u32),
    en: bool,
) -> Result<QueuePreviewFrame, String> {
    let b64 = base64::engine::general_purpose::STANDARD;
    let out_jpg = extract_ffmpeg_jpeg(ffmpeg, out_file, sec, max_w, en)?;
    let (jw, jh) = jpeg_size(&out_jpg);
    let (ow, oh) = if out_dims.0 > 0 && out_dims.1 > 0 { out_dims } else { (jw, jh) };

    let mut source_url = None;
    let mut s_dims = src_dims;
    if let Some(sf) = src_file.filter(|p| p.is_file()) {
        if let Ok(src_jpg) = extract_ffmpeg_jpeg(ffmpeg, sf, sec + source_offset, max_w, en) {
            if s_dims.0 == 0 || s_dims.1 == 0 {
                s_dims = jpeg_size(&src_jpg);
            }
            source_url = Some(format!("data:image/jpeg;base64,{}", b64.encode(&src_jpg)));
        }
    }

    Ok(QueuePreviewFrame {
        pts_ms: (sec.max(0.0) * 1000.0).round() as i64,
        duration_ms,
        source: source_url,
        output: format!("data:image/jpeg;base64,{}", b64.encode(&out_jpg)),
        src_width: s_dims.0,
        src_height: s_dims.1,
        out_width: ow,
        out_height: oh,
    })
}

/// Transcode a short H.264/AAC MP4 snippet from an already-upscaled video on CPU so
/// WebView2 can play 10-bit HEVC/AV1/FFV1 MKV outputs smoothly without stealing GPU VRAM.
pub fn encode_ffmpeg_clip(
    ffmpeg: &Path,
    file: &Path,
    out_mp4: &Path,
    sec: f64,
    dur_sec: f64,
    en: bool,
    audio_index: Option<u32>,
) -> Result<String, String> {
    let mut cmd = proc::std_command(ffmpeg);
    cmd.args([
        "-hide_banner",
        "-loglevel",
        "error",
        "-ss",
        &format!("{:.3}", sec.max(0.0)),
        "-t",
        &format!("{:.2}", dur_sec.clamp(0.05, 12.0)),
        "-i",
    ])
    .arg(file)
    .args([
        "-map",
        "0:v:0",
        "-map",
        &format!("0:a:{}?",audio_index.unwrap_or(0)),
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-crf",
        "20",
        "-pix_fmt",
        "yuv420p",
        "-vf",
        "scale='min(1920,iw)':-2",
        "-c:a",
        "aac",
        "-b:a",
        "128k",
        "-ac",
        "2",
        "-movflags",
        "+faststart",
        "-y",
    ])
    .arg(out_mp4);

    let out = cmd.output().map_err(|e| {
        if en {
            format!("Failed to run FFmpeg for live clip: {e}")
        } else {
            format!("Не удалось запустить FFmpeg для видеофрагмента: {e}")
        }
    })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let _ = std::fs::remove_file(out_mp4);
        return Err(if en {
            format!("Failed to prepare video snippet: {err}")
        } else {
            format!("Не удалось подготовить видеофрагмент: {err}")
        });
    }
    let bytes = std::fs::read(out_mp4).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(out_mp4);
    let b64 = base64::engine::general_purpose::STANDARD;
    Ok(format!("data:video/mp4;base64,{}", b64.encode(&bytes)))
}

fn has_mp4_fragment(bytes: &[u8]) -> bool {
    bytes.windows(4).any(|tag| tag == b"moof") && bytes.windows(4).any(|tag| tag == b"mdat")
}

/// Pass the actual encoded packets to the WebView's video decoder in an MP4
/// fragment. The existing D3D11VA/CPU transcode remains available for streams
/// the WebView cannot play. Wire modes: 2 = remux, 1 = D3D11VA, 0 = CPU.
pub async fn copy_live_motion_clip(
    ffmpeg: &Path,
    active_mkv: &Path,
    start_sec: f64,
    dur_sec: f64,
) -> Option<Vec<u8>> {
    let output = tokio::time::timeout(
        Duration::from_secs(3),
        proc::command(ffmpeg)
            .args(["-hide_banner", "-nostdin", "-loglevel", "error", "-ss", &format!("{:.3}", start_sec.max(0.0)), "-i"])
            .arg(active_mkv)
            .args(["-t", &format!("{:.2}", dur_sec.clamp(1.0, 5.0)), "-map", "0:V:0", "-an", "-sn",
                "-c:v", "copy", "-avoid_negative_ts", "make_zero",
                "-movflags", "+empty_moov+default_base_moof+frag_keyframe", "-f", "mp4", "pipe:1"])
            .output(),
    ).await.ok()?.ok()?;
    if output.stdout.len() > 8 * 1024 * 1024 || !has_mp4_fragment(&output.stdout) {
        return None;
    }
    let mut payload = Vec::with_capacity(output.stdout.len() + 1);
    payload.push(2);
    payload.extend_from_slice(&output.stdout);
    Some(payload)
}

/// Full-cadence compatible H.264 preview with D3D11VA decoding when available.
pub async fn encode_live_motion_clip(
    ffmpeg: &Path,
    active_mkv: &Path,
    start_sec: f64,
    dur_sec: f64,
    en: bool,
) -> Result<Vec<u8>, String> {
    let start = format!("{:.3}", start_sec.max(0.0));
    let duration = format!("{:.2}", dur_sec.clamp(1.0, 5.0));
    for hardware in [true, false] {
        let mut command = proc::command(ffmpeg);
        command.args(["-hide_banner", "-nostdin", "-loglevel", if hardware { "verbose" } else { "error" }]);
        if hardware {
            command.args(["-hwaccel", "d3d11va"]);
        }
        command.args(["-ss", &start, "-i"]).arg(active_mkv).args([
            "-t", &duration, "-map", "0:V:0", "-an", "-sn", "-vf", "scale='min(960,iw)':-2",
            "-c:v", "libx264", "-threads:v", "2", "-preset", "ultrafast", "-crf", "20",
            "-pix_fmt", "yuv420p", "-movflags", "+empty_moov+default_base_moof+frag_keyframe",
            "-f", "mp4", "pipe:1",
        ]);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(8), command.output()).await {
            // A growing Matroska file can end between blocks. A complete MP4
            // fragment is playable even if FFmpeg reports premature input EOF.
            if has_mp4_fragment(&out.stdout) {
                let d3d11 = hardware && String::from_utf8_lossy(&out.stderr)
                    .contains("Decoder GUIDs reported as supported");
                let mut payload = Vec::with_capacity(out.stdout.len() + 1);
                payload.push(u8::from(d3d11));
                payload.extend_from_slice(&out.stdout);
                return Ok(payload);
            }
        }
    }
    Err(if en {
        "Buffering live video frames — try again in a second.".into()
    } else {
        "Набирается буфер кадров живого видео — повторите через секунду.".into()
    })
}

#[cfg(test)]
#[test]
#[ignore = "requires bundled FFmpeg and video fixtures; see app/README.md"]
fn live_motion_returns_fragmented_video() {
    let root = PathBuf::from(std::env::var_os("STUDIO_PASSTHROUGH_COMPONENTS").unwrap());
    let fixtures = PathBuf::from(std::env::var_os("STUDIO_PASSTHROUGH_FIXTURES").unwrap());
    let ffmpeg = root.join("data/components/engine/ffmpeg.exe");
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let real_video = std::env::var_os("STUDIO_LIVE_PREVIEW_VIDEO").map(PathBuf::from);
    let source = real_video.clone().unwrap_or_else(|| fixtures.join("silent.mp4"));
    let direct = rt.block_on(copy_live_motion_clip(&ffmpeg, &source, 0.0, 1.0))
        .expect("Expected a directly playable MP4 fragment");
    assert_eq!(direct[0], 2);
    assert_eq!(&direct[5..9], b"ftyp");
    assert!(has_mp4_fragment(&direct[1..]));
    let payload = rt.block_on(encode_live_motion_clip(&ffmpeg, &source, 0.0, 1.0, true)).unwrap();
    assert!(matches!(payload[0], 0 | 1));
    assert_eq!(&payload[5..9], b"ftyp");
    assert!(payload.windows(4).any(|tag| tag == b"moof"));
    if real_video.is_some() { assert_eq!(payload[0], 1); }
    println!("D3D11VA: {}, MP4 bytes: {}", payload[0] == 1, payload.len() - 1);
}
