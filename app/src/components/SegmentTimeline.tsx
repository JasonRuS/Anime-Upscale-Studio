import { useState, type CSSProperties } from "react";
import { useI18n } from "../i18n";
import { formatDurationMs } from "../lib/format";
import type { Job } from "../types";

export function SegmentTimeline({ job }: { job: Job }) {
  const { isEn, tr } = useI18n();
  const [picked, setPicked] = useState<number | null>(null);
  const segments = job.segments ?? [];
  if (!segments.length) return null;

  const saved = segments.filter((segment) => segment.saved).length;
  const next = segments.findIndex((segment) => !segment.saved);
  const current = job.status === "running" ? job.active_segment : null;
  const activePercent = current != null && job.progress?.stage === "encode" && job.progress.pct != null
    ? Math.max(0, Math.min(100, job.progress.pct * segments.length - current * 100)) : null;
  const describe = (index: number) => {
    const part = segments[index];
    if (!part) return "";
    const times = part.start_ms != null && part.end_ms != null
      ? ` · ${formatDurationMs(Math.max(1,part.start_ms), isEn)}–${formatDurationMs(part.end_ms, isEn)}` : "";
    const state = part.saved
      ? tr("сохранён", "saved") : current === index
        ? activePercent == null ? tr("в работе", "processing") : `${Math.floor(activePercent)}%`
        : tr("ожидает", "waiting");
    return `${tr("Сегмент", "Segment")} ${index + 1}${times} · ${state}`;
  };
  const resumeMs = next < 0 ? null : segments[next].start_ms;
  const focused = picked ?? current ?? (next < 0 ? null : next);

  return <section className="optic-segments" aria-label={tr("Сегменты рендера", "Render segments")}>
    <div className="field-head">
      <strong>{tr("Сегменты рендера", "Render segments")}</strong>
      <span className="tag tag-gold num">{saved}/{segments.length} {tr("сохранено", "saved")}</span>
    </div>
    <div role="group" className="optic-segment-track" aria-label={tr("Шкала сегментов", "Segment timeline")}>
      {segments.map((segment, index) => {
        const label = describe(index);
        const duration = segment.start_ms != null && segment.end_ms != null
          ? Math.max(.3, (segment.end_ms - segment.start_ms) / 300_000) : 1;
        return <button type="button" key={index} data-state={segment.saved ? "saved" : current === index ? "active" : "pending"}
          aria-current={current === index ? "step" : undefined} aria-label={label} title={label}
          style={{ flexGrow: duration, "--segment-fill": `${current === index ? (activePercent ?? 0) : 0}%` } as CSSProperties}
          onPointerEnter={() => setPicked(index)} onPointerLeave={() => setPicked(null)}
          onFocus={() => setPicked(index)} onBlur={() => setPicked(null)} onClick={() => setPicked(index)}>
          {segment.saved && <span aria-hidden="true">✓ </span>}{index + 1}
        </button>;
      })}
    </div>
    <div className="field-head optic-segment-caption">
      {focused !== null && <span className="field-hint">{describe(focused)}</span>}
      {next >= 0 && <span className="field-hint">{resumeMs === null
        ? `${tr("Возобновление с сегмента", "Resume from segment")} ${next + 1}`
        : `${tr("Возобновление с", "Resume from")} ${formatDurationMs(resumeMs, isEn)}`}</span>}
    </div>
  </section>;
}
