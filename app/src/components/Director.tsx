import {inspectJob,useChecking,useAudit} from "./AutoAudit";
import {useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {save} from "@tauri-apps/plugin-dialog";
import {useI18n} from "../i18n";
import {useStudioStore} from "../stores/studioStore";
import type {Job,RestoreSettings} from "../types";

export function Remaster({noise}:{noise?:number}){
 const {tr}=useI18n();
 const r=useStudioStore(s=>s.render.restore),update=useStudioStore(s=>s.updateRender);
 const tune=(patch:Partial<RestoreSettings>)=>update({restore:{...r,enabled:true,...(patch.denoise!=null?{noise_curve:[],curve_source:"",curve_size:0}:{}),...patch}});
 return <details className="lab-tools">
  <summary>{tr("Ремастер и цвет","Remaster and color")}{r.enabled?" · ON":""}</summary>
  <div className="desk-row">
   {(["DVD","TV","Blu-ray"] as const).map((label,i)=><button key={label} className="btn btn-secondary btn-sm" onClick={()=>tune({
    deblock:i!==2,denoise:[2.2,1.3,0.4][i],dedot:i===0,dehalo:false,stabilize:false,
    line_darken:0,fix_black_level:false,exposure:0,contrast:1,saturation:1
   })}>{label}</button>)}
   {noise!=null&&<button className="btn btn-secondary btn-sm" onClick={()=>tune({denoise:noise})}>{tr("По анализу","Suggested")} · {noise.toFixed(1)}</button>}
   <button className="btn btn-ghost btn-sm" onClick={()=>tune({enabled:!r.enabled})}>{r.enabled?tr("Отключить","Disable"):tr("Включить","Enable")}</button>
  </div>
  <label className="check-row"><input type="checkbox" checked={!!r.reconstruct_text} onChange={e=>tune({reconstruct_text:e.target.checked})}/>{tr("Восстановить штрихи светлых субтитров внизу кадра","Restore bright subtitle strokes at the bottom")}</label>
  <label className="check-row"><input type="checkbox" checked={r.protect_lines!==false} onChange={e=>tune({protect_lines:e.target.checked})}/>{tr("Беречь контуры и линии глаз при шумоподавлении","Protect outlines and eye details during denoising")}</label>
  {(["deblock","stabilize"] as const).map(k=><label key={k} className="check-row"><input type="checkbox" checked={!!r[k]} onChange={e=>tune({[k]:e.target.checked})}/>{k==="deblock"?tr("Смягчить границы блоков MPEG","Reduce MPEG blocking"):tr("Стабилизировать дрожание кадра","Stabilize frame shake")}</label>)}
  {([["denoise",tr("Шумоподавление","Denoise"),0,4,.1],["exposure",tr("Яркость","Brightness"),-.15,.15,.01],["contrast",tr("Контраст","Contrast"),.7,1.3,.01],["saturation",tr("Насыщенность","Saturation"),.5,1.8,.01]] as const).map(([k,label,min,max,step])=>{
    const value=r[k]??(min>0?1:0);
    return <label className="tune-row" key={k}>{label}<input type="range" min={min} max={max} step={step} value={value} onChange={e=>tune({[k]:Number(e.target.value)})}/><output>{value.toFixed(2)}</output></label>
  })}
 </details>
}

type TrackCheck={kind:string;number:number;packets:number;original:number;identical:boolean|null;shift_ms:number|null;end_ms:number|null;max_drift_ms:number|null};
export type Audit={motion_flags?:[number,string][];track_times?:[number|null,number|null][];original_audio?:number|null;original_subtitles?:number|null;tracks?:TrackCheck[];frames:number;gaps:number[];audio_offset:number|null;audio_end_delta:number|null;subtitles:number;audio:number;samples:number;sample_target?:number;alerts:[number,number,string][]};
export function Inspection({job,sec,seek}:{job:Job;sec:number;seek:(n:number)=>void}){
 const {tr}=useI18n();
 const jobs=useStudioStore(s=>s.queue.jobs);
 const [selected,setSelected]=useState<string[]>([]),[display,setDisplay]=useState("studio");
 const audit=useAudit(job),checking=useChecking();
 const [busy,setBusy]=useState(""),[msg,setMsg]=useState("");
 const versions=jobs.filter(j=>j.id!==job.id&&j.status==="done"&&j.input===job.input&&!j.preview_clip&&
  JSON.stringify([j.settings.trim_enabled,j.settings.trim_start_sec,j.settings.trim_end_sec,j.settings.multi_trim_ranges])===JSON.stringify([job.settings.trim_enabled,job.settings.trim_start_sec,job.settings.trim_end_sec,job.settings.multi_trim_ranges]));
 async function run(key:string,fn:()=>Promise<void>){
  setBusy(key);setMsg("");
  try{await fn()}catch(e){setMsg(String(e))}finally{setBusy("")}
 }
 const canSoften=job.settings.chain?.length===1&&job.settings.chain[0].model.startsWith("hd-")&&
   !job.settings.auto_model&&!job.settings.adaptive_scenes&&job.settings.chain[0].model!=="hd-balanced"&&
   useStudioStore.getState().models.some(m=>m.installed&&m.id==="hd-balanced");
 async function repair(s:number,soft=false){
  const ok=await useStudioStore.getState().enqueueCustom({...job.settings,episode_overrides:{},qc_balanced_seconds:[],
    ...(soft?{reuse_held_frames:false,chain:[{...job.settings.chain[0],model:"hd-balanced"}]}:{}),trim_enabled:true,trim_start_sec:Math.max(0,s-3),trim_end_sec:Math.min((job.media.duration_ms||Infinity)/1000,s+3),multi_trim_ranges:[],skip_existing_outputs:false,name_template:"{name} [QC-"+Date.now()+"]"},[job.media],false,true);
  setMsg(ok?tr("Отдельный фрагмент предпросмотра добавлен в очередь","Separate preview clip queued"):tr("Проверьте параметры очереди","Check queue settings"));
 }
 const video=job.media.video;
 const points=[...new Set((audit?.alerts||[]).filter(a=>["unstable","edges","lines","noise","flicker"].includes(a[2])).map(a=>a[1]))];
 const canRepair=points.length>0&&video&&video.height>=720&&!video.vfr&&!video.interlaced&&
    !["smpte2084","arib-std-b67"].includes(video.color_transfer||"")&&!job.preview_clip&&!job.comparison&&
    (job.media.duration_ms||0)>=15000&&!job.settings.trim_enabled&&!job.settings.multi_trim_ranges?.length&&
    job.settings.upscale_enabled&&!job.settings.rife?.enabled&&!job.settings.temporal?.enabled&&
    job.settings.chain?.length===1&&(job.settings.adaptive_scenes||job.settings.chain[0].model==="hd-sharp-balanced")&&
    ["hd-balanced","hd-sharp-balanced"].every(id=>useStudioStore.getState().models.some(m=>m.installed&&m.id===id));
 async function repairScenes(){
   const ok=await useStudioStore.getState().enqueueCustom({...job.settings,auto_model:false,adaptive_scenes:true,
     chain:[{...job.settings.chain[0],model:"hd-balanced"}],episode_overrides:{},
     qc_balanced_seconds:points,skip_existing_outputs:false,name_template:"{name} [QC-"+Date.now()+"]"},[job.media],false,false);
   setMsg(ok?tr("Новая версия добавлена в очередь","New version queued"):tr("Проверьте параметры очереди","Check queue settings"));
 }
 const delta=(x:number|null)=>x===null?"—":Math.round(x*1000)+" ms";
 const labels:Record<string,string>={unstable:tr("Нестабильные контуры","Unstable edges"),lines:tr("Потеря тонких линий","Fine line loss"),color:tr("Сдвиг цвета","Color shift"),edges:tr("Резкость","Edges"),light:tr("Яркость","Luma"),noise:tr("Шум","Noise"),flicker:tr("Мерцание","Flicker")};
 return <details className="desk-lab inspection">
 <summary>{tr("Кинозал и проверка результата","Cinema and quality control")}</summary>
 <div className="desk-row">
 <select className="control" value={display} onChange={e=>setDisplay(e.target.value)} aria-label={tr("Экран","Display")}>
  <option value="studio">Studio · mpv</option><option value="second">{tr("Второй экран","Second screen")}</option><option value="external">mpv</option>
 </select>
 <button className="btn btn-secondary" disabled={!!busy||![0,3].includes(selected.length)} onClick={()=>void run("play",()=>invoke("screen_result",{ids:[job.id,...selected],sec,display}))}>{selected.length?"2 × 2":tr("Смотреть с этой позиции","Play from here")}</button>
 <button className="btn btn-secondary" disabled={!!busy} onClick={()=>void run("png",async()=>{
 const path=await save({defaultPath:"frame-"+sec.toFixed(3)+".png",filters:[{name:"PNG",extensions:["png"]}]});
 if(path){await invoke("capture_result",{id:job.id,sec,path});setMsg(path)}
 })}>PNG · 1:1</button>
 <button className="btn btn-secondary" disabled={!!busy||!!checking} onClick={()=>void run("audit",()=>inspectJob(job))}>{checking===job.id?tr("Декодирование…","Decoding…"):tr("Проверить видео","Audit video")}</button>
 {checking===job.id&&<button className="btn btn-ghost" onClick={()=>void invoke("cancel_audit")}>{tr("Отмена","Cancel")}</button>}
 </div>
 {versions.length>=3&&<details><summary>{tr("Добавить три версии для сравнения","Add three versions to compare")} · {selected.length}/3</summary>
 {versions.map(j=><label className="check-row" key={j.id}><input type="checkbox" checked={selected.includes(j.id)} disabled={selected.length===3&&!selected.includes(j.id)} onChange={e=>setSelected(e.target.checked?[...selected,j.id]:selected.filter(i=>i!==j.id))}/>{j.output}</label>)}</details>}
 {audit&&<>
 <p>{tr("Кадры","Frames")} {audit.frames} · {tr("Разрывы","Gaps")} {audit.gaps.length} · A/V {delta(audit.audio_offset)} → {delta(audit.audio_end_delta)} · {tr("Звук","Audio")} {audit.audio}/{audit.original_audio??"—"} · {tr("Субтитры","Subtitles")} {audit.subtitles}/{audit.original_subtitles??"—"}</p>
 <p>{tr("A/V по меткам первой аудиодорожки в начале и конце. Сравнено точек","A/V uses first audio track timestamps at start and end. Samples compared")} {audit.samples}/{audit.sample_target??16}</p>
 {!!audit.tracks?.length&&<div className="table-wrap"><table className="data-table"><thead><tr>{[tr("Дорожка","Track"),tr("Пакеты","Packets"),"SHA-256",tr("Старт, мс","Start, ms"),tr("Конец, мс","End, ms"),tr("Макс. сдвиг, мс","Max shift, ms")].map(v=><th key={v}>{v}</th>)}</tr></thead>
 <tbody>{audit.tracks.map(t=><tr key={t.kind+t.number}><td>{t.kind==="a"?tr("Аудио","Audio"):tr("Субтитры","Subtitles")} {t.number}</td><td>{t.packets} / {t.original}</td><td>{t.identical===null?"—":t.identical?tr("Совпадает","Match"):tr("Отличается","Changed")}</td><td>{t.shift_ms??"—"}</td><td>{t.end_ms??"—"}</td><td>{t.max_drift_ms??"—"}</td></tr>)}</tbody></table></div>}
 {audit.gaps.map((t,i)=><button key={i} className="btn btn-ghost btn-sm" onClick={()=>seek(t)}>{t.toFixed(2)} s</button>)}
 {audit.track_times?.map(([start,end],i)=><p key={i}>A/V #{i+1} · {delta(start)} → {delta(end)}</p>)}
 {!!audit.motion_flags?.length && <details><summary>{tr("Чёрные и неподвижные сцены","Black and still scenes")} · {audit.motion_flags.length}</summary>
 <p>{tr("Затемнения и статичные планы могут быть частью оригинала.","Fades and held shots can be intentional.")}</p>
 {audit.motion_flags.map(([sec,kind],i)=><button type="button" className="btn btn-ghost btn-sm" key={i} onClick={()=>seek(sec)}>{kind==="black"?tr("Чёрный кадр","Black"):tr("Стоп-кадр","Still")} · {sec.toFixed(2)} s</button>)}</details>}
 {canRepair&&<details><summary>{tr("Повторная обработка по отчёту","Reprocess from report")} · {points.length}</summary>
 <p>{tr("Результат сохранится отдельно. Отмеченные сцены пройдут через Balanced. Остальные Studio возьмёт из проверенного кэша, если он доступен.","Separate output. Flagged scenes use Balanced. Other scenes reuse the verified cache when available.")}</p>
 <button type="button" className="btn btn-secondary btn-sm" disabled={!!busy} onClick={()=>void run("repair",repairScenes)}>{tr("Добавить новую версию в очередь","Queue new version")}</button></details>}
 {audit.alerts.map(([t,s,k])=><div className="desk-row" key={t+k}><button className="btn btn-ghost" onClick={()=>seek(t)}>{labels[k]} · {t.toFixed(2)} s</button>
 {canSoften&&["unstable","edges","lines","noise","flicker"].includes(k)&&
 <button className="btn btn-secondary btn-sm" disabled={!!busy} onClick={()=>void run("soft",()=>repair(s,true))}>{tr("Превью Balanced ±3 с","Balanced preview ±3 s")}</button>}
 <button className="btn btn-secondary btn-sm" disabled={!!busy} onClick={()=>void run("clip",()=>repair(s))}>{tr("Превью ±3 с в очередь","Queue ±3 s preview")}</button></div>)}
 </>}
 {msg&&<p role="status">{msg}</p>}
 </details>
}
