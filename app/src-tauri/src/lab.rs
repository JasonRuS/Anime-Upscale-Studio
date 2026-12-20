use crate::{advisor, portable::PortablePaths, proc};
use std::path::Path;
const W: usize = 320;
const H: usize = 180;
const AREA: usize = W * H;

#[derive(serde::Serialize, Debug)]
pub struct Reading {
    pub sec: f64,
    pub luma: f64,
    pub noise: f64,
    pub chroma: [f64;2],
    pub faces: Vec<[usize;4]>,
    pub gradients: f64,
    pub edges: f64,
    pub flicker: f64,
    pub text_like: bool,
    pub thin_lines: bool,
    pub possible_cgi: bool,
    pub model: &'static str,
}

fn metrics(data: &[u8], sec: f64) -> Option<Reading> {
    let frames: Vec<_> = data.chunks_exact(AREA).collect();
    if frames.len() < 3 {
        return None;
    }
    let mean = |frame: &[u8]| frame.iter().map(|&p| p as f64).sum::<f64>() / AREA as f64;
    let levels: Vec<_> = frames.iter().map(|f| mean(f)).collect();
    let luma = levels.iter().sum::<f64>() / levels.len() as f64;
    // Alternating exposure changes only. A single cut or a steady pan is not flicker.
    let flicker = levels
        .windows(3)
        .map(|p| {
            let (a, b) = (p[1] - p[0], p[2] - p[1]);
            if a * b < 0. {
                a.abs().min(b.abs())
            } else {
                0.
            }
        })
        .sum::<f64>()
        / (levels.len() - 2) as f64;
    let noise = advisor::flat_noise(data, W, H)?;
    let mut edges = 0usize;
    let mut rows = 0;
    for row in frames[1].chunks_exact(W) {
        let n = row.windows(2).filter(|p| p[0].abs_diff(p[1]) > 48).count();
        edges += n;
        if n > 22 {
            rows += 1;
        }
    }
    let gradients = 100. * frames[1].chunks_exact(W).map(|row|
        row.windows(2).filter(|p| (2..=10).contains(&p[0].abs_diff(p[1]))).count()
    ).sum::<usize>() as f64 / AREA as f64;
    let edges = 100. * edges as f64 / AREA as f64;
    let text_like = rows >= 4;
    // Count narrow dark strokes against brighter neighbours in both axes.
    let thin_lines = frames.iter().take(6).filter(|frame| {
        let mut strokes=0;
        for y in 1..H-1 {
            for x in 1..W-1 {
                let i=y*W+x;
                let ink=frame[i] as i16;
                if [1,W].iter().any(|&d| frame[i-d].min(frame[i+d]) as i16 - ink > 38) { strokes+=1; }
            }
        }
        strokes>AREA/240
    }).count() >= 3;
    let possible_cgi = gradients > 34. && edges < 1.2 && noise < 2. && !text_like && !thin_lines;
    let faces=crate::faces::detect(frames[1],W,H);
    let model = if !thin_lines && !possible_cgi && faces.is_empty() && luma > 55.
        && noise < 1.6
        && flicker < 1.
        && gradients < 38.
        && !text_like
        && (0.25..3.0).contains(&edges)
    {
        "hd-sharp-balanced"
    } else {
        "hd-balanced"
    };
    Some(Reading {
        sec,
        faces,
        gradients,
        chroma:[128.,128.],
        luma,
        noise,
        edges,
        flicker,
        text_like,
        thin_lines,
        possible_cgi,
        model,
    })
}

pub async fn read(ff: &Path, file: &Path, sec: f64) -> Option<Reading> {
    let out = proc::command(ff)
        .args(["-nostdin", "-v", "error", "-ss", &format!("{sec:.3}"), "-i"])
        .arg(file)
        .args([
            "-an",
            "-sn",
            "-frames:v",
            "12",
            "-vf",
            "scale=320:180:out_range=full,format=yuv420p",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    if !out.status.success(){return None;}
    let mut gray=Vec::with_capacity(AREA*12);
    let mut uv=[0.,0.];
    for frame in out.stdout.chunks_exact(AREA*3/2){
        gray.extend_from_slice(&frame[..AREA]);
        for (i,plane) in frame[AREA..].chunks_exact(AREA/4).enumerate(){
            uv[i]+=plane.iter().map(|&v|v as f64).sum::<f64>();
        }
    }
    let mut reading=metrics(&gray,sec)?;
    reading.chroma=uv.map(|x|x*4./gray.len() as f64);
    Some(reading)
}

#[tauri::command]
pub async fn scan_quality(
    paths: tauri::State<'_, PortablePaths>,
    file: String,
    seconds: f64,
) -> Result<Vec<Reading>, String> {
    let path = Path::new(&file);
    if !path.is_file() || !seconds.is_finite() || seconds <= 0. {
        return Err("Invalid video".into());
    }
    let mut results = Vec::new();
    for i in 0..8 {
        if let Some(r) = read(
            &paths.ffmpeg_exe(),
            path,
            (seconds - 0.6).max(0.) * (i as f64 + 0.5) / 8.,
        )
        .await
        {
            results.push(r);
        }
    }
    if results.is_empty() {
        return Err("FFmpeg: no usable samples".into());
    }
    Ok(results)
}

// Keep only hard cuts on independently decodable frames. A gap avoids rapid model switching.
pub async fn cuts(
    ff: &Path,
    file: &Path,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<Option<String>, String> {
    let future = proc::command(ff)
        .args(["-nostdin", "-hide_banner", "-loglevel", "info", "-i"])
        .arg(file)
        .args([
            "-an",
            "-sn",
            "-vf",
            r"scale=160:90,select=gt(scene\,0.30)*key,showinfo",
            "-fps_mode",
            "passthrough",
            "-f",
            "null",
            "-",
        ])
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| e.to_string())?;
    let output = future.wait_with_output();
    tokio::pin!(output);
    let out = loop {
        tokio::select! {
            r=&mut output=>break r.map_err(|e|e.to_string())?,
            _=tokio::time::sleep(std::time::Duration::from_millis(300))=>{
                if cancel.load(std::sync::atomic::Ordering::SeqCst){return Err("cancelled".into())}
            }
        }
    };
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr)
            .chars()
            .rev()
            .take(500)
            .collect::<String>()
            .chars()
            .rev()
            .collect());
    }
    let mut last = 0.;
    let mut cuts = Vec::new();
    for t in String::from_utf8_lossy(&out.stderr)
        .lines()
        .filter_map(|s| {
            s.split_once("pts_time:")?
                .1
                .split_whitespace()
                .next()?
                .parse::<f64>()
                .ok()
        })
    {
        if t - last >= 15. && cuts.len() < 300 {
            last = t;
            cuts.push(format!("{t:.6}"));
        }
    }
    Ok((!cuts.is_empty()).then(|| cuts.join(",")))
}

#[test]
fn rejects_short_samples_and_flags_alternating_exposure() {
    assert!(metrics(&[0; 100], 0.).is_none());
    let data: Vec<_> = (0..12)
        .flat_map(|i| vec![if i % 2 == 0 { 60 } else { 95 }; AREA])
        .collect();
    let r = metrics(&data, 0.).unwrap();
    assert_eq!(r.flicker, 35.);
    assert_eq!(r.model, "hd-balanced");
}

pub async fn reusable(
    ff: &Path,
    input: &Path,
    cache: &Path,
    identity: &str,
) -> Option<std::path::PathBuf> {
    use sha2::{Digest, Sha256};
    let root = cache.join("repeated-scenes");
    std::fs::create_dir_all(&root).ok()?;
    let out = proc::command(ff)
        .args(["-nostdin", "-v", "error", "-xerror", "-i"])
        .arg(input)
        .args([
            "-map",
            "0:v:0",
            "-c",
            "copy",
            "-f",
            "framehash",
            "-hash",
            "sha256",
            "pipe:1",
        ])
        .output()
        .await
        .ok()?;
    if !out.status.success() || out.stdout.len() < 400 {
        return None;
    }
    let mut hash = Sha256::new();
    hash.update(identity.as_bytes());
    hash.update(&out.stdout);
    let path = root.join(format!("{:x}.mkv", hash.finalize()));
    if !path.exists()
        && std::fs::read_dir(root)
            .ok()?
            .flatten()
            .filter_map(|f| f.metadata().ok())
            .map(|m| m.len())
            .sum::<u64>()
            > 2_000_000_000
    {
        return None;
    }
    Some(path)
}

#[tokio::test]
#[ignore = "uses the portable FFmpeg runtime"]
async fn verifies_scene_switch_and_reusable_packets() {
    let root = std::path::PathBuf::from(std::env::var("STUDIO_PASSTHROUGH_COMPONENTS").unwrap());
    let ff = root.join("data/components/engine/ffmpeg.exe");
    let temp = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&temp).unwrap();
    let file = temp.join("cuts.mkv");
    let out = proc::command(&ff)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=black:s=320x180:r=5:d=16",
            "-f",
            "lavfi",
            "-i",
            "color=white:s=320x180:r=5:d=4",
            "-filter_complex",
            "[0:v][1:v]concat=n=2:v=1:a=0",
            "-c:v",
            "libx264",
            "-g",
            "5",
            "-bf",
            "0",
        ])
        .arg(&file)
        .output()
        .await
        .unwrap();
    assert!(out.status.success());
    let flag = std::sync::atomic::AtomicBool::new(false);
    assert_eq!(
        cuts(&ff, &file, &flag).await.unwrap().as_deref(),
        Some("16.000000")
    );
    assert!(read(&ff, &file, 0.5).await.unwrap().luma < 10.);
    let key = reusable(&ff, &file, &temp, "A").await.unwrap();
    assert_eq!(key, reusable(&ff, &file, &temp, "A").await.unwrap());
    assert_ne!(key, reusable(&ff, &file, &temp, "B").await.unwrap());
    std::fs::remove_dir_all(temp).unwrap();
}

#[test]
fn persistent_strokes_avoid_sharpening() {
    let mut gray=vec![200;AREA*4];
    for frame in gray.chunks_exact_mut(AREA) {
        for y in 0..H {for x in [30,110,220]{frame[y*W+x]=15;}}
    }
    let sample=metrics(&gray,0.).unwrap();
    assert!(sample.thin_lines && !sample.possible_cgi);
    assert_eq!(sample.model,"hd-balanced");
    assert!(!metrics(&vec![128;AREA*4],0.).unwrap().thin_lines);
}
