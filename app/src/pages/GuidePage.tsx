import { StudioIcon } from "../components/StudioIcon";
import { useI18n } from "../i18n";
import { formatBytes } from "../lib/format";
import { useStudioStore } from "../stores/studioStore";

export function GuidePage() {
  const { isEn, tr } = useI18n();
  const models = useStudioStore((s) => s.models);
  const setTab = useStudioStore((s) => s.setTab);
  return (
    <div className="studio-page guide-page">
      <header className="page-heading">
        <div>
          <h1>{tr("Модели и обработка", "Models and processing")}</h1>
          <p>{tr("Краткий справочник по апскейлу и плавности движения.", "A quick reference for upscaling and smoother motion.")}</p>
        </div>
        <button type="button" className="btn btn-secondary" onClick={() => setTab("render")}>{tr("К рендеру", "Back to render")}</button>
      </header>
      <div className="guide-grid">
        <section className="guide-basics" aria-labelledby="guide-basics">
          <h2 id="guide-basics">{tr("С чего начать", "Where to start")}</h2>
          <dl>
            <dt>{tr("Несколько серий","Multiple episodes")}</dt>
            <dd>{tr("В режиме Light открой папку. Нажми миниатюру для просмотра, а галочками отметь файлы для очереди. Shift + щелчок по галочке выделяет диапазон.", "Open a folder in Light mode. Click a thumbnail to preview it and tick the files to queue. Shift-click a checkbox to select a range.")}</dd>
            <dt>{tr("Проверка перед запуском","Before rendering")}</dt>
            <dd>{tr("В «Кадрах» выбери момент и нажми «Сравнить». В сводке проверь имена выходных файлов и предупреждения для выбранных серий.", "Pick a frame and choose Compare. Check the output names and any warnings for the selected episodes in Summary.")}</dd>
            <dt>{tr("Авто по разрешению", "Auto by resolution")}</dt>
            <dd>{tr("Студия подберёт модель по размеру исходного кадра. ×2 удваивает ширину и высоту.", "Studio picks a model by input resolution. 2× doubles width and height.")}</dd>
            <dt>{tr("Интерполяция", "Interpolation")}</dt>
            <dd>{tr("RIFE добавляет промежуточные кадры. Если нужен исходный ритм, включи «Сохранить ритм анимации».", "RIFE adds in-between frames. Enable Preserve animation timing to keep the original rhythm.")}</dd>
          </dl>
          <button type="button" className="btn btn-secondary" onClick={() => setTab("components")}>
            <StudioIcon name="components" />{tr("Открыть компоненты", "Open components")}
          </button>
        </section>
        <section className="guide-models" aria-labelledby="guide-models">
          <h2 id="guide-models">{tr("Модели в студии", "Models in Studio")}</h2>
          {models.map((model) => (
            <details className="guide-model" key={model.id}>
              <summary>
                <strong>{model.name}</strong>
                <span className="guide-model-scale">{model.scale > 0 ? `×${model.scale}` : ""}</span>
                <span className={model.installed ? "tag tag-ok" : "tag"}>{model.installed ? tr("Установлена", "Installed") : tr("Нет на диске", "Not installed")}</span>
                <StudioIcon className="disclosure-arrow" name="chevron" />
              </summary>
              <div>
                <p>{model.note || tr("Описание не указано.", "No description provided.")}</p>
                <span className="field-hint">
                  {model.target === "sd" ? tr("Для SD-видео", "For SD video") : model.target === "hd" ? tr("Для HD-видео", "For HD video") : null}
                  {model.size_bytes != null ? `  ${formatBytes(model.size_bytes, isEn)}` : ""}
                </span>
              </div>
            </details>
          ))}
        </section>
      </div>
    </div>
  );
}
