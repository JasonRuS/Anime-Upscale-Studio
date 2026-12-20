import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { useI18n } from "../i18n";
import { formatBytes } from "../lib/format";
import { isTauriEnv } from "../stores/studioStore";
import type { Job } from "../types";

type TestedJob = { id: string; signature: string };
type ResultRow = {
  jobs: TestedJob[];
  file_name: string;
  summary: string;
  checked: string[];
  backend: string | null;
  suggestion: string | null;
  vram_peak: number | null;
  error: string | null;
};
type Progress = { current: number; total: number; file_name: string; backend: string };

export function QueueProbePanel({ jobs, running }: { jobs: Job[]; running: boolean }) {
  const { isEn, tr } = useI18n();
  const [results, setResults] = useState<ResultRow[]>();
  const [progress, setProgress] = useState<Progress>();
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState("");
  const [applying, setApplying] = useState<string>();
  const count = jobs.filter((job) => job.status === "queued" && !job.comparison && !job.preview_clip).length;

  useEffect(() => {
    if (!isTauriEnv()) return;
    let active = true;
    let unsubscribe: (() => void) | undefined;
    void listen<Progress>("queue-probe-progress", ({ payload }) => {
      if (active) setProgress(payload);
    }).then((fn) => { if (active) unsubscribe = fn; else fn(); }).catch(() => {});
    return () => { active = false; unsubscribe?.(); };
  }, []);

  const start = async () => {
    setBusy(true);
    setResults(undefined);
    setProgress(undefined);
    setMessage("");
    try {
      setResults(await invoke<ResultRow[]>("probe_render_queue"));
    } catch (error) {
      setMessage(String(error));
    } finally {
      setBusy(false);
    }
  };
  const apply = async (result: ResultRow) => {
    if (!result.suggestion) return;
    setApplying(result.jobs[0]?.id);
    setMessage("");
    try {
      const applied = await invoke<number>("apply_queue_probe_backend", { jobs: result.jobs, backend: result.suggestion });
      setResults((current) => current?.map((row) => row === result ? { ...row, suggestion: null } : row));
      setMessage(applied
        ? tr(`Бэкенд применён к заданиям: ${applied}`, `Backend applied to jobs: ${applied}`)
        : tr("Очередь уже изменилась. Запустите проверку снова.", "The queue changed. Run the check again."));
    } catch (error) {
      setMessage(String(error));
    } finally {
      setApplying(undefined);
    }
  };
  if ((!count && !results && !busy) || !isTauriEnv()) return null;
  return (
    <section className="panel queue-probe" aria-labelledby="queue-probe-title">
      <div className="panel-head">
        <div>
          <h2 className="panel-title" id="queue-probe-title">{tr("Проверка очереди", "Queue check")}</h2>
          <p className="panel-sub">{tr("Короткая проба для каждой связки исходника, настроек и моделей.", "One short sample for each group of sources, settings, and models.")}</p>
        </div>
        <button type="button" className="btn btn-secondary btn-sm" disabled={!busy && (!count || running)}
          onClick={() => busy ? void invoke("cancel_gpu_benchmark").catch(() => {}) : void start()}>
          {busy ? tr("Остановить", "Stop") : tr("Проверить GPU", "Check GPU")}
        </button>
      </div>
      {(busy || results || message) && <div className="panel-body" aria-live="polite">
        {busy && <p className="field-hint">{progress
          ? `${progress.current}/${progress.total} · ${progress.file_name} · ${progress.backend}`
          : tr("Подготовка пробных роликов…", "Preparing sample clips…")}</p>}
        {message && <p className="notice notice-gold">{message}</p>}
        {results?.map((row) => (
          <div className="queue-probe-row" key={row.jobs[0]?.id}>
            <div>
              <strong>{row.file_name}{row.jobs.length > 1 ? ` + ${row.jobs.length - 1}` : ""}</strong>
              <p className="field-hint">{row.summary}</p>
              {row.checked.length > 1 && <p className="field-hint">{row.checked.join(" → ")}</p>}
              {row.error && <p className="field-hint">{row.error}</p>}
            </div>
            <div className="seg-row">
              {row.backend && <span className="tag tag-gold">{row.backend}
                {row.vram_peak != null && ` · ${formatBytes(row.vram_peak, isEn)}`}
              </span>}
              {row.suggestion && <button className="btn btn-secondary btn-sm" type="button"
                disabled={Boolean(applying) || running} onClick={() => void apply(row)}>
                {tr("Применить к группе", "Apply to group")}
              </button>}
            </div>
          </div>
        ))}
      </div>}
    </section>
  );
}
