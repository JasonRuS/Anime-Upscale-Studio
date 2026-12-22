import { readPreference, savePreference } from "../lib/storage";
import {useEffect,useRef,useState} from "react";
import {create} from "zustand";
import {invoke} from "@tauri-apps/api/core";
import {useI18n} from "../i18n";
import {useStudioStore} from "../stores/studioStore";
import type {Job} from "../types";
import type {Audit} from "./Director";

const stamp=(j:Job)=>j.id+"@"+j.finished_at;
type State={reports:Map<string,Audit>;active:string;error:string};
const store=create<State>(()=>({reports:new Map(),active:"",error:""}));
export const useAudit=(j:Job)=>store(s=>s.reports.get(stamp(j)));
export const useChecking=()=>store(s=>s.active);
export async function inspectJob(j:Job){
 if(store.getState().active)return;
 store.setState({active:j.id,error:""});
 try{
  const result=await invoke<Audit>("audit_result",{id:j.id});
  const reports=new Map(store.getState().reports);
  reports.delete(stamp(j));reports.set(stamp(j),result);
  if(reports.size>100)reports.delete(reports.keys().next().value!);
  store.setState({reports});
 }catch(e){store.setState({error:String(e)});throw e}
 finally{store.setState({active:""})}
}
export function AuditSchedule(){
 const {tr}=useI18n();
 const [enabled,setEnabled]=useState(()=>readPreference("desk.qc")==="true");
 const {active,error,reports}=store();
 const queue=useStudioStore(s=>s.queue);
 const pending=useRef(new Set<string>());
 const batch=useRef(new Set<string>());
 useEffect(()=>{
  if(!enabled){pending.current.clear();batch.current.clear();return}
  for(const job of queue.jobs){
   if(job.preview_clip||job.comparison||job.media.is_image||job.media.is_cbz||job.settings.container.startsWith("seq_"))continue;
   if(job.status==="running"||job.status==="queued")batch.current.add(job.id);
   if(job.status==="done"&&batch.current.delete(job.id))pending.current.add(stamp(job));
  }
  if(active||queue.running)return;
  for(const key of pending.current){
    const j=queue.jobs.find(item=>stamp(item)===key&&item.status==="done");
    pending.current.delete(key);
    if(j&&!reports.has(key)){void inspectJob(j).catch(()=>{});break}
  }
 },[enabled,queue,active,reports]);
 const last=queue.jobs.find(j=>j.id===active);
 const report=reports.size>0;
 return <>
  <label className="check-row"><input type="checkbox" checked={enabled} onChange={e=>{setEnabled(e.target.checked);savePreference("desk.qc",String(e.target.checked))}}/>{tr("Проверять новые видео после завершения очереди","Audit new videos after the queue finishes")}</label>
  {last?<p>{tr("Проверка","Checking")} · {last.file_name} <button className="btn btn-ghost btn-sm" onClick={()=>void invoke("cancel_audit")}>{tr("Отмена","Cancel")}</button></p>:report&&<p>{tr("Проверено за сеанс","Checked this session")} · {reports.size} · {tr("Отчёты в сравнении готовых видео","Reports in completed video comparison")}</p>}
  {error&&<p role="status">{error}</p>}
 </>
}
