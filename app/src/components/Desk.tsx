import { readPreference, writePreference, savePreference, checkBackground } from "../lib/storage";
import {useEffect,useRef,useState} from "react";
import type {GpuTelemetry} from "../types";
import {useI18n} from "../i18n";

export function DeskSettings(){
  const {tr}=useI18n();
  const [palette,setPalette]=useState(readPreference("desk.palette")||"default");
  const [image,setImage]=useState(readPreference("desk.image")||"coast");
  const [error,setError]=useState(false);
  function choose(key:"palette"|"image",value:string){
    savePreference("desk."+key,value);
    if(key==="image")setImage(value);else setPalette(value);
    applyDesk();
  }
  async function load(file:File){
    try{
      const bitmap=await createImageBitmap(file);
      const canvas=document.createElement("canvas");
      const factor=Math.min(1,1920/bitmap.width,1200/bitmap.height);
      canvas.width=bitmap.width*factor;canvas.height=bitmap.height*factor;
      canvas.getContext("2d")!.drawImage(bitmap,0,0,canvas.width,canvas.height);
      bitmap.close();
      let url=canvas.toDataURL("image/webp",.9);
      if(url.length>750_000)url=canvas.toDataURL("image/webp",.65);
      checkBackground(url);
      writePreference("desk.custom",url);
      choose("image","custom");setError(false);
    }catch{setError(true)}
  }
  return <div className="desk-settings">
    <strong>{tr("Акцент","Accent")}</strong>
    <div className="seg-row">{[["default",tr("Цвет темы","Theme")],["honey",tr("Янтарь","Amber")],["ice",tr("Лёд","Ice")],["cover",tr("Из кадра","From frame")]].map(([v,label])=>
      <button key={v} type="button" className="seg-btn" data-active={palette===v} aria-pressed={palette===v} onClick={()=>choose("palette",v)}>{label}</button>)}</div>
    <strong>{tr("Фон импорта","Import background")}</strong>
    <div className="seg-row">{[["coast",tr("Побережье","Coast")],["plain",tr("Без рисунка","Plain")]].map(([v,label])=>
      <button key={v} type="button" className="seg-btn" data-active={image===v} aria-pressed={image===v} onClick={()=>{try{writePreference("desk.custom",null);choose("image",v)}catch{setError(true)}}}>{label}</button>)}
      <label className="btn btn-secondary btn-sm desk-upload">{tr("Свой рисунок","Choose image")}
        <input type="file" accept="image/png,image/jpeg,image/webp" onChange={e=>{const f=e.target.files?.[0];if(f)void load(f);e.target.value=""}}/>
      </label>
    </div>
    {error&&<span role="alert">{tr("Не удалось сохранить фон. Попробуйте изображение поменьше.","Could not save this image. Try a smaller one.")}</span>}
  </div>
}

export function applyDesk(){
  const root=document.documentElement;
  root.dataset.light=readPreference("desk.light")||"false";
  root.dataset.solid=readPreference("desk.solid")||"false";
  root.dataset.side=readPreference("desk.side")||"right";
  root.dataset.palette=readPreference("desk.palette")||"default";
  const image=readPreference("desk.image");
  root.dataset.art=image||"coast";
  const url=readPreference("desk.custom");
  if(image==="plain")root.style.setProperty("--desk-art","none");
  else if(image==="custom"&&url?.startsWith("data:image/"))root.style.setProperty("--desk-art","url("+url+")");
  else root.style.removeProperty("--desk-art");
}

export function Splitter(){
  const {tr}=useI18n();
  const clamp=(n:number)=>Math.min(450,Math.max(270,n));
  const [width,setWidth]=useState(()=>clamp(Number(readPreference("desk.width"))||310));
  const start=useRef([0,0]);
  useEffect(()=>{
    document.documentElement.style.setProperty("--inspector",width+"px");
    savePreference("desk.width",String(width));
  },[width]);
  return <div className="desk-splitter" role="separator" aria-label={tr("Ширина сводки","Summary width")}
    aria-valuemin={270} aria-valuemax={450} aria-valuenow={width} aria-orientation="vertical" tabIndex={0}
    onDoubleClick={()=>setWidth(310)}
    onPointerDown={e=>{start.current=[e.clientX,width];e.currentTarget.setPointerCapture(e.pointerId)}}
    onPointerMove={e=>{if(e.currentTarget.hasPointerCapture(e.pointerId))setWidth(clamp(start.current[1]+(document.documentElement.dataset.side==="left"?-1:1)*(start.current[0]-e.clientX)))}}
    onKeyDown={e=>{if(["ArrowLeft","ArrowRight"].includes(e.key)){e.preventDefault();setWidth(clamp(width+(document.documentElement.dataset.side==="left"?-1:1)*(e.key==="ArrowLeft"?10:-10)))}}}/>;
}

export function GpuChart({points}:{points:GpuTelemetry[]}){
  const {tr}=useI18n();
  if(points.length<2)return null;
  const values=[points.map(p=>p.gpu_load_pct),points.map(p=>p.temp_c),points.map(p=>p.vram_total_bytes?100*p.vram_used_bytes/p.vram_total_bytes:null)];
  return <div className="gpu-chart">{values.map((row,i)=>{
    const value=row[row.length-1];
    if(value==null)return null;
    const label=["GPU",tr("Температура","Temperature"),"VRAM"][i];
    return <div key={i}><span>{label}</span>
      <svg viewBox="0 0 120 32" preserveAspectRatio="none" aria-hidden="true">
        <path fill="none" stroke="currentColor" strokeWidth="1.7" d={row.map((v,j)=>v==null?"":(j===0||row[j-1]==null?"M":"L")+(120-(row.length-1-j)*4)+" "+(31-Math.min(100,v)*.3)).join(" ")}/>
      </svg><b>{Math.round(value)}{i===1?" °C":"%"}</b></div>
  })}<small>{tr("Шаг 2 с, до одной минуты","2 s intervals, up to 1 minute")}</small></div>
}
