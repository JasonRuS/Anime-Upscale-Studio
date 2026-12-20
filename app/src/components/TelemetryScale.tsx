import { useEffect, useRef } from "react";
import Ola from "ola";
import { useStudioStore } from "../stores/studioStore";

export function TelemetryScale({ value, label }: { value: number; label: string }) {
  const el = useRef<HTMLSpanElement>(null);
  const smooth = useRef<ReturnType<typeof Ola<{ fraction: number }>> | null>(null);
  const reduced = useStudioStore((s) => s.settings.reduced_motion);
  const fraction = Math.min(1, Math.max(0, value / 100));
  useEffect(() => {
    const node = el.current;
    if (!node) return;
    if (!smooth.current || reduced === "on" || (reduced === "system" && matchMedia("(prefers-reduced-motion: reduce)").matches)) {
      smooth.current = Ola({ fraction }, 320);
      node.style.transform = `scaleX(${fraction})`;
      return;
    }
    const wave = smooth.current;
    wave.set({ fraction });
    const start = performance.now();
    let pending = 0;
    const draw = (t: number) => {
      node.style.transform = `scaleX(${wave.fraction})`;
      if (t - start < 340) pending = requestAnimationFrame(draw);
    };
    pending = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(pending);
  }, [fraction, reduced]);
  return (
    <span className="telemetry-scale" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100}
      aria-valuenow={Math.round(fraction * 100)}>
      <span ref={el} />
    </span>
  );
}
