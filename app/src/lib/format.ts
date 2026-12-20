import type { ChainCalc, ChainStep, FinalSize, MediaInfo, RenderSettings, StepOut } from "../types";

export function formatBytes(bytes: number | null | undefined, en = false): string {
  if (bytes == null || bytes <= 0) return en ? "0 B" : "0 Б";
  const units = en ? ["B", "KB", "MB", "GB", "TB"] : ["Б", "КБ", "МБ", "ГБ", "ТБ"];
  let v = bytes;
  let i = 0;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i += 1;
  }
  const digits = i >= 3 ? 2 : i >= 2 ? 1 : 0;
  const num = en ? v.toFixed(digits) : v.toFixed(digits).replace(".", ",");
  return `${num} ${units[i]}`;
}

export function formatDurationMs(ms: number | null | undefined, en = false): string {
  if (ms == null || ms <= 0) return en ? "n/a" : "нет";
  const totalSec = Math.round(ms / 1000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

export function formatSecs(sec: number | null | undefined, en = false): string {
  if (sec == null || !Number.isFinite(sec) || sec < 0) return en ? "n/a" : "нет";
  const total = Math.round(sec);
  if (total < 60) return en ? `${total} s` : `${total} с`;
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

/** Format exact frame-rate fraction without rounding 24000/1001 to 24. */
export function gcdInt(a: number, b: number): number {
  let x = Math.abs(Math.trunc(a));
  let y = Math.abs(Math.trunc(b));
  while (y !== 0) {
    const t = x % y;
    x = y;
    y = t;
  }
  return Math.max(1, x);
}

export function reduceFraction(num: number, den: number): [number, number] {
  const n = Math.max(1, Math.trunc(num));
  const d = Math.max(1, Math.trunc(den));
  const g = gcdInt(n, d);
  return [n / g, d / g];
}

export function formatRifeFactor(factor: number, factorDen = 1, en = false): string {
  const [n, d] = reduceFraction(factor || 2, factorDen || 1);
  if (d === 1) return `×${n}`;
  const raw = (n / d).toFixed(2).replace(/\.?0+$/, "");
  const dec = en ? raw : raw.replace(".", ",");
  return `×${dec} (${n}/${d})`;
}

export function formatFps(num: number, den: number, withFraction = true, en = false): string {
  if (!num || !den) return en ? "n/a" : "нет";
  const unit = en ? "fps" : "кадр/с";
  const [n, d] = reduceFraction(num, den);
  if (d === 1) return `${n} ${unit}`;
  const raw = (n / d).toFixed(3).replace(/0+$/, "").replace(/\.$/, "");
  const val = en ? raw : raw.replace(".", ",");
  return withFraction ? `${val} ${unit} (${n}/${d})` : `${val} ${unit}`;
}

export function middleEllipsis(str: string, maxLen = 58): string {
  if (!str || str.length <= maxLen) return str;
  const keep = Math.floor((maxLen - 1) / 2);
  return `${str.slice(0, keep)}…${str.slice(str.length - keep)}`;
}

/** Exact TypeScript mirror of Rust `sizecalc.rs` (engine's C integer rounding). */
export function roundEven(v: number): number {
  return (Math.trunc(v + 0.5)) & ~1;
}

export function parseSarLocal(sar?: string | null): [number, number] | null {
  if (!sar) return null;
  const parts = sar.trim().split(/[:/]/);
  if (parts.length !== 2) return null;
  const num = Number(parts[0]);
  const den = Number(parts[1]);
  if (!Number.isFinite(num) || !Number.isFinite(den) || num <= 0 || den <= 0 || num === den) {
    return null;
  }
  return [Math.trunc(num), Math.trunc(den)];
}

export function applySarLocal(w: number, h: number, sar?: string | null): [number, number] {
  const parsed = parseSarLocal(sar);
  if (!parsed) return [w, h];
  const [num, den] = parsed;
  if (num > den) {
    return [Math.max(2, roundEven((w * num) / den)), h];
  }
  return [w, Math.max(2, roundEven((h * den) / num))];
}

function fitBox(w: number, h: number, boxW: number, boxH: number): [number, number] {
  if (w / h > 16 / 9) {
    return [roundEven(boxW), roundEven((boxW * h) / w)];
  }
  return [roundEven((boxH * w) / h), roundEven(boxH)];
}

export function formatTimecodeInput(sec: number): string {
  if (!Number.isFinite(sec) || sec <= 0) return "0:00";
  const whole = Math.floor(sec + 1e-4);
  const frac = Math.round((sec - whole) * 10);
  const h = Math.floor(whole / 3600);
  const m = Math.floor((whole % 3600) / 60);
  const s = whole % 60;
  const pad = (n: number) => String(n).padStart(2, "0");
  const base = h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
  return frac > 0 && frac < 10 ? `${base}.${frac}` : base;
}

export function parseTimecodeInput(raw: string): number | null {
  const s = raw.trim().replace(",", ".");
  if (!s) return 0;
  if (/^\d+(\.\d+)?$/.test(s)) {
    const v = Number(s);
    return Number.isFinite(v) && v >= 0 ? v : null;
  }
  const parts = s.split(":");
  if (parts.length < 2 || parts.length > 3) return null;
  const nums = parts.map((p) => Number(p.trim()));
  if (nums.some((n) => !Number.isFinite(n) || n < 0)) return null;
  if (parts.length === 2) {
    return nums[0] * 60 + nums[1];
  }
  return nums[0] * 3600 + nums[1] * 60 + nums[2];
}

export function effectiveDurationMsLocal(
  render: RenderSettings,
  media: MediaInfo | null | undefined,
): number | null {
  const fullMs = media?.duration_ms ?? null;
  if (fullMs == null || fullMs <= 0) return null;
  if (!render.trim_enabled) return fullMs;
  const fullS = fullMs / 1000;
  const ranges=[{start_sec:render.trim_start_sec,end_sec:render.trim_end_sec},...(render.multi_trim_ranges??[])];
  const sum=ranges.reduce((total,r)=>{
    const span=(r.end_sec>0?Math.min(fullS,r.end_sec):fullS)-Math.max(0,r.start_sec);
    return total+(span>.1?span:0);
  },0);
  return Math.max(100,Math.round(sum*1000));
}

export function computeTargetVideoKbpsLocal(
  render: RenderSettings,
  media: MediaInfo | null | undefined,
): number {
  const durMs = effectiveDurationMsLocal(render, media) ?? 60_000;
  const durS = Math.max(1, durMs / 1000);
  const estAudioKbps = media?.audio_bitrate_kbps ?? 0;
  const totalKbits = Math.max(1, render.encode.target_size_mb || 50) * 8192 * 0.95;
  const vidKbps = Math.round((totalKbits - estAudioKbps * durS) / durS);
  return Math.min(500_000, Math.max(120, vidKbps));
}

export function computeChainLocal(
  sourceW: number,
  sourceH: number,
  chain: ChainStep[],
  finalSize: FinalSize,
  sar?: string | null,
  squarePixels: "off" | "before" | "after" = "off",
  scaleLookup?: Record<string, number>,
): ChainCalc {
  const [initW, initH] =
    squarePixels === "before" ? applySarLocal(sourceW, sourceH, sar) : [sourceW, sourceH];
  let w = Math.max(2, initW);
  let h = Math.max(2, initH);
  const steps: StepOut[] = [];
  for (const s of chain) {
    const inW = w;
    const inH = h;
    const height = s.resize_mode === "height" ? s.resize_height : 0;
    const factor = height !== 0 ? 100 : Math.min(200, Math.max(10, s.resize_pct || 100));
    let pw = w;
    let ph = h;
    if (factor !== 100) {
      const nw = roundEven((pw * factor) / 100);
      const nh = roundEven((ph * factor) / 100);
      if (nw >= 2 && nh >= 2) {
        pw = nw;
        ph = nh;
      }
    }
    if (height !== 0 && Math.trunc(height) !== ph) {
      [pw, ph] = fitBox(pw, ph, (height * 16) / 9, height);
    }
    const stepScale = Math.max(1, scaleLookup?.[s.model] ?? 2);
    const ow = pw * stepScale;
    const oh = ph * stepScale;
    steps.push({ in_w: inW, in_h: inH, pre_w: pw, pre_h: ph, out_w: ow, out_h: oh });
    w = ow;
    h = oh;
  }
  const modelW = w;
  const modelH = h;
  let fw = w;
  let fh = h;
  let fhArg: number | null = null;
  let fpArg: number | null = null;

  if (finalSize.mode === "source") {
    if ((initH & ~1) !== h) {
      fhArg = initH;
      fh = initH & ~1;
      fw = Math.trunc((w * fh) / h) & ~1;
    }
  } else if (finalSize.mode === "height") {
    if ((finalSize.height & ~1) !== h) {
      fhArg = finalSize.height;
      fh = finalSize.height & ~1;
      fw = Math.trunc((w * fh) / h) & ~1;
    }
  } else if (finalSize.mode === "percent") {
    if (finalSize.percent > 0 && finalSize.percent !== 100) {
      fpArg = finalSize.percent;
      fw = (Math.trunc((w * finalSize.percent) / 100) + 1) & ~1;
      fh = (Math.trunc((h * finalSize.percent) / 100) + 1) & ~1;
    }
  }

  if (squarePixels === "after" && parseSarLocal(sar)) {
    [fw, fh] = applySarLocal(fw, fh, sar);
  }

  return {
    source_w: sourceW,
    source_h: sourceH,
    steps,
    model_w: modelW,
    model_h: modelH,
    final_w: fw,
    final_h: fh,
    final_height_arg: fhArg,
    final_factor_arg: fpArg,
    final_upscales: fh > modelH,
    approximate: initW % 2 !== 0 || initH % 2 !== 0,
  };
}
