import {invoke} from "@tauri-apps/api/core";
import {useState} from "react";
import {useI18n} from "../i18n";

export type Episode={title:string;season:number|null;number:number|null;played:boolean|null};
export type Catalog=Record<string,Episode>;
export function localKey(path:string){return path.replaceAll("/","\\").toLowerCase()}

export function CatalogLink({paths,onChange}:{paths:string[];onChange:(data:Catalog)=>void}){
 const {tr}=useI18n();
 const [plex,setPlex]=useState(false),[port,setPort]=useState("8096"),[section,setSection]=useState("1");
 const [token,setToken]=useState(""),[busy,setBusy]=useState(false),[message,setMessage]=useState("");
 async function connect(refresh:boolean){
  setBusy(true);setMessage("");
  try{
   const rows=await invoke<[string,Episode][]>("local_catalog",{plex,port:Number(port),section:plex?Number(section):0,key:token,refresh});
   if(refresh){setMessage(tr("Сервер принял запрос на сканирование","Server accepted the scan request"));return}
   const lookup=new Map(rows.map(([file,row])=>[localKey(file),row]));
   const data:Catalog={};
   for(const path of paths){
     const m=lookup.get(localKey(path));if(m)data[path]=m;
   }
   onChange(data);
   setMessage(tr("Совпадений по полному пути","Exact path matches")+" · "+Object.keys(data).length+" / "+paths.length);
  }catch(e){setMessage(String(e))}
  finally{setBusy(false);setToken("")}
 }
 const valid=token.trim()&&Number(port)>0&&Number(port)<65536&&(!plex||Number(section)>0);
 return <details className="desk-lab server-link">
  <summary>Jellyfin / Plex</summary>
  <p>{tr("Только локальный сервер на этом компьютере. Ключ очищается после запроса. Для чтения сопоставляются первые 10 000 серий по пути к файлу.","Local server on this computer only. The key is cleared after the request. Matches the first 10,000 episodes by exact file path.")}</p>
  <div className="desk-row">
   <select className="control" disabled={busy} aria-label={tr("Сервер","Server")} value={plex?"plex":"jellyfin"} onChange={e=>{const p=e.target.value==="plex";setPlex(p);setPort(p?"32400":"8096");setToken("");setMessage("");onChange({})}}>
    <option value="jellyfin">Jellyfin</option><option value="plex">Plex</option>
   </select>
   <label>{tr("Порт","Port")} <input className="control" type="number" min={1} max={65535} value={port} onChange={e=>setPort(e.target.value)}/></label>
   {plex&&<label>{tr("ID библиотеки","Library ID")} <input className="control" type="number" min={1} value={section} onChange={e=>setSection(e.target.value)}/></label>}
   <input type="password" autoComplete="off" disabled={busy} className="control" placeholder={plex?"X-Plex-Token":"API key"} aria-label={tr("Ключ","API key")} value={token} onChange={e=>setToken(e.target.value)}/>
   <button className="btn btn-secondary" disabled={!valid||busy} onClick={()=>void connect(false)}>{tr("Прочитать названия и просмотры","Read titles and watch history")}</button>
   <button className="btn btn-ghost" disabled={!valid||busy} onClick={()=>void connect(true)}>{plex?tr("Пересканировать раздел Plex","Rescan Plex section"):tr("Пересканировать всю библиотеку Jellyfin","Rescan entire Jellyfin library")}</button>
  </div>
  {message&&<p role="status">{message}</p>}
 </details>
}
