import { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useI18n } from "../i18n";
import { previewTimecode } from "../lib/previewMedia";
import type { Job } from "../types";

type Frame = [timestamp: number, image: string];
type Triplet = [Frame, Frame, Frame];

export function InterpolationStrip({ job, sec, onFrame }: {
  job: Job;
  sec: number;
  onFrame: (frame: Frame | null, label?: string) => void;
}) {
  const { tr } = useI18n();
  const [frames, setFrames] = useState<Triplet | null>(null);
  const [selected, setSelected] = useState<number | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState("");
  const rife = job.settings.rife;
  if (!rife.enabled || rife.factor !== 2 * rife.factor_den || rife.preserve_rhythm ||
    job.settings.trim_enabled || job.settings.multi_trim_ranges.length || job.media.is_image ||
    job.media.is_sequence || job.media.is_cbz || job.media.video?.vfr) return null;

  const titles = [tr("Исходный", "Original"), tr("Промежуточный", "In-between"), tr("Следующий", "Next original")];
  const load = async () => {
    setError("");
    setLoading(true);
    try {
      const result = await invoke<Triplet>("queue_interpolation_frames", { jobId: job.id, sec });
      setFrames(result);
    } catch (reason) {
      setError(String(reason));
    } finally {
      setLoading(false);
    }
  };
  return <section className="optic-strip" aria-label={tr("Кадры интерполяции", "Interpolation frames")}>
    <div className="field-head">
      <strong>{tr("Интерполяция ×2", "Interpolation ×2")}</strong>
      {frames && selected !== null && <button type="button" className="btn btn-ghost btn-sm" onClick={() => {
        setSelected(null);
        onFrame(null);
      }}>{tr("Вернуть сравнение", "Back to comparison")}</button>}
      {!frames && <button type="button" className="btn btn-secondary btn-sm" disabled={loading} onClick={() => void load()}>
        {loading ? tr("Извлекаем кадры…", "Extracting frames…") : tr("Показать три кадра", "Show three frames")}
      </button>}
    </div>
    {error && <span className="field-hint" role="status">{error}</span>}
    {frames && <div className="optic-filmstrip">
      {frames.map((frame, index) => <button type="button" key={index} data-interpolated={index === 1}
        aria-pressed={selected === index} className="btn btn-secondary" onClick={() => {
          setSelected(index);
          onFrame(frame, titles[index]);
        }}>
        <img src={frame[1]} alt="" loading="lazy" />
        <span><strong>{titles[index]}</strong><small className="num">{previewTimecode(frame[0] / 1000)}</small></span>
      </button>)}
    </div>}
  </section>;
}
