import { readPreference, writePreference } from "../lib/storage";
import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { formatBytes } from "../lib/format";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";

interface ProbeResult {
  backend: string;
  gpu?: string | null;
  precision?: string | null;
  execution: "native" | "mixed" | "fallback" | "unreported";
  details: string[];
  vram_before: number | null;
  vram_peak: number | null;
  vram_total: number | null;
  elapsed_ms: number;
  size_range?: [number,number] | null;
  error?: string | null;
}

type Timing={signature:string;backend:string;ms:number;date:number};
function recordProbe(signature:string,report:ProbeResult) {
  const cutoff=Date.now()-30*86400000;
  try {
    const rows:Timing[]=JSON.parse(readPreference("aus.probeTimes")||"[]");
    const updated=[{signature,backend:report.backend,ms:report.elapsed_ms,date:Date.now()},
      ...rows.filter(r=>r.date>cutoff && (r.signature!==signature||r.backend!==report.backend))].slice(0,40);
    writePreference("aus.probeTimes",JSON.stringify(updated));
    const same=updated.filter(r=>r.signature===signature && r.ms>0);
    return same.length>1 ? same.sort((a,b)=>a.ms-b.ms)[0] : undefined;
  } catch { return undefined; }
}

export function RenderProbe({ busy, onBusyChange }: { busy: boolean; onBusyChange: (busy: boolean) => void }) {
  const { isEn, tr } = useI18n();
  const media = useStudioStore((s) => s.media[s.selectedIdx]);
  const render = useStudioStore((s) => s.render);
  const settings = useStudioStore((s) => s.settings);
  const running = useStudioStore((s) => s.queue.running);
  const stop=useRef(false);
  const [progress,setProgress]=useState("");
  const [trial,setTrial]=useState<{key:string;id:string;summary:string}>();
  useEffect(()=>()=>{stop.current=true},[]);
  const [last, setLast] = useState<{ key: string; report?: ProbeResult; best?:Timing; error?: string }>();
  const key = JSON.stringify([media?.path, render, settings.backend, settings.cuda_fallback, settings.decoder, settings.device, settings.native_kernels,
    settings.native_fp8, settings.routing_rules_enabled, settings.routing_rules]);
  if (!media?.video || media.is_image || media.is_cbz || media.is_sequence || !isTauriEnv()) return null;

  async function calibrate(){
    stop.current=false;
    setTrial(undefined);setLast(undefined);onBusyChange(true);
    const results:{id:string;report:ProbeResult}[]=[];
    const modes=["cuda","vulkan","directml","tensorrt-rtx","tensorrt","fp8"];
    try {
      for(const id of modes){
        if(stop.current || useStudioStore.getState().queue.running)break;
        setProgress(id);
        try{
          const report=await invoke<ProbeResult>("run_render_probe",{media,render,probeBackend:id});
          if(!report.error && report.elapsed_ms>0 && (id!=="fp8" || report.precision?.toLowerCase().includes("fp8")))results.push({id,report});
        }catch { /* unavailable or unsupported */ }
      }
      if(stop.current)return;
      const best=results.sort((a,b)=>a.report.elapsed_ms-b.report.elapsed_ms)[0];
      if(!best){setLast({key,error:tr("Нет успешных проб","No successful samples")});return;}
      setTrial({key,id:best.id,summary:results.map(({id,report})=>id+" "+(report.elapsed_ms/1000).toFixed(2)+" s").join(" · ")});
      setLast({key,report:best.report});
    }finally{setProgress("");onBusyChange(false)}
  }
  const run = async (multiSample=false) => {
    setTrial(undefined);
    onBusyChange(true);
    setLast(undefined);
    try {
      const report = await invoke<ProbeResult>("run_render_probe", { media, render, multiSample });
      // Compare only like-for-like probes. Never override an explicit device or backend.
      const signature=JSON.stringify([report.gpu,media.size_bytes,media.duration_ms,media.video?.width,media.video?.height,
        render.auto_model?"auto":render.chain,render.final_size,render.upscale_enabled,render.rife,render.temporal,
        render.encode,render.trim_enabled,render.trim_start_sec,render.restore,render.crop,render.mastering,
        settings.native_fp8,settings.native_kernels,settings.decoder]);
      const best=!multiSample && !report.error && report.gpu && report.elapsed_ms>0
        ? recordProbe(signature,report) : undefined;
      setLast({key,report,best});
    } catch (error) {
      setLast({ key, error: String(error) });
    } finally {
      onBusyChange(false);
    }
  };
  const report = last?.key === key ? last.report : undefined;
  const error = last?.key === key ? last.error ?? report?.error : undefined;
  const paths = {
    native: tr("Нативные ядра", "Native GPU kernels"),
    mixed: tr("Нативные ядра и резервный путь", "Native kernels and fallback"),
    fallback: tr("Резервный путь", "Fallback"),
    unreported: tr("Режим ядер не указан в журнале", "Kernel mode unreported"),
  };

  return (
    <section className="panel render-probe" aria-labelledby="render-probe-heading">
      <div className="panel-head">
        <div>
          <h3 id="render-probe-heading" className="panel-title">{tr("Пробный рендер", "Test render")}</h3>
          <p className="panel-sub">{tr("До 24 кадров выбранного видео с текущими настройками.", "Up to 24 frames of the selected video with the current settings.")}</p>
        </div>
        {!busy && render.encode.rate_mode==="quality" && !render.multi_trim_ranges.length && (media.duration_ms??0)>=6000 && <button type="button"
          className="btn btn-secondary btn-sm" disabled={running} onClick={()=>void run(true)}>
          {tr("Оценить размер по трём фрагментам","Estimate size from three clips")}
        </button>}
        <button type="button" className="btn btn-secondary btn-sm" disabled={running && !busy}
          onClick={() => {if(busy){stop.current=true;void invoke("cancel_gpu_benchmark").catch(()=>{})}else void run()}}>
          {busy ? tr("Остановить", "Stop") : tr("Проверить GPU", "Test GPU")}
        </button>
      </div>
      {!busy && <details className="render-probe-details">
        <summary>{tr("Сравнить движки на этом видео","Compare backends on this video")}</summary>
        <p>{tr("До шести проб. Подготовка TensorRT может занять несколько минут. Сравниваем время, качество проверьте визуально.","Up to six timed samples including engine build time. Check visual quality separately.")}</p>
        <button type="button" className="btn btn-secondary btn-sm" disabled={running} onClick={()=>void calibrate()}>{tr("Начать сравнение","Start comparison")}</button>
      </details>}
      {progress && <p role="status">{progress}</p>}
      {trial?.key===key && <p className="field-hint">{trial.summary} <button type="button" className="btn btn-secondary btn-sm" disabled={running||busy}
        onClick={()=>void useStudioStore.getState().updateAppSettings({...settings,backend:(trial.id==="fp8"?"tensorrt":trial.id) as typeof settings.backend,native_kernels:["fp8","cuda"].includes(trial.id),native_fp8:trial.id==="fp8",cuda_fallback:"auto"})}>
        {tr("Выбрать для Studio","Use in Studio")} · {trial.id}</button></p>}
      {(busy || error || report) && <div className="panel-body" aria-live="polite">
        {busy && <p className="field-hint">{tr("Обрабатываем пробные кадры и замеряем память GPU…", "Rendering sample frames and measuring GPU memory…")}</p>}
        {error && <p className="notice notice-error" role="alert">{error}</p>}
        {report && <>
          {report.size_range && <p className="field-hint">
            {tr("Ориентировочный размер","Estimated size")} <strong>{formatBytes(report.size_range[0],isEn)} – {formatBytes(report.size_range[1],isEn)}</strong>.
            {" "}{tr("Три короткие пробы с учётом битрейта звука. Реальный файл может выйти за эти границы.","Three short samples plus audio bitrate. The actual file may be outside this range.")}
          </p>}
          <dl className="render-probe-grid">
            <div><dt>{tr("Бэкенд", "Backend")}</dt><dd>{report.backend}{report.gpu ? ` · ${report.gpu}` : ""}</dd></div>
            <div><dt>{tr("Обработка", "Processing")}</dt><dd>{paths[report.execution]}{report.precision ? ` · ${report.precision}` : ""}</dd></div>
            <div><dt>{tr("Видеопамять адаптера", "Adapter VRAM")}</dt>
              <dd>{report.vram_peak != null && report.vram_total != null
                ? `${formatBytes(report.vram_before ?? 0, isEn)} → ${formatBytes(report.vram_peak, isEn)} / ${formatBytes(report.vram_total, isEn)}`
                : tr("Замер недоступен", "Measurement unavailable")}</dd></div>
            <div><dt>{tr("Время проверки", "Test time")}</dt><dd>{(report.elapsed_ms / 1000).toLocaleString(isEn ? "en-US" : "ru-RU", { maximumFractionDigits: 1 })} {tr("с", "s")}</dd></div>
          </dl>
          {last?.best && <p className="field-hint">
            {tr("Самая быстрая из последних проб","Fastest recent sample")} · {last.best.backend} · {(last.best.ms/1000).toFixed(2)} {tr("с","s")}.
            {" "}{tr("Время включает подготовку модели.","Timing includes model preparation.")}
          </p>}
          {report.vram_peak!=null && report.vram_total && report.vram_peak>report.vram_total*.93 ?
            <p className="field-hint">{tr("Видеопамять почти заполнена. Закройте другие программы на GPU или отключите живой просмотр перед запуском.","VRAM nearly full. Close other GPU apps or disable live preview before rendering.")}</p>:null}
          {report.details.length > 0 && <details className="render-probe-details">
            <summary>{tr("Журнал GPU", "GPU log")}</summary>
            <ul>{report.details.map((detail, index) => <li key={index}>{detail}</li>)}</ul>
          </details>}
        </>}
      </div>}
    </section>
  );
}
