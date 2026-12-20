//! Hardware detection: GPUs and encoders from `aji_encode --probe-encoders`,
//! NVIDIA compute capability from nvidia-smi (to pick the TensorRT builder pack).

use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Serialize, Default)]
pub struct Gpu {
    pub index: u32,
    pub vendor: String,
    pub name: String,
    pub id: String,
    pub default: bool,
    pub integrated: bool,
    /// "8.9" for NVIDIA, when nvidia-smi reports it
    pub compute_cap: Option<String>,
    /// CUDA device index (TensorRT --device), NVIDIA only
    pub cuda_index: Option<u32>,
    /// Recommended TensorRT builder pack id (e.g. "trt-sm89") when SM >= 7.5
    pub trt_builder_pack: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Encoder {
    pub name: String,
    pub family: String,  // "HEVC" | "H.264" | "AV1" | "FFV1"
    pub vendor: String,  // "nvidia" | "intel" | "amd" | "cpu"
    pub hardware: bool,
    pub bit8: bool,
    pub bit10: bool,
    pub yuv444: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Hardware {
    pub gpus: Vec<Gpu>,
    pub encoders: Vec<Encoder>,
    pub error: Option<String>,
}

fn kv(line: &str, key: &str) -> Option<String> {
    let pat = format!("{key}=");
    let start = line.find(&pat)? + pat.len();
    let rest = &line[start..];
    if key == "name" {
        return Some(rest.trim().to_string()); // name is last and may contain spaces
    }
    Some(rest.split_whitespace().next().unwrap_or("").to_string())
}

fn family(enc: &str) -> (&'static str, &'static str) {
    let fam = if enc.starts_with("hevc") || enc == "libx265" {
        "HEVC"
    } else if enc.starts_with("h264") || enc == "libx264" {
        "H.264"
    } else if enc.starts_with("av1") || enc == "libsvtav1" {
        "AV1"
    } else if enc == "prores_ks" {
        "ProRes"
    } else if enc == "dnxhd" {
        "DNxHR"
    } else {
        "FFV1"
    };
    let vendor = if enc.ends_with("nvenc") {
        "nvidia"
    } else if enc.ends_with("qsv") {
        "intel"
    } else if enc.ends_with("amf") {
        "amd"
    } else {
        "cpu"
    };
    (fam, vendor)
}

pub fn parse_probe(text: &str) -> Hardware {
    let mut hw = Hardware::default();
    for line in text.lines().map(str::trim) {
        if line.starts_with("GPU ") {
            hw.gpus.push(Gpu {
                index: kv(line, "index").and_then(|x| x.parse().ok()).unwrap_or(0),
                vendor: kv(line, "vendor").unwrap_or_default(),
                name: kv(line, "name").unwrap_or_default(),
                id: kv(line, "id").unwrap_or_default(),
                default: kv(line, "default").as_deref() == Some("1"),
                integrated: kv(line, "integrated").as_deref() == Some("1"),
                ..Default::default()
            });
        } else if line.starts_with("ENCODER ") {
            let name = kv(line, "name").unwrap_or_default();
            let name = name.split_whitespace().next().unwrap_or("").to_string();
            let b8 = kv(line, "yuv420p").as_deref() == Some("1");
            let b10 = kv(line, "yuv420p10").as_deref() == Some("1");
            if b8 || b10 {
                let (fam, vendor) = family(&name);
                hw.encoders.push(Encoder {
                    name, family: fam.into(), vendor: vendor.into(), hardware: true,
                    bit8: b8, bit10: b10, yuv444: false,
                });
            }
        }
    }
    // Software encoders available via engine and bundled FFmpeg 9.1.
    for (n, b8, b10, y444) in [
        ("libx265", true, true, true),
        ("libx264", true, true, true),
        ("libsvtav1", true, true, false),
        ("prores_ks", false, true, true),
        ("dnxhd", true, true, true),
        ("ffv1", true, true, true),
    ] {
        let (fam, vendor) = family(n);
        hw.encoders.push(Encoder {
            name: n.into(), family: fam.into(), vendor: vendor.into(), hardware: false,
            bit8: b8, bit10: b10, yuv444: y444,
        });
    }
    hw
}

pub fn detect(aji: &Path, en: bool) -> Hardware {
    let runtime = crate::components::require_runtime(aji, en);
    let ready = runtime.is_ok();
    let mut hw = if !aji.is_file() {
        let mut h = parse_probe("");
        h.error = Some(if en {
            "Engine is not installed yet: hardware encoders will be detected once the engine is downloaded.".into()
        } else {
            "Движок не установлен: аппаратные кодеки будут определены после загрузки движка.".into()
        });
        h
    } else if let Err(message) = runtime {
        let mut h = parse_probe("");
        h.error = Some(message);
        h
    } else {
        match crate::proc::std_command(aji).arg("--probe-encoders").output() {
            Ok(o) if o.status.success() => parse_probe(&String::from_utf8_lossy(&o.stdout)),
            Ok(o) => {
                let mut h = parse_probe("");
                h.error = Some(if en {
                    format!("Engine probe failed ({}). Verify AnimeJaNai and FFmpeg in Components.", o.status)
                } else {
                    format!("Ошибка запуска движка ({}). Проверьте AnimeJaNai и FFmpeg в разделе «Компоненты».", o.status)
                });
                h
            }
            Err(e) => {
                let mut h = parse_probe("");
                h.error = Some(if en {
                    format!("Failed to probe hardware encoders: {e}")
                } else {
                    format!("Не удалось опросить движок: {e}")
                });
                h
            }
        }
    };

    // nvidia-smi (installed with the NVIDIA driver) reports compute capability even before aji is downloaded.
    let smi = std::env::var_os("WINDIR")
        .map(|w| Path::new(&w).join("System32").join("nvidia-smi.exe"))
        .filter(|p| p.is_file())
        .or_else(|| {
            let pf = Path::new(r"C:\Program Files\NVIDIA Corporation\NVSMI\nvidia-smi.exe");
            pf.is_file().then(|| pf.to_path_buf())
        });
    if let Some(smi) = smi {
        if let Ok(o) = crate::proc::std_command(&smi)
            .args(["--query-gpu=index,name,compute_cap", "--format=csv,noheader"])
            .output()
        {
            let text = String::from_utf8_lossy(&o.stdout);
            for line in text.lines() {
                let parts: Vec<&str> = line.split(',').map(str::trim).collect();
                if parts.len() < 3 {
                    continue;
                }
                let idx: u32 = parts[0].parse().unwrap_or(0);
                if let Some(g) = hw
                    .gpus
                    .iter_mut()
                    .find(|g| g.vendor == "nvidia" && g.compute_cap.is_none() && (g.name.contains(parts[1]) || parts[1].contains(&g.name)))
                {
                    g.compute_cap = Some(parts[2].to_string());
                    g.cuda_index = Some(idx);
                } else if !ready {
                    hw.gpus.push(Gpu {
                        index: idx,
                        vendor: "nvidia".into(),
                        name: parts[1].to_string(),
                        id: idx.to_string(),
                        default: idx == 0,
                        integrated: false,
                        compute_cap: Some(parts[2].to_string()),
                        cuda_index: Some(idx),
                        trt_builder_pack: None,
                    });
                }
            }
        }
    }

    // Fallback architecture inference from model name & populate trt_builder_pack
    let mut next_cuda = 0u32;
    for g in &mut hw.gpus {
        if g.vendor != "nvidia" {
            continue;
        }
        if g.cuda_index.is_none() {
            g.cuda_index = Some(next_cuda);
        }
        next_cuda += 1;
        if g.compute_cap.is_none() {
            g.compute_cap = infer_cc_from_name(&g.name).map(str::to_string);
        }
        if let Some(cc) = g.compute_cap.as_deref() {
            if cc.parse::<f32>().map(|v| v >= 7.5).unwrap_or(false) {
                g.trt_builder_pack = Some(sm_pack(cc).to_string());
            }
        }
    }
    hw
}

pub fn infer_cc_from_name(name: &str) -> Option<&'static str> {
    let u = name.to_ascii_uppercase();
    if u.contains("RTX 50") || u.contains("RTX PRO 6000") {
        Some("12.0")
    } else if u.contains("B100") || u.contains("B200") || u.contains("GB200") {
        Some("10.0")
    } else if u.contains("H100") || u.contains("H200") || u.contains("GH200") {
        Some("9.0")
    } else if u.contains("RTX 40") || u.contains("L40") || u.contains("ADA") {
        Some("8.9")
    } else if u.contains("A100") || u.contains("A30") {
        Some("8.0")
    } else if u.contains("RTX 30") || u.contains("A40") || u.contains("A10") || u.contains("RTX A") {
        Some("8.6")
    } else if u.contains("RTX 20") || u.contains("GTX 16") || u.contains("TITAN RTX") || u.contains("TESLA T4") {
        Some("7.5")
    } else {
        None
    }
}

/// TensorRT builder pack for a compute capability.
pub fn sm_pack(cc: &str) -> &'static str {
    let (maj, min) = cc.split_once('.').unwrap_or((cc, "0"));
    let maj: u32 = maj.parse().unwrap_or(0);
    let min: u32 = min.parse().unwrap_or(0);
    match (maj, min) {
        (7, 5) => "trt-sm75",
        (8, 0) => "trt-sm80",
        (8, 6) | (8, 7) => "trt-sm86",
        (8, 9) => "trt-sm89",
        (9, _) => "trt-sm90",
        (10, _) | (11, _) => "trt-sm100",
        (12, _) => "trt-sm120",
        _ => "trt-ptx",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_probe_output() {
        let t = "GPU index=0 vendor=nvidia default=1 integrated=0 id=9223372036854776064 name=NVIDIA GeForce RTX 4070 Laptop GPU\n\
                 GPU index=1 vendor=intel default=0 integrated=1 id=9223372036854775810 name=Intel(R) UHD Graphics\n\
                 ENCODER name=hevc_nvenc yuv420p=1 yuv420p10=1\n\
                 ENCODER name=h264_nvenc yuv420p=1 yuv420p10=0\n\
                 ENCODER name=hevc_amf yuv420p=0 yuv420p10=0\n";
        let hw = parse_probe(t);
        assert_eq!(hw.gpus.len(), 2);
        assert_eq!(hw.gpus[0].name, "NVIDIA GeForce RTX 4070 Laptop GPU");
        assert!(hw.gpus[0].default && hw.gpus[1].integrated);
        assert_eq!(hw.gpus[1].id, "9223372036854775810");
        let names: Vec<_> = hw.encoders.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["hevc_nvenc", "h264_nvenc", "libx265", "libx264", "libsvtav1", "prores_ks", "dnxhd", "ffv1"]
        );
        assert!(!hw.encoders[1].bit10);
    }

    #[test]
    fn sm_mapping() {
        assert_eq!(sm_pack("8.9"), "trt-sm89");
        assert_eq!(sm_pack("8.6"), "trt-sm86");
        assert_eq!(sm_pack("12.0"), "trt-sm120");
        assert_eq!(sm_pack("6.1"), "trt-ptx");
        assert_eq!(infer_cc_from_name("NVIDIA GeForce RTX 4070 Laptop GPU"), Some("8.9"));
        assert_eq!(infer_cc_from_name("NVIDIA GeForce RTX 5080"), Some("12.0"));
        assert_eq!(infer_cc_from_name("NVIDIA GeForce RTX 3060"), Some("8.6"));
        assert_eq!(infer_cc_from_name("NVIDIA GeForce GTX 1080 Ti"), None);
    }
}
