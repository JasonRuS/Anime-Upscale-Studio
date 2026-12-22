use crate::{
    jobs::{Job, Queue, Status},
    lab,
    portable::PortablePaths,
    proc,
};
use std::{
    path::Path,
    sync::{atomic::AtomicBool, LazyLock},
};
use tauri::State;
use tokio::io::{AsyncBufReadExt, BufReader};

static STOP: LazyLock<tokio::sync::watch::Sender<u64>> =
    LazyLock::new(|| tokio::sync::watch::channel(0).0);
#[tauri::command]
pub fn cancel_inspection() {
    STOP.send_modify(|x| *x = x.wrapping_add(1))
}

static STOP_AUDIT: LazyLock<tokio::sync::watch::Sender<u64>> =
    LazyLock::new(|| tokio::sync::watch::channel(0).0);
#[tauri::command]
pub fn cancel_audit() {
    STOP_AUDIT.send_modify(|x| *x = x.wrapping_add(1))
}
fn done(q: &Queue, id: &str) -> Result<Job, String> {
    q.jobs
        .lock()
        .unwrap()
        .iter()
        .find(|j| j.status == Status::Done && j.id == id && Path::new(&j.output).is_file())
        .cloned()
        .ok_or("Missing output".into())
}
async fn map(ff: &Path, file: &Path, duration: f64, temp: &Path, cancel: &AtomicBool) -> Result<Vec<lab::Reading>, String> {
    let cuts = lab::cuts(ff, file, cancel)
        .await?
        .unwrap_or_default();
    let step = (duration / 299.).max(30.);
    let mut points = vec![0.];
    for end in cuts
        .split(',')
        .filter_map(|s| s.parse::<f64>().ok())
        .chain([duration])
    {
        // Cover long takes and encodes with infrequent independent frames.
        while end - points.last().unwrap() > step && points.len() < 600 {
            points.push(points.last().unwrap() + step);
        }
        if end < duration - 0.6 && points.len() < 600 {
            points.push(end);
        }
    }
    let mut rows = Vec::new();
    for batch in points.chunks(lab::BATCH) {
        let times = batch.iter().map(|&sec| sec + 0.25).collect::<Vec<_>>();
        let mut samples = lab::read_batch(ff, file, &times, temp, cancel).await?;
        for sample in &mut samples { sample.sec -= 0.25; }
        rows.extend(samples);
    }
    if rows.is_empty() {
        return Err("No samples".into());
    }
    Ok(rows)
}
#[tauri::command]
pub async fn episode_map(
    paths: State<'_, PortablePaths>,
    file: String,
    seconds: f64,
) -> Result<Vec<lab::Reading>, String> {
    if !Path::new(&file).is_file() || !seconds.is_finite() || seconds <= 0. || seconds > 14400. {
        return Err("Expected local video up to 4 h".into());
    }
    let mut stop = STOP.subscribe();
    let cancel = AtomicBool::new(false);
    let ff = paths.ffmpeg_exe();
    let temp = paths.configured().temp;
    let task = map(&ff, Path::new(&file), seconds, &temp, &cancel);
    tokio::pin!(task);
    tokio::select! {
        result = &mut task => result,
        _ = stop.changed() => {
            cancel.store(true, std::sync::atomic::Ordering::SeqCst);
            let _ = task.await;
            Err("Cancelled".into())
        }
    }
}

#[derive(serde::Serialize, Debug, Default)]
pub struct Audit {
    tracks: Vec<crate::track_audit::TrackCheck>,
    original_audio: Option<usize>,
    original_subtitles: Option<usize>,
    frames: u64,
    gaps: Vec<f64>,
    audio_offset: Option<f64>,
    audio_end_delta: Option<f64>,
    audio: usize,
    subtitles: usize,
    samples: usize,
    sample_target: usize,
    motion_flags: Vec<(f64,String)>,
    track_times: Vec<(Option<f64>,Option<f64>)>,
    alerts: Vec<(f64, f64, String)>,
}
fn number(s: &str, key: &str) -> Option<f64> {
    s.split_once(key)?.1.split_whitespace().next()?.parse().ok()
}
async fn decode(ff: &Path, path: &Path, fps: f64, audio: usize, cfr: bool) -> Result<Audit, String> {
    let mut cmd = proc::command(ff);
    cmd.args(["-nostdin", "-nostats", "-hide_banner", "-xerror", "-i"])
        .arg(path)
        .args(["-map", "0:v:0", "-vf", "showinfo=checksum=0,scale=160:90,blackdetect=d=1:pix_th=0.05,freezedetect=n=-53dB:d=3"]);
    cmd.arg("-an");
    let mut child = cmd
        .args(["-f", "null", "-"])
        .kill_on_drop(true)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut a = Audit::default();
    let (mut v0, mut video) = (None, None);
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        if a.motion_flags.len()<120 {
            for (key,label) in [("black_start:","black"),("freeze_start:","freeze")] {
                if let Some(t)=number(&line,key).filter(|t|t.is_finite() && *t>=0.) {
                    a.motion_flags.push((t,label.into()));
                }
            }
        }
        let Some(t) = number(&line, "pts_time:") else {
            continue;
        };
        if line.contains("Parsed_showinfo_") {
            v0.get_or_insert(t);
            if let Some(prev) = video {
                if (t <= prev || (cfr && fps > 0. && (t - prev) * fps > 1.6)) && a.gaps.len() < 100
                {
                    a.gaps.push(t)
                }
            }
            video = Some(t);
            a.frames += 1;
        }
    }
    if !child.wait().await.map_err(|e| e.to_string())?.success() || a.frames == 0 {
        return Err("FFmpeg decode error".into());
    }
    for track in 0..audio {
        let (mut a0, mut sound) = (None, None);
        let mut sound_cmd = proc::command(ff);
        let mut child = sound_cmd
            .args(["-nostdin", "-nostats", "-hide_banner", "-xerror", "-i"])
            .arg(path)
            .args([
                "-map",
                &format!("0:a:{track}"),
                "-vn",
                "-af",
                "ashowinfo",
                "-f",
                "null",
                "-",
            ])
            .kill_on_drop(true)
            .stderr(std::process::Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let mut lines = BufReader::new(child.stderr.take().unwrap()).lines();
        while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
            if let Some(t) = number(&line, "pts_time:") {
                a0.get_or_insert(t);
                sound = Some(t)
            }
        }
        if !child.wait().await.map_err(|e| e.to_string())?.success() || sound.is_none() {
            return Err(format!("Audio #{} · decode error after {:.3} s", track+1, sound.unwrap_or(0.)));
        }
        a.track_times.push((a0.zip(v0).map(|(x,y)|x-y),sound.zip(video).map(|(x,y)|x-y)));
        if track == 0 {
            a.audio_offset = a0.zip(v0).map(|(x, y)| x - y);
            a.audio_end_delta = sound.zip(video).map(|(x, y)| x - y);
        }
        a.audio += 1;
    }
    Ok(a)
}
#[tauri::command]
pub async fn audit_result(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    id: String,
) -> Result<Audit, String> {
    let j = done(&queue, &id)?;
    let fp = paths.ffprobe_exe();
    let out = j.output.clone();
    let src=j.input.clone();
    let (info,source) = tokio::task::spawn_blocking(move || {
        let input=Path::new(&src);
        let source=if input.is_file(){Some(crate::probe::probe(&fp,input,true)?)}else{None};
        crate::probe::probe(&fp,Path::new(&out),true).map(|info|(info,source))
    })
        .await
        .map_err(|e| e.to_string())??;
    let ff = paths.ffmpeg_exe();
    let v = info.video.as_ref().ok_or("Missing video")?;
    let output = Path::new(&j.output);
    let mut cancel=STOP_AUDIT.subscribe();
    let check=async {
        let mut a = decode(
            &ff,
            output,
            v.fps_num as f64 / v.fps_den.max(1) as f64,
            info.audio.len(),
            !v.vfr,
        )
        .await?;
        if let Some(input)=source.as_ref(){
            a.original_audio=Some(input.audio.len());
            a.original_subtitles=Some(input.subtitles.len());
            if !j.preview_clip && !j.comparison {
                a.tracks=crate::track_audit::compare(&paths.ffprobe_exe(),input,&info).await?;
            }
        }
        a.audio = info.audio.len();
        a.subtitles = info.subtitles.len();
        let dur = info.duration_ms.unwrap_or(0) as f64 / 1000.;
        let Some(input)=source.as_ref() else{return Ok(a)};
        let count = ((dur/45.).ceil() as usize).clamp(16,48);
        a.sample_target=count;
        for i in 0..count {
            let t = (dur - 0.6).max(0.) * (i as f64 + 0.5) / count as f64;
            let (s, remaining) = crate::commands::source_time(&j.settings, input, t);
            if remaining < 0.6 {
                continue;
            }
            if let (Some(x), Some(y)) = tokio::join!(
                lab::read(&ff, Path::new(&j.input), s),
                lab::read(&ff, output, t)
            ) {
                a.samples += 1;
                for (flag, label) in [
                    (x.thin_lines && !y.thin_lines && y.edges < x.edges * 0.65, "lines"),
                    (y.unstable_pct > x.unstable_pct + 3., "unstable"),
                    (y.flicker > x.flicker + 3., "flicker"),
                    (y.edges > x.edges * 1.8 + 1., "edges"),
                    ((y.luma - x.luma).abs() > 16., "light"),
                    (y.chroma.iter().zip(x.chroma).any(|(a,b)|(a-b).abs()>10.), "color"),
                    (y.noise > x.noise + 2., "noise"),
                ] {
                    if flag {
                        a.alerts.push((t, s, label.into()))
                    }
                }
            }
        }
        Ok(a)
    };
    tokio::select!{r=check=>r,_=cancel.changed()=>Err("Cancelled".into())}
}

#[tauri::command]
pub async fn capture_result(
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    id: String,
    sec: f64,
    path: String,
) -> Result<(), String> {
    let j = done(&queue, &id)?;
    if !Path::new(&path).is_absolute() || !path.to_lowercase().ends_with(".png") || !sec.is_finite() || sec < 0. {
        return Err("Expected PNG".into());
    }
    let res = proc::command(&paths.ffmpeg_exe())
        .args([
            "-nostdin",
            "-v",
            "error",
            "-n",
            "-ss",
            &format!("{sec:.4}"),
            "-i",
            &j.output,
            "-frames:v",
            "1",
            "-update",
            "1",
            "-abort_on",
            "empty_output",
            &path,
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status.success() {
        return Err(String::from_utf8_lossy(&res.stderr).into_owned());
    }
    Ok(())
}

#[tauri::command]
pub async fn screen_result(
    app: tauri::AppHandle,
    paths: State<'_, PortablePaths>,
    queue: State<'_, Queue>,
    ids: Vec<String>,
    sec: f64,
    display: String,
) -> Result<(), String> {
    if !matches!(ids.len(), 1 | 4) || !sec.is_finite() || sec < 0. {
        return Err("Expected one or four videos".into());
    }
    let files = ids
        .iter()
        .map(|id| done(&queue, id).map(|j| j.output))
        .collect::<Result<Vec<_>, _>>()?;
    let cfg = crate::settings::load(&paths);
    let mpv =
        crate::wave5::find_mpv_executable(&paths, &cfg.mpv_path).ok_or("mpv.exe → Settings")?;
    let mut cmd = proc::command(&mpv);
    cmd.args([
        "--no-config",
        "--vo=gpu-next",
        "--hwdec=auto-safe",
        "--osc=yes",
        "--input-default-bindings=yes",
    ])
    .arg(format!("--start={sec:.3}"));
    if files.len() == 4 {
        for f in &files[1..] {
            cmd.arg(format!("--external-file={f}"));
        }
        cmd.arg("--lavfi-complex=[vid1]scale=640:360[a];[vid2]scale=640:360[b];[vid3]scale=640:360[c];[vid4]scale=640:360[d];[a][b][c][d]xstack=inputs=4:layout=0_0|640_0|0_360|640_360:shortest=1[vo]");
    }
    if display == "second" {
        cmd.args(["--screen=1", "--fs-screen=1", "--fullscreen"]);
    }
    let window = if display == "studio" {
        let w = tauri::window::WindowBuilder::new(&app, "screening")
            .title("Studio · Cinema")
            .inner_size(1152., 648.)
            .build()
            .map_err(|e| e.to_string())?;
        cmd.arg(format!(
            "--wid={}",
            w.hwnd().map_err(|e| e.to_string())?.0 as usize
        ));
        Some(w)
    } else {
        None
    };
    let mut child = match cmd.arg("--").arg(&files[0]).spawn() {
        Ok(c) => c,
        Err(e) => {
            if let Some(w) = window {
                let _ = w.close();
            }
            return Err(e.to_string());
        }
    };
    tauri::async_runtime::spawn(async move {
        if let Some(w) = window {
            let (tx, mut rx) = tokio::sync::oneshot::channel();
            let tx = std::sync::Mutex::new(Some(tx));
            w.on_window_event(move |e| {
                if matches!(e, tauri::WindowEvent::Destroyed) {
                    if let Some(t) = tx.lock().unwrap().take() {
                        let _ = t.send(());
                    }
                }
            });
            tokio::select! {_=child.wait()=>{let _=w.close();},_=&mut rx=>{let _=child.kill().await;}}
        } else {
            let _ = child.wait().await;
        }
    });
    Ok(())
}
#[tokio::test]
async fn episode_fixture() {
    let Ok(path) = std::env::var("STUDIO_EPISODE") else {
        return;
    };
    let ff = std::path::PathBuf::from(std::env::var("STUDIO_FF").unwrap());
    let path = Path::new(&path);
    let rows = map(&ff, path, 1440., &std::env::temp_dir(), &AtomicBool::new(false)).await.unwrap();
    let result = decode(&ff, path, 24000. / 1001., 1, true).await.unwrap();
    println!("faces {}",rows.iter().map(|r|r.faces.len()).sum::<usize>());
    println!("director {} {result:?}", rows.len());
    assert!(
        rows.len() >= 48
            && result.frames == 34525
            && result.audio_offset.is_some()
            // S01E01 fixture loops at 23:24. ffprobe PTS 1403.944 → 1404.011.
            && result.gaps.len() == 1 && (result.gaps[0]-1404.011).abs()<0.001
    );
}

#[tauri::command]
pub async fn project_art(file: String, banner: bool) -> Option<String> {
    use base64::Engine;
    use tokio::io::AsyncReadExt;
    let src = Path::new(&file);
    if !src.is_file() {
        return None;
    }
    let stem = if banner { "fanart" } else { "poster" };
    for ext in ["jpg", "png"] {
        let path = src.parent()?.join(format!("{stem}.{ext}"));
        if !tokio::fs::symlink_metadata(&path)
            .await
            .ok()
            .is_some_and(|m| m.is_file() && m.len() <= 4194304)
        {
            continue;
        }
        let mut data = Vec::new();
        tokio::fs::File::open(path)
            .await
            .ok()?
            .take(4194304)
            .read_to_end(&mut data)
            .await
            .ok()?;
        let mime = if data.starts_with(&[255, 216, 255]) {
            "jpeg"
        } else if data.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]) {
            "png"
        } else {
            continue;
        };
        return Some(format!(
            "data:image/{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(data)
        ));
    }
    None
}

#[cfg(test)]
#[tokio::test]
#[ignore = "requires FFmpeg and the episode fixture"]
async fn audit_all_audio_tracks() {
    let ff=std::path::PathBuf::from(std::env::var_os("STUDIO_FF").unwrap());
    let src=std::env::var_os("STUDIO_EPISODE").unwrap();
    let dst=std::env::temp_dir().join(format!("audit-{}.mkv",uuid::Uuid::new_v4()));
    let output=proc::command(&ff).args(["-nostdin","-v","error","-i"]).arg(src)
        .args(["-t","2","-map","0:v:0","-map","0:a:0","-map","0:a:0","-c","copy"])
        .arg(&dst).output().await.unwrap();
    assert!(output.status.success(), "{}",String::from_utf8_lossy(&output.stderr));
    let ok=decode(&ff,&dst,24.,2,false).await.unwrap();
    let missing=decode(&ff,&dst,24.,3,false).await.unwrap_err();
    std::fs::remove_file(dst).unwrap();
    assert_eq!(ok.audio,2);
    assert!(missing.contains("#3"));
}

#[tokio::test]
#[ignore = "requires FFmpeg and a local video of at least 25 seconds"]
async fn episode_map_across_batches() {
    let ff = std::path::PathBuf::from(std::env::var_os("STUDIO_FF").unwrap());
    let src = std::env::var_os("STUDIO_RENDER_PROBE_VIDEO").unwrap();
    let dir = std::env::temp_dir().join(format!("aus-map-{}",uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).unwrap();
    let _scratch = crate::render_probe::Scratch(dir.clone());
    let video = dir.join("Эпизод.mkv");
    let status = proc::command(&ff).args(["-nostdin","-v","error","-stream_loop","9","-i"])
        .arg(src).args(["-map","0:V:0","-t","250","-c","copy"]).arg(&video).status().await.unwrap();
    assert!(status.success());
    let cancel = AtomicBool::new(false);
    let rows = map(&ff,&video,250.,&dir,&cancel).await.unwrap();
    assert!(rows.len()>lab::BATCH && rows.windows(2).all(|p| p[0].sec < p[1].sec));
    println!("{} samples, {} FFmpeg processes including cut detection",rows.len(),1+rows.len().div_ceil(lab::BATCH));
    let times = [0.25, 30., 60., 90., 120., 150., 180., 210.];
    let (result,_) = tokio::join!(lab::read_batch(&ff,&video,&times,&dir,&cancel), async {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        cancel.store(true,std::sync::atomic::Ordering::SeqCst);
    });
    assert_eq!(result.unwrap_err(),"cancelled");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(),1);
}
