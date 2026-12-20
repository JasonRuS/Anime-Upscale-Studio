import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { previewTimecode } from "../lib/previewMedia";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { WizardDisclosure } from "./WizardDisclosure";
import type { TimeRange } from "../types";

type MotionMark = { kind: "cut" | "hold"; start: number; end: number };
type Scan = { start: number; end: number; marks: MotionMark[] };

export function MotionTimeline({ input, sec, duration, onSeek }: {
  input: string;
  sec: number;
  duration: number;
  onSeek: (sec: number) => void;
}) {
  const { tr } = useI18n();
  const rife = useStudioStore((s) => s.render.rife);
  const updateRender = useStudioStore((s) => s.updateRender);
  const [result, setResult] = useState<{ scan: Scan; threshold: number }>();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string>();
  const [range, setRange] = useState<TimeRange>();
  const scan = result?.threshold === rife.scene_threshold ? result?.scan : undefined;
  const zones = rife.exclude_enabled
    ? [{ start_sec: rife.exclude_start_sec, end_sec: rife.exclude_end_sec }, ...rife.exclude_zones]
      .filter((zone) => zone.end_sec > zone.start_sec + .5)
    : [];
  const validRange = range && range.end_sec > range.start_sec + .5;
  const scanMotion = async () => {
    setBusy(true);
    setError(undefined);
    try {
      const threshold = rife.scene_threshold;
      const scan = await invoke<Scan>("scan_interpolation_motion", { input, sec, threshold });
      setResult({ scan, threshold });
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  };
  const exclude = () => {
    if (!range || !validRange) return;
    updateRender((current) => ({
      ...current,
      rife: { ...current.rife, exclude_enabled: true, exclude_zones: [...current.rife.exclude_zones, range] },
    }));
    setRange(undefined);
  };
  const start = scan?.start ?? 0;
  const end = scan?.end ?? duration;
  const span = Math.max(.001, end - start);
  const left = (time: number) => 100 * (time - start) / span;
  const label = (mark: MotionMark) => mark.kind === "cut" ? tr("Склейка", "Cut") : tr("Пауза", "Hold");
  const visibleMarks = scan?.marks.filter((mark) => mark.kind === "cut" || rife.preserve_rhythm) ?? [];
  return (
    <WizardDisclosure title={tr("Склейки, паузы и исключения", "Cuts, holds, and exclusions")}>
      <div className="seg-row">
        <button type="button" className="btn btn-secondary" disabled={busy || !isTauriEnv()}
          onClick={() => void scanMotion()}>
          {busy ? tr("Анализ…", "Scanning…") : tr("Проверить следующие 20 с", "Scan next 20 s")}
        </button>
        <button type="button" className="btn btn-ghost"
          onClick={() => setRange({ start_sec: sec, end_sec: Math.min(duration, sec + 2) })}>
          {tr("Отметить участок", "Mark range")}
        </button>
      </div>
      {error && <p className="notice notice-error" role="alert">{error}</p>}
      {(scan || zones.length > 0) && (
        <div className="motion-analysis">
          <div className="field-head">
            <span className="num">{previewTimecode(start)} – {previewTimecode(end)}</span>
            <span>{tr("Красный — склейки · Золото — паузы · Светлый — исключения", "Red — cuts · Gold — holds · Light — exclusions")}</span>
          </div>
          <div className="motion-canvas" aria-label={tr("Разметка движения", "Motion timeline")}>
            {zones.filter((z) => z.end_sec > start && z.start_sec < end).map((z, i) => <span key={i} data-kind="zone"
              style={{ left: `${left(Math.max(start, z.start_sec))}%`, width: `${left(Math.min(end, z.end_sec)) - left(Math.max(start, z.start_sec))}%` }}
              title={`${previewTimecode(z.start_sec)} – ${previewTimecode(z.end_sec)}`} />)}
            {visibleMarks.map((mark) => <button key={`${mark.kind}:${mark.start}`} type="button" data-kind={mark.kind}
              style={{ left: `${left(mark.start)}%`, width: `${100 * (mark.end - mark.start) / span}%` }}
              title={`${label(mark)} · ${previewTimecode(mark.start)}`}
              aria-label={`${label(mark)} · ${previewTimecode(mark.start)}`}
              onClick={() => onSeek(mark.start)} />)}
            {sec >= start && sec <= end && <span className="motion-playhead" style={{ left: `${left(sec)}%` }} aria-hidden="true" />}
          </div>
          {scan && visibleMarks.length === 0 && <span className="field-hint">
            {tr("На этом участке нет склеек или активных пауз.", "There are no cuts or active holds in this range.")}
          </span>}
        </div>
      )}
      {range && (
        <div className="seg-row">
          <label className="field">
            <span className="field-label">{tr("Начало, с", "Start, s")}</span>
            <input className="control" type="number" step=".1" min="0" max={duration} value={range.start_sec}
              onChange={(e) => setRange({ ...range, start_sec: Math.max(0, Math.min(duration, Number(e.target.value))) })} />
          </label>
          <label className="field">
            <span className="field-label">{tr("Конец, с", "End, s")}</span>
            <input className="control" type="number" step=".1" min="0" max={duration} value={range.end_sec}
              onChange={(e) => setRange({ ...range, end_sec: Math.max(0, Math.min(duration, Number(e.target.value))) })} />
          </label>
          <button type="button" className="btn btn-secondary" disabled={!validRange} onClick={exclude}>
            {tr("Отключить интерполяцию на участке", "Skip interpolation in range")}
          </button>
          <button type="button" className="btn btn-ghost" onClick={() => setRange(undefined)}>{tr("Отмена", "Cancel")}</button>
        </div>
      )}
      {rife.exclude_enabled && rife.exclude_zones.map((zone, index) => (
        <div className="field-head" key={`${zone.start_sec}:${zone.end_sec}:${index}`}>
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => onSeek(zone.start_sec)}>
            {previewTimecode(zone.start_sec)} – {previewTimecode(zone.end_sec)}
          </button>
          <button type="button" className="btn btn-ghost btn-sm" onClick={() => updateRender((current) => {
            const exclude_zones = current.rife.exclude_zones.filter((_, n) => n !== index);
            return { ...current, rife: { ...current.rife, exclude_zones, exclude_enabled:
              exclude_zones.length > 0 || current.rife.exclude_end_sec > current.rife.exclude_start_sec + .5 } };
          })}>{tr("Убрать", "Remove")}</button>
        </div>
      ))}
    </WizardDisclosure>
  );
}
