import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import type { Job, MediaInfo, QueuePreviewFrame } from "../types";
import { StudioIcon } from "./StudioIcon";

import { initialPreviewPosition } from "../lib/previewMedia";

const covers = new Map<string, Promise<string>>();
let pending = Promise.resolve();

function frameCover(key: string, load: () => Promise<string>) {
  const cached = covers.get(key);
  if (cached) return cached;
  const result = pending.then(() => {
    if (useStudioStore.getState().queue.running) throw new Error("Queue active");
    return load();
  });
  pending = result.then(() => undefined, () => { if (covers.get(key) === result) covers.delete(key); });
  covers.set(key, result);
  if (covers.size > 48) covers.delete(covers.keys().next().value!);
  return result;
}

export function MediaCover({ media, job, large = false, animate=false }: { animate?:boolean; media: MediaInfo; job?: Job; large?: boolean }) {
  const rendering = useStudioStore((s) => s.queue.running);
  const sequenceFps = useStudioStore((s) => s.render.sequence_fps);
  const ref = useRef<HTMLDivElement>(null);
  const [visible, setVisible] = useState(false);
  const [image, setImage] = useState<{ key: string; url: string }>();
  const isOutput = job?.status === "done" && !job.settings.container.startsWith("seq_") && !media.is_cbz;
  const width = large ? 640 : 240;
  const [frame,setFrame]=useState(0);
  useEffect(()=>{
    if(!animate||rendering||window.matchMedia("(prefers-reduced-motion: reduce)").matches)return;
    const timer=setInterval(()=>setFrame(n=>(n+1)%5),1250);
    return ()=>clearInterval(timer);
  },[animate,rendering]);
  const sec = animate&&frame&&media.duration_ms&&!media.is_image ? frame*media.duration_ms/6000 : large && !media.is_sequence && !media.is_cbz ? initialPreviewPosition(media) : 0;
  const key = isOutput ? `output:${job.id}:${job.finished_at}:${width}`
    : `source:${media.path}:${media.size_bytes}:${width}:${sec}:${media.is_sequence ? sequenceFps : 0}`;
  useEffect(() => {
    if (!ref.current || visible) return;
    const observer = new IntersectionObserver(([entry]) => {
      if (entry.isIntersecting) setVisible(true);
    });
    observer.observe(ref.current);
    return () => observer.disconnect();
  }, [visible]);
  useEffect(() => {
    if (!visible || !isTauriEnv() || (rendering && !covers.has(key))) return;
    let active = true;
    const load = () => isOutput
      ? invoke<QueuePreviewFrame>("queue_preview_frame", {
        jobId: job.id, sec: Math.min(20, (media.duration_ms ?? 0) / 4000), withSource: false, maxWidth: width,
      }).then((frame) => frame.output)
      : invoke<string>("wizard_source_frame", { media, sec, sequenceFps, maxWidth: width });
    void frameCover(key, load).then((url) => {
      if (active) setImage({ key, url });
    }).catch(() => {});
    return () => { active = false; };
  }, [visible, rendering, key, job?.id, isOutput, media, sec, sequenceFps, width]);

  function accent(img:HTMLImageElement){
    if(!large||!img.closest(".smart-frame"))return;
    const c=document.createElement("canvas");c.width=16;c.height=12;
    const ctx=c.getContext("2d");if(!ctx)return;
    ctx.drawImage(img,0,0,16,12);
    const data=ctx.getImageData(0,0,16,12).data;
    let x=0,y=0;
    for(let i=0;i<data.length;i+=4){
      x+=2*data[i]-data[i+1]-data[i+2];
      y+=Math.sqrt(3)*(data[i+1]-data[i+2]);
    }
    if(Math.hypot(x,y)>30)document.documentElement.style.setProperty("--frame-hue",String(Math.round(Math.atan2(y,x)*180/Math.PI)));
  }
  return <div ref={ref} className="media-cover" data-sequence={Boolean(media.is_sequence)} aria-hidden="true">
    {image?.key === key ? <img onLoad={e=>accent(e.currentTarget)} src={image.url} alt="" draggable={false} onError={() => setImage(undefined)} />
      : <StudioIcon name={media.is_sequence ? "sequence" : "render"} />}
  </div>;
}
