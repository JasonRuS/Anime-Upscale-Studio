import {PanelDeck} from "./PanelDeck";
import { GlassSelect } from "./GlassSelect";
import { StudioIcon } from "./StudioIcon";
import { LensTransition, modelOptic } from "./Optics";
import { useI18n } from "../i18n";
import { formatFps } from "../lib/format";
import { selectInterpolation } from "../lib/interpolation";
import { useRenderResult } from "../lib/renderResult";
import { DEFAULT_RENDER, useStudioStore } from "../stores/studioStore";
import { FramesSection } from "./FramesSection";
import { ModelSection } from "./ModelSection";
import { WizardDisclosure } from "./WizardDisclosure";
import type { RenderSettings, RifeSettings } from "../types";

let previousScale: { applied: RenderSettings["chain"]; settings: Pick<RenderSettings, "chain" | "auto_model" | "upscale_enabled" | "final_size"> } | undefined;

export function WizardImage() {
  const { isEn, tr } = useI18n();
  const render = useStudioStore((s) => s.render);
  const media = useStudioStore((s) => s.media);
  const activeMedia = useStudioStore((s) => s.media[s.selectedIdx]);
  const models = useStudioStore((s) => s.models);
  const vsdrbaInstalled = useStudioStore((s) => s.vsdrbaInstalled);
  const updateRender = useStudioStore((s) => s.updateRender);
  const setTab = useStudioStore((s) => s.setTab);
  const { activePlan, chain, width, height, planning, fpsNum, fpsDen, skipsRife } = useRenderResult();

  const firstModel = render.chain[0];
  const selectedModel = models.find((m) => m.id === firstModel.model);
  const firstModelScale = render.auto_model ? 2 : models.find((m) => m.id === firstModel.model)?.scale;
  const simple2x = render.chain.length === 1 && firstModel.resize_mode === "percent" &&
    firstModel.resize_pct === 100 && firstModelScale === 2;
  const is2x = render.final_size.mode === "model" && render.upscale_enabled && simple2x;
  const customSize = render.final_size.mode === "height" || render.final_size.mode === "percent";
  const isCustom = render.upscale_enabled && customSize;
  const includesImages = media.some((m) => m.is_image || m.is_cbz);
  const imagesOnly = media.length > 0 && media.every((m) => m.is_image || m.is_cbz);
  const sourceHeight = activeMedia?.video?.height;
  const sourcePresets = [
    { id: "hd-sharp-performance", input: "1080p", scale: 2, preferred: sourceHeight != null && sourceHeight >= 720 },
    { id: "realesrgan-anime-6b", input: "540p", scale: 4, preferred: sourceHeight != null && sourceHeight < 720 },
  ];

  const doubleSize = () => {
    if (is2x) return;
    const { chain, auto_model, upscale_enabled, final_size } = render;
    if (simple2x) {
      updateRender({ upscale_enabled: true, final_size: { mode: "model" } });
      return;
    }
    const applied = structuredClone(DEFAULT_RENDER.chain);
    previousScale = { applied, settings: { chain, auto_model, upscale_enabled, final_size } };
    updateRender({ chain: applied, auto_model: true, upscale_enabled: true, final_size: { mode: "model" } });
  };
  const undoScale = is2x && render.auto_model && previousScale?.applied === render.chain ? previousScale : undefined;

  const setSmooth = (enabled: boolean) => {
    const rife = render.rife;
    const unavailable = rife.engine === "vsdrba" && !vsdrbaInstalled;
    updateRender({
      rife: enabled && unavailable
        ? { ...rife, enabled, engine: "rife", model: DEFAULT_RENDER.rife.model }
        : { ...rife, enabled },
    });
  };

  return (
    <>
      <PanelDeck name="image" columns labels={[tr("Размер","Size"),tr("Движение","Motion")]}>
      <section className="panel wizard-image-panel" aria-labelledby="wizard-size-title">
        <div className="panel-body">
          <div className="wizard-card-title">
            <h3 id="wizard-size-title">{tr("Размер кадра", "Frame size")}</h3>
          </div>
          <div className="field wizard-source-presets">
            <span className="field-label">{tr("Пресеты под исходник", "Source presets")}</span>
            <div className="seg-row">
              {sourcePresets.map((preset) => {
                const model = models.find((item) => item.id === preset.id);
                const selected = render.upscale_enabled && !render.auto_model && render.chain.length === 1 &&
                  firstModel.model === preset.id && firstModel.resize_mode === "percent" && firstModel.resize_pct === 100 &&
                  render.final_size.mode === "height" && render.final_size.height === 2160;
                return <button key={preset.id} type="button" className="seg-btn"
                  aria-pressed={selected} data-active={selected} disabled={!model?.installed}
                  title={model?.installed ? model.name : tr("Установите модель во вкладке «Компоненты».", "Install this model in Components.")}
                  onClick={() => updateRender({
                    auto_model: false, upscale_enabled: true,
                    chain: [{ model: preset.id, resize_mode: "percent", resize_pct: 100, resize_height: 0 }],
                    final_size: { mode: "height", height: 2160 },
                  })}>
                  {preset.input} → 4K · ×{preset.scale}
                  {preset.preferred && model?.installed && <span className="wizard-preset-recommend"> {tr("Подходит", "Recommended")}</span>}
                </button>;
              })}
            </div>
          </div>
          {undoScale && (
            <div className="notice notice-gold" role="status">
              <span>{tr("Для ×2 включена автоматическая модель.", "The 2× option enabled the automatic model.")}</span>
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => {
                previousScale = undefined;
                updateRender(undoScale.settings);
              }}>{tr("Вернуть цепочку", "Restore model chain")}</button>
            </div>
          )}
          <div className="wizard-choices wizard-size-choices">
            <button type="button" className="wizard-choice" aria-pressed={!render.upscale_enabled}
              disabled={includesImages}
              title={includesImages ? tr("Для изображений и манги нужна модель.", "Images and manga require a model.") : undefined}
              onClick={() => updateRender({ upscale_enabled: false, final_size: { mode: "source" } })}>
              <strong>{tr("Без апскейла", "No upscale")}</strong>
              <small>{tr("Обработка кадров в исходном размере", "Frame processing at source size")}</small>
            </button>
            <button type="button" className="wizard-choice" aria-pressed={is2x} onClick={doubleSize}>
              <i className="size-diagram" data-scale="double" aria-hidden="true" />
              <strong>{tr("Увеличить в 2 раза", "Double the size")}</strong>
              <small>{tr("Ширина и высота ×2", "Double the width and height")}</small>
            </button>
            <button type="button" className="wizard-choice"
              aria-pressed={render.upscale_enabled && render.final_size.mode === "source"}
              onClick={() => updateRender({ upscale_enabled: true, final_size: { mode: "source" } })}>
              <i className="size-diagram" data-scale="same" aria-hidden="true" />
              <strong>{tr("Как в исходнике", "Match source")}</strong>
              <small>{tr("С моделью, итоговый размер 1×", "Use a model and return to 1×")}</small>
            </button>
            <button type="button" className="wizard-choice" aria-pressed={isCustom}
              onClick={() => !isCustom && updateRender({
                upscale_enabled: true,
                final_size: customSize ? render.final_size : { mode: "height", height: 1080 },
              })}>
              <i className="size-diagram" data-scale="custom" aria-hidden="true" />
              <strong>{tr("Свой размер", "Custom size")}</strong>
              <small>{tr("Задать высоту кадра", "Set the frame height")}</small>
            </button>
          </div>
          {render.upscale_enabled && !simple2x && (
            <button type="button" className="wizard-choice"
              aria-pressed={render.final_size.mode === "model"}
              onClick={() => updateRender({ final_size: { mode: "model" } })}>
              <strong>{tr("Размер по модели", "Model output size")}</strong>
              <small>{tr("Использовать выходной размер цепочки", "Use the model chain's output size")}</small>
            </button>
          )}
          {isCustom && (
            <div className="wizard-heights" aria-label={tr("Высота выходного кадра", "Output frame height")}>
              <div className="seg-row">
                {[720, 1080, 1440, 2160].map((h) => (
                  <button type="button" key={h} className="seg-btn"
                    aria-pressed={render.final_size.mode === "height" && render.final_size.height === h}
                    data-active={render.final_size.mode === "height" && render.final_size.height === h}
                    onClick={() => updateRender({ final_size: { mode: "height", height: h } })}>{h}p</button>
                ))}
              </div>
              <span className="field-hint">{tr("Точная высота и проценты доступны в настройках моделей ниже.", "Exact height and percentages are available in the model settings below.")}</span>
            </div>
          )}
          {render.upscale_enabled && (
            <div className="field">
              <div className="field-head">
                <label className="field-label" htmlFor="quick-upscale-model">{tr("Модель апскейла", "Upscale model")}</label>
                <button type="button" className="text-button" onClick={() => setTab("guide")}>{tr("Как выбрать", "How to choose")}</button>
              </div>
              <div className="optic-model-card">
                <LensTransition optic={render.auto_model ? "balanced" : modelOptic(selectedModel?.name ?? firstModel.model)} />
              <div className="select-wrap">
                <GlassSelect id="quick-upscale-model" value={render.auto_model ? "auto" : firstModel.model}
                  onValueChange={(value) => {
                    const model = value;
                    updateRender({ auto_model: model === "auto", chain: model === "auto"
                      ? render.chain
                      : [{ ...firstModel, model }, ...render.chain.slice(1)] });
                  }}>
                  <option value="auto" data-optic="balanced">{tr("Авто по разрешению", "Auto by resolution")}</option>
                  {models.filter((m) => m.kind === "upscale")
                    .sort((a, b) => Number(b.installed) - Number(a.installed)).map((m) => (
                    <option key={m.id} value={m.id} disabled={!m.installed} data-optic={modelOptic(m.name)}
                      data-meta={`×${m.scale}  ${m.installed ? tr("Установлена", "Installed") : tr("Нет на диске", "Not installed")}`}>{m.name}</option>
                  ))}
                </GlassSelect>
              </div>
              </div>
              {render.chain.length > 1 && <span className="field-hint">
                {tr("Выбор меняет первую модель цепочки.", "This changes the first model in the chain.")}
              </span>}
            </div>
          )}
          <div className="wizard-resolution">
            <div>
              <span>{tr("Исходный кадр", "Input frame")}</span>
              <strong className="num">{activeMedia ? `${width}×${height}` : "—"}</strong>
            </div>
            <span className="wizard-arrow" aria-hidden="true">→</span>
            <div>
              <span>{planning ? tr("Предварительный расчёт", "Calculating") : tr("На выходе", "Output frame")}</span>
              <strong className="num">{activeMedia ? `${!activePlan || chain.approximate ? "≈" : ""}${chain.final_w}×${chain.final_h}` : "—"}</strong>
            </div>
          </div>
          <p className="wizard-inline-hint">
            {!render.upscale_enabled
              ? tr("Плавность движения можно настроить отдельно.", "Set motion smoothness separately.")
              : render.final_size.mode === "source"
              ? tr("Размер кадра сохраняется, а выбранные модели и фильтры продолжают работать.", "The frame size stays the same and selected models and filters still run.")
              : is2x
                ? tr("Обрезка и обработка исходника учитываются перед увеличением.", "Cropping and source processing are applied before upscaling.")
                : !simple2x
                  ? tr("Выбор ×2 заменит текущую цепочку одной автоматически выбранной моделью.", "Choosing 2× replaces the current chain with one automatically selected model.")
                  : tr("Ширина подбирается по пропорциям кадра.", "The width is calculated from the frame’s aspect ratio.")}
          </p>
        </div>
      </section>

      {!imagesOnly && (
        <section className="panel wizard-image-panel" aria-labelledby="wizard-motion-title">
          <div className="panel-body">
            <div className="wizard-card-title">
              <h3 id="wizard-motion-title" className="wizard-motion-title" data-enabled={render.rife.enabled}>
                <StudioIcon name="interpolation" />
                {tr("Плавность движения", "Motion smoothness")}
              </h3>
              {activeMedia && fpsNum > 0 && fpsDen > 0 && (
                <span className="tag tag-gold num">{formatFps(fpsNum, fpsDen, false, isEn)}</span>
              )}
            </div>
            <label className="check-row motion-switch">
              <input type="checkbox" role="switch" className="switch-control" checked={render.rife.enabled}
                onChange={(event) => setSmooth(event.target.checked)} />
              <span>{tr("Добавить промежуточные кадры", "Create intermediate frames")}</span>
            </label>
            {render.rife.enabled && (
              <>
              <div className="field-grid wizard-motion-fields">
                <div className="field">
                  <label className="field-label" htmlFor="quick-motion-model">{tr("Движок интерполяции", "Interpolation engine")}</label>
                  <div className="select-wrap">
                    <GlassSelect id="quick-motion-model" value={render.rife.engine}
                      onValueChange={(value) => updateRender({ rife: selectInterpolation(render.rife, value as RifeSettings["engine"]) })}>
                      <option value="rife">RIFE</option>
                      <option value="vsdrba" disabled={!vsdrbaInstalled}>VS-DRBA</option>
                    </GlassSelect>
                  </div>
                </div>
                <div className="field">
                  <span className="field-label">{tr("Множитель кадров", "Frame multiplier")}</span>
                  <div className="seg-row">
                    {[[2, 1, "×2"], [5, 2, isEn ? "×2.5" : "×2,5"], [3, 1, "×3"]].map(([n, d, label]) => {
                      const selected = render.rife.factor * Number(d) === Number(n) * render.rife.factor_den;
                      return <button key={label} type="button" className="seg-btn" data-active={selected} aria-pressed={selected}
                        onClick={() => updateRender({ rife: { ...render.rife, factor: Number(n), factor_den: Number(d) } })}>{label}</button>;
                    })}
                  </div>
                </div>
              </div>
              <div className="field">
                <label className="check-row">
                  <input type="checkbox" role="switch" className="switch-control" checked={render.rife.preserve_rhythm}
                    onChange={(e) => updateRender({ rife: { ...render.rife, preserve_rhythm: e.target.checked } })} />
                  <span>{tr("Сохранить ритм анимации", "Preserve animation timing")}</span>
                </label>
                <span className="field-hint">
                  {tr("Сохраняет склейки и старается оставить паузы, когда весь кадр замирает.", "Preserves cuts and helps keep holds when the whole frame stays still.")}
                </span>
              </div>
              </>
            )}
            {skipsRife && <p className="wizard-inline-hint">
              {tr("У выбранного видео уже высокая частота кадров. Автопропуск интерполяции можно отключить ниже.", "The selected video already has a high frame rate. You can turn off automatic skipping below.")}
            </p>}
          </div>
        </section>
      )}

      </PanelDeck>
      <div className="wizard-advanced">
        <h3>{tr("Расширенные настройки", "Advanced settings")}</h3>
        <PanelDeck name="advanced" labels={[tr("Модели","Models"),tr("Кадры","Frames")]}>
        {render.upscale_enabled && <WizardDisclosure title={tr("Модели и масштабирование", "Models and scaling")}
          hint={tr("Цепочка моделей, ONNX, точный размер кадра", "Model chain, ONNX, exact frame size")}>
          <ModelSection />
        </WizardDisclosure>}
        <WizardDisclosure title={tr("Интерполяция и обработка кадров", "Interpolation and frame processing")}
          hint={tr("RIFE, VS-DRBA, Temporal Fix и деинтерлейс", "RIFE, VS-DRBA, Temporal Fix, and deinterlacing")}>
          <FramesSection />
        </WizardDisclosure>
        </PanelDeck>
      </div>
    </>
  );
}
