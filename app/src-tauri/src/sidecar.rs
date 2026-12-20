//! Episode number extraction and media-server artwork/NFO export.

use std::path::Path;

/// Extracts `(season, episode)` from typical anime release filenames:
/// - `Show - S02E05 ...` -> `Some((2, 5))`
/// - `[SubsPlease] Frieren - 03 (1080p)` -> `Some((1, 3))`
/// - `Show [07] [BD 1080p]` -> `Some((1, 7))`
/// - `Episode 12` / `Ep.12` / `Серия 12` -> `Some((1, 12))`
pub fn parse_season_episode(stem: &str) -> Option<(u32, u32)> {
    let low = stem.to_lowercase();
    let bytes = low.as_bytes();

    // 1. Explicit SxxEyy (e.g. s01e03, s2e12)
    for i in 0..bytes.len() {
        if bytes[i] == b's' && (i == 0 || !bytes[i - 1].is_ascii_alphanumeric()) {
            let s_digits: String = low[i + 1..]
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if (1..=2).contains(&s_digits.len()) {
                let after_s = &low[i + 1 + s_digits.len()..];
                if let Some(rest_e) = after_s.strip_prefix('e') {
                    let e_digits: String = rest_e.chars().take_while(|c| c.is_ascii_digit()).collect();
                    if (1..=4).contains(&e_digits.len()) {
                        let next_ch = rest_e[e_digits.len()..].chars().next();
                        if !next_ch.is_some_and(|c| c.is_ascii_alphanumeric()) {
                            if let (Ok(s_num), Ok(e_num)) = (s_digits.parse::<u32>(), e_digits.parse::<u32>()) {
                                return Some((s_num.max(1), e_num));
                            }
                        }
                    }
                }
            }
        }
    }

    // 2. " - 03 " / " - 03v2" / " - 03 [" pattern (standard fansub / SubsPlease / Erai-raws)
    if let Some(pos) = low.find(" - ") {
        let after = low[pos + 3..].trim_start();
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if (1..=4).contains(&digits.len()) {
            let tail = &after[digits.len()..];
            let valid_tail = tail.is_empty()
                || tail.starts_with(' ')
                || tail.starts_with('[')
                || tail.starts_with('(')
                || tail.starts_with('.')
                || tail.starts_with('_')
                || (tail.starts_with('v') && tail[1..].chars().next().is_some_and(|c| c.is_ascii_digit()));
            if valid_tail {
                if let Ok(ep) = digits.parse::<u32>() {
                    if ep <= 1999 {
                        return Some((1, ep));
                    }
                }
            }
        }
    }

    // 3. Explicit "ep 03", "ep.03", "episode 03", "серия 03"
    for marker in ["episode ", "ep.", "ep ", "серия "] {
        if let Some(pos) = low.find(marker) {
            let after = low[pos + marker.len()..].trim_start();
            let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
            if (1..=4).contains(&digits.len()) {
                if let Ok(ep) = digits.parse::<u32>() {
                    return Some((1, ep));
                }
            }
        }
    }

    // 4. Bracketed "[03]" (excluding resolutions/hashes like [1080p], [720p], [264], [265], [10bit])
    let mut rest = low.as_str();
    while let Some(open) = rest.find('[') {
        let inside_start = &rest[open + 1..];
        if let Some(close) = inside_start.find(']') {
            let token = inside_start[..close].trim();
            if (1..=3).contains(&token.len()) && token.chars().all(|c| c.is_ascii_digit()) {
                if let Ok(ep) = token.parse::<u32>() {
                    if !matches!(ep, 264 | 265 | 480 | 576 | 720) {
                        return Some((1, ep));
                    }
                }
            }
            rest = &inside_start[close + 1..];
        } else {
            break;
        }
    }

    None
}

pub fn format_s00e00(se: Option<(u32, u32)>) -> String {
    match se {
        Some((s, e)) => format!("S{s:02}E{e:02}"),
        None => "S01E01".into(),
    }
}

/// Copies or generates Jellyfin / Plex / Kodi companion metadata (`.nfo`, `poster.jpg`,
/// `fanart.jpg`, `folder.jpg`, `<stem>-thumb.jpg`) next to `target_out` when `media_server_ready` is enabled.
pub fn copy_media_server_assets_with_ffmpeg(
    source_video: &Path,
    target_out: &Path,
    ffmpeg: Option<&Path>,
) {
    let (Some(src_dir), Some(dst_dir)) = (source_video.parent(), target_out.parent()) else {
        return;
    };
    let src_stem = source_video.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let dst_stem = target_out.file_stem().and_then(|s| s.to_str()).unwrap_or("");
    if dst_stem.is_empty() {
        return;
    }

    // Episode-specific .nfo and -thumb (also works when src_dir == dst_dir if stem changed!)
    if src_dir != dst_dir || src_stem != dst_stem {
        for suffix in [".nfo", "-thumb.jpg", "-thumb.png"] {
            let cand = src_dir.join(format!("{src_stem}{suffix}"));
            if cand.is_file() {
                let dst = dst_dir.join(format!("{dst_stem}{suffix}"));
                if !dst.exists() {
                    let _ = std::fs::copy(&cand, &dst);
                }
            }
        }
    }

    // Season / show artwork when outputting to a different folder
    if src_dir != dst_dir {
        for artwork in [
            "tvshow.nfo",
            "season.nfo",
            "poster.jpg",
            "poster.png",
            "fanart.jpg",
            "fanart.png",
            "folder.jpg",
            "cover.jpg",
            "cover.png",
        ] {
            let cand = src_dir.join(artwork);
            if cand.is_file() {
                let dst = dst_dir.join(artwork);
                if !dst.exists() {
                    let _ = std::fs::copy(&cand, &dst);
                }
            }
        }
    }

    // Auto-generate minimal Kodi/Jellyfin `.nfo` and `-thumb.jpg` for video episodes if missing
    if !crate::probe::is_image_path(target_out) {
        let dst_nfo = dst_dir.join(format!("{dst_stem}.nfo"));
        if !dst_nfo.exists() {
            let (season, episode) = parse_season_episode(src_stem)
                .or_else(|| parse_season_episode(dst_stem))
                .unwrap_or((1, 1));
            let xml_title = dst_stem
                .replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;");
            let nfo = format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n\
                 <episodedetails>\n  \
                   <title>{xml_title}</title>\n  \
                   <season>{season}</season>\n  \
                   <episode>{episode}</episode>\n\
                 </episodedetails>\n"
            );
            let _ = crate::portable::atomic_write(&dst_nfo, nfo.as_bytes());
        }

        let dst_thumb_jpg = dst_dir.join(format!("{dst_stem}-thumb.jpg"));
        let dst_thumb_png = dst_dir.join(format!("{dst_stem}-thumb.png"));
        if !dst_thumb_jpg.exists() && !dst_thumb_png.exists() {
            if let Some(ff) = ffmpeg.filter(|p| p.is_file()) {
                if let Ok(jpg) = crate::preview::extract_ffmpeg_jpeg(ff, target_out, 12.0, 960, true) {
                    let _ = crate::portable::atomic_write(&dst_thumb_jpg, &jpg);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_anime_episode_numbers_accurately() {
        assert_eq!(parse_season_episode("[SubsPlease] Sousou no Frieren - 03 (1080p) [ABCD1234]"), Some((1, 3)));
        assert_eq!(parse_season_episode("Kusuriya.no.Hitorigoto.S02E14.1080p.WEB-DL"), Some((2, 14)));
        assert_eq!(parse_season_episode("[BD] Evangelion [07] [1080p HEVC 10bit]"), Some((1, 7)));
        assert_eq!(parse_season_episode("Frieren - Серия 12 [AniLibria]"), Some((1, 12)));
        assert_eq!(format_s00e00(Some((2, 5))), "S02E05");
    }
}
