import { readPreference, savePreference } from "./lib/storage";
import { fp8AvailableFor } from "./lib/backend";
import {Activity} from "./components/Library";
import {GpuChart} from "./components/Desk";
import { GlassSelect } from "./components/GlassSelect";
import { lazy, Suspense, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { AnimatePresence, MotionConfig, motion } from "motion/react";
import { isTauriEnv, useStudioStore, type StudioTab } from "./stores/studioStore";
import { useI18n } from "./i18n";
import { formatBytes } from "./lib/format";
import type { GpuTelemetry } from "./types";
import { RenderPage } from "./pages/RenderPage";
import { StartupTrtModal } from "./components/StartupTrtModal";
import { ChevronDownIcon } from "./components/Icons";
import { StudioIcon } from "./components/StudioIcon";
import { TelemetryScale } from "./components/TelemetryScale";
import { OpticArt } from "./components/Optics";
import { WindowControls, handleTitlebarMouseDown } from "./components/WindowControls";

const QueuePage = lazy(() => import("./pages/QueuePage").then(({ QueuePage }) => ({ default: QueuePage })));
const ComponentsPage = lazy(() => import("./pages/ComponentsPage").then(({ ComponentsPage }) => ({ default: ComponentsPage })));
const SettingsPage = lazy(() => import("./pages/SettingsPage").then(({ SettingsPage }) => ({ default: SettingsPage })));
const GuidePage = lazy(() => import("./pages/GuidePage").then(({ GuidePage }) => ({ default: GuidePage })));

function playCompletionChime() {
  try {
    const AudioCtx = window.AudioContext || (window as unknown as { webkitAudioContext: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) return;
    const ctx = new AudioCtx();
    const now = ctx.currentTime;
    const notes = [587.33, 880];
    notes.forEach((freq, idx) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = "sine";
      osc.frequency.setValueAtTime(freq, now + idx * 0.14);
      gain.gain.setValueAtTime(0.0001, now + idx * 0.14);
      gain.gain.exponentialRampToValueAtTime(0.08, now + idx * 0.14 + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + idx * 0.14 + 0.34);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + idx * 0.14);
      osc.stop(now + idx * 0.14 + 0.36);
    });
    setTimeout(() => {
      void ctx.close().catch(() => {});
    }, 900);
  } catch {
    /* ignore audio errors */
  }
}

const TAB_IDS: StudioTab[] = ["render", "queue", "components", "settings", "guide"];

export function App() {
  const [rail, setRail] = useState(() => window.matchMedia("(min-width: 981px)").matches);
  useEffect(() => {
    const query = window.matchMedia("(min-width: 981px)");
    const sync = () => setRail(query.matches);
    query.addEventListener("change", sync);
    sync();
    return () => query.removeEventListener("change", sync);
  }, []);
  const { isEn, tr } = useI18n();
  const booting = useStudioStore((s) => s.booting);
  const bootError = useStudioStore((s) => s.bootError);
  const activeTab = useStudioStore((s) => s.activeTab);
  const setTab = useStudioStore((s) => s.setTab);
  const openSettingsPage = useStudioStore((s) => s.openSettingsPage);
  const init = useStudioStore((s) => s.init);
  const queue = useStudioStore((s) => s.queue);
  const engineChecked=useRef(false);
  useEffect(()=>{
    if(booting||bootError||queue.running||engineChecked.current||!isTauriEnv()||readPreference("aus.autoEngine")!=="yes")return;
    engineChecked.current=true;
    void invoke<boolean>("update_managed_engine").then(changed=>{
      savePreference("aus.engineResult",changed?"updated":"checked");
    }).catch(e=>savePreference("aus.engineResult","error "+String(e)))
      .finally(()=>window.dispatchEvent(new Event("aus-engine-result")));
  },[booting,bootError,queue.running]);
  const hardware = useStudioStore((s) => s.hardware);
  const settings = useStudioStore((s) => s.settings);
  const updateAppSettings = useStudioStore((s) => s.updateAppSettings);
  const refreshHardware = useStudioStore((s) => s.refreshHardware);
  const trtModalOpen = useStudioStore((s) => s.trtModalOpen);
  const setTrtModalOpen = useStudioStore((s) => s.setTrtModalOpen);

  const tabRefs = useRef<(HTMLButtonElement | null)[]>([]);
  const hwMenuRef = useRef<HTMLDivElement | null>(null);
  const [hwOpen, setHwOpen] = useState(false);
  const [compact,setCompact]=useState(()=>readPreference("desk.compact")==="true");
  const [points,setPoints]=useState<GpuTelemetry[]>([]);
  const [telemetry, setTelemetry] = useState<GpuTelemetry | null>(null);
  const [postModal, setPostModal] = useState<{
    action: "notify" | "sleep" | "shutdown";
    done: number;
    failed: number;
    secsLeft: number;
  } | null>(null);
  useEffect(()=>{
    if(telemetry)setPoints(prev=>prev[prev.length-1]?.gpu_name===telemetry.gpu_name?[...prev.slice(-30),telemetry]:[telemetry]);
  },[telemetry]);
  const [lowDiskNotice, setLowDiskNotice] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    let sampling=false;
    const poll = async () => {
      if (document.hidden || sampling || !alive) return;
      if (import.meta.env.DEV && !isTauriEnv()) {
        const busy = queue.running && !queue.paused;
        if (alive) {
          setTelemetry({
            gpu_name: "NVIDIA GeForce RTX 4070 Laptop GPU",
            vendor: "nvidia",
            vram_used_bytes: busy ? 5_480_000_000 : 1_840_000_000,
            vram_total_bytes: 8_589_934_592,
            gpu_load_pct: busy ? 91 : 4,
            mem_load_pct: busy ? 64 : 21,
            temp_c: busy ? 67 : 44,
            power_w: busy ? 84.5 : 11.2,
          });
        }
        return;
      }
      try {
        sampling=true;
        const t = await invoke<GpuTelemetry | null>("get_gpu_telemetry");
        if (alive && t) setTelemetry(t);
      } catch {
        /* ignore */
      }
      finally { sampling=false; }
    };
    void poll();
    const id = setInterval(() => void poll(), queue.running && !queue.paused ? 2000 : 10000);
    document.addEventListener("visibilitychange",poll);
    return () => {
      document.removeEventListener("visibilitychange",poll);
      alive = false;
      clearInterval(id);
    };
  }, [settings.device, queue.running, queue.paused]);

  useEffect(() => {
    if (!isTauriEnv()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    let unlistenDisk: (() => void) | undefined;
    void listen<{ action: string; done: number; failed: number }>("queue-batch-finished", (ev) => {
        if (disposed) return;
      const act = ev.payload.action;
      if (act === "notify" || act === "sleep" || act === "shutdown") {
        playCompletionChime();
        setPostModal({
          action: act,
          done: ev.payload.done,
          failed: ev.payload.failed,
          secsLeft: act === "shutdown" ? 60 : act === "sleep" ? 15 : 0,
        });
      }
    }).then((fn) => {
      if (disposed) fn(); else unlisten = fn;
    });
    void listen<{ message?: string }>("low-disk-warning", (ev) => {
        if (disposed) return;
      if (ev.payload?.message) {
        setLowDiskNotice(ev.payload.message);
      }
    }).then((fn) => {
      if (disposed) fn(); else unlistenDisk = fn;
    });
    return () => {
      disposed = true;
      if (unlisten) unlisten();
      if (unlistenDisk) unlistenDisk();
    };
  }, []);

  useEffect(() => {
    if (!postModal || postModal.action === "notify") return;
    if (postModal.secsLeft <= 0) {
      const act = postModal.action;
      setPostModal(null);
      if (isTauriEnv()) {
        void invoke("trigger_power_action", { action: act }).catch(() => {});
      }
      return;
    }
    const id = setTimeout(() => {
      setPostModal((prev) => (prev ? { ...prev, secsLeft: prev.secsLeft - 1 } : null));
    }, 1000);
    return () => clearTimeout(id);
  }, [postModal]);

  const tabs: { id: StudioTab; label: string }[] = [
    { id: "render", label: tr("Рендер", "Render") },
    { id: "queue", label: tr("Очередь", "Queue") },
    { id: "components", label: tr("Компоненты", "Components") },
    { id: "settings", label: tr("Настройки", "Settings") },
    { id: "guide", label: tr("Справка", "Guide") },
  ];

  useEffect(() => {
    void init();
  }, [init]);

  useEffect(() => {
    if (trtModalOpen) {
      setHwOpen(false);
    }
  }, [trtModalOpen]);

  useEffect(() => {
    if (!hwOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      const target = e.target as Node | null;
      if (hwMenuRef.current && target && !hwMenuRef.current.contains(target)) {
        setHwOpen(false);
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        setHwOpen(false);
      }
    };
    window.addEventListener("pointerdown", onPointerDown);
    window.addEventListener("keydown", onKeyDown);
    return () => {
      window.removeEventListener("pointerdown", onPointerDown);
      window.removeEventListener("keydown", onKeyDown);
    };
  }, [hwOpen]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (trtModalOpen || document.querySelector(".preview-fs-overlay")) return;
      if (e.ctrlKey && !e.shiftKey && !e.altKey) {
        const idx = /^[1-9]$/.test(e.key)?(readPreference("desk.keys")||"12345").indexOf(e.key):-1;
        if (idx >= 0 && idx < TAB_IDS.length) {
          e.preventDefault();
          setTab(TAB_IDS[idx]);
          tabRefs.current[idx]?.focus();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [setTab, trtModalOpen]);

  const handleTabKeyDown = (e: React.KeyboardEvent, idx: number) => {
    if (e.key === "ArrowRight" || (rail && e.key === "ArrowDown")) {
      e.preventDefault();
      const next = (idx + 1) % TAB_IDS.length;
      setTab(TAB_IDS[next]);
      tabRefs.current[next]?.focus();
    } else if (e.key === "ArrowLeft" || (rail && e.key === "ArrowUp")) {
      e.preventDefault();
      const prev = (idx - 1 + TAB_IDS.length) % TAB_IDS.length;
      setTab(TAB_IDS[prev]);
      tabRefs.current[prev]?.focus();
    }
  };

  const currentRender = queue.jobs.find(j=>j.status==="running" && j.progress);
  const activeJobsCount = queue.jobs.filter(
    (j) => j.status === "running" || j.status === "queued",
  ).length;

  const activeGpu =
    (settings.device !== "auto" && settings.device !== ""
      ? hardware.gpus.find((g) => g.id === settings.device || String(g.index) === settings.device)
      : null) ??
    hardware.gpus.find((g) => g.default) ??
    hardware.gpus[0] ??
    null;

  const backendShort =
    settings.backend === "cuda"
      ? "CUDA"
      : settings.backend === "vulkan"
      ? "Vulkan"
      : settings.backend === "tensorrt"
        ? "TensorRT"
        : settings.backend === "tensorrt-rtx"
          ? "TRT-RTX"
          : settings.backend === "directml"
            ? "DirectML"
            : tr("Авто", "Auto");

  const fp8SupportedGpu = Boolean(
    activeGpu
      ? activeGpu.vendor === "nvidia" && Number(activeGpu.compute_cap ?? 0) >= 8.9
      : hardware.gpus.some((g) => g.vendor === "nvidia" && Number(g.compute_cap ?? 0) >= 8.9),
  );
  const fp8Available = fp8AvailableFor(settings, fp8SupportedGpu);

  if (bootError) {
    return (
      <div className="studio-shell" data-compact={compact}>
        <header className="topbar" onMouseDown={handleTitlebarMouseDown}>
          <div className="topbar-brand">
            <div className="brand-mark">
              <img
                src="/app-icon.png"
                alt="Anime Upscale Studio"
                className="brand-icon-img"
              />
            </div>
            <div className="brand-lockup">
              <span className="brand-title">Anime Upscale Studio</span>
              <span className="brand-sub">{tr("Портативный режим", "Portable mode")}</span>
            </div>
          </div>
          <div className="topbar-right">
            <WindowControls />
          </div>
        </header>
        <main className="workspace" style={{ maxWidth: "680px", paddingTop: "var(--space-2xl)" }}>
          <section className="panel">
            <div className="panel-head">
              <h1 className="panel-title">
                {tr("Папка приложения недоступна для записи", "Application folder is not writable")}
              </h1>
            </div>
            <div className="panel-body">
              <div className="notice notice-error" role="alert">
                <span>{bootError}</span>
              </div>
              <p className="field-hint">
                {tr(
                  "Anime Upscale Studio работает строго портативно и никогда не переносит настройки, очередь или профиль WebView2 скрытно в системную папку AppData. Переместите папку с программой в расположение с правами записи и запустите снова.",
                  "Anime Upscale Studio runs strictly in portable mode and never writes settings, queue state, or WebView2 data into AppData. Move the folder to a writable user location and launch again.",
                )}
              </p>
            </div>
          </section>
        </main>
      </div>
    );
  }

  return (
    <MotionConfig reducedMotion={settings.reduced_motion === "on" ? "always" : settings.reduced_motion === "off" ? "never" : "user"}>
    <div className="studio-shell" data-compact={compact}>
      <header className="topbar" onMouseDown={handleTitlebarMouseDown}>
        <div className="topbar-brand">
          <div className="brand-mark">
            <img
              src="/app-icon.png"
              alt="Anime Upscale Studio"
              className="brand-icon-img"
            />
          </div>
          <div className="brand-lockup">
            <span className="brand-title">Anime Upscale Studio</span>
            <span className="brand-sub">AnimeJaNai Engine 0.35.1</span>
          </div>
        </div>

        <Activity/>
        {rail&&<button type="button" className="desk-toggle no-drag" aria-expanded={!compact}
          title={compact?tr("Развернуть меню","Expand menu"):tr("Свернуть меню","Collapse menu")}
          onClick={()=>{setCompact(!compact);savePreference("desk.compact",String(!compact))}}>
          <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6" aria-hidden="true"><rect x="3" y="4" width="18" height="16" rx="3"/><path d="M9 4v16"/></svg>
        </button>}
        <nav
          className="tablist"
          role="tablist"
          aria-orientation={rail ? "vertical" : "horizontal"}
          aria-label={tr("Разделы студии", "Studio sections")}
          data-inert={trtModalOpen ? "true" : undefined}
        >
          {tabs.map((tab, idx) => {
            const selected = activeTab === tab.id;
            return (
              <button
                key={tab.id}
                ref={(el) => {
                  tabRefs.current[idx] = el;
                }}
                id={`tab-${tab.id}`}
                type="button"
                role="tab"
                className="tab-btn"
                aria-label={tab.label}
                title={tab.label}
                aria-selected={selected}
                aria-controls={`panel-${tab.id}`}
                tabIndex={selected && !trtModalOpen ? 0 : -1}
                disabled={trtModalOpen}
                onClick={() => setTab(tab.id)}
                onKeyDown={(e) => handleTabKeyDown(e, idx)}
              >
                {selected && (
                  <motion.span
                    layoutId="studio-tab-pill"
                    className="tab-pill"
                    aria-hidden="true"
                    transition={{ type: "spring", stiffness: 430, damping: 38, mass: 0.65 }}
                  />
                )}
                <StudioIcon name={tab.id} />
                <span className="tab-label">{tab.label}</span>
                {tab.id === "queue" && queue.jobs.length > 0 && (
                  <span className="tab-count" data-active={queue.running || activeJobsCount > 0}
                    title={currentRender?.progress ? currentRender.file_name+" · "+currentRender.progress.stage_label : undefined}>
                    {currentRender?.progress?.pct!=null && !selected ? Math.min(100,Math.max(0,Math.floor(currentRender.progress.pct)))+"%" : activeJobsCount || queue.jobs.length}
                  </span>
                )}
              </button>
            );
          })}
        </nav>

        <div className="topbar-right">
          <div ref={hwMenuRef} className="topbar-hw-wrap no-drag">
            <button
              type="button"
              className="hw-trigger"
              aria-expanded={hwOpen}
              aria-haspopup="dialog"
              disabled={trtModalOpen}
              onClick={() => setHwOpen((v) => !v)}
              title={tr(
                "Быстрые настройки видеокарты и бэкенда",
                "Quick GPU & backend settings",
              )}
            >
              <StudioIcon name="gpu" />
              <span className="hw-version">{backendShort}</span>
              <span className="hw-gpu-name">
                {activeGpu ? activeGpu.name : tr("Портативный режим", "Portable mode")}
              </span>
              {telemetry && telemetry.vram_total_bytes > 0 && (
                <span
                  className="hw-telemetry num"
                  data-hot={telemetry.vram_used_bytes / telemetry.vram_total_bytes >= 0.9}
                >
                  {telemetry.gpu_load_pct != null && <span className="hw-measure hw-load-value">
                    <span className="hw-mini-meter" aria-hidden="true"><i style={{ transform: `scaleX(${Math.min(100, Math.max(0, telemetry.gpu_load_pct)) / 100})` }} /></span>
                    <span>{telemetry.gpu_load_pct}%</span>
                  </span>}
                  {telemetry.temp_c != null && <span className="hw-measure">{telemetry.temp_c} °C</span>}
                  {telemetry.power_w != null && <span className="hw-measure">{Math.round(telemetry.power_w)} {tr("Вт", "W")}</span>}
                </span>
              )}
              <ChevronDownIcon className="hw-chevron" />
            </button>

            <AnimatePresence>
              {hwOpen && (
                <motion.div
                  role="dialog"
                  aria-label={tr("Быстрые настройки ускорения", "Quick hardware settings")}
                  className="hw-popover"
                  initial={{ opacity: 0, y: -6, scale: 0.98 }}
                  animate={{ opacity: 1, y: 0, scale: 1 }}
                  exit={{ opacity: 0, y: -4, scale: 0.98 }}
                  transition={{ duration: 0.14, ease: [0.16, 1, 0.3, 1] }}
                >
                  <div className="field-head">
                    <span className="field-label">
                      {tr("Быстрые настройки GPU", "Quick GPU Settings")}
                    </span>
                    {activeGpu?.compute_cap && (
                      <span className="tag tag-gold num">SM {activeGpu.compute_cap}</span>
                    )}
                  </div>

                  {telemetry && telemetry.vram_total_bytes > 0 && (() => {
                    const vramPct = Math.min(
                      100,
                      Math.round((telemetry.vram_used_bytes / telemetry.vram_total_bytes) * 100),
                    );
                    return (
                      <div className="hw-telemetry-card">
                        <div className="optic-gpu" data-hot={vramPct >= 90}>
                          <OpticArt name="gpu" />
                          <span className="num" aria-hidden="true">{vramPct}%</span>
                        </div>
                        <div className="field-head">
                          <span className="field-hint">
                            VRAM: {formatBytes(telemetry.vram_used_bytes, isEn)} /{" "}
                            {formatBytes(telemetry.vram_total_bytes, isEn)} ({vramPct}%)
                          </span>
                          <span className="field-val num">
                            {telemetry.gpu_load_pct != null ? `${telemetry.gpu_load_pct}%` : ""}
                            {telemetry.temp_c != null ? ` · ${telemetry.temp_c}°C` : ""}
                            {telemetry.power_w != null ? ` · ${Math.round(telemetry.power_w)} W` : ""}
                          </span>
                        </div>
                        <TelemetryScale label={tr("Видеопамять", "Video memory")} value={vramPct} />
                        {telemetry.gpu_load_pct != null && (
                          <div className="hw-load">
                            <span>{tr("Загрузка GPU", "GPU load")}</span>
                            <TelemetryScale label={tr("Загрузка GPU", "GPU load")} value={telemetry.gpu_load_pct} />
                          </div>
                        )}
                        <GpuChart points={points}/>
                        {vramPct >= 90 && (
                          <span className="field-hint" style={{ color: "var(--color-warning)" }}>
                            {tr(
                              "Занято более 90% VRAM: избегайте параллельных 3D-задач, чтобы не снижать FPS.",
                              "Over 90% VRAM in use: avoid heavy background 3D apps to prevent shared-memory slowdown.",
                            )}
                          </span>
                        )}
                      </div>
                    );
                  })()}

                  <div className="field">
                    <label htmlFor="quick-backend-select" className="field-label">
                      {tr("Нейросетевой бэкенд", "Neural backend")}
                    </label>
                    <div className="select-wrap">
                      <GlassSelect
                        id="quick-backend-select"
                        value={settings.backend}
                        onValueChange={(value) => void updateAppSettings({
                            ...settings,
                            backend: value as typeof settings.backend,
                          })}
                      >
                        <option value="auto">
                          {tr("Авто по модели и видеокарте", "Auto by model and GPU")}
                        </option>
                        <option value="tensorrt">NVIDIA TensorRT 11.4</option>
                        <option value="cuda">NVIDIA CUDA (RTX 30+)</option>
                        <option value="tensorrt-rtx">NVIDIA TensorRT-RTX</option>
                        <option value="vulkan">Vulkan SPIR-V</option>
                        <option value="directml">DirectML DX12</option>
                      </GlassSelect>
                    </div>
                  </div>

                  <div className="field">
                    <label htmlFor="quick-gpu-select" className="field-label">
                      {tr("Видеокарта", "Graphics adapter")}
                    </label>
                    <div className="select-wrap">
                      <GlassSelect
                        id="quick-gpu-select"
                        value={settings.device}
                        onValueChange={(value) => void updateAppSettings({ ...settings, device: value })}
                      >
                        <option value="auto">
                          {tr("Автовыбор дискретной GPU", "Auto discrete GPU")}
                        </option>
                        {hardware.gpus.map((g) => (
                          <option key={g.id} value={g.id}>
                            #{g.index}: {g.name}
                            {g.compute_cap ? ` (SM ${g.compute_cap})` : ""}
                          </option>
                        ))}
                      </GlassSelect>
                    </div>
                  </div>

                  <div className="field">
                    <label htmlFor="quick-decoder-select" className="field-label">
                      {tr("Декодер видео", "Video decoder")}
                    </label>
                    <div className="select-wrap">
                      <GlassSelect
                        id="quick-decoder-select"
                        value={settings.decoder}
                        onValueChange={(value) => void updateAppSettings({
                            ...settings,
                            decoder: value as typeof settings.decoder,
                          })}
                      >
                        <option value="auto">{tr("Автоматически", "Auto")}</option>
                        <option value="nvdec">NVIDIA NVDEC</option>
                        <option value="cpu">CPU</option>
                      </GlassSelect>
                    </div>
                  </div>

                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={settings.native_kernels || settings.backend === "cuda"}
                      disabled={settings.backend === "cuda"}
                      onChange={(e) =>
                        void updateAppSettings({
                          ...settings,
                          native_kernels: e.target.checked,
                        })
                      }
                    />
                    <span>
                      {tr("Нативные GPU-ядра", "Native GPU Kernels")}
                    </span>
                  </label>

                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={settings.native_fp8}
                      disabled={!fp8Available}
                      onChange={(e) =>
                        void updateAppSettings({
                          ...settings,
                          native_fp8: e.target.checked,
                        })
                      }
                    />
                    <span>
                      {tr("Ускорение FP8 (RTX 40 / 50)", "FP8 Acceleration (RTX 40 / 50)")}
                    </span>
                  </label>

                  <div className="hw-popover-foot">
                    <div className="seg-row">
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() => void refreshHardware()}
                      >
                        {tr("Обновить GPU", "Refresh GPUs")}
                      </button>
                      <button
                        type="button"
                        className="btn btn-ghost btn-sm"
                        onClick={() => {
                          setHwOpen(false);
                          setTrtModalOpen(true);
                        }}
                      >
                        TensorRT
                      </button>
                    </div>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => {
                        setHwOpen(false);
                        openSettingsPage("gpu");
                      }}
                    >
                      {tr("Все настройки", "All settings")}
                    </button>
                  </div>
                </motion.div>
              )}
            </AnimatePresence>
          </div>

          <span className="topbar-sep" aria-hidden="true" />
          <WindowControls />
        </div>
      </header>

      <main
        id={`panel-${activeTab}`}
        role="tabpanel"
        aria-labelledby={`tab-${activeTab}`}
        className="workspace"
      >
        {booting ? (
          <div className="skeleton-stack studio-start" aria-busy="true"><img src="/app-icon.png" alt=""/><strong>Anime Upscale Studio</strong>
            <div className="skeleton-line" />
            <div className="skeleton-line" />
            <div className="skeleton-line" />
          </div>
        ) : (
          <AnimatePresence mode="wait" initial={false}>
            <motion.div className="studio-content"
              key={activeTab}
              initial={{ opacity: 0,y:6 }}
              animate={{ opacity: 1,y:0 }}
              exit={{ opacity: 0 }}
              transition={{ duration: 0.17, ease: [0.16, 1, 0.3, 1] }}
            >
              <Suspense fallback={<div className="skeleton-stack" aria-busy="true"><div className="skeleton-line" /><div className="skeleton-line" /></div>}>
                {activeTab === "render" && <RenderPage />}
                {activeTab === "queue" && <QueuePage />}
                {activeTab === "components" && <ComponentsPage />}
                {activeTab === "settings" && <SettingsPage />}
                {activeTab === "guide" && <GuidePage />}
              </Suspense>
            </motion.div>
          </AnimatePresence>
        )}
      </main>
      <StartupTrtModal />

      {lowDiskNotice && (
        <div className="modal-backdrop" role="alertdialog" aria-modal="true">
          <div className="panel modal-dialog">
            <div className="panel-head">
              <h2 className="panel-title">
                {tr("Защита диска: мало свободного места", "Low Disk Space Auto-Pause Guard")}
              </h2>
            </div>
            <div className="panel-body">
              <div className="notice notice-warn">
                <span>{lowDiskNotice}</span>
              </div>
              <div className="seg-row" style={{ justifyContent: "flex-end" }}>
                <button
                  type="button"
                  className="btn btn-primary"
                  onClick={() => setLowDiskNotice(null)}
                >
                  {tr("Понятно", "Dismiss")}
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {postModal && (
        <div className="modal-backdrop" role="dialog" aria-modal="true">
          <div className="panel modal-dialog">
            <div className="panel-head">
              <h2 className="panel-title">
                {postModal.action === "shutdown"
                  ? tr("Выключение ПК после завершения очереди", "System shutdown after queue completion")
                  : postModal.action === "sleep"
                    ? tr("Переход в спящий режим", "Entering sleep mode")
                    : tr("Очередь рендера завершена", "Render queue finished")}
              </h2>
            </div>
            <div className="panel-body">
              <p className="field-hint">
                {tr(
                  `Успешно обработано файлов: ${postModal.done}${postModal.failed > 0 ? `, с ошибками: ${postModal.failed}` : ""}.`,
                  `Completed files: ${postModal.done}${postModal.failed > 0 ? `, failed: ${postModal.failed}` : ""}.`,
                )}
              </p>
              {postModal.action !== "notify" && (
                <div className="notice notice-warn">
                  <span className="num">
                    {postModal.action === "shutdown"
                      ? tr(
                          `Компьютер автоматически выключится через ${postModal.secsLeft} с.`,
                          `Your PC will shut down automatically in ${postModal.secsLeft} s.`,
                        )
                      : tr(
                          `Компьютер перейдёт в спящий режим через ${postModal.secsLeft} с.`,
                          `Your PC will enter sleep mode in ${postModal.secsLeft} s.`,
                        )}
                  </span>
                </div>
              )}
              <div className="seg-row" style={{ justifyContent: "flex-end" }}>
                {postModal.action === "notify" ? (
                  <button
                    type="button"
                    className="btn btn-primary"
                    onClick={() => setPostModal(null)}
                  >
                    {tr("Отлично", "Close")}
                  </button>
                ) : (
                  <>
                    <button
                      type="button"
                      className="btn btn-secondary"
                      onClick={() => setPostModal(null)}
                    >
                      {tr("Отменить действие", "Cancel")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-primary"
                      onClick={() => {
                        const act = postModal.action;
                        setPostModal(null);
                        if (isTauriEnv()) {
                          void invoke("trigger_power_action", { action: act }).catch(() => {});
                        }
                      }}
                    >
                      {tr("Выполнить сейчас", "Run now")}
                    </button>
                  </>
                )}
              </div>
            </div>
          </div>
        </div>
      )}
    </div>
    </MotionConfig>
  );
}
