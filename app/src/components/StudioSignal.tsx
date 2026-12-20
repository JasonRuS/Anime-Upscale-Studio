import { useEffect, useRef } from "react";
import { StudioIcon } from "./StudioIcon";
import { useStudioStore } from "../stores/studioStore";

const fixed = <T,>(value: T) => ({ a: 0, k: value });
const animate = (start: number[], end: number[]) => ({
  a: 1,
  k: [{ t: 0, s: start, e: end, i: { x: 0.3, y: 1 }, o: { x: 0.18, y: 0 } }, { t: 29, s: end }],
});

const signalAnimation = {
  v: "5.13.0", fr: 30, ip: 0, op: 30, w: 80, h: 80, nm: "Local connection", assets: [],
  layers: [
    { ty: 4, ind: 1, ip: 0, op: 30, st: 0, sr: 1, bm: 0,
      ks: { o: animate([55], [0]), r: fixed(0), p: fixed([40, 40, 0]), a: fixed([0, 0, 0]), s: animate([38, 38, 100], [100, 100, 100]) },
      shapes: [
        { ty: "el", p: fixed([0, 0]), s: fixed([68, 68]), d: 1 },
        { ty: "st", c: fixed([1, 0.31, 0.42, 1]), o: fixed(100), w: fixed(1.6), lc: 2, lj: 2 },
      ] },
    { ty: 4, ind: 2, ip: 0, op: 30, st: 0, sr: 1, bm: 0,
      ks: { o: animate([0], [92]), r: fixed(0), p: fixed([40, 40, 0]), a: fixed([0, 0, 0]), s: animate([64, 64, 100], [100, 100, 100]) },
      shapes: [
        { ty: "el", p: fixed([0, 0]), s: fixed([56, 56]), d: 1 },
        { ty: "st", c: fixed([0.96, 0.85, 0.69, 1]), o: fixed(54), w: fixed(1), lc: 2, lj: 2 },
      ] },
  ],
};

export function StudioSignal({ name }: { name: "phone" | "queue" | "render" }) {
  const stage = useRef<HTMLDivElement>(null);
  const reduced = useStudioStore((s) => s.settings.reduced_motion);
  useEffect(() => {
    const node = stage.current;
    if (!node || reduced === "on" || (reduced === "system" && matchMedia("(prefers-reduced-motion: reduce)").matches)) return;
    let active = true;
    let cleanup: (() => void) | undefined;
    void import("lottie-web/build/player/lottie_light.js").then(({ default: lottie }) => {
      if (!active) return;
      const animation = lottie.loadAnimation({
        container: node,
        renderer: "svg",
        autoplay: true,
        loop: false,
        animationData: structuredClone(signalAnimation),
      });
      cleanup = () => animation.destroy();
    }).catch(() => { /* The phone icon remains available without the vector player. */ });
    return () => { active = false; cleanup?.(); };
  }, [reduced]);
  return <div className="studio-signal" data-signal={name} aria-hidden="true"><div ref={stage} /><StudioIcon name={name} /></div>;
}
