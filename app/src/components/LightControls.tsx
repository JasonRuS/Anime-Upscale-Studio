import {useRef} from "react";
import {open} from "@tauri-apps/plugin-dialog";
import {useStudioStore,isTauriEnv} from "../stores/studioStore";
import {useI18n} from "../i18n";
import {useRenderResult} from "../lib/renderResult";
import {selectInterpolation} from "../lib/interpolation";
import {formatFps,formatRifeFactor} from "../lib/format";
import {changeEncoder,KNOWN_ENCODERS,presetsFor} from "../lib/encoders";
import type {MediaInfo,RenderSettings,RifeSettings} from "../types";
import {StudioIcon} from "./StudioIcon";

type Source = {active:MediaInfo};

function Switch({label,checked,change,disabled=false,hint}:{
  label:string;checked:boolean;change:(v:boolean)=>void;disabled?:boolean;hint?:string;
}){
  return <label className="g-toggle check-row">
    <span>{label}{hint&&<small>{hint}</small>}</span>
    <input type="checkbox" className="switch-control" role="switch" checked={checked} disabled={disabled}
      onChange={e=>change(e.target.checked)}/>
  </label>;
}

export function LightScale(){
  const {tr,isEn}=useI18n();
  const r=useStudioStore(s=>s.render),update=useStudioStore(s=>s.updateRender);
  const first=r.chain[0];
  const scale=useStudioStore(s=>s.models.find(m=>m.id===first?.model)?.scale);
  const {chain}=useRenderResult();
  const step=chain.steps[0];
  if(!first || r.chain.length!==1 || (!r.auto_model && scale!==2)){
    return <small>{tr("Масштаб этой цепочки можно изменить в Studio.","Edit the scale of this chain in Studio.")}</small>;
  }
  const height=first.resize_mode==="height";
  const values=[...new Set([50,60,70,75,80,90,100,...(height?[]:[first.resize_pct])])].sort((a,b)=>a-b);
  return <div className="g-control">
    <label>{tr("Масштаб модели","Model scaling")}
      <select id="light-scale" value={height?"height":first.resize_pct} onChange={e=>
        update({chain:[{...first,resize_mode:"percent",resize_pct:Number(e.target.value),resize_height:0}]})}>
        {height&&<option value="height" disabled>{tr("Вход","Input")} · {first.resize_height}p</option>}
        {values.map(p=><option key={p} value={p}>×{(p/50).toLocaleString(isEn?"en":"ru")} · {tr("вход","input")} {p}%</option>)}
      </select>
    </label>
    {step&&<small className="g-dims">{tr("Вход","Input")} {step.pre_w}×{step.pre_h} → {step.out_w}×{step.out_h}
      {r.final_size.mode!=="model"&&<><br/>{tr("После подгонки","Final output")} · {chain.final_w}×{chain.final_h}</>}
    </small>}
  </div>;
}

export function LightFilters({active}:Source){
  const {tr,isEn}=useI18n();
  const r=useStudioStore(s=>s.render),update=useStudioStore(s=>s.updateRender);
  const models=useStudioStore(s=>s.rifeModels),vs=useStudioStore(s=>s.vsdrbaInstalled);
  const {fpsNum,fpsDen,skipsRife}=useRenderResult();
  const f=r.rife, native=f.engine==="rife", video=!active.is_image&&!active.is_cbz;
  const patch=(next:Partial<RifeSettings>)=>update({rife:{...f,...next}});
  const factor=f.factor+"/"+f.factor_den;
  const factors=["2/1","5/2","3/1","4/1"];
  const choices=native?models:[
    {code:"4.26",name:"RIFE 4.26",installed:true},{code:"4.26.heavy",name:"RIFE 4.26 Heavy",installed:true},
    {code:"4.22.lite",name:"RIFE 4.22 Lite",installed:true}
  ];
  const interpolating=f.enabled&&!skipsRife;
  const temporal=r.temporal.enabled;
  const skipDrawings=f.preserve_rhythm||(f.reuse_held_in_rife&&(!r.upscale_enabled||r.reuse_held_frames));
  return <>
    {video&&<>
      <label>{tr("Интерполяция","Interpolation")}
        <select id="light-interpolation" value={f.enabled?f.engine:"off"} onChange={e=>
          update({rife:selectInterpolation(f,e.target.value as "off"|RifeSettings["engine"])})}>
          <option value="off">{tr("Выключена","Off")}</option>
          <option value="rife">RIFE</option>
          <option value="vsdrba" disabled={!vs}>VS-DRBA{!vs&&tr(" · не установлен"," · not installed")}</option>
        </select>
      </label>
      {f.enabled&&<>
        <label>{tr("Модель интерполяции","Interpolation model")}
          <select id="light-rife-model" value={f.model} onChange={e=>patch({model:e.target.value})}>
            {!choices.some(m=>m.code===f.model)&&<option disabled value={f.model}>{f.model}</option>}
            {choices.map(m=><option key={m.code} value={m.code} disabled={!m.installed}>{m.name}{!m.installed&&tr(" · нет"," · missing")}</option>)}
          </select>
        </label>
        <label>{tr("Частота кадров","Frame rate")} · {formatFps(fpsNum,fpsDen,false,isEn)}
          <select id="light-fps" value={factor} onChange={e=>{
            const [factor,factor_den]=e.target.value.split("/").map(Number);
            patch({factor,factor_den});
          }}>
            {[...new Set([...factors,factor])].map(v=>{
              const [n,d]=v.split("/").map(Number);
              return <option key={v} value={v}>{formatRifeFactor(n,d,isEn)}</option>;
            })}
          </select>
        </label>
        <Switch label={tr("Пропускать при 50 кадр/с и выше","Skip at 50 fps or higher")} checked={f.skip_high_fps}
          hint={skipsRife?tr("Для этого файла интерполяция пропущена.","Interpolation skipped for this file."):undefined}
          change={v=>patch({skip_high_fps:v})}/>
        {native&&<>
          <Switch label={tr("Улучшенный детектор смены сцен","Enhanced scene-cut detection")}
            hint={tr("Не смешивать кадры на резких склейках.","Avoid blending frames across cuts.")}
            disabled={f.preserve_rhythm} checked={f.scene_detect_enhanced||f.preserve_rhythm} change={v=>patch({scene_detect_enhanced:v})}/>
          {r.upscale_enabled&&<Switch label={tr("RIFE до масштабирования","RIFE before upscaling")} checked={f.before_upscale} change={v=>patch({before_upscale:v})}/>}
        </>}
      </>}
      <Switch label="Temporal Fix" checked={temporal} change={v=>update({temporal:{...r.temporal,enabled:v}})}
        hint={tr("Снижает мерцание, отключает пропуск дублей.","Reduces flicker and disables duplicate reuse.")}/>
      {!interpolating&&r.upscale_enabled&&<Switch label={tr("Ускорять статичные сцены","Speed up still scenes")}
        hint={temporal?tr("Отключите Temporal Fix.","Turn off Temporal Fix."):
          tr("Для дублей используется готовый кадр. Длительность сохраняется.","Reuse processed frames without changing duration.")}
        disabled={temporal} checked={!temporal&&r.reuse_held_frames} change={v=>update({reuse_held_frames:v})}/>}
      {interpolating&&native&&<>
        {f.preserve_rhythm&&<Switch label={tr("Сохранять ритм рисунка","Preserve drawing rhythm")}
          checked change={v=>patch({preserve_rhythm:v})} hint={tr("Включает детектор смены сцен и пропуск дублей.","Enables cut detection and duplicate skipping.")}/>}
        <Switch label={tr("Не интерполировать дубли","Skip identical drawings in RIFE")}
          disabled={temporal||f.preserve_rhythm} checked={!temporal&&skipDrawings}
          hint={temporal?tr("Отключите Temporal Fix.","Turn off Temporal Fix."):
            tr("Не добавлять движение между одинаковыми рисунками.","Keep still drawings still.")}
          change={v=>update({rife:{...f,reuse_held_in_rife:v},...(v&&r.upscale_enabled?{reuse_held_frames:true}:{})})}/>
      </>}
    </>}
    <Switch label={tr("Убрать полосы градиента","Deband")} checked={r.mastering.deband} change={v=>update({mastering:{...r.mastering,deband:v}})}/>
  </>;
}

// Keep these exclusions aligned with engine::video_container_supported.
function compatible(container:string,encoder:string){
  if(container==="mp4")return !["ffv1","prores_ks","dnxhd"].includes(encoder);
  if(container==="mov")return !["ffv1","libsvtav1"].includes(encoder);
  return true;
}

export function LightExport({active}:Source){
  const {tr,isEn}=useI18n();
  const r=useStudioStore(s=>s.render),update=useStudioStore(s=>s.updateRender);
  const encoders=useStudioStore(s=>s.hardware.encoders);
  const video=!active.is_image&&!active.is_cbz;
  const enc=r.encode,name=enc.encoder,container=r.container;
  const available=encoders.filter(e=>compatible(container,e.name));
  const encodeWith=(next:string)=>changeEncoder(enc,next,encoders.find(e=>e.name===next),isEn);
  const presets=presetsFor(name,isEn);
  const dirty=useRef(false);
  const saveQuality=()=>{if(dirty.current){dirty.current=false;update({},true)}};
  const quality=name.endsWith("nvenc")?"CQ":name.endsWith("qsv")?"ICQ":name.endsWith("amf")?"QP":"CRF";
  const setContainer=(next:RenderSettings["container"])=>{
    const fallback=encoders.find(e=>compatible(next,e.name));
    update({container:next,...(!compatible(next,name)&&fallback?{encode:encodeWith(fallback.name)}:{})},true);
  };
  const templates=[
    ["{name} [{res}]",tr("Имя + разрешение","Name + resolution")],
    ["{name}",tr("Исходное имя","Source name")],
    ["{name} [{res} {fps}]",tr("Имя + разрешение и FPS","Name + resolution and FPS")],
    ["{name} [{model}]",tr("Имя + модель","Name + model")],
    ["{name} [{res} {codec}]",tr("Имя + разрешение и кодек","Name + resolution and codec")],
    ["{name} {s00e00}",tr("Имя + сезон и серия","Name + season and episode")]
  ];
  return <>
    {video?<><label>{tr("Контейнер","Container")}
      <select id="light-container" value={container} onChange={e=>setContainer(e.target.value as RenderSettings["container"])}>
        {["mp4","mkv","mov","seq_png","seq_webp"].map(c=><option key={c} value={c}>
          {c.startsWith("seq_")?tr("Кадры ","Frames ")+c.slice(4).toUpperCase():c.toUpperCase()}
        </option>)}
      </select>
    </label>
    {container.startsWith("seq_")?<small>{tr("Отдельные кадры без звука и субтитров.","Individual frames without audio or subtitles.")}</small>:<>
      <label>{tr("Кодер","Encoder")}
        <select id="light-encoder" value={available.some(e=>e.name===name)?name:""} onChange={e=>update({encode:encodeWith(e.target.value)},true)}>
          {!available.some(e=>e.name===name)&&<option value="" disabled>{tr("Выберите доступный кодер","Select an available encoder")}</option>}
          {available.map(e=>{
            const spec=KNOWN_ENCODERS.find(k=>k.name===e.name);
            return <option key={e.name} value={e.name}>{spec?(isEn?spec.labelEn:spec.labelRu):e.name}</option>;
          })}
        </select>
      </label>
      {presets.length>0&&available.some(e=>e.name===name)&&<>
        <label>{tr("Пресет кодера","Encoder preset")}
          <select id="light-preset" value={enc.preset} onChange={e=>update({encode:{...enc,preset:e.target.value}},true)}>
            {!presets.some(([v])=>v===enc.preset)&&<option value={enc.preset}>{enc.preset||tr("По умолчанию","Default")}</option>}
            {presets.map(([v,label])=><option key={v} value={v}>{label}</option>)}
          </select>
        </label>
        {enc.rate_mode==="quality"?<label>{tr("Качество","Quality")} · {quality} {enc.quality}
          <input id="light-quality" type="range" min={name.startsWith("libx")?0:1} max={name==="libsvtav1"?63:51}
            value={enc.quality} onChange={e=>{dirty.current=true;update({encode:{...enc,quality:e.target.valueAsNumber}})}}
            onBlur={saveQuality} onPointerUp={saveQuality} onKeyUp={saveQuality}/>
          <small>{tr("Меньше значение — выше качество и больше файл.","Lower values mean better quality and larger files.")}</small>
        </label>:<button type="button" onClick={()=>update({encode:{...enc,rate_mode:"quality"}},true)}>
          {enc.rate_mode==="bitrate"?enc.bitrate_mbps+" Mbps":enc.target_size_mb+" MB"} → {quality} {enc.quality}
        </button>}
      </>}
    </>}</>:<label>{tr("Формат","Format")}
      <select value={active.is_cbz?r.manga_format:r.image_format} onChange={e=>update(active.is_cbz?
        {manga_format:e.target.value as RenderSettings["manga_format"]}:{image_format:e.target.value as RenderSettings["image_format"]},true)}>
        {(active.is_cbz?["cbz","pdf"]:["png","webp"]).map(v=><option value={v} key={v}>{v.toUpperCase()}</option>)}
      </select>
    </label>}
    <label>{tr("Шаблон имени файла","Filename template")}
      <select id="light-template" value={r.name_template} onChange={e=>update({name_template:e.target.value},true)}>
        {!templates.some(([v])=>v===r.name_template)&&<option value={r.name_template}>{r.name_template||tr("По умолчанию","Default")}</option>}
        {templates.map(([v,label])=><option key={v} value={v}>{label}</option>)}
      </select>
    </label>
    <details className="g-custom-name">
      <summary>{tr("Свой шаблон","Custom template")}</summary>
      <input type="text" aria-label={tr("Имя без расширения","Name without extension")} value={r.name_template}
        onChange={e=>update({name_template:e.target.value})} onBlur={()=>update({},true)}/>
      <small>{"{name} · {res} · {size} · {fps} · {model} · {codec} · {date} · {s00e00}"}</small>
    </details>
    <div className="g-control">
      <span>{tr("Папка экспорта","Output folder")}</span>
      <button type="button" title={r.output_dir} onClick={async()=>{
        if(!isTauriEnv())return;
        const dir=await open({directory:true});
        if(typeof dir==="string")update({output_dir:dir},true);
      }}><StudioIcon name="folder"/>{r.output_dir||tr("Рядом с исходником","Beside source")}</button>
      {r.output_dir&&<button type="button" className="g-more" onClick={()=>update({output_dir:""},true)}>{tr("Сохранять рядом с исходником","Save beside source")}</button>}
    </div>
    <Switch label={tr("Пропускать готовые","Skip completed")} checked={r.skip_existing_outputs} change={v=>update({skip_existing_outputs:v},true)}/>
  </>;
}
