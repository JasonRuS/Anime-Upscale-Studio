use serde_json::Value;
use std::collections::BTreeMap;
use std::path::Path;
use tokio::io::AsyncReadExt;
#[derive(serde::Serialize, Debug, Clone, Default)]
pub struct Episode {
    title: String,
    season: Option<u32>,
    number: Option<u32>,
    played: Option<bool>,
}
fn text<'a>(xml: &'a str, key: &str) -> Option<&'a str> {
    let v = xml
        .split_once(&format!("<{key}>"))?
        .1
        .split_once(&format!("</{key}>"))?
        .0
        .trim();
    (!v.contains('<') && !v.is_empty()).then_some(v)
}
#[tauri::command]
pub async fn episode_details(files: Vec<String>) -> BTreeMap<String, Episode> {
    let mut data = BTreeMap::new();
    for file in files.into_iter().take(2000) {
        let path = Path::new(&file);
        let Some(stem) = path.file_stem().and_then(|v| v.to_str()) else {
            continue;
        };
        let mut row = Episode::default();
        if let Some((season, number)) = crate::sidecar::parse_season_episode(stem) {
            row.season = Some(season);
            row.number = Some(number)
        }
        let nfo = path.with_extension("nfo");
        if tokio::fs::symlink_metadata(&nfo)
            .await
            .is_ok_and(|m| m.is_file() && m.len() < 262144)
        {
            if let Ok(f) = tokio::fs::File::open(nfo).await {
                let mut xml = String::new();
                if f.take(262144).read_to_string(&mut xml).await.is_ok() {
                    row.title = text(&xml, "title")
                        .unwrap_or("")
                        .replace("&lt;", "<").replace("&gt;", ">")
                        .replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
                        .chars()
                        .take(180)
                        .collect();
                    row.season = text(&xml, "season")
                        .and_then(|n| n.parse().ok())
                        .or(row.season);
                    row.number = text(&xml, "episode")
                        .and_then(|n| n.parse().ok())
                        .or(row.number);
                }
            }
        }
        data.insert(file, row);
    }
    data
}
fn episodes(root: &Value, plex: bool) -> Vec<(String, Episode)> {
    let mut rows = Vec::new();
    let list = if plex {
        &root["MediaContainer"]["Metadata"]
    } else {
        &root["Items"]
    };
    for item in list.as_array().into_iter().flatten() {
        let num = |key: &str| item[key].as_u64().and_then(|v| u32::try_from(v).ok());
        let row = Episode {
            title: item[if plex { "title" } else { "Name" }]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(180)
                .collect(),
            season: num(if plex {
                "parentIndex"
            } else {
                "ParentIndexNumber"
            }),
            number: num(if plex { "index" } else { "IndexNumber" }),
            played: if plex {
                Some(num("viewCount").unwrap_or(0) > 0)
            } else {
                item["UserData"]["Played"].as_bool()
            },
        };
        if plex {
            for media in item["Media"].as_array().into_iter().flatten() {
                for part in media["Part"].as_array().into_iter().flatten() {
                    if let Some(path) = part["file"].as_str() {
                        rows.push((path.to_owned(), row.clone()))
                    }
                }
            }
        } else if let Some(path) = item["Path"].as_str() {
            rows.push((path.to_owned(), row))
        }
    }
    rows
}
#[tauri::command]
pub async fn local_catalog(
    plex: bool,
    port: u16,
    section: u32,
    key: String,
    refresh: bool,
) -> Result<Vec<(String, Episode)>, String> {
    if port == 0 || key.trim().is_empty() || key.len() > 2048 || plex && section == 0 {
        return Err("Invalid connection settings".into());
    }
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(12))
        .build()
        .map_err(|_| "HTTP client")?;
    let base = format!("http://127.0.0.1:{port}");
    let mut result = Vec::new();
    for start in (0..10000).step_by(250) {
        let endpoint=match (plex,refresh){
 (true,true)=>format!("/library/sections/{section}/refresh"),
 (true,false)=>format!("/library/sections/{section}/all?type=4&X-Plex-Container-Start={start}&X-Plex-Container-Size=250"),
 (false,true)=>"/Library/Refresh".into(),
 (false,false)=>format!("/Items?Recursive=true&IncludeItemTypes=Episode&Fields=Path&StartIndex={start}&Limit=250")
 };
        let url = base.clone() + &endpoint;
        let req = if refresh && !plex {
            client.post(url)
        } else {
            client.get(url)
        };
        let mut res = req
            .header("Accept", "application/json")
            .header(
                if plex { "X-Plex-Token" } else { "X-Emby-Token" },
                key.trim(),
            )
            .send()
            .await
            .map_err(|_| "Local connection failed")?;
        if !res.status().is_success() {
            return Err(format!("HTTP {}", res.status().as_u16()));
        }
        if refresh {
            return Ok(vec![]);
        }
        let mut buf = Vec::new();
        while let Some(chunk) = res.chunk().await.map_err(|_| "Response interrupted")? {
            if buf.len() + chunk.len() > 8 * 1024 * 1024 {
                return Err("Response too large".into());
            }
            buf.extend_from_slice(&chunk)
        }
        let json: Value = serde_json::from_slice(&buf).map_err(|_| "Invalid response")?;
        let list = if plex {
            &json["MediaContainer"]["Metadata"]
        } else {
            &json["Items"]
        };
        let count = list.as_array().map_or(0, Vec::len);
        result.extend(episodes(&json, plex));
        if count < 250 {
            break;
        }
    }
    Ok(result)
}
#[test]
fn catalog_formats() {
    let p = serde_json::json!({"MediaContainer":{"Metadata":[{"title":"Test","parentIndex":2,"index":4,"viewCount":1,"Media":[{"Part":[{"file":"ep.mkv"}]}]}]}});
    let j = serde_json::json!({"Items":[{"Name":"Test","ParentIndexNumber":2,"IndexNumber":4,"Path":"ep.mkv"}]});
    for rows in [episodes(&p, true), episodes(&j, false)] {
        assert_eq!(rows[0].0, "ep.mkv");
        assert_eq!(rows[0].1.season, Some(2));
        assert_eq!(rows[0].1.number, Some(4))
    }
    assert_eq!(text("<title>Series</title>", "title"), Some("Series"));
}

#[cfg(test)]
mod tests;
