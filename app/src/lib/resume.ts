import type {FilePlanView,MediaInfo,RenderSettings} from "../types";
import {effectiveDurationMsLocal} from "./format";

export function resumeLabel(settings:RenderSettings, media:MediaInfo, en:boolean, plan?:Pick<FilePlanView,"resume_status">) {
  const status = plan?.resume_status ?? (media.is_image || media.is_cbz ? "unsupported"
    : !settings.chunked_resume ? "off" : (effectiveDurationMsLocal(settings,media) ?? 0)<120000 ? "short" : "pending");
  return ({
    unsupported:["Не для изображений","Unavailable for images"],
    off:["С начала","From start"],
    short:["С начала, фрагмент короче 2 минут","From start, clip under 2 minutes"],
    zones:["С начала из-за зон RIFE","From start due to RIFE zones"],
    available:["По проверенным сегментам (5 мин)","From verified segments (5 min)"],
    pending:["После проверки сегментов","Subject to checkpoint validation"]
  })[status][en?1:0];
}
