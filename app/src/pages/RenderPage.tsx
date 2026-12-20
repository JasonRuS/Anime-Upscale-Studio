import {PanelDeck} from "../components/PanelDeck";
import {Splitter} from "../components/Desk";
import { GlassSelect } from "../components/GlassSelect";
import { lazy, Suspense, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open, save } from "@tauri-apps/plugin-dialog";
import { SourceSection } from "../components/SourceSection";
import { SummaryPanel } from "../components/SummaryPanel";
import { isTauriEnv, keepExportSettings, normalizeRenderSettings, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import type { PlanTarget, Profile } from "../types";
import { WizardDisclosure } from "../components/WizardDisclosure";
import { RenderProbe } from "../components/RenderProbe";
import "../styles/render-wizard.css";

const WizardImage = lazy(() => import("../components/WizardImage").then(({ WizardImage }) => ({ default: WizardImage })));
const PreviewSection = lazy(() => import("../components/PreviewSection").then(({ PreviewSection }) => ({ default: PreviewSection })));

const issueDestinations = {
  source: [0, "sec-source-title"], trim: [0, "trim-start-input"],
  models: [1, "sec-model-title"], frames: [1, "sec-frames-title"],
} as const;
const exportIssues = {
  encoder: "encoder-select", color: "pixfmt-select", container: "wizard-container",
  quality: "wizard-quality",
  destination: "output-dir-input",
} as const;

function WizardJump({ target }: { target?: { id: string } }) {
  useLayoutEffect(() => {
    if (!target) return;
    const element = document.getElementById(target.id) ?? document.getElementById("wizard-step-title");
    if (!element) return;
    for (let parent = element.parentElement; parent; parent = parent.parentElement) {
      if (parent instanceof HTMLDetailsElement) parent.open = true;
    }
    if (!element.matches("a, button, input, select, textarea, [tabindex]")) element.tabIndex = -1;
    element.focus({ preventScroll: true });
    element.scrollIntoView({ block: "start" });
  }, [target]);
  return null;
}

function StepLoading() {
  return <div className="panel panel-body skeleton-stack" aria-busy="true"><div className="skeleton-line" /><div className="skeleton-line" /></div>;
}

const steps = [
  { title: ["Источник", "Source"], hint: ["Добавьте файлы и выберите, что обработать.", "Add your files and choose what to process."] },
  { title: ["Изображение", "Image"], hint: ["Выберите размер кадра и плавность движения.", "Choose the frame size and motion smoothness."] },
  { title: ["Проверка", "Review"], hint: ["Сравните кадр до и после обработки и проверьте параметры задания.", "Compare the before and after frames and review the job settings."] },
] as const;

export function RenderPage() {
  const { tr } = useI18n();
  const [mode,setMode] = useState(() => localStorage.getItem("aus.workspace") || "Smart");
  const smart = mode === "Smart";
  const switchMode = (next:string) => {
    localStorage.setItem("aus.workspace",next);
    setMode(next);
  };
  const profiles = useStudioStore((s) => s.profiles);
  const render = useStudioStore((s) => s.render);
  const media = useStudioStore((s) => s.media);
  const hardware = useStudioStore((s) => s.hardware);
  const updateRender = useStudioStore((s) => s.updateRender);
  const resetRenderDefaults = useStudioStore((s) => s.resetRenderDefaults);
  const saveProfile = useStudioStore((s) => s.saveProfile);
  const deleteProfile = useStudioStore((s) => s.deleteProfile);
  const setProfilesList = useStudioStore((s) => s.setProfilesList);

  const [selectedProfile, setSelectedProfile] = useState("");
  const [appliedJson, setAppliedJson] = useState("");
  const [savingMode, setSavingMode] = useState(false);
  const [includeExport, setIncludeExport] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);
  const [newName, setNewName] = useState("");
  const [barMsg, setBarMsg] = useState<string | null>(null);
  const [probeBusy, setProbeBusy] = useState(false);
  const step = useStudioStore((s) => s.wizardStep);
  const setStep = useStudioStore((s) => s.setWizardStep);
  const setTab = useStudioStore((s) => s.setTab);
  const openSettingsPage = useStudioStore((s) => s.openSettingsPage);
  const setSelectedIdx = useStudioStore((s) => s.setSelectedIdx);
  const [visited, setVisited] = useState(() => new Set([0, step]));
  const [jump, setJump] = useState<{ id: string }>();
  const stepHeading = useRef<HTMLHeadingElement>(null);
  const focusStep = useRef(false);

  useLayoutEffect(() => {
    if (focusStep.current) {
      stepHeading.current?.focus({ preventScroll: true });
      window.scrollTo({ top: 0 });
      focusStep.current = false;
    }
  }, [step]);

  const goTo = (next: number, target?: string) => {
    if (smart) switchMode("Studio");
    focusStep.current = !target && step !== next;
    setJump(target ? { id: target } : undefined);
    if (!visited.has(next)) setVisited(new Set([...visited, next]));
    setStep(next);
  };

  const editIssue = (target: PlanTarget, input?: string) => {
    const index = media.findIndex((file) => file.path === input);
    if (index >= 0) setSelectedIdx(index);
    if (target === "components" || target === "backend") {
      setTab(target === "components" ? "components" : "settings");
      return;
    }
    if (target in exportIssues) {
      openSettingsPage("export", exportIssues[target as keyof typeof exportIssues]);
    } else {
      const [destination, id] = issueDestinations[target as keyof typeof issueDestinations];
      goTo(destination, id);
    }
  };

  useLayoutEffect(() => {
    const root = document.querySelector(".render-wizard");
    if (mode !== "Expert" || !root) return;
    const opened = new Set<HTMLDetailsElement>();
    function expand() {
      root?.querySelectorAll<HTMLDetailsElement>(".wizard-disclosure").forEach(d => {
        if (!d.open && !opened.has(d)) { d.open = true; opened.add(d); }
      });
    }
    expand();
    const observer = new MutationObserver(expand);
    observer.observe(root, { childList: true, subtree: true });
    return () => { observer.disconnect(); opened.forEach(d => { d.open = false; }); };
  },[mode]);

  const currentRenderJson = JSON.stringify(render);
  const effectiveSelected =
    selectedProfile &&
    profiles.some((p) => p.name === selectedProfile) &&
    (!appliedJson || appliedJson === currentRenderJson)
      ? selectedProfile
      : "";

  const applyProfile = (name: string) => {
    setConfirmDelete(false);
    if (!name) {
      setSelectedProfile("");
      setAppliedJson("");
      return;
    }
    const found = profiles.find((p) => p.name === name);
    if (found) {
      const preset = normalizeRenderSettings(found.render, media, hardware.encoders);
      const next = includeExport ? preset : keepExportSettings(preset, render);
      setSelectedProfile(name);
      setAppliedJson(JSON.stringify(next));
      updateRender(() => next, includeExport);
    }
  };

  const handleSaveProfile = async () => {
    const trimmed = newName.trim();
    if (!trimmed) return;
    await saveProfile(trimmed);
    setSelectedProfile(trimmed);
    setAppliedJson(JSON.stringify(render));
    setNewName("");
    setSavingMode(false);
  };

  const activeProfObj = profiles.find((p) => p.name === effectiveSelected);

  const flashMsg = (m: string) => {
    setBarMsg(m);
    setTimeout(() => setBarMsg((cur) => (cur === m ? null : cur)), 3200);
  };

  const handleExportProfileJson = async () => {
    const prof: Profile = {
      name: activeProfObj?.name || tr("Мой профиль", "Custom Profile"),
      builtin: false,
      render,
    };
    if (!isTauriEnv()) {
      flashMsg(tr("Профиль готов к экспорту (.json)", "Profile ready for .json export"));
      return;
    }
    try {
      const target = await save({
        title: tr("Экспортировать профиль в .json", "Export profile to .json"),
        defaultPath: `${prof.name.replace(/[<>:"/\\|?*]/g, "_")}.json`,
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (!target) return;
      await invoke("export_profile_json", { path: target, profile: prof });
      flashMsg(tr("Профиль сохранён в .json", "Profile exported to .json"));
    } catch (e) {
      flashMsg(String(e));
    }
  };

  const handleImportProfileJson = async () => {
    if (!isTauriEnv()) return;
    try {
      const picked = await open({
        multiple: false,
        title: tr("Импортировать профиль из .json", "Import profile from .json"),
        filters: [{ name: "JSON", extensions: ["json"] }],
      });
      if (typeof picked !== "string") return;
      const list = await invoke<Profile[]>("import_profile_json", { path: picked });
      setProfilesList(list);
      const last = list.filter((p) => !p.builtin).slice(-1)[0];
      if (last) {
        const preset = normalizeRenderSettings(last.render, media, hardware.encoders);
        const norm = includeExport ? preset : keepExportSettings(preset, render);
        setSelectedProfile(last.name);
        setAppliedJson(JSON.stringify(norm));
        updateRender(() => norm, includeExport);
      }
      flashMsg(tr("Профиль импортирован", "Profile imported"));
    } catch (e) {
      flashMsg(String(e));
    }
  };

  const handleExportBat = async () => {
    if (!isTauriEnv()) {
      flashMsg(tr("Скрипт .bat сформирован", "Batch .bat script generated"));
      return;
    }
    try {
      const target = await save({
        title: tr("Сохранить скрипт пакетного CLI-запуска (.bat)", "Save CLI batch script (.bat)"),
        defaultPath: "upscale_batch.bat",
        filters: [{ name: "Windows Batch", extensions: ["bat", "cmd"] }],
      });
      if (!target) return;
      await invoke("export_bat_file", {
        path: target,
        render,
        profileName: activeProfObj && !activeProfObj.builtin ? activeProfObj.name : null,
        inputs: media.map((m) => m.path),
      });
      flashMsg(tr("Скрипт .bat сохранён", "Batch .bat script saved"));
    } catch (e) {
      flashMsg(String(e));
    }
  };

  return (
    <div className="render-wizard" data-mode={mode}>
      <header className="wizard-header">
        <div className="workbench-bar">
          <h1>{smart ? tr("Быстрая обработка","Quick render") : tr("Мастер рендера","Render wizard")}</h1>
          <div className="workbench-modes" role="group" aria-label={tr("Режим работы","Workspace mode")}>
            {["Smart","Studio","Expert"].map(name => <button key={name} type="button" aria-pressed={name===mode}
              onClick={() => { setJump(undefined); switchMode(name); }}>{name}</button>)}
          </div>
        </div>
        {!smart && <>
        <nav aria-label={tr("Шаги мастера", "Wizard steps")}>
          <ol className="wizard-steps">
            {steps.map(({ title }, index) => (
              <li key={title[1]}>
                <button
                  type="button"
                  aria-current={index === step ? "step" : undefined}
                  data-past={index < step}
                  onClick={() => goTo(index)}
                >
                  <span className="wizard-step-count" aria-hidden="true">{index + 1}</span>
                  <span className="wizard-step-name">{tr(title[0], title[1])}</span>
                </button>
              </li>
            ))}
          </ol>
        </nav></>}
      </header>
      <div className="render-grid">
        <section className="render-main" aria-label={smart ? tr("Быстрая обработка","Quick render") : undefined} aria-labelledby={smart ? undefined : "wizard-step-title"}>
          <div className="wizard-step-heading" hidden={smart}>
            <h2 id="wizard-step-title" ref={stepHeading} tabIndex={-1}>{tr(steps[step].title[0], steps[step].title[1])}</h2>
            <p>{tr(steps[step].hint[0], steps[step].hint[1])}</p>
          </div>
          <div className="wizard-step-content" hidden={!smart && step !== 0}>
            <SourceSection smart={smart} onReview={() => goTo(2, "frame-review")} />
            <div hidden={smart}>
            <WizardDisclosure title={tr("Профили обработки", "Processing profiles")} hint={effectiveSelected || undefined}>
        <section className="panel" aria-labelledby="render-page-h1">
          <div className="panel-head" style={{ borderBottom: "none" }}>
            <div className="slider-row" style={{ flex: 1, minWidth: "240px", flexWrap: "wrap" }}>
              <h1 id="render-page-h1" className="panel-title" style={{ whiteSpace: "nowrap" }}>
                {tr("Профиль", "Profile")}
              </h1>
              <div className="select-wrap" style={{ maxWidth: "360px" }}>
                <GlassSelect
                  aria-label={tr("Профиль настроек", "Settings profile")}
                  value={effectiveSelected}
                  onValueChange={(value) => applyProfile(value)}
                >
                  <option value="">
                    {tr("Пользовательские параметры", "Custom settings")}
                  </option>
                  {profiles.map((p) => (
                    <option key={p.name} value={p.name}>
                      {p.name}
                    </option>
                  ))}
                </GlassSelect>
              </div>
              {activeProfObj && !activeProfObj.builtin && (
                confirmDelete ? (
                  <div className="seg-row">
                    <button
                      type="button"
                      className="btn btn-secondary btn-sm"
                      onClick={() => {
                        void deleteProfile(activeProfObj.name);
                        setSelectedProfile("");
                        setConfirmDelete(false);
                      }}
                    >
                      {tr("Подтвердить удаление", "Confirm delete")}
                    </button>
                    <button
                      type="button"
                      className="btn btn-ghost btn-sm"
                      onClick={() => setConfirmDelete(false)}
                    >
                      {tr("Отмена", "Cancel")}
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => setConfirmDelete(true)}
                  >
                    {tr("Удалить", "Delete")}
                  </button>
                )
              )}
            </div>

            <div className="seg-row">
              {savingMode ? (
                <>
                  <input
                    type="text"
                    className="control"
                    style={{ width: "200px" }}
                    placeholder={tr("Название профиля", "Profile name")}
                    value={newName}
                    onChange={(e) => setNewName(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void handleSaveProfile();
                    }}
                  />
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={() => void handleSaveProfile()}
                  >
                    {tr("Сохранить", "Save")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => setSavingMode(false)}
                  >
                    {tr("Отмена", "Cancel")}
                  </button>
                </>
              ) : (
                <>
                  <button
                    type="button"
                    className="btn btn-secondary btn-sm"
                    onClick={() => setSavingMode(true)}
                  >
                    {tr("Сохранить профиль", "Save profile")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => void handleExportProfileJson()}
                    title={tr("Сохранить текущие настройки рендера в .json файл", "Export current render settings to a .json file")}
                  >
                    {tr("Экспорт .json", "Export .json")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => void handleImportProfileJson()}
                    title={tr("Загрузить профиль из .json файла", "Import a profile from a .json file")}
                  >
                    {tr("Импорт .json", "Import .json")}
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => void handleExportBat()}
                    title={tr("Сгенерировать .bat скрипт для консольного запуска (--cli)", "Generate a .bat script for unattended CLI batch runs (--cli)")}
                  >
                    {tr("Экспорт .bat", "Export .bat")}
                  </button>
                </>
              )}
              <button
                type="button"
                className="btn btn-ghost btn-sm"
                onClick={() => {
                  setSelectedProfile("");
                  setConfirmDelete(false);
                  resetRenderDefaults();
                }}
              >
                {tr("Сбросить", "Reset")}
              </button>
            </div>
          </div>
          <div className="panel-body">
            <label className="check-row">
              <input type="checkbox" role="switch" className="switch-control" checked={includeExport} onChange={(e) => setIncludeExport(e.target.checked)} />
              <span>{tr("Применять параметры экспорта из профиля", "Apply export settings from profiles")}</span>
            </label>
          </div>
          {barMsg && (
            <div className="panel-body" style={{ paddingTop: 0 }}>
              <div className="notice notice-ok" role="status">
                <span>{barMsg}</span>
              </div>
            </div>
          )}
        </section>
            </WizardDisclosure>
            <WizardJump target={!smart && step === 0 ? jump : undefined} /></div>
          </div>
          {visited.has(1) && <div className="wizard-step-content" hidden={smart || step !== 1}>
            <Suspense fallback={<StepLoading />}><WizardImage /><WizardJump target={step === 1 ? jump : undefined} /></Suspense>
          </div>}
          {visited.has(2) && <div className="wizard-step-content" hidden={smart || step !== 2}>
            <PanelDeck name="review" labels={[tr("Пробный рендер","Trial render"),tr("Предпросмотр","Preview")]}>
            <RenderProbe busy={probeBusy} onBusyChange={setProbeBusy} />
            <Suspense fallback={<StepLoading />}><PreviewSection active={!smart && step === 2 && !probeBusy} />
              <WizardJump target={!smart && step === 2 ? jump : undefined} />
            </Suspense>
            </PanelDeck>
          </div>}
        </section>
        {(!smart || media.length > 0) && <Splitter/>}
        {(!smart || media.length > 0) && <SummaryPanel smart={smart} step={smart ? 2 : step} onEdit={goTo} onIssue={editIssue} />}
      </div>
    </div>
  );
}
