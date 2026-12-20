import { GlassSelect } from "./GlassSelect";
import { WizardDisclosure } from "./WizardDisclosure";
import { useSelectedRenderPlan } from "../lib/renderResult";
import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { computeTargetVideoKbpsLocal, middleEllipsis } from "../lib/format";
import type {
  CrfOptimizationResult,
  MasteringSettings,
} from "../types";
import { ChevronRightIcon } from "./Icons";

interface KnownEncoderSpec {
  name: string;
  labelRu: string;
  labelEn: string;
  family: "HEVC" | "H.264" | "AV1" | "ProRes" | "DNxHR" | "FFV1";
  vendorLabel: string;
  defaultPreset: string;
  defaultQuality: number;
}

const KNOWN_ENCODERS: KnownEncoderSpec[] = [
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

function presetsFor(encoder: string, en: boolean): [string, string][] {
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

function qualityParamInfo(encoder: string, en: boolean): { short: string; desc: string } {
  if (encoder.endsWith("nvenc")) {
    return en
      ? {
          short: "CQ (NVENC constant quality)",
          desc: "Lower values preserve cleaner gradients at larger file sizes. Recommended for anime: 17 to 21.",
        }
      : {
          short: "CQ (постоянное качество NVENC)",
          desc: "Чем меньше число, тем выше качество и крупнее файл. Для аниме рекомендуется от 17 до 21.",
        };
  }
  if (encoder.endsWith("qsv")) {
    return en
      ? {
          short: "ICQ / global_quality (Intel QSV)",
          desc: "Intelligent constant quality on Intel Quick Sync. Recommended: 17 to 22.",
        }
      : {
          short: "ICQ / global_quality (Intel QSV)",
          desc: "Интеллектуальное постоянное качество QSV. Рекомендуется от 17 до 22.",
        };
  }
  if (encoder.endsWith("amf")) {
    return en
      ? {
          short: "QP (AMD AMF quantizer)",
          desc: "Constant quantization parameter. Recommended: 17 to 22.",
        }
      : {
          short: "QP (квантователь AMD AMF)",
          desc: "Постоянный параметр квантования. Рекомендуется от 17 до 22.",
        };
  }
  return en
    ? {
        short: "CRF (constant rate factor)",
        desc: "Lower values preserve sharper lines and cleaner gradients. Recommended: 15 to 19 for x265, 13 to 17 for x264.",
      }
    : {
        short: "CRF (постоянный уровень качества)",
        desc: "Чем меньше число, тем чище градиенты и выше битрейт. Для x265 рекомендуется от 15 до 19, для x264: от 13 до 17.",
      };
}

function standardExplanation(encoder: string, en: boolean): string {
  if (encoder.startsWith("hevc") || encoder === "libx265") {
    return en
      ? "HEVC and H.265 denote the same standard. Ideal for anime: supports 10-bit hardware encoding, eliminates sky banding, and saves 35..45% space over H.264."
      : "HEVC и H.265 обозначают один и тот же стандарт. Оптимален для аниме: поддерживает 10 бит на аппаратных кодерах, убирает бандинг и сжимает на 35..45% компактнее H.264.";
  }
  if (encoder.startsWith("h264") || encoder === "libx264") {
    return en
      ? "H.264 / AVC offers universal playback compatibility across older TVs, browsers, and editors at the cost of larger files."
      : "H.264 и AVC обозначают один классический стандарт. Максимальная совместимость со старыми телевизорами, браузерами и видеоредакторами ценой большего размера файла.";
  }
  if (encoder.startsWith("av1") || encoder === "libsvtav1") {
    return en
      ? "AV1 is a modern open royalty-free video standard with high compression efficiency and hardware film-grain synthesis."
      : "AV1: открытый современный стандарт высокой эффективности с поддержкой аппаратного синтеза плёночного зерна.";
  }
  if (encoder === "prores_ks") {
    return en
      ? "Apple ProRes 422 HQ (10-bit 4:2:2) provides instant timeline scrubbing in DaVinci Resolve, Premiere Pro, and Final Cut."
      : "Apple ProRes 422 HQ (10 бит 4:2:2): монтажный кодек с мгновенной перемоткой в DaVinci Resolve, Premiere Pro и After Effects.";
  }
  if (encoder === "dnxhd") {
    return en
      ? "Avid DNxHR HQX / HQ intra-frame mastering codec for professional NLE color grading and AMV editing."
      : "Avid DNxHR HQX / HQ: внутрикадровый монтажный кодек для цветокоррекции и сборки AMV без нагрузки на декодер.";
  }
  return en
    ? "FFV1 is a mathematically lossless archival codec for intermediate mastering. Produces large files and requires MKV."
    : "FFV1: математически беспотерьный архивный кодек для промежуточного мастеринга. Создаёт крупные файлы и совместим только с MKV.";
}

export function EncodingSection() {
  const { isEn, tr } = useI18n();
  const hardware = useStudioStore((s) => s.hardware);
  const media = useStudioStore((s) => s.media);
  const selectedIdx = useStudioStore((s) => s.selectedIdx);
  const render = useStudioStore((s) => s.render);
  const applyRender = useStudioStore((s) => s.updateRender);
  const updateRender: typeof applyRender = (patch) => applyRender(patch, true);

  const [advancedOpen, setAdvancedOpen] = useState(false);
  const [copiedCmd, setCopiedCmd] = useState(false);
  const [optimizingCrf, setOptimizingCrf] = useState(false);
  const [targetVmafMode, setTargetVmafMode] = useState<number>(0);
  const [crfNote, setCrfNote] = useState<string | null>(null);

  const activeMedia = media[selectedIdx] ?? null;
  const [formatKind, setFormatKind] = useState<"video" | "image" | "manga">(
    () => activeMedia?.is_cbz ? "manga" : activeMedia?.is_image ? "image" : "video",
  );
  const activePlan = useSelectedRenderPlan() ?? null;
  const enc = render.encode;
  const detectedSet = new Map(hardware.encoders.map((e) => [e.name, e]));
  const currentDetected = detectedSet.get(enc.encoder);
  const presets = presetsFor(enc.encoder, isEn);
  const qInfo = qualityParamInfo(enc.encoder, isEn);

  const handleOptimizeCrf = async () => {
    if (!activeMedia) return;
    setOptimizingCrf(true);
    setCrfNote(null);
    try {
      if (!isTauriEnv()) {
        const q = enc.encoder.endsWith("nvenc") ? 19 : 16;
        updateRender({ encode: { ...enc, rate_mode: "quality", quality: q } });
        setCrfNote(
          targetVmafMode > 0
            ? tr(
                `Подобран оптимум ${q} под VMAF ≥ ${targetVmafMode} (VMAF 96.42, SSIM 0.9912, ~14.2 Мбит/с)`,
                `Optimal quality ${q} for VMAF ≥ ${targetVmafMode} (VMAF 96.42, SSIM 0.9912, ~14.2 Mbps)`,
              )
            : tr(
                `Подобран оптимум ${q} (SSIM 0.9912, PSNR 44.8 дБ, ~14.2 Мбит/с)`,
                `Optimal quality ${q} selected (SSIM 0.9912, PSNR 44.8 dB, est. ~14.2 Mbps)`,
              ),
        );
        return;
      }
      const res = await invoke<CrfOptimizationResult>("optimize_crf_cmd", {
        media: activeMedia,
        render,
        targetVmaf: targetVmafMode > 0 ? targetVmafMode : null,
      });
      updateRender({
        encode: { ...enc, rate_mode: "quality", quality: res.recommended_quality },
      });
      setCrfNote(res.summary);
    } catch (e) {
      setCrfNote(String(e));
    } finally {
      setOptimizingCrf(false);
    }
  };

  const pickLutFile = async () => {
    if (!isTauriEnv()) {
      updateRender({
        mastering: {
          ...render.mastering,
          color_profile: "custom_cube",
          lut_path: "D:\\LUTs\\AnimeCinema_33.cube",
        },
      });
      return;
    }
    const picked = await open({
      multiple: false,
      title: tr("Выберите файл 3D LUT (.cube)", "Select 3D LUT file (.cube)"),
      filters: [{ name: "3D LUT (.cube)", extensions: ["cube"] }],
    });
    if (typeof picked === "string") {
      updateRender({
        mastering: { ...render.mastering, color_profile: "custom_cube", lut_path: picked },
      });
    }
  };

  const handleEncoderChange = (nextName: string) => {
    const spec = KNOWN_ENCODERS.find((k) => k.name === nextName);
    const det = detectedSet.get(nextName);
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
    updateRender({
      encode: {
        ...enc,
        encoder: nextName,
        preset: keepPreset,
        quality: spec ? spec.defaultQuality : enc.quality,
        pix_fmt: nextPix,
      },
    });
  };

  const pickOutputFolder = async () => {
    if (!isTauriEnv()) return;
    const picked = await open({
      directory: true,
      multiple: false,
      title: tr("Папка для сохранения обработанных видео", "Select output folder for upscaled videos"),
    });
    if (typeof picked === "string") {
      updateRender({ output_dir: picked });
    }
  };

  const estTargetKbps =
    activePlan?.plan.est_video_kbps ?? computeTargetVideoKbpsLocal(render, activeMedia);
  const isHdrSource =
    activeMedia?.video?.color_transfer === "smpte2084" ||
    activeMedia?.video?.color_transfer === "arib-std-b67";

  const insertToken = (tok: string) => {
    const cur = render.name_template.trim();
    if (!cur.includes(tok)) {
      updateRender({ name_template: `${cur} ${tok}`.trim() });
    }
  };

  const copyCommand = async () => {
    const cmd = activePlan?.command;
    if (!cmd) return;
    await navigator.clipboard.writeText(cmd);
    setCopiedCmd(true);
    setTimeout(() => setCopiedCmd(false), 1800);
  };

  return (
    <section className="panel" aria-labelledby="sec-encode-title">
      <div className="panel-head">
        <div className="panel-title-wrap">
          <span className="step-badge" aria-hidden="true">04</span>
          <h2 id="sec-encode-title" className="panel-title">
            {tr("Параметры экспорта", "Export settings")}
          </h2>
        </div>
        <span className="field-val">
          {formatKind === "manga"
            ? render.manga_format.toUpperCase()
            : formatKind === "image"
              ? render.image_format.toUpperCase()
              : render.container === "seq_png"
                ? "PNG SEQ"
                : render.container === "seq_webp"
                  ? "WEBP SEQ"
                  : enc.encoder === "ffv1"
                    ? tr("FFV1 без потерь", "FFV1 lossless")
                    : enc.encoder === "prores_ks"
                      ? enc.pix_fmt.startsWith("yuv444")
                        ? "ProRes 4444"
                        : "ProRes 422 HQ"
                      : enc.encoder === "dnxhd"
                        ? enc.pix_fmt.startsWith("yuv444")
                          ? "DNxHR 444"
                          : enc.pix_fmt.endsWith("10")
                            ? "DNxHR HQX"
                            : "DNxHR HQ"
                        : enc.rate_mode === "target_size"
                          ? `${enc.target_size_mb} ${tr("МБ", "MB")} (≈${estTargetKbps} ${tr("кбит/с", "kbps")})`
                          : enc.rate_mode === "bitrate"
                            ? `${enc.bitrate_mbps} ${tr("Мбит/с", "Mbps")}`
                            : `${qInfo.short.split(" ")[0]} ${enc.quality}`}
        </span>
      </div>

      <div className="panel-body">
        <div className="seg-row" role="group" aria-label={tr("Тип экспорта", "Export type")}>
          {([
            ["video", tr("Видео", "Video")], ["image", tr("Изображения", "Images")], ["manga", tr("Манга", "Manga")],
          ] as const).map(([kind, label]) => (
            <button key={kind} type="button" className="seg-btn" data-active={formatKind === kind}
              aria-pressed={formatKind === kind} onClick={() => setFormatKind(kind)}>{label}</button>
          ))}
        </div>
        {formatKind === "manga" && (
          <div className="field">
            <span className="field-label">
              {tr("Формат сохранения тома манги (#42)", "Manga volume output format")}
            </span>
            <div className="seg-row">
              <button
                type="button"
                className="seg-btn"
                aria-pressed={render.manga_format === "cbz"}
                data-active={render.manga_format === "cbz"}
                onClick={() => updateRender({ manga_format: "cbz" })}
              >
                {tr("CBZ (архив с ComicInfo.xml)", "CBZ (archive + ComicInfo.xml)")}
              </button>
              <button
                type="button"
                className="seg-btn"
                aria-pressed={render.manga_format === "pdf"}
                data-active={render.manga_format === "pdf"}
                onClick={() => updateRender({ manga_format: "pdf" })}
              >
                {tr("PDF (готовая электронная книга)", "PDF (e-reader document)")}
              </button>
            </div>
            <span className="field-hint">
              {tr(
                "Цветные обложки автоматически направляются на модель для арта, а чёрно-белые страницы на скринтон-модель манги.",
                "Color covers automatically route to anime art models while B&W pages route to screentone-safe manga models.",
              )}
            </span>
          </div>
        )}

        {formatKind === "image" && (
          <div className="field">
            <span className="field-label">
              {tr("Формат сохранения изображения", "Output image format")}
            </span>
            <div className="seg-row">
              <button
                type="button"
                className="seg-btn"
                aria-pressed={render.image_format === "png"}
                data-active={render.image_format === "png"}
                onClick={() => updateRender({ image_format: "png" })}
              >
                PNG{" "}
                {activeMedia?.has_alpha
                  ? tr("(RGBA без потерь)", "(RGBA lossless)")
                  : tr("(без потерь)", "(lossless)")}
              </button>
              <button
                type="button"
                className="seg-btn"
                aria-pressed={render.image_format === "webp"}
                data-active={render.image_format === "webp"}
                onClick={() => updateRender({ image_format: "webp" })}
              >
                WebP{" "}
                {activeMedia?.has_alpha
                  ? tr("(прозрачность сохраняется)", "(alpha preserved)")
                  : tr("(компактный)", "(compact)")}
              </button>
            </div>
          </div>
        )}

        {formatKind === "video" && (<>
        <div id="wizard-container" className="ledger-row">
          <div className="field">
            <span className="field-label">{tr("Контейнер / секвенция", "Output container / sequence")}</span>
            <div className="seg-row" style={{ flexWrap: "wrap" }}>
              <button
                type="button"
                className="seg-btn"
                aria-pressed={render.container === "mkv"}
                data-active={render.container === "mkv"}
                onClick={() => updateRender({ container: "mkv" })}
              >
                MKV
              </button>
              <button
                type="button"
                className="seg-btn"
                disabled={
                  enc.encoder === "ffv1" || enc.encoder === "prores_ks" || enc.encoder === "dnxhd"
                }
                aria-pressed={render.container === "mp4"}
                data-active={render.container === "mp4"}
                onClick={() => updateRender({ container: "mp4" })}
              >
                MP4
              </button>
              <button
                type="button"
                className="seg-btn"
                disabled={enc.encoder === "ffv1" || enc.encoder === "libsvtav1"}
                aria-pressed={render.container === "mov"}
                data-active={render.container === "mov"}
                onClick={() => updateRender({ container: "mov" })}
              >
                MOV
              </button>
              <button
                type="button"
                className="seg-btn"
                aria-pressed={render.container === "seq_png"}
                data-active={render.container === "seq_png"}
                onClick={() => updateRender({ container: "seq_png" })}
                title={tr("Экспорт нумерованной секвенции кадров PNG", "Export numbered PNG frame sequence")}
              >
                PNG Seq
              </button>
              <button
                type="button"
                className="seg-btn"
                aria-pressed={render.container === "seq_webp"}
                data-active={render.container === "seq_webp"}
                onClick={() => updateRender({ container: "seq_webp" })}
                title={tr("Экспорт нумерованной секвенции кадров WebP", "Export numbered WebP frame sequence")}
              >
                WebP Seq
              </button>
            </div>
            <span className="field-hint">
              {render.container === "mkv"
                ? tr(
                    "Подходит для релизов с субтитрами ASS и PGS, главами и вложенными шрифтами.",
                    "Suited to releases with styled ASS subtitles, PGS tracks, chapters, and attached fonts.",
                  )
                : render.container === "mov"
                  ? tr(
                      "Монтажный контейнер для DaVinci Resolve и Premiere Pro. Поддерживает ProRes, DNxHR и совместимые дорожки источника.",
                      "Editing container for DaVinci Resolve and Premiere Pro. Supports ProRes, DNxHR, and compatible source tracks.",
                    )
                  : tr(
                      "Подходит для браузеров и ТВ. Совместимость всех дорожек проверяется перед рендером.",
                      "Suited to browsers and TVs. All source tracks are checked for compatibility before rendering.",
                    )}
            </span>
          </div>

        </div>

        {/* Quality / Bitrate */}
        <div id="wizard-quality" className="wizard-quality">
          {enc.encoder !== "ffv1" && enc.encoder !== "prores_ks" && enc.encoder !== "dnxhd" && (
            <div className="field">
              <div className="field-head" style={{ flexWrap: "wrap" }}>
                <span className="field-label">
                  {enc.rate_mode === "target_size"
                    ? tr("Целевой размер файла (МБ)", "Target output file size (MB)")
                    : enc.rate_mode === "bitrate"
                      ? tr("Целевой видеобитрейт (Мбит/с)", "Target video bitrate (Mbps)")
                      : qInfo.short}
                </span>
                <div className="seg-row" style={{ flexWrap: "wrap" }}>
                  <div className="select-wrap" style={{ width: "auto" }}>
                    <GlassSelect
                      aria-label={tr("Целевая метрика автоподбора CRF/CQ", "Auto-CRF target metric")}
                      value={targetVmafMode}
                      onValueChange={(value) => setTargetVmafMode(Number(value))}
                    >
                      <option value={0}>{tr("По SSIM / PSNR", "SSIM / PSNR")}</option>
                      <option value={95}>VMAF ≥ 95</option>
                      <option value={96}>VMAF ≥ 96</option>
                      <option value={97}>VMAF ≥ 97</option>
                    </GlassSelect>
                  </div>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={!activeMedia || Boolean(activeMedia.is_image) || optimizingCrf}
                    onClick={() => void handleOptimizeCrf()}
                    title={tr(
                      "Измерить VMAF или SSIM/PSNR на сценах видео и подобрать оптимальный CRF/CQ без раздувания файла",
                      "Sample scenes via VMAF or SSIM/PSNR to find the optimal CRF/CQ without bloating file size",
                    )}
                  >
                    {optimizingCrf
                      ? tr("Замер метрик…", "Probing…")
                      : tr("Автоподбор CRF/CQ", "Auto-optimize CRF/CQ")}
                  </button>
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    aria-pressed={enc.rate_mode === "quality"}
                    data-active={enc.rate_mode === "quality"}
                    onClick={() => updateRender({ encode: { ...enc, rate_mode: "quality" } })}
                  >
                    {tr("По качеству", "Quality")}
                  </button>
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    aria-pressed={enc.rate_mode === "bitrate"}
                    data-active={enc.rate_mode === "bitrate"}
                    onClick={() => updateRender({ encode: { ...enc, rate_mode: "bitrate" } })}
                  >
                    {tr("По битрейту", "Bitrate")}
                  </button>
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    aria-pressed={enc.rate_mode === "target_size"}
                    data-active={enc.rate_mode === "target_size"}
                    onClick={() => updateRender({ encode: { ...enc, rate_mode: "target_size" } })}
                  >
                    {tr("Под размер (МБ)", "Target size (MB)")}
                  </button>
                </div>
              </div>

              {enc.rate_mode === "quality" ? (
                <>
                  <div className="slider-row">
                    <input
                      type="range"
                      className="range-input"
                      min={1}
                      max={40}
                      step={1}
                      aria-label={qInfo.short}
                      value={Math.min(40, Math.max(1, enc.quality))}
                      onChange={(e) =>
                        updateRender({ encode: { ...enc, quality: Number(e.target.value) } })
                      }
                    />
                    <input
                      type="number"
                      className="control control-num"
                      min={0}
                      max={51}
                      aria-label={tr("Точное числовое значение качества", "Exact quality parameter")}
                      value={enc.quality}
                      onChange={(e) =>
                        updateRender({
                          encode: {
                            ...enc,
                            quality: Math.min(51, Math.max(0, Number(e.target.value) || 0)),
                          },
                        })
                      }
                    />
                  </div>
                  <span className="field-hint">{qInfo.desc}</span>
                  {crfNote && <span className="field-hint spec-v-gold">{crfNote}</span>}
                </>
              ) : enc.rate_mode === "bitrate" ? (
                <>
                  <div className="slider-row">
                    <input
                      type="range"
                      className="range-input"
                      min={2}
                      max={120}
                      step={1}
                      aria-label={tr("Битрейт Мбит/с", "Bitrate Mbps")}
                      value={Math.min(120, Math.max(2, enc.bitrate_mbps))}
                      onChange={(e) =>
                        updateRender({
                          encode: { ...enc, bitrate_mbps: Number(e.target.value) },
                        })
                      }
                    />
                    <input
                      type="number"
                      className="control control-num"
                      min={1}
                      max={500}
                      aria-label={tr("Точный битрейт Мбит/с", "Exact bitrate Mbps")}
                      value={enc.bitrate_mbps}
                      onChange={(e) =>
                        updateRender({
                          encode: {
                            ...enc,
                            bitrate_mbps: Math.min(500, Math.max(1, Number(e.target.value) || 20)),
                          },
                        })
                      }
                    />
                  </div>
                  <span className="field-hint">
                    {tr(
                      "Переменный битрейт VBR с запасом пикового потока 1,5× на динамичных сценах.",
                      "Variable bitrate (VBR) with 1.5× peak headroom for fast action scenes.",
                    )}
                  </span>
                </>
              ) : (
                <>
                  <div className="slider-row">
                    <div className="seg-row">
                      {[10, 25, 50, 100, 500].map((mb) => (
                        <button
                          key={mb}
                          type="button"
                          className="seg-btn seg-btn-sm"
                          aria-pressed={enc.target_size_mb === mb}
                          data-active={enc.target_size_mb === mb}
                          onClick={() => updateRender({ encode: { ...enc, target_size_mb: mb } })}
                        >
                          {mb} {tr("МБ", "MB")}
                        </button>
                      ))}
                    </div>
                    <input
                      type="number"
                      className="control control-num"
                      min={2}
                      max={50000}
                      aria-label={tr("Точный размер в МБ", "Exact target size in MB")}
                      value={enc.target_size_mb}
                      onChange={(e) =>
                        updateRender({
                          encode: {
                            ...enc,
                            target_size_mb: Math.min(50000, Math.max(2, Number(e.target.value) || 50)),
                          },
                        })
                      }
                    />
                  </div>
                  <span className="field-hint">
                    {tr(
                      `Расчётный видеобитрейт с учётом звука и обрезки: ≈${estTargetKbps} кбит/с (идеально для Discord, Telegram и веб-клипов).`,
                      `Calculated video bitrate accounting for audio & trim: ≈${estTargetKbps} kbps (ideal for Discord, Telegram, and web clips).`,
                    )}
                  </span>
                </>
              )}
            </div>
          )}

        </div>

        </>)}

        {/* Output Folder & Filename Template */}
        <div className="ledger-row field-grid">
          <div className="field">
            <label htmlFor="output-dir-input" className="field-label">
              {tr("Папка сохранения результата", "Output directory")}
            </label>
            <div className="slider-row">
              <input
                id="output-dir-input"
                type="text"
                className="control"
                placeholder={tr("Рядом с исходным файлом", "Same folder as source file")}
                value={render.output_dir}
                onChange={(e) => updateRender({ output_dir: e.target.value })}
              />
              <button
                type="button"
                className="btn btn-secondary"
                onClick={() => void pickOutputFolder()}
              >
                {tr("Обзор…", "Browse…")}
              </button>
              {render.output_dir && (
                <button
                  type="button"
                  className="btn btn-ghost"
                  onClick={() => updateRender({ output_dir: "" })}
                >
                  {tr("Сбросить", "Clear")}
                </button>
              )}
            </div>
            {render.output_dir && (
              <label className="check-row" style={{ marginTop: "var(--space-2xs)" }}>
                <input
                  type="checkbox"
                  checked={render.preserve_subfolders}
                  onChange={(e) => updateRender({ preserve_subfolders: e.target.checked })}
                />
                <span>
                  {tr(
                    "Сохранять структуру вложенных подпапок (Season 1 / Ep 01)",
                    "Preserve nested subfolder structure (Season 1 / Ep 01)",
                  )}
                </span>
              </label>
            )}
            <label className="check-row" style={{ marginTop: "var(--space-2xs)" }}>
              <input
                type="checkbox"
                checked={render.skip_existing_outputs}
                onChange={(e) => updateRender({ skip_existing_outputs: e.target.checked })}
              />
              <span>
                {tr(
                  "Умный пропуск уже готовых серий на диске (без дублей)",
                  "Smart-skip episodes whose output file already exists on disk",
                )}
              </span>
            </label>
            <label className="check-row" style={{ marginTop: "var(--space-3xs)" }}>
              <input
                type="checkbox"
                checked={render.media_server_ready}
                onChange={(e) => updateRender({ media_server_ready: e.target.checked })}
              />
              <span>
                {tr(
                  "Режим медиасервера Jellyfin / Plex / Kodi (обложки и .nfo)",
                  "Jellyfin / Plex / Kodi media server mode (cover art & .nfo)",
                )}
              </span>
            </label>
            <span className="field-hint">
              {tr(
                "Запись ведётся во временный файл .partial, проверяется через FFprobe и только затем переименовывается без перезаписи исходников и готовых результатов.",
                "Writes safely to a .partial file first, verifies streams via FFprobe, and never overwrites source or existing files.",
              )}
            </span>
          </div>

          <div className="field">
            <label htmlFor="tpl-input" className="field-label">
              {tr("Шаблон имени файла (без расширения)", "Output filename template (without extension)")}
            </label>
            <input
              id="tpl-input"
              type="text"
              className="control"
              value={render.name_template}
              onChange={(e) => updateRender({ name_template: e.target.value })}
            />
            <div className="seg-row" style={{ marginTop: "var(--space-3xs)" }}>
              {["{name}", "{s00e00}", "{res}", "{size}", "{fps}", "{model}", "{codec}", "{date}"].map((tok) => (
                <button
                  key={tok}
                  type="button"
                  className="seg-btn seg-btn-sm"
                  onClick={() => insertToken(tok)}
                >
                  {tok}
                </button>
              ))}
            </div>
            {activePlan && (
              <span className="mono-path" title={activePlan.output}>
                {tr("Итоговый файл:", "Output path:")} {middleEllipsis(activePlan.output, 68)}
              </span>
            )}
          </div>
        </div>

        {formatKind === "video" && <>
        <WizardDisclosure title={tr("Кодек и цвет", "Codec and color")} hint={tr("Кодировщик, разрядность, Deband, зерно и LUT", "Encoder, bit depth, deband, grain, and LUT")}>
        {/* Codec & Speed */}
        <div className="field-grid">
          <div className="field">
            <label htmlFor="encoder-select" className="field-label">
              {tr("Видеокодек и кодировщик", "Video codec & encoder")}
            </label>
            <div className="select-wrap">
              <GlassSelect
                id="encoder-select"
                value={enc.encoder}
                onValueChange={(value) => handleEncoderChange(value)}
              >
                {KNOWN_ENCODERS.map((k) => {
                  const avail = detectedSet.has(k.name);
                  const lbl = isEn ? k.labelEn : k.labelRu;
                  return (
                    <option key={k.name} value={k.name} disabled={!avail}>
                      {lbl}
                      {!avail
                        ? tr(
                            ` (недоступно: нет совместимого ${k.vendorLabel})`,
                            ` (unavailable: no ${k.vendorLabel} encoder)`,
                          )
                        : ""}
                    </option>
                  );
                })}
              </GlassSelect>
            </div>
            <span className="field-hint">{standardExplanation(enc.encoder, isEn)}</span>
          </div>

          <div className="field">
            <label htmlFor="preset-select" className="field-label">
              {tr("Скорость кодирования", "Encoder speed preset")}
            </label>
            {presets.length > 0 ? (
              <>
                <div className="select-wrap">
                  <GlassSelect
                    id="preset-select"
                    value={enc.preset}
                    onValueChange={(value) => updateRender({ encode: { ...enc, preset: value } })}
                  >
                    {presets.map(([val, label]) => (
                      <option key={val} value={val}>
                        {label}
                      </option>
                    ))}
                  </GlassSelect>
                </div>
                <span className="field-hint">
                  {tr(
                    "Более медленный пресет плотнее сжимает детали при том же уровне качества.",
                    "Slower presets achieve tighter compression at the same visual quality.",
                  )}
                </span>
              </>
            ) : (
              <span className="field-hint">
                {enc.encoder === "prores_ks"
                  ? tr(
                      "Монтажный кодек Apple ProRes использует фиксированный студийный профиль 10 бит (422 HQ или 4444).",
                      "Apple ProRes editing codec uses a fixed broadcast 10-bit profile (422 HQ or 4444).",
                    )
                  : enc.encoder === "dnxhd"
                    ? tr(
                        "Монтажный кодек Avid DNxHR автоматически выбирает профиль HQ (8 бит), HQX (10 бит) или 444 по выбранной разрядности.",
                        "Avid DNxHR automatically selects HQ (8-bit), HQX (10-bit), or 444 according to the chosen pixel format.",
                      )
                    : tr(
                        "Для беспотерьного FFV1 фиксирован уровень 3 с проверкой контрольных сумм слайсов.",
                        "Lossless FFV1 uses level 3 with slice CRC integrity verification.",
                      )}
              </span>
            )}
          </div>
        </div>

        <div className="ledger-row">
          <div className="field">
            <label htmlFor="pixfmt-select" className="field-label">
              {tr("Цветовая субдискретизация и разрядность", "Chroma subsampling & bit depth")}
            </label>
            <div className="select-wrap">
              <GlassSelect
                id="pixfmt-select"
                value={enc.pix_fmt}
                onValueChange={(value) => updateRender({ encode: { ...enc, pix_fmt: value } })}
              >
                <option value="yuv420p10" disabled={currentDetected ? !currentDetected.bit10 : false}>
                  {enc.encoder === "prores_ks" || enc.encoder === "dnxhd"
                    ? tr("YUV 4:2:2, 10 бит (монтажный стандарт HQX / 422 HQ)", "YUV 4:2:2, 10-bit (NLE standard HQX / 422 HQ)")
                    : tr(
                        "YUV 4:2:0, 10 бит (рекомендуется против бандинга и для HDR)",
                        "YUV 4:2:0, 10-bit (recommended against banding & for HDR)",
                      )}
                </option>
                <option value="yuv420p" disabled={currentDetected ? !currentDetected.bit8 : false}>
                  {enc.encoder === "dnxhd"
                    ? tr("YUV 4:2:2, 8 бит (DNxHR HQ)", "YUV 4:2:2, 8-bit (DNxHR HQ)")
                    : tr("YUV 4:2:0, 8 бит (максимальная совместимость)", "YUV 4:2:0, 8-bit (maximum compatibility)")}
                </option>
                <option value="yuv444p10" disabled={currentDetected ? !currentDetected.yuv444 || !currentDetected.bit10 : false}>
                  {tr("YUV 4:4:4, 10 бит (x265 / x264 / ProRes 4444 / DNxHR 444 / FFV1)", "YUV 4:4:4, 10-bit (x265 / x264 / ProRes 4444 / DNxHR 444 / FFV1)")}
                </option>
                <option value="yuv444p" disabled={currentDetected ? !currentDetected.yuv444 || !currentDetected.bit8 : false}>
                  {tr("YUV 4:4:4, 8 бит (x265 / x264 / FFV1)", "YUV 4:4:4, 8-bit (x265 / x264 / FFV1)")}
                </option>
              </GlassSelect>
            </div>
            <span className="field-hint">
              {currentDetected && !currentDetected.bit10
                ? tr(
                    `${enc.encoder} поддерживает только 8-битный профиль.`,
                    `${enc.encoder} supports 8-bit output only.`,
                  )
                : tr(
                    "10 бит предотвращает полосы на ночном небе и мягких тенях аниме, а также сохраняет метаданные HDR10.",
                    "10-bit prevents color banding in night skies and soft anime shadows while preserving HDR10 metadata.",
                  )}
            </span>
          </div>
        </div>

        {/* Post-Upscale Deband, Film Grain & 3D LUT Color Mastering */}
        <div className="ledger-row field-grid-3">
          <div className="field">
            <label className="check-row">
              <input
                type="checkbox"
                checked={render.mastering.deband}
                onChange={(e) =>
                  updateRender({
                    mastering: { ...render.mastering, deband: e.target.checked },
                  })
                }
              />
              <span>
                {tr(
                  "Пост-апскейл дебандинг градиентов (Deband)",
                  "Post-upscale sky & shadow gradient debanding (Deband)",
                )}
              </span>
            </label>
            <span className="field-hint">
              {tr(
                "Сглаживает ступеньки цвета на ночном небе, тумане и световых лучах после нейросетевого апскейла.",
                "Eliminates color banding steps on night skies, fog, and light shafts after neural upscaling.",
              )}
            </span>
          </div>

          <div className="field">
            <div className="field-head">
              <span className="field-label">
                {enc.encoder === "libsvtav1"
                  ? tr("Зерно плёнки и синтез SVT-AV1", "Film grain & SVT-AV1 grain")
                  : tr("Деликатное микро-зерно плёнки", "Subtle film micro-grain")}
              </span>
              <span className="field-val num">
                {render.mastering.grain_strength}
                {enc.encoder === "libsvtav1" ? ` / AV1:${render.mastering.av1_film_grain}` : ""}
              </span>
            </div>
            <div className="slider-row">
              <input
                type="range"
                className="range-input"
                min={0}
                max={16}
                step={1}
                aria-label={tr("Сила микро-зерна", "Micro-grain strength")}
                value={render.mastering.grain_strength}
                onChange={(e) =>
                  updateRender({
                    mastering: { ...render.mastering, grain_strength: Number(e.target.value) },
                  })
                }
              />
              {enc.encoder === "libsvtav1" && (
                <input
                  type="number"
                  className="control control-num"
                  style={{ width: "78px" }}
                  min={0}
                  max={50}
                  title={tr("Синтез зерна SVT-AV1 (0..50)", "SVT-AV1 film-grain synthesis (0..50)")}
                  aria-label="SVT-AV1 film-grain"
                  value={render.mastering.av1_film_grain}
                  onChange={(e) =>
                    updateRender({
                      mastering: {
                        ...render.mastering,
                        av1_film_grain: Math.min(50, Math.max(0, Number(e.target.value) || 0)),
                      },
                    })
                  }
                />
              )}
            </div>
          </div>

          <div className="field">
            <label htmlFor="lut-profile-select" className="field-label">
              {tr("Цветовой профиль аниме / 3D LUT (.cube)", "Anime color grade / 3D LUT (.cube)")}
            </label>
            <div className="select-wrap">
              <GlassSelect
                id="lut-profile-select"
                value={render.mastering.color_profile}
                onValueChange={(value) => updateRender({
                    mastering: {
                      ...render.mastering,
                      color_profile: value as MasteringSettings["color_profile"],
                    },
                  })}
              >
                <option value="off">{tr("Без цветокоррекции (оригинал)", "Original colors (Off)")}</option>
                <option value="cel_warm">
                  {tr("90s Cel Warmth (тёплая плёнка 90-х)", "90s Cel Warmth")}
                </option>
                <option value="oled_crisp">
                  {tr("OLED Deep Contrast (глубокий контраст)", "OLED Deep Contrast")}
                </option>
                <option value="pastel_soft">
                  {tr("Broadcast Pastel (мягкая пастель)", "Broadcast Pastel")}
                </option>
                <option value="cinema_anime">
                  {tr("Theatrical Anime (кинотеатральный цвет)", "Theatrical Anime")}
                </option>
                <option value="custom_cube">
                  {tr("Свой файл 3D LUT (.cube)…", "Custom 3D LUT (.cube)…")}
                </option>
              </GlassSelect>
            </div>
            {render.mastering.color_profile === "custom_cube" && (
              <div className="slider-row" style={{ marginTop: "var(--space-3xs)" }}>
                <input
                  type="text"
                  className="control"
                  placeholder={tr("Путь к файлу .cube", "Path to .cube LUT file")}
                  value={render.mastering.lut_path}
                  onChange={(e) =>
                    updateRender({
                      mastering: { ...render.mastering, lut_path: e.target.value },
                    })
                  }
                />
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => void pickLutFile()}>
                  .cube…
                </button>
              </div>
            )}
          </div>
        </div>

        </WizardDisclosure>

        {formatKind === "video" && !render.container.startsWith("seq_") && (
          <div className="notice" id="wizard-passthrough">
            <div className="field">
              <strong>{tr("Исходные дорожки", "Source tracks")}</strong>
              <span>{tr(
                "Студия проверяет дорожки по всей пачке. Совместимые дорожки копируются, а конвертацию несовместимых нужно подтвердить перед запуском.",
                "Studio checks tracks across the batch. Compatible tracks are copied. Any required conversions need approval before rendering.",
              )}</span>
            </div>
          </div>
        )}

        {/* Collapsed Advanced Parameters */}
        <div className="ledger-row">
          <button
            type="button"
            className="disclosure-btn"
            aria-expanded={advancedOpen}
            onClick={() => setAdvancedOpen((v) => !v)}
          >
            <ChevronRightIcon className="disclosure-chevron" />
            <span>{tr("Расширенные параметры", "Advanced parameters")}</span>
          </button>

          {advancedOpen && (
            <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-md)", marginTop: "var(--space-sm)" }}>
              <div className="field-grid">
                {(enc.encoder === "libx265" || enc.encoder === "libx264" || enc.encoder === "libsvtav1") && (
                  <div className="field">
                    <label className="check-row">
                      <input
                        type="checkbox"
                        checked={enc.anime_tune}
                        onChange={(e) =>
                          updateRender({ encode: { ...enc, anime_tune: e.target.checked } })
                        }
                      />
                      <span>
                        {tr(
                          "Профиль психовизуальной оптимизации для аниме",
                          "Psychovisual anime tuning profile",
                        )}
                      </span>
                    </label>
                    <span className="field-hint">
                      {enc.encoder === "libsvtav1"
                        ? tr(
                            "Для SVT-AV1 включает tune=0:enable-qm=1:qm-min=0 для чётких контуров и градиентов аниме.",
                            "Applies tune=0:enable-qm=1:qm-min=0 for crisp anime line art and smooth gradients in SVT-AV1.",
                          )
                        : tr(
                            "Для x265 включает sao=0:bframes=8:psy-rd=1.5:psy-rdoq=2:aq-mode=3:ref=6; для x264 включает -tune animation.",
                            "Applies sao=0:bframes=8:psy-rd=1.5:psy-rdoq=2:aq-mode=3:ref=6 for x265, or -tune animation for x264.",
                          )}
                    </span>
                  </div>
                )}

                <div className="field">
                  <label htmlFor="sq-select" className="field-label">
                    {tr("Анаморфные пиксели (DVD SAR ≠ 1:1)", "Anamorphic pixels (DVD SAR ≠ 1:1)")}
                  </label>
                  <div className="select-wrap">
                    <GlassSelect
                      id="sq-select"
                      value={render.square_pixels}
                      onValueChange={(value) => updateRender({
                          square_pixels: value as "off" | "before" | "after",
                        })}
                    >
                      <option value="off">
                        {tr("Сохранять SAR источника в контейнере", "Preserve source SAR in container")}
                      </option>
                      <option value="before">
                        {tr("Привести к квадратным пикселям до нейросети", "Convert to square pixels before neural upscale")}
                      </option>
                      <option value="after">
                        {tr("Привести к квадратным пикселям на финальном ресайзе", "Convert to square pixels during final resize")}
                      </option>
                    </GlassSelect>
                  </div>
                </div>

                <div className="field">
                  <div className="field-head">
                    <label htmlFor="hdr-mode-select" className="field-label">
                      {tr("Режим цвета HDR10 / SDR", "HDR10 / SDR color handling")}
                    </label>
                    {isHdrSource && <span className="tag tag-gold">HDR</span>}
                  </div>
                  <div className="select-wrap">
                    <GlassSelect
                      id="hdr-mode-select"
                      value={render.color_mode}
                      onValueChange={(value) => updateRender({
                          color_mode: value as "preserve" | "tonemap_sdr",
                        })}
                    >
                      <option value="preserve">
                        {tr(
                          "Сохранять HDR10 (BT.2020 + Mastering Display / MaxCLL)",
                          "Preserve HDR10 (BT.2020 + Mastering Display / MaxCLL)",
                        )}
                      </option>
                      <option value="tonemap_sdr">
                        {tr(
                          "Тонмаппинг HDR в SDR (BT.709 Hable)",
                          "Tone-map HDR to SDR (BT.709 Hable)",
                        )}
                      </option>
                    </GlassSelect>
                  </div>
                </div>
                <div className="field">
                  <label className="check-row">
                    <input
                      type="checkbox"
                      checked={render.chunked_resume}
                      onChange={(e) => updateRender({ chunked_resume: e.target.checked })}
                    />
                    <span>
                      {tr(
                        "Восстановление после сбоя для видео от 2 минут",
                        "Crash recovery for videos of 2 minutes or longer",
                      )}
                    </span>
                  </label>
                  <span className="field-hint">
                    {tr(
                      "Сохраняем готовые сегменты примерно раз в минуту, для видео от 10 минут — раз в пять минут.",
                      "Saves completed segments about every minute, or every five minutes for videos of 10 minutes or longer.",
                    )}
                  </span>
                </div>

                <div className="field">
                  <label htmlFor="scenecut-select" className="field-label">
                    {tr("Детектор сцен для AMV / Sakuga монтажа", "AMV / Sakuga scene-cut exporter")}
                  </label>
                  <div className="select-wrap">
                    <GlassSelect
                      id="scenecut-select"
                      value={render.scene_cut_mode}
                      onValueChange={(value) => updateRender({
                          scene_cut_mode: value as "off" | "markers" | "clips",
                        })}
                    >
                      <option value="off">{tr("Выключен", "Off")}</option>
                      <option value="markers">
                        {tr("Маркеры сцен (.edl + .scenes.csv для DaVinci/Premiere)", "Scene markers (.edl + .scenes.csv for NLEs)")}
                      </option>
                      <option value="clips">
                        {tr("Нарезать готовый файл по планам (папка _scenes)", "Split rendered video into individual shot clips")}
                      </option>
                    </GlassSelect>
                  </div>
                </div>
              </div>

              <div className="field">
                <label htmlFor="extra-enc-input" className="field-label">
                  {tr("Дополнительные ключи видеокодера (--vquality)", "Extra video encoder flags (--vquality)")}
                </label>
                <input
                  id="extra-enc-input"
                  type="text"
                  className="control"
                  placeholder={tr("Например: -g 240 -bf 6", "Example: -g 240 -bf 6")}
                  value={enc.extra}
                  onChange={(e) => updateRender({ encode: { ...enc, extra: e.target.value } })}
                />
                <span className="field-hint">
                  {tr(
                    "Указывайте только опции выбранного видеокодера без кавычек. Параметры мультиплексора движок устанавливает сам.",
                    "Enter encoder-specific flags only without quotes. Container muxer flags are configured automatically.",
                  )}
                </span>
              </div>

              {activePlan && (
                <div className="field">
                  <div className="field-head">
                    <span className="field-label">
                      {tr("Команда этапа обработки видео", "Video processing command")}
                    </span>
                    <button type="button" className="btn btn-secondary btn-sm" onClick={() => void copyCommand()}>
                      {copiedCmd
                        ? tr("Скопировано в буфер", "Copied to clipboard")
                        : tr("Скопировать команду", "Copy command")}
                    </button>
                  </div>
                  <pre className="log-pre">{activePlan.command}</pre>
                </div>
              )}
            </div>
          )}
        </div>
        </>}
      </div>
    </section>
  );
}
