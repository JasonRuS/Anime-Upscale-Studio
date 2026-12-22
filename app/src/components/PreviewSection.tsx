import { useEffectEvent } from "react";
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open, save } from "@tauri-apps/plugin-dialog";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { formatBytes, formatDurationMs, middleEllipsis } from "../lib/format";
import { initialPreviewPosition, loadFilmstrip, previewTimecode, savePreviewPosition } from "../lib/previewMedia";
import { WizardDisclosure } from "./WizardDisclosure";
import { MotionTimeline } from "./MotionTimeline";
import { PreviewFilmstrip } from "./PreviewFilmstrip";
import { ModelComparison } from "./ModelComparison";
import { CornerCrop, OpticArt, usePreviewTint } from "./Optics";
import type {
  ExternalCompareResult,
  FilmstripThumb,
  LiveWallpaperResult,
  MediaInfo,
  PreviewFrame,
  QuadPreviewResult,
  WallpaperHuntResult,
} from "../types";

function loadHtmlImage(src: string): Promise<HTMLImageElement> {
  return new Promise((resolve, reject) => {
    const img = new Image();
    img.onload = () => resolve(img);
    img.onerror = () => reject(new Error("Image load failed"));
    img.src = src;
  });
}

const ZOOM_PRESETS = [1, 2, 4, 6] as const;

function resTier(w: number, h: number): string {
  if (h >= 4320 || w >= 7680) return "8K UHD";
  if (h >= 2160 || w >= 3840) return "4K UHD";
  if (h >= 1440 || w >= 2560) return "QHD";
  if (h >= 1080 || w >= 1920) return "FHD";
  if (h >= 720 || w >= 1280) return "HD";
  if (h > 0 && w > 0) return "SD";
  return "";
}

function formatResBadge(w: number, h: number): string {
  if (w <= 0 || h <= 0) return "";
  const tier = resTier(w, h);
  return tier ? `${w}×${h} (${tier})` : `${w}×${h}`;
}

function clamp(v: number, lo: number, hi: number): number {
  return Math.min(hi, Math.max(lo, v));
}

function makeBrowserDemoFrame(
  media: MediaInfo,
  ptsMs: number,
  upscaleEnabled: boolean,
  en: boolean,
): PreviewFrame {
  const sw = media.video?.width || 1920;
  const sh = media.video?.height || 1080;
  const ow = upscaleEnabled ? sw * 2 : sw;
  const oh = upscaleEnabled ? sh * 2 : sh;

  const srcText = en ? "Source 1080p frame (soft)" : "Исходный кадр 1080p (сглаженный)";
  const outText = upscaleEnabled
    ? en
      ? "AnimeJaNai V3.1 crisp 4K line art"
      : "AnimeJaNai V3.1 чёткий контур 4K"
    : en
      ? "Native 1× frame (RIFE / Temporal Fix)"
      : "Исходный масштаб 1× (RIFE / Temporal Fix)";

  const srcSvg = `<svg xmlns="http://www.w3.org/2000/svg" width="${sw}" height="${sh}" viewBox="0 0 960 540">
    <defs>
      <linearGradient id="bg" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color="#171625"/>
        <stop offset="100%" stop-color="#2a1a2e"/>
      </linearGradient>
      <filter id="soft"><feGaussianBlur stdDeviation="2.4"/></filter>
    </defs>
    <rect width="960" height="540" fill="url(#bg)"/>
    <g filter="url(#soft)">
      <circle cx="480" cy="255" r="138" fill="none" stroke="#f4e6b2" stroke-width="6"/>
      <path d="M320 390 L480 125 L640 390 Z" fill="none" stroke="#ff3b5c" stroke-width="7"/>
      <text x="480" y="470" text-anchor="middle" fill="#dcd8e8" font-family="sans-serif" font-size="28">${srcText}</text>
    </g>
  </svg>`;

  const outSvg = `<svg xmlns="http://www.w3.org/2000/svg" width="${ow}" height="${oh}" viewBox="0 0 960 540">
    <defs>
      <linearGradient id="bg2" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color="#171625"/>
        <stop offset="100%" stop-color="#2a1a2e"/>
      </linearGradient>
    </defs>
    <rect width="960" height="540" fill="url(#bg2)"/>
    <circle cx="480" cy="255" r="138" fill="none" stroke="#fff0c9" stroke-width="4.5"/>
    <path d="M320 390 L480 125 L640 390 Z" fill="none" stroke="#ff244a" stroke-width="5"/>
    <text x="480" y="470" text-anchor="middle" fill="#ffffff" font-family="sans-serif" font-size="28" font-weight="700">${outText}</text>
  </svg>`;

  return {
    id: 1,
    pts_ms: ptsMs,
    source: `data:image/svg+xml;utf8,${encodeURIComponent(srcSvg)}`,
    output: `data:image/svg+xml;utf8,${encodeURIComponent(outSvg)}`,
    src_width: sw,
    src_height: sh,
    out_width: ow,
    out_height: oh,
  };
}

async function buildDiffHeatmapDataUrl(srcUrl: string, outUrl: string): Promise<string> {
  const [imgA, imgB] = await Promise.all([loadHtmlImage(srcUrl), loadHtmlImage(outUrl)]);
  const w = Math.min(960, Math.max(64, imgB.naturalWidth || imgB.width || 640));
  const h = Math.min(540, Math.max(64, Math.round((w * (imgB.naturalHeight || imgB.height || 360)) / Math.max(1, imgB.naturalWidth || imgB.width || 640))));
  const cA = document.createElement("canvas");
  const cB = document.createElement("canvas");
  cA.width = w;
  cA.height = h;
  cB.width = w;
  cB.height = h;
  const xA = cA.getContext("2d");
  const xB = cB.getContext("2d");
  if (!xA || !xB) throw new Error("Canvas 2D unavailable");
  xA.drawImage(imgA, 0, 0, w, h);
  xB.drawImage(imgB, 0, 0, w, h);
  const dA = xA.getImageData(0, 0, w, h);
  const dB = xB.getImageData(0, 0, w, h);
  const out = xB.createImageData(w, h);
  for (let i = 0; i < dA.data.length; i += 4) {
    const diff =
      (Math.abs(dA.data[i] - dB.data[i]) +
        Math.abs(dA.data[i + 1] - dB.data[i + 1]) +
        Math.abs(dA.data[i + 2] - dB.data[i + 2])) /
      3;
    const amp = Math.min(1, (diff * 4.5) / 255);
    out.data[i] = Math.round(18 + amp * 237);
    out.data[i + 1] = Math.round(16 + Math.sin(amp * Math.PI) * 185);
    out.data[i + 2] = Math.round(34 + (1 - amp) * 70);
    out.data[i + 3] = 255;
  }
  xB.putImageData(out, 0, 0);
  return cB.toDataURL("image/png");
}

interface ViewportProps {
  frame: PreviewFrame | null;
  sourceStill?: string | null;
  sourceTimecode?: string;
  sourceRatio?: number;
  diffUrl?: string | null;
  loading: boolean;
  srcLabel: string;
  outLabel: string;
  viewMode: "split" | "before" | "after" | "diff" | "quad" | "ext_compare";
  splitPct: number;
  setSplitPct: React.Dispatch<React.SetStateAction<number>>;
  zoom: number;
  setZoom: React.Dispatch<React.SetStateAction<number>>;
  pan: { x: number; y: number };
  setPan: React.Dispatch<React.SetStateAction<{ x: number; y: number }>>;
  crispSource: boolean;
  loupeEnabled?: boolean;
  cropDrawMode?: boolean;
  onCropCommit?: (rect: { x: number; y: number; w: number; h: number }) => void;
  isFullscreen: boolean;
  onToggleFullscreen: () => void;
}

function PreviewViewport({
  frame,
  sourceStill,
  sourceTimecode,
  sourceRatio = 16 / 9,
  diffUrl,
  loading,
  srcLabel,
  outLabel,
  viewMode,
  splitPct,
  setSplitPct,
  zoom,
  setZoom,
  pan,
  setPan,
  crispSource,
  loupeEnabled = false,
  cropDrawMode = false,
  onCropCommit,
  isFullscreen,
  onToggleFullscreen,
}: ViewportProps) {
  const { tr } = useI18n();
  const stageRef = useRef<HTMLDivElement | null>(null);
  const { sample: sampleFrameTint } = usePreviewTint(stageRef);
  const dragModeRef = useRef<"none" | "curtain" | "pan" | "crop">("none");
  const dragStartRef = useRef<{ x: number; y: number; panX: number; panY: number }>({
    x: 0,
    y: 0,
    panX: 0,
    panY: 0,
  });
  const [draggingKind, setDraggingKind] = useState<"none" | "curtain" | "pan" | "crop">("none");
  const [hoverPos, setHoverPos] = useState<{ cx: number; cy: number; width: number; height: number } | null>(null);
  const [cropDraft, setCropDraft] = useState<{ x0: number; y0: number; x1: number; y1: number } | null>(null);
  const [committedCrop, setCommittedCrop] = useState<typeof cropDraft>(null);
  const [iris, setIris] = useState(isFullscreen);

  const imageBounds = (width: number, height: number, iw: number, ih: number) => {
    const scale = Math.min(width / Math.max(1, iw), height / Math.max(1, ih));
    const w = Math.max(1, iw * scale * zoom);
    const h = Math.max(1, ih * scale * zoom);
    return { x: (width - w) / 2 + pan.x, y: (height - h) / 2 + pan.y, w, h };
  };
  const cropPoint = (rect: DOMRect, x: number, y: number) => {
    const bounds = imageBounds(rect.width, rect.height, frame?.src_width ?? 16, frame?.src_height ?? 9);
    return { x: clamp((x - rect.left - bounds.x) / bounds.w, 0, 1),
      y: clamp((y - rect.top - bounds.y) / bounds.h, 0, 1) };
  };

  const clampPan = useCallback(
    (nx: number, ny: number, z: number) => {
      if (z <= 1.01 || !stageRef.current) return { x: 0, y: 0 };
      const rect = stageRef.current.getBoundingClientRect();
      const maxX = ((z - 1) * rect.width) / 2;
      const maxY = ((z - 1) * rect.height) / 2;
      return {
        x: clamp(nx, -maxX, maxX),
        y: clamp(ny, -maxY, maxY),
      };
    },
    [],
  );

  const updateCurtainFromClientX = useCallback(
    (clientX: number) => {
      const el = stageRef.current;
      if (!el) return;
      const rect = el.getBoundingClientRect();
      if (rect.width <= 0) return;
      const pct = ((clientX - rect.left) / rect.width) * 100;
      setSplitPct(clamp(pct, 0, 100));
    },
    [setSplitPct],
  );

  const handleStagePointerDown = (e: React.PointerEvent<HTMLDivElement>) => {
    if (!frame || loading || e.button !== 0) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest(".no-stage-drag")) return;

    const el = stageRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();

    if (cropDrawMode && rect.width > 0 && rect.height > 0) {
      dragModeRef.current = "crop";
      setDraggingKind("crop");
      const point = cropPoint(rect, e.clientX, e.clientY);
      setCommittedCrop(null);
      setCropDraft({ x0: point.x, y0: point.y, x1: point.x, y1: point.y });
      el.setPointerCapture(e.pointerId);
      return;
    }

    const canSplit = viewMode === "split" && Boolean(frame.source);
    const curtainX = rect.left + (splitPct / 100) * rect.width;
    const nearCurtain = canSplit && Math.abs(e.clientX - curtainX) <= 24;

    if (canSplit && (zoom <= 1.01 || nearCurtain || target?.closest(".preview-divider"))) {
      dragModeRef.current = "curtain";
      setDraggingKind("curtain");
      el.setPointerCapture(e.pointerId);
      updateCurtainFromClientX(e.clientX);
    } else if (zoom > 1.01) {
      dragModeRef.current = "pan";
      setDraggingKind("pan");
      dragStartRef.current = {
        x: e.clientX,
        y: e.clientY,
        panX: pan.x,
        panY: pan.y,
      };
      el.setPointerCapture(e.pointerId);
    }
  };

  const handleStagePointerMove = (e: React.PointerEvent<HTMLDivElement>) => {
    const el = stageRef.current;
    if (el) {
      const rect = el.getBoundingClientRect();
      if (rect.width > 0 && rect.height > 0) {
        if (loupeEnabled) {
          setHoverPos({ cx: e.clientX - rect.left, cy: e.clientY - rect.top, width: rect.width, height: rect.height });
        }
        if (dragModeRef.current === "crop") {
          const point = cropPoint(rect, e.clientX, e.clientY);
          setCropDraft((prev) => (prev ? { ...prev, x1: point.x, y1: point.y } : null));
          return;
        }
      }
    }
    if (dragModeRef.current === "curtain") {
      updateCurtainFromClientX(e.clientX);
    } else if (dragModeRef.current === "pan") {
      const dx = e.clientX - dragStartRef.current.x;
      const dy = e.clientY - dragStartRef.current.y;
      setPan(clampPan(dragStartRef.current.panX + dx, dragStartRef.current.panY + dy, zoom));
    }
  };

  const stopDrag = (e: React.PointerEvent<HTMLDivElement>) => {
    if (dragModeRef.current === "crop" && cropDraft && frame && onCropCommit) {
      const sw = frame.src_width || 1920;
      const sh = frame.src_height || 1080;
      const xMin = Math.min(cropDraft.x0, cropDraft.x1);
      const xMax = Math.max(cropDraft.x0, cropDraft.x1);
      const yMin = Math.min(cropDraft.y0, cropDraft.y1);
      const yMax = Math.max(cropDraft.y0, cropDraft.y1);
      const cw = Math.max(32, Math.round((xMax - xMin) * sw) & ~1);
      const ch = Math.max(32, Math.round((yMax - yMin) * sh) & ~1);
      const cx = Math.min(sw - cw, Math.max(0, Math.round(xMin * sw) & ~1));
      const cy = Math.min(sh - ch, Math.max(0, Math.round(yMin * sh) & ~1));
      if (e.type !== "pointercancel" && xMax - xMin > 0.03 && yMax - yMin > 0.03) {
        setCommittedCrop({ x0: cx / sw, y0: cy / sh, x1: (cx + cw) / sw, y1: (cy + ch) / sh });
        onCropCommit({ x: cx, y: cy, w: cw, h: ch });
      }
      setCropDraft(null);
    }
    if (dragModeRef.current !== "none") {
      dragModeRef.current = "none";
      setDraggingKind("none");
      try {
        stageRef.current?.releasePointerCapture(e.pointerId);
      } catch {
        /* ignore */
      }
    }
  };

  const handleWheel = (e: React.WheelEvent<HTMLDivElement>) => {
    if (!frame) return;
    if (!isFullscreen && !e.ctrlKey && !e.altKey && zoom <= 1.01) {
      return;
    }
    e.preventDefault();
    const factor = e.deltaY < 0 ? 1.25 : 1 / 1.25;
    const nextZoom = clamp(Math.round(zoom * factor * 100) / 100, 1, 8);
    setZoom(nextZoom);
    setPan((prev) => clampPan(prev.x, prev.y, nextZoom));
  };

  const handleKeyDown = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (!frame) return;
    if (e.key === "ArrowLeft" && viewMode === "split") {
      e.preventDefault();
      setSplitPct((p) => clamp(p - (e.shiftKey ? 10 : 2), 0, 100));
    } else if (e.key === "ArrowRight" && viewMode === "split") {
      e.preventDefault();
      setSplitPct((p) => clamp(p + (e.shiftKey ? 10 : 2), 0, 100));
    } else if (e.key === "+" || e.key === "=") {
      e.preventDefault();
      const nz = clamp(zoom + 1, 1, 8);
      setZoom(nz);
      setPan((prev) => clampPan(prev.x, prev.y, nz));
    } else if (e.key === "-") {
      e.preventDefault();
      const nz = clamp(zoom - 1, 1, 8);
      setZoom(nz);
      setPan((prev) => clampPan(prev.x, prev.y, nz));
    } else if (e.key === "0") {
      e.preventDefault();
      setZoom(1);
      setPan({ x: 0, y: 0 });
    } else if (e.key === "f" || e.key === "F") {
      e.preventDefault();
      onToggleFullscreen();
    }
  };

  const imgTransform =
    zoom > 1.01 || pan.x !== 0 || pan.y !== 0
      ? `translate3d(${pan.x}px, ${pan.y}px, 0) scale(${zoom})`
      : undefined;

  const stageCursor = !frame
    ? "default"
    : cropDrawMode
      ? "crosshair"
      : draggingKind === "curtain"
        ? "ew-resize"
        : draggingKind === "pan"
          ? "grabbing"
          : zoom > 1.01
            ? "grab"
            : viewMode === "split" && frame.source
              ? "ew-resize"
              : "default";

  const crop = cropDraft ?? committedCrop;
  const sourceBounds = frame && stageRef.current ? imageBounds(stageRef.current.clientWidth, stageRef.current.clientHeight,
    frame.src_width || 16, frame.src_height || 9) : null;
  const spot = hoverPos && sourceBounds ? {
    x: (hoverPos.cx - sourceBounds.x) / sourceBounds.w,
    y: (hoverPos.cy - sourceBounds.y) / sourceBounds.h,
  } : null;
  const showLoupe = loupeEnabled && !cropDrawMode && frame?.source && hoverPos && sourceBounds &&
    spot && spot.x >= 0 && spot.x <= 1 && spot.y >= 0 && spot.y <= 1;
  const pictureWidth = viewMode === "before" ? frame?.src_width : frame?.out_width;
  const pictureHeight = viewMode === "before" ? frame?.src_height : frame?.out_height;
  const ratio = pictureWidth && pictureHeight ? pictureWidth / pictureHeight : sourceRatio;
  const timecode = frame ? previewTimecode(frame.pts_ms / 1000) : sourceTimecode;

  return (
    <div className="preview-composition" data-fullscreen={isFullscreen}>
    <div
      ref={stageRef}
      className={isFullscreen ? "preview-stage preview-stage-fs optic-preview" : "preview-stage optic-preview"}
      style={{ cursor: stageCursor, ...(isFullscreen ? {} : {
        aspectRatio: ratio, maxWidth: `calc(clamp(200px, 100dvh - 350px, 760px) * ${ratio})`,
      }) }}
      aria-busy={loading}
      data-dragging={draggingKind === "curtain"}
      tabIndex={frame ? 0 : -1}
      aria-label={tr("Область покадрового сравнения До и После", "Before and After frame comparison")}
      onPointerDown={handleStagePointerDown}
      onPointerMove={handleStagePointerMove}
      onPointerLeave={() => setHoverPos(null)}
      onPointerUp={stopDrag}
      onPointerCancel={stopDrag}
      onWheel={handleWheel}
      onKeyDown={handleKeyDown}
    >
      {!frame && sourceStill && (
        <>
          <div className="preview-layer-wrap"><img className="preview-layer" src={sourceStill}
            onLoad={(event) => sampleFrameTint(event, sourceTimecode ?? "source")}
            alt={tr("Кадр исходника", "Source frame")} draggable={false} /></div>
        </>
      )}
      {!frame && !sourceStill && !loading && (
        <div style={{ padding: "var(--space-md)", textAlign: "center" }}>
          <div className="field-hint">
            {tr(
              "Нажмите «Сравнить кадр», затем потяните шторку, чтобы увидеть разницу.",
              "Click Compare frame, then drag the divider to see the difference.",
            )}
          </div>
        </div>
      )}
      {!frame && !sourceStill && loading && <div className="preview-wait" role="status">
        <span aria-hidden="true" />{tr("Подготавливаем кадр", "Preparing frame")}
      </div>}
      {loading && <div className="preview-busy-line" aria-hidden="true" />}

      {frame && (
        <>
          {viewMode === "diff" && diffUrl ? (
            <div className="preview-layer-wrap">
              <img
                className="preview-layer"
                src={diffUrl}
                alt={tr("Карта разницы контуров", "Difference heatmap")}
                draggable={false}
                style={imgTransform ? { transform: imgTransform } : undefined}
              />
            </div>
          ) : (
            viewMode !== "before" && (
              <div className="preview-layer-wrap">
                <img
                  className="preview-layer"
                  src={frame.output}
                  onLoad={(event) => sampleFrameTint(event, `output:${frame.id}:${frame.pts_ms}`)}
                  alt={tr("Кадр после нейросетевого апскейла", "Frame after neural upscaling")}
                  draggable={false}
                  style={imgTransform ? { transform: imgTransform } : undefined}
                />
              </div>
            )
          )}

          {frame.source && viewMode !== "after" && viewMode !== "diff" && (
            <div
              className="preview-layer-wrap"
              style={
                viewMode === "split"
                  ? { clipPath: `inset(0 ${100 - splitPct}% 0 0)` }
                  : undefined
              }
            >
              <img
                className={
                  crispSource && zoom >= 1.5
                    ? "preview-layer preview-layer-pixelated"
                    : "preview-layer"
                }
                src={frame.source}
                alt={tr("Исходный кадр до обработки", "Original source frame")}
                draggable={false}
                style={imgTransform ? { transform: imgTransform } : undefined}
              />
            </div>
          )}

          {viewMode === "split" && frame.source && (
            <div
              className="preview-divider"
              style={{ transform: `translate3d(${splitPct}cqw, 0, 0)` }}
              aria-hidden="true"
            >
              <div className="preview-divider-line" />
              <div className="preview-handle">
                <svg width="16" height="16" viewBox="0 0 16 16" fill="none">
                  <path
                    d="M5.5 4.5L2.2 8l3.3 3.5M10.5 4.5L13.8 8l-3.3 3.5"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </svg>
              </div>
            </div>
          )}


          {crop && sourceBounds && (
            <div className="optic-crop-layer" onAnimationEnd={() => { if (!cropDraft) setCommittedCrop(null); }}>
              <CornerCrop committed={!cropDraft}
                style={{ left: sourceBounds.x + Math.min(crop.x0, crop.x1) * sourceBounds.w,
                  top: sourceBounds.y + Math.min(crop.y0, crop.y1) * sourceBounds.h,
                  width: Math.abs(crop.x1 - crop.x0) * sourceBounds.w,
                  height: Math.abs(crop.y1 - crop.y0) * sourceBounds.h }}
                label={`${Math.round(Math.abs(crop.x1 - crop.x0) * frame.src_width) & ~1} × ${Math.round(Math.abs(crop.y1 - crop.y0) * frame.src_height) & ~1}`} />
            </div>
          )}
          {showLoupe && hoverPos && spot && frame.source && (
            <div className="optic-loupe" style={{
              left: clamp(hoverPos.cx, 72, Math.max(72, hoverPos.width - 72)),
              top: clamp(hoverPos.cy, 72, Math.max(72, hoverPos.height - 72)),
            }} aria-hidden="true">
              {[frame.source, frame.output].map((src, index) => {
                const w = index === 0 ? frame.src_width : frame.out_width;
                const h = index === 0 ? frame.src_height : frame.out_height;
                const bounds = imageBounds(hoverPos.width, hoverPos.height, w || 16, h || 9);
                return <div className="optic-loupe-half" key={index}><img src={src} alt="" draggable={false}
                  style={{ width: bounds.w * 2, height: bounds.h * 2,
                    translate: `${-spot.x * bounds.w * 2}px ${-spot.y * bounds.h * 2}px`,
                    imageRendering: index === 0 && crispSource ? "pixelated" : undefined }} /></div>;
              })}
              <span className="num">×2</span>
            </div>
          )}
          {iris && <div className="optic-iris" onAnimationEnd={() => setIris(false)}><OpticArt name="iris" /></div>}

          <div className="preview-stage-actions no-stage-drag">
            {zoom > 1.01 && (
              <button
                type="button"
                className="preview-float-btn num"
                onClick={() => {
                  setZoom(1);
                  setPan({ x: 0, y: 0 });
                }}
                title={tr("Сбросить приближение", "Reset zoom")}
              >
                ×{Math.round(zoom * 10) / 10} · {tr("Сброс", "Reset")}
              </button>
            )}
            <button
              type="button"
              className="preview-float-btn"
              onClick={onToggleFullscreen}
              title={
                isFullscreen
                  ? tr("Выйти из полного экрана (Esc)", "Exit fullscreen (Esc)")
                  : tr("Развернуть на весь экран (F)", "Enter fullscreen (F)")
              }
            >
              {isFullscreen ? <MinimizeIcon /> : <ExpandIcon />}
              <span>{isFullscreen ? tr("Свернуть", "Exit") : tr("Полный экран", "Fullscreen")}</span>
            </button>
          </div>
        </>
      )}
    </div>
    {(frame || sourceStill) && <div className="preview-caption">
      <span>{(!frame || (frame.source && viewMode !== "after" && viewMode !== "diff"))
        ? frame ? srcLabel : tr("Исходник", "Source") : ""}</span>
      <span className="num">{timecode}</span>
      <span>{frame && viewMode !== "before" && (viewMode === "diff" ? tr("Карта разницы", "Difference map") : outLabel)}</span>
    </div>}
    </div>
  );
}

function ExpandIcon() {
  return (
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

function MinimizeIcon() {
  return (
    <svg width="14" height="14" viewBox="0 0 16 16" fill="none" aria-hidden="true">
      <path
        d="M6 2.5V6H2.5M10 2.5V6h3.5M13.5 10H10v3.5M2.5 10H6v3.5"
        stroke="currentColor"
        strokeWidth="1.5"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
    </svg>
  );
}

export function PreviewSection({ active }: { active: boolean }) {
  const { isEn, tr } = useI18n();
  const media = useStudioStore((s) => s.media);
  const selectedIdx = useStudioStore((s) => s.selectedIdx);
  const models = useStudioStore((s) => s.models);
  const render = useStudioStore((s) => s.render);
  const settings = useStudioStore((s) => s.settings);
  const queueRunning = useStudioStore((s) => s.queue.running);
  const enqueueCustom = useStudioStore((s) => s.enqueueCustom);
  const updateRender = useStudioStore((s) => s.updateRender);

  const activeMedia = media[selectedIdx] ?? null;
  const durationSec =
    activeMedia?.duration_ms && !activeMedia.is_image
      ? Math.max(0.1, activeMedia.duration_ms / 1000)
      : 0;

  const [sec, setPreviewSec] = useState(() => initialPreviewPosition(activeMedia));
  const [splitPct, setSplitPct] = useState(50);
  const [viewMode, setViewMode] = useState<"split" | "after" | "before" | "diff" | "quad" | "ext_compare">("split");
  const [extPaths, setExtPaths] = useState<string[]>([]);
  const [extSec, setExtSec] = useState(12);
  const [extBusy, setExtBusy] = useState(false);
  const [extResult, setExtResult] = useState<ExternalCompareResult | null>(null);
  const [blindMode, setBlindMode] = useState(false);
  const [blindOrder, setBlindOrder] = useState<number[]>([0, 1, 2, 3]);
  const [blindWinnerIdx, setBlindWinnerIdx] = useState<number | null>(null);
  const [zoom, setZoom] = useState(1);
  const [pan, setPan] = useState({ x: 0, y: 0 });
  const [crispSource, setCrispSource] = useState(true);
  const [loupeEnabled, setLoupeEnabled] = useState(false);
  const [cropDrawMode, setCropDrawMode] = useState(false);
  const [fullscreen, setFullscreen] = useState(false);
  const [diffUrl, setDiffUrl] = useState<string | null>(null);
  const [quadRes, setQuadRes] = useState<QuadPreviewResult | null>(null);
  const [quadBusy, setQuadBusy] = useState(false);
  const [wallpaperBusy, setWallpaperBusy] = useState(false);
  const [wallpaperMsg, setWallpaperMsg] = useState<{ text: string; dir: string } | null>(null);

  const [loading, setLoading] = useState(false);
  const [buildPct, setBuildPct] = useState<number | null>(null);
  const [frame, setFrame] = useState<PreviewFrame | null>(null);
  const [pinnedA, setPinnedA] = useState<{
    url: string;
    label: string;
    w: number;
    h: number;
  } | null>(null);
  const [savingPng, setSavingPng] = useState(false);
  const [pngSavedMsg, setPngSavedMsg] = useState<string | null>(null);
  const [exportingVideo, setExportingVideo] = useState(false);
  const [videoSavedMsg, setVideoSavedMsg] = useState<string | null>(null);
  const [filmstrip, setFilmstrip] = useState<FilmstripThumb[]>([]);
  const [previousFrame, setPreviousFrame] = useState<PreviewFrame | null>(null);
  const [still, setStill] = useState<{ path: string; sec: number; url: string } | null>(null);
  const [renderedSig, setRenderedSig] = useState<string>("");
  const [error, setError] = useState<string | null>(null);
  const requests = useRef({ id: 0, running: false, pending: null as (() => Promise<void>) | null, cancellation: Promise.resolve() });

  const srcFps = useMemo(() => {
    const v = activeMedia?.video;
    if (v && v.fps_num > 0 && v.fps_den > 0) {
      return Math.max(1, v.fps_num / v.fps_den);
    }
    return 24000 / 1001;
  }, [activeMedia?.video]);

  const maxSeekSec = useMemo(
    () => Math.max(0, Math.round((durationSec - Math.max(0.05, 1 / srcFps)) * 1000) / 1000),
    [durationSec, srcFps],
  );

  const currentSig = useMemo(
    () =>
      JSON.stringify({
        path: activeMedia?.path ?? "",
        backend: settings.backend,
        fallback: settings.cuda_fallback,
        device: settings.device,
        decoder: settings.decoder,
        native: settings.native_kernels,
        fp8: settings.native_fp8,
        upscale: render.upscale_enabled,
        auto: render.auto_model,
        chain: render.chain,
        final: render.final_size,
        rife: render.rife,
        temporal: render.temporal,
        deint: render.deinterlace,
        sq: render.square_pixels,
        color: render.color_mode,
        crop: render.crop,
        restore: render.restore,
        mastering: render.mastering,
        descale: render.descaling_height,
        sequenceFps: render.sequence_fps,
      }),
    [
      activeMedia?.path,
      settings.backend,
      settings.cuda_fallback,
      settings.device,
      settings.decoder,
      settings.native_kernels,
      settings.native_fp8,
      render.upscale_enabled,
      render.auto_model,
      render.chain,
      render.final_size,
      render.rife,
      render.temporal,
      render.deinterlace,
      render.square_pixels,
      render.color_mode,
      render.crop,
      render.restore,
      render.mastering,
      render.descaling_height,
      render.sequence_fps,
    ],
  );

  const settingsChangedSincePreview = Boolean(frame && renderedSig && renderedSig !== currentSig);

  useLayoutEffect(() => {
    setFrame(null);
    setPreviousFrame(null);
    setPinnedA(null);
    setFilmstrip([]);
    setError(null);
    setZoom(1);
    setPan({ x: 0, y: 0 });
    setStill(null);
    setPreviewSec(initialPreviewPosition(activeMedia));
  }, [activeMedia?.path]);

  useEffect(() => {
    if (!active || !activeMedia || activeMedia.is_image || !activeMedia.duration_ms || activeMedia.is_sequence) {
      return;
    }
    if (!isTauriEnv()) {
      const count = 8;
      const dur = activeMedia.duration_ms / 1000;
      const demoStrip: FilmstripThumb[] = Array.from({ length: count }, (_, i) => {
        const t = Math.round((dur * (i + 0.5)) / count);
        const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="160" height="90" viewBox="0 0 160 90"><rect width="160" height="90" fill="#171625"/><circle cx="${35 + i * 13}" cy="44" r="20" fill="none" stroke="#f4e6b2" stroke-width="2"/><path d="M52 68 L80 22 L108 68 Z" fill="none" stroke="#ff244a" stroke-width="2"/></svg>`;
        return { sec: t, data_url: `data:image/svg+xml;utf8,${encodeURIComponent(svg)}` };
      });
      setFilmstrip(demoStrip);
      return;
    }
    let cancelled = false;
    void loadFilmstrip(activeMedia)
      .then((res) => {
        if (!cancelled) setFilmstrip(res);
      })
      .catch(() => {
        if (!cancelled) setFilmstrip([]);
      });
    return () => {
      cancelled = true;
    };
  }, [active, activeMedia]);

  useEffect(() => {
    if (!active || !activeMedia || frame || !isTauriEnv()) return;
    const position = clamp(sec, 0, maxSeekSec);
    if (still?.path === activeMedia.path && still.sec === position) return;
    let obsolete = false;
    const timer = setTimeout(() => {
      void invoke<string>("wizard_source_frame", { media: activeMedia, sec: position, sequenceFps: render.sequence_fps }).then((url) => {
        if (!obsolete) setStill({ path: activeMedia.path, sec: position, url });
      }).catch(() => { /* Comparing the frame remains available. */ });
    }, 100);
    return () => { obsolete = true; clearTimeout(timer); };
  }, [active, activeMedia, frame, maxSeekSec, render.sequence_fps, sec, still]);

  useLayoutEffect(() => {
    if (!active) return;
    const state = requests.current;
    setLoading(false);
    setBuildPct(null);
    return () => {
      state.id++;
      state.pending = null;
      if (state.running && isTauriEnv()) {
        state.cancellation = invoke("close_preview").then(() => {}).catch(() => {});
      }
    };
  }, [active, currentSig, queueRunning]);

  useEffect(() => {
    if (!active || !isTauriEnv()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<number>("preview-building", (ev) => {
      if (requests.current.running) setBuildPct(ev.payload);
    }).then((fn) => {
      if (disposed) fn();
      else unlisten = fn;
    });
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [active]);

  const exitFullscreen = useCallback(async () => {
    setFullscreen(false);
    if (isTauriEnv()) {
      try {
        await getCurrentWindow().setFullscreen(false);
      } catch {
        /* ignore */
      }
    }
  }, []);

  const enterFullscreen = useCallback(async () => {
    setFullscreen(true);
    if (isTauriEnv()) {
      try {
        await getCurrentWindow().setFullscreen(true);
      } catch {
        /* ignore */
      }
    }
  }, []);

  const toggleFullscreen = useCallback(() => {
    if (fullscreen) {
      void exitFullscreen();
    } else {
      void enterFullscreen();
    }
  }, [enterFullscreen, exitFullscreen, fullscreen]);

  useEffect(() => {
    if (!fullscreen) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") {
        e.preventDefault();
        void exitFullscreen();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [exitFullscreen, fullscreen]);

  useEffect(() => {
    return () => {
      if (isTauriEnv()) {
        void getCurrentWindow().setFullscreen(false).catch(() => {});
        void invoke("close_preview").catch(() => {});
      }
    };
  }, []);

  const applyZoomPreset = (z: number) => {
    setZoom(z);
    if (z <= 1.01) {
      setPan({ x: 0, y: 0 });
    }
  };

  const setSec = (value: number) => {
    const next = clamp(value, 0, maxSeekSec);
    if (next === sec) return;
    setPreviewSec(next);
    if (activeMedia) savePreviewPosition(activeMedia.path, next);
    requests.current.id++;
    requests.current.pending = null;
    if (frame) setPreviousFrame(frame);
    setFrame(null);
    setLoading(false);
    setBuildPct(null);
    setError(null);
  };

  const renderPreview = async (targetSec = sec) => {
    if (!active || !activeMedia || queueRunning) return;
    targetSec = clamp(targetSec, 0, maxSeekSec);
    if (!isTauriEnv()) {
      setFrame(
        makeBrowserDemoFrame(activeMedia, Math.round(targetSec * 1000), render.upscale_enabled, isEn),
      );
      setRenderedSig(currentSig);
      return;
    }
    const state = requests.current;
    const id = ++state.id;
    setLoading(true);
    setError(null);
    setBuildPct(null);
    state.pending = async () => {
      await state.cancellation;
      if (state.id !== id) return;
      try {
        const res = await invoke<PreviewFrame>("preview_frame", { media: activeMedia, render, sec: targetSec, maxWidth: 0 });
        if (state.id === id) { setFrame(res); setRenderedSig(currentSig); }
      } catch (e) {
        if (state.id === id) setError(String(e));
      } finally {
        if (state.id === id) { setLoading(false); setBuildPct(null); }
      }
    };
    if (state.running) return;
    state.running = true;
    try {
      while (state.pending) {
        const run = state.pending;
        state.pending = null;
        await run();
      }
    } finally {
      state.running = false;
    }
  };

  const effectiveFrame = useMemo<PreviewFrame | null>(() => {
    if (!frame) return null;
    if (!pinnedA) return frame;
    return {
      ...frame,
      source: pinnedA.url,
      src_width: pinnedA.w,
      src_height: pinnedA.h,
    };
  }, [frame, pinnedA]);

  useEffect(() => {
    if (viewMode !== "diff" || !effectiveFrame?.source) {
      setDiffUrl(null);
      return;
    }
    let cancelled = false;
    void buildDiffHeatmapDataUrl(effectiveFrame.source, effectiveFrame.output)
      .then((url) => {
        if (!cancelled) setDiffUrl(url);
      })
      .catch(() => {
        if (!cancelled) setDiffUrl(null);
      });
    return () => {
      cancelled = true;
    };
  }, [viewMode, effectiveFrame?.source, effectiveFrame?.output]);

  const runExternalCompare = async (pathsArg = extPaths, targetSec = extSec) => {
    if (pathsArg.length < 2) return;
    setExtBusy(true);
    setError(null);
    setViewMode("ext_compare");
    try {
      if (!isTauriEnv()) {
        const demoFr = makeBrowserDemoFrame(
          activeMedia ?? {
            path: pathsArg[0],
            file_name: "Demo.mkv",
            container: "matroska",
            size_bytes: 1_200_000_000,
            duration_ms: 1_420_000,
            start_ms: 0,
            video: null,
            audio: [],
            subtitles: [],
            attachments: 0,
            data_streams: 0,
            chapters: 0,
          },
          Math.round(targetSec * 1000),
          true,
          isEn,
        );
        setExtResult({
          sec: targetSec,
          duration_sec: 1420,
          items: pathsArg.slice(0, 4).map((p, idx) => ({
            index: idx,
            path: p,
            file_name: p.split(/[\\/]/).pop() ?? `Video_${idx + 1}.mkv`,
            codec: idx === 0 ? "HEVC" : "AV1",
            width: idx === 0 ? 1920 : 3840,
            height: idx === 0 ? 1080 : 2160,
            fps_label: "23.976",
            size_bytes: 950_000_000 + idx * 320_000_000,
            avg_kbps: 5400 + idx * 3800,
            frame_data_url: idx === 0 && demoFr.source ? demoFr.source : demoFr.output,
            ssim_vs_ref: idx === 0 ? null : 0.9924,
            psnr_vs_ref: idx === 0 ? null : 44.6,
          })),
        });
        return;
      }
      const res = await invoke<ExternalCompareResult>("compare_external_videos_cmd", {
        filePaths: pathsArg.slice(0, 4),
        sec: targetSec,
        maxWidth: 1920,
      });
      setExtResult(res);
    } catch (e) {
      setError(String(e));
    } finally {
      setExtBusy(false);
    }
  };

  const pickExternalCompareFiles = async () => {
    setViewMode("ext_compare");
    if (!isTauriEnv()) {
      const demo = [
        "D:\\Anime\\BD_Source_1080p.mkv",
        "D:\\Anime\\Upscaled_4K_x265_CRF16.mkv",
        "D:\\Anime\\Upscaled_4K_NVENC_CQ19.mkv",
      ];
      setExtPaths(demo);
      setBlindWinnerIdx(null);
      await runExternalCompare(demo, extSec);
      return;
    }
    const picked = await open({
      multiple: true,
      title: tr(
        "Выберите от 2 до 4 видеофайлов для синхронного сравнения и слепого теста",
        "Select 2 to 4 video files for sync comparison & blind test",
      ),
      filters: [
        {
          name: tr("Видеофайлы", "Video files"),
          extensions: ["mkv", "mp4", "mov", "webm", "avi", "m2ts", "ts"],
        },
      ],
    });
    if (!picked) return;
    const list = (Array.isArray(picked) ? picked : [picked]).slice(0, 4);
    if (list.length < 2) {
      setError(
        tr(
          "Выберите минимум 2 видеофайла (удерживайте Ctrl или Shift в диалоге).",
          "Select at least 2 video files (hold Ctrl or Shift in the file picker).",
        ),
      );
      return;
    }
    setExtPaths(list);
    setBlindWinnerIdx(null);
    const indices = list.map((_, i) => i);
    for (let i = indices.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [indices[i], indices[j]] = [indices[j], indices[i]];
    }
    setBlindOrder(indices);
    await runExternalCompare(list, extSec);
  };

  const runQuadOrRoi = async (roiPatch: boolean) => {
    if (!activeMedia) return;
    setQuadBusy(true);
    setError(null);
    setViewMode("quad");
    const installedUpscale = models.filter((m) => m.kind === "upscale" && m.installed);
    const chosenIds = (roiPatch ? installedUpscale.slice(0, 4) : installedUpscale.slice(0, 3)).map(
      (m) => m.id,
    );
    if (chosenIds.length === 0) chosenIds.push("hd-balanced");
    try {
      if (!isTauriEnv()) {
        const demoFr = makeBrowserDemoFrame(activeMedia, Math.round(sec * 1000), true, isEn);
        setQuadRes({
          pts_ms: demoFr.pts_ms,
          source: demoFr.source,
          src_width: roiPatch ? 512 : demoFr.src_width,
          src_height: roiPatch ? 512 : demoFr.src_height,
          items: chosenIds.map((id, idx) => ({
            model_id: id,
            label: models.find((m) => m.id === id)?.name ?? id,
            output: demoFr.output,
            out_width: roiPatch ? 1024 : demoFr.out_width,
            out_height: roiPatch ? 1024 : demoFr.out_height,
            elapsed_ms: 42 + idx * 14,
          })),
        });
        return;
      }
      if (roiPatch) {
        const sw = activeMedia.video?.width ?? 1920;
        const sh = activeMedia.video?.height ?? 1080;
        const rw = Math.min(512, sw & ~1);
        const rh = Math.min(512, sh & ~1);
        const rx = Math.max(0, Math.round((sw - rw) / 2) & ~1);
        const ry = Math.max(0, Math.round((sh - rh) / 2) & ~1);
        const res = await invoke<QuadPreviewResult>("preview_roi_models", {
          media: activeMedia,
          render,
          sec,
          roiX: rx,
          roiY: ry,
          roiW: rw,
          roiH: rh,
          modelIds: chosenIds,
        });
        setQuadRes(res);
      } else {
        const res = await invoke<QuadPreviewResult>("preview_quad_models", {
          media: activeMedia,
          render,
          modelIds: chosenIds,
          sec,
          maxWidth: 1920,
        });
        setQuadRes(res);
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setQuadBusy(false);
    }
  };

  const handleHuntWallpapers = async () => {
    if (!activeMedia || activeMedia.is_image) return;
    setWallpaperBusy(true);
    setWallpaperMsg(null);
    setError(null);
    try {
      if (!isTauriEnv()) {
        setWallpaperMsg({
          text: tr(
            "Найдено и увеличено до 4K лучших обоев: 4 шт. (HD V3.1 Sharp)",
            "Hunted & upscaled 4 best 4K wallpapers (HD V3.1 Sharp)",
          ),
          dir: "D:\\Anime\\Wallpapers_4K",
        });
        return;
      }
      const pickedDir = await open({
        directory: true,
        multiple: false,
        title: tr("Выберите папку для сохранения 4K-обоев", "Select folder to save 4K wallpapers"),
      });
      if (typeof pickedDir !== "string") return;
      const res = await invoke<WallpaperHuntResult>("hunt_wallpapers_cmd", {
        media: activeMedia,
        render,
        count: 5,
        outDir: pickedDir,
      });
      setWallpaperMsg({
        text: tr(
          `Сохранено лучших 4K-обоев: ${res.files.length} (${res.model_used})`,
          `Saved ${res.files.length} top 4K wallpapers (${res.model_used})`,
        ),
        dir: res.out_dir,
      });
    } catch (e) {
      setError(String(e));
    } finally {
      setWallpaperBusy(false);
    }
  };

  const handleExportLiveWallpaper = async () => {
    if (!activeMedia || activeMedia.is_image) return;
    setWallpaperBusy(true);
    setWallpaperMsg(null);
    setError(null);
    try {
      if (!isTauriEnv()) {
        setWallpaperMsg({
          text: tr(
            "Пакет бесшовных живых обоев 60 к/с готов (Wallpaper Engine + Lively)",
            "Seamless 60 fps Live Wallpaper pack exported (Wallpaper Engine + Lively)",
          ),
          dir: "D:\\Anime\\Frieren_LiveWallpaper",
        });
        return;
      }
      const pickedDir = await open({
        directory: true,
        multiple: false,
        title: tr("Папка экспорта живых обоев (Wallpaper Engine / Lively)", "Select folder for Live Wallpaper pack"),
      });
      if (typeof pickedDir !== "string") return;
      const res = await invoke<LiveWallpaperResult>("export_live_wallpaper_cmd", {
        media: activeMedia,
        render,
        startSec: Math.max(0, sec),
        durationSec: 6.0,
        parentDir: pickedDir,
      });
      setWallpaperMsg({
        text: tr(
          "Готово: бесшовный 4K 60fps цикл + project.json / LivelyInfo.json",
          "Exported seamless 4K 60fps loop + project.json / LivelyInfo.json",
        ),
        dir: res.folder,
      });
    } catch (e) {
      setError(String(e));
    } finally {
      setWallpaperBusy(false);
    }
  };

  const currentModelShort = useMemo(() => {
    if (!render.upscale_enabled) return "1×";
    const firstId =
      render.auto_model && (activeMedia?.video?.height ?? 1080) < 720
        ? "sd-compact"
        : render.chain[0]?.model ?? "hd-balanced";
    const found = models.find((m) => m.id === firstId)?.name ?? firstId;
    const fp8Used =
      settings.native_fp8 &&
      settings.native_kernels &&
      settings.backend !== "vulkan" &&
      settings.backend !== "directml" &&
      (firstId === "hd-balanced" || firstId === "hd-performance");
    return fp8Used ? `${found} FP8` : found;
  }, [
    activeMedia?.video?.height,
    models,
    render.auto_model,
    render.chain,
    render.upscale_enabled,
    settings.backend,
    settings.native_fp8,
    settings.native_kernels,
  ]);

  const handlePinAsA = () => {
    if (!frame) return;
    setPinnedA({
      url: frame.output,
      label: currentModelShort,
      w: frame.out_width,
      h: frame.out_height,
    });
    setViewMode("split");
  };

  const handleExportPng = async () => {
    if (!effectiveFrame || !activeMedia) return;
    setSavingPng(true);
    setPngSavedMsg(null);
    setError(null);
    try {
      const w = Math.max(2, effectiveFrame.out_width || effectiveFrame.src_width || 1920);
      const h = Math.max(2, effectiveFrame.out_height || effectiveFrame.src_height || 1080);
      const canvas = document.createElement("canvas");
      canvas.width = w;
      canvas.height = h;
      const ctx = canvas.getContext("2d");
      if (!ctx) throw new Error("Canvas 2D unavailable");

      if (viewMode === "before" && effectiveFrame.source) {
        const leftImg = await loadHtmlImage(effectiveFrame.source);
        ctx.imageSmoothingEnabled = !crispSource || Boolean(pinnedA);
        ctx.drawImage(leftImg, 0, 0, w, h);
      } else if (viewMode === "split" && effectiveFrame.source) {
        const [leftImg, rightImg] = await Promise.all([
          loadHtmlImage(effectiveFrame.source),
          loadHtmlImage(effectiveFrame.output),
        ]);
        ctx.drawImage(rightImg, 0, 0, w, h);
        const splitX = Math.round((clamp(splitPct, 0, 100) / 100) * w);
        ctx.save();
        ctx.beginPath();
        ctx.rect(0, 0, splitX, h);
        ctx.clip();
        ctx.imageSmoothingEnabled = !crispSource || Boolean(pinnedA);
        ctx.drawImage(leftImg, 0, 0, w, h);
        ctx.restore();
        const accent =
          getComputedStyle(document.documentElement).getPropertyValue("--color-accent").trim() ||
          "crimson";
        ctx.fillStyle = accent;
        ctx.fillRect(Math.max(0, splitX - 1), 0, 3, h);
      } else {
        const rightImg = await loadHtmlImage(effectiveFrame.output);
        ctx.drawImage(rightImg, 0, 0, w, h);
      }

      const dataUrl = canvas.toDataURL("image/png");
      const stem = activeMedia.file_name.replace(/\.[^.]+$/, "");
      const defaultName = `${stem}_${Math.round(sec)}s_${viewMode}.png`;

      if (!isTauriEnv()) {
        const a = document.createElement("a");
        a.href = dataUrl;
        a.download = defaultName;
        a.click();
        setPngSavedMsg(tr("PNG сохранён", "PNG saved"));
      } else {
        const picked = await save({
          defaultPath: defaultName,
          title: tr("Сохранить PNG-скриншот без потерь", "Save lossless PNG screenshot"),
          filters: [{ name: "PNG Image", extensions: ["png"] }],
        });
        if (picked) {
          await invoke("save_png_bytes", { path: picked, dataUrl });
          setPngSavedMsg(tr("Скриншот PNG сохранён", "PNG screenshot saved"));
        }
      }
      setTimeout(() => setPngSavedMsg(null), 2600);
    } catch (e) {
      setError(String(e));
    } finally {
      setSavingPng(false);
    }
  };

  const stepFrame = (deltaFrames: number) => {
    if (!activeMedia || activeMedia.is_image) return;
    const nextSec = clamp(
      Math.round((sec + deltaFrames / srcFps) * 1000) / 1000,
      0,
      maxSeekSec,
    );
    setSec(nextSec);
    void renderPreview(nextSec);
  };

  const onFrameKey = useEffectEvent((e:KeyboardEvent)=>{
      if(!active||!activeMedia||activeMedia.is_image)return;
      if(e.defaultPrevented||e.metaKey||e.ctrlKey||e.altKey||e.repeat||loading||queueRunning)return;
      if((e.target as HTMLElement)?.closest("input,textarea,select,dialog,[contenteditable=true],[role=combobox],.clip-player"))return;
      if(e.code!=="Comma"&&e.code!=="Period")return;
      e.preventDefault();stepFrame(e.code==="Comma"?-1:1);
  });
  useEffect(()=>{
    window.addEventListener("keydown",onFrameKey);
    return()=>window.removeEventListener("keydown",onFrameKey);
  }, []);

  const handleExportDemoVideo = async (animatedSwipe: boolean) => {
    if (!activeMedia || activeMedia.is_image) return;
    setExportingVideo(true);
    setVideoSavedMsg(null);
    setError(null);
    try {
      const stem = activeMedia.file_name.replace(/\.[^.]+$/, "");
      const defaultName = `${stem}_${Math.round(sec)}s_${animatedSwipe ? "swipe" : "split"}.mp4`;
      if (!isTauriEnv()) {
        setVideoSavedMsg(
          animatedSwipe
            ? tr("Шторка-видео MP4 готово", "Swipe demo MP4 ready")
            : tr("Сплит-видео MP4 готово", "Split demo MP4 ready"),
        );
        setTimeout(() => setVideoSavedMsg(null), 2600);
        return;
      }
      const picked = await save({
        defaultPath: defaultName,
        title: tr("Экспортировать демо-видео До/После (MP4)", "Export Before/After demo video (MP4)"),
        filters: [{ name: "MP4 Video", extensions: ["mp4"] }],
      });
      if (!picked) return;
      await invoke("export_split_video", {
        media: activeMedia,
        render,
        startSec: Math.max(0, sec),
        durationSec: 5.0,
        animatedSwipe,
        outPath: picked,
      });
      setVideoSavedMsg(tr("Демо-видео MP4 сохранено", "Demo MP4 saved"));
      setTimeout(() => setVideoSavedMsg(null), 2800);
    } catch (e) {
      setError(String(e));
    } finally {
      setExportingVideo(false);
    }
  };

  const handleTestRender10s = async () => {
    if (!activeMedia || activeMedia.is_image) return;
    setError(null);
    const clipStart = Math.max(0, Math.min(sec, Math.max(0, durationSec - 1)));
    const clipEnd = Math.min(durationSec, clipStart + 10);
    const testRender = structuredClone(render);
    testRender.trim_enabled = true;
    testRender.trim_start_sec = clipStart;
    testRender.trim_end_sec = clipEnd;
    if (!testRender.name_template.includes("test")) {
      testRender.name_template = `${testRender.name_template} [10s test]`;
    }
    const ok = await enqueueCustom(testRender, [activeMedia], true, true);
    if (!ok) {
      const err = useStudioStore.getState().enqueueError;
      if (err) setError(err);
    }
  };

  const displayFrame = effectiveFrame ?? (loading ? previousFrame : null);
  const srcW = displayFrame?.src_width || activeMedia?.video?.width || 0;
  const srcH = displayFrame?.src_height || activeMedia?.video?.height || 0;
  const outW = displayFrame?.out_width || 0;
  const outH = displayFrame?.out_height || 0;
  const sameRes = srcW > 0 && srcW === outW && srcH === outH;

  const srcLabel = pinnedA
    ? `A (${pinnedA.label}) · ${formatResBadge(srcW, srcH)}`
    : `${tr("Исходник", "Source")} · ${formatResBadge(srcW, srcH)}`;
  const outStageName = pinnedA
    ? `B (${currentModelShort})`
    : !render.upscale_enabled
      ? render.rife.enabled
        ? "RIFE"
        : render.temporal.enabled
          ? "Temporal Fix"
          : tr("Результат", "Output")
      : tr("Нейросеть", "Neural");
  const outLabel = displayFrame
    ? `${outStageName} · ${formatResBadge(outW, outH)}${sameRes ? ", 1×" : ""}`
    : "";
  const sourceRatio = activeMedia?.video?.width && activeMedia.video.height ? activeMedia.video.width / activeMedia.video.height : 16 / 9;

  return (
    <section id="frame-review" className="panel wizard-preview" aria-labelledby="sec-preview-title">
      <div className="panel-head">
        <div className="wizard-preview-heading">
        <div className="panel-title-wrap">
          <span className="step-badge" aria-hidden="true">05</span>
          <h2 id="sec-preview-title" className="panel-title">
            {tr("До и после", "Before and after")}
          </h2>
          <span className="panel-sub">
            {tr(
              "Клавиши «,» и «.» переключают кадры",
              "Use comma and period to step through frames",
            )}
          </span>
        </div>
        {activeMedia && viewMode !== "ext_compare" && (
          <button type="button" className="btn btn-primary btn-sm" disabled={loading || queueRunning}
            onClick={(event) => {
              event.currentTarget.closest(".wizard-preview")?.scrollIntoView({ block: "start" });
              void renderPreview(sec);
            }}>
            {loading
              ? tr("Обработка…", "Rendering…")
              : frame
                ? tr("Обновить кадр", "Refresh frame")
                : tr("Сравнить кадр", "Compare frame")}
          </button>
        )}
        </div>

        <div className="seg-row" style={{ flexWrap: "wrap" }}>
          <button
            type="button"
            className="seg-btn seg-btn-sm"
            aria-pressed={viewMode === "split"}
            data-active={viewMode === "split"}
            onClick={() => setViewMode("split")}
          >
            {tr("Шторка До / После", "Split")}
          </button>
          <button
            type="button"
            className="seg-btn seg-btn-sm"
            aria-pressed={viewMode === "before"}
            data-active={viewMode === "before"}
            onClick={() => setViewMode("before")}
            disabled={!frame?.source}
          >
            {tr("Исходник", "Source")}
          </button>
          <button
            type="button"
            className="seg-btn seg-btn-sm"
            aria-pressed={viewMode === "after"}
            data-active={viewMode === "after"}
            onClick={() => setViewMode("after")}
          >
            {tr("Нейросеть", "Neural")}
          </button>
          <details className="wizard-preview-modes">
            <summary className="btn btn-ghost btn-sm">{tr("Режимы сравнения", "Compare modes")}</summary>
            <div className="seg-row">
          <button
            type="button"
            className="seg-btn seg-btn-sm"
            aria-pressed={viewMode === "diff"}
            data-active={viewMode === "diff"}
            disabled={!frame?.source}
            onClick={() => setViewMode("diff")}
            title={tr("Тепловая карта разницы контуров До и После", "Difference heatmap between Source and Output")}
          >
            {tr("Карта разницы", "Diff Map")}
          </button>
          <button
            type="button"
            className="seg-btn seg-btn-sm"
            aria-pressed={viewMode === "quad"}
            data-active={viewMode === "quad"}
            disabled={!activeMedia || quadBusy || queueRunning}
            onClick={() => void runQuadOrRoi(false)}
            title={tr("Сетка 2×2: сравнение сразу нескольких моделей на одном кадре", "2×2 Quad grid comparing multiple neural models side by side")}
          >
            {quadBusy ? tr("2×2…", "2×2…") : tr("Сетка 2×2", "2×2 Quad")}
          </button>
          <button
            type="button"
            className="seg-btn seg-btn-sm"
            aria-pressed={viewMode === "ext_compare"}
            data-active={viewMode === "ext_compare"}
            disabled={extBusy}
            onClick={() => {
              if (extPaths.length >= 2) {
                setViewMode("ext_compare");
              } else {
                void pickExternalCompareFiles();
              }
            }}
            title={tr(
              "Сравнить любые 2..4 готовых видеофайла на диске синхронно по времени + режим слепого A/B теста",
              "Compare any 2..4 video files on disk synchronously + Blind A/B test mode",
            )}
          >
            {tr("Сравнить файлы (A/B)", "Compare Files")}
          </button>
            </div>
          </details>
        </div>
      </div>

      <div className="panel-body">
        {viewMode === "ext_compare" ? (
          <div style={{ display: "flex", flexDirection: "column", gap: "var(--space-xs)" }}>
            <div className="field-head" style={{ flexWrap: "wrap" }}>
              <div className="seg-row" style={{ flexWrap: "wrap" }}>
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  disabled={extBusy}
                  onClick={() => void pickExternalCompareFiles()}
                >
                  {tr("Выбрать 2..4 видео…", "Pick 2..4 videos…")}
                </button>
                {extResult && (
                  <label className="check-row">
                    <input
                      type="checkbox"
                      checked={blindMode}
                      onChange={(e) => {
                        const on = e.target.checked;
                        setBlindMode(on);
                        setBlindWinnerIdx(null);
                        if (on && extResult) {
                          const ord = extResult.items.map((_, i) => i);
                          for (let i = ord.length - 1; i > 0; i--) {
                            const j = Math.floor(Math.random() * (i + 1));
                            [ord[i], ord[j]] = [ord[j], ord[i]];
                          }
                          setBlindOrder(ord);
                        }
                      }}
                    />
                    <span>
                      {tr(
                        "Слепой тест A/B (скрыть кодеки и имена до голосования)",
                        "Blind A/B Test (hide codecs & names until vote)",
                      )}
                    </span>
                  </label>
                )}
              </div>
              {activeMedia && (
                <button
                  type="button"
                  className="btn btn-ghost btn-sm"
                  onClick={() => setViewMode("split")}
                >
                  {tr("Вернуться к шторке", "Back to Split")}
                </button>
              )}
            </div>

            {extResult && (
              <div className="slider-row" style={{ flexWrap: "wrap" }}>
                <span className="field-hint">{tr("Таймкод:", "Timestamp:")}</span>
                <input
                  type="range"
                  className="range-input"
                  min={0}
                  max={Math.max(1, extResult.duration_sec - 0.2)}
                  step={0.5}
                  value={Math.min(extSec, extResult.duration_sec)}
                  onChange={(e) => setExtSec(Number(e.target.value))}
                />
                <span className="field-val num">{formatDurationMs(extSec * 1000, isEn)}</span>
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={extBusy}
                  onClick={() => void runExternalCompare(extPaths, extSec)}
                >
                  {extBusy ? tr("Декодирование…", "Decoding…") : tr("Обновить кадр", "Sync frame")}
                </button>
              </div>
            )}

            {error && (
              <div className="notice notice-error" role="alert">
                <span>{error}</span>
              </div>
            )}

            {extBusy ? (
              <div className="skeleton-stack">
                <div className="field-hint">
                  {tr(
                    "Синхронное декодирование кадров и расчёт SSIM / PSNR относительно файла #1…",
                    "Decoding synchronized frames and computing SSIM / PSNR vs Reference #1…",
                  )}
                </div>
                <div className="progress-track">
                  <div className="progress-indeterminate" />
                </div>
              </div>
            ) : extResult ? (
              <>
                {blindMode && blindWinnerIdx !== null && (
                  <div className="notice notice-ok">
                    <span>
                      {tr(
                        `Ваш выбор в слепом тесте: ${extResult.items[blindWinnerIdx]?.file_name} (${extResult.items[blindWinnerIdx]?.codec}, ${extResult.items[blindWinnerIdx]?.avg_kbps} кбит/с)`,
                        `Your Blind Test pick: ${extResult.items[blindWinnerIdx]?.file_name} (${extResult.items[blindWinnerIdx]?.codec}, ${extResult.items[blindWinnerIdx]?.avg_kbps} kbps)`,
                      )}
                    </span>
                  </div>
                )}
                <div
                  style={{
                    display: "grid",
                    gridTemplateColumns: "1fr 1fr",
                    gap: "var(--space-xs)",
                  }}
                >
                  {(blindMode ? blindOrder.filter((idx) => idx < extResult.items.length) : extResult.items.map((_, i) => i)).map(
                    (itemIdx, slotPos) => {
                      const it = extResult.items[itemIdx];
                      const revealed = !blindMode || blindWinnerIdx !== null;
                      return (
                        <div key={it.index} className="panel" style={{ overflow: "hidden" }}>
                          <div className="field-head" style={{ padding: "6px 10px", flexWrap: "wrap" }}>
                            <span className={blindWinnerIdx === itemIdx ? "tag tag-ok" : "tag tag-gold"} title={revealed ? it.path : ""}>
                              {revealed
                                ? `#${it.index + 1} ${middleEllipsis(it.file_name, 30)}`
                                : tr(`Вариант ${String.fromCharCode(65 + slotPos)}`, `Option ${String.fromCharCode(65 + slotPos)}`)}
                            </span>
                            <div className="seg-row">
                              {revealed ? (
                                <span className="field-hint num">
                                  {it.codec} · {it.width}×{it.height} · {formatBytes(it.size_bytes, isEn)} ({it.avg_kbps} kbps)
                                  {it.ssim_vs_ref != null ? ` · SSIM ${it.ssim_vs_ref.toFixed(4)}` : ""}
                                  {it.psnr_vs_ref != null ? ` · ${it.psnr_vs_ref.toFixed(1)} dB` : ""}
                                </span>
                              ) : (
                                <button
                                  type="button"
                                  className="btn btn-primary btn-sm"
                                  onClick={() => setBlindWinnerIdx(itemIdx)}
                                >
                                  {tr("Лучший кадр!", "Vote Best")}
                                </button>
                              )}
                            </div>
                          </div>
                          <img
                            src={it.frame_data_url}
                            alt={revealed ? it.file_name : `Option ${slotPos + 1}`}
                            style={{
                              width: "100%",
                              display: "block",
                              aspectRatio: "16 / 9",
                              objectFit: "contain",
                              background: "var(--bg-base)",
                            }}
                          />
                        </div>
                      );
                    },
                  )}
                </div>
              </>
            ) : (
              <div className="field-hint">
                {tr(
                  "Выберите от 2 до 4 видеофайлов на диске (например исходник BD и несколько рипов x265 / NVENC / AV1), чтобы сравнить их кадры, битрейт и SSIM/PSNR или провести честный слепой тест.",
                  "Pick 2 to 4 video files on disk (for example a BD source and x265 / NVENC / AV1 encodes) to compare frames, bitrates, and SSIM/PSNR or run a fair Blind Test.",
                )}
              </div>
            )}
          </div>
        ) : !activeMedia ? (
          <div className="field-hint">
            {tr(
              "Добавьте файл на шаге «Источник». Здесь можно проверить результат на одном кадре перед запуском.",
              "Add a file in the Source step. Compare a single frame here before starting the job.",
            )}
          </div>
        ) : (
          <>
            {viewMode === "quad" ? (
              <div className="panel" style={{ background: "var(--bg-inset)", padding: "var(--space-xs)" }}>
                {quadBusy ? (
                  <div className="skeleton-stack">
                    <div className="field-hint">
                      {tr("Сравнение моделей в сетке 2×2…", "Rendering 2×2 multi-model comparison…")}
                    </div>
                    <div className="progress-track">
                      <div className="progress-indeterminate" />
                    </div>
                  </div>
                ) : quadRes ? (
                  <div
                    style={{
                      display: "grid",
                      gridTemplateColumns: "1fr 1fr",
                      gap: "var(--space-xs)",
                    }}
                  >
                    {quadRes.items.length < 4 && quadRes.source && (
                      <div className="panel" style={{ overflow: "hidden" }}>
                        <div className="field-head" style={{ padding: "6px 10px" }}>
                          <span className="tag">{tr("Исходник", "Source")}</span>
                          <span className="field-hint num">
                            {quadRes.src_width}×{quadRes.src_height}
                          </span>
                        </div>
                        <img
                          src={quadRes.source}
                          alt="Source"
                          style={{ width: "100%", display: "block", aspectRatio: "16 / 9", objectFit: "contain", background: "var(--bg-base)" }}
                        />
                      </div>
                    )}
                    {quadRes.items.map((it) => (
                      <div key={it.model_id} className="panel" style={{ overflow: "hidden" }}>
                        <div className="field-head" style={{ padding: "6px 10px", flexWrap: "wrap" }}>
                          <span className="tag tag-gold">{it.label}</span>
                          <div className="seg-row">
                            <span className="field-hint num">
                              {it.out_width}×{it.out_height} · {it.elapsed_ms} ms
                            </span>
                            <button
                              type="button"
                              className="btn btn-secondary btn-sm"
                              onClick={() => {
                                updateRender((prev) => ({
                                  ...prev,
                                  upscale_enabled: true,
                                  auto_model: false,
                                  chain: [
                                    {
                                      model: it.model_id,
                                      resize_mode: "percent",
                                      resize_pct: 100,
                                      resize_height: 0,
                                    },
                                  ],
                                }));
                                setViewMode("split");
                              }}
                            >
                              {tr("Выбрать", "Use")}
                            </button>
                          </div>
                        </div>
                        <img
                          src={it.output}
                          alt={it.label}
                          style={{ width: "100%", display: "block", aspectRatio: "16 / 9", objectFit: "contain", background: "var(--bg-base)" }}
                        />
                      </div>
                    ))}
                  </div>
                ) : (
                  <div className="field-hint">
                    {tr("Нажмите «Сетка 2×2» или «Патч 512px», чтобы сравнить модели бок о бок.", "Click 2×2 Quad or 512px ROI to compare models side by side.")}
                  </div>
                )}
              </div>
            ) : (
              !fullscreen && (
                <PreviewViewport
                  frame={displayFrame}
                  sourceRatio={sourceRatio}
                  sourceStill={still?.path === activeMedia.path && still.sec === clamp(sec, 0, maxSeekSec) ? still.url : null}
                  sourceTimecode={previewTimecode(sec)}
                  diffUrl={diffUrl}
                  loading={loading}
                  srcLabel={srcLabel}
                  outLabel={outLabel}
                  viewMode={viewMode}
                  splitPct={splitPct}
                  setSplitPct={setSplitPct}
                  zoom={zoom}
                  setZoom={setZoom}
                  pan={pan}
                  setPan={setPan}
                  crispSource={crispSource && !pinnedA}
                  loupeEnabled={loupeEnabled}
                  cropDrawMode={cropDrawMode}
                  onCropCommit={(rect) => {
                    updateRender({ crop: { enabled: true, ...rect } });
                    setCropDrawMode(false);
                  }}
                  isFullscreen={false}
                  onToggleFullscreen={toggleFullscreen}
                />
              )
            )}

            <div className="wizard-preview-timeline" data-video={!activeMedia.is_image}>
              <div className="field">
                {activeMedia.is_image ? (
                  <>
                    <span className="field-label">{tr("Режим предпросмотра", "Preview source")}</span>
                    <span className="field-hint">
                      {tr(
                        "Статичное изображение: предпросмотр строится сразу по полному кадру с учётом кадрирования, реставрации и пост-мастеринга.",
                        "Static image: preview renders the full frame directly including crop, restoration, and post-mastering.",
                      )}
                    </span>
                  </>
                ) : (
                  <>
                    <div className="field-head">
                      <label htmlFor="preview-sec-range" className="field-label">
                        {tr("Позиция кадра по времени", "Frame timestamp")}
                      </label>
                      <span className="field-val num preview-position-readout">
                        {previewTimecode(sec)} / {previewTimecode(durationSec)}
                      </span>
                    </div>
                    <div className="slider-row">
                      <input
                        id="preview-sec-range"
                        type="range"
                        className="range-input"
                        min={0}
                        max={Math.max(0.1, maxSeekSec)}
                        step={0.05}
                        value={Math.min(sec, maxSeekSec)}
                        onChange={(e) => setSec(Number(e.target.value))}
                      />
                      <input
                        type="number"
                        className="control control-num"
                        min={0}
                        max={maxSeekSec}
                        step={0.5}
                        aria-label={tr("Секунда предпросмотра", "Preview second")}
                        value={sec}
                        onChange={(e) =>
                          setSec(clamp(Number(e.target.value) || 0, 0, maxSeekSec))
                        }
                      />
                    </div>
                  </>
                )}
                <div className="seg-row" style={{ flexWrap: "wrap" }}>
                  {!activeMedia.is_image && (
                    <div className="frame-stepper" role="group" aria-label={tr("Шаг по кадрам", "Frame stepping")}>
                      <button
                        type="button"
                        className="seg-btn seg-btn-sm"
                        disabled={loading || queueRunning}
                        onClick={() => stepFrame(-1)}
                        title={tr("На 1 кадр назад", "Step 1 frame back")}
                      >
                        {tr("−1 кадр", "−1 fr")}
                      </button>
                      <strong className="num">{tr("Кадр", "Frame")} {activeMedia.video?.vfr ? "≈" : ""}{Math.round(sec * srcFps) + 1}</strong>
                      <button
                        type="button"
                        className="seg-btn seg-btn-sm"
                        disabled={loading || queueRunning}
                        onClick={() => stepFrame(1)}
                        title={tr("На 1 кадр вперёд", "Step 1 frame forward")}
                      >
                        {tr("+1 кадр", "+1 fr")}
                      </button>
                    </div>
                  )}
                  {!activeMedia.is_image &&
                    [0.1, 0.25, 0.5, 0.75].map((ratio) => {
                      const target = Math.round(durationSec * ratio * 10) / 10;
                      return (
                        <button
                          key={ratio}
                          type="button"
                          className="seg-btn seg-btn-sm"
                          onClick={() => {
                            setSec(target);
                            void renderPreview(target);
                          }}
                        >
                          {Math.round(ratio * 100)}%
                        </button>
                      );
                    })}
                </div>

                <PreviewFilmstrip frames={filmstrip} position={sec} duration={durationSec}
                  onSeek={(time) => { setSec(time); void renderPreview(time); }} />
              </div>

              </div>

              {!activeMedia.is_image && render.rife.enabled && render.rife.engine !== "rife" && (
                <MotionTimeline key={activeMedia.path} input={activeMedia.path} sec={sec} duration={durationSec}
                  onSeek={(time) => { setSec(time); void renderPreview(time); }} />
              )}
              {!activeMedia.is_image && !activeMedia.is_cbz && !activeMedia.is_sequence && (
                <ModelComparison key={activeMedia.path} media={activeMedia} sec={sec} />
              )}
              <WizardDisclosure title={tr("Инструменты предпросмотра", "Preview tools")}
                hint={tr("Лупа, сравнение моделей и экспорт кадра", "Magnifier, model comparison, and frame export")}>
              <div className="field">
                <div className="field-head">
                  <span className="field-label">
                    {tr("Масштаб и действия", "Zoom and actions")}
                  </span>
                  <span className="field-val">
                    {tr("Шторка", "Curtain")} {Math.round(splitPct)}%
                  </span>
                </div>

                <div className="seg-row">
                  {ZOOM_PRESETS.map((z) => {
                    const active = Math.abs(zoom - z) < 0.1;
                    return (
                      <button
                        key={z}
                        type="button"
                        className="seg-btn seg-btn-sm"
                        data-active={active}
                        aria-pressed={active}
                        disabled={!frame}
                        onClick={() => applyZoomPreset(z)}
                      >
                        {z === 1 ? tr("Вписать", "Fit") : `${tr("Лупа", "Zoom")} ×${z}`}
                      </button>
                    );
                  })}
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    data-active={crispSource}
                    aria-pressed={crispSource}
                    disabled={!frame}
                    onClick={() => setCrispSource((v) => !v)}
                    title={tr(
                      "Показывать пиксельную сетку исходника без размытия браузером при увеличении",
                      "Display crisp 1:1 source pixel grid without browser smoothing when zoomed in",
                    )}
                  >
                    {tr("Пиксели 1:1", "1:1 Pixels")}
                  </button>
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    data-active={loupeEnabled}
                    aria-pressed={loupeEnabled}
                    disabled={!frame?.source}
                    onClick={() => setLoupeEnabled((v) => !v)}
                    title={tr(
                      "Одна точка в исходнике и результате, увеличение вдвое",
                      "Magnify the same point in both images by 2×",
                    )}
                  >
                    {tr("Лупа ×2", "2× Loupe")}
                  </button>
                  <button
                    type="button"
                    className="seg-btn seg-btn-sm"
                    data-active={cropDrawMode}
                    aria-pressed={cropDrawMode}
                    disabled={!frame}
                    onClick={() => setCropDrawMode((v) => !v)}
                    title={tr(
                      "Выделить мышью прямоугольник кадрирования (Crop) прямо на кадре",
                      "Drag a rectangle directly on the preview frame to set Crop coordinates",
                    )}
                  >
                    {tr("Рамка Crop", "Draw Crop")}
                  </button>
                </div>

                <div className="seg-row" style={{ justifyContent: "flex-end", marginTop: "var(--space-2xs)", flexWrap: "wrap" }}>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    disabled={quadBusy || queueRunning}
                    onClick={() => void runQuadOrRoi(true)}
                    title={tr(
                      "Мгновенное сравнение центрального патча 512×512 сразу на 4 моделях",
                      "Instant 512×512 center ROI comparison across up to 4 models",
                    )}
                  >
                    {tr("Патч 512px (4 модели)", "512px ROI (4 models)")}
                  </button>
                  {!activeMedia.is_image && (
                    <>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={!wallpaperBusy && queueRunning}
                        onClick={() => wallpaperBusy ? void invoke("cancel_gpu_benchmark").catch(()=>{}) : void handleHuntWallpapers()}
                        title={tr(
                          "Автопоиск самых резких и красочных кадров серии с апскейлом в 4K PNG",
                          "Auto-find sharpest & most vibrant shots and upscale them to 4K PNG wallpapers",
                        )}
                      >
                        {wallpaperBusy ? tr("Отменить","Cancel") : tr("Охота за 4K-обоями", "4K Wallpaper Hunter")}
                      </button>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={wallpaperBusy || queueRunning}
                        onClick={() => void handleExportLiveWallpaper()}
                        title={tr(
                          "Экспорт бесшовных живых обоев 4K 60fps для Wallpaper Engine и Lively Wallpaper",
                          "Export seamless 4K 60fps loop pack for Wallpaper Engine & Lively Wallpaper",
                        )}
                      >
                        {tr("Живые обои (Loop)", "Live Wallpaper")}
                      </button>
                    </>
                  )}
                  {frame && (
                    <>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={handlePinAsA}
                        title={tr(
                          "Закрепить текущий кадр слева как Модель A для сравнения с другой моделью B",
                          "Pin current output on the left as Model A to compare directly against another Model B",
                        )}
                      >
                        {tr("Закрепить как A", "Pin as A")}
                      </button>
                      {pinnedA && (
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          onClick={() => setPinnedA(null)}
                        >
                          {tr("× Сбросить A", "× Clear A")}
                        </button>
                      )}
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={savingPng}
                        onClick={() => void handleExportPng()}
                      >
                        {savingPng
                          ? tr("Сохранение…", "Saving…")
                          : pngSavedMsg ?? tr("Сохранить PNG", "Save PNG")}
                      </button>
                    </>
                  )}
                  {!activeMedia.is_image && (
                    <>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={queueRunning || exportingVideo}
                        onClick={() => void handleExportDemoVideo(true)}
                        title={tr(
                          "Экспортировать 5-секундный MP4-ролик с анимированной шторкой До/После для Telegram или Discord",
                          "Export a 5-second MP4 video with an animated Before/After swipe curtain",
                        )}
                      >
                        {exportingVideo
                          ? tr("Экспорт MP4…", "Exporting MP4…")
                          : videoSavedMsg ?? tr("Шторка-видео MP4", "Swipe Demo MP4")}
                      </button>
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        disabled={queueRunning}
                        onClick={() => void handleTestRender10s()}
                        title={tr(
                          "Сразу запустить пробный рендер 10 секунд с текущей секунды",
                          "Immediately render a 10-second test video starting at this timestamp",
                        )}
                      >
                        {tr("Пробный рендер 10 с", "10s Test Render")}
                      </button>
                    </>
                  )}
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    disabled={!frame}
                    onClick={() => void enterFullscreen()}
                  >
                    <ExpandIcon />
                    <span>{tr("На весь экран", "Fullscreen")}</span>
                  </button>

                </div>
              </div>
              </WizardDisclosure>

            {settingsChangedSincePreview && !loading && (
              <div className="notice" role="status">
                <span>
                  {tr(
                    "Параметры модели или масштаба изменены: нажмите «Обновить кадр», чтобы пересчитать предпросмотр.",
                    "Model or resolution settings changed: click \"Refresh frame\" to recompute the preview.",
                  )}
                </span>
              </div>
            )}

            {loading && (
              <div className="skeleton-stack" aria-live="polite">
                <div className="field-hint">
                  {buildPct !== null
                    ? tr(
                        `Компиляция движка TensorRT для этого разрешения (${buildPct}%), выполняется один раз…`,
                        `Building TensorRT engine for this resolution (${buildPct}%), runs once…`,
                      )
                    : tr(
                        "Декодирование кадра и прогон через нейросетевую цепочку в полном разрешении…",
                        "Decoding frame and running neural pipeline at full native resolution…",
                      )}
                </div>
                <div className="progress-track">
                  {buildPct !== null ? (
                    <div
                      className="progress-bar-scale"
                      style={{ transform: `scaleX(${Math.max(0.03, buildPct / 100)})` }}
                    />
                  ) : (
                    <div className="progress-indeterminate" />
                  )}
                </div>
              </div>
            )}

            {wallpaperMsg && (
              <div className="notice notice-ok" role="status">
                <span>{wallpaperMsg.text}</span>
                <div className="seg-row">
                  {isTauriEnv() && (
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => void invoke("reveal_path", { path: wallpaperMsg.dir })}
                    >
                      {tr("Открыть папку", "Open folder")}
                    </button>
                  )}
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => setWallpaperMsg(null)}
                  >
                    ×
                  </button>
                </div>
              </div>
            )}

            {error && (
              <div className="notice notice-error" role="alert">
                <span>{error}</span>
              </div>
            )}

            {frame && (
              <p className="field-hint">
                {tr(
                  "Тяните шторку мышью прямо внутри кадра. Включите «Лупа ×2 / ×4» или «На весь экран», чтобы рассмотреть разницу контуров 1080p и 4K попиксельно.",
                  "Drag the curtain directly inside the frame. Use Zoom ×2 / ×4 or Fullscreen to inspect 1080p vs 4K line art pixel by pixel.",
                )}
              </p>
            )}
          </>
        )}
      </div>

      {fullscreen &&
        typeof document !== "undefined" &&
        createPortal(
          <div
            className="preview-fs-overlay"
            role="dialog"
            aria-modal="true"
            aria-label={tr("Полноэкранный нейросетевой предпросмотр", "Fullscreen neural preview")}
          >
            <div className="preview-fs-topbar">
              <div className="preview-fs-meta">
                <span className="tag">{srcLabel}</span>
                <span className="tag tag-gold">{outLabel}</span>
              </div>

              <div className="seg-row">
                <button
                  type="button"
                  className="seg-btn seg-btn-sm"
                  data-active={viewMode === "split"}
                  aria-pressed={viewMode === "split"}
                  onClick={() => setViewMode("split")}
                >
                  {tr("Шторка", "Split")}
                </button>
                <button
                  type="button"
                  className="seg-btn seg-btn-sm"
                  data-active={viewMode === "before"}
                  aria-pressed={viewMode === "before"}
                  disabled={!frame?.source}
                  onClick={() => setViewMode("before")}
                >
                  {tr("Исходник", "Source")}
                </button>
                <button
                  type="button"
                  className="seg-btn seg-btn-sm"
                  data-active={viewMode === "after"}
                  aria-pressed={viewMode === "after"}
                  onClick={() => setViewMode("after")}
                >
                  {tr("Нейросеть", "Neural")}
                </button>

                {ZOOM_PRESETS.map((z) => {
                  const active = Math.abs(zoom - z) < 0.1;
                  return (
                    <button
                      key={z}
                      type="button"
                      className="seg-btn seg-btn-sm"
                      data-active={active}
                      aria-pressed={active}
                      onClick={() => applyZoomPreset(z)}
                    >
                      {z === 1 ? tr("Вписать", "Fit") : `×${z}`}
                    </button>
                  );
                })}

                <button
                  type="button"
                  className="seg-btn seg-btn-sm"
                  data-active={crispSource}
                  aria-pressed={crispSource}
                  onClick={() => setCrispSource((v) => !v)}
                >
                  {tr("Пиксели 1:1", "1:1 Pixels")}
                </button>
              </div>

              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={() => void exitFullscreen()}
              >
                <MinimizeIcon />
                <span>{tr("Закрыть (Esc)", "Close (Esc)")}</span>
              </button>
            </div>

            <div className="preview-fs-body">
              <PreviewViewport
                frame={displayFrame}
                sourceRatio={sourceRatio}
                sourceStill={still?.path === activeMedia.path && still.sec === clamp(sec, 0, maxSeekSec) ? still.url : null}
                sourceTimecode={previewTimecode(sec)}
                diffUrl={diffUrl}
                loading={loading}
                srcLabel={srcLabel}
                outLabel={outLabel}
                viewMode={viewMode}
                splitPct={splitPct}
                setSplitPct={setSplitPct}
                zoom={zoom}
                setZoom={setZoom}
                pan={pan}
                setPan={setPan}
                crispSource={crispSource && !pinnedA}
                loupeEnabled={loupeEnabled}
                isFullscreen={true}
                onToggleFullscreen={toggleFullscreen}
              />
            </div>

            <div className="preview-fs-foot">
              <div className="slider-row" style={{ flex: 1, minWidth: "240px" }}>
                {!activeMedia.is_image && (
                  <>
                    <button
                      type="button"
                      className="seg-btn seg-btn-sm"
                      disabled={loading}
                      onClick={() => {
                        const t = Math.max(0, Math.round((sec - 1) * 10) / 10);
                        setSec(t);
                        void renderPreview(t);
                      }}
                    >
                      {tr("−1 с", "−1 s")}
                    </button>
                    <input
                      type="range"
                      className="range-input"
                      aria-label={tr("Позиция времени в полном экране", "Fullscreen timestamp")}
                      min={0}
                      max={Math.max(0.1, maxSeekSec)}
                      step={0.5}
                      value={Math.min(sec, maxSeekSec)}
                      onChange={(e) => setSec(Number(e.target.value))}
                    />
                    <span className="field-val" style={{ whiteSpace: "nowrap" }}>
                      {formatDurationMs(sec * 1000, isEn)}
                    </span>
                    <button
                      type="button"
                      className="seg-btn seg-btn-sm"
                      disabled={loading}
                      onClick={() => {
                        const t = Math.min(maxSeekSec, Math.round((sec + 1) * 10) / 10);
                        setSec(t);
                        void renderPreview(t);
                      }}
                    >
                      {tr("+1 с", "+1 s")}
                    </button>
                  </>
                )}
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  disabled={loading || queueRunning}
                  onClick={() => void renderPreview(sec)}
                >
                  {loading ? tr("Обработка…", "Rendering…") : tr("Обновить кадр", "Refresh frame")}
                </button>
              </div>
              <span className="field-hint" style={{ minHeight: 0 }}>
                {tr(
                  "Тяните шторку мышью, вращайте колесо для масштаба (Esc закрывает режим)",
                  "Drag curtain with mouse, scroll wheel to zoom (Esc exits fullscreen)",
                )}
              </span>
            </div>
          </div>,
          document.body,
        )}
    </section>
  );
}
