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
 await click(".workbench-modes button:nth-child(2)");
 await click(".source-actions .btn-primary");
 await page.waitForSelector(".source-screen .field-head .mono-path");
 await page.evaluate(async()=>{
   const {useStudioStore:store}=await import(performance.getEntriesByType("resource").find(r=>r.name.includes("/stores/studioStore.ts")).name);
   window.testStore=store;
   const source=store.getState().media[0];
   const media=[1,2].map(n=>({...source,path:"D:/Anime/S01E0"+n+".mkv",file_name:"S01E0"+n+".mkv",season_episode:[1,n]}));
   store.setState({media,selectedIdx:0});
 });
 await click(".source-screen .field-head .mono-path + .seg-row button");
 await sleep(900);
 await shot("season350");
 await click(".advice-review .btn-secondary");
 await click(".season-options [role=combobox]");
 await click('[role=option]:not([aria-disabled])');
 await click('.season-options label:first-of-type input');
 assert(await page.evaluate(()=>Object.keys(localStorage).some(k=>k.startsWith("aus.series."))));
 await page.evaluate(()=>{
   const media=window.testStore.getState().media.slice();
   media[1]={...media[1],video:{...media[1].video,height:576}};
   window.testStore.setState({media});
 });
 await click(".source-screen .field-head .mono-path + .seg-row button");
 await sleep(850);
 await page.waitForSelector(".advice-review",{timeout:3000});
 assert.equal(await page.$(".advice-review .btn-secondary"),null);
 assert(await page.$(".season-options button.btn-ghost"));
 await page.evaluate(()=>{
   const {render,media}=window.testStore.getState();
   window.__TAURI_INTERNALS__={
     invoke:async cmd=>cmd==="scan_quality"?Array(8).fill({model:"hd-balanced"}):null,
     convertFileSrc:()=>"",transformCallback:()=>0
   };
   window.testStore.setState({render:{...render,adaptive_scenes:false,chain:[render.chain[0]],
     episode_overrides:{[media[0].path]:{enabled:true,model:"manual"}}}});
 });
 await click(".season-options > .btn-secondary");
 await click(".season-options details summary");
 await click(".season-options details button");
 await page.waitForFunction(()=>Object.keys(window.testStore.getState().render.episode_overrides).length===2,{timeout:3500});
 const picked=await page.evaluate(()=>{
   const {media,render}=window.testStore.getState();
   delete window.__TAURI_INTERNALS__;
   return media.map(m=>render.episode_overrides[m.path].model);
 });
 assert.deepEqual(picked,["manual","sd-compact"]);
 assert.deepEqual(errors,[]);
 console.log("Compatible batch, saved profile and incompatible source checks passed");
} finally { console.log(errors); await browser.close(); }
