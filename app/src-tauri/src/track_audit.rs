use crate::{probe::MediaInfo, proc};
use sha2::{Digest, Sha256};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, BufReader};
#[derive(Default)]
struct Stream {
    digest: Sha256,
    count: u64,
    start: Option<f64>,
    end: Option<f64>,
    times: Vec<i64>,
}
#[derive(serde::Serialize, Debug)]
pub struct TrackCheck {
    kind: String,
    number: usize,
    packets: u64,
    original: u64,
    identical: Option<bool>,
    shift_ms: Option<i64>,
    end_ms: Option<i64>,
    max_drift_ms: Option<i64>,
}
fn field<'a>(line: &'a str, k: &str) -> Option<&'a str> {
    line.split('|').find_map(|s| s.strip_prefix(k))
}
async fn packets(
    fp: &Path,
    file: &Path,
    kind: &str,
) -> Result<std::collections::BTreeMap<u32, Stream>, String> {
    let mut child = proc::command(fp)
        .args([
            "-v",
            "error",
            "-select_streams",
            kind,
            "-show_packets",
            "-show_data_hash",
            "sha256",
            "-show_entries",
            "packet=stream_index,pts_time,duration_time,data_hash",
            "-of",
            "compact=p=0",
        ])
        .arg(file)
        .kill_on_drop(true)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut streams = std::collections::BTreeMap::<u32, Stream>::new();
    while let Some(line) = lines.next_line().await.map_err(|e| e.to_string())? {
        let Some(idx) = field(&line, "stream_index=").and_then(|s| s.parse().ok()) else {
            continue;
        };
        let stream = streams.entry(idx).or_default();
        let hash = field(&line, "data_hash=SHA256:").ok_or("Missing packet hash")?;
        stream.digest.update(hash.as_bytes());
        stream.count += 1;
        if let Some(t) = field(&line, "pts_time=").and_then(|s| s.parse::<f64>().ok()) {
            stream.start.get_or_insert(t);
            let d = field(&line, "duration_time=")
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.);
            stream.end = Some(t + d);
            if stream.times.len() < 1_000_000 {
                stream.times.push((t * 1000.).round() as i64)
            }
        }
    }
    if !child.wait().await.map_err(|e| e.to_string())?.success() {
        return Err("ffprobe: packet audit failed".into());
    }
    Ok(streams)
}
pub async fn compare(
    fp: &Path,
    src: &MediaInfo,
    out: &MediaInfo,
) -> Result<Vec<TrackCheck>, String> {
    let mut rows = Vec::new();
    for (kind, before, after) in [
        ("a", &src.audio, &out.audio),
        ("s", &src.subtitles, &out.subtitles),
    ] {
        if before.is_empty() && after.is_empty() {
            continue;
        }
        let (mut input, mut output) = tokio::try_join!(
            packets(fp, Path::new(&src.path), kind),
            packets(fp, Path::new(&out.path), kind)
        )?;
        for i in 0..before.len().max(after.len()) {
            let b = before.get(i);
            let a = after.get(i);
            let x = b.and_then(|t| input.remove(&t.index)).unwrap_or_default();
            let y = a.and_then(|t| output.remove(&t.index)).unwrap_or_default();
            let identical = b
                .zip(a)
                .filter(|(l, r)| l.codec == r.codec && x.count > 0 && y.count > 0)
                .map(|_| x.digest.finalize() == y.digest.finalize());
            let delta = |l: Option<f64>, r: Option<f64>| {
                l.zip(r).map(|(p, q)| ((q - p) * 1000.).round() as i64)
            };
            let max_drift_ms = if x.times.len() == y.times.len()
                && x.count == x.times.len() as u64
                && x.count == y.count
            {
                x.times
                    .iter()
                    .zip(&y.times)
                    .map(|(p, q)| (p - q).abs())
                    .max()
            } else {
                None
            };
            rows.push(TrackCheck {
                kind: kind.into(),
                number: i + 1,
                packets: y.count,
                original: x.count,
                identical,
                shift_ms: delta(x.start, y.start),
                end_ms: delta(x.end, y.end),
                max_drift_ms,
            });
        }
    }
    Ok(rows)
}
#[tokio::test]
async fn real_tracks() {
    let (Ok(src), Ok(out), Ok(ff)) = (
        std::env::var("STUDIO_EPISODE"),
        std::env::var("STUDIO_OUTPUT"),
        std::env::var("STUDIO_FF"),
    ) else {
        return;
    };
    let fp = Path::new(&ff).with_file_name("ffprobe.exe");
    let probe = |s: &str| crate::probe::probe(&fp, Path::new(s), true).unwrap();
    let rows = compare(&fp, &probe(&src), &probe(&out)).await.unwrap();
    println!("track checks {rows:?}");
    assert_eq!(rows.len(), 3);
    assert!(rows
        .iter()
        .all(|r| r.identical == Some(true) && r.max_drift_ms.is_some_and(|x| x <= 2)));
}
