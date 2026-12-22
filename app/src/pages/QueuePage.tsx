import {Inspection} from "../components/Director";
import {loadPair} from "../components/Screening";
import {ClipPlayer} from "../components/ClipPlayer";
import { motion } from "motion/react";
import { GlassDialog } from "../components/GlassDialog";
import { DiagnosticLog } from "../components/DiagnosticLog";
import { MediaCover } from "../components/MediaCover";
import { PathLabel } from "../components/PathLabel";
import { InterpolationStrip } from "../components/InterpolationStrip";
import { OpticArt, usePreviewTint } from "../components/Optics";
import { SegmentTimeline } from "../components/SegmentTimeline";
import { QueueProbePanel } from "../components/QueueProbePanel";
import { activeIndicator, QueueIndicator } from "../components/QueueIndicator";
import { StudioSignal } from "../components/StudioSignal";
import { StudioIcon } from "../components/StudioIcon";
import { TelemetryScale } from "../components/TelemetryScale";
import { GlassSelect } from "../components/GlassSelect";
import { useCallback, useEffect, useRef, useState, type ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { DEFAULT_RENDER, isTauriEnv, useStudioStore } from "../stores/studioStore";
import { resumeLabel } from "../lib/resume";
import "../styles/queue-report.css";
import { useI18n } from "../i18n";
import { interpolationEngineName } from "../lib/interpolation";
import { useQueueTexturePreview } from "../lib/useQueueTexturePreview";
import {
  formatBytes,
  formatDurationMs, effectiveDurationMsLocal,
  formatFps,
  formatSecs,
  middleEllipsis,
} from "../lib/format";
import type {
  Job,
  JobStatus,
  MediaInfo,
  Profile,
  RenderSettings,
  LanInfo,
  LiveJobFrame,
  LiveWallpaperResult,
  OutputInspection,
  QueuePreviewFrame,
  QueueSnapshot,
  QueueSourceFrame,
  VmafReport,
} from "../types";

// Keep creative choices. A different episode needs fresh paths, timestamps and stream mapping.
function episodePreset(job: Job): RenderSettings {
  const next = structuredClone(job.settings);
  next.output_dir = "";
  next.name_template = DEFAULT_RENDER.name_template;
  next.episode_overrides = {};
  next.crop = { ...DEFAULT_RENDER.crop };
  next.trim_enabled = false;
  next.trim_start_sec = next.trim_end_sec = 0;
  next.multi_trim_ranges = [];
  next.rife.exclude_enabled = false;
  next.rife.exclude_start_sec = next.rife.exclude_end_sec = 0;
  next.rife.exclude_zones = [];
  next.mastering.lut_path = "";
  if (next.mastering.color_profile === "custom_cube") next.mastering.color_profile = "off";
  next.encode.extra = "";
  return next;
}

// Remove the rest of a path-bearing line too. FFmpeg paths may be unquoted and contain spaces.
function privateLog(text: string, job: Job): string {
  // read_job_log returns at most 48 KiB. A truncated first line might start inside a path.
  const lines = new TextEncoder().encode(text).length >= 48 * 1024 ? text.replace(/^[^\n]*/, "[…]") : text;
  const cleaned = lines.replace(/(?:file:\/+|[a-z]:[\\/]|\\\\|\/\/|(?:^|[\s"'])\/(?:home|Users|mnt|tmp)\/)[^\r\n]*/gim, "[…]");
  return [job.file_name, job.input, job.output, job.log_path]
    .reduce<string>((log, value) => value ? log.replaceAll(value, "[…]") : log, cleaned);
}

function JobTools({ compact, children }: { compact: boolean; children: ReactNode }) {
  const { tr } = useI18n();
  if (!compact) return <>{children}</>;
  return (
    <details className="result-tools">
      <summary>{tr("Инспектор, экспорт и действия с заданием", "Inspector, export and job actions")}
        <StudioIcon className="disclosure-arrow" name="chevron" />
      </summary>
      {children}
    </details>
  );
}

function ResultReport({ job }: { job: Job }) {
  const { isEn, tr } = useI18n();
  const source = job.media;
  const out = job.verified_output;
  const video = source.video;
  const elapsed = job.progress?.elapsed_secs;
  const sourceFps = video?.avg_fps_num && video.avg_fps_den
    ? video.avg_fps_num / video.avg_fps_den
    : video?.fps_den ? video.fps_num / video.fps_den : 0;
  const fps = (n: number) => n > 0
    ? n.toLocaleString(isEn ? "en-US" : "ru-RU", { maximumFractionDigits: 3 })
    : "—";
  const rows = [
    ...(video && out ? [
      [tr("Кадр", "Frame"), video.width + "×" + video.height, out.width + "×" + out.height],
      ["FPS", fps(sourceFps), fps(out.fps)],
    ] : []),
    [tr("Размер", "Size"), formatBytes(source.size_bytes, isEn), job.output_size == null ? "—" : formatBytes(job.output_size, isEn)],
    ...(out ? [
      [tr("Аудиодорожки", "Audio tracks"), source.audio.length, out.audio],
      [tr("Субтитры", "Subtitles"), source.subtitles.length, out.subtitles],
      [tr("Главы", "Chapters"), source.chapters, out.chapters],
      [tr("Вложения", "Attachments"), source.attachments, out.attachments],
    ] : []),
  ];
  return (
    <section className="result-report" aria-label={tr("Итог обработки", "Render summary")}>
      <header>
        <h3>{tr("Итог обработки", "Render summary")}</h3>
        {elapsed != null && <span className="num">{tr("Время обработки", "Render time")} {formatSecs(elapsed, isEn)}</span>}
        {job.output_warning ? <span className="result-warning">{job.output_warning}</span> : out ? <strong>{out.deep ? tr("Полная проверка пройдена", "Full check passed") : tr("Быстрая проверка пройдена", "Quick check passed")}</strong>
          : <span>{tr("Данных проверки нет", "No verification data")}</span>}
      </header>
      <table>
        <thead><tr><th scope="col">{tr("Параметр", "Property")}</th><th scope="col">{tr("Исходник", "Source")}</th><th scope="col">{tr("Результат", "Output")}</th></tr></thead>
        <tbody>
          {rows.map(([name, before, after]) => (
            <tr key={name}>
              <th scope="row">{name}</th>
              <td className="num">{before}</td>
              <td className="num" data-changed={before !== after}>{after}</td>
            </tr>
          ))}
        </tbody>
      </table>
      {(job.backend || job.native_status) && <p>{[job.backend, job.native_status].filter(Boolean).join(" / ")}</p>}
      {!!job.damage_spots && <p className="result-warning">{tr("Повреждённые участки", "Damaged sections")} — {job.damage_spots}</p>}
      {job.note && <p>{job.note}</p>}
    </section>
  );
}

function statusLabel(st: JobStatus, en: boolean): { text: string; cls: string } {
  switch (st) {
    case "running":
      return { text: en ? "Running" : "Выполняется", cls: "tag tag-gold" };
    case "done":
      return { text: en ? "Done" : "Готово", cls: "tag tag-ok" };
    case "failed":
      return { text: en ? "Failed" : "Ошибка", cls: "tag tag-err" };
    case "cancelled":
      return { text: en ? "Cancelled" : "Отменено", cls: "tag tag-warn" };
    default:
      return { text: en ? "Queued" : "В очереди", cls: "tag" };
  }
}

function makeDemoSourceSvg(sw: number, sh: number, ptsMs: number, en: boolean): QueueSourceFrame {
  const timeStr = formatDurationMs(ptsMs, en);
  const srcCaption = en ? `Source ${sw}×${sh} (${timeStr})` : `Исходник ${sw}×${sh} (${timeStr})`;
  const srcSvg = `<svg xmlns="http://www.w3.org/2000/svg" width="${sw}" height="${sh}" viewBox="0 0 960 540">
    <defs>
      <linearGradient id="qbg1" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color="#171625"/>
        <stop offset="100%" stop-color="#2a1a2e"/>
      </linearGradient>
      <filter id="qsoft"><feGaussianBlur stdDeviation="2.2"/></filter>
    </defs>
    <rect width="960" height="540" fill="url(#qbg1)"/>
    <g filter="url(#qsoft)">
      <circle cx="480" cy="248" r="132" fill="none" stroke="#f4e6b2" stroke-width="6"/>
      <path d="M325 382 L480 124 L635 382 Z" fill="none" stroke="#ff3b5c" stroke-width="7"/>
      <text x="480" y="458" text-anchor="middle" fill="#dcd8e8" font-family="sans-serif" font-size="25">${srcCaption}</text>
    </g>
  </svg>`;
  return {
    pts_ms: ptsMs,
    source: `data:image/svg+xml;utf8,${encodeURIComponent(srcSvg)}`,
    src_width: sw,
    src_height: sh,
  };
}

function makeDemoQueueFrame(job: Job, sec: number, en: boolean): QueuePreviewFrame {
  const sw = job.media.video?.width || 1920;
  const sh = job.media.video?.height || 1080;
  const ow = job.settings.upscale_enabled ? sw * 2 : sw;
  const oh = job.settings.upscale_enabled ? sh * 2 : sh;
  const durMs = job.media.duration_ms || 1_420_000;
  const ptsMs = Math.round(sec * 1000);
  const timeStr = formatDurationMs(ptsMs, en);
  const srcPart = makeDemoSourceSvg(sw, sh, ptsMs, en);

  const outCaption = !job.settings.upscale_enabled && job.settings.rife.enabled
    ? en
      ? `RIFE 60 fps ${ow}×${oh} 1× (${timeStr})`
      : `RIFE 60 к/с ${ow}×${oh} 1× (${timeStr})`
    : en
      ? `Processed ${ow}×${oh} (${timeStr})`
      : `Готовый результат ${ow}×${oh} (${timeStr})`;

  const outSvg = `<svg xmlns="http://www.w3.org/2000/svg" width="${ow}" height="${oh}" viewBox="0 0 960 540">
    <defs>
      <linearGradient id="qbg2" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color="#171625"/>
        <stop offset="100%" stop-color="#2a1a2e"/>
      </linearGradient>
    </defs>
    <rect width="960" height="540" fill="url(#qbg2)"/>
    <circle cx="480" cy="248" r="132" fill="none" stroke="#fff0c9" stroke-width="4.2"/>
    <path d="M325 382 L480 124 L635 382 Z" fill="none" stroke="#ff244a" stroke-width="4.8"/>
    <text x="480" y="458" text-anchor="middle" fill="#ffffff" font-family="sans-serif" font-size="25" font-weight="700">${outCaption}</text>
  </svg>`;

  return {
    pts_ms: ptsMs,
    duration_ms: durMs,
    source: srcPart.source,
    output: `data:image/svg+xml;utf8,${encodeURIComponent(outSvg)}`,
    src_width: sw,
    src_height: sh,
    out_width: ow,
    out_height: oh,
  };
}

function DemoLiveMotionStage({
  job,
  liveFrame,
  en,
}: {
  job: Job;
  liveFrame: LiveJobFrame | null;
  en: boolean;
}) {
  const fpsLabel = liveFrame
    ? formatFps(liveFrame.out_fps_num, liveFrame.out_fps_den, false, en)
    : "60 fps";
  const w = liveFrame?.out_width ?? 1920;
  const h = liveFrame?.out_height ?? 1080;

  return (
    <div className="preview-stage">
      <svg
        className="preview-layer"
        viewBox="0 0 960 540"
        xmlns="http://www.w3.org/2000/svg"
        role="img"
        aria-label={en ? "Live interpolated motion preview" : "Живой показ интерполяции движения"}
      >
        <defs>
          <linearGradient id="mbg" x1="0" y1="0" x2="1" y2="1">
            <stop offset="0%" stopColor="#171625" />
            <stop offset="100%" stopColor="#2a1a2e" />
          </linearGradient>
        </defs>
        <rect width="960" height="540" fill="url(#mbg)" />
        <circle cx="480" cy="242" r="128" fill="none" stroke="#fff0c9" strokeWidth="4" />
        <path d="M330 375 L480 122 L630 375 Z" fill="none" stroke="#ff244a" strokeWidth="4.5" />
        <circle cx="480" cy="242" r="18" fill="#ff244a" stroke="#fff0c9" strokeWidth="3">
          <animateTransform
            attributeName="transform"
            type="rotate"
            from="0 480 242"
            to="360 480 242"
            dur="2.8s"
            repeatCount="indefinite"
          />
          <animate attributeName="cx" values="352;608;352" dur="2.2s" repeatCount="indefinite" />
        </circle>
        <text
          x="480"
          y="452"
          textAnchor="middle"
          fill="#ffffff"
          fontFamily="sans-serif"
          fontSize="24"
          fontWeight="700"
        >
          {en
            ? `LIVE Motion Stream (${fpsLabel}, ${w}×${h})`
            : `Живой поток движения (${fpsLabel}, ${w}×${h})`}
        </text>
        <text
          x="480"
          y="486"
          textAnchor="middle"
          fill="#f4e6b2"
          fontFamily="sans-serif"
          fontSize="18"
        >
          {job.summary}
        </text>
      </svg>
      <span className="preview-corner preview-corner-right num">
        LIVE · {w}×{h} ({fpsLabel})
      </span>
    </div>
  );
}

type LiveMotionClip = { url: string; mode: "direct" | "d3d11" | "cpu" };

function canPlayPreview(url: string): Promise<boolean> {
  const video = document.createElement("video");
  video.muted = true;
  video.preload = "auto";
  return new Promise((resolve) => {
    const finish = (ok: boolean) => {
      clearTimeout(timer);
      video.onloadeddata = null;
      video.onerror = null;
      video.removeAttribute("src");
      video.load();
      resolve(ok);
    };
    const timer = setTimeout(() => finish(false), 3500);
    video.onloadeddata = () => finish(true);
    video.onerror = () => finish(false);
    video.src = url;
  });
}

function EpisodeDialog({ job, action, onClose, onSaved }: {
  job: Job;
  action: "save" | "next";
  onClose: () => void;
  onSaved: () => void;
}) {
  const { tr } = useI18n();
  const [name, setName] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState("");
  const saving = action === "save";
  const title = saving ? tr("Сохранить профиль", "Save profile") : tr("Следующая серия", "Next episode");
  const submit = async () => {
    if (busy) return;
    setBusy(true);
    setError("");
    try {
      const store = useStudioStore.getState();
      const render = episodePreset(job);
      if (saving) {
        const label = name.trim();
        if (!label || store.profiles.some((p) => p.name.toLowerCase() === label.toLowerCase())) {
          setError(tr("Введите новое название профиля.", "Enter a new profile name."));
          return;
        }
        const profiles = isTauriEnv()
          ? await invoke<Profile[]>("save_profile", { name: label, render })
          : [...store.profiles, { name: label, render, builtin: false }];
        store.setProfilesList(profiles);
        onSaved();
        onClose();
        return;
      }
      if (store.probing || store.trackApproval) {
        setError(tr("Сначала завершите проверку исходников в мастере.", "Finish reviewing sources in Render first."));
        return;
      }
      const path = await open({ title, multiple: false, filters: [{
        name: tr("Видео", "Video"),
        extensions: ["mkv", "mp4", "m4v", "mov", "avi", "webm", "ts", "m2ts", "mts", "wmv", "flv", "mpg", "mpeg", "vob", "ogv"],
      }] });
      if (!path) return;
      // Only replace the draft after the new input has been opened successfully.
      const { media, errors } = await invoke<{ media: MediaInfo[]; errors: string[] }>("probe_paths", { inputs: [path], recursive: false });
      if (errors.length || media.length !== 1 || !media[0].video || media[0].is_image) {
        setError(errors.join("\n") || tr("Выберите видеофайл.", "Choose a video file."));
        return;
      }
      const current = useStudioStore.getState();
      if (current.media !== store.media || current.render !== store.render || current.probing || current.trackApproval || current.activeTab !== store.activeTab) {
        setError(tr("Черновик изменился. Выберите файл ещё раз.", "The draft changed. Pick the file again."));
        return;
      }
      current.clearMedia();
      useStudioStore.setState({ media });
      current.setWizardStep(0);
      current.loadRenderSettings(render);
      onClose();
    } catch (reason) {
      setError(String(reason));
    } finally {
      setBusy(false);
    }
  };
  return (
    <GlassDialog title={title} closeLabel={tr("Закрыть", "Close")} onClose={() => { if (!busy) onClose(); }}>
      <form className="episode-form" onSubmit={(event) => { event.preventDefault(); void submit(); }}>
        <p>{tr("Сохраним параметры обработки без путей, обрезки, привязок к дорожкам, внешнего LUT и дополнительных команд кодера.", "Reuse processing settings without paths, cuts, crops, track assignments, external LUT or custom encoder arguments.")}</p>
        {saving ? <label>{tr("Название профиля", "Profile name")}
          <input className="control" required maxLength={96} value={name} onChange={(e) => setName(e.target.value)} />
        </label> : <p>{tr("Выбранное видео заменит черновик в мастере. Проверьте дорожки и свободное место перед запуском. Очередь останется без изменений.", "The selected video will replace your Render draft. Review tracks and disk space before starting. The queue stays unchanged.")}</p>}
        {error && <span role="alert">{error}</span>}
        <div className="seg-row">
          <button type="button" className="btn btn-ghost" disabled={busy} onClick={onClose}>{tr("Отмена", "Cancel")}</button>
          <button type="submit" className="btn btn-primary" disabled={busy || (saving && !name.trim())}>
            {busy ? tr("Подождите…", "Please wait…") : saving ? tr("Сохранить", "Save") : tr("Выбрать видео", "Choose video")}
          </button>
        </div>
      </form>
    </GlassDialog>
  );
}

export function QueuePage() {
  const { isEn, tr } = useI18n();
  const queue = useStudioStore((s) => s.queue);
  const liveFrames = useStudioStore((s) => s.liveFrames);
  const settings = useStudioStore((s) => s.settings);
  const currentRender = useStudioStore((s) => s.render);
  const updateAppSettings = useStudioStore((s) => s.updateAppSettings);
  const toggleQueuePause = useStudioStore((s) => s.toggleQueuePause);
  const loadRenderSettings = useStudioStore((s) => s.loadRenderSettings);
  const setTab = useStudioStore((s) => s.setTab);
  const [episode, setEpisode] = useState<{ job: Job; action: "save" | "next" } | null>(null);
  const [logPreview, setLogPreview] = useState<string | null>(null);
  const pausedBy = [...new Set(queue.pause_reasons ?? [])];
  const manual = pausedBy.length ? pausedBy.includes("manual") : Boolean(queue.paused);
  const pauseAction = manual
    ? (pausedBy.length > 1 ? tr("Снять ручную паузу", "Release manual hold") : tr("Продолжить", "Resume"))
    : queue.paused ? tr("Удерживать паузу", "Keep paused") : tr("Пауза GPU", "Pause GPU");
  const pauseMessages: Record<string, string> = {
    manual: tr("Ручная пауза. Для продолжения снимите её.", "Manual hold. Release it to continue."),
    game: tr("Игра активна. Пауза снимется после выхода из игры.", "Game detected. Close the game to release this pause."),
    disk: tr(`На диске должно быть свободно не менее ${settings.low_disk_guard_gb} ГБ. Проверка повторится автоматически.`,
      `At least ${settings.low_disk_guard_gb} GB must be free on the drive. The app will check again automatically.`),
    thermal: tr("Порог температуры GPU достигнут. Пауза 0,75 с.", "GPU temperature threshold reached. Pausing for 0.75 s."),
  };

  const [openLogId, setOpenLogId] = useState<string | null>(null);
  const [logContent, setLogContent] = useState<string>("");
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [confirmCancelId, setConfirmCancelId] = useState<string | null>(null);
  const [queueError, setQueueError] = useState<string | null>(null);
  const [retrying,setRetrying]=useState(false);
  const [queueToast, setQueueToast] = useState<string | null>(null);

  const [lanOpen, setLanOpen] = useState(false);
  const [lanInfo, setLanInfo] = useState<LanInfo | null>(null);
  const [lanMessage, setLanMessage] = useState("");
  const [inspectedId, setInspectedId] = useState<string | null>(null);
  const [inspection, setInspection] = useState<OutputInspection | null>(null);
  const [inspectLoading, setInspectLoading] = useState(false);

  const [releaseSheetJobId, setReleaseSheetJobId] = useState<string | null>(null);
  const [releaseSheetFmt, setReleaseSheetFmt] = useState<"markdown" | "bbcode" | "html">("markdown");
  const [releaseSheetText, setReleaseSheetText] = useState<string>("");
  const [releaseSheetLoading, setReleaseSheetLoading] = useState<boolean>(false);
  const [releaseSheetCopied, setReleaseSheetCopied] = useState<boolean>(false);
  const [liveWallBusyId, setLiveWallBusyId] = useState<string | null>(null);
  const [vmafBusyId, setVmafBusyId] = useState<string | null>(null);
  const [vmafReports, setVmafReports] = useState<Record<string, VmafReport>>({});
  const [mpvBusyId, setMpvBusyId] = useState<string | null>(null);

  // Without a pinned result, follow the active job.
  const [pinnedJobId, setPinnedJobId] = useState<string | null>(null);

  // Real-time in-progress preview state (for status === "running")
  const [runMode, setRunMode] = useState<"frame" | "split" | "motion">("frame");
  const [frozenFrame, setFrozenFrame] = useState<LiveJobFrame | null>(null);
  const [runSource, setRunSource] = useState<QueueSourceFrame | null>(null);
  const [runMotion, setRunMotion] = useState<LiveMotionClip | null>(null);
  const [runMotionLoading, setRunMotionLoading] = useState<boolean>(false);
  const [runMotionStatus, setRunMotionStatus] = useState<string | null>(null);
  const [autoRefreshMotion, setAutoRefreshMotion] = useState<boolean>(true);
  const [preferTexture, setPreferTexture] = useState(true);
  const textureHost = useRef<HTMLDivElement>(null);
  const [liveSplitPct, setLiveSplitPct] = useState<number>(50);

  // Completed job preview state (for status === "done")
  const [doneMode, setDoneMode] = useState<"after" | "split" | "clip" | "pair">("after");
  const [doneSec, setDoneSec] = useState<number>(5);
  const scrubbing=useRef(false);
  const syncScreening=useCallback((pos:number)=>{if(!scrubbing.current)setDoneSec(pos)},[]);
  const [doneFrame, setDoneFrame] = useState<QueuePreviewFrame | null>(null);
  const [clipPair,setClipPair]=useState<{urls:[string,string];start:number}>();
  const [doneClipUrl, setDoneClipUrl] = useState<string | null>(null);
  const [doneLoading, setDoneLoading] = useState<boolean>(false);
  const [doneError, setDoneError] = useState<string | null>(null);

  const stageRef = useRef<HTMLDivElement | null>(null);
  const { sample: sampleFrameTint } = usePreviewTint(stageRef);
  const [pickedTriplet, setPickedTriplet] = useState<{ job: string; sec: number; image: string; label: string; time: number } | null>(null);
  const draggingRef = useRef<boolean>(false);
  const lastSrcFetchAtRef = useRef<number>(0);
  const lastSrcPtsRef = useRef<number>(-1);
  const motionBusyRef = useRef<boolean>(false);
  const motionGeneration = useRef(0);
  const motionCurrent = useRef<LiveMotionClip | null>(null);
  const motionPending = useRef<LiveMotionClip | null>(null);
  const motionDirect = useRef<"unknown" | "enabled" | "disabled">("unknown");

  const runningJob = queue.jobs.find((j) => j.status === "running") ?? null;
  const doneJobs = queue.jobs.filter((j) => j.status === "done");

  const pinnedDone = pinnedJobId ? doneJobs.find((j) => j.id === pinnedJobId) ?? null : null;
  const isShowingRunning = Boolean(runningJob && !pinnedDone);
  const activeDone = pinnedDone;
  const pickedInterpolation = pickedTriplet?.job === activeDone?.id && pickedTriplet?.sec === doneSec ? pickedTriplet : null;

  useEffect(() => {
    if (!activeDone || !settings.queue_live_preview) return;
    document.getElementById("queue-live-title")?.closest("section")?.scrollIntoView({ block: "start" });
  }, [activeDone?.id, settings.queue_live_preview]);

  const streamFrame = runningJob ? liveFrames[runningJob.id] ?? null : null;
  const displayedRunFrame = frozenFrame ?? streamFrame;

  // Whenever a new running job starts, focus live stream and pick the most helpful initial mode
  useEffect(() => {
    if (!runningJob) {
      setFrozenFrame(null);
      setRunSource(null);
      setRunMotionStatus(null);
      lastSrcPtsRef.current = -1;
      return;
    }
    setPinnedJobId(null);
    setFrozenFrame(null);
    setRunSource(null);
    setRunMotionStatus(null);
    lastSrcPtsRef.current = -1;
    setRunMode(isTauriEnv() || (!runningJob.settings.upscale_enabled && runningJob.settings.rife.enabled) ? "motion" : "frame");
  }, [runningJob?.id]);

  // Immediately hydrate latest live frame on tab open or toggle ON mid-encode, and poll during VS-DRBA pre-pass
  useEffect(() => {
    if (!settings.queue_live_preview) {
      setRunMotionStatus(null);
      return;
    }
    if (!runningJob || !isTauriEnv()) return;

    let cancelled = false;
    const pullFrame = () => {
      void invoke<LiveJobFrame | null>("get_live_job_frame", { jobId: runningJob.id })
        .then((fr) => {
          if (!cancelled && fr) {
            useStudioStore.setState((st) => ({
              liveFrames: { ...st.liveFrames, [fr.job_id]: fr },
            }));
          }
        })
        .catch(() => {});
    };

    if (!streamFrame) {
      pullFrame();
    }
    if (runningJob.progress?.stage === "vsdrba" && !frozenFrame) {
      const iv = setInterval(pullFrame, 2500);
      return () => {
        cancelled = true;
        clearInterval(iv);
      };
    }
    return () => {
      cancelled = true;
    };
  }, [
    runningJob?.id,
    runningJob?.progress?.stage,
    runningJob?.progress?.frame,
    settings.queue_live_preview,
    streamFrame,
    frozenFrame,
  ]);

  // Keep matching Before source frame synced during active Live Split mode (throttled on CPU)
  useEffect(() => {
    if (
      !settings.queue_live_preview ||
      !isShowingRunning ||
      !runningJob ||
      runMode !== "split" ||
      !displayedRunFrame
    ) {
      return;
    }
    if (draggingRef.current) return;

    const ptsMs = displayedRunFrame.pts_ms;
    if (lastSrcPtsRef.current === ptsMs && runSource) return;

    if (!isTauriEnv()) {
      const sw = runningJob.media.video?.width ?? 1920;
      const sh = runningJob.media.video?.height ?? 1080;
      setRunSource(makeDemoSourceSvg(sw, sh, ptsMs, isEn));
      lastSrcPtsRef.current = ptsMs;
      return;
    }

    const nowMs = Date.now();
    const waitMs = Math.max(0, 1500 - (nowMs - lastSrcFetchAtRef.current));
    const timer = setTimeout(() => {
      if (draggingRef.current) return;
      lastSrcFetchAtRef.current = Date.now();
      lastSrcPtsRef.current = ptsMs;
      void invoke<QueueSourceFrame>("queue_source_frame", {
        jobId: runningJob.id,
        sec: Math.max(0, ptsMs / 1000),
        maxWidth: 1920,
      })
        .then((res) => setRunSource(res))
        .catch(() => {});
    }, waitMs);

    return () => clearTimeout(timer);
  }, [
    settings.queue_live_preview,
    isShowingRunning,
    runningJob?.id,
    runMode,
    displayedRunFrame?.pts_ms,
    isEn,
    runSource,
  ]);

  const fetchLiveMotion = useCallback(async (jobId: string, immediate = false) => {
    if (!isTauriEnv() || motionBusyRef.current) return;
    motionBusyRef.current = true;
    const generation = motionGeneration.current;
    setRunMotionLoading(true);
    try {
      const requestClip = async (preferDirect: boolean): Promise<LiveMotionClip> => {
        const payload = await invoke<ArrayBuffer | number[]>("queue_live_clip", { jobId, durationSec: 3.0, preferDirect });
        const bytes = payload instanceof ArrayBuffer ? new Uint8Array(payload) : Uint8Array.from(payload);
        if (bytes.length < 2) throw new Error("Empty live clip");
        return {
          url: URL.createObjectURL(new Blob([bytes.slice(1)], { type: "video/mp4" })),
          mode: bytes[0] === 2 ? "direct" : bytes[0] === 1 ? "d3d11" : "cpu",
        };
      };
      let clip = await requestClip(motionDirect.current !== "disabled");
      if (motionGeneration.current === generation && clip.mode === "direct" && motionDirect.current === "unknown") {
        const playable = await canPlayPreview(clip.url);
        if (motionGeneration.current !== generation) { URL.revokeObjectURL(clip.url); return; }
        motionDirect.current = playable ? "enabled" : "disabled";
        if (!playable) {
          URL.revokeObjectURL(clip.url);
          clip = await requestClip(false);
        }
      }
      if (motionGeneration.current !== generation) { URL.revokeObjectURL(clip.url); return; }
      if (motionPending.current) URL.revokeObjectURL(motionPending.current.url);
      motionPending.current = null;
      if (immediate || !motionCurrent.current) {
        motionCurrent.current = clip;
        setRunMotion(clip);
      } else {
        motionPending.current = clip;
      }
      setRunMotionStatus(null);
    } catch (e) {
      if (motionGeneration.current === generation) setRunMotionStatus(String(e));
    } finally {
      motionBusyRef.current = false;
      if (motionGeneration.current === generation) setRunMotionLoading(false);
    }
  }, []);

  const liveMotionJob = settings.queue_live_preview && isShowingRunning && runMode === "motion" ? runningJob?.id : undefined;
  const { usingTexture, covered: textureCovered } = useQueueTexturePreview(
    isTauriEnv() ? liveMotionJob : undefined, preferTexture, textureHost,
  );

  useEffect(() => {
    setRunMotion(null);
    setRunMotionLoading(false);
    setRunMotionStatus(null);
    return () => {
      motionGeneration.current++;
      motionCurrent.current = null;
      motionDirect.current = "unknown";
      if (motionPending.current) URL.revokeObjectURL(motionPending.current.url);
      motionPending.current = null;
    };
  }, [liveMotionJob]);

  useEffect(() => () => {
    if (runMotion) URL.revokeObjectURL(runMotion.url);
  }, [runMotion]);

  useEffect(() => {
    if (!liveMotionJob || usingTexture || textureCovered || !isTauriEnv()) return;
    if (!motionCurrent.current) void fetchLiveMotion(liveMotionJob);
    let lastRequest = performance.now();
    const iv = setInterval(() => {
      const interval = motionCurrent.current ? 3000 : 1200;
      if ((!autoRefreshMotion && motionCurrent.current) || motionPending.current ||
        performance.now() - lastRequest < interval) return;
      lastRequest = performance.now();
      void fetchLiveMotion(liveMotionJob);
    }, 400);
    return () => clearInterval(iv);
  }, [liveMotionJob, usingTexture, textureCovered, autoRefreshMotion, fetchLiveMotion]);

  const syncQueue = (snap: QueueSnapshot) => {
    useStudioStore.setState({ queue: snap });
  };

  const callQueue = async (cmd: string, args?: Record<string, unknown>) => {
    if (!isTauriEnv()) {
      const cur = useStudioStore.getState().queue;
      if (cmd === "queue_clear_finished") {
        syncQueue({
          ...cur,
          jobs: cur.jobs.filter((j) => j.status === "queued" || j.status === "running"),
        });
      } else if (cmd==="queue_retry") {
        syncQueue({...cur,jobs:cur.jobs.map(j=>j.id===args?.id?{...j,status:"queued",progress:null,error:null,output_warning:null,verified_output:null}:j)});
      } else if (cmd === "queue_remove" && typeof args?.id === "string") {
        syncQueue({ ...cur, jobs: cur.jobs.filter((j) => j.id !== args.id) });
      } else if (cmd === "queue_cancel" && typeof args?.id === "string") {
        const nextJobs: Job[] = cur.jobs.map((j) =>
          j.id === args.id ? { ...j, status: "cancelled", progress: null } : j,
        );
        const anyRunning = nextJobs.some((j) => j.status === "running");
        syncQueue({ ...cur, running: anyRunning, jobs: nextJobs });
      } else if (cmd === "queue_start") {
        syncQueue({
          ...cur,
          running: false,
          jobs: cur.jobs.map((j) =>
            j.status === "queued"
              ? { ...j, status: "done", output_size: 2_845_104_128, native_status: "Native GPU" }
              : j,
          ),
        });
      }
      return;
    }
    setQueueError(null);
    try {
      await invoke(cmd, args);
    } catch (e) {
      setQueueError(String(e));
    }
  };

  const previewVersion = useRef(0);
  const loadDonePreview = useCallback(
    async (job: Job, targetSec: number, mode: "after" | "split" | "clip" | "pair") => {
      const request = ++previewVersion.current;
      setClipPair(undefined);
      if (!isTauriEnv()) {
        setDoneError(null);
        setDoneClipUrl(null);
        setDoneFrame(makeDemoQueueFrame(job, targetSec, isEn));
        return;
      }
      setDoneLoading(true);
      setDoneError(null);
      try {
        if (mode === "pair") {
          const start=Math.min(targetSec,Math.max(0,((effectiveDurationMsLocal(job.settings,job.media)??6000)/1000)-.12));
          const urls=await loadPair(job.id,start);
          if(previewVersion.current===request)setClipPair({urls,start});
        } else if (mode === "clip") {
          const url = await invoke<string>("queue_preview_clip", {
            jobId: job.id,
            sec: targetSec,
            durationSec: 6.0,
          });
          if (previewVersion.current === request) setDoneClipUrl(url);
        } else {
          setDoneClipUrl(null);
          const fr = await invoke<QueuePreviewFrame>("queue_preview_frame", {
            jobId: job.id,
            sec: targetSec,
            withSource: mode === "split",
            maxWidth: 1920,
          });
          if (previewVersion.current === request) setDoneFrame(fr);
        }
      } catch (e) {
        if (previewVersion.current === request) setDoneError(String(e));
      } finally {
        if (previewVersion.current === request) setDoneLoading(false);
      }
    },
    [isEn],
  );

  // Auto-load completed output preview when idle (or when user pins a completed job)
  useEffect(() => {
    previewVersion.current++;
    setDoneLoading(false);
    setDoneFrame(null);
    setDoneClipUrl(null);
    setDoneError(null);
    if (!settings.queue_live_preview || !activeDone || isShowingRunning) {
      return;
    }
    if (activeDone.media.is_image) {
      const safeMode = (doneMode === "clip" || doneMode === "pair") ? "after" : doneMode;
      if (doneMode === "clip" || doneMode === "pair") setDoneMode("after");
      setDoneSec(0);
      void loadDonePreview(activeDone, 0, safeMode);
      return;
    }
    const durSec = activeDone.media.duration_ms
      ? Math.max(0.2, (effectiveDurationMsLocal(activeDone.settings,activeDone.media)??activeDone.media.duration_ms) / 1000)
      : 60;
    const defaultSec = Math.min(12, Math.max(0, Math.round(durSec * 0.15 * 10) / 10));
    setDoneSec(defaultSec);
    void loadDonePreview(activeDone, defaultSec, doneMode);
  }, [activeDone?.id, isShowingRunning, settings.queue_live_preview, loadDonePreview]);

  const handleDoneModeSwitch = (nextMode: "after" | "split" | "clip" | "pair") => {
    setDoneMode(nextMode);
    if (activeDone && settings.queue_live_preview) {
      void loadDonePreview(activeDone, doneSec, nextMode);
    }
  };

  const compareResult = (job: Job) => {
    setPickedTriplet(null);
    if (activeDone?.id === job.id && settings.queue_live_preview) {
      handleDoneModeSwitch("split");
      document.getElementById("queue-live-title")?.closest("section")?.scrollIntoView({ block: "start" });
    } else {
      setDoneMode("split");
      setPinnedJobId(job.id);
      if (!settings.queue_live_preview) {
        void updateAppSettings({ ...settings, queue_live_preview: true }).catch((e) => setQueueError(String(e)));
      }
    }
  };

  const exportLog = async () => {
    if (!logPreview) return;
    try {
      const path = await save({
        title: tr("Сохранить журнал", "Save log"),
        defaultPath: "studio-diagnostics.txt",
        filters: [{ name: tr("Текст", "Text"), extensions: ["txt"] }],
      });
      if (!path) return;
      if (!/\.txt$/i.test(path)) throw new Error(tr("Выберите файл .txt", "Choose a .txt file"));
      await invoke("save_text_file", { path, content: logPreview });
      setLogPreview(null);
      flashToast(tr("Журнал сохранён", "Log saved"));
    } catch (e) {
      setQueueError(String(e));
      setLogPreview(null);
    }
  };

  const updateCurtainFromClientX = (clientX: number) => {
    const el = stageRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    if (rect.width <= 0) return;
    const pct = Math.min(100, Math.max(0, ((clientX - rect.left) / rect.width) * 100));
    setLiveSplitPct(pct);
  };

  const toggleLog = async (job: Job) => {
    if (openLogId === job.id) {
      setOpenLogId(null);
      return;
    }
    if (!job.log_path || !isTauriEnv()) return;
    try {
      const txt = await invoke<string>("read_job_log", { logPath: job.log_path });
      setLogContent(txt);
      setOpenLogId(job.id);
    } catch (e) {
      setLogContent(String(e));
      setOpenLogId(job.id);
    }
  };

  const copyLog = async (id: string) => {
    await navigator.clipboard.writeText(logContent);
    setCopiedId(id);
    setTimeout(() => {
      setCopiedId((cur) => (cur === id ? null : cur));
    }, 1800);
  };

  const flashToast = (msg: string) => {
    setQueueToast(msg);
    setTimeout(() => setQueueToast((c) => (c === msg ? null : c)), 2800);
  };

  const handleOpenLan = async () => {
    const nextOpen = !lanOpen;
    setLanOpen(nextOpen);
    if (!nextOpen) return;
    setLanMessage("");
    if (!isTauriEnv()) {
      const demoQr = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 37 37" shape-rendering="crispEdges"><rect width="37" height="37" fill="#fff0c9" rx="2"/><rect x="4" y="4" width="7" height="7" fill="#0e0d14"/><rect x="5" y="5" width="5" height="5" fill="#fff0c9"/><rect x="6" y="6" width="3" height="3" fill="#0e0d14"/><rect x="26" y="4" width="7" height="7" fill="#0e0d14"/><rect x="27" y="5" width="5" height="5" fill="#fff0c9"/><rect x="28" y="6" width="3" height="3" fill="#0e0d14"/><rect x="4" y="26" width="7" height="7" fill="#0e0d14"/><rect x="5" y="27" width="5" height="5" fill="#fff0c9"/><rect x="6" y="28" width="3" height="3" fill="#0e0d14"/><path d="M14 6h2v2h3v2h-5zM15 14h6v3h-4v4h5v3h-7zM22 22h5v5h-3v2h-2z" fill="#0e0d14"/></svg>`;
      setLanInfo({
        enabled: settings.lan_server_enabled,
        url: `https://192.168.1.24:${settings.lan_server_port}/`,
        qr_svg: demoQr,
        port: settings.lan_server_port,
        certificate_sha256: "",
        error: null,
      });
      return;
    }
    try {
      const info = await invoke<LanInfo>("get_lan_info");
      setLanInfo(info);
    } catch (e) {
      setLanMessage(String(e));
    }
  };

  const handleToggleLanEnabled = async (checked: boolean) => {
    try {
      await updateAppSettings({ ...settings, lan_server_enabled: checked });
      if (isTauriEnv()) {
        setLanInfo(await invoke<LanInfo>("get_lan_info"));
      } else if (lanInfo) {
        setLanInfo({ ...lanInfo, enabled: checked });
      }
    } catch (e) {
      setLanMessage(String(e));
    }
  };

  const handleExportLanCertificate = async () => {
    try {
      const path = await save({
        defaultPath: "AnimeUpscaleStudio-LAN.cer",
        filters: [{ name: tr("Сертификат", "Certificate"), extensions: ["cer"] }],
      });
      if (path) await invoke("export_lan_certificate", { path });
    } catch (e) {
      setLanMessage(String(e));
    }
  };

  const handleUpdateQueuedJob = async (job: Job) => {
    if (!isTauriEnv()) {
      const cur = useStudioStore.getState().queue;
      syncQueue({
        ...cur,
        jobs: cur.jobs.map((j) =>
          j.id === job.id ? { ...j, settings: structuredClone(currentRender) } : j,
        ),
      });
      flashToast(tr("Настройки задания в очереди обновлены", "Queued job settings updated"));
      return;
    }
    try {
      await invoke("queue_update_job", {
        id: job.id,
        render: currentRender,
      });
      flashToast(tr("Текущие настройки рендера применены к заданию", "Applied current Render settings to job"));
    } catch (e) {
      setQueueError(String(e));
    }
  };

  const handleInspectJob = async (job: Job) => {
    if (inspectedId === job.id) {
      setInspectedId(null);
      setInspection(null);
      return;
    }
    setInspectedId(job.id);
    setInspectLoading(true);
    try {
      if (!isTauriEnv()) {
        setInspection({
          output_path: job.output,
          output_bytes: job.output_size || 1_942_100_000,
          source_bytes: job.media.size_bytes || 1_482_910_208,
          size_ratio_pct: 131.0,
          duration_sec: (job.media.duration_ms || 1_420_000) / 1000,
          avg_video_kbps: 10940,
          peak_video_kbps: 24800,
          buckets_kbps: [
            8400, 9200, 14600, 18900, 11200, 9400, 8800, 10200, 16400, 24800, 19200, 12100,
            9600, 8900, 9100, 11800, 15200, 21400, 17600, 10800, 9500, 11200, 13800, 8600,
          ],
          video_summary: "HEVC 3840×2160 (yuv420p10le, 59.94 fps)",
          audio_summary: "FLAC 2.0 (jpn), AAC 2.0 (rus)",
          subs_count: 2,
          ssim_score: 0.9942,
          psnr_db: 46.84,
        });
        return;
      }
      const res = await invoke<OutputInspection>("inspect_output_file", { jobId: job.id });
      setInspection(res);
    } catch (e) {
      setQueueError(String(e));
      setInspectedId(null);
    } finally {
      setInspectLoading(false);
    }
  };

  const handleComputeVmaf = async (job: Job) => {
    setVmafBusyId(job.id);
    setQueueError(null);
    try {
      if (!isTauriEnv()) {
        await new Promise((r) => setTimeout(r, 320));
        setVmafReports((prev) => ({
          ...prev,
          [job.id]: {
            vmaf_mean: 96.84,
            vmaf_min: 94.12,
            vmaf_harmonic: 96.71,
            cambi_mean: 1.42,
            cambi_max: 2.85,
            timeline_vmaf: [96.4, 97.1, 95.8, 97.6, 96.9, 97.2],
            timeline_cambi: [1.3, 1.1, 2.2, 1.4, 1.5, 1.0],
            quality_verdict: isEn
              ? "Archival transparency (VMAF >= 96, clean gradients)"
              : "Архивная прозрачность (VMAF >= 96, чистые градиенты)",
          },
        }));
        return;
      }
      const rep = await invoke<VmafReport>("compute_vmaf_cambi_cmd", { jobId: job.id });
      setVmafReports((prev) => ({ ...prev, [job.id]: rep }));
    } catch (e) {
      setQueueError(String(e));
    } finally {
      setVmafBusyId(null);
    }
  };

  const handleOpenMpvCompare = async (job: Job) => {
    setMpvBusyId(job.id);
    setQueueError(null);
    try {
      if (!isTauriEnv()) {
        await new Promise((r) => setTimeout(r, 150));
        flashToast(
          tr(
            "Запущен mpv: клавиши 1 = шторка 50/50, 2 = результат, 3 = исходник",
            "Launched mpv: keys 1 = 50/50 split, 2 = output, 3 = source",
          ),
        );
        return;
      }
      const msg = await invoke<string>("open_mpv_compare_cmd", { jobId: job.id });
      flashToast(msg);
    } catch (e) {
      setQueueError(String(e));
    } finally {
      setMpvBusyId(null);
    }
  };

  const fetchReleaseSheet = async (
    job: Job,
    fmt: "markdown" | "bbcode" | "html",
  ) => {
    setReleaseSheetLoading(true);
    try {
      if (!isTauriEnv()) {
        const sizeLabel = formatBytes(job.output_size || 1_942_100_000, isEn);
        if (fmt === "bbcode") {
          setReleaseSheetText(
            `[b]${job.file_name}[/b]\n` +
              `[list]\n` +
              `[*] ${isEn ? "Pipeline" : "Конвейер"}: ${job.summary}\n` +
              `[*] ${isEn ? "Backend & Encoder" : "Бэкенд и кодер"}: ${job.backend} / ${job.settings.encode.encoder}\n` +
              `[*] ${isEn ? "Output Size" : "Размер"}: ${sizeLabel}\n` +
              `[*] SHA-256: e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n` +
              `[/list]`,
          );
        } else if (fmt === "html") {
          setReleaseSheetText(
            `<article class="release-sheet">\n  <h3>${job.file_name}</h3>\n  <ul>\n    <li><strong>${isEn ? "Pipeline" : "Конвейер"}:</strong> ${job.summary}</li>\n    <li><strong>${isEn ? "Encoder" : "Кодер"}:</strong> ${job.settings.encode.encoder}</li>\n    <li><strong>${isEn ? "Size" : "Размер"}:</strong> ${sizeLabel}</li>\n  </ul>\n</article>`,
          );
        } else {
          setReleaseSheetText(
            `## ${job.file_name}\n\n` +
              `- **${isEn ? "Pipeline" : "Конвейер"}:** ${job.summary}\n` +
              `- **${isEn ? "Backend & Encoder" : "Бэкенд и кодер"}:** ${job.backend} · \`${job.settings.encode.encoder}\`\n` +
              `- **${isEn ? "Output Size" : "Размер файла"}:** ${sizeLabel}\n` +
              `- **SHA-256:** \`e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\`\n`,
          );
        }
        return;
      }
      const txt = await invoke<string>("generate_release_sheet_cmd", {
        jobId: job.id,
        format: fmt,
      });
      setReleaseSheetText(txt);
    } catch (e) {
      setQueueError(String(e));
    } finally {
      setReleaseSheetLoading(false);
    }
  };

  const handleToggleReleaseSheet = async (job: Job) => {
    if (releaseSheetJobId === job.id) {
      setReleaseSheetJobId(null);
      return;
    }
    setReleaseSheetJobId(job.id);
    await fetchReleaseSheet(job, releaseSheetFmt);
  };

  const handleSwitchReleaseFmt = async (
    job: Job,
    fmt: "markdown" | "bbcode" | "html",
  ) => {
    setReleaseSheetFmt(fmt);
    await fetchReleaseSheet(job, fmt);
  };

  const handleCopyReleaseSheet = async () => {
    await navigator.clipboard.writeText(releaseSheetText);
    setReleaseSheetCopied(true);
    setTimeout(() => setReleaseSheetCopied(false), 1800);
  };

  const handleSaveReleaseSheet = async (job: Job) => {
    const stem = job.file_name.replace(/\.[^.]+$/, "");
    const ext =
      releaseSheetFmt === "html" ? "html" : releaseSheetFmt === "bbcode" ? "txt" : "md";
    if (!isTauriEnv()) {
      flashToast(tr("Карточка релиза сохранена", "Release sheet saved"));
      return;
    }
    const outPath = await save({
      defaultPath: `${stem}_release.${ext}`,
      title: tr("Сохранить карточку релиза", "Save release sheet"),
      filters: [{ name: releaseSheetFmt.toUpperCase(), extensions: [ext] }],
    });
    if (!outPath) return;
    try {
      await invoke("save_text_file", { path: outPath, content: releaseSheetText });
      flashToast(tr("Карточка релиза сохранена", "Release sheet saved"));
    } catch (e) {
      setQueueError(String(e));
    }
  };

  const handleExportLiveWallpaper = async (job: Job) => {
    if (!isTauriEnv()) {
      flashToast(
        tr(
          "Папка живых обоев (Wallpaper Engine + Lively) собрана",
          "Seamless Live Wallpaper project exported",
        ),
      );
      return;
    }
    const dir = await open({
      directory: true,
      multiple: false,
      title: tr(
        "Выберите папку для экспорта живых обоев (Wallpaper Engine / Lively)",
        "Select destination folder for Live Wallpaper project",
      ),
    });
    if (typeof dir !== "string") return;
    const rawStart = activeDone?.id === job.id ? doneSec : 5.0;
    setLiveWallBusyId(job.id);
    try {
      const res = await invoke<LiveWallpaperResult>("export_live_wallpaper_cmd", {
        media: job.media,
        render: job.settings,
        startSec: Math.max(0, rawStart),
        durationSec: 8.0,
        parentDir: dir,
      });
      flashToast(
        tr(
          `Живые обои сохранены: ${middleEllipsis(res.folder, 42)}`,
          `Live Wallpaper exported: ${middleEllipsis(res.folder, 42)}`,
        ),
      );
    } catch (e) {
      setQueueError(String(e));
    } finally {
      setLiveWallBusyId(null);
    }
  };

  const handleExportContactSheet = async (job: Job) => {
    const stem = job.file_name.replace(/\.[^.]+$/, "");
    if (!isTauriEnv()) {
      flashToast(tr("Сетка 4×4 PNG сформирована", "4×4 Contact Sheet PNG generated"));
      return;
    }
    const outPath = await save({
      defaultPath: `${stem}_sheet_4x4.png`,
      title: tr("Сохранить сетку кадров 4×4 (PNG)", "Save 4×4 episode contact sheet (PNG)"),
      filters: [{ name: "PNG Image", extensions: ["png"] }],
    });
    if (!outPath) return;
    try {
      await invoke("export_job_contact_sheet", { jobId: job.id, outPath });
      flashToast(tr("Сетка 4×4 PNG сохранена", "4×4 Contact Sheet saved"));
    } catch (e) {
      setQueueError(String(e));
    }
  };

  const handleExportAnimated = async (job: Job) => {
    const stem = job.file_name.replace(/\.[^.]+$/, "");
    if (!isTauriEnv()) {
      flashToast(tr("Анимация WebP сохранена", "Animated WebP saved"));
      return;
    }
    const outPath = await save({
      defaultPath: `${stem}_loop.webp`,
      title: tr("Экспортировать 4-секундную петлю WebP / GIF", "Export 4s animated WebP / GIF loop"),
      filters: [
        { name: "Animated WebP", extensions: ["webp"] },
        { name: "Animated GIF", extensions: ["gif"] },
      ],
    });
    if (!outPath) return;
    const fmt = outPath.toLowerCase().endsWith(".gif") ? "gif" : "webp";
    const maxStart = Math.max(0, (job.media.duration_ms ?? 5000) / 1000 - 1.0);
    const rawStart = activeDone?.id === job.id ? doneSec : 5.0;
    try {
      await invoke("export_job_animated", {
        jobId: job.id,
        startSec: Math.max(0, Math.min(rawStart, maxStart)),
        durationSec: 4.0,
        format: fmt,
        outPath,
      });
      flashToast(tr(`Анимация ${fmt.toUpperCase()} сохранена`, `Animated ${fmt.toUpperCase()} saved`));
    } catch (e) {
      setQueueError(String(e));
    }
  };

  const queuedCount = queue.jobs.filter((j) => j.status === "queued").length;
  const completedJobs = queue.jobs.filter(
    (j) => j.status === "done" || j.status === "failed" || j.status === "cancelled",
  ).reverse().sort((a, b) => (b.finished_at ?? "").localeCompare(a.finished_at ?? ""));
  const finishedCount = completedJobs.length;
  const failedJobs=queue.jobs.filter(j=>j.status==="failed");
  async function retryFailed(){
    setRetrying(true);
    setQueueError(null);
    try{
      for(const {id} of failedJobs){
        if(isTauriEnv())await invoke("queue_retry",{id});
        else await callQueue("queue_retry",{id});
      }
    }catch(error){setQueueError(String(error))}
    finally{setRetrying(false)}
  }

  const dateLabels = new Intl.DateTimeFormat(isEn ? "en-US" : "ru-RU", { dateStyle: "long" });
  const finishedDay = (job: Job) => {
    const date = new Date(job.finished_at ?? job.created_at);
    return Number.isNaN(date.valueOf()) ? tr("Дата неизвестна", "Unknown date") : dateLabels.format(date);
  };
  const hasLiveStage = Boolean(settings.queue_live_preview && isShowingRunning && runningJob);
  const indicatorKind = runningJob && activeIndicator(runningJob, Boolean(queue.paused));

  const doneDurationSec =
    doneFrame?.duration_ms && doneFrame.duration_ms > 0
      ? doneFrame.duration_ms / 1000
      : activeDone?.media.duration_ms
        ? Math.max(.1, (effectiveDurationMsLocal(activeDone.settings,activeDone.media)??activeDone.media.duration_ms) / 1000)
        : 60;

  const runOutFpsLabel = displayedRunFrame
    ? formatFps(displayedRunFrame.out_fps_num, displayedRunFrame.out_fps_den, false, isEn)
    : null;

  const runRightBadge = displayedRunFrame
    ? !runningJob?.settings.upscale_enabled && runningJob?.settings.rife.enabled
      ? `${interpolationEngineName(runningJob.settings.rife.engine)} ${displayedRunFrame.out_width}×${displayedRunFrame.out_height} (${runOutFpsLabel ?? ""})`
      : `${displayedRunFrame.out_width}×${displayedRunFrame.out_height} (${formatDurationMs(displayedRunFrame.pts_ms, isEn)})`
    : "";

  const doneRightTitle =
    activeDone && !activeDone.settings.upscale_enabled
      ? activeDone.settings.rife.enabled
        ? interpolationEngineName(activeDone.settings.rife.engine)
        : tr("Результат", "Output")
      : tr("Готовый файл", "Upscaled");

  const renderQueueRow = (job: Job, openInitially = false) => {
    const idx = queue.jobs.indexOf(job);
    const st = statusLabel(job.status, isEn);
    const p = job.progress;
    const askingCancel = confirmCancelId === job.id && job.status === "running";
    const reusedPct =
      job.reused_frames && job.reused_frames[1] > 0 && job.reused_frames[0] > 0
        ? Math.round((job.reused_frames[0] / job.reused_frames[1]) * 100)
        : null;
    const hasPrevQueued = queue.jobs
      .slice(0, idx)
      .some((other) => other.status === "queued");
    const hasNextQueued = queue.jobs
      .slice(idx + 1)
      .some((other) => other.status === "queued");

    return (
      <motion.details key={job.id} className={job.status === "running" ? "queue-job queue-current-actions" : "queue-job"}
        data-job-state={job.status}
        open={openInitially || undefined}
        layout="position" layoutId={job.status === "running" ? undefined : "queue-item-" + job.id}
        transition={{ layout: { duration: 0.3, ease: [0.16, 1, 0.3, 1] } }}>
        {job.status === "running" ? (
          <summary><strong>{tr("Действия с текущим заданием", "Current job actions")}</strong><StudioIcon className="disclosure-arrow" name="chevron" /></summary>
        ) : <summary>
          <span className="queue-row-status">
            {(job.status === "done" || job.status === "failed") && <QueueIndicator kind={job.status} compact />}
            <span className={st.cls}>{st.text}</span>
          </span>
          <div className="queue-row-file">
            {(job.status === "queued" || job.status === "done") && <MediaCover media={job.media} job={job} />}
            <div className="queue-row-title">
              <strong title={job.input}>{job.file_name}</strong>
              {job.output_warning&&<small className="result-warning">{job.output_warning}</small>}
              {job.status === "done" && p?.elapsed_secs != null &&
                <small className="num">{tr("Обработано за", "Rendered in")} {formatSecs(p.elapsed_secs, isEn)}</small>}
            </div>
          </div>
          <span className="queue-row-plan">{job.summary}</span>
          <StudioIcon className="disclosure-arrow" name="chevron" />
        </summary>}
        <div className="queue-job-details">
        {job.status === "done" && (
          <>
            <ResultReport job={job} />
            <div className="result-actions">
              {isTauriEnv() && !job.settings.container.startsWith("seq_") &&
                <button type="button" className="btn btn-primary btn-sm"
                  onClick={() => void invoke("open_path_default", { path: job.output }).catch((e) => setQueueError(String(e)))}>
                  {tr("Смотреть", "Watch")}
                </button>}
              {!job.media.is_cbz && !job.settings.container.startsWith("seq_") &&
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => compareResult(job)}>{tr("Сравнить", "Compare")}</button>}
              {isTauriEnv() && <button type="button" className="btn btn-secondary btn-sm"
                onClick={() => void invoke("reveal_path", { path: job.output }).catch((e) => setQueueError(String(e)))}>
                {tr("Открыть папку", "Open folder")}
              </button>}
              <button type="button" className="btn btn-secondary btn-sm" onClick={() => setEpisode({ job, action: "save" })}>
                {tr("Сохранить профиль", "Save profile")}
              </button>
              {isTauriEnv() && !job.media.is_cbz && !job.media.is_image && !job.media.is_sequence &&
                <button type="button" className="btn btn-secondary btn-sm" onClick={() => setEpisode({ job, action: "next" })}>
                  {tr("Следующая серия", "Next episode")}
                </button>}
            </div>
          </>
        )}
        {job.status === "queued" && !job.media.is_image && !job.media.is_cbz &&
          <p className="queue-resume">{tr("Восстановление", "Recovery")} — {resumeLabel(job.settings, job.media, isEn, job)}</p>}
        <JobTools compact={job.status === "done"}>
        <div className="field-head" style={{ flexWrap: "wrap" }}>
          <div
            style={{
              display: "flex",
              alignItems: "center",
              gap: "var(--space-xs)",
              flexWrap: "wrap",
              minWidth: 0,
            }}
          >
            <span className={st.cls}>{st.text}</span>
            {job.status === "running" && (job.paused || queue.paused) && (
              <span className="tag tag-warn">
                {tr("Пауза GPU", "GPU paused")}
              </span>
            )}
            {job.native_status && (
              <span className="tag tag-gold">{job.native_status}</span>
            )}
            {reusedPct !== null && (
              <span className="tag tag-ok num">
                {tr("Повтор статики:", "Held reuse:")}{" "}
                {job.reused_frames?.[0]} / {job.reused_frames?.[1]} · {reusedPct === 0 ? "<1%" : `${reusedPct}%`}
              </span>
            )}
            {(job.damage_spots ?? 0) > 0 && (
              <span className="tag tag-warn num">
                {tr("Битых мест:", "Corrupt spots:")} {job.damage_spots}
              </span>
            )}
            <strong className="mono-path" title={job.input}>
              {middleEllipsis(job.file_name, 50)}
            </strong>
            <span className="spec-v-gold">{job.summary}</span>
          </div>

          <div className="seg-row">
            {job.status === "queued" && (
              <>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void handleUpdateQueuedJob(job)}
                  title={tr(
                    "Заменить настройки этого задания текущими параметрами со вкладки Рендер",
                    "Overwrite this queued job with current Render tab settings",
                  )}
                >
                  {tr("Обновить настройки", "Apply settings")}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  disabled={!hasPrevQueued}
                  onClick={() => void callQueue("queue_move", { id: job.id, delta: -1 })}
                >
                  {tr("Выше", "Up")}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  disabled={!hasNextQueued}
                  onClick={() => void callQueue("queue_move", { id: job.id, delta: 1 })}
                >
                  {tr("Ниже", "Down")}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void callQueue("queue_cancel", { id: job.id })}
                >
                  {tr("Отменить", "Cancel")}
                </button>
              </>
            )}

            {job.status === "running" && (
              <>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() =>
                    void toggleQueuePause().catch((e) => setQueueError(String(e)))
                  }
                >
                  {pauseAction}
                </button>
                {askingCancel ? (
                  <>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => {
                        setConfirmCancelId(null);
                        void callQueue("queue_cancel", { id: job.id });
                      }}
                    >
                      {tr("Подтвердить отмену", "Confirm cancel")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => setConfirmCancelId(null)}
                    >
                      {tr("Продолжить рендер", "Keep running")}
                    </button>
                  </>
                ) : (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={() => setConfirmCancelId(job.id)}
                  >
                    {tr("Отменить", "Cancel")}
                  </button>
                )}
              </>
            )}

            {job.status === "done" && (
              <>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => {
                    setPinnedJobId(job.id);
                    if (!settings.queue_live_preview) {
                      void updateAppSettings({
                        ...settings,
                        queue_live_preview: true,
                      });
                    }
                  }}
                >
                  {tr("Предпросмотр", "Preview")}
                </button>
                <button
                  type="button"
                  className={inspectedId === job.id ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm"}
                  onClick={() => void handleInspectJob(job)}
                >
                  {tr("Инспектор", "Inspector")}
                </button>
                <button
                  type="button"
                  className={
                    releaseSheetJobId === job.id
                      ? "btn btn-primary btn-sm"
                      : "btn btn-secondary btn-sm"
                  }
                  onClick={() => void handleToggleReleaseSheet(job)}
                  title={tr(
                    "Сгенерировать карточку релиза (Markdown / BBCode / HTML) с параметрами и SHA-256",
                    "Generate release sheet (Markdown / BBCode / HTML) with specs and SHA-256",
                  )}
                >
                  {tr("Карточка релиза", "Release Sheet")}
                </button>
                {!job.media.is_image && !job.media.is_cbz && (
                  <>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      disabled={mpvBusyId === job.id}
                      onClick={() => void handleOpenMpvCompare(job)}
                      title={tr(
                        "Открыть 10-бит/HDR шторку сравнения До/После в mpv (клавиши 1 / 2 / 3)",
                        "Open interactive 10-bit/HDR split comparison in mpv (keys 1 / 2 / 3)",
                      )}
                    >
                      {mpvBusyId === job.id
                        ? tr("Запуск…", "Opening…")
                        : tr("Сравнить в mpv", "Compare in mpv")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => void handleExportContactSheet(job)}
                      title={tr("Сохранить обзорную сетку 4×4 кадров серии в PNG", "Export a 4×4 episode contact sheet PNG")}
                    >
                      {tr("Сетка 4×4", "4×4 Sheet")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => void handleExportAnimated(job)}
                      title={tr("Сохранить 4-секундную петлю WebP или GIF", "Export a 4-second animated WebP or GIF loop")}
                    >
                      WebP / GIF
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      disabled={liveWallBusyId !== null && liveWallBusyId !== job.id}
                      onClick={() => liveWallBusyId === job.id ? void invoke("cancel_gpu_benchmark").catch(()=>{}) : void handleExportLiveWallpaper(job)}
                      title={tr(
                        "Экспортировать бесшовную петлю 60 fps для Wallpaper Engine / Lively Wallpaper",
                        "Export a seamless 60 fps loop project for Wallpaper Engine / Lively Wallpaper",
                      )}
                    >
                      {liveWallBusyId === job.id
                        ? tr("Отменить", "Cancel")
                        : tr("Живые обои", "Live Wallpaper")}
                    </button>
                  </>
                )}
              </>
            )}

            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => loadRenderSettings(job.settings)}
              title={tr("Загрузить настройки этого задания во вкладку Рендер", "Load this job's settings into the Render tab")}
            >
              {tr("В Рендер", "To Render")}
            </button>

            {(job.status === "failed" || job.status === "cancelled" || job.status === "done") && (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => void callQueue("queue_retry", { id: job.id })}
              >
                {tr("Повторить", "Retry")}
              </button>
            )}

            {job.log_path && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => void toggleLog(job)}
              >
                {openLogId === job.id
                  ? tr("Скрыть журнал", "Hide log")
                  : tr("Журнал", "Log")}
              </button>
            )}

            {job.status !== "running" && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => void callQueue("queue_remove", { id: job.id })}
              >
                {tr("Удалить", "Remove")}
              </button>
            )}
          </div>
        </div>

        <div className="spec-grid" style={{ marginTop: "var(--space-xs)" }}>
          <div className="spec-item">
            <span className="spec-k">{tr("Файл результата", "Output file")}</span>
            <PathLabel path={job.output} />
          </div>
          <div className="spec-item">
            <span className="spec-k">
              {job.media.is_cbz || job.media.is_image
                ? tr("Бэкенд и формат", "Backend & format")
                : tr("Бэкенд и кодер", "Backend & encoder")}
            </span>
            <span className="spec-v">
              {job.backend},{" "}
              {job.media.is_cbz
                ? job.settings.manga_format.toUpperCase()
                : job.media.is_image
                  ? job.settings.image_format.toUpperCase()
                  : job.settings.encode.encoder}
            </span>
          </div>
          {job.output_size != null && (
            <div className="spec-item">
              <span className="spec-k">
                {tr("Размер готового файла", "Output file size")}
              </span>
              <span className="spec-v-gold">{formatBytes(job.output_size, isEn)}</span>
            </div>
          )}
        </div>

        {job.status === "running" && p && (
          <div
            style={{
              marginTop: "var(--space-sm)",
              display: "flex",
              flexDirection: "column",
              gap: "var(--space-2xs)",
            }}
          >
            <div className="field-head">
              <span className="field-label">{p.stage_label}</span>
              <span className="field-val">
                {p.pct != null
                  ? `${isEn ? p.pct.toFixed(1) : p.pct.toFixed(1).replace(".", ",")}%`
                  : tr("Выполняется", "Running")}
                {p.total > 0
                  ? ` (${p.frame} / ${p.total} ${tr("кадр.", "fr.")})`
                  : ""}
                {p.fps != null
                  ? `, ${isEn ? p.fps.toFixed(1) : p.fps.toFixed(1).replace(".", ",")} ${tr("кадр/с", "fps")}`
                  : ""}
                {p.eta_secs != null
                  ? `, ${tr("осталось", "ETA")} ${formatSecs(p.eta_secs, isEn)}`
                  : ""}
                {`, ${tr("прошло", "elapsed")} ${formatSecs(p.elapsed_secs, isEn)}`}
              </span>
            </div>
            <div className="progress-track">
              {p.pct != null ? (
                <div
                  className="progress-bar-scale"
                  style={{
                    transform: `scaleX(${Math.max(0.01, Math.min(1, p.pct / 100))})`,
                  }}
                />
              ) : (
                <div className="progress-indeterminate" />
              )}
            </div>
          </div>
        )}

        {job.error && (
          <div className="queue-failure" role="alert">
            <strong>{p?.stage_label
              ? tr(`Сбой на этапе «${p.stage_label}»`, `Failed during ${p.stage_label}`)
              : tr("Сбой обработки", "Processing failed")}</strong>
            <pre>{job.error}</pre>
          </div>
        )}

        {job.status !== "done" && job.note && (
          <div
            className="notice notice-warn"
            style={{ marginTop: "var(--space-xs)" }}
          >
            <span>{job.note}</span>
          </div>
        )}

        {inspectedId === job.id && (
          <div
            style={{
              marginTop: "var(--space-xs)",
              padding: "var(--space-sm)",
              background: "var(--bg-inset)",
              border: "1px solid var(--border-subtle)",
              borderRadius: "var(--radius-md)",
            }}
          >
            {inspectLoading || !inspection ? (
              <span className="field-hint">
                {tr("Анализ пакетов битрейта через FFprobe…", "Analyzing packet bitrate distribution via FFprobe…")}
              </span>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-xs)" }}>
                <div className="spec-grid">
                  <div className="spec-item">
                    <span className="spec-k">{tr("Коэффициент размера", "Size vs source")}</span>
                    <span className="spec-v-gold num">
                      {inspection.size_ratio_pct.toFixed(1)}% ({formatBytes(inspection.output_bytes, isEn)} / {formatBytes(inspection.source_bytes, isEn)})
                    </span>
                  </div>
                  {!inspection.is_image && !job.media.is_image && (
                    <div className="spec-item">
                      <span className="spec-k">{tr("Средний / пиковый видеобитрейт", "Avg / peak video bitrate")}</span>
                      <span className="spec-v-gold num">
                        {(inspection.avg_video_kbps / 1000).toFixed(1)} / {(inspection.peak_video_kbps / 1000).toFixed(1)} {tr("Мбит/с", "Mbps")}
                      </span>
                    </div>
                  )}
                  <div className="spec-item">
                    <span className="spec-k">
                      {inspection.is_image || job.media.is_image
                        ? tr("Параметры изображения", "Image parameters")
                        : tr("Видеопоток", "Video stream")}
                    </span>
                    <span className="spec-v">{inspection.video_summary}</span>
                  </div>
                  {!inspection.is_image && !job.media.is_image && !job.media.is_cbz && (
                    <div className="spec-item">
                      <span className="spec-k">{tr("Аудио и субтитры", "Audio & subtitles")}</span>
                      <span className="spec-v">
                        {inspection.audio_summary || tr("нет", "none")} · {tr("субтитров:", "subs:")} {inspection.subs_count}
                      </span>
                    </div>
                  )}
                  {(inspection.ssim_score != null || inspection.psnr_db != null) && (
                    <div className="spec-item">
                      <span className="spec-k">
                        {tr("Метрики качества (SSIM / PSNR)", "Quality metrics (SSIM / PSNR)")}
                      </span>
                      <span className="spec-v-gold num">
                        {inspection.ssim_score != null
                          ? `SSIM ${inspection.ssim_score.toFixed(4)}`
                          : ""}
                        {inspection.ssim_score != null && inspection.psnr_db != null
                          ? " · "
                          : ""}
                        {inspection.psnr_db != null
                          ? `PSNR ${inspection.psnr_db.toFixed(2)} dB`
                          : ""}
                      </span>
                    </div>
                  )}
                </div>

                {inspection.buckets_kbps.length > 0 && (() => {
                  const maxK = Math.max(...inspection.buckets_kbps, 1);
                  return (
                    <div>
                      <span className="field-hint" style={{ display: "block", marginBottom: "4px" }}>
                        {tr("График распределения битрейта по хронометражу", "Video bitrate timeline distribution")}
                      </span>
                      <svg
                        viewBox={`0 0 ${inspection.buckets_kbps.length * 14} 44`}
                        style={{ width: "100%", height: "44px", display: "block" }}
                        role="img"
                        aria-label={tr("График битрейта", "Bitrate chart")}
                      >
                        {inspection.buckets_kbps.map((v, bi) => {
                          const bh = Math.max(3, Math.round((v / maxK) * 40));
                          return (
                            <rect
                              key={bi}
                              x={bi * 14 + 1}
                              y={42 - bh}
                              width={11}
                              height={bh}
                              rx={2}
                              fill="var(--color-accent)"
                              opacity={0.85}
                            >
                              <title>{`${(v / 1000).toFixed(1)} Mbps`}</title>
                            </rect>
                          );
                        })}
                      </svg>
                    </div>
                  );
                })()}

                {!inspection.is_image && !job.media.is_image && !job.media.is_cbz && (() => {
                  const vmaf = vmafReports[job.id];
                  return (
                    <div
                      style={{
                        marginTop: "var(--space-2xs)",
                        paddingTop: "var(--space-xs)",
                        borderTop: "1px solid var(--border-subtle)",
                        display: "flex",
                        flexDirection: "column",
                        gap: "var(--space-xs)",
                      }}
                    >
                      <div className="field-head" style={{ flexWrap: "wrap" }}>
                        <span className="field-label">
                          {tr(
                            "Перцептивный контроль VMAF и индекс бандинга CAMBI",
                            "Perceptual VMAF & CAMBI Banding Analyzer",
                          )}
                        </span>
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm"
                          disabled={vmafBusyId === job.id}
                          onClick={() => void handleComputeVmaf(job)}
                        >
                          {vmafBusyId === job.id
                            ? tr("Расчёт libvmaf…", "Running libvmaf…")
                            : vmaf
                              ? tr("Пересчитать VMAF + CAMBI", "Re-run VMAF + CAMBI")
                              : tr("Замерить VMAF + CAMBI", "Run VMAF + CAMBI")}
                        </button>
                      </div>

                      {vmaf && (
                        <>
                          <div className="spec-grid">
                            <div className="spec-item">
                              <span className="spec-k">
                                {tr("VMAF (средний / мин. / гарм.)", "VMAF (mean / min / harm.)")}
                              </span>
                              <span className="spec-v-gold num">
                                {vmaf.vmaf_mean.toFixed(2)} / {vmaf.vmaf_min.toFixed(2)} /{" "}
                                {vmaf.vmaf_harmonic.toFixed(2)}
                              </span>
                            </div>
                            <div className="spec-item">
                              <span className="spec-k">
                                {tr("Индекс бандинга CAMBI (средн. / макс.)", "CAMBI banding index (mean / max)")}
                              </span>
                              <span className="spec-v num">
                                {vmaf.cambi_mean.toFixed(2)} / {vmaf.cambi_max.toFixed(2)}
                              </span>
                            </div>
                            <div className="spec-item">
                              <span className="spec-k">
                                {tr("Вердикт перцептивного качества", "Perceptual quality verdict")}
                              </span>
                              <span className="spec-v-gold">{vmaf.quality_verdict}</span>
                            </div>
                          </div>

                          {vmaf.timeline_vmaf.length > 0 && (
                            <div>
                              <span
                                className="field-hint"
                                style={{ display: "block", marginBottom: "4px" }}
                              >
                                {tr(
                                  "Посегментный профиль VMAF и CAMBI по серии",
                                  "Segment VMAF & CAMBI timeline profile",
                                )}
                              </span>
                              <svg
                                viewBox={`0 0 ${vmaf.timeline_vmaf.length * 42} 42`}
                                style={{ width: "100%", height: "42px", display: "block" }}
                                role="img"
                                aria-label={tr("График VMAF", "VMAF timeline chart")}
                              >
                                {vmaf.timeline_vmaf.map((score, si) => {
                                  const norm = Math.max(0, Math.min(1, (score - 70) / 30));
                                  const bh = Math.max(4, Math.round(norm * 38));
                                  const cambiSeg = vmaf.timeline_cambi[si] ?? 0;
                                  return (
                                    <rect
                                      key={si}
                                      x={si * 42 + 2}
                                      y={40 - bh}
                                      width={36}
                                      height={bh}
                                      rx={3}
                                      fill={
                                        score >= 95
                                          ? "var(--color-gold)"
                                          : "var(--color-accent)"
                                      }
                                      opacity={0.9}
                                    >
                                      <title>{`#${si + 1}: VMAF ${score.toFixed(2)}, CAMBI ${cambiSeg.toFixed(2)}`}</title>
                                    </rect>
                                  );
                                })}
                              </svg>
                            </div>
                          )}
                        </>
                      )}
                    </div>
                  );
                })()}
              </div>
            )}
          </div>
        )}

        {releaseSheetJobId === job.id && (
          <div
            style={{
              marginTop: "var(--space-xs)",
              padding: "var(--space-sm)",
              background: "var(--bg-inset)",
              border: "1px solid var(--border-subtle)",
              borderRadius: "var(--radius-md)",
              display: "flex",
              flexDirection: "column",
              gap: "var(--space-xs)",
            }}
          >
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <div className="seg-row">
                <strong>
                  {tr("Карточка релиза", "Release Sheet")}
                </strong>
                {(["markdown", "bbcode", "html"] as const).map((fmt) => (
                  <button
                    key={fmt}
                    type="button"
                    className="seg-btn seg-btn-sm"
                    data-active={releaseSheetFmt === fmt}
                    aria-pressed={releaseSheetFmt === fmt}
                    disabled={releaseSheetLoading}
                    onClick={() => void handleSwitchReleaseFmt(job, fmt)}
                  >
                    {fmt === "markdown"
                      ? "Markdown"
                      : fmt === "bbcode"
                        ? "BBCode"
                        : "HTML"}
                  </button>
                ))}
              </div>
              <div className="seg-row">
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={releaseSheetLoading || !releaseSheetText}
                  onClick={() => void handleCopyReleaseSheet()}
                >
                  {releaseSheetCopied
                    ? tr("Скопировано", "Copied")
                    : tr("Копировать", "Copy")}
                </button>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={releaseSheetLoading || !releaseSheetText}
                  onClick={() => void handleSaveReleaseSheet(job)}
                >
                  {tr("Сохранить в файл…", "Save to file…")}
                </button>
              </div>
            </div>
            {releaseSheetLoading ? (
              <span className="field-hint">
                {tr(
                  "Расчёт SHA-256 и сборка карточки релиза…",
                  "Computing SHA-256 and generating release sheet…",
                )}
              </span>
            ) : (
              <pre className="log-pre">{releaseSheetText}</pre>
            )}
          </div>
        )}

        {openLogId === job.id && (
          <div className="queue-log">
            <div className="field-head">
              <span className="field-hint">
                {tr("Последние строки журнала задания", "Recent job log output")}
              </span>
              <button type="button" className="btn btn-secondary btn-sm"
                onClick={() => setLogPreview(privateLog(logContent, job))}>
                {tr("Экспорт без путей…", "Export without paths…")}
              </button>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => void copyLog(job.id)}
              >
                {copiedId === job.id
                  ? tr("Журнал скопирован", "Log copied")
                  : tr("Скопировать журнал", "Copy log")}
              </button>
            </div>
            <DiagnosticLog text={logContent} label={tr("Журнал задания", "Job log")} />
          </div>
        )}
        </JobTools>
        </div>
      </motion.details>
    );
  };

  return (
    <div className="studio-page queue-page" data-live={hasLiveStage}>
      {episode && <EpisodeDialog {...episode} onClose={() => setEpisode(null)}
        onSaved={() => flashToast(tr("Профиль сохранён", "Profile saved"))} />}
      {logPreview !== null &&
        <GlassDialog title={tr("Экспорт журнала", "Export log")} closeLabel={tr("Закрыть", "Close")} onClose={() => setLogPreview(null)}>
          <div className="episode-form">
            <label>{tr("Пути заменены на […]. Проверьте текст перед сохранением.", "Paths are replaced with […]. Review the text before saving.")}
              <textarea className="control num" rows={10} value={logPreview} spellCheck={false} onChange={(e) => setLogPreview(e.target.value)} />
            </label>
            <div className="seg-row">
              <button type="button" className="btn btn-ghost" onClick={() => setLogPreview(null)}>{tr("Отмена", "Cancel")}</button>
              <button type="button" className="btn btn-primary" disabled={!logPreview.trim()} onClick={() => void exportLog()}>{tr("Сохранить журнал", "Save log")}</button>
            </div>
          </div>
        </GlassDialog>}
      <section className="queue-toolbar" aria-labelledby="queue-page-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h1 id="queue-page-title">
              {tr("Очередь", "Queue")}
            </h1>
            <span className="panel-sub">
              {tr("Всего заданий:", "Total jobs:")}{" "}
              <span className="num">{queue.jobs.length}</span>
              {queue.stop_after_current
                ? tr(" (остановится после текущего)", " (stopping after current)")
                : ""}
            </span>
            {settings.schedule_enabled && !queue.running && (
              <span
                className="tag tag-gold num"
                title={tr(
                  "Очередь автоматически запустится в назначенное время",
                  "Queue will start automatically at the scheduled time",
                )}
              >
                {tr(
                  `Старт по расписанию: ${settings.schedule_start_hhmm}`,
                  `Scheduled start: ${settings.schedule_start_hhmm}`,
                )}
              </span>
            )}
          </div>

          <div className="seg-row">
            <label
              className="check-row"
              title={tr(
                "Показывать обрабатываемые кадры и интерполяцию прямо во время рендера, а также готовые файлы",
                "Stream processed frames and interpolated motion live during active encoding, plus inspect finished files",
              )}
            >
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.queue_live_preview}
                onChange={(e) =>
                  void updateAppSettings({
                    ...settings,
                    queue_live_preview: e.target.checked,
                  })
                }
              />
              <span>{tr("Живой предпросмотр", "Live preview")}</span>
            </label>

            <button
              type="button"
              className="btn btn-secondary btn-sm" aria-haspopup="dialog"
              onClick={() => void handleOpenLan()}
              title={tr(
                "Открыть QR-код для удалённого мониторинга и паузы с телефона по Wi-Fi",
                "Open QR code for Wi-Fi mobile companion monitoring & remote pause",
              )}
            >
              <StudioIcon name="phone" />{tr("Подключить телефон", "Connect phone")}
            </button>

            <div className="select-wrap" style={{ width: "auto" }}>
              <GlassSelect
                aria-label={tr("Действие после завершения очереди", "Post-queue completion action")}
                value={settings.post_queue_action}
                onValueChange={(value) => void updateAppSettings({
                    ...settings,
                    post_queue_action: value as typeof settings.post_queue_action,
                  })}
              >
                <option value="none">
                  {tr("После очереди: ничего", "When done: nothing")}
                </option>
                <option value="notify">
                  {tr("После очереди: звук и окно", "When done: sound & alert")}
                </option>
                <option value="sleep">
                  {tr("После очереди: спящий режим", "When done: sleep PC")}
                </option>
                <option value="shutdown">
                  {tr("После очереди: выключить ПК", "When done: shut down PC")}
                </option>
              </GlassSelect>
            </div>

            {!queue.running && queuedCount > 0 && (
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={() => void callQueue("queue_start")}
              >
                {tr(`Запустить (${queuedCount})`, `Start (${queuedCount})`)}
              </button>
            )}
            {queue.running && (
              <>
                <button
                  type="button"
                  className={manual ? "btn btn-primary btn-sm" : "btn btn-secondary btn-sm"}
                  onClick={() =>
                    void toggleQueuePause().catch((e) => setQueueError(String(e)))
                  }
                  title={pauseAction}
                >
                  {pauseAction}
                </button>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={queue.stop_after_current}
                  onClick={() => void callQueue("queue_stop_after_current")}
                >
                  {queue.stop_after_current
                    ? tr("Остановка включена", "Stopping after current")
                    : tr("Стоп после текущего", "Stop after current")}
                </button>
              </>
            )}
            {failedJobs.length>0 && !queue.running && <button type="button" className="btn btn-secondary btn-sm"
              disabled={retrying} onClick={()=>void retryFailed()}>
              {tr("Вернуть ошибки в очередь","Requeue failed")} · {failedJobs.length}
            </button>}
            {finishedCount > 0 && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => void callQueue("queue_clear_finished")}
              >
                {tr("Очистить готовые", "Clear finished")}
              </button>
            )}
          </div>
        </div>

        {lanOpen && (
          <GlassDialog title={tr("Студия на телефоне", "Studio on your phone")} closeLabel={tr("Закрыть", "Close")} onClose={() => setLanOpen(false)}>
            <div className="phone-dialog-body">
              <div className="phone-visual optic-phone" data-ready={Boolean(lanInfo?.enabled && lanInfo.url && lanInfo.qr_svg && !lanInfo.error)}>
                <OpticArt name="phone" className="optic-phone-art" />
                {lanInfo?.enabled && lanInfo.qr_svg ? (
                  <div className="phone-qr" role="img" aria-label={tr("QR-код подключения", "Connection QR code")}
                    dangerouslySetInnerHTML={{ __html: lanInfo.qr_svg }} />
                ) : null}
              </div>
              <div className="phone-instructions">
                <strong className="phone-network" data-online={Boolean(lanInfo?.enabled && !lanInfo.error)}>
                  {lanInfo?.enabled && !lanInfo.error ? tr("Доступ открыт в сети Wi-Fi", "Available on Wi-Fi")
                    : tr("Локальный доступ", "Local access")}
                </strong>
                <label className="check-row">
                  <input type="checkbox" role="switch" className="switch-control" checked={settings.lan_server_enabled}
                    disabled={!lanInfo} onChange={(e) => void handleToggleLanEnabled(e.target.checked)} />
                  <span>{tr("Доступ по Wi-Fi", "Wi-Fi access")}</span>
                </label>
                {lanInfo?.enabled && <>
                  <span className="phone-address mono-path">{lanInfo.url.split("#")[0]}</span>
                  <p className="field-hint">{tr("Отсканируй QR-код в той же сети Wi-Fi.", "Scan the QR code on the same Wi-Fi network.")}</p>
                  <div className="seg-row">
                    <button type="button" className="btn btn-primary btn-sm" disabled={!lanInfo.url} onClick={() => {
                      void navigator.clipboard.writeText(lanInfo.url).then(() => setLanMessage(tr("Ссылка скопирована", "Link copied"))).catch((e) => setLanMessage(String(e)));
                    }}>{tr("Копировать ссылку", "Copy link")}</button>
                  </div>
                  {lanInfo.certificate_sha256 && <details className="phone-cert">
                    <summary>{tr("Сертификат подключения", "Connection certificate")}</summary>
                    <p>{tr("При первом подключении установи сертификат на телефон.", "Install the certificate on your phone before the first connection.")}</p>
                    <span className="mono-path">SHA-256 {lanInfo.certificate_sha256}</span>
                    <button type="button" className="btn btn-secondary btn-sm" onClick={() => void handleExportLanCertificate()}>{tr("Сохранить сертификат", "Save certificate")}</button>
                  </details>}
                </>}
                {!lanInfo && !lanMessage && <span className="field-hint" role="status">{tr("Проверяю подключение…", "Checking connection…")}</span>}
                {lanInfo?.error && <span className="field-hint" role="alert">{lanInfo.error}</span>}
                {lanMessage && <span className="field-hint" role="status">{lanMessage}</span>}
              </div>
            </div>
          </GlassDialog>
        )}
        {queueToast && (
          <div className="panel-body" style={{ paddingTop: "var(--space-xs)", paddingBottom: "var(--space-xs)" }}>
            <div className="notice notice-ok" role="status">
              <span>{queueToast}</span>
            </div>
          </div>
        )}

      </section>

      {runningJob && <div className="queue-workspace">
        <motion.section key={runningJob.id} className="queue-hero" layoutId={"queue-item-" + runningJob.id}
          data-indicator={indicatorKind || undefined}
          data-paused={Boolean(runningJob.paused || queue.paused)}
          initial={{ opacity: 0.7 }} animate={{ opacity: 1 }}
          transition={{ layout: { duration: 0.36, ease: [0.16, 1, 0.3, 1] }, opacity: { duration: 0.18 } }}
          aria-label={tr("Активное задание", "Active job")}>
          <div className="queue-active-heading">
            <div>
              <div className="queue-stage-caption">
                {!indicatorKind && <StudioSignal name="queue" />}
                <span className="queue-stage-label">{queue.paused || runningJob.paused ? tr("На паузе", "Paused")
                  : runningJob.progress?.stage_label || tr("Рендер выполняется", "Rendering")}</span>
              </div>
              <h2 title={runningJob.input}>{runningJob.file_name}</h2>
              <p className="num queue-active-plan">{runningJob.summary}</p>
              {indicatorKind && runningJob.progress?.pct != null &&
                <strong className="queue-big-progress num">{Math.round(runningJob.progress.pct)}%</strong>}
            </div>
            {indicatorKind ? (
              <QueueIndicator kind={indicatorKind}
                moving={!textureCovered && (runningJob.progress?.stage === "encode" || runningJob.progress?.stage === "vsdrba")} />
            ) : runningJob.progress?.pct != null && (
              <strong className="queue-big-progress num">{Math.round(runningJob.progress.pct)}%</strong>
            )}
          </div>
          {runningJob.progress?.pct != null && <TelemetryScale label={tr("Прогресс рендера", "Render progress")} value={runningJob.progress.pct} />}
          {runningJob.progress && <div className="queue-stage-metrics">
            {runningJob.progress.fps != null && <span className="num">{runningJob.progress.fps.toLocaleString(isEn ? "en-US" : "ru-RU", {minimumFractionDigits:1, maximumFractionDigits:1})} {tr("кадр/с", "fps")}</span>}
            {runningJob.progress.eta_secs != null && <span>{tr("Осталось", "Remaining")} <b>{formatSecs(runningJob.progress.eta_secs, isEn)}</b></span>}
            {runningJob.progress.total > 0 && <span>{tr("Кадры", "Frames")} <b className="num">{runningJob.progress.frame} / {runningJob.progress.total}</b></span>}
          </div>}
          {pausedBy.length > 0 && <div role="status" className="queue-holds">
            {pausedBy.map((reason) => <p key={reason}>{pauseMessages[reason] ?? reason}</p>)}
          </div>}
          {!runningJob.media.is_image && !runningJob.media.is_cbz &&
            <p className="queue-resume">{tr("Восстановление", "Recovery")} — {resumeLabel(runningJob.settings, runningJob.media, isEn, runningJob)}</p>}
          <SegmentTimeline key={"segments-"+runningJob.id} job={runningJob} />
          {renderQueueRow(runningJob)}
        </motion.section>
      <QueueProbePanel jobs={queue.jobs} running={queue.running} />
      {/* CASE A: REAL-TIME IN-PROGRESS LIVE PREVIEW (during active encoding / interpolation) */}
      {settings.queue_live_preview && isShowingRunning && runningJob && (
        <section className="panel queue-live-panel studio-enter" aria-labelledby="queue-running-live-title">
          <div className="panel-head">
            <div className="slider-row" style={{ flex: 1, minWidth: "240px", flexWrap: "wrap" }}>
              <span className="tag tag-live">
                <span>{frozenFrame ? tr("Кадр закреплён", "Frame pinned") : tr("В эфире", "Live")}</span>
              </span>
              <h2 id="queue-running-live-title" className="panel-title" title={runningJob.input}>
                {!runningJob.settings.upscale_enabled && runningJob.settings.rife.enabled
                  ? tr("Живой предпросмотр интерполяции", "Live Interpolation Stream")
                  : tr("Живой предпросмотр обработки", "Live Processing Stream")}
              </h2>
            </div>

            <div className="seg-row">
              <button
                type="button"
                className="seg-btn seg-btn-sm"
                data-active={runMode === "frame"}
                aria-pressed={runMode === "frame"}
                onClick={() => setRunMode("frame")}
              >
                {tr("Живой кадр", "Live frame")}
              </button>
              <button
                type="button"
                className="seg-btn seg-btn-sm"
                data-active={runMode === "split"}
                aria-pressed={runMode === "split"}
                onClick={() => setRunMode("split")}
              >
                {tr("Шторка До / После", "Split Before / After")}
              </button>
              <button
                type="button"
                className="seg-btn seg-btn-sm"
                data-active={runMode === "motion"}
                aria-pressed={runMode === "motion"}
                onClick={() => setRunMode("motion")}
              >
                {tr("Движение / FPS", "Live motion / FPS")}
              </button>
            </div>
          </div>

          <div className="panel-body">
            {/* Live telemetry & controls bar */}
            <div className="live-telemetry-bar">
              <div className="seg-row" style={{ gap: "var(--space-sm)" }}>
                <span className="spec-v-gold">{runningJob.summary}</span>
                {displayedRunFrame && (
                  <span className="num">
                    {tr("Кадр", "Frame")} {displayedRunFrame.frame}
                    {displayedRunFrame.total > 0 ? ` / ${displayedRunFrame.total}` : ""} (
                    {formatDurationMs(displayedRunFrame.pts_ms, isEn)})
                  </span>
                )}
                {runOutFpsLabel && (
                  <span className="tag tag-gold num">
                    {tr("Выход:", "Target:")} {runOutFpsLabel}
                  </span>
                )}
                {runningJob.progress?.fps != null && (
                  <span className="panel-sub num">
                    {tr("Скорость:", "Speed:")}{" "}
                    {isEn
                      ? runningJob.progress.fps.toFixed(1)
                      : runningJob.progress.fps.toFixed(1).replace(".", ",")}{" "}
                    {tr("кадр/с", "fps")}
                  </span>
                )}
              </div>

              <div className="seg-row">
                {runMode !== "motion" ? (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={!streamFrame && !frozenFrame}
                    onClick={() =>
                      setFrozenFrame((cur) => (cur ? null : streamFrame))
                    }
                  >
                    {frozenFrame
                      ? tr("Продолжить LIVE", "Resume LIVE")
                      : tr("Пауза кадра", "Freeze frame")}
                  </button>
                ) : (
                  isTauriEnv() && (
                    <>
                      <label className="check-row">
                        <input type="checkbox" role="switch" className="switch-control"
                          checked={preferTexture} onChange={(e) => setPreferTexture(e.target.checked)} />
                        <span>{tr("Прямой вывод D3D11", "Direct D3D11 preview")}</span>
                      </label>
                      {!usingTexture && (
                      <>
                      <label className="check-row">
                        <input
                          type="checkbox"
                          checked={autoRefreshMotion}
                          onChange={(e) => setAutoRefreshMotion(e.target.checked)}
                        />
                        <span>{tr("Автообновление", "Auto refresh")}</span>
                      </label>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={runMotionLoading}
                        onClick={() => void fetchLiveMotion(runningJob.id, true)}
                      >
                        {runMotionLoading
                          ? tr("Сборка…", "Updating…")
                          : tr("Обновить фрагмент", "Refresh clip")}
                      </button>
                      </>
                      )}
                    </>
                  )
                )}
              </div>
            </div>

            {runMode === "motion" && (
              <span className="field-hint">
                {usingTexture ? tr("Текстура D3D11 · до 30 кадров/с", "D3D11 texture · up to 30 FPS")
                  : runMotion?.mode === "direct" ? tr("Поток рендера · ", "Render stream · ")
                  : runMotion?.mode === "d3d11" ? "D3D11VA · " : runMotion ? "CPU · " : ""}
                {!usingTexture && tr("Последние обработанные кадры в выходной частоте.", "Latest processed frames at the output frame rate.")}
              </span>
            )}

            {runMode === "motion" && !usingTexture && runMotionStatus && (
              <div className="notice notice-gold" role="status">
                <span>{runMotionStatus}</span>
              </div>
            )}

            {runMode === "motion" && !isTauriEnv() ? (
              <DemoLiveMotionStage
                job={runningJob}
                liveFrame={displayedRunFrame}
                en={isEn}
              />
            ) : runMode === "motion" ? (
              <div ref={textureHost} className="queue-motion-surface" data-texture-active={usingTexture}>
              {!usingTexture && runMotion ? (
              <video
                className="queue-live-video"
                src={runMotion.url}
                poster={displayedRunFrame?.output ?? "/app-icon.png"}
                controls
                autoPlay
                muted
                onError={() => {
                  if (runMotion.mode !== "direct" || motionDirect.current === "disabled") return;
                  motionDirect.current = "disabled";
                  if (motionPending.current) URL.revokeObjectURL(motionPending.current.url);
                  motionPending.current = null;
                  motionCurrent.current = null;
                  setRunMotion(null);
                  if (liveMotionJob) void fetchLiveMotion(liveMotionJob, true);
                }}
                onEnded={(event) => {
                  const pending = motionPending.current;
                  if (pending) {
                    motionPending.current = null;
                    motionCurrent.current = pending;
                    setRunMotion(pending);
                  } else {
                    event.currentTarget.currentTime = 0;
                    void event.currentTarget.play().catch(() => {});
                  }
                }}
                playsInline
              />
              ) : !usingTexture && displayedRunFrame ? (
                <img src={displayedRunFrame.output}
                  alt={tr("Обрабатываемый кадр", "Processed frame")} draggable={false} />
              ) : null}
              </div>
            ) : displayedRunFrame ? (
              <div
                ref={stageRef}
                className="preview-stage optic-preview"
                style={{
                  cursor:
                    runMode === "split" && runSource ? "ew-resize" : "default",
                }}
                onPointerDown={(e) => {
                  if (runMode !== "split" || !runSource || e.button !== 0) return;
                  draggingRef.current = true;
                  e.currentTarget.setPointerCapture(e.pointerId);
                  updateCurtainFromClientX(e.clientX);
                }}
                onPointerMove={(e) => {
                  if (draggingRef.current) {
                    updateCurtainFromClientX(e.clientX);
                  }
                }}
                onPointerUp={(e) => {
                  if (draggingRef.current) {
                    draggingRef.current = false;
                    try {
                      e.currentTarget.releasePointerCapture(e.pointerId);
                    } catch {
                      /* ignore */
                    }
                  }
                }}
              >
                <div className="preview-layer-wrap">
                  <img
                    className="preview-layer"
                    src={displayedRunFrame.output}
                    onLoad={(event) => sampleFrameTint(event, runningJob.id)}
                    alt={tr("Обрабатываемый кадр в реальном времени", "Live processed frame")}
                    draggable={false}
                  />
                </div>

                {runMode === "split" && runSource && (
                  <>
                    <div
                      className="preview-layer-wrap"
                      style={{ clipPath: `inset(0 ${100 - liveSplitPct}% 0 0)` }}
                    >
                      <img
                        className="preview-layer"
                        src={runSource.source}
                        alt={tr("Исходный кадр этого же момента", "Matching source frame")}
                        draggable={false}
                      />
                    </div>

                    <div
                      className="preview-divider"
                      style={{ transform: `translate3d(${liveSplitPct}cqw, 0, 0)` }}
                      aria-hidden="true"
                    >
                      <div className="preview-divider-line" />
                      <div className="preview-handle">
                        <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
                          <path
                            d="M5.5 4.5L2.2 8l3.3 3.5M10.5 4.5L13.8 8l-3.3 3.5"
                            stroke="currentColor"
                            strokeWidth="1.5"
                            strokeLinecap="round"
                            strokeLinejoin="round"
                          />
                        </svg>
                      </div>
                    </div>

                    <span className="preview-corner preview-corner-left num">
                      {tr("Исходник", "Source")} · {runSource.src_width}×{runSource.src_height}
                    </span>
                  </>
                )}

                <span className="preview-corner preview-corner-right num">
                  {runRightBadge}
                </span>
              </div>
            ) : (
              <div className="empty-state">
                <div>
                  {runningJob.progress?.stage === "build_engine"
                    ? tr(
                        "Компиляция движка TensorRT под текущее разрешение…",
                        "Building TensorRT engine for current resolution…",
                      )
                    : tr(
                        "Инициализация конвейера GPU: ожидание первого обработанного кадра…",
                        "Initializing GPU pipeline: waiting for the first processed frame…",
                      )}
                </div>
                <div className="field-hint">
                  {tr(
                    "Живые кадры начнут поступать автоматически каждую секунду сразу после старта кодирования.",
                    "Live frames will stream automatically every second as soon as frame encoding begins.",
                  )}
                </div>
                <div className="progress-track" style={{ maxWidth: "360px" }}>
                  <div className="progress-indeterminate" />
                </div>
              </div>
            )}
          </div>
        </section>
      )}

      </div>}

      {/* CASE B: COMPLETED FILE PREVIEW (when queue is idle or user pinned a finished job) */}
      {settings.queue_live_preview && !isShowingRunning && activeDone && (
        <section className="panel" aria-labelledby="queue-live-title">
          <div className="panel-head">
            <div className="slider-row" style={{ flex: 1, minWidth: "240px", flexWrap: "wrap" }}>
              <span className="tag tag-ok">{tr("Готовый файл", "Completed")}</span>
              <h2 id="queue-live-title" className="panel-title">
                {tr("Предпросмотр готового результата", "Completed Output Preview")}
              </h2>
              {doneJobs.length > 1 ? (
                <div className="select-wrap" style={{ maxWidth: "340px" }}>
                  <GlassSelect
                    aria-label={tr("Выбор готового видео", "Select completed video")}
                    value={activeDone.id}
                    onValueChange={(value) => setPinnedJobId(value)}
                  >
                    {doneJobs.map((dj) => (
                      <option key={dj.id} value={dj.id}>
                        {dj.file_name} ({dj.summary})
                      </option>
                    ))}
                  </GlassSelect>
                </div>
              ) : (
                <span className="mono-path" title={activeDone.output}>
                  {middleEllipsis(activeDone.file_name, 44)}
                </span>
              )}
              {runningJob && (
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={() => setPinnedJobId(null)}
                >
                  {tr("К живому рендеру", "Back to LIVE")}
                </button>
              )}
            </div>

            <div className="seg-row">
              <button
                type="button"
                className="seg-btn seg-btn-sm"
                data-active={doneMode === "after"}
                aria-pressed={doneMode === "after"}
                onClick={() => handleDoneModeSwitch("after")}
              >
                {tr("Готовый кадр", "Output frame")}
              </button>
              <button
                type="button"
                className="seg-btn seg-btn-sm"
                data-active={doneMode === "split"}
                aria-pressed={doneMode === "split"}
                onClick={() => handleDoneModeSwitch("split")}
              >
                {tr("Шторка До / После", "Split Before / After")}
              </button>
              {isTauriEnv() && !activeDone.media.is_image && !activeDone.media.is_sequence && !activeDone.media.is_cbz &&
                <button type="button" className="seg-btn seg-btn-sm" aria-pressed={doneMode==="pair"} data-active={doneMode==="pair"}
                  onClick={()=>handleDoneModeSwitch("pair")}>{tr("Сравнить в движении","Compare motion")}</button>}
              {isTauriEnv() && !activeDone.media.is_image && (
                <button
                  type="button"
                  className="seg-btn seg-btn-sm"
                  data-active={doneMode === "clip"}
                  aria-pressed={doneMode === "clip"}
                  onClick={() => handleDoneModeSwitch("clip")}
                >
                  {tr("Видеофрагмент 6 с", "6s Video Clip")}
                </button>
              )}
            </div>
          </div>

          <div className="panel-body">
            <div className="field-grid">
              <div className="field">
                {activeDone.media.is_image ? (
                  <>
                    <span className="field-label">{tr("Готовое изображение", "Completed image")}</span>
                    <span className="field-hint">
                      {tr(
                        "Используйте «Шторка До / После», чтобы сравнить исходник и готовый файл.",
                        "Use 'Split Before / After' to compare the source and upscaled image.",
                      )}
                    </span>
                  </>
                ) : (
                  <>
                    <div className="field-head">
                      <label htmlFor="queue-live-range" className="field-label">
                        {tr("Позиция в готовом файле", "Timestamp in completed video")}
                      </label>
                      <span className="field-val">
                        {formatDurationMs(Math.max(1,doneSec * 1000), isEn)} /{" "}
                        {formatDurationMs(doneDurationSec * 1000, isEn)}
                      </span>
                    </div>
                    <div className="slider-row">
                      <input
                        id="queue-live-range"
                        type="range"
                        className="range-input"
                        min={0}
                        max={Math.max(0.2, doneDurationSec - 0.12)}
                        step={0.5}
                        value={Math.min(doneSec, doneDurationSec)}
                        onChange={(e) => setDoneSec(Number(e.target.value))}
                        onPointerDown={()=>{scrubbing.current=true}}
                        onPointerCancel={()=>{scrubbing.current=false}}
                        onPointerUp={e=>{scrubbing.current=false;void loadDonePreview(activeDone,Number(e.currentTarget.value),doneMode)}}
                        onKeyUp={() => void loadDonePreview(activeDone, doneSec, doneMode)}
                      />
                      <div className="seg-row">
                        {[0.1, 0.25, 0.5, 0.75].map((ratio) => {
                          const t = Math.round(doneDurationSec * ratio * 10) / 10;
                          return (
                            <button
                              key={ratio}
                              type="button"
                              className="seg-btn seg-btn-sm"
                              onClick={() => {
                                setDoneSec(t);
                                void loadDonePreview(activeDone, t, doneMode);
                              }}
                            >
                              {Math.round(ratio * 100)}%
                            </button>
                          );
                        })}
                      </div>
                    </div>
                  </>
                )}
              </div>

              <div className="field" style={{ justifyContent: "flex-end" }}>
                <div className="seg-row" style={{ justifyContent: "flex-end" }}>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={doneLoading}
                    onClick={() => void loadDonePreview(activeDone, doneSec, doneMode)}
                  >
                    {doneLoading
                      ? tr("Декодирование…", "Decoding…")
                      : tr("Обновить", "Refresh")}
                  </button>
                  {isTauriEnv() && (
                    <>
                      {!activeDone.media.is_image && !activeDone.media.is_cbz && (
                        <button
                          type="button"
                          className="btn btn-secondary btn-sm"
                          disabled={mpvBusyId === activeDone.id}
                          onClick={() => void handleOpenMpvCompare(activeDone)}
                          title={tr(
                            "Открыть синхронное 10-бит/HDR сравнение До/После во внешнем плеере mpv (клавиши 1 / 2 / 3)",
                            "Launch 10-bit/HDR synchronized split comparison in external mpv (keys 1 / 2 / 3)",
                          )}
                        >
                          {mpvBusyId === activeDone.id
                            ? tr("Запуск mpv…", "Launching mpv…")
                            : tr("Сравнить в mpv", "Compare in mpv")}
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() =>
                          void invoke("open_path_default", { path: activeDone.output }).catch(
                            (e) => setQueueError(String(e)),
                          )
                        }
                      >
                        {activeDone.media.is_image
                          ? tr("Открыть файл", "Open image")
                          : tr("Открыть в плеере", "Open in player")}
                      </button>
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        onClick={() => void invoke("reveal_path", { path: activeDone.output })}
                      >
                        {tr("Показать файл", "Reveal file")}
                      </button>
                    </>
                  )}
                </div>
              </div>
            </div>

            {doneError && (
              <div className="notice notice-error" role="alert">
                <span>{doneError}</span>
              </div>
            )}

            {doneLoading && (
              <div className="progress-track" aria-busy="true">
                <div className="progress-indeterminate" />
              </div>
            )}

            {!activeDone.media.is_image&&!activeDone.media.is_cbz&&!activeDone.settings.container.startsWith("seq_")&&<Inspection key={"inspection-"+activeDone.id} job={activeDone} sec={doneSec} seek={t=>{setDoneSec(t);void loadDonePreview(activeDone,t,doneMode)}}/>}
            {doneMode==="pair" ? (clipPair && <ClipPlayer urls={clipPair.urls} job={activeDone} start={clipPair.start} onPosition={syncScreening}
              labels={[tr("Исходник","Original"),tr("Результат","Output")]} fps={activeDone.verified_output?.fps||24}/>) : doneMode === "clip" && doneClipUrl ? (
              <video
                className="queue-live-video"
                src={doneClipUrl}
                poster={doneFrame?.output ?? "/app-icon.png"}
                controls
                autoPlay
                muted
                loop
                playsInline
              />
            ) : (
              doneFrame && (
                <div
                  ref={stageRef}
                  className="preview-stage optic-preview"
                  style={{
                    aspectRatio: doneFrame.out_width + " / " + doneFrame.out_height,
                    maxWidth: "calc(clamp(220px, 100dvh - 245px, 900px) * " + (doneFrame.out_width / Math.max(1, doneFrame.out_height)) + ")",
                    marginInline: "auto",
                    cursor:
                      doneMode === "split" && doneFrame.source && !pickedInterpolation ? "ew-resize" : "default",
                  }}
                  onPointerDown={(e) => {
                    if (pickedInterpolation || doneMode !== "split" || !doneFrame.source || e.button !== 0) return;
                    draggingRef.current = true;
                    e.currentTarget.setPointerCapture(e.pointerId);
                    updateCurtainFromClientX(e.clientX);
                  }}
                  onPointerMove={(e) => {
                    if (draggingRef.current) {
                      updateCurtainFromClientX(e.clientX);
                    }
                  }}
                  onPointerUp={(e) => {
                    if (draggingRef.current) {
                      draggingRef.current = false;
                      try {
                        e.currentTarget.releasePointerCapture(e.pointerId);
                      } catch {
                        /* ignore */
                      }
                    }
                  }}
                >
                  <div className="preview-layer-wrap">
                    <img
                      className="preview-layer"
                      src={pickedInterpolation?.image ?? doneFrame.output}
                      alt={pickedInterpolation?.label ?? tr("Готовый обработанный кадр", "Completed output frame")}
                      onLoad={(event) => sampleFrameTint(event, activeDone.id)}
                      draggable={false}
                    />
                  </div>

                  {!pickedInterpolation && doneMode === "split" && doneFrame.source && (
                    <>
                      <div
                        className="preview-layer-wrap"
                        style={{ clipPath: `inset(0 ${100 - liveSplitPct}% 0 0)` }}
                      >
                        <img
                          className="preview-layer"
                          src={doneFrame.source}
                          alt={tr("Исходный кадр", "Original source frame")}
                          draggable={false}
                        />
                      </div>

                      <div
                        className="preview-divider"
                        style={{ transform: `translate3d(${liveSplitPct}cqw, 0, 0)` }}
                        aria-hidden="true"
                      >
                        <div className="preview-divider-line" />
                        <div className="preview-handle">
                          <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
                            <path
                              d="M5.5 4.5L2.2 8l3.3 3.5M10.5 4.5L13.8 8l-3.3 3.5"
                              stroke="currentColor"
                              strokeWidth="1.5"
                              strokeLinecap="round"
                              strokeLinejoin="round"
                            />
                          </svg>
                        </div>
                      </div>

                      <span className="preview-corner preview-corner-left num">
                        {tr("Исходник", "Source")} · {doneFrame.src_width}×{doneFrame.src_height}
                      </span>
                    </>
                  )}

                  <span className="preview-corner preview-corner-right num">
                    {pickedInterpolation
                      ? `${pickedInterpolation.label} · ${formatDurationMs(pickedInterpolation.time, isEn)}`
                      : `${doneRightTitle} · ${doneFrame.out_width}×${doneFrame.out_height}`}
                  </span>
                </div>
              )
            )}
            {doneFrame && doneMode !== "pair" && doneMode !== "clip" && !queue.running && <InterpolationStrip
              key={`${activeDone.id}:${doneSec}`}
              job={activeDone}
              sec={doneSec}
              onFrame={(frame, label) => setPickedTriplet(frame && label
                ? { job: activeDone.id, sec: doneSec, time: frame[0], image: frame[1], label } : null)}
            />}
            <SegmentTimeline key={activeDone.id} job={activeDone} />
          </div>
        </section>
      )}

      {/* Jobs List Panel */}
      <section className="queue-list" aria-label={tr("Список заданий очереди", "Queued jobs list")}>
        {(queuedCount > 0 || finishedCount > 0 || queue.jobs.length > 1) && <div className="queue-list-heading"><h2>{tr("Задания", "Jobs")}</h2><span>{tr("В ожидании", "Waiting")}: {queuedCount}</span></div>}
        <div className="queue-list-body">
          {queueError && (
            <div className="notice notice-error" role="alert">
              <span>{queueError}</span>
            </div>
          )}

          {queue.jobs.length === 0 ? (
            <div className="empty-state studio-state" data-state="empty">
              <OpticArt name="models" className="queue-empty-art" />
              <div>{tr("Очередь обработки пуста", "Processing queue is empty")}</div>
              <div className="field-hint">
                {tr(
                  "Открой видео или папку в разделе «Рендер». Отметь нужные серии и нажми «В очередь».",
                  "Open a video or folder in Render. Select the episodes you want and choose Queue.",
                )}
              </div>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => setTab("render")}
              >
                {tr("Открыть рендер", "Open Render")}
              </button>
            </div>
          ) : (
            <>
              {queue.jobs.filter((job) => job.status === "running" && job.id !== runningJob?.id).map((job) =>
                <section key={job.id} className="queue-parallel">
                  <h3>{job.file_name}</h3>
                  <p>{job.progress?.stage_label || tr("Рендер выполняется", "Rendering")}</p>
                  {job.progress?.pct != null && <TelemetryScale label={tr("Прогресс рендера", "Render progress")} value={job.progress.pct} />}
                  <SegmentTimeline job={job} />
                  {renderQueueRow(job)}
                </section>
              )}
              {queue.jobs.filter((job) => job.status === "queued").map((job) => renderQueueRow(job))}
              {finishedCount > 0 && (
                <>
                  <h3 className="queue-history-heading">{tr("Последнее завершённое задание", "Last finished job")}</h3>
                  {renderQueueRow(completedJobs[0], completedJobs[0].status === "done" && !runningJob && queuedCount === 0)}
                  {finishedCount > 1 && <details className="queue-history">
                    <summary><span>{tr("История заданий", "Job history")}</span><span className="num">{finishedCount - 1}</span><StudioIcon className="disclosure-arrow" name="chevron" /></summary>
                    <div className="queue-history-rows">{completedJobs.slice(1).map((job, index) => {
                      const day = finishedDay(job);
                      return <div key={job.id} className="queue-history-entry">
                        {(index === 0 || day !== finishedDay(completedJobs[index])) && <h4>{day}</h4>}
                        {renderQueueRow(job)}
                      </div>;
                    })}</div>
                  </details>}
                </>
              )}
            </>
          )}
        </div>
      </section>
    </div>
  );
}
