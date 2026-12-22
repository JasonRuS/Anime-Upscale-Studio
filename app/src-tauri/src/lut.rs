//! Feature #30: 3D LUT (`.cube`) staging & built-in anime color grading profiles.

use crate::settings::MasteringSettings;
use sha2::{Digest, Sha256};
use std::path::Path;

pub fn has_active_color_grade(m: &MasteringSettings) -> bool {
    match m.color_profile.as_str() {
        "cel_warm" | "oled_crisp" | "pastel_soft" | "cinema_anime" => true,
        "custom_cube" => !m.lut_path.trim().is_empty() && Path::new(m.lut_path.trim()).is_file(),
        _ => false,
    }
}

/// Validates a `.cube` LUT file and returns an FFmpeg-safe escaped filter string
/// (`lut3d=file='...':interp=tetrahedral`) or built-in anime color grading filter.
pub fn mastering_color_vf(m: &MasteringSettings, temp_dir: &Path) -> Result<Option<String>, String> {
    match m.color_profile.as_str() {
        "" | "off" => Ok(None),
        "cel_warm" => {
            // Warm 90s cel-animation Kodak/Fuji film tone: gentle warm highlights, rich shadows
            Ok(Some(
                "colorbalance=rs=0.025:gs=0.005:bs=-0.03:rh=0.035:gh=0.015:bh=-0.025,eq=saturation=1.06:contrast=1.02"
                    .into(),
            ))
        }
        "oled_crisp" => {
            // Deep true blacks & punchy modern seasonal anime contrast
            Ok(Some(
                "curves=m='0/0 0.12/0.095 0.5/0.51 0.88/0.91 1/1',eq=saturation=1.08".into(),
            ))
        }
        "pastel_soft" => {
            // Slice-of-life / Kyoto Animation airy pastel highlights
            Ok(Some(
                "curves=m='0/0.015 0.25/0.27 0.75/0.78 1/0.995',colorbalance=rh=0.02:bh=0.025,eq=saturation=0.96"
                    .into(),
            ))
        }
        "cinema_anime" => {
            // Shinkai / theatrical anime teal-shadow & golden-hour highlight separation
            Ok(Some(
                "colorbalance=rs=-0.02:gs=0.005:bs=0.035:rh=0.04:gh=0.015:bh=-0.03,curves=m='0/0 0.15/0.13 0.85/0.88 1/1',eq=saturation=1.05"
                    .into(),
            ))
        }
        "custom_cube" => {
            let raw = m.lut_path.trim();
            if raw.is_empty() {
                return Ok(None);
            }
            let src = Path::new(raw);
            if !src.is_file() {
                return Err(format!("3D LUT file not found: {raw}"));
            }
            let head = std::fs::read_to_string(src).map_err(|e| format!("Failed to read .cube LUT: {e}"))?;
            if !head.contains("LUT_3D_SIZE") && !head.contains("LUT_1D_SIZE") {
                return Err("Invalid .cube file: missing LUT_3D_SIZE / LUT_1D_SIZE header.".into());
            }
            std::fs::create_dir_all(temp_dir).map_err(|e| e.to_string())?;
            let mut hasher = Sha256::new();
            hasher.update(raw.as_bytes());
            hasher.update(head.as_bytes());
            let hex_id = hex::encode(hasher.finalize());
            let staged = temp_dir.join(format!("lut_{}.cube", &hex_id[..12]));
            if !staged.is_file() {
                crate::portable::atomic_write(&staged, head.as_bytes()).map_err(|e| e.to_string())?;
            }
            let escaped = escape_ffmpeg_filter_path(&staged);
            Ok(Some(format!("lut3d=file='{escaped}':interp=tetrahedral")))
        }
        _ => Ok(None),
    }
}

pub fn escape_ffmpeg_filter_path(p: &Path) -> String {
    p.to_string_lossy()
        .replace('\\', "/")
        .replace(':', "\\:")
        .replace('\'', "\\'")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_builtin_and_custom_cube_filters() {
        let tmp = std::env::temp_dir().join(format!("aus_lut_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp).unwrap();
        let cube = tmp.join("anime grade.cube");
        std::fs::write(
            &cube,
            "TITLE \"Test\"\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
        )
        .unwrap();

        let mut m = MasteringSettings::default();
        m.color_profile = "cel_warm".into();
        assert!(mastering_color_vf(&m, &tmp).unwrap().unwrap().contains("colorbalance"));

        m.color_profile = "custom_cube".into();
        m.lut_path = cube.to_string_lossy().into_owned();
        let vf = mastering_color_vf(&m, &tmp).unwrap().unwrap();
        assert!(vf.starts_with("lut3d=file='"));
        assert!(vf.contains("\\:"));

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
