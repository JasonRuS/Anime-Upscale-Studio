import type {Job} from "../types";
import {useScreening} from "./Screening";
import {useEffect,useRef,useState} from "react";
import {useI18n} from "../i18n";

function isCinemaKey(e: KeyboardEvent) {
  return e.code==="KeyT" || ((!e.code || e.code==="Unidentified") && /^[tе]$/i.test(e.key));
}

export function ClipPlayer({urls:initial,labels,fps,job,start=0,onPosition}:{onPosition?:(sec:number)=>void;job?:Job;start?:number;urls:[string,string];labels:[string,string];fps:number}) {
  const {tr}=useI18n();
  const root=useRef<HTMLDivElement>(null);
  const a=useRef<HTMLVideoElement>(null), b=useRef<HTMLVideoElement>(null);
  const [length,setLength]=useState(0),[time,setTime]=useState(0);
  const [playing,setPlaying]=useState(false),[loop,setLoop]=useState(!job);
  const [zoom,setZoom]=useState(1),[speed,setSpeed]=useState(1);
  const [failed,setFailed]=useState(false),[full,setFull]=useState(false);
  const [audio,setAudio]=useState(false);
  const [mode,setMode]=useState("pair"),[divider,setDivider]=useState(50);
  const wipe=mode==="vertical" || mode==="horizontal";
  const moveWipe=(event:React.PointerEvent<HTMLDivElement>)=>{
    const rect=event.currentTarget.getBoundingClientRect();
    const pos=mode==="vertical"?(event.clientX-rect.left)/rect.width:(event.clientY-rect.top)/rect.height;
    if(Number.isFinite(pos)) setDivider(Math.min(100,Math.max(0,pos*100)));
  };
  const [cinema,setCinema]=useState(false);
  const pendingCinema=useRef<boolean|null>(null);
  useEffect(()=>{
    const el=root.current;
    if(!el || !cinema)return;
    let timer:number;
    const reveal=()=>{
      el.dataset.controls="visible";
      clearTimeout(timer);
      timer=window.setTimeout(()=>{delete el.dataset.controls},2200);
    };
    reveal();
    el.addEventListener("pointermove",reveal);
    return ()=>{
      el.removeEventListener("pointermove",reveal);
      clearTimeout(timer);
      delete el.dataset.controls;
    };
  },[cinema]);
  useEffect(()=>{
    // WebView2 can return keyboard focus to the document during fullscreen entry.
    const restore=(e:KeyboardEvent)=>{
      const el=root.current;
      if(!el || document.fullscreenElement!==el || e.defaultPrevented ||
        (e.target!==document && e.target!==document.body && e.target!==document.documentElement) ||
        e.ctrlKey || e.altKey || e.metaKey || e.repeat || !isCinemaKey(e))return;
      e.preventDefault();
      theater();
    };
    document.addEventListener("keydown",restore);
    return ()=>document.removeEventListener("keydown",restore);
  },[]);
  const [loupe,setLoupe]=useState(false);
  const resume=useRef(false);
  const {urls,panel,line,advance,position,revision,loading,restart}=useScreening(job,start,initial,playing,time,auto=>{
    pause();setLength(0);setTime(0);setFailed(false);resume.current=auto;
  });
  const clock=Math.floor(position*2)/2;
  useEffect(()=>{onPosition?.(clock)},[clock,onPosition]);
  const frame=1/(fps>0 && Number.isFinite(fps)?fps:24);
  function ready(){
    const end=Math.min(a.current?.duration||0,b.current?.duration||0);
    if(!a.current?.readyState||!b.current?.readyState||!Number.isFinite(end))return;
    setLength(end);
    for(const v of [a.current,b.current])v.playbackRate=speed;
    if(resume.current){
      resume.current=false;
      void Promise.all([a.current.play(),b.current.play()]).then(()=>setPlaying(true)).catch(()=>{pause();setFailed(true)});
    }
  }
  function pause(){a.current?.pause();b.current?.pause();setPlaying(false)}
  function seek(t:number){
    const value=Math.min(length,Math.max(0,t));
    for(const video of [a.current,b.current]) if(video)video.currentTime=value;
    setTime(value);
  }
  function step(dir:number){pause();seek((a.current?.currentTime||0)+dir*frame)}
  async function toggle(){
    if(!a.current||!b.current||!length)return;
    if(playing){pause();return}
    if(time>=length-.01){if(!loop&&restart){void restart();return}seek(0)}
    try{await Promise.all([a.current.play(),b.current.play()]);setPlaying(true)}
    catch(e){pause();if(!(e instanceof DOMException && e.name==="AbortError"))setFailed(true)}
  }
  useEffect(()=>{
    if(!playing)return;
    let id=0;
    function tick(){
      const left=a.current,right=b.current;
      if(!left||!right)return;
      const t=left.currentTime;
      if(left.ended||right.ended||t>=length){
        if(!loop){pause();setTime(length);void advance?.();return}
        seek(0);
        void Promise.all([left.play(),right.play()]).catch(pause);
      }else{
        setTime(t);
        if(!right.seeking&&Math.abs(right.currentTime-t)>Math.max(.024,frame))right.currentTime=t;
      }
      id=requestAnimationFrame(tick);
    }
    id=requestAnimationFrame(tick);
    return()=>cancelAnimationFrame(id);
  },[playing,loop,length,frame,urls,!!advance]);
  useEffect(()=>{
    const el=root.current!;
    const changed=()=>{
      const active=document.fullscreenElement===el;
      setFull(active);
      // An exit event may arrive while the next request is pending.
      // Only that request's completion may clear its queued toggle.
      if(!active)setCinema(false);
    };
    const wheel=(e:WheelEvent)=>{
      if(!e.ctrlKey&&!full&&zoom===1)return;
      e.preventDefault();
      setZoom(z=>Math.max(1,Math.min(8,z*(e.deltaY<0?2:.5))));
    };
    el.addEventListener("wheel",wheel,{passive:false});
    document.addEventListener("fullscreenchange",changed);
    return()=>{el.removeEventListener("wheel",wheel);document.removeEventListener("fullscreenchange",changed)};
  },[zoom,full]);
  useEffect(()=>{
    if(!loupe)return;
    let id=0;
    function draw(){
      for(const v of [a.current,b.current]){
        if(!v||v.readyState<2||!v.videoWidth)continue;
        const canvas=v.parentElement?.querySelector("canvas");
        if(!canvas)continue;
        const scale=Math.min(v.clientWidth/v.videoWidth,v.clientHeight/v.videoHeight);
        if(!scale)continue;
        const x=(parseFloat(root.current?.style.getPropertyValue("--lens-x")||"50")/100-.5)*v.clientWidth/scale+v.videoWidth/2;
        const y=(parseFloat(root.current?.style.getPropertyValue("--lens-y")||"50")/100-.5)*v.clientHeight/scale+v.videoHeight/2;
        const radius=24/scale;
        const ctx=canvas.getContext("2d");
        ctx?.clearRect(0,0,240,240);
        ctx?.drawImage(v,x-radius,y-radius,radius*2,radius*2,0,0,240,240);
      }
      id=requestAnimationFrame(draw);
    }
    draw();return()=>cancelAnimationFrame(id);
  },[loupe]);
  const fullscreen=async()=>{
    try{if(document.fullscreenElement)await document.exitFullscreen();else await root.current?.requestFullscreen()}
    catch{setFailed(true)}
  };
  function theater(){
    const el=root.current;
    if(!el)return;
    el.focus({preventScroll:true});
    // The fullscreen promise can resolve before fullscreenchange reaches React.
    if(pendingCinema.current!==null){
      pendingCinema.current=!pendingCinema.current;
    }else if(document.fullscreenElement===el){
      setCinema(previous=>!previous);
    }else{
      pendingCinema.current=true;
      void el.requestFullscreen().then(()=>{
        if(document.fullscreenElement===el){
          setCinema(pendingCinema.current===true);
          el.focus({preventScroll:true});
        }
        pendingCinema.current=null;
      }).catch(()=>{pendingCinema.current=null;setFailed(true)});
    }
  }
  return <div ref={root} data-cinema={cinema} className="clip-player" tabIndex={0} role="group" aria-label={labels.join(" / ")}
    onKeyDown={e=>{
      if(e.target instanceof HTMLInputElement||e.target instanceof HTMLSelectElement||e.altKey||e.ctrlKey)return;
      if(e.key==="ArrowLeft")step(-1);
      else if(e.key==="ArrowRight")step(1);
      else if(e.code==="KeyA")setMode("a");
      else if(e.code==="KeyB")setMode("b");
      else if(!e.metaKey&&isCinemaKey(e.nativeEvent)){if(!e.repeat)theater()}
      else if(e.code==="KeyF")void fullscreen();
      else if(e.code==="Space"&&e.target===e.currentTarget)void toggle();
      else return;
      e.preventDefault();e.stopPropagation();
    }}>
    <svg aria-hidden="true" width="0" height="0" style={{position:"absolute"}}>
      <filter id="studio-heatmap" colorInterpolationFilters="sRGB">
        <feColorMatrix type="saturate" values="0"/>
        <feComponentTransfer>
          <feFuncR type="table" tableValues="0 0 .2 .9 1 1 1 1 1"/>
          <feFuncG type="table" tableValues="0 .3 .9 .95 .6 .2 0 .5 1"/>
          <feFuncB type="table" tableValues="0 .85 .95 .2 0 0 0 .5 1"/>
        </feComponentTransfer>
      </filter>
    </svg>
    <div className="clip-pair"
      onPointerDown={e=>{
        if(!wipe || e.button!==0 || !e.isPrimary)return;
        e.currentTarget.setPointerCapture(e.pointerId);
        moveWipe(e);
      }}
      onPointerMove={e=>{if(wipe && e.currentTarget.hasPointerCapture(e.pointerId))moveWipe(e)}}
      onClick={()=>{if(cinema)root.current?.focus()}} data-loupe={loupe} data-mode={mode} onDoubleClick={()=>void fullscreen()}>
      {urls.map((src,i)=><div className="clip-pane" key={revision+"-"+i} style={{clipPath:i===0&&mode==="vertical"?"inset(0 "+(100-divider)+"% 0 0)":i===0&&mode==="horizontal"?"inset(0 0 "+(100-divider)+"% 0)":undefined}} onPointerMove={e=>{
        if(wipe && e.buttons)return;
        const box=e.currentTarget.getBoundingClientRect();
        root.current?.style.setProperty("--lens-x",(e.clientX-box.left)*100/box.width+"%");
        root.current?.style.setProperty("--lens-y",(e.clientY-box.top)*100/box.height+"%");
        root.current?.style.setProperty("--clip-anchor",[(e.clientX-box.left)*100/box.width+"%",(e.clientY-box.top)*100/box.height+"%"].join(" "));
      }}>
        <video ref={i?b:a} src={src} style={{transform:"scale("+zoom+")"}} playsInline muted={i===0||!audio}
          preload="auto" onLoadedMetadata={ready} onDurationChange={ready} onCanPlay={ready} onError={()=>{pause();setFailed(true)}} aria-label={labels[i]}/>
        {loupe&&<canvas width="240" height="240" className="desk-lens" aria-hidden="true"/>}
        <span>{labels[i]}</span>
      </div>)}
      {wipe && <i aria-hidden="true" className="wipe-rule" style={mode==="vertical"?{left:divider+"%"}:{top:divider+"%"}}/>}
      {line&&<div className="screen-caption">{line}</div>}
    </div>
    {cinema&&<button type="button" className="btn btn-secondary cinema-restore" onClick={theater}>{tr("Показать управление","Show controls")} (T)</button>}
    <div className="control-deck">
    <div className="clip-tools playback-controls">
      <select className="control" value={mode} aria-label={tr("Режим сравнения","Comparison mode")} onChange={e=>setMode(e.target.value)}>
        <option value="pair">{tr("Рядом","Side by side")}</option>
        <option value="heat">{tr("Тепловая карта","Heatmap")}</option>
        <option value="difference">{tr("Разница ×4","Difference ×4")}</option>
        <option value="vertical">{tr("Шторка по вертикали","Vertical wipe")}</option>
        <option value="horizontal">{tr("Шторка по горизонтали","Horizontal wipe")}</option>
        <option value="a">A / {labels[0]}</option><option value="b">B / {labels[1]}</option>
      </select>
      {(mode==="horizontal"||mode==="vertical")&&<input type="range" min="0" max="100" aria-label={tr("Граница","Wipe position")} value={divider} onChange={e=>setDivider(Number(e.target.value))}/>}
      <button type="button" className="btn btn-secondary btn-sm" disabled={!length||loading} onClick={()=>void toggle()}>{playing?tr("Пауза","Pause"):tr("Смотреть","Play")}</button>
      {[-1,1].map(n=><button type="button" key={n} className="btn btn-ghost btn-sm" disabled={!length} onClick={()=>step(n)}>{n<0?tr("−1 кадр","−1 frame"):tr("+1 кадр","+1 frame")}</button>)}
      <input type="range" className="range-input" aria-label={tr("Позиция обоих видео","Clip position")} step=".001" min="0" max={length||1} value={time} onChange={e=>seek(Number(e.target.value))}/>
      <span className="num">{time.toFixed(2)} / {length.toFixed(2)}</span>
      </div>
      <div className="clip-tools view-controls">
      <select aria-label={tr("Скорость","Speed")} className="control" value={speed} onChange={e=>{
        const value=Number(e.target.value);setSpeed(value);
        for(const v of [a.current,b.current])if(v)v.playbackRate=value;
      }}>{[.25,.5,1,1.5,2].map(n=><option key={n} value={n}>{n}×</option>)}</select>
      <button type="button" className="btn btn-secondary btn-sm" onClick={()=>setZoom(zoom===8?1:zoom*2)} title={tr("Ctrl + колесо мыши","Ctrl + wheel")}>{zoom*100}%</button>
      <button type="button" className="btn btn-secondary btn-sm" aria-pressed={loupe} onClick={()=>setLoupe(!loupe)}>{tr("Лупа","Loupe")}</button>
      <button type="button" className="btn btn-secondary btn-sm" aria-pressed={loop} onClick={()=>setLoop(!loop)}>{tr("Повтор","Loop")}</button>
      <button type="button" className="btn btn-secondary btn-sm" aria-pressed={audio} onClick={()=>setAudio(!audio)}>{tr("Звук B","Audio B")}</button>
      <button type="button" className="btn btn-ghost btn-sm" title="T" onClick={theater}>{tr("Кинотеатр","Cinema")}</button>
      <button type="button" className="btn btn-secondary btn-sm" onClick={()=>void fullscreen()}>{full?tr("Свернуть","Exit"):tr("Полный экран","Fullscreen")}</button>
    </div>
    </div>
    {panel}
    {failed&&<p role="alert">{tr("Не удалось воспроизвести видео или открыть полный экран. Обновите фрагмент.","Playback or fullscreen unavailable. Refresh the clip.")}</p>}
  </div>
}
