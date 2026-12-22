import {useEffect, useRef, useState} from "react";
import {motion} from "motion/react";
import {invoke} from "@tauri-apps/api/core";
import {LightScale,LightFilters,LightExport} from "./LightControls";
import {isTauriEnv,useStudioStore} from "../stores/studioStore";
import {useI18n} from "../i18n";
import type {MediaInfo,PreviewFrame,FilmstripThumb} from "../types";
import {formatDurationMs, formatFps} from "../lib/format";
import {initialPreviewPosition,loadFilmstrip,previewTimecode,savePreviewPosition} from "../lib/previewMedia";
import {PreviewFilmstrip} from "./PreviewFilmstrip";
import {MediaCover} from "./MediaCover";
import {StudioIcon} from "./StudioIcon";
import coast from "../assets/coast.png";

type Props={active:MediaInfo;add:()=>void;folder:()=>void;onReview:()=>void;onAdvanced:()=>void};

function Episodes(){
  const {tr}=useI18n();
  const files=useStudioStore(s=>s.media), index=useStudioStore(s=>s.selectedIdx);
  const excluded=useStudioStore(s=>s.excluded), change=useStudioStore(s=>s.setExcluded);
  const select=useStudioStore(s=>s.setSelectedIdx);
  const size=5, pages=Math.ceil(files.length/size);
  const [offset,setOffset]=useState(Math.floor(index/size));
  const page=Math.min(offset,pages-1);
  const anchor=useRef<string|null>(null);
  useEffect(()=>setOffset(Math.floor(index/size)),[index,files]);
  function toggle(i:number,range:boolean){
    const next=new Set(excluded);
    const checked=next.has(files[i].path);
    const previous=files.findIndex(f=>f.path===anchor.current);
    const start=range&&previous>=0?previous:i;
    for(let n=Math.min(i,start);n<=Math.max(i,start);n++){
      if(checked)next.delete(files[n].path);else next.add(files[n].path);
    }
    if(!range||previous<0)anchor.current=files[i].path;
    change(next);
  }
  return <>
    <div className="g-selection">
      <span>{files.length-excluded.size} / {files.length}</span>
      <button type="button" onClick={()=>{anchor.current=null;change(new Set(excluded.size?[]:files.map(f=>f.path)))}}>
        {excluded.size?tr("Выбрать все","Select all"):tr("Снять выбор","Clear selection")}
      </button>
      {pages>1&&<>
        <button type="button" aria-label={tr("Назад","Previous")} disabled={!page} onClick={()=>setOffset(page-1)}>‹</button>
        <span>{page+1}/{pages}</span>
        <button type="button" aria-label={tr("Далее","Next")} disabled={page+1>=pages} onClick={()=>setOffset(page+1)}>›</button>
      </>}
    </div>
    <div className="g-episodes">
      {files.slice(page*size,(page+1)*size).map((file,n)=>{
        const i=page*size+n;
        return <div key={file.path} className="g-episode" data-active={index===i}>
          <button type="button" aria-pressed={index===i} title={file.path} onClick={()=>select(i)}>
            <MediaCover media={file}/><span>{String(i+1).padStart(2,"0")} · {file.file_name}</span>
          </button>
          <label><input type="checkbox" checked={!excluded.has(file.path)} aria-label={tr("Обработать ","Process ")+file.file_name}
            onChange={e=>toggle(i,(e.nativeEvent as MouseEvent).shiftKey===true)}/></label>
        </div>;
      })}
    </div>
  </>;
}

function Viewer({active,onReview}:Pick<Props,"active"|"onReview">){
  const {tr}=useI18n();
  const render=useStudioStore(s=>s.render),running=useStudioStore(s=>s.queue.running);
  const count=useStudioStore(s=>s.media.length);
  const [sec,seek]=useState(()=>initialPreviewPosition(active));
  const [still,setStill]=useState<string>();
  const [frames,setFrames]=useState<FilmstripThumb[]>([]);
  const [episode,setEpisode]=useState(count>1||!active.duration_ms);
  const [zoom,setZoom]=useState(false),[split,setSplit]=useState(48);
  const [mode,setMode]=useState(0),[busy,setBusy]=useState(false);
  const [frame,setFrame]=useState<PreviewFrame>();
  const [error,setError]=useState("");
  const request=useRef(0);
  const canSeek=!!active.duration_ms&&!active.is_image&&!active.is_sequence&&!active.is_cbz;
  const duration=(active.duration_ms??0)/1000;
  useEffect(()=>{if(count>1)setEpisode(true)},[count]);
  useEffect(()=>{
    setStill(undefined);
    if(!isTauriEnv()){setStill(coast);return}
    if(running)return;
    let live=true;
    const timer=setTimeout(()=>void invoke<string>("wizard_source_frame",{media:active,sec,sequenceFps:render.sequence_fps,maxWidth:1280})
      .then(url=>{if(live)setStill(url)}).catch(e=>{if(live)setError(String(e))}),100);
    return ()=>{live=false;clearTimeout(timer)};
  },[active,sec,render.sequence_fps,running]);
  useEffect(()=>{
    if(episode||!canSeek||running||!isTauriEnv())return;
    let live=true;
    void loadFilmstrip(active).then(list=>{if(live)setFrames(list)}).catch(e=>{if(live)setError(String(e))});
    return ()=>{live=false};
  },[active,episode,canSeek,running]);
  useEffect(()=>{
    setFrame(undefined);setMode(0);setBusy(false);setError("");
    return ()=>{
      if(request.current && isTauriEnv())void invoke("close_preview").catch(()=>{});
      request.current=0;
    };
  },[render,active,sec,running]);
  const serial=useRef(0);
  async function show(next:number){
    if(!next||frame){setMode(next);return}
    if(!isTauriEnv()){onReview();return}
    const id=++serial.current;
    request.current=id;
    setBusy(true);setError("");
    try{
      const result=await invoke<PreviewFrame>("preview_frame",{media:active,render,sec,maxWidth:0});
      if(request.current===id){setFrame(result);setMode(next)}
    }catch(e){if(request.current===id)setError(String(e))}
    finally{if(request.current===id)setBusy(false)}
  }
  const original=frame?.source||still;
  function go(value:number){seek(value);savePreviewPosition(active.path,value)}
  return <div className="g-view">
    {still&&<img className="g-aura" src={still} alt=""/>}
    <div className="g-screen" data-zoom={zoom}>
      {mode!==0&&frame&&<img src={frame.output} alt={tr("После обработки","Processed")}/>}
      {mode!==2&&original&&<div className="g-source" style={{clipPath:mode===1?"inset(0 "+(100-split)+"% 0 0)":undefined}}>
        <img src={original} alt={tr("Исходный кадр","Original frame")}/>
      </div>}
      {!original&&!error&&<span>{running?tr("Идёт обработка","Rendering"):tr("Открываем кадр…","Loading frame…")}</span>}
      {mode!==2&&original&&<small>{tr("До","Before")} · {active.video?.height}px</small>}
      {mode!==0&&frame&&<small className="g-after">{tr("После","After")} · {frame.out_height}px</small>}
      {mode===1&&frame&&<><i style={{left:split+"%"}}>↔</i>
        <input aria-label={tr("Граница сравнения","Comparison split")} type="range" min="0" max="100" value={split} onChange={e=>setSplit(e.target.valueAsNumber)}/></>}
      {busy&&<span role="status">{tr("Обрабатываем кадр…","Processing frame…")}</span>}
    </div>
    <div className="g-tools">
      {[tr("До","Before"),tr("Сравнить","Compare"),tr("После","After")].map((label,i)=>
        <button type="button" key={i} disabled={busy||running||(!original&&i>0)} aria-pressed={mode===i} onClick={()=>void show(i)}>{label}</button>)}
      <time>{previewTimecode(sec).slice(0,8)}</time>
      <button type="button" aria-pressed={zoom} onClick={()=>setZoom(!zoom)}>{zoom?"1×":"2×"}</button>
      <button type="button" disabled={busy} onClick={onReview}>{tr("Просмотр","Review")} ↗</button>
    </div>
    {error&&<div role="alert">{error}</div>}
    <div className="g-strip">
      <div className="g-tabs">
        <button type="button" aria-pressed={episode||!canSeek} onClick={()=>setEpisode(true)}>{tr("Серии","Episodes")}</button>
        {canSeek&&<button type="button" aria-pressed={!episode} onClick={()=>setEpisode(false)}>{tr("Кадры","Frames")}</button>}
      </div>
      {episode||!canSeek?<Episodes/>:<div className="g-film">
        <PreviewFilmstrip frames={frames} duration={duration} position={sec} onSeek={go}/>
        <input type="range" min="0" step=".01" max={Math.max(0,duration-.05)} aria-label={tr("Позиция","Position")} value={sec} onChange={e=>go(e.target.valueAsNumber)}/>
      </div>}
    </div>
  </div>;
}

function Inspector({onAdvanced,active}:Pick<Props,"onAdvanced"|"active">){
  const {tr}=useI18n();
  const [tab,setTab]=useState(0);
  const r=useStudioStore(s=>s.render),update=useStudioStore(s=>s.updateRender);
  const models=useStudioStore(s=>s.models);
  const settings=useStudioStore(s=>s.openSettingsPage);
  const options=[
    ["hd-balanced",tr("Баланс","Balanced"),tr("Мягкие градиенты","Smooth gradients")],
    ["hd-sharp-balanced",tr("Детали","Detail"),tr("Чёткие контуры","Sharp outlines")],
    ["hd-performance",tr("Скорость","Speed"),tr("Быстрый проход","Fast pass")],
    ["hd-sharp-performance",tr("Скорость + детали","Speed + detail"),tr("Быстро и чётко","Fast, crisp outlines")],
  ];
  const toggle=(name:string,value:boolean,change:(next:boolean)=>void)=>
    <label className="g-toggle check-row">{name}<input type="checkbox" className="switch-control" role="switch" checked={value} onChange={e=>change(e.target.checked)}/></label>;
  const size=r.final_size;
  return <aside className="g-inspector">
    <div className="g-tabs">{[tr("Модель","Model"),tr("Фильтры","Filters"),tr("Экспорт","Export")].map((label,i)=>
      <button key={i} type="button" aria-pressed={tab===i} onClick={()=>setTab(i)}>{label}</button>)}</div>
    <motion.div key={tab} className="g-fields" initial={{opacity:.75,y:3}} animate={{opacity:1,y:0}} transition={{duration:.16}}>
      {tab===0&&<>
        {toggle(tr("Масштабирование","Upscaling"),r.upscale_enabled,v=>update({upscale_enabled:v}))}
        {toggle(tr("Автовыбор модели","Auto model"),r.auto_model,v=>update({auto_model:v,upscale_enabled:true}))}
        <div className="g-models">{options.map(([id,name,detail])=>{
          const model=models.find(m=>m.id===id);
          const keepScale=r.chain.length===1 && (r.auto_model||models.find(m=>m.id===r.chain[0].model)?.scale===2);
          const current=r.upscale_enabled&&!r.auto_model&&r.chain.length===1&&r.chain[0].model===id;
          return <button type="button" className="g-model" key={id} title={model?.name} aria-pressed={current} disabled={!model?.installed}
            onClick={()=>update({auto_model:false,upscale_enabled:true,chain:[{...(keepScale?r.chain[0]:{resize_mode:"percent",resize_pct:100,resize_height:0}),model:id}]})}>
            <span>{name}<small>{model?.installed?detail:tr("Не установлена","Not installed")}</small></span>
            <span>{current?"✓":model?.scale?model.scale+"×":""}</span>
          </button>;
        })}</div>
        {!r.auto_model&&r.upscale_enabled&&(r.chain.length!==1||!options.some(([id])=>id===r.chain[0].model))&&<small>{r.chain.map(c=>c.model).join(" → ")}</small>}
        <label>{tr("Размер кадра","Frame size")}
          <select value={size.mode==="height"?size.height:size.mode} onChange={e=>{
            const v=e.target.value;
            update({final_size:v==="model"||v==="source"?{mode:v}:{mode:"height",height:Number(v)}});
          }}>
            <option value="model">{tr("По модели","Model scale")}</option><option value="source">{tr("Исходный","Source")}</option>
            {size.mode==="percent"&&<option disabled value="percent">{size.percent}%</option>}
            {[...new Set([720,1080,1440,2160,...(size.mode==="height"?[size.height]:[])])].map(h=><option key={h} value={h}>{h}p</option>)}
          </select>
        </label>
        {r.upscale_enabled&&<LightScale/>}
      </>}
      {tab===1&&<LightFilters active={active}/>}
      {tab===2&&<LightExport active={active}/>}
    </motion.div>
    <button className="g-more" type="button" onClick={()=>tab===2?settings("export"):onAdvanced()}>{tr("Все настройки","All settings")} ↗</button>
  </aside>;
}

export function Graphite({active,add,folder,onReview,onAdvanced}:Props){
  const {tr,isEn}=useI18n();
  const clear=useStudioStore(s=>s.clearMedia),probing=useStudioStore(s=>s.probing);
  const v=active.video;
  return <>
    <div className="g-head">
      <div><h2 title={active.path}>{active.file_name}</h2>
        <small>{v&&v.width+" × "+v.height}{v&&v.fps_num>0&&" · "+formatFps(v.fps_num,v.fps_den,false,isEn)} {active.duration_ms?" · "+formatDurationMs(active.duration_ms,isEn):""}</small>
      </div>
      <button type="button" disabled={probing} onClick={add}>＋ {tr("Добавить","Add")}</button>
      <button type="button" disabled={probing} onClick={folder}><StudioIcon name="folder"/>{tr("Папка","Folder")}</button>
      <button type="button" disabled={probing} onClick={clear}>{tr("Очистить","Clear")}</button>
    </div>
    <div className="g-grid">
      <Viewer key={active.path} active={active} onReview={onReview}/>
      <Inspector onAdvanced={onAdvanced} active={active}/>
    </div>
  </>;
}
