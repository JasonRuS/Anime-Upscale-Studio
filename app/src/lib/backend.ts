import type { AppSettings } from "../types";

export function selectedTensorRtRuntime(backend: AppSettings["backend"]) {
  if (backend === "tensorrt") return "trt-runtime";
  if (backend === "tensorrt-rtx") return "trtrtx-runtime";
  return null;
}

export function fp8AvailableFor(settings: AppSettings, supported: boolean) {
  return supported && (settings.native_kernels || settings.backend === "cuda") &&
    settings.backend !== "vulkan" && settings.backend !== "directml";
}
