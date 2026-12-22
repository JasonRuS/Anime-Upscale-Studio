//! Feature #47: Studio Analytics & GPU Speedbook (`data/settings/analytics.json`)
//! Feature #32: Telegram Bot (`sendPhoto`) & Discord Webhook completion notifications with 4K frame preview.

use crate::portable::{atomic_write, PortablePaths};
use crate::settings::AppSettings;
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SpeedbookEntry {
    pub gpu_name: String,
    pub backend: String,
    pub model_label: String,
    pub encoder: String,
    pub min_fps: f64,
    pub max_fps: f64,
    pub res_label: String,
    pub rife_active: bool,
    pub avg_fps: f64,
    pub samples: u32,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct StudioAnalytics {
    pub total_jobs_completed: u64,
    pub total_frames_processed: u64,
    pub total_reused_frames: u64,
    pub total_media_seconds: f64,
    pub total_render_seconds: f64,
    pub total_output_bytes: u64,
    pub speedbook: Vec<SpeedbookEntry>,
}

pub fn analytics_file(paths: &PortablePaths) -> std::path::PathBuf {
    paths.settings_dir.join("analytics.json")
}

pub fn load(paths: &PortablePaths) -> StudioAnalytics {
    std::fs::read_to_string(analytics_file(paths))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(paths: &PortablePaths, data: &StudioAnalytics) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(data).map_err(|e| e.to_string())?;
    atomic_write(&analytics_file(paths), &json)
}

pub fn reset(paths: &PortablePaths) -> Result<StudioAnalytics, String> {
    let empty = StudioAnalytics::default();
    save(paths, &empty)?;
    Ok(empty)
}

#[allow(clippy::too_many_arguments)]
pub fn record_completed_job(
    paths: &PortablePaths,
    gpu_name: &str,
    backend: &str,
    model_label: &str,
    encoder: &str,
    src_h: i64,
    out_h: i64,
    rife_active: bool,
    frames: u64,
    reused_frames: u64,
    media_sec: f64,
    elapsed_sec: f64,
    output_bytes: u64,
) -> StudioAnalytics {
    let mut stats = load(paths);
    stats.total_jobs_completed += 1;
    stats.total_frames_processed += frames;
    stats.total_reused_frames += reused_frames;
    stats.total_media_seconds += media_sec.max(0.0);
    stats.total_render_seconds += elapsed_sec.max(0.0);
    stats.total_output_bytes += output_bytes;

    if frames >= 24 && elapsed_sec >= 1.5 && src_h > 0 && out_h > 0 {
        let fps = (frames as f64 / elapsed_sec).clamp(0.1, 2000.0);
        let res_label = format!("{}p → {}p", src_h, out_h);
        let now = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string();
        if let Some(existing) = stats.speedbook.iter_mut().find(|e| {
            e.gpu_name.eq_ignore_ascii_case(gpu_name)
                && e.backend.eq_ignore_ascii_case(backend)
                && e.model_label.eq_ignore_ascii_case(model_label)
                && e.encoder == encoder
                && e.res_label == res_label
                && e.rife_active == rife_active
        }) {
            existing.min_fps = existing.min_fps.min(fps);
            existing.max_fps = existing.max_fps.max(fps);
            existing.avg_fps = existing.avg_fps * 0.65 + fps * 0.35;
            existing.samples += 1;
            existing.updated_at = now;
        } else {
            stats.speedbook.insert(
                0,
                SpeedbookEntry {
                    gpu_name: gpu_name.to_string(),
                    backend: backend.to_string(),
                    model_label: model_label.to_string(),
                    encoder: encoder.into(), min_fps: fps, max_fps: fps,
                    res_label,
                    rife_active,
                    avg_fps: fps,
                    samples: 1,
                    updated_at: now,
                },
            );
            if stats.speedbook.len() > 48 {
                stats.speedbook.truncate(48);
            }
        }
    }

    let _ = save(paths, &stats);
    stats
}

// ── RFC 7578 Multipart Helper for Telegram & Discord Webhooks ──

fn build_multipart(fields: &[(&str, &str)], file_field: Option<(&str, &str, &str, &[u8])>) -> (String, Vec<u8>) {
    let boundary = format!("----AusStudioBoundary{}", uuid::Uuid::new_v4().simple());
    let mut body: Vec<u8> = Vec::new();
    for (name, val) in fields {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!("Content-Disposition: form-data; name=\"{name}\"\r\n\r\n").as_bytes(),
        );
        body.extend_from_slice(val.as_bytes());
        body.extend_from_slice(b"\r\n");
    }
    if let Some((field_name, filename, mime, bytes)) = file_field {
        body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
        body.extend_from_slice(
            format!(
                "Content-Disposition: form-data; name=\"{field_name}\"; filename=\"{filename}\"\r\nContent-Type: {mime}\r\n\r\n"
            )
            .as_bytes(),
        );
        body.extend_from_slice(bytes);
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

/// Sends batch completion summary (with an extracted JPEG frame from `last_output` if available)
/// to configured Telegram Bot and/or Discord Webhook endpoints.
pub async fn send_completion_webhooks(
    paths: &PortablePaths,
    cfg: &AppSettings,
    summary_text: &str,
    last_output: Option<&Path>,
    en: bool,
) -> Result<String, String> {
    let tg_ok = !cfg.telegram_bot_token.trim().is_empty() && !cfg.telegram_chat_id.trim().is_empty();
    let dc_ok = !cfg.discord_webhook_url.trim().is_empty();
    if !tg_ok && !dc_ok {
        return Err(if en {
            "Configure a Telegram Bot Token + Chat ID or a Discord Webhook URL first.".into()
        } else {
            "Сначала укажите токен и Chat ID Telegram-бота или URL вебхука Discord.".into()
        });
    }

    let jpeg_opt: Option<Vec<u8>> = if let Some(out_p) = last_output.filter(|p| p.is_file()) {
        let ff = paths.ffmpeg_exe();
        let fp = paths.ffprobe_exe();
        if ff.is_file() {
            let p_buf = out_p.to_path_buf();
            tokio::task::spawn_blocking(move || {
                let dur_s = crate::probe::probe(&fp, &p_buf, true)
                    .ok()
                    .and_then(|m| m.duration_ms)
                    .map(|d| (d as f64 / 1000.0) * 0.35)
                    .unwrap_or(0.0);
                crate::preview::extract_ffmpeg_jpeg(&ff, &p_buf, dur_s, 1920, true).ok()
            })
            .await
            .ok()
            .flatten()
        } else {
            None
        }
    } else {
        None
    };

    let client = reqwest::Client::builder()
        .user_agent(concat!("AnimeUpscaleStudio/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;

    let mut sent_targets = Vec::new();
    let mut errors = Vec::new();

    if tg_ok {
        let token = cfg.telegram_bot_token.trim();
        let chat_id = cfg.telegram_chat_id.trim();
        let res = if let Some(ref jpg) = jpeg_opt {
            let url = format!("https://api.telegram.org/bot{token}/sendPhoto");
            let (ct, body) = build_multipart(
                &[("chat_id", chat_id), ("caption", summary_text)],
                Some(("photo", "preview_4k.jpg", "image/jpeg", jpg)),
            );
            client.post(&url).header("Content-Type", ct).body(body).send().await
        } else {
            let url = format!("https://api.telegram.org/bot{token}/sendMessage");
            let (ct, body) = build_multipart(&[("chat_id", chat_id), ("text", summary_text)], None);
            client.post(&url).header("Content-Type", ct).body(body).send().await
        };
        match res {
            Ok(r) if r.status().is_success() => sent_targets.push("Telegram"),
            Ok(r) => errors.push(format!("Telegram HTTP {}", r.status().as_u16())),
            Err(e) => errors.push(format!("Telegram: {}", e.without_url())),
        }
    }

    if dc_ok {
        let wh_url = cfg.discord_webhook_url.trim();
        let payload_json = if jpeg_opt.is_some() {
            serde_json::json!({
                "username": "Anime Upscale Studio",
                "embeds": [{
                    "title": if en { "Anime Upscale Studio — Render Report" } else { "Anime Upscale Studio — Отчёт рендера" },
                    "description": summary_text,
                    "color": 16720970,
                    "image": { "url": "attachment://preview_4k.jpg" }
                }]
            })
            .to_string()
        } else {
            serde_json::json!({
                "username": "Anime Upscale Studio",
                "embeds": [{
                    "title": if en { "Anime Upscale Studio — Render Report" } else { "Anime Upscale Studio — Отчёт рендера" },
                    "description": summary_text,
                    "color": 16720970
                }]
            })
            .to_string()
        };
        let (ct, body) = build_multipart(
            &[("payload_json", &payload_json)],
            jpeg_opt
                .as_deref()
                .map(|jpg| ("files[0]", "preview_4k.jpg", "image/jpeg", jpg)),
        );
        match client.post(wh_url).header("Content-Type", ct).body(body).send().await {
            Ok(r) if r.status().is_success() => sent_targets.push("Discord"),
            Ok(r) => errors.push(format!("Discord HTTP {}", r.status().as_u16())),
            Err(e) => errors.push(format!("Discord: {}", e.without_url())),
        }
    }

    if sent_targets.is_empty() {
        Err(errors.join("; "))
    } else if errors.is_empty() {
        Ok(if en {
            format!("Notification delivered to {}.", sent_targets.join(" & "))
        } else {
            format!("Уведомление отправлено: {}.", sent_targets.join(" и "))
        })
    } else {
        Ok(format!(
            "{} ({})",
            sent_targets.join(" & "),
            errors.join("; ")
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_speedbook_and_formats_multipart() {
        let tmp = std::env::temp_dir().join(format!("aus_analytics_{}", uuid::Uuid::new_v4()));
        let paths = PortablePaths {
            root: tmp.clone(),
            data: tmp.join("data"),
            components: tmp.join("data/components"),
            engine: tmp.join("data/components/engine"),
            vsdrba: tmp.join("data/components/vsdrba"),
            models: tmp.join("data/models"),
            rife_models: tmp.join("data/models/rife"),
            runtime: tmp.join("data/runtime"),
            cache: tmp.join("data/cache"),
            downloads: tmp.join("data/downloads"),
            settings_dir: tmp.join("data/settings"),
            queue_dir: tmp.join("data/queue"),
            logs: tmp.join("data/logs"),
            previews: tmp.join("data/previews"),
            temp: tmp.join("data/temp"),
            webview: tmp.join("data/webview"),
            error: None,
        };
        std::fs::create_dir_all(&paths.settings_dir).unwrap();

        let st = record_completed_job(
            &paths,
            "RTX 4070",
            "TensorRT",
            "HD V3.1 Balanced",
            "libx265",
            1080,
            2160,
            false,
            2400,
            600,
            100.0,
            50.0,
            150_000_000,
        );
        assert_eq!(st.total_jobs_completed, 1);
        assert_eq!(st.speedbook.len(), 1);
        assert!((st.speedbook[0].avg_fps - 48.0).abs() < 0.01);

        let (ct, body) = build_multipart(&[("chat_id", "123")], Some(("photo", "a.jpg", "image/jpeg", b"JPG")));
        assert!(ct.starts_with("multipart/form-data; boundary="));
        assert!(String::from_utf8_lossy(&body).contains("filename=\"a.jpg\""));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
