//! Portable Studio updates. Only accept the exact GitHub release asset.
//! No URLs from the webview, no replacement of the running executable.
use crate::portable::PortablePaths;
use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use std::{path::PathBuf, time::Duration};
use tokio::io::AsyncWriteExt;

const OWNER: &str = "JasonRuS/Anime-Upscale-Studio";
const CURRENT: &str = env!("CARGO_PKG_VERSION");
#[derive(serde::Serialize, Debug)]
pub struct Release {
    current: &'static str,
    version: String,
    newer: bool,
    size: u64,
    digest: String,
}

fn parse(data: &serde_json::Value) -> Result<Release, String> {
    if data["draft"] != false || data["prerelease"] != false {
        return Err("Not a stable release".into());
    }
    let tag = data["tag_name"]
        .as_str()
        .and_then(|s| s.strip_prefix('v'))
        .ok_or("Invalid tag")?;
    let v = semver::Version::parse(tag).map_err(|e| e.to_string())?;
    if !v.pre.is_empty() || !v.build.is_empty() {
        return Err("Invalid stable version".into());
    }
    let name = format!("AnimeUpscaleStudio-v{tag}.exe");
    let asset = data["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"] == name))
        .ok_or("No Studio EXE")?;
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .ok_or("Missing SHA-256")?;
    let size = asset["size"].as_u64().unwrap_or_default();
    if digest.len() != 64
        || !digest.bytes().all(|b| b.is_ascii_hexdigit())
        || !(1_000_000..=128_000_000).contains(&size)
    {
        return Err("Invalid release metadata".into());
    }
    Ok(Release {
        current: CURRENT,
        version: tag.into(),
        // Do not offer a cached release from the retired numbering series.
        newer: !matches!(tag, "4.2.0" | "4.3.0" | "4.4.0")
            && v > semver::Version::parse(CURRENT).unwrap(),
        size,
        digest: digest.to_ascii_lowercase(),
    })
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent("AnimeUpscaleStudio")
        .https_only(true)
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())
}

fn manifest_entry(text: &str) -> Result<(&str, &str), String> {
    let mut entries = text.lines().filter_map(|line| {
        let (hash, name) = line.split_once("  ")?;
        let version = name.strip_prefix("AnimeUpscaleStudio-v")?.strip_suffix(".exe")?;
        Some((version, hash))
    });
    let (version, hash) = entries.next().ok_or("Missing Studio checksum")?;
    let v = semver::Version::parse(version).map_err(|e| e.to_string())?;
    if entries.next().is_some() || !v.pre.is_empty() || !v.build.is_empty()
        || hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid Studio checksum list".into());
    }
    Ok((version, hash))
}

// The public API can be rate-limited independently of GitHub Releases.
async fn from_checksums() -> Result<Release, String> {
    let http = client()?;
    let base = format!("https://github.com/{OWNER}/releases");
    let mut res = http.get(format!("{base}/latest/download/SHA256SUMS.txt"))
        .timeout(Duration::from_secs(20)).send().await.and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let mut data = Vec::new();
    while let Some(bytes) = res.chunk().await.map_err(|e| e.to_string())? {
        if data.len()+bytes.len()>16384 { return Err("Oversized checksums".into()); }
        data.extend_from_slice(&bytes);
    }
    let (tag, hash) = manifest_entry(std::str::from_utf8(&data).map_err(|e| e.to_string())?)?;
    let name = format!("AnimeUpscaleStudio-v{tag}.exe");
    let res = http.head(format!("{base}/download/v{tag}/{name}"))
        .timeout(Duration::from_secs(20)).send().await.and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let size = res.headers().get("content-length").and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok()).ok_or("Missing Studio size")?;
    parse(&serde_json::json!({"draft":false,"prerelease":false,"tag_name":format!("v{tag}"),
        "assets":[{"name":name,"size":size,"digest":format!("sha256:{hash}")}]}))
}

#[test]
fn checksums_require_one_stable_exe() {
    let line = format!("{}  AnimeUpscaleStudio-v4.2.0.exe", "F".repeat(64));
    assert_eq!(manifest_entry(&line).unwrap().0,"4.2.0");
    assert!(manifest_entry(&format!("{line}\n{line}")).is_err());
    assert!(manifest_entry(&line.replace("4.2.0","4.2.0-beta")).is_err());
    assert!(manifest_entry(&line.replace("4.2.0","../4.2.0")).is_err());
}

#[tokio::test]
#[ignore = "requires public Studio release"]
async fn public_release_manifest() {
    let release = from_checksums().await.unwrap();
    assert!(release.size>1_000_000);
}

#[tauri::command]
pub async fn studio_release() -> Result<Release, String> {
    match api_release().await {
        Ok(release) => Ok(release),
        Err(_) => from_checksums().await,
    }
}

async fn api_release() -> Result<Release, String> {
    let res = client()?
        .get(format!(
            "https://api.github.com/repos/{OWNER}/releases/latest"
        ))
        .timeout(Duration::from_secs(18))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?;
    let bytes = res.bytes().await.map_err(|e| e.to_string())?;
    parse(&serde_json::from_slice(&bytes).map_err(|e| e.to_string())?)
}

struct Part(PathBuf);
impl Drop for Part {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[tauri::command]
pub async fn download_studio(
    paths: tauri::State<'_, PortablePaths>,
    version: String,
    digest: String,
) -> Result<String, String> {
    let release = studio_release().await?;
    if !release.newer || version != release.version || digest != release.digest {
        return Err("Release changed. Check again.".into());
    }
    let name = format!("AnimeUpscaleStudio-v{version}.exe");
    let target = paths.root.join(&name);
    if target.exists() {
        if crate::components::sha256_file(&target)? == digest {
            return Ok(target.to_string_lossy().into_owned());
        }
        return Err("Existing file has a different hash".into());
    }
    let url = format!("https://github.com/{OWNER}/releases/download/v{version}/{name}");
    let mut stream = client()?
        .get(url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| e.to_string())?
        .bytes_stream();
    let part = Part(paths.root.join(format!("{}.part", uuid::Uuid::new_v4())));
    let mut out = tokio::fs::File::create_new(&part.0)
        .await
        .map_err(|e| e.to_string())?;
    let mut hash = Sha256::new();
    let mut count = 0u64;
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| e.to_string())?;
        count += bytes.len() as u64;
        if count > release.size {
            return Err("Download exceeds expected size".into());
        }
        hash.update(&bytes);
        out.write_all(&bytes).await.map_err(|e| e.to_string())?;
    }
    out.sync_all().await.map_err(|e| e.to_string())?;
    drop(out);
    if count != release.size || hex::encode(hash.finalize()) != digest {
        return Err("SHA-256 mismatch".into());
    }
    // Windows rename fails if the destination already exists.
    std::fs::rename(&part.0, &target).map_err(|e| e.to_string())?;
    Ok(target.to_string_lossy().into_owned())
}

#[test]
fn rejects_unverified_releases() {
    let mut data = serde_json::json!({"draft":false,"prerelease":false,"tag_name":"v99.1.0","assets":[{"name":"AnimeUpscaleStudio-v99.1.0.exe","size":18000000,"digest":format!("sha256:{}","a".repeat(64))}]});
    assert!(parse(&data).unwrap().newer);
    for old in ["4.2.0", "4.3.0", "4.4.0", CURRENT] {
        let mut stale = data.clone();
        stale["tag_name"] = format!("v{old}").into();
        stale["assets"][0]["name"] = format!("AnimeUpscaleStudio-v{old}.exe").into();
        assert!(!parse(&stale).unwrap().newer);
    }
    data["prerelease"] = true.into();
    assert!(parse(&data).is_err());
    data["prerelease"] = false.into();
    data["assets"][0]["digest"] = "sha256:abc".into();
    assert!(parse(&data).is_err());
}
