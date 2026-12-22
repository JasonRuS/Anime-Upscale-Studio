import { readPreference, deskFields as fields, workspaceSnapshot, persistWorkspace, restoreWorkspace, savePreference, checkBackground } from "../lib/storage";
import {useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {open,save} from "@tauri-apps/plugin-dialog";
import type {AppSettings,Profile,BenchmarkResult} from "../types";
import {useStudioStore} from "../stores/studioStore";
import {useI18n} from "../i18n";
import {applyDesk} from "./Desk";

export function shortcuts(){
  const raw=readPreference("desk.keys")||"12345";
  return /^[1-9]{5}$/.test(raw)&&new Set(raw).size===5?raw:"12345";
}
type Pack={settings:AppSettings;profiles:Profile[];desk:Record<string,string>;workspace?:Record<string,string>};
function snapshot(){
  const s=useStudioStore.getState();
  const settings={...s.settings,render:s.render,telegram_bot_token:"",telegram_chat_id:"",discord_webhook_url:""};
  const workspace=workspaceSnapshot();
  for(const field of fields)delete workspace["desk."+field];
  return {schema:"aus.preferences.1",settings,profiles:s.profiles.filter(p=>!p.builtin),
    workspace,
    desk:Object.fromEntries(fields.map(k=>[k,readPreference("desk."+k)||""]))};
}
export function Calibration({results}:{results:BenchmarkResult[]}){
  const {tr}=useI18n();
  const settings=useStudioStore(s=>s.settings),update=useStudioStore(s=>s.updateAppSettings);
  const modes:Record<string,AppSettings["backend"]>={cuda:"cuda",trt_fp16:"tensorrt",trt_fp8:"tensorrt",trtrtx:"tensorrt-rtx",vulkan:"vulkan",directml:"directml"};
  const best=results.filter(r=>r.fps>0&&modes[r.id]).sort((a,b)=>b.fps-a.fps)[0];
  if(!best)return null;
  const active=settings.backend===modes[best.id]&&settings.native_fp8===(best.id==="trt_fp8")&&settings.native_kernels===(best.id!=="directml");
  return <button className="btn btn-secondary" disabled={active} onClick={()=>void update({...settings,backend:modes[best.id],native_fp8:best.id==="trt_fp8",native_kernels:best.id!=="directml"})}>
    {active?tr("Выбран","Selected"):tr("Применить самый быстрый режим","Apply fastest mode")} / {best.label} / {best.fps.toFixed(1)} fps
  </button>
}

export function Preferences(){
  const {tr}=useI18n();
  const [keys,setKeys]=useState(shortcuts),[status,setStatus]=useState("");
  const [pack,setPack]=useState<Pack>(),[busy,setBusy]=useState(false);
  const [light,setLight]=useState(readPreference("desk.light")==="true");
  const [solid,setSolid]=useState(readPreference("desk.solid")==="true");
  const [left,setLeft]=useState(readPreference("desk.side")==="left");
  const running=useStudioStore(s=>s.queue.running);
  const filters=[{name:"Studio JSON",extensions:["json"]}];
  async function transfer(read:boolean){
    try{
      setStatus("");
      if(read){
        const path=await open({filters,multiple:false});
        if(typeof path==="string")setPack(await invoke<Pack>("read_preferences",{path}));
      }else{
        const path=await save({defaultPath:"Studio-settings.json",filters});
        if(path){
          const content=JSON.stringify(snapshot(),null,2);
          if(new Blob([content]).size>8_000_000)throw Error(tr("Файл настроек больше 8 МБ","Preferences exceed 8 MB"));
          await invoke("save_text_file",{path,content});
        }
      }
    }catch(e){setStatus(String(e))}
  }
  async function apply(data:Pack,undo=false){
    const s=useStudioStore.getState();
    if(s.queue.running)return;
    setBusy(true);
    try{
      const previous=workspaceSnapshot();
      const saved=snapshot();
      if(!data?.settings?.render || !Array.isArray(data.profiles)) throw Error(tr("Повреждённая копия","Invalid backup"));
      const values={...data.workspace};
      for(const field of fields)if(typeof data.desk?.[field]==="string")values["desk."+field]=data.desk[field];
      if(!undo && values["desk.custom"])checkBackground(values["desk.custom"]);
      if(!undo)localStorage.setItem("desk.before",JSON.stringify(saved));
      const cfg={...data.settings};
      const current=s.settings;
      // Imports must never activate external actions or change the executable to launch.
      for(const field of ["telegram_bot_token","telegram_chat_id","discord_webhook_url","webhook_enabled","schedule_enabled","watch_folder_enabled","watch_folder_path","post_queue_action","mpv_path","lan_server_enabled","lan_server_port","custom_temp_dir"] as const){
        Object.assign(cfg,{[field]:current[field]});
      }
      restoreWorkspace(values,undo && !!data.workspace);
      let replaced=false;
      try {
        const profiles=await invoke<Profile[]>("replace_user_profiles",{profiles:data.profiles});
        replaced=true;
        s.setProfilesList(profiles);
        s.updateRender(()=>cfg.render);
        await s.updateAppSettings(cfg);
        const error=useStudioStore.getState().settingsWriteError;
        if(error)throw Error(error);
      } catch(error) {
        restoreWorkspace(previous,true);
        if(replaced){
          s.updateRender(()=>s.render);
          await s.updateAppSettings(current);
          s.setProfilesList(await invoke<Profile[]>("replace_user_profiles",{profiles:saved.profiles}));
        }
        throw error;
      }
      persistWorkspace();
      applyDesk();setKeys(shortcuts());setPack(undefined);setLight(readPreference("desk.light")==="true");setLeft(readPreference("desk.side")==="left");
      setSolid(readPreference("desk.solid")==="true");
      setStatus(tr("Готово. Перезапустите программу для обновления всех панелей.","Done. Restart to refresh all panels."));
    }catch(e){setStatus(String(e))}
    finally{setBusy(false)}
  }
  return <div className="desk-settings">
    <div className="desk-row">
      <label className="check-row"><input type="checkbox" checked={light} onChange={e=>{setLight(e.target.checked);savePreference("desk.light",String(e.target.checked));applyDesk()}}/>{tr("Светлая тема","Light theme")}</label>
      <label className="check-row"><input type="checkbox" checked={solid} onChange={e=>{setSolid(e.target.checked);savePreference("desk.solid",String(e.target.checked));applyDesk()}}/>{tr("Убрать прозрачность панелей","Use opaque panels")}</label>
      <label className="check-row"><input type="checkbox" checked={left} onChange={e=>{setLeft(e.target.checked);savePreference("desk.side",e.target.checked?"left":"right");applyDesk()}}/>{tr("Сводка слева","Summary on the left")}</label>
    </div>
    <details><summary>{tr("Клавиши разделов","Section shortcuts")}</summary>
      <div className="desk-row">{[tr("Рендер","Render"),tr("Очередь","Queue"),tr("Компоненты","Components"),tr("Настройки","Settings"),tr("Справка","Guide")].map((name,i)=><label key={i}>{name} Ctrl +
        <select className="control" value={keys[i]} onChange={e=>{
          const next=[...keys],j=keys.indexOf(e.target.value);
          if(j>=0)next[j]=keys[i];next[i]=e.target.value;
          savePreference("desk.keys",next.join(""));setKeys(next.join(""));
        }}>{[..."123456789"].map(n=><option key={n}>{n}</option>)}</select></label>)}</div>
    </details>
    <details><summary>{tr("Перенос настроек и профилей","Transfer settings and profiles")}</summary>
      <p className="field-hint">{tr("Файл содержит проекты и локальные пути. Ключи уведомлений исключены. При импорте сохраняются местные параметры запуска, наблюдения, сети и автоматизации. Используйте только свои файлы.","Contains projects and local paths. Notification secrets are excluded. Local launch, watcher, network and automation controls are preserved. Use only your own files.")}</p>
      <div className="desk-row">
        <button className="btn btn-secondary" disabled={busy} onClick={()=>void transfer(false)}>{tr("Экспорт","Export")}</button>
        <button className="btn btn-secondary" disabled={busy||running} onClick={()=>void transfer(true)}>{tr("Импорт","Import")}</button>
        {readPreference("desk.before")&&<button className="btn btn-ghost" disabled={busy||running} onClick={()=>{try{void apply(JSON.parse(readPreference("desk.before")!),true)}catch{setStatus(tr("Копия повреждена","Invalid backup"))}}}>{tr("До импорта","Undo import")}</button>}
      </div>
      {pack&&<div className="desk-row"><p>{tr("Заменить настройки, профили и включённые в файл проекты? В файле профилей","Replace settings, profiles and included projects? Profiles in file")} {pack.profiles.length}</p>
        <button className="btn btn-primary" disabled={busy||running} onClick={()=>void apply(pack)}>{tr("Заменить","Replace")}</button>
        <button className="btn btn-ghost" disabled={busy} onClick={()=>setPack(undefined)}>{tr("Отмена","Cancel")}</button></div>}
      {status&&<p role="status">{status}</p>}
    </details>
  </div>
}
