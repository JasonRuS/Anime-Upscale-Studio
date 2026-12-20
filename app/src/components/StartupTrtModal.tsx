import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { coverNativePreview } from "../lib/nativePreviewCover";
import "../styles/components-setup.css";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { formatBytes } from "../lib/format";
import { selectedTensorRtRuntime } from "../lib/backend";

export function StartupTrtModal() {
  const { isEn, tr } = useI18n();
  const open = useStudioStore((s) => s.trtModalOpen);
  const setOpen = useStudioStore((s) => s.setTrtModalOpen);
  const hardware = useStudioStore((s) => s.hardware);
  const components = useStudioStore((s) => s.components);
  const settings = useStudioStore((s) => s.settings);
  const updateAppSettings = useStudioStore((s) => s.updateAppSettings);
  const refreshHardware = useStudioStore((s) => s.refreshHardware);
  const booting = useStudioStore((s) => s.booting);
  const bootError = useStudioStore((s) => s.bootError);
  const running = useStudioStore((s) => s.queue.running);
  const dialog = useRef<HTMLDialogElement>(null);
  const statusPanel = useRef<HTMLDivElement>(null);
  const checkedAtStartup = useRef(false);
  const initialized = useRef(false);
  const cancelled = useRef(false);
  const [includeCore, setIncludeCore] = useState(true);
  const missingCore = components.filter((c) => c.category === "core" && c.state !== "installed");
  const coreBytes = missingCore.reduce((sum, c) => sum + c.download_bytes, 0);

  // Light ships without the engine and models. Full normally has no setup step.
  useEffect(() => {
    if (booting || !components.length || checkedAtStartup.current) return;
    checkedAtStartup.current = true;
    if (isTauriEnv() && !bootError && !running && missingCore.length && !settings.trt_prompt_dismissed) {
      setOpen(true);
    }
  }, [booting, bootError, components.length, missingCore.length, running, setOpen, settings.trt_prompt_dismissed]);

  const gpu = hardware.gpus.find((g) => g.id === settings.device || String(g.index) === settings.device)
    ?? hardware.gpus.find((g) => g.vendor === "nvidia" && g.trt_builder_pack)
    ?? hardware.gpus.find((g) => g.default) ?? hardware.gpus[0];
  const rtxGpu = gpu?.vendor === "nvidia" ? gpu : null;

  const builderPackId = rtxGpu?.trt_builder_pack;
  const trtRuntimeComp = components.find((c) => c.id === "trt-runtime") ?? null;
  const builderComp = components.find((c) => c.id === builderPackId) ?? null;
  const rtxComp = components.find((c) => c.id === "trtrtx-runtime") ?? null;

  const trtRuntimeInstalled = trtRuntimeComp?.state === "installed";
  const builderInstalled = builderComp?.state === "installed";
  const rtxInstalled = rtxComp?.state === "installed";

  const selectedRuntime = selectedTensorRtRuntime(settings.backend);

  const [wantRuntime, setWantRuntime] = useState(false);
  const [wantBuilder, setWantBuilder] = useState(false);
  const [wantRtx, setWantRtx] = useState(false);
  const [dontShowAgain, setDontShowAgain] = useState(true);
  const [installing, setInstalling] = useState(false);
  const [activeQueueIds, setActiveQueueIds] = useState<string[]>([]);
  const [doneMsg, setDoneMsg] = useState<string | null>(null);
  const [errMsg, setErrMsg] = useState<string | null>(null);

  useLayoutEffect(() => {
    if (errMsg || doneMsg || installing) statusPanel.current?.scrollIntoView({ block: "nearest" });
  }, [errMsg, doneMsg, installing]);

  useLayoutEffect(() => {
    if (!open) { initialized.current = false; return; }
    if (initialized.current) return;
    initialized.current = true;
    setIncludeCore(true);
    setWantRuntime(selectedRuntime === "trt-runtime");
    setWantBuilder(selectedRuntime === "trt-runtime" && !settings.native_kernels);
    setWantRtx(selectedRuntime === "trtrtx-runtime");
    setDontShowAgain(settings.trt_prompt_dismissed);
    setDoneMsg(null);
    setErrMsg(null);
  }, [
    open,
    selectedRuntime,
    settings.native_kernels,
    settings.trt_prompt_dismissed,
  ]);

  const persistDismissIfNeeded = useCallback(async () => {
    if (dontShowAgain !== settings.trt_prompt_dismissed) {
      await updateAppSettings({ ...settings, trt_prompt_dismissed: dontShowAgain });
    }
  }, [dontShowAgain, settings, updateAppSettings]);

  const handleClose = useCallback(async () => {
    if (installing) return;
    try {
      await persistDismissIfNeeded();
      setOpen(false);
    } catch (error) {
      setErrMsg(String(error));
    }
  }, [installing, persistDismissIfNeeded, setOpen]);

  useLayoutEffect(() => {
    const node = dialog.current;
    if (!open || !node) return;
    const cover = coverNativePreview();
    let active = true;
    const show = () => { if (active && !node.open) node.showModal(); };
    if (cover.hidden) void cover.hidden.then(show);
    else show();
    return () => {
      active = false;
      node.close();
      cover.release();
    };
  }, [open]);

  const selectedIds = includeCore ? missingCore.map((c) => c.id) : [];
  if (rtxGpu && wantRuntime && trtRuntimeComp && !trtRuntimeInstalled) {
    selectedIds.push("trt-runtime");
  }
  if (rtxGpu?.trt_builder_pack && wantBuilder && !builderInstalled && builderComp) {
    if (trtRuntimeComp && !trtRuntimeInstalled && !selectedIds.includes("trt-runtime")) {
      selectedIds.push("trt-runtime");
    }
    selectedIds.push(builderComp.id);
  }
  if (rtxGpu && wantRtx && !rtxInstalled && rtxComp) {
    selectedIds.push("trtrtx-runtime");
  }

  const totalDownloadBytes = selectedIds.reduce((sum, id) => {
    const c = components.find((x) => x.id === id);
    return sum + (c?.download_bytes ?? 0);
  }, 0);

  const handleStartDownload = async () => {
    if (installing || running) return;
    if (selectedIds.length === 0) {
      await handleClose();
      return;
    }
    if (!isTauriEnv()) {
      await persistDismissIfNeeded();
      setDoneMsg(
        tr(
          "Демо-режим браузера. Настольное приложение загружает выбранные пакеты и проверяет SHA-256.",
          "Browser demo. The desktop app downloads selected packages and checks SHA-256.",
        ),
      );
      return;
    }
    cancelled.current = false;
    setInstalling(true);
    setErrMsg(null);
    setDoneMsg(null);
    setActiveQueueIds(selectedIds);

    try {
      for (const id of selectedIds) {
        if (cancelled.current) break;
        await invoke("install_component", { id });
      }
      await Promise.all([refreshHardware(), useStudioStore.getState().refreshModels()]);
      if (cancelled.current) return;
      const probeError = useStudioStore.getState().hardware.error;
      if (includeCore && probeError) throw new Error(probeError);
      await persistDismissIfNeeded();
      setDoneMsg(
        tr(
          "Пакеты проверены по SHA-256 и подключены к движку.",
          "Packages verified by SHA-256 and linked to the engine.",
        ),
      );
    } catch (e) {
      if (!cancelled.current) setErrMsg(String(e));
    } finally {
      // Re-read the manifest so retry skips every successfully installed package.
      await useStudioStore.getState().refreshComponents().catch((e) => setErrMsg(String(e)));
      if (cancelled.current) {
        setErrMsg(tr("Загрузка отменена. Установленные пакеты сохранены.", "Download cancelled. Installed packs were kept."));
      }
      setInstalling(false);
      setActiveQueueIds([]);
    }
  };

  const handleCancelActive = async () => {
    if (!isTauriEnv()) return;
    cancelled.current = true;
    await Promise.all(activeQueueIds.map((id) => invoke("cancel_component", { id })))
      .catch((e) => setErrMsg(String(e)));
  };

  const busyComps = components.filter(
    (c) => activeQueueIds.includes(c.id) && c.state === "busy",
  );
  const currentBusy = busyComps[0] ?? null;

  if (!open) return null;
  const needsCore = missingCore.length > 0;
  const hasExtras = selectedIds.length > (includeCore ? missingCore.length : 0);
  return (
    <dialog
      ref={dialog}
      className="panel modal-dialog package-setup"
      aria-labelledby="trt-modal-title"
      aria-describedby="setup-guidance"
      onCancel={(event) => { event.preventDefault(); void handleClose(); }}
      onClick={(event) => {
        if (event.target !== event.currentTarget) return;
        const bounds = event.currentTarget.getBoundingClientRect();
        if (event.clientX < bounds.left || event.clientX > bounds.right ||
            event.clientY < bounds.top || event.clientY > bounds.bottom) void handleClose();
      }}
    >
      <div className="panel-head">
        <h2 id="trt-modal-title" className="panel-title">
          {doneMsg && !errMsg && isTauriEnv() ? tr("Установка завершена", "Setup complete")
            : installing ? tr("Установка пакетов", "Installing packs")
            : needsCore ? tr("Подготовка студии", "Set up your studio")
            : tr("Ускорение NVIDIA", "NVIDIA acceleration")}
        </h2>
        <span className="setup-gpu num">
          {gpu ? gpu.name + (gpu.compute_cap ? ` (SM ${gpu.compute_cap})` : "")
            : tr("Видеокарта не определена", "GPU not detected")}
        </span>
      </div>
      <div className="panel-body modal-scroll">
        <p id="setup-guidance">
          {needsCore
            ? tr("Для обработки видео установите базовые пакеты. Без интернета можно открыть настройки или воспользоваться сборкой Full.",
                "Install the core packs to process video. Offline, you can explore settings or use the Full edition.")
            : selectedRuntime
              ? tr("Проверьте пакеты для выбранного режима ускорения. Для работы без загрузки выберите «Авто» в настройках GPU.",
                  "Review the packs for your selected backend. To work offline, choose Auto in GPU settings.")
              : tr("При включённых нативных ядрах режим «Авто» использует CUDA для поддерживаемых моделей на RTX 30 и новее. Для TensorRT выберите пакеты ниже.",
                  "With native kernels enabled, Auto uses CUDA for supported models on RTX 30 series and newer. Select packs below to use TensorRT.")}
        </p>
        {needsCore && (
          <section aria-labelledby="setup-core-title">
            <div className="field-head">
              <strong id="setup-core-title">{tr("Базовый комплект", "Core packs")}</strong>
              <label className="check-row">
                <input type="checkbox" role="switch" className="switch-control" disabled={installing}
                  checked={includeCore} onChange={(e) => { setIncludeCore(e.target.checked); setDoneMsg(null); }}
                  aria-labelledby="setup-core-title" />
                <span className="num">{formatBytes(coreBytes, isEn)}</span>
              </label>
            </div>
            <ul className="setup-file-list">
              {!installing && hardware.error && components.some(c => c.id === "engine" && c.state === "installed") &&
                <li role="alert">{hardware.error}</li>}
              {missingCore.map((item) => <li key={item.id}>
                <span>{item.name}</span>
                <span className="num">{formatBytes(item.download_bytes, isEn)}</span>
              </li>)}
            </ul>
          </section>
        )}
        <details className="setup-extras" open={!needsCore && !!selectedRuntime && !doneMsg}
          onClick={(event) => {
            if ((event.target as Element).closest("button,input")) setDoneMsg(null);
          }}>
          <summary>
            {tr("Пакеты TensorRT", "TensorRT packs")}
            <span>{hasExtras ? tr("Есть выбранные", "Selection included") : tr("Дополнительно", "Optional")}</span>
          </summary>
          {/* TensorRT runtime */}
          <div>
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <div className="panel-title-wrap">
                <span className="step-badge" aria-hidden="true">01</span>
                <span className="modal-pack-title">
                  {trtRuntimeComp ? trtRuntimeComp.name : "NVIDIA TensorRT + CUDA Runtime"}
                </span>
                {trtRuntimeComp && !trtRuntimeInstalled && (
                  <span className="tag num">{formatBytes(trtRuntimeComp.download_bytes, isEn)}</span>
                )}
              </div>

              {trtRuntimeInstalled ? (
                <span className="tag tag-ok">{tr("Уже установлен", "Installed")}</span>
              ) : rtxGpu ? (
                <label className="check-row">
                  <input type="checkbox" role="switch" className="switch-control" disabled={installing}
                    checked={wantRuntime || (wantBuilder && !builderInstalled && Boolean(builderComp))}
                    onChange={(e) => {
                      setWantRuntime(e.target.checked);
                      if (!e.target.checked) setWantBuilder(false);
                    }} />
                  <span>{tr("Скачать", "Download")}</span>
                </label>
              ) : (
                <span className="tag">{tr("Только для карт NVIDIA", "NVIDIA GPUs only")}</span>
              )}
            </div>

            <div className="modal-explain">
              <p>
                {tr(
                  "CUDA 13.4 и TensorRT 11.4 для моделей, которым требуется TensorRT.",
                  "CUDA 13.4 and TensorRT 11.4 runtime for the TensorRT backend and models that require it.",
                )}
              </p>
            </div>
          </div>

          {/* Item 02: Optional GPU-specific TensorRT Builder */}
          <div className="ledger-row">
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <div className="panel-title-wrap">
                <span className="step-badge" aria-hidden="true">02</span>
                <span className="modal-pack-title">
                  {builderComp ? builderComp.name : "TensorRT Builder"}
                </span>
                {builderComp && !builderInstalled && (
                  <span className="tag num">{formatBytes(builderComp.download_bytes, isEn)}</span>
                )}
              </div>

              {builderInstalled ? (
                <span className="tag tag-ok">{tr("Уже установлен", "Installed")}</span>
              ) : !rtxGpu?.trt_builder_pack ? (
                <span className="tag">
                  {tr("Только для RTX 20 / GTX 16 и новее", "RTX 20 / GTX 16 or newer only")}
                </span>
              ) : (
                <div
                  className="seg-row"
                  role="group"
                  aria-label={tr("Выбор загрузки TensorRT Builder", "TensorRT Builder selection")}
                >
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    disabled={installing}
                    aria-pressed={wantBuilder}
                    data-active={wantBuilder}
                    onClick={() => setWantBuilder(true)}
                  >
                    {tr("Для моей видеокарты", "For my GPU")}
                  </button>
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    disabled={installing}
                    aria-pressed={!wantBuilder}
                    data-active={!wantBuilder}
                    onClick={() => setWantBuilder(false)}
                  >
                    {tr("Не нужно", "Skip")}
                  </button>
                </div>
              )}
            </div>

            <div className="modal-explain">
              <p>
                {tr(
                  "Для сборки движков TensorRT под сторонние ONNX-модели или при выключенных нативных GPU-ядрах.",
                  "Builds TensorRT engines for custom ONNX models or when native GPU kernels are off.",
                )}
              </p>

            </div>
          </div>

          {/* Item 03: Optional NVIDIA TensorRT-RTX Runtime */}
          <div className="ledger-row">
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <div className="panel-title-wrap">
                <span className="step-badge" aria-hidden="true">03</span>
                <span className="modal-pack-title">
                  {rtxComp ? rtxComp.name : "NVIDIA TensorRT-RTX Runtime"}
                </span>
                {rtxComp && !rtxInstalled && (
                  <span className="tag num">{formatBytes(rtxComp.download_bytes, isEn)}</span>
                )}
              </div>

              {rtxInstalled ? (
                <span className="tag tag-ok">{tr("Уже установлен", "Installed")}</span>
              ) : !rtxGpu ? (
                <span className="tag">
                  {tr("Только для видеокарт NVIDIA", "NVIDIA GPUs only")}
                </span>
              ) : (
                <div
                  className="seg-row"
                  role="group"
                  aria-label={tr("Выбор загрузки TensorRT-RTX Runtime", "TensorRT-RTX selection")}
                >
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    disabled={installing}
                    aria-pressed={wantRtx}
                    data-active={wantRtx}
                    onClick={() => setWantRtx(true)}
                  >
                    {tr("Скачать", "Download")}
                  </button>
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    disabled={installing}
                    aria-pressed={!wantRtx}
                    data-active={!wantRtx}
                    onClick={() => setWantRtx(false)}
                  >
                    {tr("Не нужно", "Skip")}
                  </button>
                </div>
              )}
            </div>

            <div className="modal-explain">
              <p>
                {tr(
                  "Облегчённая среда с JIT-компиляцией. Нужна только при выборе TensorRT-RTX в настройках.",
                  "A lightweight runtime with JIT compilation. Only used when you select TensorRT-RTX in Settings.",
                )}
              </p>

            </div>
          </div>
        </details>
        {running && <p role="status">{tr("Установка доступна после завершения рендера.", "Installation is available after rendering finishes.")}</p>}
        {/* Live progress during download */}
        {installing && (
          <div className="ledger-row skeleton-stack" aria-live="polite" ref={statusPanel}>
            <div className="field-head">
              <span className="field-label">
                {currentBusy
                  ? `${currentBusy.name}: ${currentBusy.stage_label ?? tr("Загрузка…", "Downloading…")}`
                  : tr(
                      "Подготовка загрузки и проверка места на диске…",
                      "Preparing download and checking free disk space…",
                    )}
              </span>
              {currentBusy?.progress_pct != null && (
                <span className="field-val">{currentBusy.progress_pct.toFixed(0)}%</span>
              )}
            </div>
            <div className="progress-track">
              {currentBusy?.progress_pct != null ? (
                <div
                  className="progress-bar-scale"
                  style={{ transform: `scaleX(${Math.max(0.02, currentBusy.progress_pct / 100)})` }}
                />
              ) : (
                <div className="progress-indeterminate" />
              )}
            </div>
          </div>
        )}

        {doneMsg && !errMsg && !installing && (
          <div className="notice notice-ok" role="status" ref={statusPanel}>
            <span>{doneMsg}</span>
          </div>
        )}

        {errMsg && !installing && (
          <div className="notice notice-error" role="alert" ref={statusPanel}>
            <span>{errMsg}</span>
          </div>
        )}
      </div>

      <div className="modal-foot">
        <label className="check-row">
          <input
            type="checkbox" role="switch" className="switch-control"
            disabled={installing}
            checked={dontShowAgain}
            onChange={(e) => setDontShowAgain(e.target.checked)}
          />
          <span>
            {tr(
              "Больше не предлагать при запуске",
              "Skip install prompts at startup",
            )}
          </span>
        </label>

        <div className="seg-row">
          {installing ? (
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => void handleCancelActive()}
            >
              {tr("Отменить загрузку", "Cancel download")}
            </button>
          ) : doneMsg && !errMsg ? (
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => void handleClose()}
            >
              {tr("Начать работу", "Start using studio")}
            </button>
          ) : (
            <>
              <button
                type="button"
                className="btn btn-ghost"
                onClick={() => void handleClose()}
              >
                {selectedIds.length ? tr("Без загрузки", "Skip download") : tr("Закрыть", "Close")}
              </button>
              {selectedIds.length > 0 && <button
                type="button"
                className="btn btn-primary"
                disabled={running || components.some((item) => item.state === "busy")}
                onClick={() => void handleStartDownload()}
              >
                {errMsg ? tr("Повторить", "Retry") : tr("Скачать", "Download")} ({formatBytes(totalDownloadBytes, isEn)})
              </button>}
            </>
          )}
        </div>
      </div>
    </dialog>
  );
}
