const covers = new Set<symbol>();
const listeners = new Set<() => Promise<void> | undefined>();

export const nativePreviewOverlaySelector =
  'dialog[open], [aria-modal="true"], .hw-popover, .glass-options';

export function nativePreviewIsCovered() {
  return covers.size > 0 || document.querySelector(nativePreviewOverlaySelector) !== null;
}

export function onNativePreviewCoverChange(listener: () => Promise<void> | undefined) {
  listeners.add(listener);
  return () => { listeners.delete(listener); };
}

export function coverNativePreview() {
  const token = Symbol();
  covers.add(token);
  const hiding = [...listeners].map((listener) => listener()).filter(Boolean);
  return {
    hidden: hiding.length ? Promise.allSettled(hiding) : undefined,
    release() {
      covers.delete(token);
      for (const listener of listeners) void listener();
    },
  };
}
