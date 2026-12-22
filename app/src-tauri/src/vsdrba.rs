//! Optional VS-DRBA (routineLife1/VS-DRBA) VapourSynth interpolation pre-pass.
//! Runs in a self-contained portable folder `data/components/vsdrba/` (portable
//! Python 3.12.10 + VapourSynth R82 + vs-ffms2 + PyTorch CUDA + vsdrba) when the
//! user installs that component from the Components tab.

use crate::portable::PortablePaths;
use crate::proc;
use crate::settings::RenderSettings;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::io::AsyncReadExt;

pub const INSTALL_VERSION: &[u8] = b"2026-12-02-win-x64-cp312";

pub fn is_installed(paths: &PortablePaths) -> bool {
    vspipe_exe(paths).is_file()
        && paths.vsdrba.join("python.exe").is_file()
        && std::fs::read(paths.vsdrba.join(".vsdrba-ready")).is_ok_and(|version| version == INSTALL_VERSION)
}

fn vspipe_exe(paths: &PortablePaths) -> PathBuf {
    // VapourSynth R82+ installs vspipe.exe inside Lib/site-packages/vapoursynth/
    let pkg_vsp = paths
        .vsdrba
        .join("Lib")
        .join("site-packages")
        .join("vapoursynth")
        .join("vspipe.exe");
    if pkg_vsp.is_file() {
        return pkg_vsp;
    }
    let scripts_vsp = paths.vsdrba.join("Scripts").join("vspipe.exe");
    if scripts_vsp.is_file() {
        return scripts_vsp;
    }
    let upper = paths.vsdrba.join("VSPipe.exe");
    if upper.is_file() {
        upper
    } else {
        paths.vsdrba.join("vspipe.exe")
    }
}

pub fn normalize_model(raw: &str) -> &'static str {
    match raw.trim() {
        "4.26.heavy" | "v1" | "4262" => "4.26.heavy",
        "4.25.heavy" => "4.25.heavy",
        "4.22.lite" | "4221" => "4.22.lite",
        "4.26" | "distilled" | "426" => "4.26",
        _ => "4.26",
    }
}

pub fn verify(paths: &PortablePaths, en: bool) -> Result<String, String> {
    let vsp = vspipe_exe(paths);
    if !vsp.is_file() || !paths.vsdrba.join("python.exe").is_file() {
        return Err(if en {
            "VS-DRBA environment is not installed in data/components/vsdrba.".into()
        } else {
            "Окружение VS-DRBA не установлено в data/components/vsdrba.".into()
        });
    }
    let out = proc::std_command(&paths.vsdrba.join("python.exe"))
        .env("PATH", env_path(paths))
        .args([
            "-c",
            "import vapoursynth, torch, vsdrba; print(f'VS {vapoursynth.__api_version__.api_major}.{vapoursynth.__api_version__.api_minor}, Torch {torch.__version__}, CUDA={torch.cuda.is_available()}')",
        ])
        .output()
        .map_err(|e| {
            if en {
                format!("Failed to start VS-DRBA Python: {e}")
            } else {
                format!("Не удалось запустить python VS-DRBA: {e}")
            }
        })?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        return Err(if en {
            format!("VS-DRBA verification failed: {err}")
        } else {
            format!("Проверка VS-DRBA завершилась ошибкой: {err}")
        });
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub(crate) fn env_path(paths: &PortablePaths) -> String {
    let base = std::env::var("PATH").unwrap_or_default();
    format!(
        "{};{};{};{};{}",
        paths
            .vsdrba
            .join("Lib")
            .join("site-packages")
            .join("vapoursynth")
            .display(),
        paths.vsdrba.display(),
        paths.vsdrba.join("Lib").join("site-packages").display(),
        paths.vsdrba.join("Scripts").display(),
        base
    )
}

const FRAME_STATS: &str = r#"
matrix = clip.get_frame(0).props.get('_Matrix', 2)
if matrix not in (1, 4, 5, 6, 7, 9, 10):
    matrix = 6 if clip.height <= 576 else 1
gray = core.resize.Bicubic(clip, format=vs.GRAY8, matrix_in=matrix)
next_gray = gray[1:] + gray[-1] if gray.num_frames > 1 else gray
diff_next = core.std.PlaneStats(gray, next_gray)
"#;

fn py_string(value: &str) -> String {
    serde_json::Value::String(value.to_owned()).to_string()
}

fn py_path(path: &Path) -> String {
    py_string(&path.to_string_lossy())
}

fn source_script(runtime: &Path, input: &Path, index: &Path) -> String {
    format!(
        "import vapoursynth as vs\ncore = vs.core\ncore.std.LoadPlugin({})\nclip = core.ffms2.Source(source={}, cachefile={})\n{}",
        py_path(&runtime.join("vs-plugins").join("ffms2.dll")), py_path(input), py_path(index), FRAME_STATS,
    )
}

fn write_vpy(
    vpy_path: &Path,
    vsdrba_dir: &Path,
    input: &Path,
    factor_num: u32,
    factor_den: u32,
    model: &str,
    scene_threshold: f64,
    preserve_rhythm: bool,
    zones: &[(f64, f64)],
) -> Result<(), String> {
    let model_name = normalize_model(model);
    let source = source_script(vsdrba_dir, input, &vpy_path.with_extension("ffindex"));
    let fnum = factor_num.max(2);
    let fden = factor_den.max(1);
    let held = if preserve_rhythm { " or diff <= 0.002" } else { "" };
    let script = format!(
        r#"{source}
from vsdrba import drba_rife

rgb = core.resize.Bicubic(clip, format=vs.RGBH, matrix_in=matrix)
zones = {zones}
frame_time = float(1 / clip.fps)

def _mark_sc(n, f):
    fout = f[0].copy()
    diff = f[1].props['PlaneStatsDiff']
    sec = n * frame_time
    excluded = any(start <= sec < end for start, end in zones)
    if excluded or diff > {sc:.3}{held}:
        fout.props['_SceneChangeNext'] = 1
    else:
        fout.props['_SceneChangeNext'] = 0
    return fout

rgb = core.std.ModifyFrame(rgb, [rgb, diff_next], _mark_sc)
out = drba_rife(rgb, factor_num={fnum}, factor_den={fden}, model='{model_name}', auto_download=False, sc=True, sc_threshold=None)
out = core.resize.Bicubic(out, format=vs.YUV420P10, matrix=matrix)
out.set_output()
"#,
        sc = scene_threshold.clamp(0.02, 0.5),
        zones = serde_json::to_string(zones).map_err(|error| error.to_string())?,
    );
    std::fs::write(vpy_path, script).map_err(|e| format!("VapourSynth script write: {e}"))
}

pub struct InterpolationScript {
    path: PathBuf,
    vspipe: PathBuf,
    environment: String,
}

impl Drop for InterpolationScript {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_file(self.path.with_extension("ffindex"));
    }
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MotionMark {
    pub kind: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MotionScan {
    pub start: f64,
    pub end: f64,
    pub marks: Vec<MotionMark>,
}

pub async fn scan_motion(
    paths: &PortablePaths,
    input: &Path,
    sec: f64,
    threshold: f64,
) -> Result<MotionScan, String> {
    if !input.is_file() || !is_installed(paths) {
        return Err("Для анализа движения нужен видеофайл и окружение VS-DRBA.".into());
    }
    let script = InterpolationScript {
        path: paths.temp.join(format!("motion-{}.vpy", uuid::Uuid::new_v4())),
        vspipe: vspipe_exe(paths),
        environment: env_path(paths),
    };
    let source = source_script(&paths.vsdrba, input, &script.path.with_extension("ffindex"));
    let code = format!(
        r#"{source}
import json
fps = float(clip.fps)
first = min(clip.num_frames - 1, max(0, int({sec:.6} * fps)))
last = min(clip.num_frames, first + min(2400, round(20 * fps)))
marks = []
for n, frame in enumerate(diff_next[first:last].frames(), first):
    diff = frame.props['PlaneStatsDiff']
    kind = 'cut' if diff > {threshold:.3} else 'hold' if diff <= 0.002 else ''
    if kind == 'hold' and n == clip.num_frames - 1:
        continue
    if kind == 'hold' and marks and marks[-1]['kind'] == kind and marks[-1]['end'] == n / fps:
        marks[-1]['end'] = (n + 1) / fps
    elif kind:
        marks.append(dict(kind=kind, start=n / fps, end=(n + 1) / fps))
print("AUS_MOTION=" + json.dumps(dict(start=first/fps, end=last/fps, marks=marks)))
clip.set_output()
"#,
        sec = sec.max(0.0),
        threshold = threshold.clamp(0.02, 0.5),
    );
    std::fs::write(&script.path, code).map_err(|error| error.to_string())?;
    let output = script.command().arg("--info").arg(&script.path).arg("-").output()
        .await.map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let json = stdout.lines().find_map(|line| line.strip_prefix("AUS_MOTION="))
        .ok_or("VSPipe returned no motion scan")?;
    serde_json::from_str(json).map_err(|error| error.to_string())
}

impl InterpolationScript {
    pub fn new(
        paths: &PortablePaths,
        input: &Path,
        job_id: &str,
        settings: &RenderSettings,
        zones: &[(f64, f64)],
    ) -> Result<Self, String> {
        let path = paths.temp.join(format!("{job_id}.drba.vpy"));
        let rife = &settings.rife;
        let (num, den) = crate::engine::rife_fraction(rife);
        write_vpy(&path, &paths.vsdrba, input, num, den, &rife.model,
            rife.scene_threshold, rife.preserve_rhythm, zones)?;
        Ok(Self { path, vspipe: vspipe_exe(paths), environment: env_path(paths) })
    }

    fn command(&self) -> tokio::process::Command {
        let mut command = proc::command(&self.vspipe);
        command.env("PATH", &self.environment).env("PYTHONDONTWRITEBYTECODE", "1")
            .stdin(std::process::Stdio::null());
        command
    }

    pub async fn frame_count(&self) -> Result<u64, String> {
        let output = self.command().arg("--info").arg(&self.path).arg("-")
            .output().await.map_err(|error| error.to_string())?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_owned());
        }
        String::from_utf8_lossy(&output.stdout).lines()
            .find_map(|line| line.trim().strip_prefix("Frames:")?.trim().parse::<u64>().ok())
            .filter(|&n| n > 0).ok_or_else(|| "VSPipe returned no frame count".into())
    }

    pub fn stream(&self, range: Option<std::ops::Range<u64>>) -> Result<InterpolationPipe, String> {
        let mut command = self.command();
        command.args(["-c", "y4m"]);
        if let Some(range) = range {
            command.args(["--start", &range.start.to_string(), "--end", &(range.end - 1).to_string()]);
        }
        let mut child = command.arg(&self.path).arg("-")
            .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped())
            .spawn().map_err(|error| format!("VSPipe: {error}"))?;
        let stdout = child.stdout.take().ok_or("VSPipe stdout missing")?;
        let input = stdout.into_owned_handle().map(std::process::Stdio::from).map_err(|error| error.to_string())?;
        let mut stderr = child.stderr.take().ok_or("VSPipe stderr missing")?;
        let error = tokio::spawn(async move {
            let mut tail = Vec::new();
            let mut buffer = [0; 4096];
            while let Ok(n @ 1..) = stderr.read(&mut buffer).await {
                tail.extend_from_slice(&buffer[..n]);
                if tail.len() > 8192 { tail.drain(..tail.len() - 8192); }
            }
            String::from_utf8_lossy(&tail).trim().to_owned()
        });
        Ok(InterpolationPipe { child, input: Some(input), error: Some(error) })
    }
}

pub struct InterpolationPipe {
    pub child: tokio::process::Child,
    pub input: Option<std::process::Stdio>,
    error: Option<tokio::task::JoinHandle<String>>,
}

impl InterpolationPipe {
    pub async fn finish(mut self) -> Result<(), String> {
        drop(self.input.take());
        let status = self.child.wait().await.map_err(|error| error.to_string())?;
        let tail = match self.error.take() {
            Some(error) => error.await.unwrap_or_default(),
            None => String::new(),
        };
        if status.success() { Ok(()) } else { Err(format!("VSPipe ({status}): {tail}")) }
    }
}

pub fn should_spool(error: &str) -> bool {
    let lower = error.to_ascii_lowercase();
    ["out of memory", "out_of_memory", "out of device memory", "cuda_error_out_of_memory", "failed to allocate", "8007000e", "не хватило памяти"]
        .iter().any(|needle| lower.contains(needle))
}

pub async fn spool(
    paths: &PortablePaths,
    mut stream: InterpolationPipe,
    output: &Path,
    on_spawn: impl FnOnce(&tokio::process::Child, &tokio::process::Child) -> Result<(), String>,
) -> Result<(), String> {
    let mut ffmpeg = proc::command(&paths.ffmpeg_exe());
    ffmpeg.args(["-hide_banner", "-loglevel", "error", "-y", "-f", "yuv4mpegpipe", "-i", "pipe:0",
        "-an", "-c:v", "ffv1", "-level", "3"])
        .arg(output).stdin(stream.input.take().ok_or("Missing interpolation stream")?)
        .stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    let child = ffmpeg.spawn().map_err(|error| error.to_string())?;
    drop(ffmpeg);
    on_spawn(&stream.child, &child)?;
    let result = child.wait_with_output().await.map_err(|error| error.to_string())?;
    if !result.status.success() {
        let _ = stream.child.start_kill();
        return Err(String::from_utf8_lossy(&result.stderr).trim().to_owned());
    }
    stream.finish().await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_unprefixed_directml_memory_hresult() {
        assert!(should_spool("DmlFusedNode_0_0: Exception(2) tid(4324) 8007000E"));
        assert!(!should_spool("aji_configure: unsupported input type"));
    }

    #[test]
    fn normalizes_vsdrba_models_and_writes_valid_vpy() {
        assert_eq!(normalize_model("distilled"), "4.26");
        assert_eq!(normalize_model("v1"), "4.26.heavy");
        assert_eq!(normalize_model("4.22.lite"), "4.22.lite");
        let tmp = std::env::temp_dir().join(format!("aus_vpy_{}.vpy", uuid::Uuid::new_v4()));
        write_vpy(&tmp, Path::new("C:/vsdrba"), Path::new("D:/ep01.mkv"), 5, 2, "v1", 0.15, false, &[]).unwrap();
        let body = std::fs::read_to_string(&tmp).unwrap();
        assert!(body.contains("factor_num=5, factor_den=2"));
        assert!(body.contains("model='4.26.heavy'"));
        assert!(body.contains("auto_download=False"));
        assert!(body.contains("def _mark_sc(n, f):\n    fout ="));
        let _ = std::fs::remove_file(&tmp);
    }
}
