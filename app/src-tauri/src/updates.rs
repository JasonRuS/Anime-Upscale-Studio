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
        newer: v > semver::Version::parse(CURRENT).unwrap(),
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

#[tauri::command]
pub async fn studio_release() -> Result<Release, String> {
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
    data["prerelease"] = true.into();
    assert!(parse(&data).is_err());
    data["prerelease"] = false.into();
    data["assets"][0]["digest"] = "sha256:abc".into();
    assert!(parse(&data).is_err());
}
