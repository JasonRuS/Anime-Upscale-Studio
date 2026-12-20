import { GlassSelect } from "./GlassSelect";
import { useEffect, useState } from "react";
import { useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { formatFps, formatRifeFactor, formatTimecodeInput, reduceFraction } from "../lib/format";
import { ChevronDownIcon } from "./Icons";
import { selectInterpolation } from "../lib/interpolation";
import type { RifeSettings } from "../types";

export function FramesSection() {
  const { isEn, tr } = useI18n();
  const render = useStudioStore((s) => s.render);
  const media = useStudioStore((s) => s.media);
  const selectedIdx = useStudioStore((s) => s.selectedIdx);
  const models = useStudioStore((s) => s.models);
  const rifeModels = useStudioStore((s) => s.rifeModels);
  const vsdrbaInstalled = useStudioStore((s) => s.vsdrbaInstalled);
  const updateRender = useStudioStore((s) => s.updateRender);
  const setTab = useStudioStore((s) => s.setTab);

  const rifePresets = [
    { label: "×2", num: 2, den: 1 },
    { label: isEn ? "×2.5 (60 fps)" : "×2,5 (60 к/с)", num: 5, den: 2 },
    { label: "×3", num: 3, den: 1 },
    { label: "×4", num: 4, den: 1 },
  ];

  const [rnum, rden] = reduceFraction(render.rife.factor || 2, render.rife.factor_den || 1);
  const isPreset = rifePresets.some((p) => p.num === rnum && p.den === rden);
  const [customFrac, setCustomFrac] = useState(!isPreset);

  useEffect(() => {
    setCustomFrac(!isPreset);
  }, [isPreset, rnum, rden]);

  const activeMedia = media[selectedIdx] ?? null;
  const activeIsImage = Boolean(activeMedia?.is_image);
  const activeVideo = activeIsImage ? null : (activeMedia?.video ?? null);
  const temporalModels = models.filter((m) => m.kind === "temporal");

  type InterpMode = "off" | RifeSettings["engine"];
  const interpMode: InterpMode = render.rife.enabled ? render.rife.engine : "off";

  const setInterpMode = (mode: InterpMode) => {
    updateRender({ rife: selectInterpolation(render.rife, mode) });
  };

  const ivtcNum = render.deinterlace === "ivtc" ? 4 : 1;
  const ivtcDen = render.deinterlace === "ivtc" ? 5 : 1;
  const srcBaseFps =
    activeVideo && activeVideo.fps_den > 0
      ? (activeVideo.fps_num * ivtcNum) / (activeVideo.fps_den * ivtcDen)
      : 0;
  const rifeAutoSkipped = Boolean(render.rife.enabled && render.rife.skip_high_fps && srcBaseFps >= 49.5);

  const outFpsDisplay = activeIsImage
    ? tr("Только для видео", "Video streams only")
    : activeVideo
      ? render.rife.enabled && !rifeAutoSkipped
        ? formatFps(
            activeVideo.fps_num * ivtcNum * rnum,
            activeVideo.fps_den * ivtcDen * rden,
            true,
            isEn,
          )
        : formatFps(activeVideo.fps_num * ivtcNum, activeVideo.fps_den * ivtcDen, true, isEn)
      : render.rife.enabled
        ? `${tr("Исходный FPS", "Source FPS")}${render.deinterlace === "ivtc" ? " ×4/5" : ""} ${formatRifeFactor(rnum, rden, isEn)}`
        : render.deinterlace === "ivtc"
          ? tr("IVTC: ×4/5 (29,97 в 23,976)", "IVTC: ×4/5 (29.97 to 23.976)")
          : tr("Исходная без изменений", "Keep original rate");

  const hasNumericFps = Boolean(
    !activeIsImage && (activeVideo || render.rife.enabled || render.deinterlace === "ivtc"),
  );

  return (
    <section className="panel" aria-labelledby="sec-frames-title">
      <div className="panel-head">
        <div className="panel-title-wrap">
          <span className="step-badge" aria-hidden="true">03</span>
          <h2 id="sec-frames-title" className="panel-title">
            {tr("Кадры и дополнительные функции", "Frames & Temporal Restoration")}
          </h2>
        </div>
        <span className={hasNumericFps ? "field-val" : "panel-sub"}>{outFpsDisplay}</span>
      </div>

      <div className="panel-body">
        {activeIsImage && (
          <div className="notice">
            <span>
              {tr(
                "Выбрано статичное изображение: интерполяция кадров RIFE, Temporal Fix и деинтерлейсинг применяются только к видеофайлам и автоматически пропускаются для картинок.",
                "Static image selected: RIFE motion interpolation, Temporal Fix, and deinterlacing apply to video files only and are automatically bypassed for images.",
              )}
            </span>
          </div>
        )}
        {/* Interpolation */}
        <div className="field">
          <span className="field-label">
            {tr("Частота кадров и интерполяция", "Frame rate & motion interpolation")}
          </span>
          <div className="seg-row" style={{ flexWrap: "wrap" }}>
            <button
              type="button"
              className="seg-btn"
              aria-pressed={interpMode === "off"}
              data-active={interpMode === "off"}
              onClick={() => setInterpMode("off")}
            >
              {tr("Сохранять исходный FPS", "Keep source FPS")}
            </button>
            <button
              type="button"
              className="seg-btn"
              aria-pressed={interpMode === "rife"}
              data-active={interpMode === "rife"}
              onClick={() => setInterpMode("rife")}
            >
              RIFE 4.26 / Lite
            </button>
            <button
              type="button"
              className="seg-btn"
              aria-pressed={interpMode === "vsdrba"}
              data-active={interpMode === "vsdrba"}
              disabled={!vsdrbaInstalled && interpMode !== "vsdrba"}
              title={
                vsdrbaInstalled
                  ? tr("Distance-aware RIFE через VapourSynth", "Distance-aware RIFE via VapourSynth")
                  : tr(
                      "Требуется установить окружение VS-DRBA на вкладке «Компоненты»",
                      "Install the VS-DRBA environment in the Components tab first",
                    )
              }
              onClick={() => setInterpMode("vsdrba")}
            >
              VS-DRBA {!vsdrbaInstalled ? tr("(не установлен)", "(not installed)") : ""}
            </button>
          </div>
          <span className="field-hint">
            {tr(
              "По умолчанию сохраняется точная исходная дробь частоты кадров (например 24000/1001 без округления до 24).",
              "Preserves the exact rational source frame rate by default (such as 24000/1001 without rounding to 24).",
            )}
            {!vsdrbaInstalled && (
              <>
                {" "}
                {tr(
                  "Дополнительные модели интерполяции можно установить в разделе ",
                  "Install additional interpolation models in ",
                )}
                <button
                  type="button"
                  className="btn-inline"
                  onClick={() => setTab("components")}
                >
                  {tr("Компоненты", "Components")}
                </button>
                .
              </>
            )}
          </span>
        </div>

        {render.rife.enabled && (
          <div className="field-grid">
            <div className="field">
              <label htmlFor="rife-model-select" className="field-label">
                {render.rife.engine === "vsdrba"
                  ? tr("Модель VS-DRBA", "VS-DRBA model")
                  : tr("Модель RIFE", "RIFE model")}
              </label>
              <div className="select-wrap">
                {render.rife.engine === "vsdrba" ? (
                  <GlassSelect
                    id="rife-model-select"
                    value={
                      render.rife.model === "distilled"
                        ? "4.26"
                        : render.rife.model === "v1"
                          ? "4.26.heavy"
                          : render.rife.model
                    }
                    onValueChange={(value) => updateRender({ rife: { ...render.rife, model: value } })}
                  >
                    <option value="4.26">
                      {tr("DRBA RIFE v4.26 (рекомендуется)", "DRBA RIFE v4.26 (recommended)")}
                    </option>
                    <option value="4.26.heavy">
                      {tr("DRBA RIFE v4.26 Heavy (сложные панорамы)", "DRBA RIFE v4.26 Heavy (complex pans)")}
                    </option>
                    <option value="4.22.lite">
                      {tr("DRBA RIFE v4.22 Lite (быстрая)", "DRBA RIFE v4.22 Lite (fast)")}
                    </option>
                  </GlassSelect>
                ) : (
                  <GlassSelect
                    id="rife-model-select"
                    value={render.rife.model}
                    onValueChange={(value) => updateRender({ rife: { ...render.rife, model: value } })}
                  >
                    {rifeModels.map((rm) => (
                      <option key={rm.code} value={rm.code}>
                        {rm.name} ({rm.file}.onnx)
                      </option>
                    ))}
                  </GlassSelect>
                )}
                <ChevronDownIcon />
              </div>
              <span className="field-hint">
                {render.rife.engine === "vsdrba"
                  ? tr(
                      "Учитывает расстояние до границ кадра и смену сцен на аниме-панорамах.",
                      "Accounts for frame boundary distance and scene cuts on anime pans.",
                    )
                  : rifeModels.find((x) => x.code === render.rife.model)?.note}
              </span>
            </div>

            <div className="field">
              <div className="field-head">
                <span className="field-label">
                  {tr("Множитель частоты кадров", "Frame rate multiplier")}
                </span>
                <span className="field-val">{formatRifeFactor(rnum, rden, isEn)}</span>
              </div>
              <div className="seg-row" style={{ flexWrap: "wrap" }}>
                {rifePresets.map((p) => {
                  const active = !customFrac && rnum === p.num && rden === p.den;
                  return (
                    <button
                      key={`${p.num}/${p.den}`}
                      type="button"
                      className="seg-btn"
                      aria-pressed={active}
                      data-active={active}
                      onClick={() => {
                        setCustomFrac(false);
                        updateRender({
                          rife: { ...render.rife, factor: p.num, factor_den: p.den },
                        });
                      }}
                    >
                      {p.label}
                    </button>
                  );
                })}
                <button
                  type="button"
                  className="seg-btn"
                  aria-pressed={customFrac}
                  data-active={customFrac}
                  onClick={() => setCustomFrac(true)}
                >
                  {tr("Своя дробь", "Custom fraction")}
                </button>
              </div>

              {customFrac && (
                <div className="slider-row" style={{ marginTop: "var(--space-2xs)" }}>
                  <input
                    type="number"
                    className="control control-num"
                    min={2}
                    max={24}
                    aria-label={tr("Числитель множителя RIFE", "RIFE multiplier numerator")}
                    value={render.rife.factor}
                    onChange={(e) =>
                      updateRender({
                        rife: {
                          ...render.rife,
                          factor: Math.max(2, Math.min(24, Number(e.target.value) || 5)),
                        },
                      })
                    }
                  />
                  <span className="num">/</span>
                  <input
                    type="number"
                    className="control control-num"
                    min={1}
                    max={12}
                    aria-label={tr("Знаменатель множителя RIFE", "RIFE multiplier denominator")}
                    value={render.rife.factor_den}
                    onChange={(e) =>
                      updateRender({
                        rife: {
                          ...render.rife,
                          factor_den: Math.max(1, Math.min(12, Number(e.target.value) || 2)),
                        },
                      })
                    }
                  />
                </div>
              )}

              <span className="field-hint">
                {tr(
                  "Дробный множитель ×2,5 (5/2) переводит 23,976 кадр/с точно в 59,94 кадр/с (60000/1001).",
                  "A fractional multiplier of ×2.5 (5/2) converts 23.976 fps to exact 59.94 fps (60000/1001).",
                )}
              </span>
            </div>

            {render.rife.engine === "rife" && (
              <div className="field">
                {render.upscale_enabled ? (
                  <>
                    <span className="field-label">
                      {tr("Порядок RIFE относительно апскейла", "RIFE order relative to upscaling")}
                    </span>
                    <div className="seg-row">
                      <button
                        type="button"
                        className="seg-btn"
                        aria-pressed={render.rife.before_upscale}
                        data-active={render.rife.before_upscale}
                        onClick={() => updateRender({ rife: { ...render.rife, before_upscale: true } })}
                      >
                        {tr("До апскейла (быстрее)", "Before upscale (faster)")}
                      </button>
                      <button
                        type="button"
                        className="seg-btn"
                        aria-pressed={!render.rife.before_upscale}
                        data-active={!render.rife.before_upscale}
                        onClick={() => updateRender({ rife: { ...render.rife, before_upscale: false } })}
                      >
                        {tr("После апскейла", "After upscale")}
                      </button>
                    </div>
                  </>
                ) : (
                  <span className="field-label">
                    {tr("Детектор склеек и переходов", "Scene-cut & transition detection")}
                  </span>
                )}
                <label className="check-row" style={{ marginTop: "var(--space-2xs)" }}>
                  <input
                    type="checkbox" role="switch" className="switch-control"
                    checked={render.rife.scene_detect_enhanced}
                    onChange={(e) =>
                      updateRender({
                        rife: { ...render.rife, scene_detect_enhanced: e.target.checked },
                      })
                    }
                  />
                  <span>
                    {tr("Улучшенный детектор смены сцен (v0.33)", "Enhanced scene-cut detector (v0.33)")}
                  </span>
                </label>
              </div>
            )}

            <div className="field">
              <div className="field-head">
                <label htmlFor="rife-sc-input" className="field-label">
                  {tr("Порог смены сцены", "Scene-cut threshold")}
                </label>
                <span className="field-val">{render.rife.scene_threshold.toFixed(2)}</span>
              </div>
              <input
                id="rife-sc-input"
                type="range"
                className="range-input"
                min={0.05}
                max={0.35}
                step={0.01}
                value={render.rife.scene_threshold}
                onChange={(e) =>
                  updateRender({ rife: { ...render.rife, scene_threshold: Number(e.target.value) } })
                }
              />
              {render.rife.engine === "rife" ? (
                <label className="check-row" style={{ marginTop: "var(--space-2xs)" }}>
                  <input
                    type="checkbox" role="switch" className="switch-control"
                    checked={render.rife.reuse_held_in_rife}
                    disabled={
                      render.temporal.enabled ||
                      (render.upscale_enabled && !render.reuse_held_frames)
                    }
                    onChange={(e) =>
                      updateRender({
                        rife: { ...render.rife, reuse_held_in_rife: e.target.checked },
                      })
                    }
                  />
                  <span>
                    {tr(
                      "Не интерполировать неподвижные дубли рисунка",
                      "Preserve held static drawings without interpolating",
                    )}
                  </span>
                </label>
              ) : (
                <span className="field-hint">
                  {tr(
                    "Предотвращает морфинг на резких склейках между сценами (стандарт 0,15).",
                    "Prevents morphing artifacts across sharp scene cuts (default 0.15).",
                  )}
                </span>
              )}
              <label className="check-row" style={{ marginTop: "var(--space-2xs)" }}>
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={render.rife.skip_high_fps}
                  onChange={(e) =>
                    updateRender({
                      rife: { ...render.rife, skip_high_fps: e.target.checked },
                    })
                  }
                />
                <span>
                  {tr(
                    "Пропускать интерполяцию, если в файле уже ≥ 50 кадр/с",
                    "Auto-skip interpolation at source rates of 50 fps or higher",
                  )}
                </span>
              </label>
            </div>

            <div className="field" style={{ gridColumn: "1 / -1" }}>
                <div className="field-head" style={{ flexWrap: "wrap", gap: "var(--space-sm)" }}>
                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={render.rife.auto_exclude_chapters}
                      onChange={(e) =>
                        updateRender({
                          rife: { ...render.rife, auto_exclude_chapters: e.target.checked },
                        })
                      }
                    />
                    <span>
                      {tr(
                        "Автоисключение глав OP / ED / Preview в каждой серии пакета",
                        "Skip interpolation on OP / ED / Preview chapters per episode",
                      )}
                    </span>
                  </label>
                  <label className="check-row">
                    <input
                      type="checkbox" role="switch" className="switch-control"
                      checked={render.rife.exclude_enabled}
                      onChange={(e) =>
                        updateRender({
                          rife: { ...render.rife, exclude_enabled: e.target.checked },
                        })
                      }
                    />
                    <span>
                      {tr(
                        "Ручные зоны исключения",
                        "Manual exclusion zones",
                      )}
                    </span>
                  </label>
                </div>

                {render.rife.exclude_enabled && (
                  <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-3xs)", marginTop: "var(--space-2xs)" }}>
                    <div className="slider-row" style={{ flexWrap: "wrap" }}>
                      <span className="field-hint">{tr("Зона #1 от (сек):", "Zone #1 start (s):")}</span>
                      <input
                        type="number"
                        className="control control-num"
                        style={{ width: "96px" }}
                        min={0}
                        step={0.5}
                        aria-label={tr("Начало зоны исключения RIFE (сек)", "RIFE exclude start (sec)")}
                        value={render.rife.exclude_start_sec}
                        onChange={(e) =>
                          updateRender({
                            rife: {
                              ...render.rife,
                              exclude_start_sec: Math.max(0, Number(e.target.value) || 0),
                            },
                          })
                        }
                      />
                      <span className="field-hint">{tr("до (сек):", "end (s):")}</span>
                      <input
                        type="number"
                        className="control control-num"
                        style={{ width: "96px" }}
                        min={0}
                        step={0.5}
                        aria-label={tr("Конец зоны исключения RIFE (сек)", "RIFE exclude end (sec)")}
                        value={render.rife.exclude_end_sec}
                        onChange={(e) =>
                          updateRender({
                            rife: {
                              ...render.rife,
                              exclude_end_sec: Math.max(0, Number(e.target.value) || 0),
                            },
                          })
                        }
                      />
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() => {
                          const zones = render.rife.exclude_zones ?? [];
                          const nextStart =
                            zones.length > 0
                              ? zones[zones.length - 1].end_sec + 60
                              : Math.max(1200, render.rife.exclude_end_sec + 60);
                          updateRender({
                            rife: {
                              ...render.rife,
                              exclude_zones: [
                                ...zones,
                                { start_sec: nextStart, end_sec: nextStart + 90 },
                              ],
                            },
                          });
                        }}
                      >
                        {tr("+ Добавить зону", "+ Add zone")}
                      </button>
                      {(activeMedia?.chapters_list?.length ?? 0) > 0 &&
                        !activeIsImage &&
                        activeMedia!.chapters_list!.map((ch) => (
                          <button
                            key={ch.index}
                            type="button"
                            className="seg-btn seg-btn-sm"
                            onClick={() => {
                              const s0 = Math.round(ch.start_sec * 10) / 10;
                              const s1 = Math.round(ch.end_sec * 10) / 10;
                              if (render.rife.exclude_end_sec <= render.rife.exclude_start_sec + 0.5) {
                                updateRender({
                                  rife: {
                                    ...render.rife,
                                    exclude_enabled: true,
                                    exclude_start_sec: s0,
                                    exclude_end_sec: s1,
                                  },
                                });
                              } else {
                                updateRender({
                                  rife: {
                                    ...render.rife,
                                    exclude_enabled: true,
                                    exclude_zones: [
                                      ...(render.rife.exclude_zones ?? []),
                                      { start_sec: s0, end_sec: s1 },
                                    ],
                                  },
                                });
                              }
                            }}
                          >
                            {ch.role ? `[${ch.role}] ` : ""}
                            {ch.title || `#${ch.index + 1}`} ({formatTimecodeInput(ch.start_sec)})
                          </button>
                        ))}
                    </div>

                    {(render.rife.exclude_zones ?? []).map((zn, zIdx) => (
                      <div key={zIdx} className="slider-row" style={{ flexWrap: "wrap" }}>
                        <span className="field-hint">
                          {tr(`Зона #${zIdx + 2} от (сек):`, `Zone #${zIdx + 2} start (s):`)}
                        </span>
                        <input
                          type="number"
                          className="control control-num"
                          style={{ width: "96px" }}
                          min={0}
                          step={0.5}
                          value={zn.start_sec}
                          onChange={(e) => {
                            const next = render.rife.exclude_zones.map((x, i) =>
                              i === zIdx ? { ...x, start_sec: Math.max(0, Number(e.target.value) || 0) } : x,
                            );
                            updateRender({ rife: { ...render.rife, exclude_zones: next } });
                          }}
                        />
                        <span className="field-hint">{tr("до (сек):", "end (s):")}</span>
                        <input
                          type="number"
                          className="control control-num"
                          style={{ width: "96px" }}
                          min={0}
                          step={0.5}
                          value={zn.end_sec}
                          onChange={(e) => {
                            const next = render.rife.exclude_zones.map((x, i) =>
                              i === zIdx ? { ...x, end_sec: Math.max(0, Number(e.target.value) || 0) } : x,
                            );
                            updateRender({ rife: { ...render.rife, exclude_zones: next } });
                          }}
                        />
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          onClick={() =>
                            updateRender({
                              rife: {
                                ...render.rife,
                                exclude_zones: render.rife.exclude_zones.filter((_, i) => i !== zIdx),
                              },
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
          </div>
        )}

        {activeVideo?.vfr && render.rife.enabled && (
          <div className="notice notice-warn">
            <span>
              {tr(
                "Источник имеет переменную частоту кадров (VFR). При выключенной интерполяции метки времени VFR сохраняются точно; с включённой интерполяцией паузы на статичных планах могут измениться.",
                "Variable frame rate (VFR) source detected. Disabling interpolation preserves exact VFR timestamps; enabling interpolation may alter timing on static holds.",
              )}
            </span>
          </div>
        )}

        {/* Temporal Fix & Deinterlace */}
        <div className="ledger-row field-grid">
          <div className="field">
            <div className="field-head">
              <label className="check-row">
                <input
                  type="checkbox" role="switch" className="switch-control"
                  checked={render.temporal.enabled}
                  onChange={(e) =>
                    updateRender({ temporal: { ...render.temporal, enabled: e.target.checked } })
                  }
                />
                <span>
                  {tr("Подавление мерцания (Temporal Fix)", "Flicker & grain stabilization (Temporal Fix)")}
                </span>
              </label>
            </div>
            {render.temporal.enabled ? (
              <>
                <div className="select-wrap">
                  <GlassSelect
                    aria-label={tr("Модель Temporal Fix", "Temporal Fix model")}
                    value={render.temporal.model}
                    onValueChange={(value) => updateRender({ temporal: { ...render.temporal, model: value } })}
                  >
                    {temporalModels.map((tm) => (
                      <option key={tm.id} value={tm.id}>
                        {tm.name} ({tm.file}.onnx)
                      </option>
                    ))}
                  </GlassSelect>
                </div>
                <span className="field-hint">
                  {temporalModels.find((t) => t.id === render.temporal.model)?.note}
                </span>
              </>
            ) : (
              <span className="field-hint">
                {tr(
                  "Стабилизирует шум зерна и дрожание линий между соседними кадрами на старых источниках.",
                  "Stabilizes film grain and line shimmer across adjacent frames on older sources.",
                )}
              </span>
            )}
          </div>

          <div className="field">
            <label htmlFor="deint-select" className="field-label">
              {tr("Деинтерлейсинг и телесин", "Deinterlacing & inverse telecine")}
            </label>
            <div className="select-wrap">
              <GlassSelect
                id="deint-select"
                value={render.deinterlace}
                onValueChange={(value) => updateRender({ deinterlace: value as "off" | "ivtc" | "bwdif" })}
              >
                <option value="off">
                  {tr("Выключен (прогрессивное видео)", "Off (progressive video)")}
                </option>
                <option value="ivtc">
                  {tr("IVTC: обратный телесин (DVD 29,97 в 23,976)", "IVTC: inverse telecine (DVD 29.97 to 23.976)")}
                </option>
                <option value="bwdif">
                  {tr("BWDIF: деинтерлейсинг чересстрочного ТВ-видео", "BWDIF: broadcast deinterlacing")}
                </option>
              </GlassSelect>
            </div>
            <span className="field-hint">
              {activeVideo?.interlaced
                ? tr(
                    "Внимание: обнаружена чересстрочная развёртка, рекомендуется включить BWDIF или IVTC.",
                    "Interlaced scan detected: enabling BWDIF or IVTC is recommended.",
                  )
                : tr(
                    "Включайте только для чересстрочных DVD или телезаписей.",
                    "Enable only for interlaced DVD or broadcast captures.",
                  )}
            </span>
          </div>
        </div>
      </div>
    </section>
  );
}
