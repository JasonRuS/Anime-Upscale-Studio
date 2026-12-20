import { Children, isValidElement, useId, useLayoutEffect, useRef, useState } from "react";
import type { ButtonHTMLAttributes, KeyboardEvent, ReactNode } from "react";
import { ChevronDownIcon } from "./Icons";
import { OpticArt } from "./Optics";
import { coverNativePreview } from "../lib/nativePreviewCover";

type Props = Omit<ButtonHTMLAttributes<HTMLButtonElement>, "value" | "onChange"> & {
  value: string | number;
  onValueChange: (value: string) => void;
};

interface Choice {
  value: string;
  label: string;
  disabled: boolean;
  group?: string;
  meta?: string;
  artwork?: string;
}

function optionText(node: ReactNode): string {
  if (typeof node === "string" || typeof node === "number") return String(node);
  if (isValidElement<{ children?: ReactNode }>(node)) return optionText(node.props.children);
  return Array.isArray(node) ? node.map(optionText).join("") : "";
}

function readOptions(children: ReactNode, group?: string, disabled = false): Choice[] {
  return Children.toArray(children).flatMap((node) => {
    if (!isValidElement<{ value?: string | number; label?: string; disabled?: boolean; children?: ReactNode; "data-meta"?: string; "data-optic"?: string }>(node)) return [];
    if (node.type !== "option") return readOptions(node.props.children, node.props.label ?? group, disabled || !!node.props.disabled);
    const label = node.props.label ?? optionText(node.props.children);
    return [{ value: String(node.props.value ?? label), label, group, meta: node.props["data-meta"],
      artwork: node.props["data-optic"], disabled: disabled || !!node.props.disabled }];
  });
}

export function GlassSelect({ value, onValueChange, children, className = "", disabled, ...props }: Props) {
  const popupId = useId();
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const popup = useRef<HTMLDivElement>(null);
  const search = useRef({ text: "", at: 0 });
  const [open, setOpen] = useState(false);
  const [active, setActive] = useState(-1);
  const choices = readOptions(children);
  const selected = choices.findIndex((option) => option.value === String(value));
  const available = choices.flatMap((option, i) => option.disabled ? [] : [i]);

  useLayoutEffect(() => {
    const menu = popup.current;
    const anchor = trigger.current;
    if (!open || !menu || !anchor) return;
    let mounted = true;
    const cover = coverNativePreview();
    const position = () => {
      const rect = anchor.getBoundingClientRect();
      const pad = 12;
      const vw = document.documentElement.clientWidth;
      const vh = document.documentElement.clientHeight;
      const below = vh - rect.bottom - pad;
      const above = rect.top - pad;
      const up = below < 240 && above > below;
      const width = Math.min(vw - 2 * pad, Math.max(rect.width, 268));
      menu.style.width = `${width}px`;
      menu.style.maxHeight = `${Math.max(32, Math.min(364, (up ? above : below) - 6))}px`;
      menu.style.left = `${Math.min(vw - width - pad, Math.max(pad, rect.left))}px`;
      menu.style.top = `${up ? Math.max(pad, rect.top - menu.offsetHeight - 6) : rect.bottom + 6}px`;
      menu.dataset.placement = up ? "above" : "below";
    };
    const outside = (event: PointerEvent) => {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false);
    };
    const reposition = (event: Event) => {
      if (event.target === menu) return;
      position();
    };
    const show = () => {
      if (!mounted) return;
      menu.showPopover?.();
      position();
      menu.querySelector('[data-active="true"]')?.scrollIntoView({ block: "nearest" });
    };
    if (cover.hidden) void cover.hidden.then(show);
    else show();
    document.addEventListener("pointerdown", outside, true);
    window.addEventListener("resize", position);
    window.addEventListener("scroll", reposition, true);
    return () => {
      mounted = false;
      document.removeEventListener("pointerdown", outside, true);
      window.removeEventListener("resize", position);
      window.removeEventListener("scroll", reposition, true);
      if (menu.isConnected && typeof menu.showPopover === "function" && menu.matches(":popover-open")) menu.hidePopover();
      cover.release();
    };
  }, [open]);

  useLayoutEffect(() => {
    if (!open || active < 0) return;
    document.getElementById(`${popupId}-${active}`)?.scrollIntoView({ block: "nearest" });
  }, [active, open, popupId]);

  function show() {
    setActive(available.includes(selected) ? selected : available[0] ?? -1);
    setOpen(true);
  }

  function choose(index: number) {
    const choice = choices[index];
    if (!choice || choice.disabled) return;
    setOpen(false);
    onValueChange(choice.value);
    trigger.current?.focus({ preventScroll: true });
  }

  function onKeyDown(event: KeyboardEvent<HTMLButtonElement>) {
    const key = event.key;
    if (key === "Escape" && open) {
      event.preventDefault();
      event.stopPropagation();
      setOpen(false);
      return;
    }
    if (key === "Tab") {
      setOpen(false);
      return;
    }
    if (key === "Enter" || key === " ") {
      event.preventDefault();
      if (open) choose(active);
      else show();
      return;
    }
    if (["ArrowDown", "ArrowUp", "Home", "End"].includes(key)) {
      event.preventDefault();
      if (!open) show();
      if (!available.length) return;
      const index = available.indexOf(open ? active : selected);
      const offset = key === "ArrowDown" ? 1 : -1;
      const next = key === "Home" ? 0 : key === "End" ? available.length - 1
        : index < 0 ? (offset > 0 ? 0 : available.length - 1)
          : Math.min(Math.max(0, index + offset), available.length - 1);
      setActive(available[next]);
      return;
    }
    if (key.length !== 1 || event.ctrlKey || event.metaKey || event.altKey) return;
    const now = performance.now();
    const text = (now - search.current.at < 650 ? search.current.text : "") + key.toLocaleLowerCase();
    search.current = { text, at: now };
    const match = available.find((index) => choices[index].label.toLocaleLowerCase().startsWith(text));
    if (match !== undefined) {
      event.preventDefault();
      setOpen(true);
      setActive(match);
    }
  }

  return (
    <div className="glass-select" ref={root}>
      <button {...props} type="button" ref={trigger} role="combobox" aria-haspopup="listbox"
        aria-expanded={open} aria-controls={open ? popupId : undefined}
        aria-activedescendant={open && active >= 0 ? `${popupId}-${active}` : undefined}
        className={`control glass-select-trigger ${className}`} disabled={disabled}
        onClick={() => open ? setOpen(false) : show()} onKeyDown={onKeyDown}
        onBlur={() => setOpen(false)}>
        <span className="glass-select-label">
          {choices[selected]?.artwork && <OpticArt key={choices[selected].artwork} name={choices[selected].artwork} />}
          <span>{choices[selected]?.label ?? String(value)}</span>
        </span>
        {choices[selected]?.meta && <small className="glass-option-meta">{choices[selected].meta}</small>}
        <ChevronDownIcon />
      </button>
      {open && (
        <div className="glass-options" id={popupId} ref={popup} popover="manual" role="listbox"
          aria-label={props["aria-label"]} aria-labelledby={props["aria-labelledby"] ?? (props["aria-label"] ? undefined : props.id)}>
          {choices.map((option, index) => (
            <div key={option.value} role="presentation">
              {option.group && option.group !== choices[index - 1]?.group && (
                <div className="glass-option-group" role="presentation">{option.group}</div>
              )}
              <div id={`${popupId}-${index}`} role="option" aria-selected={index === selected}
                aria-disabled={option.disabled || undefined} data-active={index === active}
                className="glass-option" onMouseDown={(event) => event.preventDefault()}
                onClick={() => choose(index)}>
                <span className="glass-select-label">
                  {option.artwork && <OpticArt name={option.artwork} />}
                  <span>{option.label}</span>
                </span>
                {option.meta && <small className="glass-option-meta">{option.meta}</small>}
                {index === selected && <span className="glass-option-mark" aria-hidden="true">✓</span>}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}
