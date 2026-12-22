import { readPreference, savePreference } from "../lib/storage";
import {Children,Fragment,useState,type ReactNode} from "react";
import {useI18n} from "../i18n";

export function PanelDeck({name,labels,children,columns=false}:{name:string;labels:string[];children:ReactNode;columns?:boolean}){
 const {tr}=useI18n();
 const slots=Children.map(children,v=>({v}))??[];
 const key="desk.panels."+name;
 const [order,setOrder]=useState<number[]>(()=>{
   try{
    const ids=JSON.parse(readPreference(key)||"[]");
    if(Array.isArray(ids)&&ids.length===labels.length&&labels.every((_,i)=>ids.includes(i)))return ids;
   }catch{}
   return labels.map((_,i)=>i);
 });
 const [drag,setDrag]=useState<number|null>(null);
 const visible=order.filter(i=>slots[i]?.v!=null);
 function commit(ids:number[]){setOrder(ids);savePreference(key,JSON.stringify(ids))}
 function move(id:number,to:number){
  const at=order.indexOf(id),end=order.indexOf(to);
  if(at<0||end<0||at===end)return;
  const ids=order.slice();ids.splice(at,1);ids.splice(end,0,id);commit(ids);
 }
 const content=visible.map(i=><Fragment key={i}>{slots[i].v}</Fragment>);
 return <>
  {visible.length>1&&<details className="panel-order" data-deck={name}>
   <summary>{tr("Порядок панелей","Panel order")}</summary>
   <div>{visible.map((i,pos)=><div key={i} draggable onDragStart={e=>{setDrag(i);e.dataTransfer.setData("text/plain",labels[i])}}
    onDragEnd={()=>setDrag(null)} onDragOver={e=>{if(drag!==null)e.preventDefault()}}
    onDrop={e=>{if(drag!==null){e.preventDefault();move(drag,i);setDrag(null)}}}>
    <span>⠿ {labels[i]}</span>
    {[-1,1].map(d=><button type="button" className="btn btn-ghost btn-sm" aria-label={labels[i]+" · "+(d<0?tr("Выше","Earlier"):tr("Ниже","Later"))} key={d} disabled={visible[pos+d]==null} onClick={()=>move(i,visible[pos+d])}>{d<0?"↑":"↓"}</button>)}
   </div>)}
   <button type="button" className="btn btn-ghost btn-sm" onClick={()=>commit(labels.map((_,i)=>i))}>{tr("Вернуть порядок","Reset order")}</button></div>
  </details>}
  {columns?<div className="wizard-image-columns">{content}</div>:content}
 </>
}
