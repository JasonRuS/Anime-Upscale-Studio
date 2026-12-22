import { resumeLabel } from "../lib/resume";
import { useMemo, useState, useLayoutEffect, useRef, useEffect } from "react";
import {invoke} from "@tauri-apps/api/core";
import type {FilePlanView} from "../types";
import { GlassDialog } from "./GlassDialog";
import { PathLabel } from "./PathLabel";
import { ExportTracks } from "./ExportTracks";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { useRenderResult } from "../lib/renderResult";
import { WizardDisclosure } from "./WizardDisclosure";
import type { PlanIssue, PlanTarget } from "../types";
import {
  computeTargetVideoKbpsLocal,
  effectiveDurationMsLocal,
  formatDurationMs,
  formatFps,
  formatRifeFactor,
  formatBytes,
  formatSecs,
  reduceFraction,
} from "../lib/format";

function heldModeText(mode: string, en: boolean): string {
  switch (mode) {
    case "upscale":
      return en ? "Active (static boost)" : "Включён (ускорение статики)";
    case "rife":
      return en ? "Active in RIFE" : "Включён в RIFE";
    case "off_temporal":
      return en ? "Disabled (Temporal Fix)" : "Отключён (Temporal Fix)";
    case "off_rife":
      return en ? "Off (RIFE interpolation)" : "Выключен (интерполяция RIFE)";
    case "off_vsdrba":
      return en ? "Handled by external interpolation" : "Зависит от внешней интерполяции";
    case "off_no_upscale":
      return en ? "Off (no upscale)" : "Выключен (без апскейла)";
    default:
      return en ? "Off" : "Выключен";
  }
}

export function SummaryPanel({ step, onEdit, onIssue, graphite=false }: {
  graphite?: boolean;
  step: number;
  onEdit: (step: number) => void;
  onIssue: (target: PlanTarget, input?: string) => void;
}) {
  const { isEn, tr } = useI18n();
  const all = useStudioStore((s) => s.media);
  const excluded = useStudioStore(s=>s.excluded);
  const setExcluded = useStudioStore(s=>s.setExcluded);
  const media = useMemo(()=>excluded.size ? all.filter(m=>!excluded.has(m.path)) : all,[all,excluded]);
  const selected = useStudioStore(s=>s.media[s.selectedIdx]);
  const selectedIdx = Math.max(0,media.indexOf(selected));
  const render = useStudioStore((s) => s.render);
  const fullPlans = useStudioStore((s) => s.plans);
  const pending = useStudioStore(s=>s.planning);
  const [expanded,setExpanded]=useState(false);
  // Output reservations, free space and signatures depend on the exact ordered batch.
  const subset=useMemo(()=>media!==all && media.length && isTauriEnv() && !pending
    ? {render,media,fullPlans} : null,[media,all,render,fullPlans,pending]);
  const [result,setResult]=useState<{request:typeof subset;plans:FilePlanView[];error?:string}>();
  useEffect(()=>{
    if(!subset)return;
    let active=true;
    const timer=setTimeout(()=>{
      void invoke<FilePlanView[]>("plan_render",{render:subset.render,media:subset.media})
        .then(plans=>{if(active)setResult({request:subset,plans})})
        .catch(e=>{if(active)setResult({request:subset,plans:[],error:String(e)})});
    },120);
    return ()=>{active=false;clearTimeout(timer)};
  },[subset]);
  const plans = media===all ? fullPlans : subset && result?.request===subset ? result.plans : [];
  const models = useStudioStore((s) => s.models);
  const rifeModels = useStudioStore((s) => s.rifeModels);
  const settings = useStudioStore((s) => s.settings);
  const gpus = useStudioStore(s=>s.hardware.gpus);
  const analytics = useStudioStore((s) => s.analytics);
  const enqueueError = useStudioStore((s) => s.enqueueError);
  const skippedNotice = useStudioStore((s) => s.skippedNotice);
  const clearSkippedNotice = useStudioStore((s) => s.clearSkippedNotice);
  const enqueueCustom = useStudioStore((s) => s.enqueueCustom);
  const approval = useStudioStore((s) => s.trackApproval);
  const resolveTrackApproval = useStudioStore((s) => s.resolveTrackApproval);
  const replan = useStudioStore((s) => s.replan);
  const setTab = useStudioStore((s) => s.setTab);
  const probing = useStudioStore((s) => s.probing);

  const [queuedFlash, setQueuedFlash] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const review = step === 2;
  const openSettingsPage = useStudioStore((s) => s.openSettingsPage);

  const activeMedia = media[selectedIdx] ?? null;
  const { color_profile: colorProfile, lut_path: lutPath } = render.mastering;
  const usesLut = colorProfile === "custom_cube" ? lutPath.trim().length > 0 : colorProfile !== "off";
  const { activePlan, chain: chainCalc, width: srcW, height: srcH, planning, fpsNum, fpsDen, skipsRife } = useRenderResult(media===all?undefined:{
    media:media[selectedIdx],plan:plans[selectedIdx],planning:pending||Boolean(subset&&result?.request!==subset)
  });
  const incompletePlan = isTauriEnv() && media.length > 0 &&
    (plans.length !== media.length || plans.some((p, index) => p.input !== media[index]?.path));

  const issues = useMemo(() => {
    const groups = new Map<string, PlanIssue & { files: Array<{ name: string; input: string }> }>();
    const checkedPlans = planning ? (activePlan ? [activePlan] : []) : plans;
    for (const file of checkedPlans) {
      for (const issue of file.plan.issues) {
        const key = `${issue.blocking}:${issue.target}:${issue.message}`;
        let group = groups.get(key);
        if (!group) {
          group = { ...issue, files: [] };
          groups.set(key, group);
        }
        group.files.push({ name: file.file_name, input: file.input });
      }
    }
    if (!isTauriEnv() && !render.upscale_enabled && !render.rife.enabled && !render.temporal.enabled) {
      groups.set("empty-pipeline", { target: "models", blocking: true, files: [], message: tr(
        "Включите масштабирование, интерполяцию кадров или Temporal Fix на шаге «Изображение».",
        "Enable upscaling, frame interpolation, or Temporal Fix in the Image step.",
      ) });
    }
    return [...groups.values()].sort((first, second) => Number(second.blocking) - Number(first.blocking));
  }, [plans, planning, activePlan, render.upscale_enabled, render.rife.enabled, render.temporal.enabled, tr]);

  const actionLabels = {
    source: tr("Открыть исходник", "Open source"), trim: tr("Настроить обрезку", "Edit trimming"),
    models: tr("Открыть модели", "Open models"), frames: tr("Настроить кадры", "Edit frames"),
    encoder: tr("Выбрать кодер", "Choose encoder"), color: tr("Настроить цвет", "Edit color"),
    container: tr("Выбрать контейнер", "Choose container"), quality: tr("Настроить качество", "Edit quality"),
    destination: tr("Выбрать папку", "Choose folder"), components: tr("Открыть компоненты", "Open components"),
    backend: tr("Открыть настройки GPU", "Open GPU settings"),
  } satisfies Record<PlanTarget, string>;
  const rail=useRef<HTMLElement>(null);
  useLayoutEffect(()=>{
    const node=rail.current;
    if(!node)return;
    let frame=0;
    const measure=()=>{
      frame=0;
      const top=Math.max(0,Math.ceil(node.getBoundingClientRect().top));
      node.style.setProperty("--rail-top",top+"px");
    };
    const refresh=()=>{if(!frame)frame=requestAnimationFrame(measure)};
    measure();
    const observer=new ResizeObserver(refresh);
    if(node.parentElement)observer.observe(node.parentElement);
    window.addEventListener("scroll",refresh,true);
    window.addEventListener("resize",refresh);
    return ()=>{
      cancelAnimationFrame(frame);
      observer.disconnect();
      window.removeEventListener("scroll",refresh,true);
      window.removeEventListener("resize",refresh);
    };
  },[]);
  const history=useStudioStore(s=>s.queue.jobs);
  const peaks=history.filter(j=>j.status==="done"&&j.peak_vram_bytes&&j.media.video?.width===srcW&&j.media.video?.height===srcH&&
    j.settings.upscale_enabled===render.upscale_enabled&&j.settings.auto_model===render.auto_model&&j.settings.rife.enabled===render.rife.enabled&&
    j.settings.encode.encoder===render.encode.encoder&&JSON.stringify(j.settings.chain)===JSON.stringify(render.chain)).map(j=>j.peak_vram_bytes!);
  const bytesFor=(plan:typeof plans[number])=>{
    if(plan.estimated_bytes!=null)return plan.estimated_bytes;
    const seconds=(plan.planned_duration_ms||0)/1000;
    if(!seconds||render.encode.rate_mode!=="quality")return null;
    const rates=history.filter(j=>j.status==="done"&&!j.preview_clip&&j.output_size&&j.verified_output&&
      j.verified_output.width===plan.plan.chain.final_w&&j.verified_output.height===plan.plan.chain.final_h&&
      Math.abs(j.verified_output.fps-plan.plan.out_fps_num/plan.plan.out_fps_den)<.1&&
      j.settings.encode.encoder===plan.effective_encoder&&j.settings.encode.quality===render.encode.quality&&
      j.settings.encode.rate_mode===render.encode.rate_mode&&j.settings.encode.pix_fmt===render.encode.pix_fmt&&
      j.settings.rife.enabled===plan.effective_rife&&!j.settings.trim_enabled&&(j.media.duration_ms||0)>=15000)
      .map(j=>j.output_size!*1000/j.media.duration_ms!).sort((a,b)=>a-b);
    return rates.length?seconds*rates[Math.floor(rates.length/2)]:null;
  };
  const predicted=activePlan&&!planning?bytesFor(activePlan):null;
  const sizes=plans.map(bytesFor);
  const batchEstimate=!planning&&plans.length>1&&sizes.every(n=>n!=null)?sizes.reduce<number>((s,n)=>s+(n??0),0):null;

  const totalDurationMs = media.reduce(
    (acc, m) => acc + (effectiveDurationMsLocal(render, m) ?? 0),
    0,
  );
  const estTargetKbps =
    activePlan?.plan.est_video_kbps ?? computeTargetVideoKbpsLocal(render, activeMedia);

  const [rnum, rden] = reduceFraction(render.rife.factor || 2, render.rife.factor_den || 1);

  // Feature #47: Personal GPU Speedbook ETA prediction before rendering starts
  const speedbookEta = useMemo(() => {
    if (totalDurationMs <= 0 || !analytics?.speedbook?.length || activeMedia?.is_image) {
      return null;
    }
    // Only use samples from a matching machine, model chain and encoding path.
    if(planning||plans.length!==media.length)return null;
    const gpu=gpus.find(g=>g.id===settings.device||String(g.index)===settings.device)??gpus.find(g=>g.default)??gpus[0];
    let secs=0,min=0,max=0,total=0;
    for(const m of media){
      const entry=plans.find(p=>p.input===m.path);
      if(!entry||!m.video||m.is_image)return null;
      const p=entry.plan;
      const model=render.upscale_enabled?entry.effective_models.join("+"):"1x";
      const sample=analytics.speedbook.find(e=>e.res_label===m.video!.height+"p → "+p.chain.final_h+"p"
        && e.rife_active===(entry.effective_rife??render.rife.enabled) && e.model_label===model && e.encoder===(entry.effective_encoder??render.encode.encoder)
        && e.gpu_name===gpu?.name && e.backend===p.backend_label);
      if(!sample||sample.avg_fps<=0||p.out_fps_den<=0||p.out_fps_num<=0)return null;
      const frames=(entry.planned_duration_ms??effectiveDurationMsLocal(render,m)??0)/1000*p.out_fps_num/p.out_fps_den;
      if(frames<=0)return null;
      total+=frames;secs+=frames/sample.avg_fps;
      min+=frames/(sample.max_fps||sample.avg_fps);max+=frames/(sample.min_fps||sample.avg_fps);
    }
    return {secs,min,max,fps:total/secs};
  },[plans,planning,gpus,settings.device,media,analytics,activeMedia,render,totalDurationMs]);

  const modelNames = (() => {
    if (!render.upscale_enabled) {
      const parts: string[] = [tr("Без апскейла (1×)", "No upscale (1×)")];
      if (render.rife.enabled) {
        if (render.rife.engine === "vsdrba") {
          parts.push(`VS-DRBA (${render.rife.model})`);
        } else {
          const rName = rifeModels.find((rm) => rm.code === render.rife.model)?.name ?? "RIFE";
          parts.push(rName);
        }
      }
      if (render.temporal.enabled) {
        const tName = models.find((m) => m.id === render.temporal.model)?.name ?? "Temporal Fix";
        parts.push(tName);
      }
      return parts.join(" + ");
    }
    return (activePlan?.effective_models ?? render.chain.map((c) => c.model))
      .map((id) => models.find((m) => m.id === id)?.name ?? id)
      .join(" → ");
  })();

  const fpsSummary = activeMedia?.is_image || activeMedia?.is_cbz
    ? tr("Статичный кадр", "Static frame")
    : fpsNum > 0 && fpsDen > 0
      ? formatFps(fpsNum, fpsDen, false, isEn)
        : render.rife.enabled
          ? `${tr("Исходная", "Source")} ${formatRifeFactor(rnum, rden, isEn)}`
        : render.deinterlace === "ivtc"
          ? "IVTC (×4/5)"
          : tr("Как у исходника", "Match source");

  const localHeldMode = render.rife.enabled && render.rife.engine === "rife" && render.rife.preserve_rhythm && !render.temporal.enabled
    ? "rife"
    : !render.reuse_held_frames
    ? "off_user"
    : render.temporal.enabled
      ? "off_temporal"
      : render.rife.enabled
        ? render.rife.engine !== "rife"
          ? "off_vsdrba"
          : render.rife.reuse_held_in_rife
            ? "rife"
            : "off_rife"
        : !render.upscale_enabled
          ? "off_no_upscale"
          : "upscale";

  const heldText = heldModeText(activePlan?.plan.held_frames_mode ?? localHeldMode, isEn);

  const nativeActive =
    activePlan?.plan.native_kernels ??
    (settings.native_kernels && settings.backend !== "directml");

  const fp8Active =
    render.upscale_enabled &&
    (activePlan?.plan.native_fp8 ??
      (nativeActive && settings.native_fp8 && settings.backend !== "vulkan"));

  const backendLabel =
    activePlan?.plan.backend_label ??
    (settings.backend === "auto"
      ? tr("Авто (TensorRT / DirectML)", "Auto (TensorRT / DirectML)")
      : settings.backend === "vulkan"
        ? "Vulkan"
        : settings.backend);

  const handleEnqueue = async (startNow: boolean) => {
    setSubmitting(true);
    setQueuedFlash(false);
    try {
      if (await enqueueCustom(render,media,startNow,false,plans.map(p=>p.signature)) && !startNow) setQueuedFlash(true);
    } finally {
      setSubmitting(false);
    }
  };
  const answerApproval = async (accepted: boolean) => {
    setSubmitting(true);
    try {
      if (await resolveTrackApproval(accepted) && !approval?.startNow) setQueuedFlash(true);
    } finally {
      setSubmitting(false);
    }
  };
  const blocked = media.length === 0 || issues.some((issue) => issue.blocking) || incompletePlan || planning || probing || submitting || Boolean(approval);
  const rejected=new Set(plans.filter(p=>p.plan.issues.some(i=>i.blocking)).map(p=>p.input));
  const showSummary=!graphite||expanded;
  useEffect(()=>{
    if(graphite && (enqueueError||skippedNotice||queuedFlash||(!planning && (incompletePlan||rejected.size))))
      setExpanded(true);
  },[graphite,enqueueError,skippedNotice,queuedFlash,planning,incompletePlan,rejected.size]);
  const upscaleStage = { name: tr("Апскейл", "Upscale"), enabled: render.upscale_enabled };
  const interpolationStage = { name: tr("Интерполяция", "Interpolation"),
    enabled: render.rife.enabled && !skipsRife && !activeMedia?.is_image && !activeMedia?.is_cbz };
  const interpolateFirst = render.rife.engine !== "rife" || render.rife.before_upscale;
  const temporalStages = render.temporal.enabled ? [{ name: "Temporal Fix", enabled: true }] : [];
  const pipeline = [{ name: tr("Источник", "Source"), enabled: true },
    ...(interpolateFirst ? [interpolationStage] : []),
    ...(render.temporal.before_upscale ? temporalStages : []),
    upscaleStage,
    ...(!render.temporal.before_upscale ? temporalStages : []),
    ...(!interpolateFirst ? [interpolationStage] : []),
    { name: tr("Экспорт", "Export"), enabled: true }];

  return (
    <>
    <aside ref={rail} tabIndex={0} hidden={!showSummary}
      className="summary-aside"
      aria-label={tr("Сводка задания и запуск", "Job summary & launch")}
    >
      <div className="panel">
        <div className="panel-head">
          <h2 className="panel-title">{tr("Сводка задания", "Job Summary")}</h2>
          {media.length > 0 ? (
            <span className="tag tag-gold num">
              {media.every((m) => m.is_image)
                ? media.length === 1
                  ? tr("1 изобр.", "1 image")
                  : tr(`${media.length} изобр.`, `${media.length} images`)
                : media.some((m) => m.is_image)
                  ? tr(`${media.length} файл.`, `${media.length} files`)
                  : media.length === 1
                    ? tr("1 видео", "1 video")
                    : tr(`${media.length} видео`, `${media.length} videos`)}
            </span>
          ) : (
            <span className="tag">{tr("Ожидание файла", "Awaiting file")}</span>
          )}
        </div>

        {excluded.size>0 && <div className="panel-body">{tr("Выбрано","Selected")} {media.length} / {all.length}
          <button type="button" className="btn btn-ghost btn-sm" onClick={()=>setExcluded(new Set())}>{tr("Выбрать все","Select all")}</button></div>}
        {!planning && rejected.size>0 && rejected.size<media.length && <div className="panel-body">
          <button type="button" className="btn btn-secondary" onClick={()=>setExcluded(new Set([...excluded,...rejected]))}>
            {tr("Оставить только готовые","Keep ready files only")} · {media.length-rejected.size}
          </button></div>}
        {media.length>1 && <div className="panel-body"><strong>{activeMedia?.file_name}</strong>
          <details><summary>{tr("Файлы на выходе","Output files")} · {plans.length}</summary>
            {plans.map(p=><p key={p.input}>{p.file_name} → {p.output} · {p.plan.chain.final_w}×{p.plan.chain.final_h}</p>)}
          </details></div>}
        <div className="summary-hero summary-output">
          <div>
            <div className="summary-hero-sub">
              {activeMedia
                ? tr("Расчёт кадра", "Output frame")
                : tr("Размер кадра", "Frame size")}
            </div>
            <div className="summary-hero-dim">{activeMedia
              ? `${!activePlan || chainCalc.approximate ? "≈" : ""}${chainCalc.final_w}×${chainCalc.final_h}`
              : "—"}</div>
            {activeMedia && <div className="summary-output-detail">
              <strong className="num">{fpsSummary}</strong>
              {peaks.length>0&&<span className="num" title={tr("Максимум по похожим заданиям, включая другие процессы","Peak across similar jobs, including other processes")}>VRAM ≈ {formatBytes(Math.max(...peaks))}</span>}
              <span className="num">{tr("Вход", "Input")} {srcW}×{srcH}</span>
            </div>}
          </div>
        </div>

        <div className="panel-body">
          {issues.filter((issue) => review || issue.blocking).map((issue) => (
            <div key={`${issue.target}:${issue.blocking}:${issue.message}`} className={`notice ${issue.blocking ? "notice-error" : "notice-warn"} wizard-issue`}>
              <span>{issue.message}</span>
              {media.length > 1 && issue.files.length > 0 && (
                <details>
                  <summary>{tr(`Файлы (${issue.files.length})`, `Files (${issue.files.length})`)}</summary>
                  <ul>
                    {issue.files.map(({ name, input }) => <li key={input}>
                      <button type="button" className="btn btn-ghost btn-sm" title={input} onClick={() => onIssue(issue.target, input)}>{name}</button>
                    </li>)}
                  </ul>
                </details>
              )}
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => onIssue(issue.target, issue.files[0]?.input)}>{actionLabels[issue.target]}</button>
            </div>
          ))}
          {review && activeMedia && <ol className="render-pipeline" aria-label={tr("Этапы обработки", "Processing stages")}>
            {pipeline.filter(stage => stage.enabled).map(({ name }) => <li key={name}>
              {name}
            </li>)}
          </ol>}
          <dl className="summary-dl summary-output-spec">
            <dt>{tr("Кодек и качество", "Codec & quality")}</dt>
            <dd className="gold">
              {activeMedia?.is_image
                ? `${render.image_format.toUpperCase()}${activeMedia.has_alpha ? " + Alpha" : ""}`
                : `${render.encode.encoder}${
                    render.encode.encoder === "ffv1" ||
                    render.encode.encoder === "prores_ks" ||
                    render.encode.encoder === "dnxhd"
                      ? ""
                      : render.encode.rate_mode === "target_size"
                        ? `, ${render.encode.target_size_mb} ${tr("МБ", "MB")} (≈${estTargetKbps} ${tr("кбит/с", "kbps")})`
                        : render.encode.rate_mode === "bitrate"
                          ? `, ${render.encode.bitrate_mbps} ${tr("Мбит/с", "Mbps")}`
                          : `, ${activePlan?.quality_label || "Q"} ${render.encode.quality}`
                  }`}
            </dd>

            <dt>{tr("Контейнер и цвет", "Container & color")}</dt>
            <dd>
              {activeMedia?.is_cbz
                ? `${render.manga_format.toUpperCase()} (${activeMedia.pages_count ?? 0} ${tr("стр.", "p.")})`
                : activeMedia?.is_image
                  ? `${render.image_format.toUpperCase()}${activeMedia.has_alpha ? " (RGBA)" : " (RGB)"}${render.mastering.deband ? ", Deband" : ""}`
                  : `${render.container.toUpperCase()}, ${render.encode.pix_fmt}${render.color_mode === "tonemap_sdr" ? ", HDR→SDR" : ""}${render.mastering.deband ? ", Deband" : ""}${usesLut ? ", LUT" : ""}`}
            </dd>

          </dl>
          {(totalDurationMs > 0 || speedbookEta) && <dl className="summary-dl">
            {totalDurationMs > 0 && (
              <>
                <dt>{tr("Суммарный хронометраж", "Total duration")}</dt>
                <dd className="gold">{formatDurationMs(totalDurationMs, isEn)}</dd>
              </>
            )}

            {speedbookEta && (
              <>
                <dt>{tr("Прогноз времени (Speedbook)", "Predicted ETA (Speedbook)")}</dt>
                <dd className="gold num">
                  {speedbookEta.max-speedbookEta.min>1 ? formatSecs(speedbookEta.min,isEn)+" – "+formatSecs(speedbookEta.max,isEn) : "≈ "+formatSecs(speedbookEta.secs,isEn)}{" "}
                  <span className="summary-estimate-rate">({speedbookEta.fps.toFixed(1)}{" "}{tr("к/с", "fps")})</span>
                </dd>
              </>
            )}
          </dl>}

          {review && activeMedia && !activeMedia.is_image && <dl className="summary-dl">
            <dt>{tr("После сбоя","Recovery")}</dt><dd>{resumeLabel(render,activeMedia,isEn,activePlan)}</dd>
            {!!activePlan?.temp_estimate && <><dt>{activePlan.shared_disk ? tr("Общий диск","Shared disk") : tr("Временные файлы","Working files")}</dt>
              <dd>≈ {formatBytes(activePlan.temp_estimate,isEn)}{activePlan.temp_free != null && " / "+formatBytes(activePlan.temp_free,isEn)}</dd></>}
            {!speedbookEta && <><dt>{tr("Прогноз времени","Time estimate")}</dt><dd>{tr("Нет замеров","No samples")}</dd></>}
          </dl>}
          {review && activePlan && (
            <div className="wizard-output-path" title={activePlan.output}>
              <span>{tr("Файл сохранения", "Save as")}</span>
              <PathLabel path={activePlan.output} />
              {(predicted !== null || activePlan.output_free_bytes !== null) && (
                <dl className="summary-dl wizard-output-estimate">
                  {predicted !== null && <><dt>{activePlan.estimated_bytes==null?tr("По истории","Based on history"):tr("Размер файла", "File size")}</dt><dd>≈ {formatBytes(predicted, isEn)}</dd></>}
                  {batchEstimate !== null && <><dt>{tr("Размер пакета", "Batch size")}</dt><dd>≈ {formatBytes(batchEstimate, isEn)}</dd></>}
                  {activePlan.output_free_bytes !== null && <><dt>{tr("Свободно на диске", "Free disk space")}</dt><dd>{formatBytes(activePlan.output_free_bytes, isEn)}</dd></>}
                </dl>
              )}
            </div>
          )}

          {review && activeMedia?.video && !activeMedia.is_image && !activeMedia.is_cbz && !render.container.startsWith("seq_") &&
            <WizardDisclosure title={tr("Дорожки экспорта", "Export tracks")}>
              <ExportTracks media={activeMedia} container={activePlan?.output.split(".").pop() || render.container}
                encoder={render.encode.encoder} />
            </WizardDisclosure>}

          {review && media.length > 0 && (
            <div className="wizard-review-links">
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => onEdit(1)}>{tr("Изменить изображение", "Edit image")}</button>
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => openSettingsPage("export")}>{tr("Настройки экспорта", "Export settings")}</button>
            </div>
          )}

          {review && (
            <WizardDisclosure title={tr("Технические детали", "Technical details")}>
              <dl className="summary-dl">
                <dt>{tr("Цепочка моделей", "Model chain")}</dt><dd>{modelNames}</dd>
                <dt>{tr("Ускорение GPU", "GPU acceleration")}</dt>
                <dd>{backendLabel}{fp8Active ? " (Native FP8)" : nativeActive ? " (Native GPU)" : ""}</dd>
                <dt>{tr("Повтор статики", "Held-frame reuse")}</dt><dd>{heldText}</dd>
              </dl>
            </WizardDisclosure>
          )}

          {review && incompletePlan && !planning && !probing && (
            <div className="notice notice-error" role="alert">
              <span>{subset && result?.request===subset && result.error || tr("Не удалось рассчитать задание.", "The job could not be calculated.")}</span>
              <button type="button" className="btn btn-ghost btn-sm" onClick={() => void replan()}>{tr("Повторить", "Retry")}</button>
            </div>
          )}

          {review && issues.length === 0 && media.length > 0 && !blocked && (
            <div className="notice notice-ok" role="status">{tr("Параметры проверены. Можно запускать.", "Settings checked. Ready to start.")}</div>
          )}

          {enqueueError && (
            <div className="notice notice-error" role="alert">
              <span className="export-check-error">{enqueueError}</span>
            </div>
          )}

          {skippedNotice && (
            <div className="notice notice-gold" role="status">
              <span>{skippedNotice}</span>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={clearSkippedNotice}
              >
                ×
              </button>
            </div>
          )}

          {queuedFlash && (
            <div className="notice notice-ok" role="status">
              <span>{tr("Задание добавлено в очередь.", "Added to processing queue.")}</span>
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => setTab("queue")}
              >
                {tr("Открыть очередь", "Open Queue")}
              </button>
            </div>
          )}

        </div>
      </div>
    </aside>
    <footer className="wizard-footer">
      {graphite ? <div className="graphite-total" aria-live="polite">
        <strong>{tr("Выбрано","Selected")} · {media.length} / {all.length}</strong>
        <span>{formatDurationMs(totalDurationMs,isEn)} · {activeMedia?.is_image?render.image_format.toUpperCase():activeMedia?.is_cbz?render.manga_format.toUpperCase():render.container.toUpperCase()}</span>
      </div> : <button type="button" className="btn btn-secondary" disabled={step === 0} onClick={() => onEdit(step - 1)}>
        {tr("← Назад", "← Back")}
      </button>}
      <div className="wizard-footer-actions">
        {submitting && <span className="field-hint" role="status">{tr("Проверяем совместимость дорожек…", "Checking track compatibility…")}</span>}
        {(planning || probing) && media.length > 0 && <span className="field-hint" role="status">{tr("Проверяем параметры…", "Checking settings…")}</span>}
        {review ? (
          <>
            {graphite && <button type="button" className="btn btn-ghost" aria-expanded={showSummary}
              onClick={()=>{setQueuedFlash(false);setExpanded(!showSummary);if(!showSummary)requestAnimationFrame(()=>rail.current?.scrollIntoView({block:"start"}))}}>
              {showSummary?tr("Скрыть сводку","Hide summary"):tr("Сводка","Summary")+(issues.length?" · "+issues.length:"")}</button>}
            {!all.length && <button type="button" className="btn btn-ghost" onClick={() => onEdit(0)}>{tr("Добавить исходник", "Add a source")}</button>}
            <button type="button" className="btn btn-secondary" disabled={blocked} onClick={() => void handleEnqueue(false)}>{graphite?tr("В очередь","Queue")+" · "+media.length:tr("Добавить в очередь", "Add to queue")}</button>
            <button type="button" className="btn btn-primary" disabled={blocked} onClick={() => void handleEnqueue(true)}>{tr("Начать обработку", "Start processing")}</button>
          </>
        ) : (
          <>
            {step === 0 && media.length > 0 && <button type="button" className="btn btn-ghost" onClick={() => onEdit(2)}>{tr("К проверке", "Go to review")}</button>}
            <button type="button" className="btn btn-primary" onClick={() => onEdit(step + 1)}>{tr("Далее →", "Next →")}</button>
          </>
        )}
      </div>
    </footer>
    {approval && (
      <GlassDialog title={tr("Подтвердите конвертацию дорожек", "Confirm track conversion")}
        closeLabel={tr("Отмена", "Cancel")} onClose={() => void answerApproval(false)}>
        <div className="panel-body track-approval">
          <p>{tr(
            "В выбранных контейнерах эти дорожки требуют конвертации. Совместимые дорожки будут скопированы.",
            "These tracks need conversion for the selected containers. Compatible tracks will be copied.",
          )}</p>
          <div className="track-approval-files">
            {approval.files.map((file, i) => (
              <section key={file.input + i} className="track-approval-file">
                <strong title={file.input}>{file.file_name}</strong>
                <span className="tag">{file.container.toUpperCase()}</span>
                <ExportTracks media={media.find((source) => source.path === file.input)}
                  container={file.container} encoder={render.encode.encoder} conversions={file.tracks} />
              </section>
            ))}
          </div>
          {approval.files.some((file) => file.tracks.some((track) => ["ass", "ssa"].includes(track.from))) &&
            <p className="field-hint">{tr("Оформление субтитров ASS может упроститься.", "ASS subtitle styling may be simplified.")}</p>}
          <div className="seg-row track-approval-actions">
            <button type="button" className="btn btn-secondary" onClick={() => void answerApproval(false)}>{tr("Отмена", "Cancel")}</button>
            <button type="button" className="btn btn-primary" onClick={() => void answerApproval(true)}>
              {approval.startNow ? tr("Согласиться и начать", "Approve and start") : tr("Согласиться и добавить", "Approve and queue")}
            </button>
          </div>
        </div>
      </GlassDialog>
    )}
    </>
  );
}
