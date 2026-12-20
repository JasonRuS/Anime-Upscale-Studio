import { GlassSelect } from "./GlassSelect";
import { useSelectedRenderPlan } from "../lib/renderResult";
import { Fragment, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { computeChainLocal } from "../lib/format";
import type { ChainStep, FinalSize } from "../types";
import { ArrowRightIcon, ChevronRightIcon } from "./Icons";

const HEIGHT_PRESETS = [720, 1080, 1440, 2160];

export function ModelSection() {
  const { isEn, tr } = useI18n();
  const models = useStudioStore((s) => s.models);
  const media = useStudioStore((s) => s.media);
  const selectedIdx = useStudioStore((s) => s.selectedIdx);
  const render = useStudioStore((s) => s.render);
  const settings = useStudioStore((s) => s.settings);
  const hardware = useStudioStore((s) => s.hardware);
  const paths = useStudioStore((s) => s.paths);
  const updateRender = useStudioStore((s) => s.updateRender);
  function moveStep(from:number,to:number){
    if(render.auto_model||!Number.isInteger(from)||from<0||to<0||from>=render.chain.length||to>=render.chain.length||from===to)return;
    const chain=render.chain.slice();
    const [item]=chain.splice(from,1);chain.splice(to,0,item);updateRender({chain});
  }
  const updateAppSettings = useStudioStore((s) => s.updateAppSettings);
  const refreshModels = useStudioStore((s) => s.refreshModels);

  const [openDetails, setOpenDetails] = useState<Record<number, boolean>>({});

  const upscaleModels = models.filter((m) => m.kind === "upscale");
  const builtinUpscale = upscaleModels.filter((m) => !m.custom);
  const customUpscale = upscaleModels.filter((m) => m.custom);
  const scaleLookup = useMemo(
    () => Object.fromEntries(upscaleModels.map((m) => [m.id, m.scale])),
    [upscaleModels],
  );
  const activeMedia = media[selectedIdx] ?? null;
  const activePlan = useSelectedRenderPlan() ?? null;

  const rawSrcW = activeMedia?.video?.width ?? 1920;
  const rawSrcH = activeMedia?.video?.height ?? 1080;
  const srcW =
    render.crop.enabled && render.crop.w >= 16 && render.crop.h >= 16
      ? Math.min(rawSrcW, render.crop.w & ~1)
      : rawSrcW;
  const srcH =
    render.crop.enabled && render.crop.w >= 16 && render.crop.h >= 16
      ? Math.min(rawSrcH, render.crop.h & ~1)
      : rawSrcH;
  const effectiveSteps = render.upscale_enabled ? render.chain : [];

  const chainCalc =
    activePlan?.plan.chain ??
    computeChainLocal(
      srcW,
      srcH,
      effectiveSteps,
      render.final_size,
      activeMedia?.video?.sar,
      render.square_pixels,
      scaleLookup,
    );
  const approxPrefix = chainCalc.approximate ? "≈" : "";

  const resBadge =
    chainCalc.final_h >= 2160
      ? "4K UHD"
      : chainCalc.final_h >= 1440
        ? "1440p QHD"
        : chainCalc.final_h >= 1080
          ? "1080p FHD"
          : `${chainCalc.final_h}p`;

  const updateStep = (idx: number, patch: Partial<ChainStep>) => {
    updateRender((prev) => ({
      ...prev,
      auto_model: idx === 0 && patch.model ? false : prev.auto_model,
      chain: prev.chain.map((st, i) => (i === idx ? { ...st, ...patch } : st)),
    }));
  };

  const addStep = () => {
    updateRender((prev) => ({
      ...prev,
      chain: [
        ...prev.chain,
        { model: "hd-balanced", resize_mode: "percent", resize_pct: 50, resize_height: 0 },
      ],
    }));
  };

  const removeStep = (idx: number) => {
    if (render.chain.length <= 1) return;
    updateRender((prev) => ({
      ...prev,
      chain: prev.chain.filter((_, i) => i !== idx),
    }));
  };

  const setFinalPreset = (val: string) => {
    let next: FinalSize;
    if (val === "model") next = { mode: "model" };
    else if (val === "source") next = { mode: "source" };
    else if (val === "custom") next = { mode: "height", height: 1080 };
    else if (val === "percent") next = { mode: "percent", percent: 75 };
    else next = { mode: "height", height: Number(val) };
    updateRender({ final_size: next });
  };

  const currentFinalSelect = (() => {
    const fs = render.final_size;
    if (fs.mode === "model") return "model";
    if (fs.mode === "source") return "source";
    if (fs.mode === "percent") return "percent";
    if (HEIGHT_PRESETS.includes(fs.height)) return String(fs.height);
    return "custom";
  })();

  const heldOverriddenByTemporal = render.temporal.enabled;
  const heldOverriddenByRife =
    render.rife.enabled && (render.rife.engine !== "rife" || (!render.rife.reuse_held_in_rife && !render.rife.preserve_rhythm));

  const targetGpu =
    settings.device === "auto"
      ? hardware.gpus.find((g) => g.default) ?? hardware.gpus[0]
      : hardware.gpus.find((g) => g.id === settings.device);
  const fp8SupportedGpu = Boolean(
    targetGpu
      ? targetGpu.vendor === "nvidia" && Number(targetGpu.compute_cap ?? 0) >= 8.9
      : hardware.gpus.some((g) => g.vendor === "nvidia" && Number(g.compute_cap ?? 0) >= 8.9),
  );
  const fp8Available =
    fp8SupportedGpu &&
    settings.native_kernels &&
    settings.backend !== "vulkan" &&
    settings.backend !== "directml";

  return (
    <section className="panel" aria-labelledby="sec-model-title">
      <div className="panel-head">
        <div className="panel-title-wrap">
          <span className="step-badge" aria-hidden="true">02</span>
          <h2 id="sec-model-title" className="panel-title">
            {tr("Модель и разрешение", "Model & Resolution")}
          </h2>
          {!activeMedia && (
            <span className="panel-sub">
              {tr("Расчёт на примере 1920×1080", "Sample math for 1920×1080")}
            </span>
          )}
        </div>
      </div>

      {/* Signature Pipeline Strip */}
      <div
        className="pipeline-strip"
        aria-label={tr("Последовательность расчёта разрешения", "Resolution pipeline ledger")}
      >
        <div className="pipeline-flow">
          <div className="pipeline-node">
            <span className="pipeline-caption">{tr("Исходник", "Source")}</span>
            <span className="pipeline-dim">
              {srcW}×{srcH}
            </span>
          </div>

          {!render.upscale_enabled ? (
            <>
              <ArrowRightIcon />
              <div className="pipeline-node">
                <span className="pipeline-caption">{tr("Нейросеть", "Neural upscale")}</span>
                <span className="pipeline-dim">{tr("Выкл. (1×)", "Off (1×)")}</span>
              </div>
            </>
          ) : (
            chainCalc.steps.map((st, idx) => {
              const stepModelId = render.chain[idx]?.model ?? "hd-balanced";
              const stepScale = scaleLookup[stepModelId] ?? 2;
              return (
                <Fragment key={idx}>
                  <ArrowRightIcon />
                  <div className="pipeline-node">
                    <span className="pipeline-caption">
                      {tr("Перед моделью", "Pre-resize")}{" "}
                      {chainCalc.steps.length > 1 ? idx + 1 : ""}
                    </span>
                    <span className="pipeline-dim">
                      {approxPrefix}
                      {st.pre_w}×{st.pre_h}
                    </span>
                  </div>
                  <ArrowRightIcon />
                  <div className="pipeline-node">
                    <span className="pipeline-caption">
                      {tr("Нейросеть", "Neural")} {chainCalc.steps.length > 1 ? idx + 1 : ""} ({stepScale}×)
                    </span>
                    <span className="pipeline-dim">
                      {approxPrefix}
                      {st.out_w}×{st.out_h}
                    </span>
                  </div>
                </Fragment>
              );
            })
          )}

          <ArrowRightIcon />
          <div className="pipeline-node">
            <span className="pipeline-caption">{tr("Итоговый кадр", "Final frame")}</span>
            <span className="pipeline-dim-final">
              {approxPrefix}
              {chainCalc.final_w}×{chainCalc.final_h}
            </span>
          </div>
        </div>

        <span className="tag tag-gold num">{resBadge}</span>
      </div>

      <div className="panel-body">
        {!render.upscale_enabled ? (
          <div className="notice notice-gold">
            <span>
              {activeMedia?.is_image
                ? tr(
                    "Для статичных изображений включите режим нейросети (для очистки шума без увеличения размера доступны 1× ONNX-модели на вкладке «Компоненты»).",
                    "For static images, enable Neural mode (for 1× noise cleanup without resolution change, install a 1× ONNX model in the Components tab).",
                  )
                : tr(
                    "Кадры не увеличиваются нейросетью. Для интерполяции RIFE / VS-DRBA и подавления мерцания Temporal Fix откройте «Интерполяция и обработка кадров».",
                    "Frames stay at native scale. Open Interpolation and frame processing for RIFE / VS-DRBA and Temporal Fix.",
                  )}
            </span>
            {activeMedia?.is_image ? (
              <button
                type="button"
                className="btn btn-primary btn-sm"
                onClick={() => updateRender({ upscale_enabled: true })}
              >
                {tr("Вкл. нейросеть", "Enable neural model")}
              </button>
            ) : (
              !render.rife.enabled &&
              !render.temporal.enabled && (
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={() =>
                    updateRender({
                      rife: {
                        ...render.rife,
                        enabled: true,
                        engine: "rife",
                        model:
                          render.rife.model === "426" ||
                          render.rife.model === "4262" ||
                          render.rife.model === "4221"
                            ? render.rife.model
                            : "426",
                        factor: 5,
                        factor_den: 2,
                        scene_detect_enhanced: true,
                      },
                    })
                  }
                >
                  {tr("Вкл. RIFE 60 к/с", "Enable RIFE 60 fps")}
                </button>
              )
            )}
          </div>
        ) : (
          <>
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={render.auto_model}
                  onChange={(e) => updateRender({ auto_model: e.target.checked })}
                />
                <span>
                  {tr(
                    "Автоподбор первой модели по высоте источника",
                    "Auto-pick first model from source height",
                  )}
                </span>
              </label>
            </div>

            {render.chain.map((step, idx) => {
          const effId =
            idx === 0 && render.auto_model
              ? srcH > 0 && srcH < 720
                ? "sd-compact"
                : "hd-balanced"
              : step.model;
          const info = upscaleModels.find((m) => m.id === effId) ?? upscaleModels[0];
          const detailsOpen = Boolean(openDetails[idx]);

          return (
            <div key={idx} className={idx > 0 ? "ledger-row" : undefined}
              onDragOver={e=>{if(e.dataTransfer.types.includes("application/x-studio-step"))e.preventDefault()}}
              onDrop={e=>{const n=e.dataTransfer.getData("application/x-studio-step");if(n){e.preventDefault();moveStep(Number(n),idx)}}}>
              {!render.auto_model&&render.chain.length>1&&<div className="desk-row">
               <span draggable onDragStart={e=>e.dataTransfer.setData("application/x-studio-step",String(idx))} style={{cursor:"grab"}}>⠿ {tr("Переместить","Move")}</span>
               <button className="btn btn-ghost btn-sm" aria-label={tr("Выше","Up")} disabled={!idx} onClick={()=>moveStep(idx,idx-1)}>↑</button>
               <button className="btn btn-ghost btn-sm" aria-label={tr("Ниже","Down")} disabled={idx===render.chain.length-1} onClick={()=>moveStep(idx,idx+1)}>↓</button>
              </div>}
              <div className="field-head">
                <span className="field-label">
                  {render.chain.length > 1
                    ? tr(
                        `Шаг ${idx + 1}: нейросетевая модель`,
                        `Step ${idx + 1}: neural model`,
                      )
                    : tr("Нейросетевая модель", "Neural upscaling model")}
                  {idx === 0 && render.auto_model ? tr(" (автовыбор)", " (auto)") : ""}
                </span>
                {render.chain.length > 1 && (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => removeStep(idx)}
                  >
                    {tr("Удалить шаг", "Remove step")}
                  </button>
                )}
              </div>

              <div className="field-grid" style={{ marginTop: "var(--space-xs)" }}>
                <div className="field">
                  <div className="select-wrap">
                    <GlassSelect
                      aria-label={tr(`Модель шага ${idx + 1}`, `Model for step ${idx + 1}`)}
                      value={effId}
                      onValueChange={(value) => updateStep(idx, { model: value })}
                    >
                      {customUpscale.length > 0 ? (
                        <>
                          <optgroup label={tr("Встроенные модели AnimeJaNai", "Built-in AnimeJaNai models")}>
                            {builtinUpscale.map((m) => (
                              <option key={m.id} value={m.id}>
                                {m.name} ({m.scale}×)
                              </option>
                            ))}
                          </optgroup>
                          <optgroup label={tr("Пользовательские ONNX (data/models/custom)", "Custom ONNX (data/models/custom)")}>
                            {customUpscale.map((m) => (
                              <option key={m.id} value={m.id}>
                                {m.name} ({m.scale}×)
                              </option>
                            ))}
                          </optgroup>
                        </>
                      ) : (
                        upscaleModels.map((m) => (
                          <option key={m.id} value={m.id}>
                            {m.name} ({m.scale}×)
                          </option>
                        ))
                      )}
                    </GlassSelect>
                  </div>
                  {info && <span className="field-hint">{info.note}</span>}
                </div>

                <div className="field">
                  <div className="field-head">
                    <span className="field-label">
                      {tr("Размер перед моделью", "Pre-resize before model")}
                    </span>
                    <div className="seg-row">
                      <button
                        type="button"
                        className="seg-btn seg-btn-sm"
                        aria-pressed={step.resize_mode === "percent"}
                        data-active={step.resize_mode === "percent"}
                        onClick={() => updateStep(idx, { resize_mode: "percent" })}
                      >
                        {tr("Процент", "Percent")}
                      </button>
                      <button
                        type="button"
                        className="seg-btn seg-btn-sm"
                        aria-pressed={step.resize_mode === "height"}
                        data-active={step.resize_mode === "height"}
                        onClick={() =>
                          updateStep(idx, {
                            resize_mode: "height",
                            resize_height: step.resize_height || 720,
                          })
                        }
                      >
                        {tr("Высота (px)", "Height (px)")}
                      </button>
                    </div>
                  </div>

                  {step.resize_mode === "percent" ? (
                    <>
                      <div className="slider-row">
                        <input
                          type="range"
                          className="range-input"
                          min={25}
                          max={100}
                          step={5}
                          aria-label={tr(
                            `Процент размера перед моделью ${idx + 1}`,
                            `Pre-resize percent for model ${idx + 1}`,
                          )}
                          value={Math.min(100, Math.max(25, step.resize_pct))}
                          onChange={(e) => updateStep(idx, { resize_pct: Number(e.target.value) })}
                        />
                        <input
                          type="number"
                          className="control control-num"
                          min={10}
                          max={200}
                          aria-label={tr(
                            `Точный процент перед моделью ${idx + 1}`,
                            `Exact pre-resize percent for model ${idx + 1}`,
                          )}
                          value={step.resize_pct}
                          onChange={(e) =>
                            updateStep(idx, {
                              resize_pct: Math.min(200, Math.max(10, Number(e.target.value) || 100)),
                            })
                          }
                        />
                      </div>
                      <div className="seg-row">
                        {[50, 75, 100].map((pct) => (
                          <button
                            key={pct}
                            type="button"
                            className="seg-btn seg-btn-sm"
                            aria-pressed={step.resize_pct === pct}
                            data-active={step.resize_pct === pct}
                            onClick={() => updateStep(idx, { resize_pct: pct })}
                          >
                            {pct}%{" "}
                            {(() => {
                              const sc = info?.scale ?? 2;
                              const net = Math.round(sc * pct) / 100;
                              const netStr = isEn
                                ? String(net)
                                : String(net).replace(".", ",");
                              return pct === 100
                                ? tr(`(итог ${netStr}×)`, `(net ${netStr}×)`)
                                : `(≈${netStr}×)`;
                            })()}
                          </button>
                        ))}
                      </div>
                    </>
                  ) : (
                    <div className="slider-row">
                      <input
                        type="number"
                        className="control control-num"
                        style={{ width: "120px" }}
                        min={120}
                        max={4320}
                        step={2}
                        aria-label={tr(
                          `Высота перед моделью ${idx + 1}`,
                          `Pre-resize height for model ${idx + 1}`,
                        )}
                        value={step.resize_height || 720}
                        onChange={(e) =>
                          updateStep(idx, {
                            resize_height: Math.max(120, Number(e.target.value) || 720),
                          })
                        }
                      />
                      <span className="field-hint">
                        {tr(
                          "Вписывание в рамку 16:9 (для сверхшироких кадров ограничивается шириной)",
                          "Fits inside a 16:9 bounding box (ultrawide frames clamp by width)",
                        )}
                      </span>
                    </div>
                  )}
                </div>
              </div>

              <span className="field-hint" style={{ display: "block", marginTop: "var(--space-xs)" }}>
                {tr(
                  `Предварительное масштабирование кадра до подачи в модель ${info?.scale ?? 2}×: 100% сохраняет полный масштаб модели, меньший процент ускоряет обработку и снижает расход VRAM.`,
                  `Pre-scales the frame before feeding the ${info?.scale ?? 2}× neural network: 100% applies full model scale, while lower percentages speed up inference and save VRAM.`,
                )}
              </span>

              {info && (
                <div style={{ marginTop: "var(--space-2xs)" }}>
                  <button
                    type="button"
                    className="disclosure-btn"
                    aria-expanded={detailsOpen}
                    onClick={() =>
                      setOpenDetails((prev) => ({ ...prev, [idx]: !prev[idx] }))
                    }
                  >
                    <ChevronRightIcon className="disclosure-chevron" />
                    <span>{tr("Сведения о модели", "Model details")}</span>
                  </button>
                  {detailsOpen && (
                    <div className="spec-grid" style={{ paddingTop: "var(--space-2xs)" }}>
                      <div className="spec-item">
                        <span className="spec-k">{tr("Файл ONNX", "ONNX file")}</span>
                        <span className="mono-path" title={`${info.file}.onnx`}>
                          {info.file}.onnx
                        </span>
                      </div>
                      <div className="spec-item">
                        <span className="spec-k">
                          {tr("Внутренний масштаб", "Internal scale")}
                        </span>
                        <span className="spec-v-gold">
                          {info.scale}× ({info.custom ? "Custom ONNX" : "FP16 + Native GPU"})
                        </span>
                      </div>
                      <div className="spec-item">
                        <span className="spec-k">{tr("Состояние файла", "File status")}</span>
                        <span className="spec-v">
                          {info.installed
                            ? tr("Установлен в data/models", "Installed in data/models")
                            : tr("Не установлен", "Not installed")}
                        </span>
                      </div>
                    </div>
                  )}
                </div>
              )}
            </div>
          );
        })}

        <div className="field-head" style={{ flexWrap: "wrap" }}>
          <div className="seg-row">
            <button type="button" className="btn btn-secondary btn-sm" onClick={addStep}>
              {tr("Добавить модель", "Add chained model")}
            </button>
            <button
              type="button"
              className="btn btn-ghost btn-sm"
              onClick={() => void refreshModels()}
              title={tr(
                "Пересканировать папку data/models/custom для подключения новых .onnx моделей",
                "Rescan data/models/custom for newly added .onnx models",
              )}
            >
              {tr("Обновить модели", "Refresh models")}
            </button>
            {paths && isTauriEnv() && (
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() =>
                  void invoke("reveal_path", { path: `${paths.models}\\custom` }).catch(() => {})
                }
              >
                {tr("Папка custom (.onnx)", "Custom .onnx folder")}
              </button>
            )}
          </div>
          {customUpscale.length > 0 && (
            <span className="tag tag-gold num">
              {tr(`Своих моделей: ${customUpscale.length}`, `Custom models: ${customUpscale.length}`)}
            </span>
          )}
        </div>

        {/* Held-frame reuse (aji v0.33) */}
        <div className="ledger-row field">
          <div className="field-head" style={{ flexWrap: "wrap" }}>
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={render.reuse_held_frames}
                disabled={heldOverriddenByTemporal}
                onChange={(e) => updateRender({ reuse_held_frames: e.target.checked })}
              />
              <span>
                {tr(
                  "Пропускать дубли неизменных кадров аниме (Held-Frame Reuse)",
                  "Skip duplicate static anime frames (Held-Frame Reuse)",
                )}
              </span>
            </label>
            <span className="tag tag-gold">
              {tr("Ускорение статики", "Static boost")}
            </span>
          </div>
          {(render.reuse_held_frames || (render.rife.enabled && render.rife.reuse_held_in_rife)) && (
            <div className="seg-row" role="group" aria-label={tr("Профиль повторяющихся кадров", "Held-frame profile")}>
              <button type="button" className="seg-btn" disabled={heldOverriddenByTemporal}
                data-active={render.held_frame_profile !== "careful"} aria-pressed={render.held_frame_profile !== "careful"}
                onClick={() => updateRender({ held_frame_profile: "fast" })}>{tr("Быстрый", "Fast")}</button>
              <button type="button" className="seg-btn" disabled={heldOverriddenByTemporal}
                data-active={render.held_frame_profile === "careful"} aria-pressed={render.held_frame_profile === "careful"}
                onClick={() => updateRender({ held_frame_profile: "careful" })}>{tr("Бережный", "Careful")}</button>
              {render.held_frame_profile === "careful" && <span className="field-hint">
                {tr("Чаще пересчитывает слабые движения и плавные затемнения.", "Reprocesses subtle movements and fades more often.")}
              </span>}
            </div>
          )}
          <span className="field-hint">
            {heldOverriddenByTemporal
              ? tr(
                  "При включённом Temporal Fix движок обрабатывает каждый кадр последовательно для стабилизации зерна, поэтому пропуск дублей автоматически отключается.",
                  "When Temporal Fix is active, frames are processed sequentially to stabilize grain, so held-frame reuse turns off automatically.",
                )
              : heldOverriddenByRife
                ? tr(
                    "В режиме RIFE дубли по умолчанию интерполируются; при необходимости включите пропуск статики внутри блока RIFE ниже.",
                    "In RIFE mode, held drawings are interpolated by default; enable held-frame reuse inside the RIFE section below if desired.",
                  )
                : tr(
                    "В аниме один рисунок часто держится по 2 или 3 кадра подряд. Движок сравнивает соседние кадры на GPU и повторно использует готовый апскейл (ускорение до 30% и выше).",
                    "Anime frequently holds the same drawing for 2 or 3 frames. The engine compares adjacent frames on GPU and reuses the upscaled output (30%+ faster).",
                  )}
          </span>
        </div>

        {/* FP8 SPANF3 acceleration (aji v0.33.0, RTX 40 / RTX 50) */}
        <div className="ledger-row field">
          <div className="field-head" style={{ flexWrap: "wrap" }}>
            <label className="check-row">
              <input
                type="checkbox" role="switch" className="switch-control"
                checked={settings.native_fp8}
                disabled={!fp8Available}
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
            {!fp8SupportedGpu
              ? tr(
                  "Аппаратные тензорные ядра FP8 доступны на видеокартах серий GeForce RTX 40 (SM 8.9) и RTX 50 (SM 12.0). На других картах автоматически используется точность FP16.",
                  "Hardware FP8 tensor cores require GeForce RTX 40 (SM 8.9) or RTX 50 (SM 12.0). Other GPUs automatically use reference FP16 precision.",
                )
              : !fp8Available
                ? tr(
                    "Для активации FP8 включите нативные GPU-ядра и выберите бэкенд «Авто» или «TensorRT».",
                    "Enable Native GPU Kernels and select Auto or TensorRT backend to unlock FP8 acceleration.",
                  )
                : tr(
                    "Выполняет свёрточное ядро SPANF3 моделей HD V3.1 (Balanced и Performance) в формате FP8 на тензорных ядрах Ada / Blackwell, ускоряя 4K-апскейл на треть.",
                    "Executes the SPANF3 convolutional core of HD V3.1 (Balanced & Performance) in FP8 on Ada / Blackwell tensor cores, boosting 4K upscaling by ~35%.",
                  )}
          </span>
        </div>
          </>
        )}

        {/* Final Resolution */}
        <div className="ledger-row">
          <div className="field-grid">
            <div className="field">
              <div className="field-head">
                <label htmlFor="final-size-select" className="field-label">
                  {tr("Итоговое разрешение", "Final output resolution")}
                </label>
                <span className="field-val">
                  {approxPrefix}
                  {chainCalc.final_w}×{chainCalc.final_h}
                </span>
              </div>
              <div className="select-wrap">
                <GlassSelect
                  id="final-size-select"
                  value={currentFinalSelect}
                  onValueChange={(value) => setFinalPreset(value)}
                >
                  <option value="model">
                    {render.upscale_enabled
                      ? tr("По результату моделей (без ресайза)", "Match model output (no final resize)")
                      : tr("Исходное разрешение 1× (без ресайза)", "Keep native 1× source size (no resize)")}
                  </option>
                  {render.upscale_enabled && (
                    <option value="source">
                      {tr("Как у исходника (суперсэмплинг Spline36)", "Match source size (Spline36 supersampling)")}
                    </option>
                  )}
                  <option value="720">
                    {tr("720p (высота 720 с сохранением пропорций)", "720p (height 720, preserve aspect)")}
                  </option>
                  <option value="1080">
                    {tr("1080p (высота 1080 с сохранением пропорций)", "1080p (height 1080, preserve aspect)")}
                  </option>
                  <option value="1440">
                    {tr("1440p (высота 1440 с сохранением пропорций)", "1440p (height 1440, preserve aspect)")}
                  </option>
                  <option value="2160">
                    {tr("2160p / 4K (высота 2160 с сохранением пропорций)", "2160p / 4K (height 2160, preserve aspect)")}
                  </option>
                  <option value="custom">{tr("Своя высота (px)", "Custom height (px)")}</option>
                  <option value="percent">
                    {tr("Процент от результата модели", "Percentage of model output")}
                  </option>
                </GlassSelect>
              </div>
              <span className="field-hint">
                {tr(
                  "Пропорции кадра сохраняются всегда (материал 4:3 не растягивается в 16:9). Финальное уменьшение выполняется точным фильтром Spline36.",
                  "Aspect ratio is always preserved (4:3 content is never stretched to 16:9). Final downscaling uses high-precision Spline36.",
                )}
              </span>
            </div>

            {currentFinalSelect === "custom" && render.final_size.mode === "height" && (
              <div className="field">
                <label htmlFor="custom-final-h" className="field-label">
                  {tr("Целевая высота кадра (px, чётное)", "Target frame height (even px)")}
                </label>
                <input
                  id="custom-final-h"
                  type="number"
                  className="control control-num"
                  style={{ width: "140px" }}
                  min={144}
                  max={8192}
                  step={2}
                  value={render.final_size.height}
                  onChange={(e) =>
                    updateRender({
                      final_size: {
                        mode: "height",
                        height: Math.min(8192, Math.max(144, Number(e.target.value) || 1080)),
                      },
                    })
                  }
                />
              </div>
            )}

            {currentFinalSelect === "percent" && render.final_size.mode === "percent" && (
              <div className="field">
                <div className="field-head">
                  <label htmlFor="custom-final-pct" className="field-label">
                    {tr("Процент от результата модели", "Percentage of model output")}
                  </label>
                  <span className="field-val">{render.final_size.percent}%</span>
                </div>
                <div className="slider-row">
                  <input
                    id="custom-final-pct"
                    type="range"
                    className="range-input"
                    min={25}
                    max={100}
                    step={5}
                    value={render.final_size.percent}
                    onChange={(e) =>
                      updateRender({
                        final_size: { mode: "percent", percent: Number(e.target.value) },
                      })
                    }
                  />
                  <input
                    type="number"
                    className="control control-num"
                    min={10}
                    max={200}
                    value={render.final_size.percent}
                    onChange={(e) =>
                      updateRender({
                        final_size: {
                          mode: "percent",
                          percent: Math.min(200, Math.max(10, Number(e.target.value) || 100)),
                        },
                      })
                    }
                  />
                </div>
              </div>
            )}
          </div>

          {chainCalc.final_upscales && (
            <div className="notice notice-warn" style={{ marginTop: "var(--space-sm)" }}>
              <span>
                {!render.upscale_enabled
                  ? tr(
                      `Выбранная итоговая высота (${chainCalc.final_h}p) выше исходного кадра (${chainCalc.model_h}p). Поскольку нейроапскейл отключён, увеличение выполнится обычным фильтром Spline36.`,
                      `Target height (${chainCalc.final_h}p) exceeds source height (${chainCalc.model_h}p). Because neural upscaling is off, scaling will use Spline36.`,
                    )
                  : tr(
                      `Выбранная итоговая высота (${chainCalc.final_h}p) выше результата нейросети (${chainCalc.model_h}p). Добавьте вторую модель 2× в цепочку, если нужен полностью нейросетевой апскейл до ${chainCalc.final_h}p.`,
                      `Target height (${chainCalc.final_h}p) exceeds neural output (${chainCalc.model_h}p). Add a second 2× model to the chain if you want pure neural upscaling to ${chainCalc.final_h}p.`,
                    )}
              </span>
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
