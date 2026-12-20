import { useState, type CSSProperties } from "react";
import { useI18n } from "../i18n";
import { previewTimecode } from "../lib/previewMedia";
import type { FilmstripThumb } from "../types";

export function PreviewFilmstrip({ frames, position, duration, onSeek }: {
  frames: FilmstripThumb[];
  position: number;
  duration: number;
  onSeek: (sec: number) => void;
}) {
  const { tr } = useI18n();
  const [hover,setHover]=useState<number|null>(null);
  if (!frames.length) return null;
  const nearest = frames.reduce((best, frame) =>
    Math.abs(frame.sec - position) < Math.abs(best.sec - position) ? frame : best, frames[0]);
  const progress = duration > 0 ? Math.max(0, Math.min(1, position / duration)) : 0;
  return (
    <div className="wizard-filmstrip" aria-label={tr("Лента миниатюр видео", "Timeline filmstrip thumbnails")} role="group">
      {frames.some(f=>f.highlight) && <div className="seg-row scene-picks">
        {frames.map(f=>f.highlight && <button className="btn btn-ghost btn-sm" type="button" key={f.highlight}
          onClick={()=>onSeek(f.sec)}>{({motion:tr("Движение","Motion"),shadow:tr("Тени","Shadows"),detail:tr("Контуры","Line detail")})[f.highlight]} <span className="num">{previewTimecode(f.sec).slice(0,8)}</span></button>)}
      </div>}
      <div className="filmstrip-track" style={{ "--film-position": `${progress * 100}%` } as CSSProperties}>
        {hover!==null && frames[hover] && <div aria-hidden="true" className="filmstrip-hover"
          style={{left:"clamp(0px, calc("+((hover+.5)*100/frames.length)+"% - 96px), max(0px, 100% - 192px))"}}>
          <img alt="" src={frames[hover].data_url}/>
          <span className="num">{previewTimecode(frames[hover].sec)}</span>
        </div>}
        {frames.map((frame, index) => {
          const time = previewTimecode(frame.sec);
          return (
            <button type="button" className="filmstrip-frame" key={index}
              onPointerEnter={e=>{if(e.pointerType==="mouse") setHover(index)}} onPointerLeave={()=>setHover(null)}
              onFocus={e=>{if(e.currentTarget.matches(":focus-visible"))setHover(index)}} onBlur={()=>setHover(null)}
              onKeyDown={e=>{if(e.key==="Escape")setHover(null)}}
              aria-current={frame === nearest ? "time" : undefined}
              aria-label={`${tr("Кадр", "Frame")} ${time}`}
              onClick={() => onSeek(frame.sec)}>
              <img src={frame.data_url} alt="" draggable={false} decoding="async" />
              <span className="filmstrip-time num" aria-hidden="true">{time}</span>
            </button>
          );
        })}
        <span className="filmstrip-playhead" aria-hidden="true" />
      </div>
    </div>
  );
}
