import {Preferences,Calibration} from "../components/Preferences";
import {DeskSettings} from "../components/Desk";
import { GlassSelect } from "../components/GlassSelect";
import { useEffect, useLayoutEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { isTauriEnv, useStudioStore, type SettingsPageId } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { formatBytes, formatSecs } from "../lib/format";
import "../styles/settings-load.css";
import type { GpuTelemetry, BenchmarkProgress, BenchmarkResult, RoutingRule, StudioAnalytics } from "../types";
import { EncodingSection } from "../components/EncodingSection";
import lottieLicense from "../licenses/lottie-web.txt?raw";
import olaLicense from "../licenses/ola.txt?raw";

function LoadProfiles() {
  const { tr } = useI18n();
  const settings = useStudioStore((s) => s.settings);
  const updateAppSettings = useStudioStore((s) => s.updateAppSettings);
  const [sensor, setSensor] = useState<"checking" | "ready" | "missing">("checking");
  const [pending, setPending] = useState<string | null>(null);
  const { queue_live_preview: preview, thermal_limit_enabled: thermal, game_autopause_enabled: game } = settings;

  useEffect(() => {
    let disposed = false;
    let timer: ReturnType<typeof setTimeout>;
    async function checkSensor() {
      const reading = isTauriEnv()
        ? await invoke<GpuTelemetry | null>("get_gpu_telemetry").catch(() => null)
        : null;
      if (disposed) return;
      setSensor(reading?.temp_c != null ? "ready" : "missing");
      if (isTauriEnv()) timer = setTimeout(checkSensor, 15000);
    }
    setSensor("checking");
    void checkSensor();
    return () => { disposed = true; clearTimeout(timer); };
  }, [settings.device]);

  useEffect(() => { setPending(null); }, [preview, thermal, game, settings.device]);

  // A preset is a patch over three existing controls. The active state follows
  // those controls, including edits made in Queue and General.
  const options = [
    { id: "max", title: tr("Максимум", "Maximum"), preview: false, thermal: false, game: false,
      detail: tr("Без предпросмотра в очереди", "Queue preview off") },
    { id: "balance", title: tr("Баланс", "Balanced"), preview: true, thermal: false, game: false,
      detail: tr("Предпросмотр в очереди", "Queue preview on") },
    { id: "quiet", title: tr("Тихий", "Quiet"), preview: false, thermal: true, game: false,
      detail: tr(`Паузы от ${settings.thermal_limit_c} °C, без просмотра`, `Pauses at ${settings.thermal_limit_c} °C, preview off`) },
    { id: "background", title: tr("Фоновый", "Background"), preview: false, thermal: false, game: true,
      detail: tr("Пауза в игре, без просмотра", "Pause for games, preview off") },
  ];
  type Choice = typeof options[number];
  const active = options.find((opt) => opt.preview === preview && opt.thermal === thermal && opt.game === game);
  const candidate = options.find((opt) => opt.id === pending);
  const protectionsLost = (next: Choice) => [
    thermal && !next.thermal && tr("паузы по температуре", "temperature pauses"),
    game && !next.game && tr("автопаузу в игре", "game auto-pause"),
  ].filter(Boolean).join(", ");
  function apply(next: Choice) {
    setPending(null);
    void updateAppSettings({
      ...useStudioStore.getState().settings,
      queue_live_preview: next.preview,
      thermal_limit_enabled: next.thermal,
      game_autopause_enabled: next.game,
    });
  }
  return (
    <div className="load-profiles">
      <div className="load-profiles-heading">
        <h2 className="panel-title" id="load-profile-title">{tr("Нагрузка на GPU", "GPU workload")}</h2>
        <span role="status">{active?.title ?? tr("Свои настройки", "Custom")}</span>
      </div>
      <div className="load-profile-options" role="group" aria-labelledby="load-profile-title">
        {options.map((opt) => (
          <button type="button" key={opt.id} aria-pressed={opt === active}
            onClick={() => protectionsLost(opt) ? setPending(opt.id) : apply(opt)}>
            <strong>{opt.title}</strong>
            <span>{opt.detail}</span>
          </button>
        ))}
      </div>
      {candidate && (
        <div className="load-profile-confirm">
          <span role="status">{tr(
            `«${candidate.title}» отключит ${protectionsLost(candidate)}.`,
            `Choosing ${candidate.title} turns off ${protectionsLost(candidate)}.`
          )}</span>
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => setPending(null)}>{tr("Отмена", "Cancel")}</button>
          <button type="button" className="btn btn-primary btn-sm" onClick={() => apply(candidate)}>{tr("Применить", "Apply")}</button>
        </div>
      )}
      <p className="field-hint" data-warning={sensor === "missing" && thermal} role="status">
        {sensor === "missing" ? tr("Датчик температуры недоступен. Паузы по температуре не сработают.", "No temperature reading. Temperature pauses cannot run.") :
          sensor === "checking" ? tr("Проверяем датчик температуры…", "Checking the temperature sensor…") :
          tr("Датчик температуры доступен.", "Temperature sensor available.")}
        {" "}{tr("Настройки защиты диска и качества видео сохраняются.", "Disk protection and video quality settings stay unchanged.")}
      </p>
    </div>
  );
}

export function SettingsPage() {
  const { isEn, tr } = useI18n();
  const settings = useStudioStore((s) => s.settings);
  const settingsPage = useStudioStore((s) => s.settingsPage);
  const exportFocus = useStudioStore((s) => s.exportFocus);
  const openSettingsPage = useStudioStore((s) => s.openSettingsPage);
  const setTab = useStudioStore((s) => s.setTab);
  const settingsWriteError = useStudioStore((s) => s.settingsWriteError);
  const systemLanguage = useStudioStore((s) => s.systemLanguage);
  const paths = useStudioStore((s) => s.paths);
  const hardware = useStudioStore((s) => s.hardware);
  const freeBytes = useStudioStore((s) => s.freeBytes);
  const cacheBytes = useStudioStore((s) => s.cacheBytes);
  const queueRunning = useStudioStore((s) => s.queue.running);
  const profiles = useStudioStore((s) => s.profiles);
  const analytics = useStudioStore((s) => s.analytics);
  const explorerMenuEnabled = useStudioStore((s) => s.explorerMenuEnabled);
  const updateAppSettings = useStudioStore((s) => s.updateAppSettings);
  const refreshHardware = useStudioStore((s) => s.refreshHardware);
  const refreshStorageStats = useStudioStore((s) => s.refreshStorageStats);
  const clearCaches = useStudioStore((s) => s.clearCaches);
  const setTrtModalOpen = useStudioStore((s) => s.setTrtModalOpen);
  const setAnalytics = useStudioStore((s) => s.setAnalytics);
  const setExplorerMenuEnabled = useStudioStore((s) => s.setExplorerMenuEnabled);

  const [notices, setNotices] = useState<string>("");
  const [cacheNotice, setCacheNotice] = useState<string | null>(null);
  const [cacheError, setCacheError] = useState<string | null>(null);
  const [confirmClear, setConfirmClear] = useState(false);

  const [benchRunning, setBenchRunning] = useState(false);
  const [benchProgress, setBenchProgress] = useState<BenchmarkProgress | null>(null);
  const [benchResults, setBenchResults] = useState<BenchmarkResult[]>([]);
  const [benchError, setBenchError] = useState<string | null>(null);

  const [watchPathDraft, setWatchPathDraft] = useState(settings.watch_folder_path);
  const [thermalDraft, setThermalDraft] = useState(settings.thermal_limit_c);
  const [lanPortDraft, setLanPortDraft] = useState(String(settings.lan_server_port));
  const [gameProcDraft, setGameProcDraft] = useState(settings.game_process_list);
  const [tgTokenDraft, setTgTokenDraft] = useState(settings.telegram_bot_token);
  const [tgChatDraft, setTgChatDraft] = useState(settings.telegram_chat_id);
  const [discordUrlDraft, setDiscordUrlDraft] = useState(settings.discord_webhook_url);
  const [customTempDraft, setCustomTempDraft] = useState(settings.custom_temp_dir ?? "");
  const [mpvPathDraft, setMpvPathDraft] = useState(settings.mpv_path ?? "");

  const [webhookBusy, setWebhookBusy] = useState(false);
  const [webhookNotice, setWebhookNotice] = useState<string | null>(null);
  const [webhookError, setWebhookError] = useState<string | null>(null);
  const [explorerBusy, setExplorerBusy] = useState(false);
  const [confirmResetAnalytics, setConfirmResetAnalytics] = useState(false);

  useEffect(() => {
    setWatchPathDraft(settings.watch_folder_path);
  }, [settings.watch_folder_path]);

  useEffect(() => {
    setThermalDraft(settings.thermal_limit_c);
  }, [settings.thermal_limit_c]);

  useEffect(() => {
    setLanPortDraft(String(settings.lan_server_port));
  }, [settings.lan_server_port]);

  useEffect(() => {
    setGameProcDraft(settings.game_process_list);
  }, [settings.game_process_list]);

  useEffect(() => {
    setCustomTempDraft(settings.custom_temp_dir ?? "");
  }, [settings.custom_temp_dir]);

  useEffect(() => {
    setMpvPathDraft(settings.mpv_path ?? "");
  }, [settings.mpv_path]);

  useEffect(() => {
    setTgTokenDraft(settings.telegram_bot_token);
    setTgChatDraft(settings.telegram_chat_id);
    setDiscordUrlDraft(settings.discord_webhook_url);
  }, [
    settings.telegram_bot_token,
    settings.telegram_chat_id,
    settings.discord_webhook_url,
  ]);

  const targetGpu =
    settings.device === "auto"
      ? hardware.gpus.find((g) => g.default) ?? hardware.gpus[0]
      : hardware.gpus.find((g) => g.id === settings.device);
  const fp8SupportedGpu = Boolean(
    targetGpu
      ? targetGpu.vendor === "nvidia" && Number(targetGpu.compute_cap ?? 0) >= 8.9
      : hardware.gpus.some((g) => g.vendor === "nvidia" && Number(g.compute_cap ?? 0) >= 8.9),
  );

  useEffect(() => {
    if (!isTauriEnv()) return;
    let unlisten: (() => void) | undefined;
    void listen<BenchmarkProgress>("benchmark-progress", (ev) => {
      if (ev.payload.done) {
        setBenchProgress(null);
      } else {
        setBenchProgress(ev.payload);
      }
    }).then((fn) => {
      unlisten = fn;
    });
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  const runBenchmark = async (mode: "current" | "all") => {
    setBenchRunning(true);
    setBenchError(null);
    setBenchProgress({ label: tr("Подготовка теста…", "Preparing benchmark…"), pct: 5, current: 1, total: mode === "all" ? 4 : 1 });
    try {
      if (!isTauriEnv()) {
        await new Promise((r) => setTimeout(r, 250));
        setBenchResults(
          mode === "all"
            ? [
                { id: "trt_fp8", label: "TensorRT · Native FP8 (RTX 40/50)", fps: 66.8, elapsed_ms: 1437, native_status: "Native (SPANF3 fp8)" },
                { id: "trt_fp16", label: "TensorRT · Native FP16", fps: 49.4, elapsed_ms: 1943, native_status: "Native (SPANF3 mma.sync)" },
                { id: "vulkan", label: "Vulkan · Native", fps: 38.2, elapsed_ms: 2513, native_status: "Native (SPIR-V)" },
                { id: "directml", label: "DirectML (ONNX)", fps: 19.6, elapsed_ms: 4898, native_status: "ONNX / EP" },
              ]
            : [
                { id: "current", label: "TensorRT · Native FP16", fps: 49.4, elapsed_ms: 1943, native_status: "Native (SPANF3 mma.sync)" },
              ],
        );
        return;
      }
      const res = await invoke<BenchmarkResult[]>("run_gpu_benchmark", { mode });
      setBenchResults(res);
    } catch (e) {
      setBenchError(String(e));
    } finally {
      setBenchRunning(false);
      setBenchProgress(null);
    }
  };

  const cancelBenchmark = async () => {
    if (!isTauriEnv()) {
      setBenchRunning(false);
      setBenchProgress(null);
      return;
    }
    await invoke("cancel_gpu_benchmark").catch(() => {});
  };

  useEffect(() => {
    void refreshStorageStats();
  }, [refreshStorageStats]);

  useEffect(() => {
    if (!isTauriEnv()) return;
    void invoke<string>("read_notices").then(setNotices);
  }, [isEn]);

  const handleClearCache = async () => {
    setConfirmClear(false);
    setCacheError(null);
    try {
      const freed = await clearCaches();
      setCacheNotice(
        tr(
          `Очищено кэша движков и предпросмотра: ${formatBytes(freed, false)}`,
          `Cleared engine and preview cache: ${formatBytes(freed, true)}`,
        ),
      );
    } catch (e) {
      setCacheError(String(e));
    }
  };

  const handleToggleExplorerMenu = async (checked: boolean) => {
    setExplorerBusy(true);
    setCacheError(null);
    try {
      if (!isTauriEnv()) {
        setExplorerMenuEnabled(checked);
        return;
      }
      const res = await invoke<boolean>("set_explorer_menu_cmd", { enabled: checked });
      setExplorerMenuEnabled(res);
    } catch (e) {
      setCacheError(String(e));
    } finally {
      setExplorerBusy(false);
    }
  };

  const commitWebhookDrafts = async () => {
    const next = {
      ...settings,
      telegram_bot_token: tgTokenDraft.trim(),
      telegram_chat_id: tgChatDraft.trim(),
      discord_webhook_url: discordUrlDraft.trim(),
    };
    await updateAppSettings(next);
    return next;
  };

  const handleTestWebhook = async () => {
    setWebhookBusy(true);
    setWebhookNotice(null);
    setWebhookError(null);
    try {
      const committed = await commitWebhookDrafts();
      if (!isTauriEnv()) {
        await new Promise((r) => setTimeout(r, 180));
        setWebhookNotice(
          tr(
            "Тестовое уведомление отправлено (демо-режим браузера)",
            "Test notification sent (browser demo mode)",
          ),
        );
        return;
      }
      const res = await invoke<string>("test_webhook_cmd", { settings: committed });
      setWebhookNotice(res);
    } catch (e) {
      setWebhookError(String(e));
    } finally {
      setWebhookBusy(false);
    }
  };

  const handleResetAnalytics = async () => {
    setConfirmResetAnalytics(false);
    try {
      if (!isTauriEnv()) {
        setAnalytics({
          total_jobs_completed: 0,
          total_frames_processed: 0,
          total_reused_frames: 0,
          total_media_seconds: 0,
          total_render_seconds: 0,
          total_output_bytes: 0,
          speedbook: [],
        });
        return;
      }
      const empty = await invoke<StudioAnalytics>("reset_studio_analytics");
      setAnalytics(empty);
    } catch (e) {
      setCacheError(String(e));
    }
  };

  const detectedOsLangLabel = systemLanguage === "en" ? "English" : "Русский";

  useLayoutEffect(() => {
    if (settingsPage !== "export" || !exportFocus) return;
    const target = document.getElementById(exportFocus) ?? document.getElementById("sec-encode-title");
    if (!target) return;
    for (let parent = target.parentElement; parent; parent = parent.parentElement) {
      if (parent instanceof HTMLDetailsElement) parent.open = true;
    }
    if (!target.matches("button, input, select, textarea, [tabindex]")) target.tabIndex = -1;
    target.focus({ preventScroll: true });
    target.scrollIntoView({ block: "center" });
  }, [settingsPage, exportFocus]);

  const sections: { id: SettingsPageId; label: string; detail: string }[] = [
    { id: "general", label: tr("Общие", "General"), detail: tr("Язык, анимация и поведение окна", "Language, motion and window behavior") },
    { id: "export", label: tr("Экспорт", "Export"), detail: tr("Видеокодек, контейнер и файл результата", "Video codec, container and output file") },
    { id: "gpu", label: tr("Ускорение", "Hardware"), detail: tr("Нагрузка, видеокарта и декодер", "Workload, GPU and decoder") },
    { id: "automation", label: tr("Автоматизация", "Automation"), detail: tr("Расписание, папки и телефон", "Schedule, folders and phone") },
    { id: "notifications", label: tr("Уведомления", "Notifications"), detail: "Telegram / Discord" },
    { id: "storage", label: tr("Хранилище", "Storage"), detail: tr("Кэш, файлы и пути", "Cache, files and paths") },
    { id: "analytics", label: tr("Статистика", "Statistics"), detail: tr("История рендера и скорость GPU", "Render history and GPU speed") },
    { id: "licenses", label: tr("Лицензии", "Licenses"), detail: tr("Лицензии и исходники компонентов", "Component licenses and sources") },
  ];
  const current = sections.find((section) => section.id === settingsPage) ?? sections[0];

  return (
    <div className="studio-page settings-page">
      <header className="page-heading">
        <div><h1>{tr("Настройки", "Settings")}</h1>
          <p>{tr("Параметры, которые действуют для всех следующих рендеров.", "Preferences applied to future renders.")}</p></div>
        {settingsPage === "export" && (
          <button type="button" className="btn btn-secondary" onClick={() => setTab("render")}>{tr("К рендеру", "Back to render")}</button>
        )}
      </header>
      <div className="settings-layout">
        <nav className="settings-rail" aria-label={tr("Раздел настроек", "Settings section")}>
          {sections.map((section) => (
            <button type="button" key={section.id} aria-current={section.id === current.id ? "page" : undefined}
              onClick={() => { openSettingsPage(section.id); window.scrollTo({ top: 0 }); }}>
              <strong>{section.label}</strong><span>{section.detail}</span>
            </button>
          ))}
        </nav>
        <div className="settings-content studio-enter" key={current.id}>
          {settingsWriteError && <p className="notice notice-error" role="alert">{settingsWriteError}</p>}
          {current.id === "export" && <>
            <section className="settings-verification">
              <label className="check-row">
                <input type="checkbox" role="switch" className="switch-control" checked={settings.deep_verify}
                  aria-describedby="verify-details"
                  onChange={(e) => void updateAppSettings({ ...settings, deep_verify: e.target.checked })} />
                <span>{tr("Полная проверка видео", "Full video verification")}</span>
              </label>
              <p id="verify-details" className="field-hint">{settings.deep_verify
                ? tr("После рендера проверяем декодирование всего видео. Это займёт дополнительное время.", "After rendering, Studio decodes the entire video to check for errors. This takes extra time.")
                : tr("Быстрая проверка файла остаётся включённой.", "Quick file verification stays on.")}</p>
            </section>
            <EncodingSection />
          </>}
      {/* Interface, Language & Accessibility */}
      {current.id === "general" && (
      <section className="panel" aria-labelledby="set-ui-title">
        <div className="panel-head">
          <h2 id="set-ui-title" className="panel-title">
            {tr("Язык интерфейса и доступность", "Interface Language & Accessibility")}
          </h2>
        </div>
        <div className="panel-body settings-aligned-fields">
          <div className="field">
            <label htmlFor="set-language" className="field-label">
              {tr("Язык интерфейса", "Interface language")}
            </label>
            <div className="select-wrap">
              <GlassSelect
                id="set-language"
                value={settings.language}
                onValueChange={(value) => void updateAppSettings({
                    ...settings,
                    language: value as typeof settings.language,
                  })}
              >
                <option value="auto">
                  {tr(
                    `Автоматически из системы (${detectedOsLangLabel})`,
                    `Automatic from OS (${detectedOsLangLabel})`,
                  )}
                </option>
                <option value="ru">Русский</option>
                <option value="en">English</option>
              </GlassSelect>
            </div>
            <span className="field-hint">
              {tr(
                "При первом запуске язык определяется автоматически из локали Windows и переключается мгновенно без перезапуска.",
                "Detected automatically from your Windows OS locale on first launch and switches live without restarting.",
              )}
            </span>
          </div>

          <div className="field">
            <label htmlFor="set-appearance" className="field-label">{tr("Оформление", "Appearance")}</label>
            <GlassSelect id="set-appearance" value={settings.appearance ?? "wine"}
              onValueChange={(appearance) => void updateAppSettings({
                ...settings, appearance: appearance === "graphite" ? "graphite" : "wine",
              })}>
              <option value="wine">{tr("Закат", "Sunset")}</option>
              <option value="graphite">{tr("Графит", "Graphite")}</option>
            </GlassSelect>
            <DeskSettings/><Preferences/>
          </div>

          <div className="field">
            <label htmlFor="set-motion" className="field-label">
              {tr("Анимации переходов (Reduced Motion)", "Motion & transitions")}
            </label>
            <div className="select-wrap">
              <GlassSelect
                id="set-motion"
                value={settings.reduced_motion}
                onValueChange={(value) => void updateAppSettings({
                    ...settings,
                    reduced_motion: value as typeof settings.reduced_motion,
                  })}
              >
                <option value="system">
                  {tr("Следовать системной настройке Windows", "Follow Windows system setting")}
                </option>
                <option value="on">
                  {tr("Отключить плавные переходы", "Reduce motion (instant response)")}
                </option>
                <option value="off">
                  {tr("Стандартные плавные переходы", "Standard smooth transitions")}
                </option>
              </GlassSelect>
            </div>
            <span className="field-hint">
              {tr(
                "Быстрое переключение вкладок: Ctrl+1 (Рендер), Ctrl+2 (Очередь), Ctrl+3 (Компоненты), Ctrl+4 (Настройки).",
                "Quick tab shortcuts: Ctrl+1 (Render), Ctrl+2 (Queue), Ctrl+3 (Components), Ctrl+4 (Settings).",
              )}
            </span>
          </div>

          <div className="field">
            <span className="field-label">
              {tr("Папки и очередь", "Folders & queue behavior")}
            </span>
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.recursive_scan}
                onChange={(e) =>
                  void updateAppSettings({ ...settings, recursive_scan: e.target.checked })
                }
              />
              <span>
                {tr(
                  "Искать видео также во вложенных подпапках",
                  "Scan nested subfolders when adding folders",
                )}
              </span>
            </label>
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.queue_live_preview}
                onChange={(e) =>
                  void updateAppSettings({ ...settings, queue_live_preview: e.target.checked })
                }
              />
              <span>
                {tr(
                  "Лайв-предпросмотр в очереди (по ходу обработки и готовых)",
                  "Live preview in Queue (real-time during encode & finished)",
                )}
              </span>
            </label>
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.minimize_to_tray}
                onChange={(e) =>
                  void updateAppSettings({ ...settings, minimize_to_tray: e.target.checked })
                }
              />
              <span>
                {tr(
                  "Сворачивать в системный трей при закрытии во время рендера",
                  "Minimize to Windows system tray on close while rendering",
                )}
              </span>
            </label>
            <label
              className="check-row"
              title={tr(
                "Регистрируется только в HKCU\\Software\\Classes без прав администратора и чисто удаляется в 1 клик",
                "Registered strictly in HKCU\\Software\\Classes with zero admin rights and clean 1-click removal",
              )}
            >
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={explorerMenuEnabled}
                disabled={explorerBusy}
                onChange={(e) => void handleToggleExplorerMenu(e.target.checked)}
              />
              <span>
                {tr(
                  "Пункт «Открыть в Anime Upscale Studio» в Проводнике Windows (HKCU)",
                  "Windows Explorer context menu 'Open in Anime Upscale Studio' (HKCU)",
                )}
              </span>
            </label>
            <div className="select-wrap" style={{ marginTop: "var(--space-2xs)" }}>
              <GlassSelect
                aria-label={tr("Хранение журналов заданий", "Job log retention")}
                value={settings.keep_logs_days}
                onValueChange={(value) => void updateAppSettings({
                    ...settings,
                    keep_logs_days: Number(value),
                  })}
              >
                <option value={7}>{tr("Хранить журналы 7 дней", "Keep job logs for 7 days")}</option>
                <option value={30}>{tr("Хранить журналы 30 дней", "Keep job logs for 30 days")}</option>
                <option value={90}>{tr("Хранить журналы 90 дней", "Keep job logs for 90 days")}</option>
                <option value={0}>{tr("Хранить журналы бессрочно", "Keep job logs indefinitely")}</option>
              </GlassSelect>
            </div>
          </div>
        </div>
      </section>
      )}

      {/* Engine & GPU */}
      {current.id === "gpu" && (
      <>
      <section className="panel settings-load" aria-labelledby="load-profile-title">
        <LoadProfiles />
        <div className="load-profile-adjustments">
          <div className="field">
            <div className="field-head">
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={settings.thermal_limit_enabled}
                  onChange={(e) =>
                    void updateAppSettings({
                      ...settings,
                      thermal_limit_enabled: e.target.checked,
                    })
                  }
                />
                <span>
                  {tr(
                    "Паузы по температуре",
                    "Temperature pauses",
                  )}
                </span>
              </label>
              <span className="field-val num">{thermalDraft}°C</span>
            </div>
            <input
              type="range"
              className="range-input"
              min={65}
              max={88}
              step={1}
              aria-label={tr("Температурный порог GPU", "GPU temperature threshold")}
              value={thermalDraft}
              aria-valuetext={`${thermalDraft} °C`}
              onChange={(e) => setThermalDraft(Number(e.target.value))}
              onPointerUp={() => {
                if (thermalDraft !== settings.thermal_limit_c) {
                  void updateAppSettings({ ...settings, thermal_limit_c: thermalDraft });
                }
              }}
              onKeyUp={() => {
                if (thermalDraft !== settings.thermal_limit_c) {
                  void updateAppSettings({ ...settings, thermal_limit_c: thermalDraft });
                }
              }}
            />
            <span className="field-hint">
              {tr(
                "При достижении порога основное задание делает паузы на 0,75 с. Температура может превысить порог.",
                "At the threshold the primary job pauses for 0.75 seconds at a time. Temperature can exceed the threshold.",
              )}
            </span>
          </div>
          {/* Game-Aware Auto-Pause (#41) */}
          <div className="field">
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.game_autopause_enabled}
                onChange={(e) =>
                  void updateAppSettings({
                    ...settings,
                    game_autopause_enabled: e.target.checked,
                  })
                }
              />
              <span>
                {tr(
                  "Автопауза во время игры",
                  "Auto-pause during games",
                )}
              </span>
            </label>
            <div className="slider-row" style={{ marginTop: "var(--space-2xs)" }}>
              <input
                type="text"
                className="control"
                placeholder={tr(
                  "game.exe, second.exe",
                  "game.exe, second.exe",
                )}
                aria-label={tr("Список процессов игр", "Custom game process names")}
                value={gameProcDraft}
                onChange={(e) => setGameProcDraft(e.target.value)}
                onBlur={() => {
                  if (gameProcDraft !== settings.game_process_list) {
                    void updateAppSettings({ ...settings, game_process_list: gameProcDraft });
                  }
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && gameProcDraft !== settings.game_process_list) {
                    void updateAppSettings({ ...settings, game_process_list: gameProcDraft });
                  }
                }}
              />
            </div>
            <span className="field-hint">
              {tr(
                "Проверяем игры и полноэкранные окна каждые 3 с. Дополнительные имена процессов укажите через запятую.",
                "Games and fullscreen windows are checked every 3 seconds. Separate additional process names with commas.",
              )}
            </span>
          </div>
        </div>
      </section>
      <section className="panel" aria-labelledby="set-gpu-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h2 id="set-gpu-title" className="panel-title">
              {tr("Ускорение, видеокарта и декодер", "Acceleration, GPU & Video Decoder")}
            </h2>
          </div>
          <div className="seg-row">
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => setTrtModalOpen(true)}
            >
              {tr("Пакеты TensorRT под GPU", "TensorRT GPU Packs")}
            </button>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => void refreshHardware()}
            >
              {tr("Обновить GPU", "Refresh GPUs")}
            </button>
          </div>
        </div>

        <div className="panel-body">
          <div className="field-grid-3">
            <div className="field">
              <label htmlFor="set-backend" className="field-label">
                {tr("Нейросетевой бэкенд", "Neural backend")}
              </label>
              <div className="select-wrap">
                <GlassSelect
                  id="set-backend"
                  value={settings.backend}
                  onValueChange={(value) => void updateAppSettings({
                      ...settings,
                      backend: value as typeof settings.backend,
                    })}
                >
                  <option value="auto">
                    {tr(
                      "Авто по модели и видеокарте",
                      "Auto by model and GPU",
                    )}
                  </option>
                  <option value="cuda">NVIDIA CUDA (RTX 30+)</option>
                  <option value="tensorrt">
                    {tr("NVIDIA TensorRT 11.4 (максимум RTX)", "NVIDIA TensorRT 11.4 (peak RTX)")}
                  </option>
                  <option value="tensorrt-rtx">
                    {tr("NVIDIA TensorRT-RTX (быстрая JIT-среда)", "NVIDIA TensorRT-RTX (fast JIT)")}
                  </option>
                  <option value="vulkan">Vulkan SPIR-V (NVIDIA / AMD / Intel)</option>
                  <option value="directml">
                    {tr("DirectML DX12 (все видеокарты Windows)", "DirectML DX12 (all Windows GPUs)")}
                  </option>
                </GlassSelect>
              </div>
              <span className="field-hint">
                {tr(
                  "«Авто» выбирает CUDA на RTX 30 и новее, когда включены нативные GPU-ядра. Vulkan можно выбрать вручную.",
                  "Auto prefers CUDA on RTX 30 and newer when native GPU kernels are enabled. Vulkan can be selected manually.",
                )}
              </span>
              {(settings.backend === "cuda" || (settings.backend === "auto" && settings.native_kernels)) && <>
                <label htmlFor="cuda-fallback" className="field-label" style={{marginTop:"0.75rem"}}>
                  {tr("Резервный движок CUDA", "CUDA engine fallback")}
                </label>
                <div className="select-wrap">
                  <GlassSelect id="cuda-fallback" value={settings.cuda_fallback ?? "auto"}
                    onValueChange={value => void updateAppSettings({...settings,cuda_fallback:value as typeof settings.cuda_fallback})}>
                    <option value="auto">{tr("Авто по установленным пакетам", "Auto by installed packs")}</option>
                    <option value="tensorrt">TensorRT</option>
                    <option value="tensorrt-rtx">TensorRT-RTX</option>
                  </GlassSelect>
                </div>
                <span className="field-hint">{tr("Для моделей без нативных ядер. В режиме «Авто» приоритет у TensorRT-RTX, затем TensorRT.", "For models without native kernels. Auto prefers TensorRT-RTX, then TensorRT.")}</span>
              </>}
            </div>

            <div className="field">
              <label htmlFor="set-device" className="field-label">
                {tr("Графический адаптер (GPU)", "Graphics adapter (GPU)")}
              </label>
              <div className="select-wrap">
                <GlassSelect
                  id="set-device"
                  value={settings.device}
                  onValueChange={(value) => void updateAppSettings({ ...settings, device: value })}
                >
                  <option value="auto">
                    {tr("Автовыбор дискретной видеокарты", "Auto-select discrete GPU")}
                  </option>
                  {hardware.gpus.map((g) => (
                    <option key={g.id} value={g.id}>
                      #{g.index}: {g.name}
                      {g.compute_cap ? ` (SM ${g.compute_cap})` : ""}
                      {g.integrated ? tr(" (встроенный)", " (integrated)") : ""}
                    </option>
                  ))}
                </GlassSelect>
              </div>
              <span className="field-hint">
                {tr(
                  "На системах с гибридной графикой по умолчанию выбирается дискретная видеокарта.",
                  "Hybrid graphics systems automatically prioritize the dedicated discrete GPU.",
                )}
              </span>
            </div>

            <div className="field">
              <label htmlFor="set-decoder" className="field-label">
                {tr("Декодер входного видео", "Input video decoder")}
              </label>
              <div className="select-wrap">
                <GlassSelect
                  id="set-decoder"
                  value={settings.decoder}
                  onValueChange={(value) => void updateAppSettings({
                      ...settings,
                      decoder: value as typeof settings.decoder,
                    })}
                >
                  <option value="auto">{tr("Автоматически", "Auto")}</option>
                  <option value="nvdec">
                    {tr("Аппаратный NVIDIA NVDEC (с TensorRT)", "Hardware NVIDIA NVDEC (with TensorRT)")}
                  </option>
                  <option value="cpu">
                    {tr("Программный декодер процессора (CPU)", "Software CPU decoder")}
                  </option>
                </GlassSelect>
              </div>
              <span className="field-hint">
                {tr(
                  "Автовыбор включает аппаратное ускорение там, где его поддерживает GPU. Для промежуточных беспотерьных фрагментов FFV1 (пробный рендер 10 с, обрезка, кадрирование) и потоков Hi10P студия автоматически использует CPU/Auto.",
                  "Auto enables hardware decoding whenever supported by the GPU. For lossless FFV1 intermediates (10s Test Render, Trim, Crop) and Hi10P streams, Studio automatically routes to CPU/Auto.",
                )}
              </span>
            </div>
          </div>

          {/* Native GPU Kernels & FP8 toggles */}
          <div className="ledger-row field">
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={settings.native_kernels || settings.backend === "cuda"}
                  disabled={settings.backend === "cuda"}
                  onChange={(e) =>
                    void updateAppSettings({ ...settings, native_kernels: e.target.checked })
                  }
                />
                <span>
                  {tr(
                    "Использовать нативные GPU-ядра (Native GPU Kernels)",
                    "Use Native GPU Kernels",
                  )}
                </span>
              </label>
            </div>
            <span className="field-hint">
              {tr(
                "Встроенные ядра запускают поддерживаемые модели без предварительной компиляции. При выборе CUDA нативные ядра включены всегда.",
                "Built-in GPU kernels run supported models without an engine build. Native kernels are always enabled when CUDA is selected.",
              )}
            </span>
          </div>

          <div className="ledger-row field">
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={settings.native_fp8}
                  disabled={
                    (!settings.native_kernels && settings.backend !== "cuda") ||
                    settings.backend === "vulkan" ||
                    settings.backend === "directml" ||
                    !fp8SupportedGpu
                  }
                  onChange={(e) =>
                    void updateAppSettings({ ...settings, native_fp8: e.target.checked })
                  }
                />
                <span>
                  {tr(
                    "Ускорение точности FP8 для моделей HD V3.1 (+31..37% скорости на RTX 40 / 50)",
                    "FP8 precision acceleration for HD V3.1 models (+31..37% speed on RTX 40 / 50)",
                  )}
                </span>
              </label>
              <span className="tag tag-gold">{tr("Новое в v0.33", "New in v0.33")}</span>
            </div>
            <span className="field-hint">
              {tr(
                "Выполняет свёрточный блок SPANF3 моделей HD V3.1 Balanced и Performance в точности FP8 на тензорных ядрах карт GeForce RTX 40 (SM 8.9) и RTX 50 (SM 12.0). По умолчанию выключено (FP16).",
                "Executes the SPANF3 convolutional trunk of HD V3.1 Balanced & Performance in FP8 precision on GeForce RTX 40 (SM 8.9) and RTX 50 (SM 12.0) tensor cores. Off by default (FP16).",
              )}
            </span>
          </div>

          {/* Parallel Multi-GPU Mode (#40) */}
          <div className="ledger-row field">
            <div className="field-head" style={{ flexWrap: "wrap", gap: "var(--space-sm)" }}>
              <div>
                <label htmlFor="set-multi-gpu" className="field-label">
                  {tr("Параллельный режим нескольких видеокарт (Multi-GPU)", "Parallel Multi-GPU Mode")}
                </label>
                <span className="field-hint" style={{ display: "block" }}>
                  {tr(
                    "На ПК с двумя GPU позволяет кодировать 2 серии сезона одновременно на разных картах или разгружать декодер / кодер на второй адаптер.",
                    "On dual-GPU PCs, renders 2 episodes concurrently across separate GPUs or offloads auxiliary decode / encode work to the secondary GPU.",
                  )}
                </span>
              </div>
              <div className="select-wrap" style={{ minWidth: "280px", width: "auto" }}>
                <GlassSelect
                  id="set-multi-gpu"
                  value={settings.multi_gpu_mode}
                  onValueChange={(value) => void updateAppSettings({
                      ...settings,
                      multi_gpu_mode: value as typeof settings.multi_gpu_mode,
                    })}
                >
                  <option value="off">
                    {tr("Выключено (одна выбранная GPU)", "Off (single selected GPU)")}
                  </option>
                  <option value="dual_workers">
                    {tr(
                      "Параллельно 2 серии на 2 GPU (Dual Workers)",
                      "Parallel 2 episodes across 2 GPUs (Dual Workers)",
                    )}
                  </option>
                  <option value="offload_aux">
                    {tr(
                      "Разгрузка декодера и кодера на вторую GPU",
                      "Offload decode & encode to secondary GPU",
                    )}
                  </option>
                </GlassSelect>
              </div>
            </div>
          </div>

          {/* Built-in 1-Click GPU Mini-Benchmark */}
          <div className="ledger-row field">
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <div>
                <span className="field-label">
                  {tr(
                    "Мини-бенчмарк видеокарты (HD V3.1 Balanced: 1080p → 4K, 96 кадров)",
                    "GPU Neural Benchmark (HD V3.1 Balanced: 1080p → 4K, 96 frames)",
                  )}
                </span>
                <span className="field-hint" style={{ display: "block" }}>
                  {tr(
                    "Измеряет реальную скорость апскейла в кадр/с на вашей видеокарте без учёта пропуска статики.",
                    "Measures pure steady-state 1080p to 4K neural throughput on your GPU with held-frame skip disabled.",
                  )}
                </span>
              </div>
              <div className="seg-row">
                {benchRunning ? (
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={() => void cancelBenchmark()}
                  >
                    {tr("Отменить тест", "Cancel benchmark")}
                  </button>
                ) : (
                  <>
                    <button
                      type="button"
                      className="btn btn-primary btn-sm"
                      disabled={queueRunning}
                      onClick={() => void runBenchmark("current")}
                    >
                      {tr("Тест текущего бэкенда", "Test current backend")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      disabled={queueRunning}
                      onClick={() => void runBenchmark("all")}
                    >
                      {tr("Сравнить все бэкенды", "Compare all backends")}
                    </button>
                  </>
                )}
              </div>
            </div>

            {benchRunning && benchProgress && (
              <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-2xs)", marginTop: "var(--space-xs)" }}>
                <div className="field-head">
                  <span className="field-hint">
                    {benchProgress.label ?? tr("Выполнение…", "Running…")}{" "}
                    ({benchProgress.current}/{benchProgress.total})
                  </span>
                  <span className="field-val num">{Math.round(benchProgress.pct)}%</span>
                </div>
                <div className="progress-track">
                  <div
                    className="progress-bar-scale"
                    style={{ transform: `scaleX(${Math.max(0.03, benchProgress.pct / 100)})` }}
                  />
                </div>
              </div>
            )}

            {benchError && (
              <div className="notice notice-error" style={{ marginTop: "var(--space-xs)" }} role="alert">
                <span>{benchError}</span>
              </div>
            )}

            <Calibration results={benchResults}/>
            {benchResults.length > 0 && (() => {
              const maxFps = Math.max(...benchResults.map((r) => r.fps), 1);
              return (
                <div className="table-wrap" style={{ marginTop: "var(--space-xs)" }}>
                  <table className="data-table" aria-label={tr("Результаты бенчмарка", "Benchmark results")}>
                    <thead>
                      <tr>
                        <th>{tr("Бэкенд и режим", "Backend & precision")}</th>
                        <th>{tr("Исполнение", "Kernel path")}</th>
                        <th>{tr("Скорость (1080p → 4K)", "Speed (1080p → 4K)")}</th>
                        <th>{tr("Шкала", "Relative")}</th>
                      </tr>
                    </thead>
                    <tbody>
                      {benchResults.map((br) => (
                        <tr key={br.id}>
                          <td>{br.label}</td>
                          <td>
                            <span className="tag tag-gold">{br.native_status}</span>
                          </td>
                          <td className="num">
                            <span className="spec-v-gold">
                              {isEn ? br.fps.toFixed(1) : br.fps.toFixed(1).replace(".", ",")}{" "}
                              {tr("кадр/с", "fps")}
                            </span>
                          </td>
                          <td style={{ minWidth: "140px" }}>
                            <div className="progress-track">
                              <div
                                className="progress-bar-scale"
                                style={{ transform: `scaleX(${Math.max(0.04, br.fps / maxFps)})` }}
                              />
                            </div>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                </div>
              );
            })()}
          </div>
        </div>
      </section>
      </>
      )}

      {/* Background automation & LAN mobile monitor */}
      {current.id === "automation" && (
      <section className="panel" aria-labelledby="set-auto-title">
        <div className="panel-head">
          <h2 id="set-auto-title" className="panel-title">
            {tr(
              "Автоматизация и телефон (LAN)",
              "Watch Folder & LAN Mobile Monitor",
            )}
          </h2>
          <button type="button" className="btn btn-secondary btn-sm" onClick={() => openSettingsPage("gpu")}>
            {tr("Температура и игры", "Temperature and games")}
          </button>
        </div>
        <div className="panel-body field-grid-3">
          <div className="field">
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.watch_folder_enabled}
                onChange={(e) =>
                  void updateAppSettings({
                    ...settings,
                    watch_folder_enabled: e.target.checked,
                  })
                }
              />
              <span>
                {tr(
                  "Авто-папка (Watch Folder): подхватывать новые видео",
                  "Watch Folder: auto-ingest & render new videos",
                )}
              </span>
            </label>
            <div className="slider-row" style={{ marginTop: "var(--space-2xs)" }}>
              <input
                type="text"
                className="control"
                placeholder={tr("Путь к папке наблюдения", "Folder path to watch")}
                value={watchPathDraft}
                onChange={(e) => setWatchPathDraft(e.target.value)}
                onBlur={() => {
                  if (watchPathDraft !== settings.watch_folder_path) {
                    void updateAppSettings({ ...settings, watch_folder_path: watchPathDraft });
                  }
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && watchPathDraft !== settings.watch_folder_path) {
                    void updateAppSettings({ ...settings, watch_folder_path: watchPathDraft });
                  }
                }}
              />
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={async () => {
                  if (!isTauriEnv()) return;
                  const dir = await open({
                    directory: true,
                    multiple: false,
                    title: tr("Выберите папку для авто-апскейла", "Select Watch Folder"),
                  });
                  if (typeof dir === "string") {
                    setWatchPathDraft(dir);
                    void updateAppSettings({
                      ...settings,
                      watch_folder_enabled: true,
                      watch_folder_path: dir,
                    });
                  }
                }}
              >
                {tr("Папка…", "Browse…")}
              </button>
            </div>
            {settings.watch_folder_enabled && !watchPathDraft.trim() && (
              <span className="field-hint" style={{ color: "var(--color-accent)" }}>
                {tr(
                  "Укажите существующую папку выше, чтобы фоновое наблюдение заработало.",
                  "Select an existing folder path above so Watch Folder starts scanning.",
                )}
              </span>
            )}
            <span className="field-hint">
              {tr(
                "Любой завершённый файл в этой папке автоматически добавляется в очередь и запускается с текущими настройками рендера.",
                "Newly finished video files dropped into this directory are automatically queued and rendered.",
              )}
            </span>
          </div>

          <div className="field">
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.lan_server_enabled}
                onChange={(e) =>
                  void updateAppSettings({
                    ...settings,
                    lan_server_enabled: e.target.checked,
                  })
                }
              />
              <span>
                {tr(
                  "Удалённый мониторинг с телефона по Wi-Fi (QR-код)",
                  "LAN companion mobile dashboard over Wi-Fi (QR code)",
                )}
              </span>
            </label>
            <div className="slider-row" style={{ marginTop: "var(--space-2xs)" }}>
              <span className="field-hint">{tr("Порт LAN:", "LAN port:")}</span>
              <input
                type="number"
                className="control control-num"
                style={{ width: "100px" }}
                min={1024}
                max={65535}
                aria-label={tr("Порт LAN-сервера", "LAN server port")}
                value={lanPortDraft}
                onChange={(e) => setLanPortDraft(e.target.value)}
                onBlur={() => {
                  const clamped = Math.min(65535, Math.max(1024, Number(lanPortDraft) || 7842));
                  setLanPortDraft(String(clamped));
                  if (clamped !== settings.lan_server_port) {
                    void updateAppSettings({ ...settings, lan_server_port: clamped });
                  }
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    const clamped = Math.min(65535, Math.max(1024, Number(lanPortDraft) || 7842));
                    setLanPortDraft(String(clamped));
                    if (clamped !== settings.lan_server_port) {
                      void updateAppSettings({ ...settings, lan_server_port: clamped });
                    }
                  }
                }}
              />
            </div>
            <span className="field-hint">
              {tr(
                "Откройте QR-код на вкладке «Очередь», чтобы смотреть живые кадры, температуру GPU, ETA и ставить паузу с телефона.",
                "Open the QR code button in the Queue tab to watch live frames, GPU temp, ETA, and pause from your phone.",
              )}
            </span>
          </div>

          {/* Scheduled Night Start (#33) */}
          <div className="field">
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.schedule_enabled}
                onChange={(e) =>
                  void updateAppSettings({
                    ...settings,
                    schedule_enabled: e.target.checked,
                  })
                }
              />
              <span>
                {tr(
                  "Запуск очереди по ночному расписанию",
                  "Scheduled night queue auto-start",
                )}
              </span>
            </label>
            <div className="slider-row" style={{ marginTop: "var(--space-2xs)" }}>
              <span className="field-hint">{tr("Время старта:", "Start time:")}</span>
              <input
                type="time"
                className="control control-num"
                style={{ width: "136px" }}
                aria-label={tr("Время запуска очереди", "Scheduled queue start time")}
                value={settings.schedule_start_hhmm}
                onChange={(e) =>
                  void updateAppSettings({
                    ...settings,
                    schedule_start_hhmm: e.target.value || "01:00",
                  })
                }
              />
            </div>
            <span className="field-hint">
              {tr(
                "Добавленные в очередь серии будут ждать в тишине и автоматически запустятся в указанное время (например в 01:00 ночи).",
                "Queued episodes wait quietly and automatically start rendering when the local clock hits your chosen HH:MM time.",
              )}
            </span>
          </div>

          {/* Smart Auto-Preset Routing Rules (#57) */}
          <div
            className="field"
            style={{
              gridColumn: "1 / -1",
              paddingTop: "var(--space-xs)",
              borderTop: "1px solid var(--border-subtle)",
            }}
          >
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={Boolean(settings.routing_rules_enabled)}
                  onChange={(e) =>
                    void updateAppSettings({
                      ...settings,
                      routing_rules_enabled: e.target.checked,
                    })
                  }
                />
                <span>
                  {tr(
                    "Умная авто-маршрутизация профилей по типу исходника (DVD / 1080p / 60 fps / арт / манга)",
                    "Smart auto-preset routing rules by source type (DVD / 1080p / 60 fps / image / manga)",
                  )}
                </span>
              </label>
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => {
                  const defaultProfile = profiles[0]?.name ?? "";
                  const nextRule: RoutingRule = {
                    id: `rule_${Date.now()}`,
                    enabled: true,
                    condition: "sd_video",
                    profile_name: defaultProfile,
                  };
                  void updateAppSettings({
                    ...settings,
                    routing_rules_enabled: true,
                    routing_rules: [...(settings.routing_rules ?? []), nextRule],
                  });
                }}
              >
                {tr("+ Правило маршрутизации", "+ Add routing rule")}
              </button>
            </div>

            {(settings.routing_rules ?? []).length > 0 && (
              <div
                style={{
                  display: "flex",
                  flexDirection: "column",
                  gap: "var(--space-2xs)",
                  marginTop: "var(--space-2xs)",
                }}
              >
                {(settings.routing_rules ?? []).map((rule, rIdx) => (
                  <div
                    key={rule.id || rIdx}
                    className="slider-row"
                    style={{ flexWrap: "wrap", gap: "var(--space-xs)" }}
                  >
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={rule.enabled}
                      aria-label={tr("Правило активно", "Rule enabled")}
                      onChange={(e) => {
                        const next = (settings.routing_rules ?? []).map((r, i) =>
                          i === rIdx ? { ...r, enabled: e.target.checked } : r,
                        );
                        void updateAppSettings({ ...settings, routing_rules: next });
                      }}
                    />
                    <GlassSelect
                      className="control"
                      style={{ flex: "1 1 220px" }}
                      aria-label={tr("Условие исходника", "Source condition")}
                      value={rule.condition}
                      onValueChange={(value) => {
                        const next = (settings.routing_rules ?? []).map((r, i) =>
                          i === rIdx ? { ...r, condition: value } : r,
                        );
                        void updateAppSettings({ ...settings, routing_rules: next });
                      }}
                    >
                      <option value="sd_video">
                        {tr("SD / DVD видео (< 720p)", "SD / DVD video (< 720p)")}
                      </option>
                      <option value="hd_24fps">
                        {tr("HD 1080p аниме (23.976 / 24 к/с)", "HD 1080p anime (23.976 / 24 fps)")}
                      </option>
                      <option value="high_fps">
                        {tr("Высокий FPS (>= 48 к/с)", "High FPS (>= 48 fps)")}
                      </option>
                      <option value="image">
                        {tr("Изображение / арт (PNG / WebP / JPG)", "Static image / art (PNG / WebP / JPG)")}
                      </option>
                      <option value="manga_cbz">
                        {tr("Манга-архив (.cbz)", "Manga archive (.cbz)")}
                      </option>
                    </GlassSelect>
                    <span className="field-hint">→</span>
                    <GlassSelect
                      className="control"
                      style={{ flex: "1 1 220px" }}
                      aria-label={tr("Целевой профиль", "Target profile")}
                      value={rule.profile_name}
                      onValueChange={(value) => {
                        const next = (settings.routing_rules ?? []).map((r, i) =>
                          i === rIdx ? { ...r, profile_name: value } : r,
                        );
                        void updateAppSettings({ ...settings, routing_rules: next });
                      }}
                    >
                      {profiles.length === 0 && (
                        <option value="">
                          {tr("Нет сохранённых профилей", "No saved profiles")}
                        </option>
                      )}
                      {profiles.map((prof) => (
                        <option key={prof.name} value={prof.name}>
                          {prof.name}
                        </option>
                      ))}
                    </GlassSelect>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => {
                        const next = (settings.routing_rules ?? []).filter((_, i) => i !== rIdx);
                        void updateAppSettings({ ...settings, routing_rules: next });
                      }}
                    >
                      {tr("Удалить", "Remove")}
                    </button>
                  </div>
                ))}
              </div>
            )}

            <span className="field-hint">
              {tr(
                "Первое подходящее активное правило автоматически подставляет выбранный профиль при добавлении пакета в очередь и при захвате новых файлов через авто-папку (Watch Folder).",
                "The first matching active rule automatically applies its target profile when batch-enqueuing files and when Watch Folder ingests new media.",
              )}
            </span>
          </div>
        </div>
      </section>
      )}

      {/* Telegram Bot & Discord Webhook Notifications (#32) */}
      {current.id === "notifications" && (
      <section className="panel" aria-labelledby="set-webhook-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h2 id="set-webhook-title" className="panel-title">
              {tr(
                "Уведомления в Telegram и Discord (с 4K-кадром)",
                "Telegram & Discord Completion Alerts (with 4K Frame)",
              )}
            </h2>
          </div>
          <div className="seg-row">
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.webhook_enabled}
                onChange={(e) =>
                  void updateAppSettings({
                    ...settings,
                    webhook_enabled: e.target.checked,
                  })
                }
              />
              <span>{tr("Включить отправку", "Enable notifications")}</span>
            </label>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={
                webhookBusy ||
                (!tgTokenDraft.trim() && !discordUrlDraft.trim())
              }
              onClick={() => void handleTestWebhook()}
            >
              {webhookBusy
                ? tr("Отправка…", "Sending…")
                : tr("Проверить уведомление", "Send test alert")}
            </button>
          </div>
        </div>
        <div className="panel-body">
          {webhookNotice && (
            <div className="notice notice-ok" role="status">
              <span>{webhookNotice}</span>
            </div>
          )}
          {webhookError && (
            <div className="notice notice-error" role="alert">
              <span>{webhookError}</span>
            </div>
          )}
          <div className="field-grid-3">
            <div className="field">
              <label htmlFor="set-tg-token" className="field-label">
                Telegram Bot Token
              </label>
              <input
                id="set-tg-token"
                type="password"
                className="control"
                placeholder="123456789:ABCdef..."
                value={tgTokenDraft}
                onChange={(e) => setTgTokenDraft(e.target.value)}
                onBlur={() => void commitWebhookDrafts()}
              />
            </div>
            <div className="field">
              <label htmlFor="set-tg-chat" className="field-label">
                Telegram Chat ID
              </label>
              <input
                id="set-tg-chat"
                type="text"
                className="control control-num"
                placeholder="123456789 / -100..."
                value={tgChatDraft}
                onChange={(e) => setTgChatDraft(e.target.value)}
                onBlur={() => void commitWebhookDrafts()}
              />
            </div>
            <div className="field">
              <label htmlFor="set-discord-url" className="field-label">
                Discord Webhook URL
              </label>
              <input
                id="set-discord-url"
                type="password"
                className="control"
                placeholder="https://discord.com/api/webhooks/..."
                value={discordUrlDraft}
                onChange={(e) => setDiscordUrlDraft(e.target.value)}
                onBlur={() => void commitWebhookDrafts()}
              />
            </div>
          </div>
          <span className="field-hint">
            {tr(
              "По завершении серии или всей очереди студия присылает сводку со скоростью FPS, размером файла и готовым 4K-кадром прямо в Telegram (sendPhoto) или Discord.",
              "When an episode or queue finishes, Studio sends a summary with FPS, output size, and an attached 4K output frame directly to Telegram (sendPhoto) or Discord.",
            )}
          </span>
        </div>
      </section>
      )}

      {/* Studio Analytics & Personal GPU Speedbook (#47) */}
      {current.id === "analytics" && (
      <section className="panel" aria-labelledby="set-analytics-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h2 id="set-analytics-title" className="panel-title">
              {tr(
                "Статистика студии и личная книга скоростей GPU",
                "Studio Analytics & Personal GPU Speedbook",
              )}
            </h2>
          </div>
          <div className="seg-row">
            {confirmResetAnalytics ? (
              <>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void handleResetAnalytics()}
                >
                  {tr("Подтвердить сброс", "Confirm reset")}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => setConfirmResetAnalytics(false)}
                >
                  {tr("Отмена", "Cancel")}
                </button>
              </>
            ) : (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                disabled={
                  analytics.total_jobs_completed === 0 && analytics.speedbook.length === 0
                }
                onClick={() => setConfirmResetAnalytics(true)}
              >
                {tr("Сбросить статистику", "Reset stats")}
              </button>
            )}
          </div>
        </div>
        <div className="panel-body">
          <div className="spec-grid">
            <div className="spec-item">
              <span className="spec-k">{tr("Готовых релизов", "Completed jobs")}</span>
              <span className="spec-v-gold num">{analytics.total_jobs_completed}</span>
            </div>
            <div className="spec-item">
              <span className="spec-k">
                {tr("Обработано кадров (повтор статики)", "Frames processed (held reused)")}
              </span>
              <span className="spec-v num">
                {analytics.total_frames_processed.toLocaleString(isEn ? "en-US" : "ru-RU")} (
                {analytics.total_reused_frames.toLocaleString(isEn ? "en-US" : "ru-RU")})
              </span>
            </div>
            <div className="spec-item">
              <span className="spec-k">
                {tr("Хронометраж / время GPU", "Media duration / GPU time")}
              </span>
              <span className="spec-v num">
                {formatSecs(Math.round(analytics.total_media_seconds), isEn)} /{" "}
                {formatSecs(Math.round(analytics.total_render_seconds), isEn)}
              </span>
            </div>
            <div className="spec-item">
              <span className="spec-k">
                {tr("Суммарный объём файлов", "Total output volume")}
              </span>
              <span className="spec-v-gold num">
                {formatBytes(analytics.total_output_bytes, isEn)}
              </span>
            </div>
          </div>

          {analytics.speedbook.length > 0 && (
            <div className="table-wrap" style={{ marginTop: "var(--space-xs)" }}>
              <table
                className="data-table"
                aria-label={tr("Книга скоростей GPU", "GPU Speedbook")}
              >
                <thead>
                  <tr>
                    <th>GPU</th>
                    <th>{tr("Бэкенд", "Backend")}</th>
                    <th>{tr("Модель", "Model")}</th>
                    <th>{tr("Разрешение", "Resolution")}</th>
                    <th>{tr("Средняя скорость", "Avg speed")}</th>
                  </tr>
                </thead>
                <tbody>
                  {analytics.speedbook.map((sp, idx) => (
                    <tr
                      key={`${sp.gpu_name}-${sp.backend}-${sp.model_label}-${sp.res_label}-${idx}`}
                    >
                      <td>{sp.gpu_name}</td>
                      <td>
                        <span className="tag">{sp.backend}</span>
                      </td>
                      <td>
                        <span>{sp.model_label}</span>
                        {sp.rife_active && (
                          <span className="tag tag-gold" style={{ marginLeft: "6px" }}>
                            RIFE
                          </span>
                        )}
                      </td>
                      <td className="num">{sp.res_label}</td>
                      <td className="num">
                        <span className="spec-v-gold">
                          {isEn
                            ? sp.avg_fps.toFixed(1)
                            : sp.avg_fps.toFixed(1).replace(".", ",")}{" "}
                          {tr("кадр/с", "fps")}
                        </span>{" "}
                        <span className="field-hint">
                          ({sp.samples} {tr("зам.", "runs")})
                        </span>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}

          <span className="field-hint">
            {tr(
              "Книга скоростей сохраняется локально в data/settings/analytics.json и используется сводкой рендера для точного прогноза времени (ETA) на вашей видеокарте ещё до старта.",
              "Stored locally in data/settings/analytics.json and used by the Render Summary panel to predict accurate pre-render ETA on your exact GPU.",
            )}
          </span>
        </div>
      </section>
      )}

      {/* Portable Storage & Cache */}
      {current.id === "storage" && (
      <section className="panel" aria-labelledby="set-port-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h2 id="set-port-title" className="panel-title">
              {tr("Портативное хранение данных и кэш", "Portable Data Storage & Cache")}
            </h2>
            {freeBytes != null && (
              <span className="panel-sub">
                {tr("Свободно на томе:", "Free disk space:")}{" "}
                <span className="spec-v-gold">{formatBytes(freeBytes, isEn)}</span>
              </span>
            )}
          </div>
          <div className="seg-row">
            {confirmClear ? (
              <>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => void handleClearCache()}
                >
                  {tr("Подтвердить очистку", "Confirm clear")}
                </button>
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => setConfirmClear(false)}
                >
                  {tr("Отмена", "Cancel")}
                </button>
              </>
            ) : (
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                disabled={queueRunning}
                title={
                  queueRunning
                    ? tr(
                        "Очистка кэша недоступна во время активной обработки очереди",
                        "Cache clearing is disabled while a queue job is actively running",
                      )
                    : undefined
                }
                onClick={() => setConfirmClear(true)}
              >
                {tr(
                  `Очистить кэш (${formatBytes(cacheBytes, false)})`,
                  `Clear cache (${formatBytes(cacheBytes, true)})`,
                )}
              </button>
            )}
            {paths && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => void invoke("reveal_path", { path: paths.data })}
              >
                {tr("Открыть папку data", "Open data folder")}
              </button>
            )}
          </div>
        </div>

        <div className="panel-body">
          {cacheNotice && (
            <div className="notice notice-ok" role="status">
              <span>{cacheNotice}</span>
            </div>
          )}
          {cacheError && (
            <div className="notice notice-error" role="alert">
              <span>{cacheError}</span>
            </div>
          )}

          {paths ? (
            <div className="spec-grid">
              <div className="spec-item">
                <span className="spec-k">
                  {tr("Корень портативной программы", "Portable app root")}
                </span>
                <span className="mono-path" title={paths.root}>{paths.root}</span>
              </div>
              <div className="spec-item">
                <span className="spec-k">{tr("Папка моделей", "Models directory")}</span>
                <span className="mono-path" title={paths.models}>{paths.models}</span>
              </div>
              <div className="spec-item">
                <span className="spec-k">{tr("Профиль WebView2", "WebView2 profile")}</span>
                <span className="mono-path" title={paths.webview}>{paths.webview}</span>
              </div>
              <div className="spec-item">
                <span className="spec-k">{tr("Настройки и очередь", "Settings & queue")}</span>
                <span className="mono-path" title={paths.settings_dir}>{paths.settings_dir}</span>
              </div>
            </div>
          ) : (
            <div className="field-hint">
              {tr(
                "Все настройки, очередь, модели, кэш движков и профиль WebView2 хранятся строго внутри папки data рядом с AnimeUpscaleStudio.exe без записи в AppData.",
                "All settings, queued jobs, models, engine caches, and WebView2 state live strictly inside the data folder next to AnimeUpscaleStudio.exe with zero writes to AppData.",
              )}
            </div>
          )}

          {/* Fast NVMe Split Temp, Low-Disk Auto-Pause Guard (#56) & External mpv (#59) */}
          <div
            className="field-grid-3"
            style={{
              marginTop: "var(--space-sm)",
              paddingTop: "var(--space-sm)",
              borderTop: "1px solid var(--border-subtle)",
            }}
          >
            <div className="field">
              <label htmlFor="set-custom-temp" className="field-label">
                {tr(
                  "Быстрый NVMe-диск для временных файлов (FFV1 / RIFE / чанки)",
                  "Fast NVMe scratch directory for heavy intermediates",
                )}
              </label>
              <div className="slider-row">
                <input
                  id="set-custom-temp"
                  type="text"
                  className="control"
                  disabled={queueRunning}
                  placeholder={
                    paths?.temp ??
                    tr("По умолчанию: портативная папка data/temp", "Default: portable data/temp")
                  }
                  value={customTempDraft}
                  onChange={(e) => setCustomTempDraft(e.target.value)}
                  onBlur={() => {
                    const trimmed = customTempDraft.trim();
                    if (trimmed !== (settings.custom_temp_dir ?? "")) {
                      void updateAppSettings({ ...settings, custom_temp_dir: trimmed });
                    }
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      const trimmed = customTempDraft.trim();
                      if (trimmed !== (settings.custom_temp_dir ?? "")) {
                        void updateAppSettings({ ...settings, custom_temp_dir: trimmed });
                      }
                    }
                  }}
                />
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={queueRunning}
                  onClick={async () => {
                    if (!isTauriEnv()) return;
                    const dir = await open({
                      directory: true,
                      multiple: false,
                      title: tr(
                        "Выберите быстрый SSD/NVMe для временных файлов",
                        "Select fast SSD/NVMe temp folder",
                      ),
                    });
                    if (typeof dir === "string") {
                      setCustomTempDraft(dir);
                      void updateAppSettings({ ...settings, custom_temp_dir: dir });
                    }
                  }}
                >
                  {tr("Папка…", "Browse…")}
                </button>
                {customTempDraft.trim() !== "" && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={queueRunning}
                    onClick={() => {
                      setCustomTempDraft("");
                      void updateAppSettings({ ...settings, custom_temp_dir: "" });
                    }}
                  >
                    {tr("Сброс", "Reset")}
                  </button>
                )}
              </div>
              <span className="field-hint">
                {tr(
                  "Позволяет вынести тяжёлые промежуточные файлы FFV1 и чанки на отдельный быстрый NVMe, сохраняя портативность самой студии.",
                  "Routes heavy lossless FFV1/RIFE intermediates and chunks to a dedicated fast NVMe drive while keeping Studio portable.",
                )}
              </span>
            </div>

            <div className="field">
              <label htmlFor="set-low-disk" className="field-label">
                {tr(
                  "Защита от переполнения диска (авто-пауза очереди)",
                  "Low-disk auto-pause safety guard",
                )}
              </label>
              <div className="slider-row">
                <input
                  id="set-low-disk"
                  type="number"
                  className="control control-num"
                  style={{ width: "108px" }}
                  min={0}
                  max={500}
                  step={1}
                  value={settings.low_disk_guard_gb ?? 10}
                  onChange={(e) => {
                    const gb = Math.max(0, Math.min(500, Math.round(Number(e.target.value) || 0)));
                    void updateAppSettings({ ...settings, low_disk_guard_gb: gb });
                  }}
                />
                <span className="field-hint">
                  {tr("ГБ минимума (0 = выкл.)", "GB minimum (0 = off)")}
                </span>
              </div>
              <span className="field-hint">
                {tr(
                  "Если на целевом или временном диске остаётся меньше указанного объёма, студия ставит очередь на безопасную паузу и присылает уведомление.",
                  "Automatically pauses the queue before disk exhaustion if free space on the output or temp volume drops below this threshold.",
                )}
              </span>
            </div>

            <div className="field">
              <label htmlFor="set-mpv-path" className="field-label">
                {tr(
                  "Внешний плеер mpv для 10-бит / HDR сравнения",
                  "External mpv.exe for 10-bit / HDR split compare",
                )}
              </label>
              <div className="slider-row">
                <input
                  id="set-mpv-path"
                  type="text"
                  className="control"
                  placeholder={tr("Автопоиск mpv.exe в PATH / рядом со студией", "Auto-detect mpv.exe in PATH / portable dir")}
                  value={mpvPathDraft}
                  onChange={(e) => setMpvPathDraft(e.target.value)}
                  onBlur={() => {
                    const trimmed = mpvPathDraft.trim();
                    if (trimmed !== (settings.mpv_path ?? "")) {
                      void updateAppSettings({ ...settings, mpv_path: trimmed });
                    }
                  }}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      const trimmed = mpvPathDraft.trim();
                      if (trimmed !== (settings.mpv_path ?? "")) {
                        void updateAppSettings({ ...settings, mpv_path: trimmed });
                      }
                    }
                  }}
                />
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={async () => {
                    if (!isTauriEnv()) return;
                    const picked = await open({
                      directory: false,
                      multiple: false,
                      title: tr("Выберите исполняемый файл mpv.exe", "Select mpv.exe executable"),
                      filters: [{ name: "mpv", extensions: ["exe"] }],
                    });
                    if (typeof picked === "string") {
                      setMpvPathDraft(picked);
                      void updateAppSettings({ ...settings, mpv_path: picked });
                    }
                  }}
                >
                  {tr("Обзор…", "Browse…")}
                </button>
                {mpvPathDraft.trim() !== "" && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => {
                      setMpvPathDraft("");
                      void updateAppSettings({ ...settings, mpv_path: "" });
                    }}
                  >
                    {tr("Сброс", "Clear")}
                  </button>
                )}
              </div>
              <span className="field-hint">
                {tr(
                  "Кнопка «Сравнить в mpv» на вкладке Очередь открывает синхронную шторку До/После с переключением клавишами 1 / 2 / 3.",
                  "Powers the 'Compare in mpv' button in the Queue tab with live 1 / 2 / 3 key toggling between 50/50 split, output, and source.",
                )}
              </span>
            </div>
          </div>
        </div>
      </section>
      )}

      {/* Licenses & Notices */}
      {current.id === "licenses" && (
      <section className="panel" aria-labelledby="set-lic-title">
        <div className="panel-head">
          <h2 id="set-lic-title" className="panel-title">
            {tr("Лицензии компонентов и исходники", "Component Licenses & Source Notices")}
          </h2>
          {paths && (
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => void invoke("reveal_path", { path: `${paths.root}\\LICENSES` })}
            >
              {tr("Открыть папку LICENSES", "Open LICENSES folder")}
            </button>
          )}
        </div>
        <div className="panel-body">
          <pre className="log-pre">
            {notices ||
              tr(
                "Сведения о лицензиях находятся в файлах NOTICE.txt, SOURCES.md и папке LICENSES рядом с AnimeUpscaleStudio.exe.",
                "License texts and source notices are located in NOTICE.txt, SOURCES.md, and the LICENSES folder next to AnimeUpscaleStudio.exe.",
              )}
          </pre>
          <details className="guide-model">
            <summary><strong>Lottie Web</strong></summary>
            <pre className="log-pre">{lottieLicense}</pre>
          </details>
          <details className="guide-model">
            <summary><strong>Ola</strong></summary>
            <pre className="log-pre">{olaLicense}</pre>
          </details>
        </div>
      </section>
      )}
        </div>
      </div>
    </div>
  );
}

