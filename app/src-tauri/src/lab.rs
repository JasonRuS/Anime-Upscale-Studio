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
    pub face_tracks: Vec<Vec<[usize;2]>>,
    pub subtitle_band: bool,
    pub faces: Vec<[usize;4]>,
    pub gradients: f64,
    pub edges: f64,
    pub unstable_pct: f64,
    pub flicker: f64,
    pub text_like: bool,
    pub thin_lines: bool,
    pub cgi_score: f64,
    pub possible_cgi: bool,
    pub model: &'static str,
}

// Local edge energy after a small translation search. A cut normally affects
// just one neighbour, so require a transient change against both neighbours.
fn unstable_edges(frames: &[&[u8]]) -> f64 {
    let mut peak = 0.0_f64;
    for trio in frames.windows(3) {
        let mut changed = 0;
        let mut total = 0;
        for y in (3..H-14).step_by(12) {
            for x in (3..W-14).step_by(12) {
                let base = y*W+x;
                let energy = |frame: &[u8], start: usize| {
                    let mut sum = 0u32;
                    for row in 0..10 {
                        for col in 0..10 {
                            let i = start+row*W+col;
                            sum += frame[i].abs_diff(frame[i+1]).max(frame[i].abs_diff(frame[i+W])) as u32;
                        }
                    }
                    sum
                };
                let aligned = |frame: &[u8]| {
                    let mut best = (u32::MAX,base);
                    for dy in -2isize..=2 {
                        for dx in -2isize..=2 {
                            let start = base.wrapping_add_signed(dy*W as isize+dx);
                            let mut sad = 0;
                            for i in [0,3,6,9] {
                                for j in [0,3,6,9] {
                                    let k = i*W+j;
                                    sad += trio[1][base+k].abs_diff(frame[start+k]) as u32;
                                }
                            }
                            if sad < best.0 || (sad == best.0 && start == base) {
                                best = (sad,start);
                            }
                        }
                    }
                    energy(frame,best.1)
                };
                let mid = energy(trio[1],base);
                let a = aligned(trio[0]);
                let b = aligned(trio[2]);
                if a.abs_diff(b)<400 && mid.abs_diff((a+b)/2)>900 {
                    changed += 1;
                }
                total += 1;
            }
        }
        peak = peak.max(100.*changed as f64/total as f64);
    }
    peak
}

#[test]
fn edge_blink_excludes_pans_and_cuts() {
    let stripes: Vec<u8> = (0..AREA).map(|i| if i%8<4 {200} else {20}).collect();
    let mut shifted = stripes.clone();
    shifted.rotate_left(1);
    let gray = vec![110;AREA];
    assert_eq!(unstable_edges(&[&stripes,&shifted,&stripes]),0.);
    assert_eq!(unstable_edges(&[&stripes,&gray,&gray]),0.);
    assert!(unstable_edges(&[&stripes,&gray,&stripes])>90.);
}

// Follow each detected crop only within this short burst. Match against
// the initial template to avoid accumulating drift after a cut.
fn track_face(frames: &[&[u8]], [x,y,w,h]: [usize;4]) -> Vec<[usize;2]> {
    let mut path = vec![[x+w/2,y+h/2]];
    let mut prev = (x,y);
    let step = (w/12).max(1);
    let coords: Vec<_> = (0..h).step_by(step).flat_map(|j|
        (0..w).step_by(step).map(move |i|j*W+i)).collect();
    for frame in frames.iter().skip(2) {
        let mut best = (usize::MAX,usize::MAX,0,0);
        for b in prev.1.saturating_sub(6)..=(prev.1+6).min(H-h) {
            for a in prev.0.saturating_sub(6)..=(prev.0+6).min(W-w) {
                let mut sad = 0;
                for &k in &coords {
                    sad += frames[1][y*W+x+k].abs_diff(frame[b*W+a+k]) as usize;
                    if sad > best.0 {break;}
                }
                best = best.min((sad,a.abs_diff(prev.0)+b.abs_diff(prev.1),a,b));
            }
        }
        if best.0 > 22*coords.len() {break;}
        prev = (best.2,best.3);
        path.push([best.2+w/2,best.3+h/2]);
    }
    path
}

fn subtitle_band(frames: &[&[u8]]) -> bool {
    if frames.len()<6 {return false;}
    let mut rows = 0;
    for y in H*3/4..H-1 {
        let mut strokes = 0;
        for x in 12..W-12 {
            let i = y*W+x;
            if [frames[1],frames[frames.len()/2],frames[frames.len()-1]].iter().all(|f|
                f[i]>180 && f[i-1].min(f[i+1])<95) {strokes+=1;}
        }
        rows = if strokes>=14 {rows+1} else {0};
        if rows>=3 {return true;}
    }
    false
}

#[test]
fn follows_translation_and_stops_at_cut() {
    let pixels: Vec<u8> = (0..AREA).map(|i| ((i*71+i/7)%255) as u8).collect();
    let mut moved = pixels.clone();
    moved.rotate_right(3);
    let cut = vec![0;AREA];
    assert_eq!(track_face(&[&pixels,&pixels,&moved,&cut],[0,0,24,24]),vec![[12,12],[15,12]]);
    let mut lower = cut.clone();
    for y in 150..155 {for x in (100..200).step_by(4) {lower[y*W+x]=255;}}
    assert!(subtitle_band(&[lower.as_slice();8]));
    assert!(!subtitle_band(&[&lower,&lower,&lower,&lower,&cut,&cut,&cut,&cut]));
}

// Same twelve spatial statistics and tanh layer as tools/train-cgi.py.
fn cgi_score(frame: &[u8]) -> f64 {
    static MODEL: std::sync::LazyLock<Vec<f64>> = std::sync::LazyLock::new(||
        serde_json::from_str(include_str!("cgi_weights.json")).expect("embedded CGI weights"));
    let p = &*MODEL;
    let mut scores = Vec::new();
    for y in [18,66,114] {
        for x in (16..304).step_by(48) {
            let mut f = [0.;12];
            for j in y..y+48 {
                for i in x+2..x+48 {
                    let k = j*W+i;
                    let a = frame[k-1] as i32-frame[k-2] as i32;
                    let b = frame[k] as i32-frame[k-1] as i32;
                    for (n,t) in [0,1,3,7,15,31].iter().enumerate() {
                        if b.abs()<=*t {f[n]+=1.;}
                        if n<5 && (b-a).abs()<=*t {f[6+n]+=1.;}
                    }
                    if a*b>0 {f[11]+=1.;}
                }
            }
            if f[2]>2185. {continue;}
            let mut logit=p[304];
            for j in 0..20 {
                let mut h=p[264+j];
                for i in 0..12 {h+=(f[i]/2208.-p[i])/p[12+i]*p[24+i*20+j];}
                logit+=h.tanh()*p[284+j];
            }
            scores.push(1./(1.+(-logit).exp()));
        }
    }
    if scores.len()<3 {0.} else {scores.iter().sum::<f64>()/scores.len() as f64}
}

#[test]
fn neural_cgi_ignores_blank_frames() {
    assert_eq!(cgi_score(&[0;AREA]),0.);
    let ramp: Vec<u8> = (0..AREA).map(|i|(i%W%255) as u8).collect();
    assert!((0.0..=1.0).contains(&cgi_score(&ramp)));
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
    let subtitle_band = subtitle_band(&frames);
    let text_like = rows >= 4 || subtitle_band;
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
    let cgi_score = (cgi_score(frames[1])+cgi_score(frames[frames.len()/2]))/2.;
    let possible_cgi = cgi_score>=0.72 && !text_like && !thin_lines;
    let faces=crate::faces::detect(frames[1],W,H);
    let face_tracks = faces.iter().take(12).map(|&rect| track_face(&frames,rect)).collect();
    let unstable_pct = unstable_edges(&frames);
    let model = if unstable_pct < 3. && !thin_lines && !possible_cgi && faces.is_empty() && luma > 55.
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
        face_tracks,
        subtitle_band,
        faces,
        gradients,
        chroma:[128.,128.],
        luma,
        noise,
        edges,
        unstable_pct,
        flicker,
        text_like,
        thin_lines,
        cgi_score,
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
            > 8_000_000_000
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
