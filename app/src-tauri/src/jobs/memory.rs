//! A bounded rescue path for spatial 2x and 4x models. Never tile temporal processing.
use super::*;

struct Workspace(PathBuf);
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug)]
struct Tile {
    crop: String,
    trim: String,
    x: i64,
    y: i64,
}
fn layout(w: i64, h: i64, free_mib: u64, scale: i64) -> Vec<Tile> {
    // Reserve room for the halo on each edge. Keep boundaries chroma aligned.
    let side = (((free_mib as f64 / (512. * (scale * scale) as f64)).sqrt() * 10.).floor() as i64 * 64).clamp(384,if scale==4 {512} else {960});
    let mut tiles = Vec::new();
    for y in (0..h).step_by(side as usize) {
        for x in (0..w).step_by(side as usize) {
            let (left, top) = ((x - 48).max(0), (y - 48).max(0));
            let (right, bottom) = ((x + side + 48).min(w), (y + side + 48).min(h));
            let crop = format!("crop={}:{}:{left}:{top}", right - left, bottom - top);
            let trim = format!(
                "crop={}:{}:{}:{}",
                scale * side.min(w - x),
                scale * side.min(h - y),
                scale * (x - left),
                scale * (y - top)
            );
            tiles.push(Tile {
                crop,
                trim,
                x: x * scale,
                y: y * scale,
            });
        }
    }
    tiles
}

fn stack(tiles: &[Tile]) -> String {
    let mut graph = String::new();
    for (i, t) in tiles.iter().enumerate() {
        graph.push_str(&format!("[{i}:v]{}[t{i}];", t.trim));
    }
    for i in 0..tiles.len() {
        graph.push_str(&format!("[t{i}]"));
    }
    let coords = tiles
        .iter()
        .map(|t| format!("{}_{}", t.x, t.y))
        .collect::<Vec<_>>()
        .join("|");
    format!(
        "{graph}xstack=inputs={}:layout={coords}:shortest=1[out]",
        tiles.len()
    )
}

async fn ff(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    args: &[String],
    cancel: &AtomicBool,
) -> Result<(), String> {
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    let kill = Arc::new(KillJob::new().map_err(|e| e.to_string())?);
    let child = proc::command(&paths.ffmpeg_exe())
        .args(["-nostdin", "-v", "error", "-y", "-xerror"])
        .args(args)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    kill.assign(&child).map_err(|e| e.to_string())?;
    register_stage_pids(
        ctx.app,
        Some(ctx.id),
        kill.clone(),
        &child.id().into_iter().collect::<Vec<_>>(),
    );
    if cancel.load(Ordering::SeqCst) {
        kill.terminate();
    }
    let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
    if cancel.load(Ordering::SeqCst) {
        return Err("cancelled".into());
    }
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr)
            .chars()
            .take(640)
            .collect())
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn recover(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    media: &MediaInfo,
    plan: &Plan,
    settings: &RenderSettings,
    args: &[String],
    output: &Path,
    preview: &Path,
    cancel: &Arc<AtomicBool>,
    fps: (i64, i64),
    duration: i64,
    free_mib: u64,
    original: String,
    progress: (f64, f64),
) -> Result<(), String> {
    if settings.temporal.enabled || settings.rife.enabled || media.is_image || plan.chain.steps.len()!=1 {
        return Err(original);
    }
    let mut budget=free_mib;
    let mut reason=original;
    for attempt in 0..3 {
        let result=try_grid(ctx,paths,media,plan,settings,args,output,preview,cancel,fps,
            duration,budget,reason,progress).await;
        match result {
            Err(error) if attempt<2 && budget>512 && !cancel.load(Ordering::SeqCst)
                && crate::vsdrba::should_spool(&error) => {
                    let Some(v)=media.video.as_ref() else {return Err(error)};
                    let scale=plan.chain.model_w/v.width.max(1);
                    if !matches!(scale,2|4) || !(128..=8192).contains(&v.width)
                        || !(128..=8192).contains(&v.height){return Err(error);}
                    let next=(budget/2).min(if scale==4 {2500}else{3200});
                    let grid=layout(v.width,v.height,next,scale);
                    if grid.len()>32 || grid.first().map(|t|&t.crop)==layout(v.width,v.height,budget,scale).first().map(|t|&t.crop) {
                        return Err(error);
                    }
                    budget=next;
                    reason=error;
                    ctx.log("VRAM recovery: retrying with smaller blocks");
                }
            other=>return other,
        }
    }
    unreachable!()
}

#[allow(clippy::too_many_arguments)]
async fn try_grid(
    ctx: &Ctx<'_>,
    paths: &PortablePaths,
    media: &MediaInfo,
    plan: &Plan,
    settings: &RenderSettings,
    args: &[String],
    output: &Path,
    preview: &Path,
    cancel: &Arc<AtomicBool>,
    fps: (i64, i64),
    duration: i64,
    free_mib: u64,
    original: String,
    progress: (f64, f64),
) -> Result<(), String> {
    let Some(v) = media.video.as_ref() else {
        return Err(original);
    };
    let (w, h) = (v.width, v.height);
    let scale = plan.chain.model_w / w.max(1);
    if !matches!(scale,2|4) || !settings.upscale_enabled
        || settings.temporal.enabled
        || settings.rife.enabled
        || media.is_image
        || v.vfr
        || v.interlaced
        || engine::is_hdr_media(media)
        || !matches!(v.sar.as_deref(), None | Some("1:1") | Some("1/1"))
        || !(128..=8192).contains(&w)
        || !(128..=8192).contains(&h)
        || w % 2 != 0
        || h % 2 != 0
        || duration <= 0
        || plan.chain.steps.len() != 1
        || plan.chain.steps[0].pre_w != w
        || plan.chain.steps[0].pre_h != h
        || plan.chain.final_w != w * scale
        || plan.chain.final_h != h * scale
        || plan.chain.model_w != w * scale
        || plan.chain.model_h != h * scale
        || args.iter().any(|a| a.starts_with("--final-resize"))
    {
        return Err(original);
    }
    let tiles = layout(w, h, free_mib, scale);
    if !(2..=32).contains(&tiles.len()) {
        return Err(original);
    }
    let pixels = (w * h) as f64;
    let frames = duration as f64 / 1000.0 * fps.0 as f64 / fps.1.max(1) as f64;
    let required = (pixels * frames * 12.0 * (scale*scale) as f64) as u64;
    if proc::free_space(&paths.temp).unwrap_or(0) < required.saturating_add(2_000_000_000) {
        return Err(original);
    }
    let dir = paths.temp.join(format!("tiles-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
    let work = Workspace(dir);
    let mut invoke = args.to_vec();
    // Independent reuse decisions can splice different frames across tile edges.
    if !invoke.iter().any(|a| a == "--no-reuse-held-frames") {
        invoke.push("--no-reuse-held-frames".into());
    }
    let mut replace = |flag: &str, value: &str| -> Result<(), String> {
        let idx = invoke
            .iter()
            .position(|a| a == flag)
            .ok_or_else(|| original.clone())?;
        invoke[idx + 1] = value.into();
        Ok(())
    };
    let src = work.0.join("crop.mkv").to_string_lossy().into_owned();
    replace("--input", &src)?;
    replace("--vcodec", "ffv1")?;
    replace("--vquality", "-level 3 -slicecrc 1")?;
    replace("--decoder", "cpu")?;
    let input = args
        .windows(2)
        .find(|p| p[0] == "--input")
        .ok_or_else(|| original.clone())?[1]
        .clone();
    let out_idx = invoke
        .iter()
        .position(|a| a == "--output")
        .ok_or_else(|| original.clone())?
        + 1;
    let mut join = Vec::<String>::new();
    ctx.log(&format!(
        "VRAM recovery: {} tiles at {free_mib} MiB available",
        tiles.len()
    ));
    for (i, t) in tiles.iter().enumerate() {
        let label = if ctx.en {
            format!("Memory recovery: tile {}/{}", i + 1, tiles.len())
        } else {
            format!("Экономия памяти. Блок {} из {}", i + 1, tiles.len())
        };
        ctx.set("encode", &label, None, 0, 0, None, None);
        ff(
            ctx,
            paths,
            &[
                "-i".into(),
                input.clone(),
                "-map".into(),
                "0:v:0".into(),
                "-vf".into(),
                t.crop.clone(),
                "-c:v".into(),
                "ffv1".into(),
                "-fps_mode".into(),
                "passthrough".into(),
                src.clone(),
            ],
            cancel,
        )
        .await?;
        let dst = work
            .0
            .join(format!("part-{i}.mkv"))
            .to_string_lossy()
            .into_owned();
        invoke[out_idx] = dst.clone();
        let slice = progress.1 / tiles.len() as f64;
        run_aji_once(
            ctx,
            paths,
            &invoke,
            cancel,
            settings,
            preview,
            fps,
            duration,
            false,
            Some((progress.0 + i as f64 * slice, slice)),
            None,
        )
        .await?;
        join.extend(["-threads".into(), "1".into(), "-i".into(), dst]);
    }
    join.extend([
        "-filter_complex".into(),
        stack(&tiles),
        "-map".into(),
        "[out]".into(),
        "-c:v".into(),
        "ffv1".into(),
        "-fps_mode".into(),
        "passthrough".into(),
        output.to_string_lossy().into_owned(),
    ]);
    ff(ctx, paths, &join, cancel).await
}

#[test]
fn grid_has_even_overlapping_edges_and_exact_output() {
    let t = layout(1280, 720, 2048, 2);
    let large = layout(1920,1080,4096,4);
    assert_eq!(large.last().unwrap().x + 4*(1920%448),7680);
    assert_eq!(large.last().unwrap().y + 4*(1080%448),4320);
    assert_eq!(large.last().unwrap().trim,"crop=512:736:192:192");
    assert_eq!(t.len(), 4);
    assert_eq!(t[0].crop, "crop=688:688:0:0");
    assert_eq!(t[3].trim, "crop=1280:160:96:96");
    assert!(stack(&t).contains("layout=0_0|1280_0|0_1280|1280_1280"));
    assert!(layout(1920, 1080, 768, 2).len() > layout(1920, 1080, 4096, 2).len());
}
