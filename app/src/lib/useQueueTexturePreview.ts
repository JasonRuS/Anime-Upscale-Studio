import { useEffect, useState } from "react";
import type { RefObject } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  nativePreviewIsCovered,
  nativePreviewOverlaySelector,
  onNativePreviewCoverChange,
} from "./nativePreviewCover";

type SurfaceRect = { x: number; y: number; width: number; height: number };
type SurfaceStatus = { state: "active" | "waiting" | "hidden" | "unavailable" };
let surfaceRequests: Promise<unknown> = Promise.resolve();

// Keep detach and attach ordered across a job change or a page transition.
function requestSurface(jobId: string, rect: SurfaceRect | null) {
  const request = surfaceRequests.then(() => invoke<SurfaceStatus>("texture_preview_surface", { jobId, rect }));
  surfaceRequests = request.catch(() => undefined);
  return request;
}

function isOverlayNode(node: Node) {
  return node instanceof Element &&
    (node.matches(nativePreviewOverlaySelector) || node.querySelector(nativePreviewOverlaySelector) !== null);
}

function getRect(host: HTMLDivElement | null): SurfaceRect | null {
  const bounds = host?.getBoundingClientRect();
  const topbar = document.querySelector(".topbar")?.getBoundingClientRect().bottom ?? 0;
  if (!bounds || bounds.width < 64 || bounds.height < 48 || bounds.left < 0 ||
      bounds.top < topbar || bounds.right > innerWidth || bounds.bottom > innerHeight || document.hidden) {
    return null;
  }
  const ratio = devicePixelRatio || 1;
  return {
    x: Math.ceil(bounds.left * ratio),
    y: Math.ceil(bounds.top * ratio),
    width: Math.floor(bounds.right * ratio) - Math.ceil(bounds.left * ratio),
    height: Math.floor(bounds.bottom * ratio) - Math.ceil(bounds.top * ratio),
  };
}

export function useQueueTexturePreview(jobId: string | undefined, enabled: boolean, host: RefObject<HTMLDivElement | null>) {
  const [usingTexture, setUsingTexture] = useState(false);
  const [covered, setCovered] = useState(false);

  useEffect(() => {
    setUsingTexture(false);
    setCovered(false);
    if (!jobId) return;
    const id = jobId;
    let active = true;
    let requested = false;
    let checking = false;

    function hide() {
      setUsingTexture(false);
      if (!requested) return surfaceRequests.then(() => undefined);
      requested = false;
      return requestSurface(id, null).then(() => undefined, () => undefined);
    }

    function update() {
      if (!active) return;
      const blocking = nativePreviewIsCovered();
      setCovered(blocking);
      if (blocking || !enabled) return hide();
      const rect = getRect(host.current);
      if (!rect) return hide();
      if (checking) return;
      checking = true;
      requested = true;
      void requestSurface(id, rect).then(
        (result) => {
          if (active && requested && !nativePreviewIsCovered()) setUsingTexture(result.state === "active");
        },
        () => { if (active) setUsingTexture(false); },
      ).finally(() => { checking = false; });
    }

    const unsubscribe = onNativePreviewCoverChange(update);
    const observer = new MutationObserver((changes) => {
      if (changes.some((change) => change.attributeName === "aria-modal" ||
          change.target instanceof HTMLDialogElement ||
          [...change.addedNodes, ...change.removedNodes].some(isOverlayNode))) {
        void update();
      }
    });
    observer.observe(document.body, {
      subtree: true, childList: true, attributes: true, attributeFilter: ["open", "aria-modal"],
    });
    const refresh = () => { void update(); };
    const timer = window.setInterval(refresh, 150);
    document.addEventListener("visibilitychange", refresh);
    window.addEventListener("resize", refresh);
    refresh();
    return () => {
      active = false;
      unsubscribe();
      observer.disconnect();
      clearInterval(timer);
      document.removeEventListener("visibilitychange", refresh);
      window.removeEventListener("resize", refresh);
      if (requested) void requestSurface(id, null).catch(() => undefined);
    };
  }, [jobId, enabled, host]);

  return { usingTexture, covered };
}
