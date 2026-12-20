import type { AppSettings } from "../types";

export function selectedTensorRtRuntime(backend: AppSettings["backend"]) {
  if (backend === "tensorrt") return "trt-runtime";
  if (backend === "tensorrt-rtx") return "trtrtx-runtime";
  return null;
}
