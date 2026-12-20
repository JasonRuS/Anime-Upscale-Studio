import { memo } from "react";
import type { Job } from "../types";
import upscale from "../assets/queue-indicator/render.webp";
import interpolation from "../assets/queue-indicator/interpolation.webp";
import paused from "../assets/queue-indicator/paused.webp";
import done from "../assets/queue-indicator/done.webp";
import failed from "../assets/queue-indicator/failed.webp";

const artwork = { upscale, interpolation, paused, done, failed };
export type QueueIndicatorKind = keyof typeof artwork | "upscale_interpolation";

export function activeIndicator(job: Job, pausedQueue: boolean): QueueIndicatorKind | undefined {
  if (pausedQueue || job.paused) return "paused";
  if (job.progress?.stage === "vsdrba") return "interpolation";
  const processing = job.progress?.processing;
  if (processing) return processing === "encode" ? undefined : processing;

  // Preparation and browser fixtures describe the requested workflow. During
  // actual processing the worker reports the operation for this input/segment.
  const up = job.settings.upscale_enabled;
  const interp = job.settings.rife.enabled && !job.media.is_image;
  if (up && interp) return "upscale_interpolation";
  if (up) return "upscale";
  if (interp) return "interpolation";
  return undefined;
}

export const QueueIndicator = memo(function QueueIndicator({ kind, moving = false, compact = false }: {
  kind: QueueIndicatorKind;
  moving?: boolean;
  compact?: boolean;
}) {
  const parts: (keyof typeof artwork)[] = kind === "upscale_interpolation"
    ? ["upscale", "interpolation"] : [kind];
  return (
    <span className="queue-indicator" data-kind={kind}
      data-moving={moving} data-compact={compact} aria-hidden="true">
      {parts.map((part) => (
        <img key={part} src={artwork[part]} className="queue-indicator-art"
          alt="" width={352} height={276} decoding="async" draggable={false} />
      ))}
    </span>
  );
});
