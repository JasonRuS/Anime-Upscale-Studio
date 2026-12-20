import {useState} from "react";
import {invoke} from "@tauri-apps/api/core";
import {open,save} from "@tauri-apps/plugin-dialog";
import type {AppSettings,Profile,BenchmarkResult} from "../types";
import {useStudioStore} from "../stores/studioStore";
import {useI18n} from "../i18n";
import {applyDesk} from "./Desk";

export function shortcuts(){
  const raw=localStorage.getItem("desk.keys")||"12345";
  return /^[1-9]{5}$/.test(raw)&&new Set(raw).size===5?raw:"12345";
}
type Pack={settings:AppSettings;profiles:Profile[];desk:Record<string,string>};
const fields=["keys","light","side","palette","width","compact","image","custom"];
function snapshot(){
  const s=useStudioStore.getState();
  const settings={...s.settings,render:s.render,telegram_bot_token:"",telegram_chat_id:"",discord_webhook_url:""};
  return {schema:"aus.preferences.1",settings,profiles:s.profiles.filter(p=>!p.builtin),
    desk:Object.fromEntries(fields.map(k=>[k,localStorage.getItem("desk."+k)||""]))};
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
  const [light,setLight]=useState(localStorage.getItem("desk.light")==="true");
  const [left,setLeft]=useState(localStorage.getItem("desk.side")==="left");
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
        if(path)await invoke("save_text_file",{path,content:JSON.stringify(snapshot(),null,2)});
      }
    }catch(e){setStatus(String(e))}
  }
  async function apply(data:Pack,undo=false){
    const s=useStudioStore.getState();
    if(s.queue.running)return;
    const saved=snapshot();
    setBusy(true);
    try{
      if(!undo)localStorage.setItem("desk.before",JSON.stringify(saved));
      const cfg={...data.settings};
      const current=s.settings;
      // Imports must never activate external actions or change the executable to launch.
      for(const field of ["telegram_bot_token","telegram_chat_id","discord_webhook_url","webhook_enabled","schedule_enabled","watch_folder_enabled","watch_folder_path","post_queue_action","mpv_path","lan_server_enabled","lan_server_port","custom_temp_dir"] as const){
        Object.assign(cfg,{[field]:current[field]});
      }
      const profiles=await invoke<Profile[]>("replace_user_profiles",{profiles:data.profiles});
      s.setProfilesList(profiles);
      s.updateRender(()=>cfg.render);
      await s.updateAppSettings(cfg);
      if(useStudioStore.getState().settingsWriteError)throw Error(useStudioStore.getState().settingsWriteError!);
      for(const k of fields){
        const v=data.desk?.[k];
        if(typeof v==="string"&&v&&(k!=="custom"||/^data:image\/webp;base64,[\w+/=]+$/.test(v)))localStorage.setItem("desk."+k,v);
        else localStorage.removeItem("desk."+k);
      }
      applyDesk();setKeys(shortcuts());setPack(undefined);setLight(localStorage.getItem("desk.light")==="true");setLeft(localStorage.getItem("desk.side")==="left");
      setStatus(tr("Готово. Перезапустите программу для обновления всех панелей.","Done. Restart to refresh all panels."));
    }catch(e){setStatus(String(e))}
    finally{setBusy(false)}
  }
  return <div className="desk-settings">
    <div className="desk-row">
      <label className="check-row"><input type="checkbox" checked={light} onChange={e=>{setLight(e.target.checked);localStorage.setItem("desk.light",String(e.target.checked));applyDesk()}}/>{tr("Светлая тема","Light theme")}</label>
      <label className="check-row"><input type="checkbox" checked={left} onChange={e=>{setLeft(e.target.checked);localStorage.setItem("desk.side",e.target.checked?"left":"right");applyDesk()}}/>{tr("Сводка слева","Summary on the left")}</label>
    </div>
    <details><summary>{tr("Клавиши разделов","Section shortcuts")}</summary>
      <div className="desk-row">{[tr("Рендер","Render"),tr("Очередь","Queue"),tr("Компоненты","Components"),tr("Настройки","Settings"),tr("Справка","Guide")].map((name,i)=><label key={i}>{name} Ctrl +
        <select className="control" value={keys[i]} onChange={e=>{
          const next=[...keys],j=keys.indexOf(e.target.value);
          if(j>=0)next[j]=keys[i];next[i]=e.target.value;
          localStorage.setItem("desk.keys",next.join(""));setKeys(next.join(""));
        }}>{[..."123456789"].map(n=><option key={n}>{n}</option>)}</select></label>)}</div>
    </details>
    <details><summary>{tr("Перенос настроек и профилей","Transfer settings and profiles")}</summary>
      <p className="field-hint">{tr("Файл содержит локальные пути. Ключи уведомлений исключены. При импорте сохраняются местные параметры запуска, наблюдения, сети и автоматизации. Используйте только свои файлы.","Contains local paths. Notification secrets are excluded. Local launch, watcher, network and automation controls are preserved. Use only your own files.")}</p>
      <div className="desk-row">
        <button className="btn btn-secondary" disabled={busy} onClick={()=>void transfer(false)}>{tr("Экспорт","Export")}</button>
        <button className="btn btn-secondary" disabled={busy||running} onClick={()=>void transfer(true)}>{tr("Импорт","Import")}</button>
        {localStorage.getItem("desk.before")&&<button className="btn btn-ghost" disabled={busy||running} onClick={()=>void apply(JSON.parse(localStorage.getItem("desk.before")!),true)}>{tr("До импорта","Undo import")}</button>}
      </div>
      {pack&&<div className="desk-row"><p>{tr("Заменить настройки и пользовательские профили? В файле профилей","Replace settings and user profiles? Profiles in file")} {pack.profiles.length}</p>
        <button className="btn btn-primary" disabled={busy||running} onClick={()=>void apply(pack)}>{tr("Заменить","Replace")}</button>
        <button className="btn btn-ghost" disabled={busy} onClick={()=>setPack(undefined)}>{tr("Отмена","Cancel")}</button></div>}
      {status&&<p role="status">{status}</p>}
    </details>
  </div>
}
