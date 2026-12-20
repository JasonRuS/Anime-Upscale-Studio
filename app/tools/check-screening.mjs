import {createRequire} from "node:module";
import {resolve} from "node:path";
import {mkdir} from "node:fs/promises";
import assert from "node:assert/strict";
const {launch}=createRequire(resolve(process.env.HALLMARK_PUPPETEER||".","package.json"))("puppeteer-core");
const browser=await launch({executablePath:process.env.CHROME_PATH,headless:true});
try {
 const page=await browser.newPage();
 const errors=[];
 page.on("pageerror",e=>errors.push(String(e)));
 await mkdir("qa/screens",{recursive:true});
 await page.goto(process.argv[2]||"http://127.0.0.1:1431/",{waitUntil:"networkidle0"});
 await page.evaluate(async()=>{
   const modules=performance.getEntriesByType("resource").map(r=>r.name);
   const get=s=>import(modules.find(m=>m.includes(s)));
   const React=(await get("/react.js?")).default;
   const {createRoot}=(await get("/react-dom_client.js?")).default;
   const {useStudioStore}=await get("/stores/studioStore.ts");
   const {ClipPlayer}=await import("/src/components/ClipPlayer.tsx");
   useStudioStore.setState(s=>({settings:{...s.settings,language:"ru"}}));
   document.querySelectorAll("dialog").forEach(d=>d.close());
   const div=document.createElement("main");
   div.style.cssText="position:fixed;inset:0;z-index:5000;background:var(--color-paper);overflow:auto";
   document.body.append(div);
   const canvas=document.createElement("canvas");
   canvas.width=384;canvas.height=216;
   const ctx=canvas.getContext("2d");
   const stream=canvas.captureStream(24);
   const recorder=new MediaRecorder(stream,{mimeType:"video/webm"});
   const data=[];
   recorder.ondataavailable=e=>data.push(e.data);
   const end=new Promise(r=>recorder.onstop=r);
   recorder.start();
   for(let i=0;i<25;i++){
     ctx.fillStyle="hsl("+i*9+" 42% 38%)";ctx.fillRect(0,0,384,216);
     ctx.fillStyle="white";ctx.fillRect(10+i*8,20,90,90);
     await new Promise(r=>setTimeout(r,42));
   }
   recorder.stop();await end;
   stream.getTracks().forEach(t=>t.stop());
   const url=URL.createObjectURL(new Blob(data,{type:"video/webm"}));
   window.testRequests=[];
   window.__TAURI_INTERNALS__={invoke:async(cmd,args)=>{
     if(cmd==="get_filmstrip")return Array.from({length:8},(_,i)=>({sec:10+i*20,highlight:i===3?"detail":null,data_url:canvas.toDataURL()}));
     if(cmd==="screening_tracks"&&args.subtitle===0)return "WEBVTT\n\n00:00.000 --> 02:40.000\nПроверка субтитров";
     if(cmd==="screening_tracks")return {duration:160000,audio:[{title:"Audio"},{title:"Second"}],subtitles:[{title:"Russian"}]};
     if(cmd==="queue_preview_clip"){window.testRequests.push(args);return url;}
   }};
   createRoot(div).render(React.createElement(ClipPlayer,{urls:[url,url],labels:["A","B"],fps:24,job:{id:"test",settings:{trim_enabled:false},media:{duration_ms:160000}}}));
 });
 await page.waitForSelector(".filmstrip-frame",{timeout:4500});
 for(const width of [1128,940,640,375]){
   await page.setViewport({width,height:820});
   await new Promise(r=>setTimeout(r,150));
   const metrics=await page.evaluate(()=>{
     const find=s=>document.querySelector(s);
     const strip=find(".wizard-filmstrip");
     const row=find(".view-controls");
     return {crop:strip.scrollHeight-strip.clientHeight,overflow:find(".clip-player").scrollWidth-innerWidth,
       wrap:row.lastElementChild.getBoundingClientRect().top-row.firstElementChild.getBoundingClientRect().top};
   });
   await page.screenshot({path:"qa/screens/screening-"+width+".png"});
   console.log(width,metrics);
   assert(metrics.overflow<2&&metrics.crop<2);
   if(width>=640)assert(metrics.wrap<10);
 }
 await page.setViewport({width:1128,height:820});
 await page.select(".screening select:last-of-type","0");
 await page.waitForSelector(".screen-caption",{timeout:2500});
 assert.equal(await page.$eval(".screen-caption",el=>el.textContent),"Проверка субтитров");
 await page.select(".screening select:first-of-type","1");
 await page.waitForFunction(()=>window.testRequests.some(r=>r.audioIndex===1&&!r.source),{timeout:2500});
 await page.hover(".filmstrip-frame:nth-child(4)");
 await page.waitForSelector(".filmstrip-hover img",{visible:true,timeout:2000});
 await page.click(".filmstrip-frame:nth-of-type(4)");
 await page.waitForFunction(()=>window.testRequests.filter(r=>r.sec===70).length===2,{timeout:2500});
 await page.waitForFunction(()=>document.querySelector(".movie-position").valueAsNumber===70,{timeout:2500});
 await page.focus(".movie-position");
 await page.keyboard.press("Home");
 await page.waitForFunction(()=>document.querySelector(".movie-position").valueAsNumber===0,{timeout:2500});
 await page.waitForSelector(".playback-controls button:enabled",{timeout:6000});
 await page.click(".playback-controls button");
 await page.waitForFunction(()=>window.testRequests.some(r=>r.sec===12),{timeout:6000});
 for(const mode of ["heat","difference"]){
   await page.select(".playback-controls select",mode);
   await page.waitForFunction(mode=>document.querySelector(".clip-pair").dataset.mode===mode,{},mode);
   assert.equal(await page.$eval(".clip-pane:nth-child(2)",el=>getComputedStyle(el).mixBlendMode),"difference");
 }
 await page.select(".playback-controls select","vertical");
 await page.waitForSelector('.clip-pair[data-mode="vertical"]');
 const rect=await page.$eval(".clip-pair",el=>{const r=el.getBoundingClientRect();return [r.left,r.top,r.width,r.height]});
 await page.mouse.move(rect[0]+rect[2]*.5,rect[1]+rect[3]*.5);
 await page.mouse.down();
 await page.mouse.move(rect[0]+rect[2]*.72,rect[1]+rect[3]*.5,{steps:6});
 await page.mouse.up();
 await page.waitForFunction(()=>Math.abs(document.querySelector(".playback-controls input").valueAsNumber-72)<2,{timeout:2000});
 await page.focus(".clip-player");
 await page.keyboard.press("KeyT");
 await page.waitForSelector('.clip-player:fullscreen[data-cinema="true"]',{timeout:3500});
 assert(await page.evaluate(()=>!document.querySelector(".control-deck").offsetHeight));
 await page.waitForFunction(()=>getComputedStyle(document.querySelector(".cinema-restore")).opacity==="1");
 await page.evaluate(()=>document.body.dispatchEvent(new KeyboardEvent("keydown",{key:"е",bubbles:true})));
 await page.waitForSelector('.clip-player:fullscreen[data-cinema="false"]',{timeout:3500});
 await page.keyboard.press("KeyT");
 await page.waitForSelector('.clip-player:fullscreen[data-cinema="true"]',{timeout:3500});
 await page.click(".cinema-restore");
 await page.waitForSelector('.clip-player:fullscreen[data-cinema="false"]',{timeout:3500});
 await page.keyboard.press("KeyT");
 await page.waitForSelector('.clip-player:fullscreen[data-cinema="true"]',{timeout:3500});
 await page.keyboard.press("KeyT");
 await page.waitForSelector('.clip-player:fullscreen[data-cinema="false"]',{timeout:3500});
 for(let cycle=0;cycle<6;cycle++){
   await page.evaluate(async()=>{
     if(document.fullscreenElement)await document.exitFullscreen();
   });
   await page.waitForSelector('.clip-player:not(:fullscreen)[data-cinema="false"]',{timeout:3500});
   await page.focus(".clip-player");
   await page.keyboard.press("KeyT");
   await page.keyboard.press("KeyT");
   await page.waitForSelector('.clip-player:fullscreen[data-cinema="false"]',{timeout:3500});
   assert(await page.evaluate(()=>document.querySelector(".control-deck").offsetHeight>0));
 }
 console.log("Six rapid fullscreen toggles passed");
 await page.keyboard.press("Escape");
 await page.evaluate(async()=>{
   if(document.fullscreenElement)await document.exitFullscreen();
   const modules=performance.getEntriesByType("resource").map(r=>r.name);
   const get=s=>import(modules.find(m=>m.includes(s)));
   const React=(await get("/react.js?")).default;
   const {createRoot}=(await get("/react-dom_client.js?")).default;
   const {useStudioStore}=await get("/stores/studioStore.ts");
   const {Inspection}=await import("/src/components/Director.tsx");
   const old=window.__TAURI_INTERNALS__.invoke;
   window.__TAURI_INTERNALS__.invoke=async(cmd,args)=>cmd==="audit_result"
    ? {original_audio:2,original_subtitles:1,frames:120,gaps:[4.55],audio_offset:.02,audio_end_delta:.01,audio:2,subtitles:1,samples:16,alerts:[[2.5,30,"color"]]}
    : old(cmd,args);
   useStudioStore.setState({enqueueCustom:async(...args)=>{window.repair=args;return true}});
   const div=document.createElement("section");
   div.style.cssText="position:fixed;inset:0;z-index:6000;background:var(--color-paper)";
   document.body.append(div);
   createRoot(div).render(React.createElement(Inspection,{job:{id:"audit",input:"episode.mkv",settings:{trim_enabled:false},media:{duration_ms:160000,audio:[{}],subtitles:[]}},sec:1,seek:t=>window.seekQC=t}));
 });
 await page.waitForSelector(".inspection summary");
 await page.click(".inspection summary");
 await page.click(".inspection .desk-row:first-of-type button:last-child");
 await page.waitForSelector(".inspection p");
 assert((await page.$eval(".inspection",e=>e.innerText)).includes("16/16"));
 assert((await page.$eval(".inspection",e=>e.innerText)).includes("2/2"));
 assert((await page.$eval(".inspection",e=>e.innerText)).includes("1/1"));
 await page.click(".inspection .desk-row:last-of-type button:first-child");
 assert.equal(await page.evaluate(()=>window.seekQC),2.5);
 await page.click(".inspection .desk-row:last-of-type button:last-child");
 await page.waitForFunction(()=>window.repair);
 assert.deepEqual(await page.evaluate(()=>[window.repair[0].trim_start_sec,window.repair[0].trim_end_sec,window.repair[2],window.repair[3]]),[27,33,false,true]);
 await page.evaluate(async()=>{
  const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
  const old=window.__TAURI_INTERNALS__.invoke;
  window.callsQC=[];
  window.__TAURI_INTERNALS__.invoke=(cmd,args)=>{
    if(cmd==="audit_result")window.callsQC.push(args.id);
    return old(cmd,args);
  };
  document.querySelector(".activity-list input[type=checkbox]").click();
  const next=()=>new Promise(resolve=>setTimeout(resolve,150));
  await next();
  const jobs=["autoA","autoB","preview"].map(id=>({id,file_name:id,preview_clip:id==="preview",settings:{container:"mkv"},media:{},status:"queued"}));
  store.setState({queue:{jobs,running:true,paused:false}});
  await next();
  store.setState({queue:{jobs:jobs.map(j=>({...j,status:"done",finished_at:"today"})),running:true,paused:false}});
  await next();
  if(window.callsQC.length)throw Error("QC ran during render");
  store.setState(s=>({queue:{...s.queue,running:false}}));
 });
 await page.waitForFunction(()=>window.callsQC.length>=2,{timeout:3500});
 assert.deepEqual(await page.evaluate(()=>window.callsQC),["autoA","autoB"]);
 assert.deepEqual(errors,[]);
 console.log("Screening checks passed");
} finally{await browser.close()}
