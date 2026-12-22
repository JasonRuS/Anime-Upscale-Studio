import { useStudioStore } from "../stores/studioStore";

export function TelemetryScale({ value, label }: { value: number; label: string }) {
  const reduced = useStudioStore((s) => s.settings.reduced_motion);
  const fraction = Math.min(1, Math.max(0, value / 100));
  return (
    <span className="telemetry-scale" role="meter" aria-label={label} aria-valuemin={0} aria-valuemax={100}
      aria-valuenow={Math.round(fraction * 100)}>
      <span data-motion={reduced} style={{transform: "scaleX(" + fraction + ")"}} />
    </span>
  );
}
