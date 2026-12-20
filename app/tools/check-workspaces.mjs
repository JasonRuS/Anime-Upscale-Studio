import {createRequire} from "node:module";
import {resolve} from "node:path";
import {mkdir} from "node:fs/promises";
import assert from "node:assert/strict";
const {launch}=createRequire(resolve(process.env.HALLMARK_PUPPETEER || ".", "package.json"))("puppeteer-core");
const browser=await launch({executablePath:process.env.CHROME_PATH,headless:true});
const errors=[];
try {
 const page=await browser.newPage();
 page.on("pageerror",err=>errors.push(err.message));
 page.on("console",msg=>{if(msg.type()==="error") errors.push(msg.text())});
 const url=process.argv[2]||"http://127.0.0.1:1427/";
 const sleep=ms=>new Promise(r=>setTimeout(r,ms));
 await mkdir("qa/screens",{recursive:true});
 async function shot(name){
   await sleep(500);
   await page.screenshot({path:"qa/screens/"+name+".png"});
   assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth+1),name);
 }
 const click=async selector=>{await page.waitForSelector(selector,{visible:true,timeout:4500});await page.click(selector)};
 await page.setViewport({width:1280,height:800});
 await page.goto(url,{waitUntil:"networkidle0"});
 if(await page.$("dialog[open]")) {await shot("setup");await page.keyboard.press("Escape");await sleep(450)}
 await shot("empty");
 for (const width of [375, 980, 1280]) {
   await page.setViewport({width,height:800});
   await shot("import-"+width);
   assert(await page.evaluate(()=>{
     const scene=document.querySelector(".coast-scene");
     return scene.clientWidth>=scene.closest(".source-screen").clientWidth-3 &&
       document.querySelector(".tablist").ariaOrientation===(innerWidth>=981?"vertical":"horizontal");
   }),"Import layout "+width);
 }
 await page.focus("#tab-render");
 await page.keyboard.press("ArrowDown");
 await page.waitForSelector('#tab-queue[aria-selected="true"]');
 await page.keyboard.press("ArrowUp");
 await page.waitForSelector('#tab-render[aria-selected="true"]');
 await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   const s=store.getState();
   store.setState({settings:{...s.settings,language:"ru"},trtModalOpen:true,
     components:[...s.components,{id:"qa-core",name:"FFmpeg (QA)",category:"core",state:"missing",download_bytes:1024}]});
 });
 await page.waitForSelector("#setup-core-title",{visible:true,timeout:4000});
 await shot("light-ru");
 assert(!await page.$("details.setup-extras[open]"));
 await page.keyboard.press("Escape");
 await page.waitForSelector("dialog[open]",{hidden:true,timeout:4000});
 await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   store.setState(s=>({components:s.components.filter(c=>c.id!=="qa-core")}));
 });
 await click(".source-actions .btn-primary");
 await page.waitForSelector(".smart-choice");
 await sleep(600);
 await click(".desk-toggle");
 await page.waitForSelector('.desk-toggle[aria-expanded="false"]');
 await click(".desk-toggle");
 await page.waitForSelector('.desk-toggle[aria-expanded="true"]');
 await page.focus(".desk-splitter");
 await page.keyboard.press("ArrowLeft");
 await page.waitForSelector('.desk-splitter[aria-valuenow="320"]',{timeout:2000});
 await page.keyboard.press("ArrowRight");
 assert.deepEqual(await page.evaluate(async()=>{
    const {episodeOrder}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
    return episodeOrder([{file_name:"10"},{file_name:"2"},{file_name:"A",season_episode:[2,1]},{file_name:"B",season_episode:[1,10]}]).map(f=>f.file_name);
 }),["B","A","2","10"]);
 for(const scale of [1.25,1.5,1.75,2]){
    await page.setViewport({width:Math.floor(1920/scale),height:Math.floor(1080/scale),deviceScaleFactor:scale});
    await shot("dpi-"+scale);
 }
 await page.setViewport({width:1280,height:800,deviceScaleFactor:1});
 await shot("smart-ru");
 await click(".smart-source .desk-lab summary");
 await click(".smart-source .lab-tools summary");
 await click(".smart-source .lab-tools .desk-row button:nth-child(2)");
 assert.equal(await page.$eval(".smart-source .tune-row input",e=>e.value),"1.3");
 await shot("remaster");
 await click(".smart-source .lab-tools .desk-row button:last-child");
 await click(".smart-source .lab-tools summary");
 await click(".smart-source .desk-lab .desk-row button");
 assert(await page.evaluate(()=>JSON.parse(localStorage.getItem("desk.projects"))[0].paths.length>0));
 await shot("lab-ru");
 await click(".smart-source .desk-lab summary");
 await click(".desk-activity button");
 await shot("notifications-ru");
 await click(".desk-activity button");
 await page.evaluate(()=>{document.documentElement.dataset.light="true";document.documentElement.dataset.side="left"});
 await shot("smart-light");
 assert(await page.evaluate(()=>document.querySelector(".wizard-footer").getBoundingClientRect().right<=document.querySelector(".render-main").getBoundingClientRect().left));
 assert(await page.evaluate(()=>document.querySelector(".summary-aside").getBoundingClientRect().x < document.querySelector(".render-main").getBoundingClientRect().x));
 await page.evaluate(()=>{document.documentElement.dataset.light="false";document.documentElement.dataset.side="right"; document.querySelector(".workspace").scrollTop=0});
 await page.setViewport({width:1280,height:720});
 await shot("smart-720-ru");
 await click(".smart-frame");
 await page.waitForSelector("#frame-review .preview-stage",{visible:true});
 await shot("comparison-720-ru");
 const bounds=await page.evaluate(()=>{
   const rect=selector=>document.querySelector(selector).getBoundingClientRect();
   return {header:rect(".topbar").bottom,top:rect("#frame-review").top,
     bottom:rect("#frame-review .preview-stage").bottom,footer:rect(".wizard-footer").top};
 });
 assert(bounds.top>=bounds.header-1 && bounds.bottom<=bounds.footer+1,JSON.stringify(bounds));
 await click(".workbench-modes button:first-child");
 await page.setViewport({width:1280,height:800});
 await click(".smart-choice:first-of-type");
 await page.waitForSelector('.smart-choice:first-of-type[aria-pressed=true]');
 await click(".advice-review .btn-secondary");
 await page.waitForSelector(".smart-source > .btn-secondary",{timeout:3000});
 await click(".smart-source > .btn-secondary");
 await click(".workbench-modes button:nth-child(3)");
 await click(".wizard-steps li:nth-child(2) button");
 await shot("expert");
 await click('[data-deck="image"] summary');
 await click('[data-deck="image"] [draggable]:first-child button:last-child');
 assert.equal(await page.$eval(".wizard-image-columns section",el=>el.getAttribute("aria-labelledby")),"wizard-motion-title");
 await click('[data-deck="image"] > div > button');
 assert.equal(await page.$eval(".wizard-image-columns section",el=>el.getAttribute("aria-labelledby")),"wizard-size-title");
 await click('[data-deck="image"] summary');
 await click(".workbench-modes button:nth-child(2)");
 await click(".wizard-steps li:nth-child(3) button");
 await shot("studio");
 await page.evaluate(()=>{
   document.querySelectorAll(".summary-aside details").forEach(d=>d.open=true);
 });
 for(const [width,height,side] of [[1360,880,"right"],[1280,720,"left"],[1024,600,"right"],[860,600,"right"]]){
   await page.setViewport({width,height});
   await page.evaluate(side=>{
     document.documentElement.dataset.side=side;
     document.querySelector(".render-wizard").scrollIntoView({block:"start"});
   },side);
   await sleep(450);
   if(width>980)assert(await page.$eval(".summary-aside",el=>el.getBoundingClientRect().bottom<=innerHeight+1),"Initial rail at "+width);
   await page.evaluate(side=>{
     document.documentElement.dataset.side=side;
     const aside=document.querySelector(".summary-aside");
     aside.scrollIntoView({block:"start"});aside.scrollTop=aside.scrollHeight;
   },side);
   await shot("summary-"+width+"-"+side);
   const layout=await page.evaluate(()=>{
     const aside=document.querySelector(".summary-aside");
     const a=aside.getBoundingClientRect(),b=document.querySelector(".wizard-footer").getBoundingClientRect();
     const overlap=Math.min(a.bottom,b.bottom)-Math.max(a.top,b.top);
     return {overlap:Math.min(a.right,b.right)>Math.max(a.left,b.left)?overlap:0,bottom:a.bottom,view:innerHeight,height:aside.scrollHeight};
   });
   console.log(width,layout);
   assert(layout.overlap<=1&& (width<=980||layout.bottom<=height+1),"Summary obstruction at "+width);
 }
 await page.setViewport({width:1280,height:800});
 await click(".workbench-modes button:first-child");
 assert(await page.$('.smart-choice:first-of-type[aria-pressed=true]'));
 for(const width of [960,640,375]) {await page.setViewport({width,height:720});await shot("smart-"+width)}
 await page.setViewport({width:1440,height:900});
 await click(".wizard-footer-actions .btn-secondary");
 for(const tab of ["queue","settings","components","render"]) {
    await page.evaluate(tab=>location.hash=tab,tab);
    await shot(tab);
    if(tab==="settings") {
      await click(".settings-rail button:first-child");
      for (const [key,theme] of [["End","graphite"],["Home","wine"]]) {
        await click("#set-appearance");
        await page.keyboard.press(key);
        await page.keyboard.press("Enter");
        await page.waitForSelector('html[data-appearance="'+theme+'"]',{timeout:3000});
        await shot("settings-"+theme);
      }
      await page.setViewport({width:375,height:800});
      await shot("settings-narrow");
      await page.setViewport({width:1440,height:900});
    }
    if(tab==="components") {
      const item="details.catalog-disclosure:not([open]) > summary";
      await click(item);
      await shot("components-open");
      assert(await page.$("details.catalog-disclosure[open]"));
    }
 }
 await page.waitForSelector(".wizard-footer-actions .btn-primary");
 await click(".wizard-footer-actions .btn-primary");
 await shot("running");
 assert(await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   return store.getState().queue.jobs.length>=2;
 }));
 await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   store.setState(s=>({queue:{...s.queue,paused:true,pause_reasons:["manual","thermal","disk","game"]}}));
 });
 await page.waitForSelector(".queue-holds",{timeout:3500});
 assert.equal(await page.$$eval(".queue-holds p",x=>x.length),4);
 await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   const job=store.getState().queue.jobs.find(j=>j.status==="running");
   store.setState({queue:{running:false,paused:false,jobs:[{...job,status:"done",finished_at:new Date().toISOString(),
     verified_output:{width:1920,height:1080,fps:23.976,audio:2,subtitles:1,chapters:0,attachments:1,deep:true}}]}});
 });
 await page.waitForSelector(".result-report",{visible:true,timeout:3500});
 const lastSummary='.queue-job[data-job-state="done"] > summary';
 await shot("report-auto");
 await click(lastSummary);
 await page.waitForSelector('.queue-job[data-job-state="done"]:not([open])',{timeout:3500});
 await shot("report-closed");
 await click(lastSummary);
 await page.waitForSelector(".result-report",{visible:true,timeout:3500});
 assert.equal(await page.$$eval(".result-report tbody tr",x=>x.length),7);
 await page.$eval(".result-report",e=>e.scrollIntoView({block:"center"}));
 await shot("report-ru");
 await page.evaluate(()=>Array.from(document.querySelectorAll(".queue-job button")).find(b=>b.textContent.trim()==="Сравнить").click());
 await page.waitForSelector(".inspection",{visible:true,timeout:4000});
 await click(".inspection summary");
 await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   for(let i=0;i<5;i++){
     store.setState(s=>({queue:{...s.queue,jobs:s.queue.jobs.map(j=>({...j}))}}));
     await new Promise(resolve=>requestAnimationFrame(resolve));
   }
 });
 assert.equal(await page.$$eval(".inspection",els=>els.length),1);
 await shot("inspection");

 await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   store.getState().openSettingsPage("gpu");
 });
 await page.waitForSelector(".load-profile-options",{visible:true,timeout:3500});
 assert.equal(await page.$$eval(".load-profile-options button",x=>x.length),4);
 await shot("gpu-ru");
 await page.evaluate(async()=>{
    const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
    store.getState().clearMedia();store.getState().setTab("render");
 });
 await page.waitForSelector(".project-cover",{visible:true,timeout:4000});
 await shot("projects-ru");
 await click(".project-cover");
 await page.waitForSelector(".smart-choice",{visible:true,timeout:4000});
 assert(await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   const p=JSON.parse(localStorage.getItem("desk.projects"))[0];
   return store.getState().media[0].path===p.paths[0]&&store.getState().render.final_size.mode===p.render.final_size.mode;
 }),"project restore");
 assert.deepEqual(errors,[]);
 console.log("Workspace checks passed");
} finally {console.log(errors);await browser.close()}
