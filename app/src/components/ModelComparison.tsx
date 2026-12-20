import { GlassSelect } from "./GlassSelect";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { formatBytes, formatSecs } from "../lib/format";
import { selectInterpolation } from "../lib/interpolation";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { WizardDisclosure } from "./WizardDisclosure";
import type { Job, MediaInfo, RenderSettings, RifeSettings } from "../types";

import {ClipPlayer} from "./ClipPlayer";

export function ModelComparison({ media, sec }: { media: MediaInfo; sec: number }) {
  const { isEn, tr } = useI18n();
  const render = useStudioStore((s) => s.render);
  const models = useStudioStore((s) => s.models);
  const components = useStudioStore((s) => s.components);
  const jobs = useStudioStore((s) => s.queue.jobs);
  const running = useStudioStore((s) => s.queue.running);
  const updateRender = useStudioStore((s) => s.updateRender);
  const [undo,setUndo]=useState<{before:RenderSettings;after:RenderSettings}>();
  function apply(patch:Partial<RenderSettings>) {
    const after={...render,...patch};
    setUndo({before:render,after});
    updateRender(()=>after);
  }
  const [kind, setKind] = useState<"image" | "motion">(render.upscale_enabled ? "image" : "motion");
  const [variant, setVariant] = useState("");
  const [pair, setPair] = useState<{ ids: string[]; a: string; b: string }>();
  const [choicesApplied, setChoicesApplied] = useState<[Partial<RenderSettings>, Partial<RenderSettings>]>();
  const [clips, setClips] = useState<[string, string]>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const firstModel = render.chain[0];
  const baseModel = render.auto_model ? tr("Авто", "Auto") : models.find((m) => m.id === firstModel.model)?.name ?? firstModel.model;
  const engines = [
    { id: "off", name: tr("Исходная частота", "Source frame rate") },
    { id: "rife", name: "RIFE" },
    { id: "vsdrba", name: "VS-DRBA" },
  ].filter((engine) => engine.id === "off" || engine.id === "rife"
    || components.some((component) => component.id === engine.id && component.state === "installed"));
  const baseEngine = render.rife.enabled ? render.rife.engine : "off";
  const choices = kind === "image" ? models.filter((m) => m.kind === "upscale" && m.installed && (render.auto_model || m.id !== firstModel.model)) :
    engines.filter((engine) => engine.id !== baseEngine);
  const nameA = kind === "image" ? (render.upscale_enabled ? baseModel : tr("Без апскейла", "No upscale")) :
    engines.find((engine) => engine.id === baseEngine)?.name ?? baseEngine;
  const selected = choices.find((m) => m.id === variant);
  const canCompareOrder = render.upscale_enabled && engines.some((engine) => engine.id === "rife");
  const jobA = jobs.find((job) => job.id === pair?.ids[0]);
  const jobB = jobs.find((job) => job.id === pair?.ids[1]);
  const donePair = jobA?.status === "done" && jobB?.status === "done" ? pair : undefined;

  useEffect(() => {
    if (!donePair) return;
    let active = true;
    void Promise.all(donePair.ids.map((jobId) => invoke<string>("queue_preview_clip", {
      jobId, sec: 0, durationSec: 3,
    }))).then(([a, b]) => {
      if (active) setClips([a, b]);
    }).catch((error) => { if (active) setError(String(error)); });
    return () => { active = false; };
  }, [donePair]);

  const compare = async (order = false) => {
    if (busy || (order ? !canCompareOrder : !selected)) return;
    setBusy(true);
    setError(undefined);
    try {
      const rife = selectInterpolation(render.rife, "rife");
      const patchA: Partial<RenderSettings> = order ? { rife: { ...rife, before_upscale: true } }
        : kind === "image" ? { upscale_enabled: render.upscale_enabled, auto_model: render.auto_model, chain: render.chain }
        : { rife: render.rife };
      const patchB: Partial<RenderSettings> = order ? { rife: { ...rife, before_upscale: false } }
        : kind === "image" ? {
        upscale_enabled: true, auto_model: false,
        chain: [{ ...firstModel, model: selected!.id }, ...render.chain.slice(1)],
      } : {
        rife: selectInterpolation(render.rife, selected!.id as "off" | RifeSettings["engine"]),
      };
      const ids = await invoke<string[]>("enqueue_model_comparison", {
        media, first: { ...render, ...patchA }, second: { ...render, ...patchB }, sec,
      });
      setPair({
        ids,
        a: order ? tr("RIFE до апскейла", "RIFE before upscale") : nameA,
        b: order ? tr("RIFE после апскейла", "RIFE after upscale") : selected!.name,
      });
      setChoicesApplied([patchA, patchB]);
      setClips(undefined);
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  };

  const status = (job: Job | undefined) => {
    if (!job || job.status === "queued") return tr("В очереди", "Queued");
    if (job.status === "failed" || job.status === "cancelled") return job.error || tr("Рендер остановлен", "Render stopped");
    const elapsed = job.progress?.elapsed_secs ?? (job.started_at && job.finished_at
      ? (Date.parse(job.finished_at) - Date.parse(job.started_at)) / 1000 : 0);
    const timing = formatSecs(Number.isFinite(elapsed) ? elapsed : 0, isEn);
    const vram = job.peak_vram_bytes == null ? "" : ` · ${tr("VRAM, пик", "Peak VRAM")} ${formatBytes(job.peak_vram_bytes, isEn)}`;
    return job.status === "running" ? `${tr("Рендер", "Rendering")} · ${timing}` : timing + vram;
  };

  return (
    <WizardDisclosure title={tr("Сравнить варианты на трёх секундах видео", "Compare a 3-second clip")}>
      <div className="field-grid">
        <div className="field">
          <span className="field-label">A · {nameA}</span>
          <div className="seg-row">
            <button type="button" className="seg-btn" data-active={kind === "image"} aria-pressed={kind === "image"}
              onClick={() => { setKind("image"); setVariant(""); }}>{tr("Апскейл", "Upscale")}</button>
            <button type="button" className="seg-btn" data-active={kind === "motion"} aria-pressed={kind === "motion"}
              onClick={() => { setKind("motion"); setVariant(""); }}>{tr("Интерполяция", "Interpolation")}</button>
          </div>
        </div>
        <div className="field">
          <label className="field-label" htmlFor="ab-variant">{tr("Вариант B", "Variant B")}</label>
          <div className="select-wrap">
            <GlassSelect id="ab-variant" value={variant} onValueChange={(value) => setVariant(value)}>
              <option value="">{tr("Выбрать модель", "Choose model")}</option>
              {choices.map((m) => <option key={m.id} value={m.id}>{m.name}</option>)}
            </GlassSelect>
          </div>
        </div>
      </div>
      <div className="seg-row">
        <button type="button" className="btn btn-secondary" disabled={!selected || busy || running || !isTauriEnv()}
          onClick={() => void compare()}>{tr("Запустить сравнение", "Render comparison")}</button>
        <button type="button" className="btn btn-secondary" disabled={!canCompareOrder || busy || running || !isTauriEnv()}
          onClick={() => void compare(true)}>{tr("RIFE до и после апскейла", "Compare RIFE order")}</button>
        {running && <span className="field-hint">{tr("Очередь выполняется", "Queue is running")}</span>}
      </div>
      {error && <p className="notice notice-error" role="alert">{error}</p>}
      {pair && <div className="comparison-screens comparison-stats" aria-live="polite">
        <div><strong>A · {pair.a}</strong><span>{status(jobA)}</span>
          {donePair && choicesApplied && <button type="button" className="btn btn-secondary btn-sm" onClick={() => apply(choicesApplied[0])}>{tr("Применить A", "Apply A")}</button>}
        </div>
        <div><strong>B · {pair.b}</strong><span>{status(jobB)}</span>
          {donePair && choicesApplied && <button type="button" className="btn btn-secondary btn-sm" onClick={() => apply(choicesApplied[1])}>{tr("Применить B", "Apply B")}</button>}
        </div>
      </div>}
      {donePair && !clips && !error && <span className="field-hint">{tr("Подготовка видео…", "Preparing clips…")}</span>}
      {undo?.after===render && <button type="button" className="btn btn-ghost" onClick={()=>{updateRender(()=>undo.before);setUndo(undefined);}}>{tr("Отменить выбор","Undo selection")}</button>}
      {clips && <ClipPlayer urls={clips} labels={[pair?.a||"A",pair?.b||"B"]} fps={jobA?.verified_output?.fps||24} />}
    </WizardDisclosure>
  );
}
