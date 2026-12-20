import type { RifeSettings } from "../types";

export function interpolationEngineName(engine: RifeSettings["engine"]): string {
  if (engine === "vsdrba") return "VS-DRBA";
  return "RIFE";
}

export function selectInterpolation(current: RifeSettings, engine: "off" | RifeSettings["engine"]): RifeSettings {
  if (engine === "off") return { ...current, enabled: false };
  if (engine === "vsdrba") {
    const model = current.model === "v1" ? "4.26.heavy" : current.model;
    return {
      ...current, enabled: true, engine,
      model: ["4.26", "4.26.heavy", "4.22.lite", "4.25.heavy"].includes(model) ? model : "4.26",
    };
  }
  const model = current.model === "4251" ? "4221" : current.model;
  return {
    ...current, enabled: true, engine,
    model: ["426", "4262", "4221"].includes(model) ? model : "426",
  };
}
