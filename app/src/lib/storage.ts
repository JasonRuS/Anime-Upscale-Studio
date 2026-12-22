import { invoke } from "@tauri-apps/api/core";

export const deskFields = ["keys","light","solid","side","palette","width","compact","image","custom"];
const panels = ["source","review","advanced","image"].map(n=>"desk.panels."+n);
const portableKeys = [...deskFields.map(k=>"desk."+k), ...panels, "desk.projects","aus.workspace","aus.probeTimes"];
const automation = ["desk.qc","aus.autoEngine","aus.autoUpdates"];
const schema = "aus.workspace.1";
let mirror = false;
let writes = Promise.resolve();
let scheduled = false;

export function readPreference(key:string) {
  try { return localStorage.getItem(key); } catch { return null; }
}

export function workspaceSnapshot() {
  const values:Record<string,string> = {};
  for (const key of [...portableKeys,...automation]) {
    const value = readPreference(key);
    if(value !== null)values[key]=value;
  }
  for(let i=0;i<localStorage.length;i++) {
    const key=localStorage.key(i);
    if(key?.startsWith("aus.series."))values[key]=readPreference(key)??"";
  }
  return values;
}

function valid(key:string, value:string) {
  if(key==="desk.custom")return /^data:image\/webp;base64,[\w+/=]+$/.test(value);
  if(key==="aus.workspace")return ["Graphite","Smart","Expert","Studio"].includes(value);
  if(key==="desk.projects") {
    const rows=JSON.parse(value);
    return Array.isArray(rows)&&rows.every(p=>p && typeof p.title==="string" && Array.isArray(p.paths)
      && p.paths.every((v:unknown)=>typeof v==="string") && p.cover?.path && p.render?.encode && Array.isArray(p.render.chain));
  }
  if(key==="aus.probeTimes"||panels.includes(key))return Array.isArray(JSON.parse(value));
  return value.length<4096;
}

// Absent keys in old exports leave newer preferences untouched. Imported files
// may not opt a machine into updates or automatic audits.
export function restoreWorkspace(values:Record<string,string>, undo=false) {
  const previous = workspaceSnapshot();
  const updates = new Map<string,string|null>();
  for(const [key,value] of Object.entries(values)) {
    if(!portableKeys.includes(key)&&!key.startsWith("aus.series."))continue;
    if(typeof value!=="string" || (value && !valid(key,value)))throw Error("Invalid preference: "+key);
    updates.set(key,value||null);
  }
  if(undo)for(const key of Object.keys(previous)) {
    if(!(key in values)&&!automation.includes(key))updates.set(key,null);
  }
  try {
    for(const [key,value] of updates) {
      if(value===null)localStorage.removeItem(key);
      else localStorage.setItem(key,value);
    }
  } catch(error) {
    for(const key of updates.keys())localStorage.removeItem(key);
    for(const key of updates.keys())if(key in previous)localStorage.setItem(key,previous[key]);
    throw error;
  }
}

export function persistWorkspace() {
  if(!mirror||scheduled)return;
  scheduled=true;
  writes=writes.then(async()=>{
    scheduled=false;
    const content=JSON.stringify({schema,values:workspaceSnapshot()});
    await invoke("save_workspace",{content});
  }).catch(error=>console.warn("Workspace backup failed",error));
}

export async function initializeWorkspace() {
  if(!("__TAURI_INTERNALS__" in window))return;
  try {
    const content=await invoke<string|null>("read_workspace");
    const previous=workspaceSnapshot();
    if(content!==null){
      const backup=JSON.parse(content);
      if(backup?.schema!==schema||!backup.values||typeof backup.values!=="object"||Array.isArray(backup.values))return;
      // Only hydrate an empty WebView. Never overwrite an existing profile.
      if(!Object.keys(previous).length)restoreWorkspace(backup.values);
    }
    mirror=true;
    if(content===null && Object.keys(previous).length)persistWorkspace();
  } catch(error){console.warn("Existing workspace preserved",error)}
}

export function writePreference(key:string,value:string|null) {
  if(value===null)localStorage.removeItem(key);
  else localStorage.setItem(key,value);
  if(key!=="aus.engineResult"&&key!=="desk.before")persistWorkspace();
}

// Leave room for projects and the rollback snapshot in WebView storage.
export function checkBackground(value: string) {
  if (value.length > 750_000) throw Error("Background exceeds the storage budget");
}

export function savePreference(key: string, value: string) {
  try {
    writePreference(key, value);
    return true;
  } catch {
    return false;
  }
}
