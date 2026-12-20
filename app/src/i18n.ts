import { useCallback } from "react";
import { useStudioStore } from "./stores/studioStore";

export type UiLang = "ru" | "en";

export function detectBrowserLanguage(): UiLang {
  if (typeof navigator !== "undefined") {
    const raw = (navigator.language || "").toLowerCase();
    if (raw.startsWith("ru")) return "ru";
    if (raw.length > 0) return "en";
  }
  return "ru";
}

export function resolveUiLanguage(setting?: string, systemLang?: string): UiLang {
  if (setting === "en") return "en";
  if (setting === "ru") return "ru";
  if (systemLang === "en") return "en";
  if (systemLang === "ru") return "ru";
  return detectBrowserLanguage();
}

export function useI18n() {
  const languageSetting = useStudioStore((s) => s.settings.language);
  const systemLanguage = useStudioStore((s) => s.systemLanguage);
  const lang = resolveUiLanguage(languageSetting, systemLanguage);
  const isEn = lang === "en";
  const tr = useCallback((ru: string, en: string) => (isEn ? en : ru), [isEn]);
  return { lang, isEn, tr };
}
