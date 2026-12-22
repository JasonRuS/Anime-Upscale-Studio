import {createRequire} from "node:module";
import {resolve} from "node:path";
import {mkdir} from "node:fs/promises";
import assert from "node:assert/strict";
import {createServer} from "vite";
const {launch}=createRequire(resolve(process.env.HALLMARK_PUPPETEER||".","package.json"))("puppeteer-core");
const browser=await launch({executablePath:process.env.CHROME_PATH,headless:true});
const server=process.argv[2]?null:await createServer({configLoader:"native",server:{host:"127.0.0.1",port:1448}});
try {
  await server?.listen();
  const p=await browser.newPage(),errors=[];
  if(process.env.STUDIO_SCREENSHOTS_RU)await p.evaluateOnNewDocument(()=>{
    Object.defineProperty(navigator,"language",{get:()=>"ru-RU"});
  });
  p.on("pageerror",err=>errors.push(err.message));
  await mkdir("qa/screens",{recursive:true});
  await p.setViewport({width:1366,height:768});
  await p.goto(process.argv[2]||"http://127.0.0.1:1448/",{waitUntil:"networkidle0"});
  if(await p.$("dialog[open]"))await p.keyboard.press("Escape");
  await p.waitForSelector(".graphite .source-actions .btn-primary",{visible:true,timeout:5000});
  if(process.env.STUDIO_SCREENSHOTS_RU){
    await new Promise(r=>setTimeout(r,500));
    await p.screenshot({path:"qa/screens/welcome-ru.png",fullPage:true});
  }
  const colors = await p.evaluate(()=>{
    const root=document.documentElement;
    const light=root.dataset.light;
    const palette=()=>["--color-paper","--color-accent","--color-accent-hover"].map(key=>getComputedStyle(root).getPropertyValue(key).trim());
    const dark=palette();
    root.dataset.light="true";
    const day=palette();
    if(light===undefined)delete root.dataset.light;
    else root.dataset.light=light;
    return {dark,day};
  });
  assert.deepEqual(colors,{dark:["#101117","#ff8295","#ff9daf"],day:["#f0f2f6","#ab2048","#8f1539"]});
  const modes = ".workbench-modes button";
  assert.deepEqual(await p.$$eval(modes, els=>els.map(e=>e.textContent)), ["Light","Studio"]);
  await p.evaluate(()=>localStorage.setItem("aus.workspace","Smart"));
  await p.reload({waitUntil:"networkidle0"});
  if(await p.$("dialog[open]"))await p.keyboard.press("Escape");
  await p.waitForSelector(".graphite .source-actions .btn-primary",{visible:true,timeout:5000});
  assert.equal(await p.$eval(modes+"[aria-pressed=true]",e=>e.textContent),"Light");
  await p.evaluate(()=>localStorage.setItem("aus.workspace","Expert"));
  await p.reload({waitUntil:"networkidle0"});
  if(await p.$("dialog[open]"))await p.keyboard.press("Escape");
  await p.waitForSelector('.render-wizard[data-mode="Studio"]',{timeout:5000});
  for(const [index,mode] of [[1,"Graphite"],[2,"Studio"],[1,"Graphite"]]){
    await p.click(modes+":nth-child("+index+")");
    await p.waitForSelector('.render-wizard[data-mode="'+mode+'"]',{timeout:3000});
  }
  await p.click(".graphite .source-actions .btn-primary");
  await p.waitForSelector(".g-grid");
  await p.evaluate(async()=>{
    const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
    window.testStore=store;
    const source=store.getState().media[0];
    const media=Array.from({length:24},(_,n)=>({...source,path:"D:/Anime/Серия "+n+".mkv",file_name:"S01E"+String(n+1).padStart(2,"0")+" · Последний поезд.mkv"}));
    store.setState({media,selectedIdx:0});
  });
  const click=async selector=>{await p.waitForSelector(selector,{visible:true,timeout:3000});await p.click(selector)};
  const count=()=>p.evaluate(()=>window.testStore.getState().excluded.size);
  await click(".g-selection button");
  assert.equal(await count(),24);
  await click(".g-episode input");
  await p.keyboard.down("Shift");
  await click(".g-episode:nth-child(3) input");
  await p.keyboard.up("Shift");
  assert.equal(await count(),21);
  await click(".g-episode:nth-child(4) button");
  assert.equal(await count(),21);
  for(const [index,id] of ["hd-balanced","hd-sharp-balanced","hd-performance","hd-sharp-performance"].entries()){
    const selector=".g-model:nth-of-type("+(index+1)+")";
    await click(selector);
    await p.waitForSelector(selector+'[aria-pressed=true]',{timeout:2000});
    assert.equal(await p.evaluate(()=>window.testStore.getState().render.chain[0].model),id);
  }
  await p.select("#light-scale","75");
  const check4k=await p.evaluate(async()=>{
    const api=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/lib/format.ts")).name);
    const r=window.testStore.getState().render;
    const c=api.computeChainLocal(3840,2160,r.chain,r.final_size);
    return [c.steps[0].pre_w,c.steps[0].pre_h,c.final_w,c.final_h];
  });
  assert.deepEqual(check4k,[2880,1620,5760,3240]);
  await click(".g-model:first-child");
  await click(".g-model:last-child");
  assert.equal(await p.$eval("#light-scale",e=>e.value),"75");
  assert.match(await p.$eval(".g-dims",e=>e.textContent),/1440×810 → 2880×1620/);
  await click(".g-inspector .g-tabs button:nth-child(2)");
  await p.select("#light-interpolation","rife");
  await p.select("#light-rife-model","4221");
  await p.select("#light-fps","5/2");
  await click(".g-fields .g-toggle:nth-of-type(5) input");
  await click(".g-fields .g-toggle:nth-of-type(8) input");
  await click(".g-fields .g-toggle:nth-of-type(7) input");
  assert(await p.$eval(".g-fields .g-toggle:nth-of-type(8) input",e=>e.disabled&&!e.checked));
  await click(".g-fields .g-toggle:nth-of-type(7) input");
  assert(await p.$eval(".g-fields .g-toggle:nth-of-type(8) input",e=>!e.disabled&&e.checked));
  await new Promise(r=>setTimeout(r,350));
  await p.screenshot({path:"qa/screens/light-filters.png",fullPage:true});
  await click(".g-inspector .g-tabs button:nth-child(3)");
  await p.select("#light-container","mkv");
  await p.select("#light-encoder","ffv1");
  assert.equal(await p.$("#light-quality"),null);
  await p.select("#light-container","mov");
  assert.equal(await p.$('#light-encoder option[value="ffv1"]'),null);
  await p.select("#light-encoder","prores_ks");
  await p.select("#light-container","mp4");
  assert.equal(await p.$('#light-encoder option[value="prores_ks"]'),null);
  await p.select("#light-container","seq_png");
  assert.equal(await p.$("#light-encoder"),null);
  await p.select("#light-container","mkv");
  await p.select("#light-encoder","hevc_nvenc");
  await p.focus("#light-quality");
  await p.keyboard.press("ArrowRight");
  await p.select("#light-template","{name} [{res} {fps}]");
  await new Promise(r=>setTimeout(r,350));
  await p.screenshot({path:"qa/screens/light-export.png",fullPage:true});
  await click(".g-inspector .g-tabs button:first-child");
  await p.evaluate(()=>window.scrollTo(0,0));
  await new Promise(r=>setTimeout(r,350));
  await p.screenshot({path:"qa/screens/graphite.png",fullPage:true});
  await click(".graphite .wizard-footer-actions button[aria-expanded]");
  for(const width of [1366,1093,910,683,375]){
    await p.setViewport({width,height:768});
    assert(await p.evaluate(()=>{
      const box=document.querySelector(".graphite"),summary=box.querySelector(".summary-aside"),footer=box.querySelector(".wizard-footer");
      return box.scrollWidth<=box.clientWidth+1&&summary.getBoundingClientRect().bottom<=footer.getBoundingClientRect().top+1&&summary.offsetHeight>0;
    }),"Layout at "+width);
  }
  await click(".graphite .wizard-footer-actions .btn-secondary");
  assert(await p.evaluate(()=>window.testStore.getState().queue.jobs.slice(-3).every(({settings:s})=>
    s.chain[0].resize_pct===75 && s.final_size.mode==="model" && s.rife.enabled && s.rife.model==="4221" &&
    s.rife.factor===5 && s.rife.factor_den===2 && s.rife.reuse_held_in_rife && s.rife.scene_detect_enhanced &&
    s.encode.encoder==="hevc_nvenc" && s.encode.quality===20 && s.name_template==="{name} [{res} {fps}]")));
  const jobs=await p.evaluate(()=>window.testStore.getState().queue.jobs.slice(-3).map(j=>[j.media.path,j.settings.container,j.settings.chain[0].model]));
  assert.deepEqual(jobs,[0,1,2].map(n=>["D:/Anime/Серия "+n+".mkv","mkv","hd-sharp-performance"]));
  for(const tab of ["queue","components","settings","guide","render"]){
    await p.setViewport({width:1280,height:800});
    await p.evaluate(tab=>window.testStore.getState().setTab(tab),tab);
    await p.waitForSelector(tab==="render"?".g-grid":"."+({components:"catalog",queue:"queue",guide:"guide",settings:"settings"})[tab]+"-page",{visible:true});
    await new Promise(r=>setTimeout(r,450));
    assert.equal(await p.evaluate(()=>document.documentElement.dataset.appearance),"graphite");
    await p.screenshot({path:"qa/screens/glass-"+tab+".png"});
    if(tab==="queue"){
      await p.evaluate(()=>window.testStore.setState(s=>({queue:{...s.queue,jobs:s.queue.jobs.slice(-3).map((j,i)=>({...j,status:["failed","done","cancelled"][i]}))}})));
      await p.waitForFunction(()=>Array.from(document.querySelectorAll(".queue-toolbar button")).some(b=>/Вернуть ошибки|Requeue failed/.test(b.textContent)));
      await p.evaluate(()=>Array.from(document.querySelectorAll(".queue-toolbar button")).find(b=>/Вернуть ошибки|Requeue failed/.test(b.textContent)).click());
      assert.deepEqual(await p.evaluate(()=>window.testStore.getState().queue.jobs.map(j=>j.status)),["queued","done","cancelled"]);
    }
    if(tab==="settings"){
      await click(".settings-rail button:first-child");
      const solid=await p.waitForSelector(".settings-page .check-row:has(input)",{visible:true});
      assert(solid);
      await p.evaluate(()=>Array.from(document.querySelectorAll("label")).find(l=>/Убрать прозрачность|opaque panels/.test(l.textContent))?.querySelector("input")?.click());
      assert.equal(await p.evaluate(()=>document.documentElement.dataset.solid),"true");
    }
    for(const width of [1093,910,683,375]){
      await p.setViewport({width,height:720});
      await p.evaluate(()=>{document.documentElement.dataset.light="true"});
      assert(await p.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),tab+" at "+width);
    }
    await p.evaluate(()=>{document.documentElement.dataset.light="false"});
  }
  assert.equal(await count(),21);
  // Exercise the first-launch guard without starting the Windows installer.
  const pending=await p.evaluate(async()=>{
    const store=window.testStore;
    const {components,settings}=store.getState();
    store.getState().clearMedia();
    store.setState({components:[{id:"ffmpeg",category:"core",state:"missing"}],
      settings:{...settings,trt_prompt_dismissed:true}});
    const calls=[];
    window.__TAURI_INTERNALS__={invoke:async cmd=>{calls.push(cmd);throw Error(cmd)}};
    try {
      // Remove the mock before React mounts the native drag-and-drop listener.
      const request=store.getState().probePaths(["D:/Сезон"],false);
      delete window.__TAURI_INTERNALS__;
      await request;
      const {pendingInputs,probeErrors,trtModalOpen}=store.getState();
      return {pendingInputs,probeErrors,trtModalOpen,probed:calls.includes("probe_paths")};
    } finally {
      delete window.__TAURI_INTERNALS__;
      store.setState({components,settings});
    }
  });
  assert.deepEqual(pending,{pendingInputs:["D:/Сезон"],probeErrors:[],trtModalOpen:false,probed:false});
  await click(".source-screen .notice .btn-ghost");
  assert.equal(await p.evaluate(()=>window.testStore.getState().pendingInputs.length),0);
  const storage=await p.evaluate(async()=>{
    const api=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/lib/storage.ts")).name);
    const previous=api.workspaceSnapshot();
    const settings={"desk.palette":"honey","desk.panels.review":"[1,0]","aus.workspace":"Studio","aus.autoEngine":"yes"};
    api.restoreWorkspace(settings);
    const imported=api.workspaceSnapshot();
    let rejected=false;
    try{api.restoreWorkspace({"desk.palette":"ice","desk.projects":"{"})}catch{rejected=true}
    const unchanged=api.workspaceSnapshot()["desk.palette"]==="honey";
    api.restoreWorkspace(previous,true);
    return {rejected,unchanged,layout:imported["desk.panels.review"],safe:imported["aus.autoEngine"]===previous["aus.autoEngine"],
      restored:api.workspaceSnapshot()["aus.workspace"]===previous["aus.workspace"]};
  });
  assert.deepEqual(storage,{rejected:true,unchanged:true,layout:"[1,0]",safe:true,restored:true});
  assert.deepEqual(errors,[]);
  console.log("Light · 24 inputs, Shift range, independent preview, 3 jobs and responsive summary passed");
} finally {await server?.close();await browser.close()}
