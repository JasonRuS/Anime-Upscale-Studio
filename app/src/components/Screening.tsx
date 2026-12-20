import {invoke} from "@tauri-apps/api/core";
import {useEffect,useRef,useState} from "react";
import type {Job,TrackInfo,FilmstripThumb} from "../types";
import {useI18n} from "../i18n";
import {PreviewFilmstrip} from "./PreviewFilmstrip";
import {formatDurationMs,parseTimecodeInput} from "../lib/format";

type Tracks={audio:TrackInfo[];subtitles:TrackInfo[];duration:number};
type Pair=[string,string];
export function loadPair(jobId:string,sec:number,audioIndex=0):Promise<Pair>{
  const get=(source:boolean)=>invoke<string>("queue_preview_clip",{jobId,sec,durationSec:6,source,paired:true,audioIndex:source?0:audioIndex});
  return Promise.all([get(true),get(false)]);
}

export function clipSpan(job:Job,at:number,total:number){
  let end=0;
  const r=job.settings, cap=(job.media.duration_ms||0)/1000;
  if(r.trim_enabled)for(const z of [{start_sec:r.trim_start_sec,end_sec:r.trim_end_sec},...r.multi_trim_ranges]){
    const span=Math.min(cap,z.end_sec>0?z.end_sec:cap)-Math.max(0,z.start_sec);
    if(span>.1)end+=span;
    if(end>at+.001)return Math.min(6,end-at,total-at);
  }
  return Math.min(6,total-at);
}

export function useScreening(job:Job|undefined,start:number,initial:Pair,playing:boolean,time:number,reset:(resume:boolean)=>void){
  const {tr,isEn}=useI18n();
  const [tracks,setTracks]=useState<Tracks>(),[frames,setFrames]=useState<FilmstripThumb[]>([]);
  const [at,setAt]=useState(start),[urls,setUrls]=useState(initial),[track,setTrack]=useState(0);
  const [loading,setLoading]=useState(false),[error,setError]=useState("");
  const [subtitle,setSubtitle]=useState(-1),[cues,setCues]=useState<{from:number;to:number;line:string}[]>([]);
  const serial=useRef(0);
  const [drag,setDrag]=useState<number>();
  const [revision,setRevision]=useState(0);
  const pending=useRef(false);
  const buffer=useRef<{at:number;track:number;data:Promise<Pair>}|undefined>(undefined);
  const total=(tracks?.duration||job?.media.duration_ms||0)/1000;
  const next=job?at+clipSpan(job,at,total):0;
  useEffect(()=>{
    if(!job)return;
    let active=true;
    invoke<Tracks>("screening_tracks",{jobId:job.id}).then(t=>{
      if(!active)return;
      setTracks(t);
      return invoke<FilmstripThumb[]>("get_filmstrip",{mediaPath:job.output,durationMs:t.duration,count:8})
        .then(f=>{if(active)setFrames(f)});
    }).catch(e=>{if(active)setError(String(e))});
    return()=>{active=false;serial.current++};
  },[job?.id]);
  useEffect(()=>{
    if(!job||subtitle<0)return;
    let active=true;
    invoke<string>("screening_tracks",{jobId:job.id,subtitle}).then(text=>{
      if(active)setCues(text.replace(/\r/g,"").split(/\n\n+/).flatMap(part=>{
        const lines=part.split("\n"),i=lines.findIndex(l=>l.includes(" --> "));
        if(i<0)return [];
        const [from,to]=lines[i].split(" --> ").map(v=>parseTimecodeInput(v.split(" ")[0])??0);
        return [{from,to,line:lines.slice(i+1).join("\n").replace(/<[^>]+>/g,"")}];
      }));
    }).catch(e=>{if(active)setError(String(e))});
    return()=>{active=false};
  },[job?.id,subtitle]);
  const hasNext=!!job&&next<total-.055;
  useEffect(()=>{
    if(!job||!playing||!hasNext||loading||buffer.current?.at===next&&buffer.current.track===track)return;
    const data=loadPair(job.id,next,track);
    void data.catch(()=>{});
    buffer.current={at:next,track,data};
  },[playing,job?.id,next,track,hasNext,loading]);
  async function go(sec:number,audio=track,resume=playing){
    if(!job)return;
    sec=Math.max(0,Math.min(sec,total-.12));
    pending.current=true;
    const id=++serial.current;
    const ready=buffer.current;
    buffer.current=undefined;
    setLoading(true);setError("");
    try{
      const data=await (ready?.at===sec&&ready.track===audio?ready.data:loadPair(job.id,sec,audio));
      if(id!==serial.current)return;
      reset(resume);setRevision(n=>n+1);setAt(sec);setUrls(data);setTrack(audio);
    }catch(e){if(id===serial.current)setError(String(e))}
    finally{if(id===serial.current){pending.current=false;setLoading(false)}}
  }
  const pos=at+time;
  const shown=drag??pos;
  const line=cues.find(c=>pos>=c.from&&pos<c.to)?.line;
  const panel=job&&<div className="screening">
    <PreviewFilmstrip frames={frames} position={shown} duration={total} onSeek={s=>void go(s)}/>
    <div className="clip-tools">
      <span className="num">{formatDurationMs(Math.max(1,shown*1000),isEn)} / {formatDurationMs(total*1000,isEn)}</span>
      <input className="range-input movie-position" type="range" min={0} max={Math.max(.1,total-.12)} step=".1" value={shown}
        aria-label={tr("Позиция в серии","Episode position")} aria-valuetext={formatDurationMs(Math.max(1,shown*1000),isEn)}
        onChange={e=>setDrag(Number(e.target.value))}
        onPointerDown={e=>e.currentTarget.setPointerCapture(e.pointerId)}
        onPointerUp={e=>{setDrag(undefined);void go(Number(e.currentTarget.value))}}
        onPointerCancel={()=>setDrag(undefined)}
        onBlur={()=>setDrag(undefined)}
        onKeyUp={e=>{if(drag!==undefined){setDrag(undefined);void go(Number(e.currentTarget.value))}}}/>
      {tracks?.audio.length?<select className="control" disabled={loading} aria-label={tr("Аудиодорожка","Audio track")} value={track} onChange={e=>void go(Math.max(0,Math.min(pos,total-.12)),Number(e.target.value))}>
        {tracks.audio.map((t,i)=><option key={i} value={i}>{i+1}. {t.title||t.language||t.codec}</option>)}
      </select>:null}
      {!!tracks?.subtitles.length&&<select className="control" aria-label={tr("Субтитры","Subtitles")} value={subtitle} onChange={e=>{setCues([]);setSubtitle(Number(e.target.value))}}>
        <option value={-1}>{tr("Без субтитров","No subtitles")}</option>
        {tracks.subtitles.map((t,i)=><option key={i} value={i} disabled={t.bitmap}>{i+1}. {t.title||t.language||t.codec}</option>)}
      </select>}
      {loading&&<span role="status">{tr("Подготовка видео…","Preparing video…")}</span>}
      {error&&<span role="alert">{error}</span>}
    </div>
  </div>;
  return {position:pos,urls:job?urls:initial,panel,line,revision,loading,
    restart:job&&at>0&&!hasNext?()=>go(0,track,true):undefined,
    advance:hasNext?()=>{if(!pending.current)void go(next,track,true)}:undefined};
}
