import type {Encoder,EncodeSettings} from "../types";
interface KnownEncoderSpec {
  name: string;
  labelRu: string;
  labelEn: string;
  family: "HEVC" | "H.264" | "AV1" | "ProRes" | "DNxHR" | "FFV1";
  vendorLabel: string;
  defaultPreset: string;
  defaultQuality: number;
}

export const KNOWN_ENCODERS: KnownEncoderSpec[] = [
  {
    name: "hevc_nvenc",
    labelRu: "HEVC / H.265: NVIDIA NVENC",
    labelEn: "HEVC / H.265: NVIDIA NVENC",
    family: "HEVC",
    vendorLabel: "NVIDIA",
    defaultPreset: "p5",
    defaultQuality: 19,
  },
  {
    name: "libx265",
    labelRu: "HEVC / H.265: x265 (процессор)",
    labelEn: "HEVC / H.265: x265 (CPU)",
    family: "HEVC",
    vendorLabel: "CPU",
    defaultPreset: "slow",
    defaultQuality: 16,
  },
  {
    name: "hevc_qsv",
    labelRu: "HEVC / H.265: Intel Quick Sync",
    labelEn: "HEVC / H.265: Intel Quick Sync",
    family: "HEVC",
    vendorLabel: "Intel",
    defaultPreset: "slow",
    defaultQuality: 19,
  },
  {
    name: "hevc_amf",
    labelRu: "HEVC / H.265: AMD AMF",
    labelEn: "HEVC / H.265: AMD AMF",
    family: "HEVC",
    vendorLabel: "AMD",
    defaultPreset: "quality",
    defaultQuality: 19,
  },
  {
    name: "av1_nvenc",
    labelRu: "AV1: NVIDIA NVENC",
    labelEn: "AV1: NVIDIA NVENC",
    family: "AV1",
    vendorLabel: "NVIDIA",
    defaultPreset: "p5",
    defaultQuality: 23,
  },
  {
    name: "av1_qsv",
    labelRu: "AV1: Intel Quick Sync",
    labelEn: "AV1: Intel Quick Sync",
    family: "AV1",
    vendorLabel: "Intel",
    defaultPreset: "slow",
    defaultQuality: 23,
  },
  {
    name: "av1_amf",
    labelRu: "AV1: AMD AMF",
    labelEn: "AV1: AMD AMF",
    family: "AV1",
    vendorLabel: "AMD",
    defaultPreset: "quality",
    defaultQuality: 23,
  },
  {
    name: "libsvtav1",
    labelRu: "AV1: SVT-AV1 (процессор, синтез зерна)",
    labelEn: "AV1: SVT-AV1 (CPU + film grain synthesis)",
    family: "AV1",
    vendorLabel: "CPU",
    defaultPreset: "6",
    defaultQuality: 24,
  },
  {
    name: "h264_nvenc",
    labelRu: "H.264 / AVC: NVIDIA NVENC (8 бит)",
    labelEn: "H.264 / AVC: NVIDIA NVENC (8-bit)",
    family: "H.264",
    vendorLabel: "NVIDIA",
    defaultPreset: "p5",
    defaultQuality: 18,
  },
  {
    name: "libx264",
    labelRu: "H.264 / AVC: x264 (процессор)",
    labelEn: "H.264 / AVC: x264 (CPU)",
    family: "H.264",
    vendorLabel: "CPU",
    defaultPreset: "slow",
    defaultQuality: 14,
  },
  {
    name: "h264_qsv",
    labelRu: "H.264 / AVC: Intel Quick Sync (8 бит)",
    labelEn: "H.264 / AVC: Intel Quick Sync (8-bit)",
    family: "H.264",
    vendorLabel: "Intel",
    defaultPreset: "slow",
    defaultQuality: 18,
  },
  {
    name: "h264_amf",
    labelRu: "H.264 / AVC: AMD AMF (8 бит)",
    labelEn: "H.264 / AVC: AMD AMF (8-bit)",
    family: "H.264",
    vendorLabel: "AMD",
    defaultPreset: "quality",
    defaultQuality: 18,
  },
  {
    name: "prores_ks",
    labelRu: "Apple ProRes 422 HQ (10 бит, для монтажа MKV/MOV)",
    labelEn: "Apple ProRes 422 HQ (10-bit editing, MKV/MOV)",
    family: "ProRes",
    vendorLabel: "CPU",
    defaultPreset: "",
    defaultQuality: 0,
  },
  {
    name: "dnxhd",
    labelRu: "Avid DNxHR HQX / HQ (монтажный, MKV/MOV)",
    labelEn: "Avid DNxHR HQX / HQ (editing, MKV/MOV)",
    family: "DNxHR",
    vendorLabel: "CPU",
    defaultPreset: "",
    defaultQuality: 0,
  },
  {
    name: "ffv1",
    labelRu: "FFV1: архивный без потерь (только MKV)",
    labelEn: "FFV1: archival lossless (MKV only)",
    family: "FFV1",
    vendorLabel: "CPU",
    defaultPreset: "",
    defaultQuality: 0,
  },
];

export function presetsFor(encoder: string, en: boolean): [string, string][] {
  if (encoder.endsWith("nvenc")) {
    return en
      ? [
          ["p1", "P1: fastest"],
          ["p2", "P2: very fast"],
          ["p3", "P3: fast"],
          ["p4", "P4: balanced"],
          ["p5", "P5: high quality (recommended)"],
          ["p6", "P6: very high quality"],
          ["p7", "P7: peak NVENC quality"],
        ]
      : [
          ["p1", "P1: самая высокая скорость"],
          ["p2", "P2: очень быстро"],
          ["p3", "P3: быстро"],
          ["p4", "P4: сбалансированно"],
          ["p5", "P5: высокое качество (рекомендуется)"],
          ["p6", "P6: очень высокое качество"],
          ["p7", "P7: максимум качества NVENC"],
        ];
  }
  if (encoder.endsWith("qsv")) {
    return en
      ? [
          ["veryfast", "Very fast"],
          ["faster", "Faster"],
          ["fast", "Fast"],
          ["medium", "Medium"],
          ["slow", "Slow (recommended)"],
          ["slower", "Slower"],
          ["veryslow", "Very slow (max QSV quality)"],
        ]
      : [
          ["veryfast", "Очень быстро"],
          ["faster", "Быстрее"],
          ["fast", "Быстро"],
          ["medium", "Средне"],
          ["slow", "Качественно (рекомендуется)"],
          ["slower", "Ещё качественнее"],
          ["veryslow", "Максимум качества QSV"],
        ];
  }
  if (encoder.endsWith("amf")) {
    return en
      ? [
          ["speed", "Speed priority"],
          ["balanced", "Balanced"],
          ["quality", "Quality priority"],
        ]
      : [
          ["speed", "Приоритет скорости"],
          ["balanced", "Баланс"],
          ["quality", "Приоритет качества"],
        ];
  }
  if (encoder === "libsvtav1") {
    return en
      ? [
          ["10", "Preset 10: fast"],
          ["8", "Preset 8: accelerated"],
          ["6", "Preset 6: balanced (recommended)"],
          ["4", "Preset 4: high quality"],
          ["2", "Preset 2: archival"],
        ]
      : [
          ["10", "Preset 10: быстрый"],
          ["8", "Preset 8: ускоренный"],
          ["6", "Preset 6: баланс (рекомендуется)"],
          ["4", "Preset 4: высокое качество"],
          ["2", "Preset 2: архивный"],
        ];
  }
  if (encoder === "ffv1" || encoder === "prores_ks" || encoder === "dnxhd") return [];
  return [
    ["ultrafast", "Ultrafast"],
    ["superfast", "Superfast"],
    ["veryfast", "Veryfast"],
    ["faster", "Faster"],
    ["fast", "Fast"],
    ["medium", "Medium"],
    ["slow", en ? "Slow (recommended for anime)" : "Slow (рекомендуется для аниме)"],
    ["slower", "Slower"],
    ["veryslow", "Veryslow"],
  ];
}

export function changeEncoder(enc:EncodeSettings,nextName:string,det:Encoder|undefined,isEn:boolean):EncodeSettings {
  const spec = KNOWN_ENCODERS.find((k) => k.name === nextName);
  let nextPix = enc.pix_fmt;
  if (det && !det.yuv444 && nextPix.startsWith("yuv444")) {
    nextPix = det.bit10 ? "yuv420p10" : "yuv420p";
  }
  if (nextName === "prores_ks" && !nextPix.endsWith("10")) {
    nextPix = nextPix.startsWith("yuv444") ? "yuv444p10" : "yuv420p10";
  } else if (det && !det.bit10 && nextPix.endsWith("10")) {
    nextPix = nextPix.startsWith("yuv444") ? "yuv444p" : "yuv420p";
  }
  const nextPresets = presetsFor(nextName, isEn);
  const keepPreset = nextPresets.some(([v]) => v === enc.preset)
    ? enc.preset
    : spec?.defaultPreset ?? "";
  return {...enc, encoder:nextName,preset:keepPreset,quality:spec?.defaultQuality??enc.quality,pix_fmt:nextPix};
}
