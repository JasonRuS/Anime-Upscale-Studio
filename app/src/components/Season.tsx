import { readPreference, writePreference } from "../lib/storage";
import {invoke} from "@tauri-apps/api/core";
import {isTauriEnv} from "../stores/studioStore";
import {useRef,useEffect,useState} from "react";
import {useI18n} from "../i18n";
import {useStudioStore,normalizeRenderSettings,keepExportSettings} from "../stores/studioStore";
import {MediaCover} from "./MediaCover";
import {GlassSelect} from "./GlassSelect";
import {formatDurationMs} from "../lib/format";

export function RecentProjects(){
  const {tr,isEn}=useI18n();
  const jobs=useStudioStore(s=>s.queue.jobs);
  const probe=useStudioStore(s=>s.probePaths);
  const recent=[...jobs].reverse().filter(j=>!j.preview_clip&&!j.comparison&&!j.media.is_sequence)
    .filter((j,i,list)=>list.findIndex(x=>x.input===j.input)===i).slice(0,5);
  if(!recent.length)return null;
  return <section className="recent-projects">
    <h2>{tr("Недавние исходники","Recent sources")}</h2>
    <div>{recent.map(j=><button type="button" key={j.id} title={j.input} onClick={()=>void probe([j.input],false)}>
      <MediaCover media={j.media}/><strong>{j.file_name}</strong>
      <small>{j.media.video?.width}×{j.media.video?.height} {formatDurationMs(j.media.duration_ms||0,isEn)}</small>
    </button>)}</div>
  </section>
}

export function Season(){
  const {tr}=useI18n();
  const items=useStudioStore(s=>s.media),render=useStudioStore(s=>s.render);
  const profiles=useStudioStore(s=>s.profiles),hardware=useStudioStore(s=>s.hardware);
  const update=useStudioStore(s=>s.updateRender);
  const [selected,setSelected]=useState("");
  const first=items[0];
  const running=useStudioStore(s=>s.queue.running);
  const models=useStudioStore(s=>s.models);
  const generation=useRef(0);
  const [progress,setProgress]=useState<number|null>(null);
  const [report,setReport]=useState<{path:string;name:string;model:string}[]>([]);
  useEffect(()=>{
    setProgress(null);
    setReport([]);
    return ()=>{generation.current++};
  },[items,running]);
  async function analyze(){
    const id=++generation.current;
    setProgress(0);
    setReport([]);
    for(const [index,m] of items.entries()){
      let model="";
      try{
        const samples=await invoke<{model:string}[]>("scan_quality",{file:m.path,seconds:(m.duration_ms||0)/1000});
        if(samples.length>=6&&m.video){
          model=m.video.height<720?"sd-compact":
            samples.every(r=>r.model==="hd-sharp-balanced")?"hd-sharp-balanced":"hd-balanced";
        }
      }catch{ /* Keep the failed episode visible in the report. */ }
      if(id!==generation.current||useStudioStore.getState().queue.running)return;
      setReport(prev=>[...prev,{path:m.path,name:m.file_name,model}]);
      setProgress(index+1);
    }
    setProgress(null);
  }
  const eligible=report.filter(r=>!render.episode_overrides?.[r.path]&&!render.episode_overrides?.[r.name]
    &&models.some(m=>m.id===r.model&&m.installed));
  function applyReport(){
    update(prev=>{
      const overrides={...prev.episode_overrides};
      for(const r of eligible){
        if(!overrides[r.path]&&!overrides[r.name])overrides[r.path]={enabled:true,model:r.model};
      }
      return {...prev,episode_overrides:overrides};
    });
  }
  const seriesKey=(m:typeof first)=>{
    const dir=m.path.slice(0,Math.max(m.path.lastIndexOf("/"),m.path.lastIndexOf("\\"))+1);
    const title=m.file_name.replace(/(?:s\d{1,3}e\d{1,4}|\b\d{1,2}x\d{1,4}\b|(?:^|[\s._-])\d{1,4}(?=[\s._-]|$)).*$/i,"").trim();
    return (dir+title).toLowerCase();
  };
  const key=first && items.length>1 && items.every(m=>seriesKey(m)===seriesKey(first)) && seriesKey(first)
    ? "aus.series."+seriesKey(first) : "";
  const [saved,setSaved]=useState("");
  useEffect(()=>{
    setSelected("");
    try { setSaved(key ? readPreference(key) || "" : ""); } catch {setSaved("");}
  },[items,key]);
  const apply=(name:string)=>{
    const profile=profiles.find(p=>p.name===name);
    if(!profile)return;
    const next=normalizeRenderSettings(profile.render,items,hardware.encoders);
    update(()=>({...keepExportSettings(next,render),episode_overrides:render.episode_overrides}));
    setSelected(name);
  };
  if(items.length<2||items.some(m=>m.is_image||m.is_sequence||m.is_cbz))return null;
  return <div className="season-options">
    <strong>{tr("Серий","Episodes")} {items.length}</strong>
    <GlassSelect aria-label={tr("Профиль сезона","Season profile")} value={selected} onValueChange={apply}>
      <option value="" disabled>{tr("Профиль обработки сезона","Season processing profile")}</option>
      {profiles.map(p=><option key={p.name} value={p.name}>{p.name}</option>)}
    </GlassSelect>
    {key && saved && saved!==selected && profiles.some(p=>p.name===saved) &&
      <button type="button" className="btn btn-ghost btn-sm" onClick={()=>apply(saved)}>{tr("Вернуть профиль","Restore profile")} · {saved}</button>}
    {key && selected && <label className="check-row">
      <input type="checkbox" checked={saved===selected} onChange={e=>{
        const name=e.target.checked?selected:"";
        try {if(name)writePreference(key,name);else writePreference(key,null);setSaved(name);}
        catch {setSaved("");}
      }}/>{tr("Запомнить профиль","Remember profile")}</label>}
    <label className="check-row"><input type="checkbox" checked={render.skip_existing_outputs} onChange={e=>update({skip_existing_outputs:e.target.checked})}/>{tr("Пропускать готовые","Skip completed")}</label>
    <button className="btn btn-ghost btn-sm" type="button" onClick={()=>useStudioStore.getState().sortEpisodes()}>{tr("По номеру серии","Episode order")}</button>
    {isTauriEnv()&&<button type="button" className="btn btn-secondary btn-sm" disabled={running}
      onClick={()=>{if(progress===null)void analyze();else{generation.current++;setProgress(null)}}}>
      {progress===null?tr("Анализ сезона","Analyze season"):tr("Остановить","Stop")+" · "+progress+"/"+items.length}</button>}
    {report.length>0&&<details style={{flexBasis:"100%",minWidth:0}}>
      <summary>{tr("Рекомендации","Recommendations")} · {report.length}/{items.length}</summary>
      <div style={{maxHeight:180,overflow:"auto",overflowWrap:"anywhere"}}>
        {report.map(r=><p key={r.path}>{r.name} · {r.model||tr("Недостаточно данных","Insufficient data")}
          {r.model&&!eligible.includes(r)&&tr(" · пропуск (есть настройки или нет модели)"," · skipped (override or missing model)")}</p>)}
      </div>
      {render.adaptive_scenes||render.chain.length!==1?
        <p>{tr("Для применения выберите одну модель без смены по сценам.","Use one model without adaptive scenes to apply.")}</p>:
        <button type="button" className="btn btn-secondary btn-sm" disabled={progress!==null||!eligible.length}
          onClick={applyReport}>{tr("Применить к сериям без настроек","Apply to episodes without overrides")} · {eligible.length}</button>}
    </details>}
  </div>
}
