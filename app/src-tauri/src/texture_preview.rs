use crate::{jobs::Queue, portable::PortablePaths, proc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tauri::{State, WebviewWindow};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin};
use tokio::sync::Mutex;

const ENCODER: &str = "aji_encode_d3d11.exe";
const VIEWER: &str = "studio_d3d11_view.exe";

fn runtime_dir(paths: &PortablePaths) -> PathBuf {
    paths.data.join("preview-runtime")
}

pub fn encoder(paths: &PortablePaths, args: &[String]) -> Option<PathBuf> {
    // All three NVIDIA paths hand NV12/P010 CUDA frames to the encoder.
    if !args.windows(2).any(|p| p[0] == "--backend"
        && matches!(p[1].as_str(), "cuda" | "tensorrt" | "tensorrt-rtx")) {
        return None;
    }
    let dir = runtime_dir(paths);
    let binary = dir.join(ENCODER);
    if !binary.is_file() || !dir.join(VIEWER).is_file() || !dir.join("cudart64_13.dll").is_file() {
        return None;
    }
    // The alternate encoder is built against the pinned engine and FFmpeg ABI.
    // Other installed versions keep the official CLI and the video fallback.
    use sha2::{Digest, Sha256};
    let aji = std::fs::read(paths.engine.join("aji.dll")).ok()?;
    let standard_hash = include_str!("../resources/texture-preview-aji.sha256").trim();
    (hex::encode(Sha256::digest(aji)) == standard_hash
        && ["avcodec-63", "avfilter-12", "avformat-63", "avutil-61", "swscale-10"]
            .into_iter().all(|stem| paths.engine.join(format!("{stem}.dll")).is_file()))
        .then_some(binary)
}

fn start_viewer(paths: &PortablePaths, token: &str, hwnd: usize) -> Option<Viewer> {
    let mut child = proc::command(&runtime_dir(paths).join(VIEWER))
        .arg(token)
        .arg(hwnd.to_string())
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn().ok()?;
    let stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let frames = Arc::new(AtomicU32::new(0));
    let received = frames.clone();
    tauri::async_runtime::spawn(async move {
        let mut lines = BufReader::new(stdout).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(count) = line.strip_prefix("D3D11 ").and_then(|s| s.parse().ok()) {
                received.store(count, Ordering::Relaxed);
            }
        }
    });
    Some(Viewer { child, stdin, token: token.to_owned(), frames, waiting_since: None })
}

struct Viewer {
    child: Child,
    stdin: ChildStdin,
    token: String,
    frames: Arc<AtomicU32>,
    waiting_since: Option<Instant>,
}

async fn stop(viewer: Option<Viewer>) {
    let Some(Viewer { mut child, stdin, token, .. }) = viewer else { return };
    drop(stdin);
    if tokio::time::timeout(Duration::from_millis(300), child.wait()).await.is_err() {
        let _ = child.kill().await;
        // A terminated process cannot reset the manual-reset demand event.
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenEventW, ResetEvent, EVENT_MODIFY_STATE};
        let name: Vec<_> = format!("Local\\AUS-preview-{token}-demand").encode_utf16().chain([0]).collect();
        unsafe {
            let event = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if !event.is_null() {
                ResetEvent(event);
                CloseHandle(event);
            }
        }
    }
}

#[derive(Default)]
struct View {
    running: Option<Viewer>,
    failed_token: Option<String>,
}

#[derive(Default)]
pub struct PreviewSurface(Mutex<View>);

#[derive(Deserialize)]
pub struct Rect {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
pub struct SurfaceStatus {
    state: &'static str,
    frames: u32,
}

#[tauri::command]
pub async fn texture_preview_surface(
    window: WebviewWindow,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    surface: State<'_, PreviewSurface>,
    job_id: String,
    rect: Option<Rect>,
) -> Result<SurfaceStatus, String> {
    let mut view = surface.0.lock().await;
    let Some(rect) = rect.filter(|r| r.width > 0 && r.height > 0 && r.x <= 32768
        && r.y <= 32768 && r.width <= 16384 && r.height <= 16384) else {
        stop(view.running.take()).await;
        return Ok(SurfaceStatus { state: "hidden", frames: 0 });
    };
    let Some((token, encoding)) = queue.texture_stream(&job_id) else {
        stop(view.running.take()).await;
        return Ok(SurfaceStatus { state: "unavailable", frames: 0 });
    };
    if view.failed_token.as_deref() == Some(&token) {
        return Ok(SurfaceStatus { state: "unavailable", frames: 0 });
    }
    if view.running.as_ref().is_none_or(|v| v.token != token) {
        stop(view.running.take()).await;
        let hwnd = window.hwnd().map_err(|e| e.to_string())?.0 as usize;
        view.running = start_viewer(&paths, &token, hwnd);
    }
    let Some(viewer) = &mut view.running else {
        view.failed_token = Some(token);
        return Ok(SurfaceStatus { state: "unavailable", frames: 0 });
    };
    let layout = format!("{} {} {} {}\n", rect.x, rect.y, rect.width, rect.height);
    let written = tokio::time::timeout(Duration::from_millis(100), viewer.stdin.write_all(layout.as_bytes())).await;
    let frames = viewer.frames.load(Ordering::Relaxed);
    // First-time TensorRT compilation can take much longer than the texture wait.
    let texture_timeout = frames == 0 && encoding
        && viewer.waiting_since.get_or_insert_with(Instant::now).elapsed() >= Duration::from_secs(8);
    if !matches!(written, Ok(Ok(()))) || !matches!(viewer.child.try_wait(), Ok(None))
        || texture_timeout {
        stop(view.running.take()).await;
        view.failed_token = Some(token);
        return Ok(SurfaceStatus { state: "unavailable", frames: 0 });
    }
    Ok(SurfaceStatus { state: if frames > 0 { "active" } else { "waiting" }, frames })
}
