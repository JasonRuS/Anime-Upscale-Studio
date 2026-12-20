import { useId, useLayoutEffect, useRef } from "react";
import type { ReactNode } from "react";
import { StudioIcon } from "./StudioIcon";
import { coverNativePreview } from "../lib/nativePreviewCover";

export function GlassDialog({ title, closeLabel, onClose, children }: {
  title: string;
  closeLabel: string;
  onClose: () => void;
  children: ReactNode;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const heading = useId();
  useLayoutEffect(() => {
    const dialog = ref.current;
    if (!dialog) return;
    let mounted = true;
    const cover = coverNativePreview();
    const show = () => { if (mounted && !dialog.open) dialog.showModal(); };
    if (cover.hidden) void cover.hidden.then(show);
    else show();
    return () => {
      mounted = false;
      if (dialog.open) dialog.close();
      cover.release();
    };
  }, []);

  return (
    <dialog ref={ref} className="glass-dialog" aria-labelledby={heading}
      onCancel={(event) => { event.preventDefault(); onClose(); }}
      onClick={(event) => {
        if (event.target !== event.currentTarget) return;
        const bounds = event.currentTarget.getBoundingClientRect();
        if (event.clientX < bounds.left || event.clientX > bounds.right || event.clientY < bounds.top || event.clientY > bounds.bottom) onClose();
      }}>
      <header className="glass-dialog-heading">
        <h2 id={heading}>{title}</h2>
        <button type="button" className="icon-btn glass-close" autoFocus aria-label={closeLabel} onClick={onClose}><StudioIcon name="x" /></button>
      </header>
      {children}
    </dialog>
  );
}
