import { useRef, type CSSProperties, type RefObject, type SyntheticEvent } from "react";
import { AnimatePresence, motion } from "motion/react";

const artwork = import.meta.glob<string>("../assets/optics/*.webp", {
  eager: true,
  import: "default",
  query: "?url",
});

export function OpticArt({ name, className = "" }: { name: string; className?: string }) {
  return <img className={`optic-art ${className}`} src={artwork[`../assets/optics/${name}.webp`]}
    alt="" aria-hidden="true" draggable={false} decoding="async" />;
}

export function modelOptic(name: string) {
  if (/sharp/i.test(name)) return "sharp";
  if (/compact|sd[-_ ]/i.test(name)) return "compact";
  return "balanced";
}

export function LensTransition({ optic }: { optic: string }) {
  return <div className="optic-lens-change" aria-hidden="true">
    <AnimatePresence initial={false}>
      <motion.div key={optic} initial={{ opacity: 0, scale: .8, rotate: -10 }}
        animate={{ opacity: 1, scale: 1, rotate: 0 }}
        exit={{ opacity: 0, scale: .9, rotate: 10 }} transition={{ duration: .25 }}>
        <OpticArt className="optic-model-hero" name={optic} />
      </motion.div>
    </AnimatePresence>
  </div>;
}
export function usePreviewTint(target?: RefObject<HTMLDivElement | null>) {
  const local = useRef<HTMLDivElement>(null);
  const frame = target ?? local;
  const sampled = useRef<string | null>(null);
  function sample(event: SyntheticEvent<HTMLImageElement>, key: string) {
    const image = event.currentTarget;
    if (!frame.current || (sampled.current === key && frame.current.style.getPropertyValue("--optic-tint")) || !image.naturalWidth) return;
    sampled.current = key;
    const canvas = document.createElement("canvas");
    canvas.width = canvas.height = 8;
    const ctx = canvas.getContext("2d", { willReadFrequently: true });
    if (!ctx) return;
    try {
      ctx.drawImage(image, 0, 0, 8, 8);
      const pixels = ctx.getImageData(0, 0, 8, 8).data;
      const rgb = [0, 0, 0];
      let total = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        const weight = 12 + Math.max(pixels[i], pixels[i + 1], pixels[i + 2]) -
          Math.min(pixels[i], pixels[i + 1], pixels[i + 2]);
        total += weight;
        for (let channel = 0; channel < 3; channel++) rgb[channel] += weight * pixels[i + channel];
      }
      frame.current.style.setProperty("--optic-tint", rgb.map((value) => Math.round(value / total)).join(" "));
    } catch {
      frame.current.style.removeProperty("--optic-tint");
    }
  }
  return { frame, sample };
}

export function CornerCrop({ style, label, committed = false }: { style: CSSProperties; label: string; committed?: boolean }) {
  return <div className="optic-crop" data-committed={committed} style={style} aria-hidden="true">
    {[0, 1, 2, 3].map((corner) => <OpticArt key={corner} name="crop-corner" />)}
    {label && <span className="tag num">{label}</span>}
  </div>;
}
