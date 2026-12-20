import {PanelDeck} from "./PanelDeck";
import {ProjectShelf,Laboratory,Walkthrough} from "./Library";
import {Season,RecentProjects} from "./Season";
import { GlassSelect } from "./GlassSelect";
import { StudioIcon } from "./StudioIcon";
import { WizardDisclosure } from "./WizardDisclosure";
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import {
  formatBytes,
  formatDurationMs,
  formatFps,
  formatTimecodeInput,
  middleEllipsis,
  parseTimecodeInput,
} from "../lib/format";
import type {
  CropRect,
  EpisodeOverride,
  NativeResReport,
  OpEdExtractItem,
  PreflightRow,
  SourceAdvice,
  TimeRange,
} from "../types";
import coast from "../assets/coast.png";
import { MediaCover } from "./MediaCover";

const VIDEO_EXTENSIONS = [
  "mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mts", "wmv", "flv", "mpg", "mpeg", "vob", "ogv",
];
const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "webp", "bmp", "tif", "tiff", "cbz"];

export function SourceSection({smart=false,onReview}:{smart?:boolean;onReview:()=>void}) {
  const { isEn, tr } = useI18n();
  const media = useStudioStore((s) => s.media);
  const selectedIdx = useStudioStore((s) => s.selectedIdx);
  const probing = useStudioStore((s) => s.probing);
  const probeErrors = useStudioStore((s) => s.probeErrors);
  const plans = useStudioStore((s) => s.plans);
  const planning = useStudioStore((s) => s.planning);
  const quickPlan = useStudioStore((s) => s.quickPlan);
  const render = useStudioStore((s) => s.render);
  const settings = useStudioStore((s) => s.settings);
  const models = useStudioStore((s) => s.models);
  const probePaths = useStudioStore((s) => s.probePaths);
  const probeSequenceFolder = useStudioStore((s) => s.probeSequenceFolder);
  const clearMedia = useStudioStore((s) => s.clearMedia);
  const removeMediaAt = useStudioStore((s) => s.removeMediaAt);
  const setSelectedIdx = useStudioStore((s) => s.setSelectedIdx);
  const updateRender = useStudioStore((s) => s.updateRender);
  const updateAppSettings = useStudioStore((s) => s.updateAppSettings);

  const [dragActive, setDragActive] = useState(false);
  const [startDraft, setStartDraft] = useState(() => formatTimecodeInput(render.trim_start_sec));
  const [endDraft, setEndDraft] = useState(() =>
    render.trim_end_sec > 0 ? formatTimecodeInput(render.trim_end_sec) : "",
  );
  const version = useRef(0);
  const cancelAnalysis = () => {
    version.current++;
    if (isTauriEnv()) void invoke("cancel_source_analysis").catch(()=>{});
  };
  const [ignored, setIgnored] = useState<string[]>([]);
  const [undo,setUndo] = useState<{before:typeof render;after:typeof render}>();
  const [advising, setAdvising] = useState(false);
  const [advice, setAdvice] = useState<SourceAdvice | null>(null);
  const [detectingCrop, setDetectingCrop] = useState(false);
  const [cropNote, setCropNote] = useState<string | null>(null);
  const [extractingOpEd, setExtractingOpEd] = useState(false);
  const [opEdNote, setOpEdNote] = useState<string | null>(null);
  const [preflightBusy, setPreflightBusy] = useState(false);
  const [preflightDeep, setPreflightDeep] = useState(false);
  const [preflightRows, setPreflightRows] = useState<PreflightRow[] | null>(null);
  const [detectingNative, setDetectingNative] = useState(false);
  const [nativeReport, setNativeReport] = useState<NativeResReport | null>(null);
  const [overrideOpenPath, setOverrideOpenPath] = useState<string | null>(null);

  useEffect(() => {
    setStartDraft(formatTimecodeInput(render.trim_start_sec));
    setEndDraft(render.trim_end_sec > 0 ? formatTimecodeInput(render.trim_end_sec) : "");
  }, [render.trim_start_sec, render.trim_end_sec]);

  useEffect(() => {
    if (!isTauriEnv()) return;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (event.payload.type === "over" || event.payload.type === "enter") {
          setDragActive(true);
        } else if (event.payload.type === "leave") {
          setDragActive(false);
        } else if (event.payload.type === "drop") {
          setDragActive(false);
          if (event.payload.paths.length > 0) {
            void probePaths(event.payload.paths, media.length > 0);
          }
        }
      })
      .then((fn) => {
        unlisten = fn;
      });
    return () => {
      if (unlisten) unlisten();
    };
  }, [probePaths, media.length]);

  const pickFiles = useCallback(
    async (append: boolean) => {
      if (!isTauriEnv()) {
        await probePaths(["D:\\Anime\\Frieren_EP01_1080p.mkv"], append);
        return;
      }
      const picked = await open({
        multiple: true,
        title: tr("Выберите видео или изображения для апскейла", "Select videos or images to upscale"),
        filters: [
          {
            name: tr("Видео и изображения", "Videos & Images"),
            extensions: [...VIDEO_EXTENSIONS, ...IMAGE_EXTENSIONS],
          },
          { name: tr("Видеофайлы", "Video files"), extensions: VIDEO_EXTENSIONS },
          { name: tr("Изображения и манга", "Images & Manga"), extensions: IMAGE_EXTENSIONS },
        ],
      });
      if (!picked) return;
      const list = Array.isArray(picked) ? picked : [picked];
      await probePaths(list, append);
    },
    [probePaths, tr],
  );

  const pickFolder = useCallback(async () => {
    if (!isTauriEnv()) return;
    const dir = await open({
      directory: true,
      multiple: false,
      title: tr("Выберите папку с эпизодами аниме", "Select folder with anime episodes"),
    });
    if (typeof dir === "string") {
      await probePaths([dir], media.length > 0);
    }
  }, [probePaths, media.length, tr]);

  const pickSequence = useCallback(async () => {
    if (!isTauriEnv()) {
      await probeSequenceFolder("D:\\Anime\\Sakuga_Cut_042_seq", render.sequence_fps);
      return;
    }
    const dir = await open({
      directory: true,
      multiple: false,
      title: tr(
        "Выберите папку нумерованной секвенции кадров (PNG / WebP / TIFF)",
        "Select numbered image sequence folder (PNG / WebP / TIFF)",
      ),
    });
    if (typeof dir === "string") {
      await probeSequenceFolder(dir, render.sequence_fps);
    }
  }, [probeSequenceFolder, render.sequence_fps, tr]);

  const handleExtractOpEd = async () => {
    if (media.length === 0) return;
    setExtractingOpEd(true);
    setOpEdNote(null);
    try {
      if (!isTauriEnv()) {
        setOpEdNote(
          tr(
            "Извлечено без потерь: Frieren_EP01 [OP].mkv, Frieren_EP01 [ED].mkv",
            "Losslessly extracted: Frieren_EP01 [OP].mkv, Frieren_EP01 [ED].mkv",
          ),
        );
        return;
      }
      const res = await invoke<OpEdExtractItem[]>("extract_oped_cmd", {
        mediaList: media,
        outDir: render.output_dir,
      });
      setOpEdNote(
        tr(
          `Извлечено клипов OP / ED без перекодирования: ${res.length}`,
          `Losslessly extracted ${res.length} OP / ED clip(s)`,
        ),
      );
    } catch (e) {
      setOpEdNote(String(e));
    } finally {
      setExtractingOpEd(false);
    }
  };

  const handlePreflight = async () => {
    if (media.length === 0) return;
    setPreflightBusy(true);
    try {
      if (!isTauriEnv()) {
        setPreflightRows(
          media.map((m) => ({
            file_name: m.file_name,
            episode_tag: m.season_episode
              ? `S${String(m.season_episode[0]).padStart(2, "0")}E${String(m.season_episode[1]).padStart(2, "0")}`
              : "EP01",
            source_res: m.video ? `${m.video.width}×${m.video.height}` : "1920×1080",
            target_output: m.file_name.replace(/\.[^.]+$/, " [2160p].mkv"),
            exists_will_skip: false,
            audio_count: m.audio.length,
            subtitle_count: m.subtitles.length,
            attachment_count: m.attachments,
            oped_chapters: ["OP (0..90s)", "ED (1325..1420s)"],
            integrity_ok: true,
            integrity_error: null,
          })),
        );
        return;
      }
      const rows = await invoke<PreflightRow[]>("preflight_batch_cmd", {
        render,
        mediaList: media,
        scanCorruption: preflightDeep,
      });
      setPreflightRows(rows);
    } catch (e) {
      setOpEdNote(String(e));
    } finally {
      setPreflightBusy(false);
    }
  };

  const active = media[selectedIdx] ?? null;
  const isHdr =
    active?.video?.color_transfer === "smpte2084" ||
    active?.video?.color_transfer === "arib-std-b67";

  useEffect(() => {
    version.current++;
    setAdvising(false);
    setIgnored([]);
    setUndo(undefined);
    setAdvice(null);
    setCropNote(null);
    setNativeReport(null);
    return cancelAnalysis;
  }, [active]);

  const handleDetectNativeRes = async () => {
    if (!active) return;
    setDetectingNative(true);
    try {
      if (!isTauriEnv()) {
        const rep: NativeResReport = {
          source_width: active.video?.width ?? 1920,
          source_height: active.video?.height ?? 1080,
          detected_height: 844,
          confidence: 0.91,
          is_upscaled: true,
          candidates: [
            { height: 844, rel_drop_pct: 14.8 },
            { height: 810, rel_drop_pct: 4.1 },
            { height: 720, rel_drop_pct: 2.3 },
          ],
          summary: tr(
            "Обнаружено родное разрешение рисовки: 844p внутри 1080p (уверенность 91%). Рекомендуется пре-дескейл до 844p с защитой 1080p-титров.",
            "Detected native studio canvas: 844p inside 1080p (confidence 91%). Pre-descaling to 844p + 1080p Credit Protection recommended.",
          ),
        };
        setNativeReport(rep);
        return;
      }
      const rep = await invoke<NativeResReport>("detect_native_res_cmd", { media: active });
      setNativeReport(rep);
      if (rep.is_upscaled && rep.detected_height >= 360) {
        updateRender({
          descaling_height: rep.detected_height,
          protect_1080p_credits: true,
        });
      }
    } catch (e) {
      setNativeReport({
        source_width: active.video?.width ?? 1920,
        source_height: active.video?.height ?? 1080,
        detected_height: active.video?.height ?? 1080,
        confidence: 0,
        is_upscaled: false,
        candidates: [],
        summary: String(e),
      });
    } finally {
      setDetectingNative(false);
    }
  };

  const setEpisodeOverride = (pathKey: string, patch: Partial<EpisodeOverride> | null) => {
    updateRender((prev) => {
      const copy = { ...(prev.episode_overrides ?? {}) };
      if (!patch) {
        delete copy[pathKey];
      } else {
        const cur: EpisodeOverride = copy[pathKey] ?? { enabled: true };
        copy[pathKey] = { ...cur, ...patch };
      }
      return { ...prev, episode_overrides: copy };
    });
  };

  const handleAnalyzeSource = async () => {
    if (!active) return;
    const request = ++version.current;
    setAdvising(true);
    setIgnored([...(render.auto_model ? [] : ["suggested_model"]),...(media.length>1 ? ["fix_black_level","deinterlace","dedot","temporal_fix","deband"] : [])]);
    setAdvice(null);
    try {
      if (!isTauriEnv()) {
        setAdvice({
          findings: [
            tr(
              "Чистая прогрессивная развёртка 23,976 кадр/с (10 бит): рекомендуется модель HD V3.1 Balanced.",
              "Clean progressive 23.976 fps (10-bit) stream: HD V3.1 Balanced model recommended.",
            ),
            tr(
              "На тёмных градиентах полезен лёгкий анти-бандинг (Deband) в шаге «Выходной файл».",
              "Enabling post-upscale Deband in the Output step will keep night-sky gradients smooth.",
            ),
          ],
          deinterlace: "off",
          fix_black_level: false,
          dedot: false,
          deband: true,
          temporal_fix: false,
          suggested_model: "hd-balanced",
        });
        return;
      }
      const res = await invoke<SourceAdvice>("analyze_source_media", { media: active });
      if (request === version.current) setAdvice(res);
    } catch (e) {
      if (request !== version.current) return;
      setAdvice({
        findings: [String(e)],
        deinterlace: null,
        fix_black_level: false,
        dedot: false,
        deband: false,
        temporal_fix: false,
        suggested_model: null,
      });
    } finally {
      if (request === version.current) setAdvising(false);
    }
  };

  const running = useStudioStore(s=>s.queue.running);
  useEffect(() => {
    if (running) { cancelAnalysis(); setAdvising(false); return; }
    if (!smart || !active?.video || active.is_sequence || active.is_image || probing) return;
    const timer = setTimeout(()=>void handleAnalyzeSource(),450);
    return () => clearTimeout(timer);
  },[active,smart,media.length,running,probing]);

  const compatibleBatch=!!active?.video && media.every(m=>{
    const v=m.video, ref=active.video!;
    return v && !m.is_image && !m.is_sequence && !m.is_cbz &&
      v.width===ref.width && v.height===ref.height && v.interlaced===ref.interlaced &&
      v.field_order===ref.field_order && v.bit_depth===ref.bit_depth &&
      v.color_transfer===ref.color_transfer && v.color_range===ref.color_range &&
      v.vfr===ref.vfr && v.fps_num*ref.fps_den===ref.fps_num*v.fps_den;
  });
  const canApply=media.length===1 || compatibleBatch;
  const applyAdvice = () => {
    if (!advice || !canApply) return;
    const chosen = {...advice};
    for (const key of Object.keys(chosen)) {
      if (ignored.includes(key) || !options.some(([k])=>k===key)) Object.assign(chosen,{[key]:null});
    }
    updateRender((prev) => {
      const advice = chosen;
      const next = structuredClone(prev);
      if (advice.deinterlace === "ivtc" || advice.deinterlace === "bwdif" || advice.deinterlace === "off") {
        next.deinterlace = advice.deinterlace;
      }
      if (advice.fix_black_level || advice.dedot) {
        next.restore.enabled = true;
        if (advice.fix_black_level) next.restore.fix_black_level = true;
        if (advice.dedot) next.restore.dedot = true;
      }
      if (advice.deband) {
        next.mastering.deband = true;
      }
      if (advice.temporal_fix) {
        next.temporal.enabled = true;
      }
      if (advice.suggested_model && next.chain.length > 0) {
        next.auto_model = false;
        next.chain[0].model = advice.suggested_model;
      }
      setUndo({before:prev,after:next});
      return next;
    });
  };

  const handleAutoDetectCrop = async () => {
    if (!active) return;
    setDetectingCrop(true);
    setCropNote(null);
    try {
      if (!isTauriEnv()) {
        updateRender({
          crop: { enabled: true, w: 1920, h: 804, x: 0, y: 138 },
        });
        setCropNote(tr("Найдены кино-поля: 1920×804 (y=138)", "Detected letterbox bars: 1920×804 (y=138)"));
        return;
      }
      const rect = await invoke<CropRect>("detect_crop_bounds", {
        path: active.path,
        durationMs: active.duration_ms,
      });
      const isActive =
        rect.active ??
        Boolean(
          active.video &&
            (rect.w < (active.video.width & ~1) ||
              rect.h < (active.video.height & ~1) ||
              rect.x > 0 ||
              rect.y > 0),
        );
      updateRender({
        crop: {
          enabled: isActive,
          w: rect.w,
          h: rect.h,
          x: rect.x,
          y: rect.y,
        },
      });
      setCropNote(
        isActive
          ? tr(
              `Найдены чёрные поля: активный кадр ${rect.w}×${rect.h} (смещение ${rect.x}, ${rect.y})`,
              `Black bars detected: active frame ${rect.w}×${rect.h} (offset ${rect.x}, ${rect.y})`,
            )
          : tr("Чёрные поля не обнаружены (полный кадр).", "No black bars detected (full frame)."),
      );
    } catch (e) {
      setCropNote(String(e));
    } finally {
      setDetectingCrop(false);
    }
  };

  const options = advice ? [
    ["suggested_model",advice.suggested_model && render.upscale_enabled && render.chain.length && models.some(m=>m.id===advice.suggested_model && m.installed) ? tr("Модель","Model")+" "+advice.suggested_model : ""],
    ["deinterlace",advice.deinterlace && render.deinterlace!==advice.deinterlace ? tr("Развёртка","Scan")+" "+advice.deinterlace.toUpperCase() : ""],
    ["fix_black_level",advice.fix_black_level ? tr("Чёрный глубже, проверьте детали в тенях","Deeper blacks, check shadow detail") : ""],
    ["dedot",advice.dedot ? "Dedot" : ""],
    ["deband",advice.deband ? tr("Deband. Проверьте текстуру градиентов","Deband. Check gradient texture") : ""],
    ["temporal_fix",advice.temporal_fix ? tr("Temporal Fix. Проверьте движение","Temporal Fix. Check motion") : ""],
  ].filter(([,label])=>label) : [];
  const advisor = <>
    {advising && <button className="btn btn-ghost" type="button" onClick={()=>{cancelAnalysis();setAdvising(false);}}>{tr("Отменить анализ","Cancel analysis")}</button>}
    {advice && <section className="advice-review">
      <strong>{tr("Что заметил анализатор","Source analysis")}</strong>
      <details className="advice-evidence" open={options.length===0 || undefined}><summary>{tr("На чём основан выбор","Why these settings")}</summary>{advice.findings.map((item,i)=><p key={i}>{item}</p>)}</details>
      {media.length>1 && <p>{compatibleBatch
        ? tr("Анализ одной серии. Остальные файлы имеют совместимые параметры. Перед применением проверьте выбор.","One episode sampled. The other files have compatible formats. Review before applying.")+" · "+active?.file_name
        : tr("Форматы различаются. Рекомендации относятся только к выбранному файлу.","Formats differ. Suggestions are for the selected file only.")}</p>}
      {canApply &&
      options.map(([key,label])=><label key={key} className="check-row"><input type="checkbox" checked={!ignored.includes(key)}
        onChange={e=>setIgnored(e.target.checked ? ignored.filter(k=>k!==key) : [...ignored,key])}/>{label}</label>)}
      <div className="seg-row">
        {canApply && options.length>0 && <button type="button" className="btn btn-secondary btn-sm"
          disabled={options.every(([k])=>ignored.includes(k)) || undo?.after===render} onClick={applyAdvice}>{media.length>1?tr("Применить к пакету","Apply to batch")+" · "+media.length:tr("Применить выбранное","Apply selected")}</button>}
        <button type="button" className="btn btn-ghost btn-sm" onClick={()=>setAdvice(null)}>{tr("Закрыть","Dismiss")}</button>
      </div>
    </section>}
    {undo?.after===render && <button type="button" className="btn btn-secondary" onClick={()=>{updateRender(()=>undo.before);setUndo(undefined);}}>{tr("Отменить рекомендации","Undo recommendations")}</button>}
  </>;
  const scanSubfolders = (
    <label className="check-row source-scan">
      <input type="checkbox" role="switch" className="switch-control" checked={settings.recursive_scan}
        onChange={(e) => void updateAppSettings({ ...settings, recursive_scan: e.target.checked })} />
      <span>{tr("Искать во вложенных папках", "Scan subfolders")}</span>
    </label>
  );
  const sourceActions = (
    <div className="source-actions">
      <button type="button" className="btn btn-primary" onClick={() => void pickFiles(false)}>
        <StudioIcon name="render" />{media.length ? tr("Заменить файлы", "Replace files") : tr("Открыть файлы", "Open files")}
      </button>
      <button type="button" className="btn btn-secondary" onClick={() => void pickFolder()}><StudioIcon name="folder" />{tr("Папка сезона", "Season folder")}</button>
      <button type="button" className="btn btn-ghost" onClick={() => void pickSequence()}><StudioIcon name="sequence" />{tr("Секвенция кадров", "Image sequence")}</button>
    </div>
  );
  if (smart && active) return <section className="panel smart-source">
    <div className="smart-identity">
      <div><h2 title={active.path}>{active.file_name}</h2>
        <span className="field-hint">{active.video && `${active.video.width} × ${active.video.height}  /  `}{formatBytes(active.size_bytes,isEn)}</span>
      </div>
      <button type="button" className="btn btn-ghost" onClick={()=>void pickFiles(true)}>{tr("Добавить","Add")}</button>
      <button type="button" className="btn btn-ghost" onClick={()=>void pickFiles(false)}>{tr("Заменить","Replace")}</button>
      <button type="button" className="btn btn-ghost" onClick={clearMedia}>{tr("Очистить","Clear")}</button>
    </div>
    {media.length>1 && <div className="smart-batch">{media.map((m,i)=><button key={m.path} type="button" className="btn btn-ghost" aria-pressed={i===selectedIdx} onClick={()=>setSelectedIdx(i)}>{m.file_name}</button>)}</div>}
    <Season/>
    <div className="smart-stage">
      <button type="button" className="smart-frame" onClick={onReview}>{isTauriEnv()? <MediaCover media={active} large/> : <img src={coast} className="smart-sample" alt=""/>}
        <span><StudioIcon name="render"/>{tr("Сравнить до и после","Compare before and after")}</span>
      </button>
      <div className="smart-target">
        <h3>{tr("Размер результата","Output size")}</h3>
        {(["source","model"] as const).map(size=><button type="button" className="smart-choice" key={size}
          aria-pressed={render.final_size.mode===size && render.upscale_enabled}
          onClick={()=>updateRender({upscale_enabled:true,final_size:{mode:size}})}>
          <i className="size-diagram" aria-hidden="true" data-scale={size==="source"?"original":"double"}/>
          <span>{size==="source"?tr("Сохранить размер","Original size"):tr("Увеличить","Upscale")}
          <small>{size==="source"?tr("Обработка в исходном размере","Finish at original dimensions"):tr("По масштабу модели","Use model scale")}</small></span>
        </button>)}
        {(!render.upscale_enabled || !["source","model"].includes(render.final_size.mode)) && <span className="field-hint">{tr("Свой профиль из Studio","Custom Studio settings")}</span>}
        {!active.is_image && !active.is_cbz && <>
          <label className="check-row"><input type="checkbox" role="switch" className="switch-control" checked={render.rife.enabled}
            onChange={e=>updateRender({rife:{...render.rife,enabled:e.target.checked}})}/>{tr("Плавное движение","Smooth motion")}</label>
          <label className="check-row"><input type="checkbox" role="switch" className="switch-control" checked={render.chunked_resume}
            onChange={e=>updateRender({chunked_resume:e.target.checked})}/>{tr("Сохранять сегменты","Save checkpoints")}</label>
        </>}
      </div>
    </div>
    {probeErrors.map((err,i)=><p key={i} role="alert">{String(err)}</p>)}
    {advisor}
    <Laboratory key={active.path} media={active} onReview={onReview}/>
    {!advising && !advice && !active.is_sequence && !active.is_cbz && <button disabled={running} className="btn btn-secondary" type="button" onClick={()=>void handleAnalyzeSource()}>{tr("Умная диагностика","Smart Advisor")}</button>}
  </section>;
  return (
    <section className="panel source-screen" aria-labelledby="sec-source-title">
      <div className="panel-head" hidden={media.length === 0}>
        <div className="panel-title-wrap">
          <span className="step-badge" aria-hidden="true">01</span>
          <h2 id="sec-source-title" className="panel-title">
            {tr("Файлы для обработки", "Files to process")}
          </h2>
          {media.length > 0 && (
            <span className="panel-sub">
              {tr("Выбрано файлов:", "Selected files:")}{" "}
              <span className="num">{media.length}</span>
            </span>
          )}
        </div>
        <div className="seg-row source-file-actions">
          {media.length > 0 && (
            <>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={preflightBusy}
                onClick={() => void handlePreflight()}
              >
                {preflightBusy
                  ? tr("Проверка…", "Checking…")
                  : tr("Предпроверка пакета", "Batch Pre-Flight")}
              </button>
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => void pickFiles(true)}>
                {tr("Добавить ещё", "Add more")}
              </button>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => {
                  setPreflightRows(null);
                  clearMedia();
                }}
              >
                {tr("Очистить", "Clear")}
              </button>
            </>
          )}
        </div>
      </div>

      <div className="panel-body">
        {!probing && active && <>
          <div className="source-cover">
            <MediaCover media={active} large />
            <div className="source-cover-info">
              <strong title={active.path}>{active.file_name}</strong>
              <div className="seg-row num">
                {active.video && <span>{active.video.width} × {active.video.height}</span>}
                {active.duration_ms != null && !active.is_image && <span>{formatDurationMs(active.duration_ms, isEn)}</span>}
                {active.is_sequence && active.video?.frames != null && <span>
                  {active.video.frames} {tr("кадров", "frames")}
                </span>}
              </div>
            </div>
          </div>
          <div className="source-loaded-controls">{sourceActions}{scanSubfolders}</div>
          {media.length > 1 && <div className="source-mosaic" aria-label={tr("Файлы пакета", "Batch files")}>
            {media.slice(0, 6).map((item, index) => <button type="button" key={item.path} title={item.file_name}
              aria-current={index === selectedIdx ? "true" : undefined} onClick={() => setSelectedIdx(index)}>
              <MediaCover media={item} />
              <span>{item.file_name}</span>
            </button>)}
            {media.length > 6 && <span className="tag num">+{media.length - 6}</span>}
          </div>}
        </>}
        {probing && (
          <div className="skeleton-stack" aria-live="polite" aria-busy="true">
            <div className="field-hint">
              {tr("Анализ потоков через FFprobe…", "Probing streams via FFprobe…")}
            </div>
            <div className="skeleton-line" />
            <div className="skeleton-line" />
          </div>
        )}

        {probeErrors.map((err, idx) => (
          <div key={idx} className="notice notice-error" role="alert">
            <span>{err}</span>
          </div>
        ))}

        {!probing && media.length === 0 && (
          <div
            className="dropzone"
            data-drag={dragActive}
            onDragOver={(e) => {
              e.preventDefault();
              setDragActive(true);
            }}
            onDragLeave={(e) => {
              if (!(e.relatedTarget instanceof Node) || !e.currentTarget.contains(e.relatedTarget)) setDragActive(false);
            }}
            onDrop={(e) => {
              e.preventDefault();
              setDragActive(false);
            }}
          >
            <div className="coast-scene">
              <div className="dropzone-title">
                {tr("Перетащите файлы сюда", "Drop files here")}
              </div>
              <p>{tr("Видео, папки, изображения или тома манги", "Videos, folders, images or manga volumes")}</p>
              {sourceActions}
            </div>
            <div className="import-options">
              {scanSubfolders}
              <span className="field-hint">MKV, MP4, AVI, MOV, WebM, M2TS, VOB, CBZ, PNG, WebP, TIFF, JPG</span>
            </div>
          </div>
        )}

        {!probing && !media.length && <><ProjectShelf/><RecentProjects/><Walkthrough/></>}
        {active&&<Laboratory key={active.path} media={active} onReview={onReview}/>}
        <Season/>
        {!probing && media.length > 1 && (
          <div className="table-wrap">
            <table
              className="data-table"
              aria-label={tr("Список выбранных файлов пакета", "Selected batch files")}
            >
              <thead>
                <tr>
                  <th>{tr("Файл", "File")}</th>
                  <th>{tr("Исходник", "Source")}</th>
                  <th>{tr("Итог для файла", "Target output")}</th>
                  <th>{tr("Частота", "Frame rate")}</th>
                  <th>{tr("Длительность", "Duration")}</th>
                  <th />
                </tr>
              </thead>
              <tbody>
                {media.map((m, i) => {
                  const plan = planning ? quickPlan : plans[i];
                  const pl = plan?.input === m.path ? plan.plan.chain : undefined;
                  const ov = render.episode_overrides?.[m.path];
                  const hasOv = Boolean(ov?.enabled);
                  return (
                    <tr key={m.path} data-selected={i === selectedIdx}>
                      <td title={m.path}>
                        <div className="seg-row" style={{ gap: "var(--space-2xs)" }}>
                          <button
                            type="button"
                            className="row-pick-btn"
                            onClick={() => setSelectedIdx(i)}
                          >
                            <span className="mono-path">{middleEllipsis(m.file_name, 34)}</span>
                          </button>
                          {hasOv && (
                            <span className="tag tag-gold">
                              {tr("Индив.", "Override")}
                            </span>
                          )}
                        </div>
                      </td>
                      <td className="num">
                        {m.video ? `${m.video.width}×${m.video.height}` : tr("нет", "n/a")}
                      </td>
                      <td className="num">
                        {pl ? (
                          <span className="spec-v-gold">
                            {pl.approximate ? "≈" : ""}
                            {pl.final_w}×{pl.final_h}
                          </span>
                        ) : (
                          tr("нет", "n/a")
                        )}
                      </td>
                      <td className="num">
                        {m.video ? formatFps(m.video.fps_num, m.video.fps_den, false, isEn) : tr("нет", "n/a")}
                      </td>
                      <td className="num">{formatDurationMs(m.duration_ms, isEn)}</td>
                      <td>
                        <div className="seg-row" style={{ justifyContent: "flex-end" }}>
                          <button
                            type="button"
                            className="btn btn-secondary btn-sm"
                            onClick={() =>
                              setOverrideOpenPath((cur) => (cur === m.path ? null : m.path))
                            }
                            title={tr(
                              "Индивидуальные настройки только для этой серии (модель, сдвиг звука, дескейл, обрезка)",
                              "Per-episode overrides for this file only (model, audio delay, descale, crop)",
                            )}
                          >
                            {overrideOpenPath === m.path
                              ? tr("Скрыть", "Hide")
                              : tr("Индив.", "Override")}
                          </button>
                          <button
                            type="button"
                            className="btn btn-ghost btn-sm"
                            onClick={() => removeMediaAt(i)}
                            aria-label={tr(
                              `Убрать ${m.file_name} из пакета`,
                              `Remove ${m.file_name} from batch`,
                            )}
                          >
                            {tr("Убрать", "Remove")}
                          </button>
                        </div>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            {overrideOpenPath && (() => {
              const targetMedia = media.find((x) => x.path === overrideOpenPath);
              if (!targetMedia) return null;
              const curOv: EpisodeOverride = render.episode_overrides?.[targetMedia.path] ?? {
                enabled: true,
              };
              const upscaleModels = models.filter((m) => m.kind === "upscale" && m.installed);
              return (
                <div
                  className="notice notice-gold"
                  style={{
                    marginTop: "var(--space-2xs)",
                    flexDirection: "column",
                    alignItems: "stretch",
                    gap: "var(--space-2xs)",
                  }}
                >
                  <div className="field-head" style={{ flexWrap: "wrap" }}>
                    <label className="check-row">
                      <input
                        type="checkbox" role="switch" className="switch-control"
                        checked={curOv.enabled}
                        onChange={(e) =>
                          setEpisodeOverride(targetMedia.path, { enabled: e.target.checked })
                        }
                      />
                      <strong>
                        {tr(
                          `Индивидуальные параметры серии: ${targetMedia.file_name}`,
                          `Per-episode override: ${targetMedia.file_name}`,
                        )}
                      </strong>
                    </label>
                    <div className="seg-row">
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        onClick={() => {
                          setEpisodeOverride(targetMedia.path, null);
                          setOverrideOpenPath(null);
                        }}
                      >
                        {tr("Сбросить для серии", "Reset override")}
                      </button>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() => setOverrideOpenPath(null)}
                      >
                        {tr("Готово", "Done")}
                      </button>
                    </div>
                  </div>
                  <div className="field-grid-3">
                    <div className="field">
                      <span className="field-label">{tr("Модель для серии", "Episode model")}</span>
                      <div className="select-wrap">
                        <GlassSelect
                          value={curOv.model ?? ""}
                          onValueChange={(value) => setEpisodeOverride(targetMedia.path, {
                              enabled: true,
                              model: value || null,
                            })}
                        >
                          <option value="">
                            {tr("Как во всём пакете", "Inherit batch setting")}
                          </option>
                          {upscaleModels.map((mod) => (
                            <option key={mod.id} value={mod.id}>
                              {mod.name}
                            </option>
                          ))}
                        </GlassSelect>
                      </div>
                    </div>
                    <div className="field">
                      <span className="field-label">
                        {tr("Родная высота дескейла (p)", "Pre-descale height (p)")}
                      </span>
                      <input
                        type="number"
                        className="control control-num"
                        style={{ width: "110px" }}
                        min={0}
                        max={1080}
                        step={2}
                        placeholder={tr("По пакету", "Inherit")}
                        value={curOv.descaling_height ?? ""}
                        onChange={(e) =>
                          setEpisodeOverride(targetMedia.path, {
                            enabled: true,
                            descaling_height:
                              e.target.value === "" ? null : Math.max(0, Number(e.target.value) || 0),
                          })
                        }
                      />
                    </div>
                  </div>
                </div>
              );
            })()}
          </div>
        )}

        {!probing && active && (
          <div className={media.length > 1 ? "ledger-row" : undefined}>
            <div className="field-head">
              <div className="mono-path" title={active.path}>
                {middleEllipsis(active.path, 82)}
              </div>
              <div className="seg-row" style={{ flexWrap: "wrap" }}>
                {active.is_cbz && (
                  <span className="tag tag-gold num">
                    {tr(
                      `Том манги CBZ · ${active.pages_count ?? 0} стр.`,
                      `CBZ Manga · ${active.pages_count ?? 0} pages`,
                    )}
                  </span>
                )}
                {active.is_sequence && (
                  <span className="tag tag-gold num">
                    {tr(
                      `Секвенция · ${active.video?.frames ?? 0} кадр.`,
                      `Sequence · ${active.video?.frames ?? 0} frames`,
                    )}
                  </span>
                )}
                {active.is_image && !active.is_cbz && (
                  <span className="tag tag-gold">
                    {active.has_alpha ? tr("Изображение + Alpha", "Image + Alpha") : tr("Изображение", "Image")}
                  </span>
                )}
                {active.season_episode && (
                  <span className="tag num">
                    S{String(active.season_episode[0]).padStart(2, "0")}E
                    {String(active.season_episode[1]).padStart(2, "0")}
                  </span>
                )}
                {isHdr && <span className="tag tag-gold">HDR10</span>}
                {active.video?.vfr && <span className="tag tag-warn">VFR</span>}
                {active.video?.interlaced && (
                  <span className="tag tag-warn">{tr("Чересстрочное", "Interlaced")}</span>
                )}
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={advising}
                  onClick={() => void handleAnalyzeSource()}
                >
                  {advising
                    ? tr("Диагностика…", "Analyzing…")
                    : tr("Умная диагностика", "Smart Advisor")}
                </button>
                <span className="field-hint num">{formatBytes(active.size_bytes, isEn)}</span>
              </div>
            </div>

            {advisor}
            <div className="spec-grid">
              <div className="spec-item">
                <span className="spec-k">{tr("Разрешение", "Resolution")}</span>
                <span className="spec-v-gold">
                  {active.video ? `${active.video.width}×${active.video.height}` : tr("Нет видео", "No video")}
                  {active.video?.sar ? ` (SAR ${active.video.sar})` : ""}
                </span>
              </div>

              {!active.is_image && (
                <div className="spec-item">
                  <span className="spec-k">{tr("Частота кадров", "Frame rate")}</span>
                  <span className="spec-v-gold">
                    {active.video ? formatFps(active.video.fps_num, active.video.fps_den, true, isEn) : tr("нет", "n/a")}
                  </span>
                </div>
              )}

              {!active.is_image && (
                <div className="spec-item">
                  <span className="spec-k">{tr("Длительность", "Duration")}</span>
                  <span className="spec-v-gold">{formatDurationMs(active.duration_ms, isEn)}</span>
                </div>
              )}

              <div className="spec-item">
                <span className="spec-k">
                  {active.is_image ? tr("Формат и цвет", "Format & color") : tr("Видеокодек и цвет", "Video codec & color")}
                </span>
                <span className="spec-v">
                  {active.video
                    ? `${active.video.codec.toUpperCase()} (${active.video.bit_depth} ${tr("бит", "bit")}, ${active.video.pix_fmt})`
                    : tr("нет", "n/a")}
                </span>
              </div>

              {!active.is_image ? (
                <>
                  <div className="spec-item">
                    <span className="spec-k">{tr("Развёртка и режим", "Scan & timing")}</span>
                    <span className="spec-v">
                      {active.video?.vfr
                        ? tr("Переменная частота (VFR)", "Variable rate (VFR)")
                        : tr("Постоянная частота (CFR)", "Constant rate (CFR)")}
                      {active.video?.interlaced
                        ? tr(", чересстрочная", ", interlaced")
                        : tr(", прогрессивная", ", progressive")}
                    </span>
                  </div>

                  <div className="spec-item">
                    <span className="spec-k">{tr("Дорожки и вложения", "Tracks & attachments")}</span>
                    <span className="spec-v">
                      {tr(
                        `Аудио: ${active.audio.length}, субтитры: ${active.subtitles.length}, главы: ${active.chapters}${active.attachments > 0 ? `, шрифтов: ${active.attachments}` : ""}`,
                        `Audio: ${active.audio.length}, subs: ${active.subtitles.length}, chapters: ${active.chapters}${active.attachments > 0 ? `, fonts: ${active.attachments}` : ""}`,
                      )}
                    </span>
                  </div>
                </>
              ) : (
                <div className="spec-item">
                  <span className="spec-k">{tr("Прозрачность (Alpha)", "Alpha transparency")}</span>
                  <span className="spec-v">
                    {active.has_alpha
                      ? tr("Есть (сохраняется при апскейле)", "Present (preserved during upscale)")
                      : tr("Нет (RGB)", "None (RGB)")}
                  </span>
                </div>
              )}
            </div>
          </div>
        )}

        {/* Feature #34: Pre-Flight Season Batch Matrix & Integrity Check */}
        {media.length > 0 && preflightRows && (
          <div className="ledger-row field">
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <div className="seg-row" style={{ flexWrap: "wrap" }}>
                <strong style={{ fontSize: "var(--text-xs)" }}>
                  {tr("Матрица предпроверки пакета", "Batch Pre-Flight Matrix")} (
                  {preflightRows.filter((r) => r.integrity_ok).length}/{preflightRows.length} OK)
                </strong>
                <label className="check-row">
                  <input
                    type="checkbox" role="switch" className="switch-control"
                    checked={preflightDeep}
                    onChange={(e) => setPreflightDeep(e.target.checked)}
                  />
                  <span>
                    {tr(
                      "Глубокая проверка целостности контейнера",
                      "Deep header/tail stream corruption scan",
                    )}
                  </span>
                </label>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={preflightBusy}
                  onClick={() => void handlePreflight()}
                >
                  {preflightBusy ? tr("Сканирование…", "Scanning…") : tr("Перепроверить", "Re-scan")}
                </button>
              </div>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => setPreflightRows(null)}
              >
                {tr("Скрыть матрицу", "Hide matrix")}
              </button>
            </div>
            <div className="table-wrap" style={{ marginTop: "var(--space-2xs)" }}>
              <table className="data-table">
                <thead>
                  <tr>
                    <th>{tr("Эпизод", "Ep")}</th>
                    <th>{tr("Исходник", "Source")}</th>
                    <th>{tr("Выходной файл", "Target output")}</th>
                    <th>{tr("Звук / субтитры / вложения", "Audio / subtitles / attachments")}</th>
                    <th>{tr("Главы OP / ED", "OP / ED")}</th>
                    <th>{tr("Статус", "Status")}</th>
                  </tr>
                </thead>
                <tbody>
                  {preflightRows.map((row, idx) => (
                    <tr key={`${row.file_name}-${idx}`}>
                      <td className="num">{row.episode_tag}</td>
                      <td className="num">{row.source_res}</td>
                      <td className="mono-path" title={row.target_output}>
                        {middleEllipsis(row.target_output, 36)}
                      </td>
                      <td className="num">
                        {row.audio_count} / {row.subtitle_count} / {row.attachment_count}
                      </td>
                      <td className="num">
                        {row.oped_chapters.length > 0 ? row.oped_chapters.join(", ") : "-"}
                      </td>
                      <td>
                        {!row.integrity_ok ? (
                          <span className="tag tag-err" title={row.integrity_error ?? ""}>
                            {row.integrity_error ?? tr("Повреждён", "Corrupt")}
                          </span>
                        ) : row.exists_will_skip ? (
                          <span className="tag tag-gold">{tr("Уже готов (пропуск)", "Exists (skip)")}</span>
                        ) : (
                          <span className="tag tag-ok">{tr("Готов", "Ready")}</span>
                        )}
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        )}

        {/* Feature #43: Sequence FPS selector when input is a numbered frame sequence */}
        {active?.is_sequence && (
          <div className="ledger-row field">
            <div className="slider-row" style={{ flexWrap: "wrap" }}>
              <label htmlFor="seq-fps-input" className="field-label">
                {tr("Частота кадров входной секвенции (FPS):", "Input sequence frame rate (FPS):")}
              </label>
              <input
                id="seq-fps-input"
                type="number"
                className="control control-num"
                style={{ width: "92px" }}
                min={1}
                max={240}
                value={render.sequence_fps}
                onChange={(e) => {
                  const fps = Math.max(1, Math.min(240, Number(e.target.value) || 24));
                  updateRender({ sequence_fps: fps });
                }}
                onBlur={() => {
                  if (active.is_sequence) {
                    void probeSequenceFolder(active.path, render.sequence_fps);
                  }
                }}
              />
              <span className="field-hint">
                {tr(
                  "Нумерованные кадры собираются в 10-битный поток без потерь перед подачей в нейросеть.",
                  "Numbered frames are assembled losslessly into a 10-bit stream prior to neural processing.",
                )}
              </span>
            </div>
          </div>
        )}

        <PanelDeck name="source" labels={[tr("Обрезка","Trim"),tr("Подготовка","Preparation"),tr("Повреждённые кадры","Damaged frames")]}>
        {!active?.is_image && !active?.is_sequence && (
          <WizardDisclosure title={tr("Обрезка по времени и главы", "Trimming and chapters")} hint={tr("Фрагменты и метки глав", "Clips and chapter markers")}>
        {/* Clip Time Range Trimming & Multi-Trim Highlights (video sources only) */}
        <div className="ledger-row field">
          <div className="field-head" style={{ flexWrap: "wrap" }}>
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={render.trim_enabled}
                onChange={(e) => updateRender({ trim_enabled: e.target.checked })}
              />
              <span>
                {tr(
                  "Вырезать фрагмент / склеить хайлайты (Multi-Trim)",
                  "Trim clip / concatenate highlights (Multi-Trim)",
                )}
              </span>
            </label>
            <div className="seg-row" style={{ flexWrap: "wrap" }}>
              {active && (active.chapters_list?.length ?? 0) > 0 && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={extractingOpEd}
                  onClick={() => void handleExtractOpEd()}
                  title={tr(
                    "Извлечь главы OP и ED в отдельные файлы без перекодирования",
                    "Extract OP and ED chapters as standalone lossless clips",
                  )}
                >
                  {extractingOpEd
                    ? tr("Извлечение…", "Extracting…")
                    : tr("Извлечь OP / ED", "Extract OP / ED")}
                </button>
              )}
            </div>
          </div>
          {opEdNote && (
            <span className="field-hint spec-v-gold" style={{ marginTop: "var(--space-3xs)" }}>
              {opEdNote}
            </span>
          )}

          {active && (active.chapters_list?.length ?? 0) > 0 && !active.is_image && (
            <div className="seg-row" style={{ marginTop: "var(--space-3xs)", flexWrap: "wrap" }}>
              <span className="field-hint">{tr("Главы источника:", "Source chapters:")}</span>
              {active.chapters_list!.map((ch) => (
                <button
                  key={ch.index}
                  type="button"
                  className="seg-btn seg-btn-sm"
                  onClick={() =>
                    updateRender({
                      trim_enabled: true,
                      trim_start_sec: Math.round(ch.start_sec * 10) / 10,
                      trim_end_sec: Math.round(ch.end_sec * 10) / 10,
                    })
                  }
                >
                  {ch.role ? `[${ch.role}] ` : ""}
                  {ch.title || `#${ch.index + 1}`} ({formatTimecodeInput(ch.start_sec)}..
                  {formatTimecodeInput(ch.end_sec)})
                </button>
              ))}
            </div>
          )}

          {render.trim_enabled ? (
            <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-2xs)", marginTop: "var(--space-2xs)" }}>
              <div className="field-grid">
                <div className="field">
                  <label htmlFor="trim-start-input" className="field-label">
                    {tr("Начало (ММ:СС или секунды)", "Start time (MM:SS or seconds)")}
                  </label>
                  <div className="slider-row">
                    <input
                      id="trim-start-input"
                      type="text"
                      className="control control-num"
                      style={{ width: "130px" }}
                      placeholder="0:00"
                      value={startDraft}
                      onChange={(e) => setStartDraft(e.target.value)}
                      onBlur={() => {
                        const v = parseTimecodeInput(startDraft);
                        if (v != null) {
                          updateRender({ trim_start_sec: v });
                          setStartDraft(formatTimecodeInput(v));
                        } else {
                          setStartDraft(formatTimecodeInput(render.trim_start_sec));
                        }
                      }}
                    />
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => {
                        const s = render.trim_start_sec || 0;
                        updateRender({ trim_enabled: true, trim_start_sec: s, trim_end_sec: s + 10 });
                      }}
                    >
                      {tr("+10 с тест", "+10 s test")}
                    </button>
                  </div>
                </div>

                <div className="field">
                  <label htmlFor="trim-end-input" className="field-label">
                    {tr("Конец (пусто или 0 = до конца файла)", "End time (blank or 0 = end of file)")}
                  </label>
                  <div className="slider-row" style={{ flexWrap: "wrap" }}>
                    <input
                      id="trim-end-input"
                      type="text"
                      className="control control-num"
                      style={{ width: "130px" }}
                      placeholder={tr("До конца", "To end")}
                      value={endDraft}
                      onChange={(e) => setEndDraft(e.target.value)}
                      onBlur={() => {
                        if (!endDraft.trim() || endDraft.trim() === "0") {
                          updateRender({ trim_end_sec: 0 });
                          setEndDraft("");
                          return;
                        }
                        const v = parseTimecodeInput(endDraft);
                        if (v != null) {
                          updateRender({ trim_end_sec: v });
                          setEndDraft(v > 0 ? formatTimecodeInput(v) : "");
                        } else {
                          setEndDraft(render.trim_end_sec > 0 ? formatTimecodeInput(render.trim_end_sec) : "");
                        }
                      }}
                    />
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => {
                        const curRanges: TimeRange[] = render.multi_trim_ranges ?? [];
                        const baseFirst: TimeRange[] =
                          curRanges.length === 0 && (render.trim_start_sec > 0 || render.trim_end_sec > 0)
                            ? [
                                {
                                  start_sec: render.trim_start_sec,
                                  end_sec: render.trim_end_sec > render.trim_start_sec ? render.trim_end_sec : render.trim_start_sec + 15,
                                },
                              ]
                            : curRanges;
                        const lastEnd = baseFirst.length > 0 ? baseFirst[baseFirst.length - 1].end_sec : 60;
                        updateRender({
                          multi_trim_ranges: [
                            ...baseFirst,
                            { start_sec: lastEnd + 10, end_sec: lastEnd + 25 },
                          ],
                        });
                      }}
                    >
                      {tr("+ Фрагмент склейки", "+ Highlight segment")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() =>
                        updateRender({ trim_start_sec: 0, trim_end_sec: 0, multi_trim_ranges: [] })
                      }
                    >
                      {tr("Сбросить", "Reset")}
                    </button>
                  </div>
                </div>
              </div>

              {(render.multi_trim_ranges?.length ?? 0) > 0 && (
                <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-3xs)" }}>
                  <span className="field-hint">
                    {tr(
                      "Режим Multi-Trim: выбранные отрезки склеиваются в единый ролик перед апскейлом.",
                      "Multi-Trim mode: all listed ranges are concatenated into one continuous video before upscaling.",
                    )}
                  </span>
                  {render.multi_trim_ranges.map((rng, rIdx) => (
                    <div key={rIdx} className="slider-row" style={{ flexWrap: "wrap" }}>
                      <span className="tag num">#{rIdx + 1}</span>
                      <input
                        type="number"
                        className="control control-num"
                        style={{ width: "96px" }}
                        min={0}
                        step={0.5}
                        value={rng.start_sec}
                        aria-label={`Segment ${rIdx + 1} start`}
                        onChange={(e) => {
                          const next = render.multi_trim_ranges.map((x, i) =>
                            i === rIdx ? { ...x, start_sec: Math.max(0, Number(e.target.value) || 0) } : x,
                          );
                          updateRender({ multi_trim_ranges: next });
                        }}
                      />
                      <span className="field-hint">..</span>
                      <input
                        type="number"
                        className="control control-num"
                        style={{ width: "96px" }}
                        min={0}
                        step={0.5}
                        value={rng.end_sec}
                        aria-label={`Segment ${rIdx + 1} end`}
                        onChange={(e) => {
                          const next = render.multi_trim_ranges.map((x, i) =>
                            i === rIdx ? { ...x, end_sec: Math.max(0, Number(e.target.value) || 0) } : x,
                          );
                          updateRender({ multi_trim_ranges: next });
                        }}
                      />
                      <span className="field-hint">{tr("с", "s")}</span>
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        onClick={() =>
                          updateRender({
                            multi_trim_ranges: render.multi_trim_ranges.filter((_, i) => i !== rIdx),
                          })
                        }
                      >
                        {tr("Убрать", "Remove")}
                      </button>
                    </div>
                  ))}
                </div>
              )}
            </div>
          ) : (
            <span className="field-hint">
              {tr(
                "Удобно для рендера отдельного опенинга/эндинга, AMV-фрагмента или быстрой 10-секундной проверки качества в движении.",
                "Ideal for rendering a standalone OP/ED, AMV cut, or a quick 10-second motion quality check.",
              )}
            </span>
          )}
        </div>
          </WizardDisclosure>
        )}

        <WizardDisclosure title={tr("Подготовка исходника", "Source preparation")} hint={tr("Кадрирование, реставрация, исходное разрешение и VFR", "Cropping, restoration, native resolution, and VFR")}>
        {/* Auto-Crop Black Bars + DVD / TV Color & Line Restoration */}
        <div className="ledger-row field-grid">
          <div className="field">
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={render.crop.enabled}
                  onChange={(e) => {
                    const checked = e.target.checked;
                    const sw = active?.video?.width || 1920;
                    const sh = active?.video?.height || 1080;
                    updateRender({
                      crop: {
                        ...render.crop,
                        enabled: checked,
                        w: render.crop.w >= 16 ? render.crop.w : sw,
                        h: render.crop.h >= 16 ? render.crop.h : sh,
                      },
                    });
                  }}
                />
                <span>
                  {tr(
                    "Обрезка чёрных полей (Auto-Crop до нейросети)",
                    "Crop black bars (Auto-Crop before upscale)",
                  )}
                </span>
              </label>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={!active || detectingCrop}
                onClick={() => void handleAutoDetectCrop()}
              >
                {detectingCrop
                  ? tr("Поиск полей…", "Detecting…")
                  : tr("Автоопределение полей", "Auto-detect bars")}
              </button>
            </div>

            {render.crop.enabled ? (
              <div className="slider-row" style={{ marginTop: "var(--space-2xs)", flexWrap: "wrap" }}>
                <input
                  type="number"
                  className="control control-num"
                  style={{ width: "86px" }}
                  min={16}
                  step={2}
                  aria-label={tr("Ширина кадра W", "Crop width W")}
                  value={render.crop.w}
                  onChange={(e) =>
                    updateRender({ crop: { ...render.crop, w: Math.max(16, Number(e.target.value) || 1920) } })
                  }
                />
                <span className="num">×</span>
                <input
                  type="number"
                  className="control control-num"
                  style={{ width: "86px" }}
                  min={16}
                  step={2}
                  aria-label={tr("Высота кадра H", "Crop height H")}
                  value={render.crop.h}
                  onChange={(e) =>
                    updateRender({ crop: { ...render.crop, h: Math.max(16, Number(e.target.value) || 800) } })
                  }
                />
                <span className="field-hint">X:</span>
                <input
                  type="number"
                  className="control control-num"
                  style={{ width: "70px" }}
                  min={0}
                  step={2}
                  aria-label="X"
                  value={render.crop.x}
                  onChange={(e) =>
                    updateRender({ crop: { ...render.crop, x: Math.max(0, Number(e.target.value) || 0) } })
                  }
                />
                <span className="field-hint">Y:</span>
                <input
                  type="number"
                  className="control control-num"
                  style={{ width: "70px" }}
                  min={0}
                  step={2}
                  aria-label="Y"
                  value={render.crop.y}
                  onChange={(e) =>
                    updateRender({ crop: { ...render.crop, y: Math.max(0, Number(e.target.value) || 0) } })
                  }
                />
              </div>
            ) : (
              <span className="field-hint">
                {tr(
                  "Удаляет пустые кино-поля (Letterbox 21:9 или Pillarbox 4:3) до апскейла, ускоряя GPU до 25%.",
                  "Strips empty letterbox (21:9) or pillarbox (4:3) bars before neural upscaling, boosting GPU speed up to 25%.",
                )}
              </span>
            )}
            {cropNote && <span className="field-hint spec-v-gold">{cropNote}</span>}
          </div>

          <div className="field">
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={render.restore.enabled}
                onChange={(e) =>
                  updateRender({ restore: { ...render.restore, enabled: e.target.checked } })
                }
              />
              <span>
                {tr(
                  "Реставрация DVD / ТВ (цвет, радужный муар, чёткость контура)",
                  "DVD / Broadcast color & line-art restoration",
                )}
              </span>
            </label>

            {render.restore.enabled ? (
              <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-2xs)", marginTop: "var(--space-2xs)" }}>
                <div className="seg-row" style={{ flexWrap: "wrap" }}>
                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={render.restore.dedot}
                      onChange={(e) =>
                        updateRender({ restore: { ...render.restore, dedot: e.target.checked } })
                      }
                    />
                    <span>{tr("Убрать радужный муар (Dedot)", "Remove rainbowing (Dedot)")}</span>
                  </label>
                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={render.restore.fix_black_level}
                      onChange={(e) =>
                        updateRender({
                          restore: { ...render.restore, fix_black_level: e.target.checked },
                        })
                      }
                    />
                    <span>{tr("Исправить блёклый чёрный (TV 16-235)", "Fix washed-out black floor")}</span>
                  </label>
                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={render.restore.dehalo}
                      onChange={(e) =>
                        updateRender({ restore: { ...render.restore, dehalo: e.target.checked } })
                      }
                    />
                    <span>{tr("Смягчить ореолы (Dehalo)", "Suppress edge ringing")}</span>
                  </label>
                </div>
                <div className="slider-row">
                  <span className="field-hint" style={{ minWidth: "120px" }}>
                    {tr("Усиление линий:", "Line darken:")} {render.restore.line_darken.toFixed(2)}
                  </span>
                  <input
                    type="range"
                    className="range-input"
                    min={0}
                    max={1}
                    step={0.05}
                    aria-label={tr("Усиление контуров", "Line darkening")}
                    value={render.restore.line_darken}
                    onChange={(e) =>
                      updateRender({
                        restore: { ...render.restore, line_darken: Number(e.target.value) },
                      })
                    }
                  />
                  <span className="field-hint" style={{ minWidth: "110px" }}>
                    {tr("Насыщенность:", "Saturation:")} {render.restore.saturation.toFixed(2)}
                  </span>
                  <input
                    type="range"
                    className="range-input"
                    min={0.7}
                    max={1.4}
                    step={0.05}
                    aria-label={tr("Насыщенность цвета", "Color saturation")}
                    value={render.restore.saturation}
                    onChange={(e) =>
                      updateRender({
                        restore: { ...render.restore, saturation: Number(e.target.value) },
                      })
                    }
                  />
                </div>
              </div>
            ) : (
              <span className="field-hint">
                {tr(
                  "Очистка перекрёстных помех DVD, восстановление глубокого чёрного цвета и деликатное подчёркивание туши до апскейла.",
                  "Cleans composite DVD rainbowing, restores deep black levels, and gently tightens ink lines prior to upscaling.",
                )}
              </span>
            )}
          </div>
        </div>

        {/* Wave 5 (#48 & #49): Native Anime Resolution Descaling + 1080p Credit Mask & True VFR Preservation */}
        {!active?.is_image && !active?.is_sequence && (
          <div className="ledger-row field-grid">
            <div className="field">
              <div className="field-head" style={{ flexWrap: "wrap" }}>
                <span className="field-label">
                  {tr(
                    "Родное разрешение аниме (пре-дескейл 720p..956p внутри 1080p)",
                    "Native Anime Canvas Descaling (720p..956p inside 1080p)",
                  )}
                </span>
                <div className="seg-row" style={{ flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={!active || detectingNative}
                    onClick={() => void handleDetectNativeRes()}
                  >
                    {detectingNative
                      ? tr("Анализ спектра…", "Analyzing…")
                      : tr("Найти родное разрешение", "Detect Native Res")}
                  </button>
                  {[0, 720, 810, 844, 900].map((hVal) => (
                    <button
                      key={hVal}
                      type="button"
                      className="seg-btn seg-btn-sm"
                      data-active={render.descaling_height === hVal}
                      onClick={() => updateRender({ descaling_height: hVal })}
                    >
                      {hVal === 0 ? tr("Выкл", "Off") : `${hVal}p`}
                    </button>
                  ))}
                </div>
              </div>
              <div className="slider-row" style={{ marginTop: "var(--space-3xs)", flexWrap: "wrap" }}>
                <input
                  type="number"
                  className="control control-num"
                  style={{ width: "92px" }}
                  min={0}
                  max={1080}
                  step={2}
                  aria-label={tr("Высота пре-дескейла", "Pre-descale height")}
                  value={render.descaling_height}
                  onChange={(e) =>
                    updateRender({
                      descaling_height: Math.max(0, Math.min(1080, Number(e.target.value) || 0)),
                    })
                  }
                />
                {render.descaling_height >= 360 && (
                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={render.protect_1080p_credits}
                      onChange={(e) => updateRender({ protect_1080p_credits: e.target.checked })}
                    />
                    <span>
                      {tr(
                        "Защитить нативные 1080p-титры маской разности",
                        "Protect crisp 1080p credit/text overlays via difference mask",
                      )}
                    </span>
                  </label>
                )}
              </div>
              {nativeReport ? (
                <span className="field-hint spec-v-gold">{nativeReport.summary}</span>
              ) : (
                <span className="field-hint">
                  {tr(
                    "Многие ТВ/веб-релизы 1080p нарисованы в 810p/844p/900p: возврат к родному холсту до нейросети даёт кристально резкий 4K без мыла.",
                    "Many 1080p TV/web anime are drawn at 810p/844p/900p: descaling to native canvas before neural upscaling yields razor-sharp 4K lines.",
                  )}
                </span>
              )}
            </div>

            <div className="field">
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={render.preserve_vfr}
                  onChange={(e) => updateRender({ preserve_vfr: e.target.checked })}
                />
                <span>
                  {tr(
                    "Сохранять честный VFR (23.976 + 29.97 + 59.94 к/с) + экспорт .timecodes.v2.txt",
                    "Preserve true Variable Frame Rate (VFR) + export .timecodes.v2.txt sidecar",
                  )}
                </span>
              </label>
              <span className="field-hint">
                {tr(
                  "Для DVD/гибридных релизов с переменной частотой кадров сохраняет точные таймкоды пакетов без дёргания панорам (когда RIFE выключен).",
                  "Keeps frame-accurate packet timestamps on hybrid 24/30/60 fps anime releases without judder (active when RIFE is off).",
                )}
              </span>
            </div>
          </div>
        )}

        </WizardDisclosure>
        <WizardDisclosure title={tr("Повреждённые кадры", "Corrupt frames")}>
        {/* Damaged source handling (--on-damage) */}
        <div className="ledger-row field-grid">
          <div className="field">
            <label htmlFor="damage-select" className="field-label">
              {tr("Поведение при битых кадрах источника", "Corrupt frame handling")}
            </label>
            <div className="select-wrap">
              <GlassSelect
                id="damage-select"
                value={render.on_damage}
                onValueChange={(value) => updateRender({ on_damage: value as "fail" | "continue" })}
              >
                <option value="fail">
                  {tr(
                    "Остановить на первом дефекте",
                    "Stop on first corrupt frame",
                  )}
                </option>
                <option value="continue">
                  {tr("Продолжать и скрывать битые кадры", "Continue on corrupt frames")}
                </option>
              </GlassSelect>
            </div>
          </div>
          <div className="field">
            <span className="field-label">
              {tr("Когда включать обход дефектов", "When to bypass stream damage")}
            </span>
            <span className="field-hint">
              {tr(
                "В старых DVD-рипах и ТВ-записях встречаются битые пакеты. В режиме продолжения движок скрывает повреждённый кадр, отмечает время в журнале и доводит кодирование до конца.",
                "Older DVD rips and broadcast captures may contain damaged packets. In continue mode, the engine conceals bad frames, logs timestamps, and completes the encode.",
              )}
            </span>
          </div>
        </div>
        </WizardDisclosure>
        </PanelDeck>
      </div>
    </section>
  );
}
