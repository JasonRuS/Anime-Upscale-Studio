import { useEffect, useState } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { flushSettingsWrites, isTauriEnv } from "../stores/studioStore";
import { useI18n } from "../i18n";

const INTERACTIVE_SELECTOR =
  "button, a, input, select, textarea, label, [role='tab'], .no-drag";

/**
 * Initiates native Tauri window dragging on primary-button press over non-interactive
 * regions of the custom Liquid Glass titlebar, and toggles maximize on double-click.
 */
export function handleTitlebarMouseDown(e: React.MouseEvent<HTMLElement>) {
  if (e.button !== 0) return;
  const target = e.target as HTMLElement | null;
  if (target?.closest(INTERACTIVE_SELECTOR)) return;
  if (!isTauriEnv()) return;

  const win = getCurrentWindow();
  if (e.detail === 2) {
    e.preventDefault();
    void win.toggleMaximize();
  } else if (e.detail === 1) {
    void win.startDragging();
  }
}

export function WindowControls() {
  const { tr } = useI18n();
  const [maximized, setMaximized] = useState(false);

  useEffect(() => {
    if (!isTauriEnv()) {
      document.documentElement.dataset.windowMaximized = "false";
      return;
    }

    let cancelled = false;
    const win = getCurrentWindow();

    const syncMaximized = async () => {
      try {
        const isMax = await win.isMaximized();
        if (!cancelled) {
          setMaximized(isMax);
          document.documentElement.dataset.windowMaximized = isMax ? "true" : "false";
        }
      } catch {
        /* ignore window query errors during teardown */
      }
    };

    void syncMaximized();
    let unlisten: (() => void) | undefined;
    void win
      .onResized(() => {
        void syncMaximized();
      })
      .then((fn) => {
        if (cancelled) {
          fn();
        } else {
          unlisten = fn;
        }
      });

    return () => {
      cancelled = true;
      unlisten?.();
    };
  }, []);

  const handleMinimize = () => {
    if (!isTauriEnv()) return;
    void getCurrentWindow().minimize();
  };

  const handleToggleMaximize = async () => {
    if (!isTauriEnv()) {
      const next = !maximized;
      setMaximized(next);
      document.documentElement.dataset.windowMaximized = next ? "true" : "false";
      return;
    }
    try {
      const win = getCurrentWindow();
      await win.toggleMaximize();
      const isMax = await win.isMaximized();
      setMaximized(isMax);
      document.documentElement.dataset.windowMaximized = isMax ? "true" : "false";
    } catch {
      /* ignore */
    }
  };

  const handleClose = async () => {
    if (!isTauriEnv()) return;
    await flushSettingsWrites();
    void getCurrentWindow().close();
  };

  return (
    <div className="caption-cluster no-drag" role="group" aria-label={tr("Управление окном", "Window controls")}>
      <button
        type="button"
        className="caption-btn"
        onClick={handleMinimize}
        aria-label={tr("Свернуть окно", "Minimize window")}
        title={tr("Свернуть", "Minimize")}
      >
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path
            d="M2.25 6.25h7.5"
            stroke="currentColor"
            strokeWidth="1.35"
            strokeLinecap="round"
          />
        </svg>
      </button>

      <button
        type="button"
        className="caption-btn"
        onClick={() => void handleToggleMaximize()}
        aria-label={
          maximized
            ? tr("Восстановить размер окна", "Restore window size")
            : tr("Развернуть окно", "Maximize window")
        }
        title={maximized ? tr("Восстановить", "Restore") : tr("Развернуть", "Maximize")}
      >
        {maximized ? (
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <rect
              x="1.75"
              y="3.5"
              width="6.5"
              height="6.5"
              rx="1.2"
              stroke="currentColor"
              strokeWidth="1.3"
            />
            <path
              d="M3.75 3.5V2.65c0-.5.4-.9.9-.9h4.7c.5 0 .9.4.9.9v4.7c0 .5-.4.9-.9.9H8.25"
              stroke="currentColor"
              strokeWidth="1.3"
              strokeLinecap="round"
            />
          </svg>
        ) : (
          <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <rect
              x="2"
              y="2"
              width="8"
              height="8"
              rx="1.4"
              stroke="currentColor"
              strokeWidth="1.35"
            />
          </svg>
        )}
      </button>

      <button
        type="button"
        className="caption-btn caption-btn-close"
        onClick={handleClose}
        aria-label={tr("Закрыть приложение", "Close application")}
        title={tr("Закрыть", "Close")}
      >
        <svg width="12" height="12" viewBox="0 0 12 12" fill="none" aria-hidden="true">
          <path
            d="M2.5 2.5l7 7M9.5 2.5l-7 7"
            stroke="currentColor"
            strokeWidth="1.4"
            strokeLinecap="round"
          />
        </svg>
      </button>
    </div>
  );
}
