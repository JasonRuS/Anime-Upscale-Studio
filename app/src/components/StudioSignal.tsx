import { StudioIcon } from "./StudioIcon";
import { useStudioStore } from "../stores/studioStore";

export function StudioSignal({ name }: { name: "phone" | "queue" | "render" }) {
  const reduced = useStudioStore(s => s.settings.reduced_motion);
  return (
    <div className="studio-signal" data-signal={name} data-motion={reduced} aria-hidden="true">
      <div>
        <svg viewBox="0 0 80 80" fill="none" width="100%" height="100%">
          <circle cx="40" cy="40" r="28" stroke="#f5d9b0" strokeOpacity=".54" />
          <circle cx="40" cy="40" r="34" stroke="#ff4f6b" strokeWidth="1.6" />
        </svg>
      </div>
      <StudioIcon name={name} />
    </div>
  );
}
