import {useEffect,useState} from "react";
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
    try { setSaved(key ? localStorage.getItem(key) || "" : ""); } catch {setSaved("");}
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
        try {if(name)localStorage.setItem(key,name);else localStorage.removeItem(key);setSaved(name);}
        catch {setSaved("");}
      }}/>{tr("Запомнить профиль","Remember profile")}</label>}
    <label className="check-row"><input type="checkbox" checked={render.skip_existing_outputs} onChange={e=>update({skip_existing_outputs:e.target.checked})}/>{tr("Пропускать готовые","Skip completed")}</label>
    <button className="btn btn-ghost btn-sm" type="button" onClick={()=>useStudioStore.getState().sortEpisodes()}>{tr("По номеру серии","Episode order")}</button>
  </div>
}
