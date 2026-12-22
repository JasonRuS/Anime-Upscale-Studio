import { useMemo } from "react";
import { useStudioStore } from "../stores/studioStore";
import { computeChainLocal, reduceFraction } from "./format";

import type {FilePlanView,MediaInfo} from "../types";

export function useRenderResult(batch?:{media?:MediaInfo;plan?:FilePlanView;planning:boolean}) {
  const selected = useStudioStore((s) => s.media[s.selectedIdx]);
  const media = batch ? batch.media : selected;
  const render = useStudioStore((s) => s.render);
  const models = useStudioStore((s) => s.models);
  const pending = useStudioStore((s) => s.planning);
  const current = useSelectedRenderPlan();
  const planning = batch ? batch.planning : pending;
  const activePlan = batch ? batch.plan : current;

  const width = media?.video?.width ?? 1920;
  const height = media?.video?.height ?? 1080;
  const cropped = render.crop.enabled && render.crop.w >= 16 && render.crop.h >= 16;
  const scaleLookup = useMemo(
    () => Object.fromEntries(models.filter((m) => m.kind === "upscale").map((m) => [m.id, m.scale])),
    [models],
  );
  const chain = activePlan?.plan.chain ?? computeChainLocal(
    cropped ? Math.min(width, render.crop.w & ~1) : width,
    cropped ? Math.min(height, render.crop.h & ~1) : height,
    render.upscale_enabled ? render.chain : [],
    render.final_size,
    media?.video?.sar,
    render.square_pixels,
    scaleLookup,
  );

  const video = media?.is_image ? undefined : media?.video;
  const ivtc = render.deinterlace === "ivtc";
  const baseNum = (video?.fps_num ?? 0) * (ivtc ? 4 : 1);
  const baseDen = (video?.fps_den ?? 1) * (ivtc ? 5 : 1);
  const skipsRife = activePlan?.plan.rife_skipped_high_fps ??
    (render.rife.enabled && render.rife.skip_high_fps && baseDen > 0 && baseNum / baseDen >= 49.5);
  const [factorNum, factorDen] = reduceFraction(render.rife.factor || 2, render.rife.factor_den || 1);
  const interpolate = render.rife.enabled && !skipsRife;

  return {
    activePlan, chain, width, height, planning, skipsRife,
    fpsNum: activePlan?.plan.out_fps_num ?? baseNum * (interpolate ? factorNum : 1),
    fpsDen: activePlan?.plan.out_fps_den ?? baseDen * (interpolate ? factorDen : 1),
  };
}

export function useSelectedRenderPlan() {
  return useStudioStore((state) => {
    const plan = state.planning ? state.quickPlan : state.plans[state.selectedIdx];
    return plan?.input === state.media[state.selectedIdx]?.path ? plan : undefined;
  });
}
