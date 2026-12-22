import { readPreference, writePreference, savePreference } from "../lib/storage";
import {AuditSchedule} from "./AutoAudit";
import {CatalogLink,type Catalog} from "./Catalog";
import {Remaster} from "./Director";
import {useEffect,useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {save} from "@tauri-apps/plugin-dialog";
import {useI18n} from "../i18n";
import {useStudioStore} from "../stores/studioStore";
import {formatDurationMs,formatBytes} from "../lib/format";
import type {MediaInfo,RenderSettings} from "../types";
import {MediaCover} from "./MediaCover";

type Project={title:string;cover:MediaInfo;paths:string[];render:RenderSettings;date:number};
function library():Project[]{
  try{const data=JSON.parse(readPreference("desk.projects")||"[]");return Array.isArray(data)?data:[]}catch{return []}
}
function Artwork({media}:{media:MediaInfo}){
  const [art,setArt]=useState<string>(),[hover,setHover]=useState(false);
  useEffect(()=>{
    let live=true;
    invoke<string|null>("project_art",{file:media.path,banner:hover}).then(url=>{if(live)setArt(url||undefined)}).catch(()=>{});
    return ()=>{live=false};
  },[media.path,hover]);
  return <div onMouseEnter={()=>setHover(true)} onMouseLeave={()=>setHover(false)}>
    {art?<img className="episode-art" src={art} alt=""/>:<MediaCover media={media} large animate={hover}/>}
  </div>
}
function Seasons({project,open,catalog}:{catalog:Catalog;project:Project;open:(p:Project)=>void}){
  const {tr}=useI18n();
  const jobs=useStudioStore(s=>s.queue.jobs);
  const [details,setDetails]=useState<Catalog>({});
  useEffect(()=>{
    let live=true;
    invoke<Catalog>("episode_details",{files:project.paths}).then(data=>{if(live)setDetails(data)}).catch(()=>{});
    return ()=>{live=false};
  },[project.paths]);
  const row=(path:string)=>catalog[path]||details[path];
  const groups=new Map<string,string[]>();
  for(const path of project.paths){
    const m=path.match(/(?:s|season[ ._-]*)([0-9]{1,3})(?:[ ._-]*e|[^0-9]|$)/i);
    const index=row(path)?.season??(m?Number(m[1]):null);
    const season=index!=null?tr("Сезон ","Season ")+index:tr("Серии","Episodes");
    if(!groups.has(season))groups.set(season,[]);
    groups.get(season)!.push(path);
  }
  return <div className="episode-list">{Array.from(groups,([title,paths])=><details key={title}><summary>{title} · {paths.length}</summary>
    {paths.sort((a,b)=>(row(a)?.number??Infinity)-(row(b)?.number??Infinity)||a.localeCompare(b,undefined,{numeric:true})).map(path=><div key={path}>
      <button className="btn btn-ghost btn-sm" onClick={()=>open({...project,paths:[path]})} title={path}>{row(path)?.played?"✓ ":""}{row(path)?.title?[(row(path)?.number??""),row(path)?.title].filter(Boolean).join(" · "):path.replace(/^.*[\\/]/,"")}</button>
      {jobs.filter(j=>j.input===path&&j.status==="done"&&!j.preview_clip).map(j=><button key={j.id} className="btn btn-secondary btn-sm" title={j.output} onClick={()=>open({...project,paths:[path],render:j.settings})}>
        {tr("Настройки версии","Version settings")} · {j.verified_output?.height}p · {j.finished_at?.slice(0,10)}
      </button>)}
    </div>)}
  </details>)}</div>
}
export function ProjectShelf(){
  const {tr,isEn}=useI18n();
  const [list,setList]=useState(library);
  const [catalog,setCatalog]=useState<Catalog>({});
  const [error,setError]=useState("");
  const probing=useStudioStore(s=>s.probing);
  async function restore(p:Project){
    const store=useStudioStore.getState;
    await store().probePaths(p.paths,false);
    if(!store().media.length||!store().media.every(m=>p.paths.includes(m.path))){
      setError(tr("Исходники проекта недоступны","Project sources unavailable"));return;
    }
    store().loadRenderSettings(p.render);
  }
  if(!list.length)return null;
  return <section className="project-shelf">
    <h2>{tr("Мои проекты","My projects")}</h2>
    <CatalogLink paths={list.flatMap(p=>p.paths)} onChange={setCatalog}/>
    <div>{list.map(p=><article key={p.date}>
      <button className="project-cover" disabled={probing} onClick={()=>void restore(p)}>
        <Artwork media={p.cover}/>
        <strong>{p.title}</strong>
        <span>{new Date(p.date).toLocaleDateString(isEn?"en":"ru")} / {tr("Файлов","Files")} {p.paths.length}</span>
      </button>
      <Seasons catalog={catalog} project={p} open={p=>{if(!probing)void restore(p)}}/>
      <button className="btn btn-ghost btn-sm" onClick={()=>{
        const next=list.filter(item=>item!==p);
        if(savePreference("desk.projects",JSON.stringify(next)))setList(next);
        else setError(tr("Не удалось сохранить список проектов","Could not save project list"));
      }}>{tr("Убрать из списка","Remove from list")}</button>
    </article>)}</div>
    {error&&<p role="alert">{error}</p>}
  </section>
}

type Reading={face_tracks?:number[][][];subtitle_band?:boolean;unstable_pct:number;thin_lines:boolean;faces:number[][];gradients:number;sec:number;luma:number;noise:number;edges:number;flicker:number;text_like:boolean;model:string};
export function Laboratory({media,onReview}:{media:MediaInfo;onReview?:()=>void}){
  const {tr,isEn}=useI18n();
  const [mapped,setMapped]=useState(false);
  const [frame,setFrame]=useState<{url:string;row:Reading}>();
  async function show(row:Reading){
    setBusy("quick");setMessage("");
    try{
      const url=await invoke<string>("wizard_source_frame",{media,sec:row.sec+(mapped ? .29 : .04),sequenceFps:24,maxWidth:800});
      setFrame({url,row});
    }catch(e){setMessage(String(e))}finally{setBusy(false)}
  }
  function applyCurve(){
    const curve:[number,number][]=samples.map(r=>[r.sec,Math.min(4,Math.max(.15,r.noise*(r.faces.length||r.text_like||r.thin_lines ? .55 : 1.15)))]);
    const denoise=curve.reduce((total,row)=>total+row[1],0)/curve.length;
    update({restore:{...render.restore,enabled:true,protect_lines:true,denoise:Math.round(denoise*10)/10,noise_curve:curve,curve_source:media.path,curve_size:media.size_bytes}});
  }
  const [samples,setSamples]=useState<Reading[]>([]);
  const [busy,setBusy]=useState<"quick"|"full"|false>(false),[message,setMessage]=useState("");
  const render=useStudioStore(s=>s.render),items=useStudioStore(s=>s.media),update=useStudioStore(s=>s.updateRender);
  const models=useStudioStore(s=>s.models),running=useStudioStore(s=>s.queue.running);
  const [title,setTitle]=useState(media.file_name.replace(/\.[^.]+$/,""));
  const v=media.video;
  const eligible=!!v&&v.height>=720&&!v.interlaced&&!v.vfr&&!["smpte2084","arib-std-b67"].includes(v.color_transfer||"")&&
    render.upscale_enabled&&!render.rife.enabled&&!render.temporal.enabled&&render.chain.length===1&&
    (render.auto_model||["hd-sharp-balanced","hd-balanced"].includes(render.chain[0].model))&&
    (media.duration_ms||0)>=15000&&["hd-sharp-balanced","hd-balanced"].every(id=>models.some(m=>m.id===id&&m.installed));
  async function scan(full=false){
    setBusy(full?"full":"quick");setMessage("");
    setFrame(undefined);setSamples([]);setMapped(full);
    try{setSamples(await invoke<Reading[]>(full?"episode_map":"scan_quality",{file:media.path,seconds:(media.duration_ms||0)/1000}))}
    catch(e){setMessage(String(e))}finally{setBusy(false)}
  }
  function saveProject(){
    try{
      const data={title:title.trim(),cover:media,paths:items.map(m=>m.path),render,date:Date.now()};
      writePreference("desk.projects",JSON.stringify([data,...library()]));
      setMessage(tr("Проект сохранён на экране импорта","Project saved on the import screen"));
    }catch{setMessage(tr("Недостаточно места в библиотеке","Project library storage is full"))}
  }
  const sharp=samples.filter(s=>s.model==="hd-sharp-balanced").length;
  return <details className="desk-lab">
    <summary>{tr("Лаборатория качества и проект","Quality lab and project")}</summary>
    <div className="desk-row">
      <input className="control" maxLength={120} value={title} aria-label={tr("Название проекта","Project name")} onChange={e=>setTitle(e.target.value)}/>
      <button className="btn btn-secondary" disabled={!title.trim()||items.some(m=>m.is_sequence)} onClick={saveProject}>{tr("Сохранить проект","Save project")}</button>
    </div>
    {!media.is_image&&!media.is_sequence&&!media.is_cbz&&<>
      <div className="desk-row">
        <button className="btn btn-secondary" disabled={running||!!busy} onClick={()=>void scan()}>{busy?tr("Анализ…","Analyzing…"):tr("Проверить 8 фрагментов","Inspect 8 samples")}</button>
        <button className="btn btn-secondary" disabled={running||!!busy} onClick={()=>void scan(true)}>{tr("Карта всей серии","Episode map")}</button>
        {busy==="full"&&<button className="btn btn-ghost" onClick={()=>void invoke("cancel_inspection")}>{tr("Отмена","Cancel")}</button>}
        {onReview&&<button className="btn btn-ghost" onClick={onReview}>{tr("Сравнить модели на кадре","Compare models on a frame")}</button>}
      </div>
      <Remaster noise={samples.length?Math.min(4,Math.round(10*samples.map(s=>s.noise).sort((a,b)=>a-b)[Math.floor(samples.length*.75)])/10):undefined}/>
      {media.chapters_list?.filter(c=>c.role==="OP"||c.role==="ED").map(c=><p key={c.index}>{c.role==="OP"?tr("Опенинг","Opening"):tr("Эндинг","Ending")} / {formatDurationMs(Math.max(1,c.start_sec*1000),isEn)} – {formatDurationMs(c.end_sec*1000,isEn)}</p>)}
      <label className="check-row"><input type="checkbox" checked={!!render.adaptive_scenes} disabled={!eligible&&!render.adaptive_scenes} onChange={e=>update({adaptive_scenes:e.target.checked})}/>{tr("Адаптивные сцены / эксперимент","Adaptive scenes / experimental")}</label>
      <p className="field-hint">{tr("Для прогрессивного HD SDR от 15 с с постоянной частотой, без интерполяции и временного фильтра. Включите автоматическую модель ×2. Между резкими склейками используются Balanced или Sharp. Одинаковые участки начала и конца кэшируются.","For progressive constant-rate HD SDR over 15 s without interpolation or temporal filtering. Use automatic ×2. Selects Balanced or Sharp between hard cuts and caches matching opening and ending segments.")}</p>
      {!!samples.length&&<>
        {mapped&&<div className="desk-row">
          <button className="btn btn-secondary" disabled={render.trim_enabled||items.length!==1} onClick={applyCurve}>{tr("Применить шумоподавление по сценам","Apply scene denoising")}</button>
          <span>{render.trim_enabled||items.length!==1?tr("Для одного файла без обрезки","Single untrimmed file only"):render.restore.enabled&&render.restore.curve_source===media.path?tr("Карта применена","Map applied"):tr("На лицах и тексте сила ниже","Reduced on faces and text")}</span>
        </div>}
        {frame&&<figure className="scene-image"><img src={frame.url} alt={tr("Кадр из карты серии","Scene map frame")}/>{frame.row.faces.map(([x,y,w,h],i)=><i key={i} style={{left:x/3.2+"%",top:y/1.8+"%",width:w/3.2+"%",height:h/1.8+"%"}}/>)}{frame.row.face_tracks?.some(t=>t.length>1)&&<svg aria-label={tr("Движение лиц в выборке","Face motion in sample")} style={{position:"absolute",inset:0,width:"100%",height:"100%",pointerEvents:"none"}} viewBox="0 0 320 180" preserveAspectRatio="none">
          {frame.row.face_tracks.map((track,i)=><polyline key={i} points={track.map(p=>p.join(",")).join(" ")} fill="none" stroke="#ffd08c" strokeWidth="1.3" strokeLinecap="round"/>)}
        </svg>}</figure>}
        <div className="lab-chart" style={{overflowX:"auto",paddingBottom:26,gridTemplateColumns:"repeat("+samples.length+", minmax(64px,1fr))"}}>{samples.map(s=><div key={s.sec} title={s.model}><i style={{height:Math.max(3,s.luma/2.55)+"%"}}/><small>{formatDurationMs(s.sec*1000,isEn)}</small></div>)}</div>
        <p>{v&&v.height<720?tr("Для SD попробуйте SD Compact.","Try SD Compact for SD."):sharp>samples.length/2?tr("Сравните Sharp с Balanced на тонких контурах.","Check Sharp against Balanced on fine lines."):tr("Начните с Balanced для сохранения фактуры.","Start with Balanced to preserve texture.")}</p>
        <div className="table-wrap" style={{maxHeight:320,overflow:"auto"}}><table className="data-table"><thead><tr>{[tr("Время","Time"),tr("Модель","Model"),tr("Яркость","Luma"),tr("Шум","Noise"),tr("Контуры %","Edges %"),tr("Мерцание","Flicker"),tr("Признаки","Hints")].map(t=><th key={t}>{t}</th>)}</tr></thead>
          <tbody>{samples.map(r=><tr key={r.sec}><td><button className="btn btn-ghost btn-sm" disabled={!!busy||running} onClick={()=>void show(r)}>{formatDurationMs(r.sec*1000,isEn)}</button></td><td>{v&&v.height<720?"SD Compact":r.model==="hd-balanced"?"Balanced":"Sharp"}</td>{[r.luma,r.noise,r.edges,r.flicker].map((n,i)=><td key={i}>{n.toFixed(2)}</td>)}<td>{[r.unstable_pct>=3&&tr("Нестабильные контуры","Unstable edges")+" "+r.unstable_pct.toFixed(1)+"%",r.faces?.length>0&&tr("Лиц в кадре","Faces")+" · "+r.faces.length,r.thin_lines&&tr("Тонкие линии","Fine lines"),r.subtitle_band?tr("Возможны субтитры","Possible subtitles"):r.text_like&&tr("Возможен текст","Possible text"),r.luma<55&&tr("Тени","Dark"),r.noise>=1.6&&tr("Шум","Noise"),r.flicker>=1&&tr("Перепады","Fluctuation")].filter(Boolean).join(", ")||"—"}</td></tr>)}</tbody></table></div>
        <p className="field-hint">{tr("Оценки по 12 кадрам в каждой точке. Частые контрастные линии могут быть текстом. Перепады яркости могут быть частью сцены.","Estimates over 12 frames per sample. Dense edges may be lettering. Light changes can be intentional.")}</p>
      </>}
    </>}
    {message&&<p role="status">{message}</p>}
  </details>
}

export function Activity(){
  const {tr,isEn}=useI18n();
  const jobs=useStudioStore(s=>s.queue.jobs);
  const error=useStudioStore(s=>s.settingsWriteError||s.enqueueError);
  const [feedback,setFeedback]=useState("");
  const [open,setOpen]=useState(false);
  const recent=jobs.filter(j=>!j.preview_clip&&!j.comparison).slice().reverse();
  const done=recent.filter(j=>j.status==="done");
  async function report(){
    try{
      const path=await save({defaultPath:"Studio-report.csv",filters:[{name:"CSV",extensions:["csv"]}]});
      if(!path)return;
      const csv=[["File","State","Resolution","Bytes","Deep verification","Finished","Error"],...recent.map(j=>[j.file_name,j.status,j.verified_output?j.verified_output.width+"x"+j.verified_output.height:"",j.output_size,j.verified_output?.deep,j.finished_at,j.error])];
      const content="\uFEFF"+csv.map(r=>r.map(v=>'"'+String(v??"").replace(/^[=+\-@\t\r]/,"'$&").replaceAll('"','""')+'"').join(";")).join("\r\n");
      await invoke("save_text_file",{path,content});setFeedback(tr("Отчёт сохранён","Report saved"));
    }catch(e){setFeedback(String(e))}
  }
  return <div className="desk-activity no-drag" onKeyDown={e=>{if(e.key==="Escape")setOpen(false)}} onBlur={e=>{if(!e.currentTarget.contains(e.relatedTarget))setOpen(false)}}>
    <button className="btn btn-ghost btn-sm" aria-expanded={open} aria-label={tr("Центр уведомлений","Activity center")} title={tr("Уведомления и отчёт","Activity and report")} onClick={()=>setOpen(!open)}>
      <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.7" aria-hidden="true"><path d="M5 10a7 7 0 0 1 14 0v4l2 3H3l2-3zM10 20q2 3 4 0"/></svg>{error||recent.some(j=>j.status==="failed")?"!":""}
    </button>
    <section hidden={!open} className="activity-list">
      <h2>{tr("Задания и уведомления","Jobs and activity")}</h2>
      <AuditSchedule/>
      {error&&<p role="alert">{error}</p>}
      <p>{tr("Готово","Completed")} {done.length} / {recent.length} — {formatBytes(done.reduce((sum,j)=>sum+(j.output_size||0),0),isEn)}</p>
      {!!recent.length&&<button onClick={()=>void report()} className="btn btn-secondary btn-sm">{tr("Сохранить отчёт очереди","Save queue report")}</button>}
      {feedback&&<p>{feedback}</p>}
      {recent.slice(0,20).map(j=><div key={j.id}><strong>{j.file_name}</strong><p>{j.error||j.summary||j.status}</p></div>)}
    </section>
  </div>
}

export function Walkthrough({onOpen}:{onOpen:()=>void}){
  const {tr}=useI18n();
  const [step,setStep]=useState(0);
  const steps=[tr("Откройте серию или перетащите папку. Для нескольких серий выберите общий профиль.","Open an episode or drop a folder. Choose a shared profile for multiple files."),
    tr("Нажмите на обложку. В предпросмотре выберите «Сетка 2×2», чтобы увидеть разницу между моделями.","Click the cover and use the 2×2 grid to compare models."),
    tr("Сверьте размер и дорожки в сводке, запустите обработку. В очереди откройте «Сравнить в движении».","Check size and tracks, start rendering, then open motion comparison in the queue.")];
  return <details className="desk-lab"><summary>{tr("Первая серия за три шага","First episode in three steps")}</summary>
    <p>{step+1} / 3 — {steps[step]}</p><button className="btn btn-secondary btn-sm" onClick={()=>step===2?onOpen():setStep(step+1)}>{step===2?tr("Открыть файл","Open file"):tr("Далее","Next")}</button>
    {step>0&&<button className="btn btn-ghost btn-sm" onClick={()=>setStep(step-1)}>{tr("Назад","Back")}</button>}</details>;
}
