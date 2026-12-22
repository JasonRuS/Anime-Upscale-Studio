import { readPreference, savePreference } from "../lib/storage";
import { useEffectEvent } from "react";
import { StudioIcon } from "../components/StudioIcon";
import { GlassSelect } from "../components/GlassSelect";
import { GlassDialog } from "../components/GlassDialog";
import { OpticArt } from "../components/Optics";
import { PathLabel } from "../components/PathLabel";
import type { CSSProperties } from "react";
import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { isTauriEnv, useStudioStore } from "../stores/studioStore";
import { useI18n } from "../i18n";
import { formatBytes, middleEllipsis } from "../lib/format";
import "../styles/components-setup.css";
import type {
  ComponentStatus,
  LinkCheckItem,
  ModelInfo,
  OnnxInstallResult,
  OnnxModelReport,
  PrewarmResult,
  TrtEngineEntry,
} from "../types";

function stateBadge(c: ComponentStatus, en: boolean): { text: string; cls: string } {
  if (c.state === "busy") return { text: en ? "In progress" : "Выполняется", cls: "tag tag-gold" };
  if (c.state === "installed") return { text: en ? "Installed" : "Установлен", cls: "tag tag-ok" };
  if (c.state === "partial") return { text: en ? "Incomplete" : "Неполный набор", cls: "tag tag-warn" };
  if (c.state === "error") return { text: en ? "Error" : "Ошибка", cls: "tag tag-err" };
  return { text: en ? "Not installed" : "Не установлен", cls: "tag" };
}

function checksumBadge(c: ComponentStatus, en: boolean): { text: string; cls: string } | null {
  if (c.checksum_state === "verified") return { text: en ? "SHA-256 verified" : "SHA-256 проверена", cls: "tag tag-ok" };
  if (c.checksum_state === "mismatch") return { text: en ? "SHA-256 mismatch" : "Несовпадение SHA-256", cls: "tag tag-err" };
  return null;
}

export function ComponentsPage() {
  const { isEn, tr } = useI18n();
  const components = useStudioStore((s) => s.components);
  const models = useStudioStore((s) => s.models);
  const freeBytes = useStudioStore((s) => s.freeBytes);
  const refreshComponents = useStudioStore((s) => s.refreshComponents);
  const refreshModels = useStudioStore((s) => s.refreshModels);
  const setModelsList = useStudioStore((s) => s.setModelsList);
  const refreshHardware = useStudioStore((s) => s.refreshHardware);
  const refreshStorageStats = useStudioStore((s) => s.refreshStorageStats);
  const setTrtModalOpen = useStudioStore((s) => s.setTrtModalOpen);
  const setTab = useStudioStore((s) => s.setTab);
  const trtEngines = useStudioStore((s) => s.trtEngines);
  const setTrtEngines = useStudioStore((s) => s.setTrtEngines);
  const queueRunning = useStudioStore((s) => s.queue.running);

  const [okBanner, setOkBanner] = useState<string | null>(null);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [versions, setVersions] = useState<{name:string; current:string; latest:string|null; newer:boolean}[]>([]);
  type Release={version:string;current:string;newer:boolean;size:number;digest:string};
  const [release,setRelease]=useState<Release|null>();
  const [downloading,setDownloading]=useState(false);
  const [downloaded,setDownloaded]=useState("");
  const [autoEngine,setAutoEngine]=useState(()=>readPreference("aus.autoEngine")==="yes");
  const [engineResult,setEngineResult]=useState(()=>readPreference("aus.engineResult"));
  useEffect(()=>{
    const sync=()=>setEngineResult(readPreference("aus.engineResult"));
    window.addEventListener("aus-engine-result",sync);
    return ()=>window.removeEventListener("aus-engine-result",sync);
  },[]);
  const [auto,setAuto]=useState(()=>readPreference("aus.autoUpdates")==="yes");
  async function getUpdate(){
    if(!release?.newer || downloading)return;
    setDownloading(true);
    setErrorBanner(null);
    try {
      const file=await invoke<string>("download_studio",{version:release.version,digest:release.digest});
      setDownloaded(file);
    } catch(e) {setErrorBanner(tr("Обновление не установлено. ","Update failed. ")+String(e));}
    finally{setDownloading(false)}
  }
  useEffect(()=>{
    if(auto && isTauriEnv())void invoke<Release>("studio_release").then(setRelease).catch(()=>setRelease(null));
  },[auto]);
  const [checkingVersions, setCheckingVersions] = useState(false);
  async function checkVersions() {
    setCheckingVersions(true);
    setVersions([]);
    try {
      setDownloaded("");
      const [studio,upstream]=await Promise.all([
        invoke<Release>("studio_release").catch(()=>null),
        invoke<typeof versions>("check_upstream_versions").catch(()=>[{name:"GitHub",current:"",latest:null,newer:false}])
      ]);
      setRelease(studio);
      setVersions(upstream);
    } catch {
      setVersions([{name:"GitHub",current:"",latest:null,newer:false}]);
    } finally {
      setCheckingVersions(false);
    }
  }
  const [checkingLinks, setCheckingLinks] = useState(false);
  const [confirmRemoval, setConfirmRemoval] = useState<ComponentStatus | null>(null);
  const [removingId, setRemovingId] = useState<string | null>(null);
  const [linkResults, setLinkResults] = useState<LinkCheckItem[] | null>(null);
  const [onnxDrag, setOnnxDrag] = useState(false);
  const [onnxInstalling, setOnnxInstalling] = useState(false);
  const [onnxReports, setOnnxReports] = useState<OnnxModelReport[]>([]);
  const [warmResList, setWarmResList] = useState<string[]>(["1920x1080"]);
  const [warmModelId, setWarmModelId] = useState<string>("hd-balanced");
  const [prewarmBusy, setPrewarmBusy] = useState(false);
  const [prewarmProg, setPrewarmProg] = useState<{ label?: string; pct: number } | null>(null);

  const customModels = models.filter((m) => m.custom);

  const installOnnxPaths = async (paths: string[]) => {
    const onnxOnly = paths.filter((p) => p.toLowerCase().endsWith(".onnx"));
    if (onnxOnly.length === 0) return;
    setOnnxInstalling(true);
    setOkBanner(null);
    setErrorBanner(null);
    try {
      if (!isTauriEnv()) {
        const fakeReport: OnnxModelReport = {
          id: "custom:custom/4x_AnimeCustom_fp16",
          file_name: "4x_AnimeCustom_fp16.onnx",
          scale: 4,
          precision: "FP16",
          size_bytes: 34_200_000,
          ir_version: 9,
        };
        setOnnxReports([fakeReport]);
        setModelsList([
          ...models,
          {
            id: fakeReport.id,
            name: "4x_AnimeCustom_fp16",
            file: "custom/4x_AnimeCustom_fp16",
            scale: 4,
            kind: "upscale",
            target: "any",
            note: tr("Пользовательская ONNX (4x · FP16)", "Custom ONNX (4x · FP16)"),
            installed: true,
            custom: true,
            precision: "FP16",
            size_bytes: fakeReport.size_bytes,
          },
        ]);
        setOkBanner(
          tr(
            "ONNX-модель проверена и установлена в data/models/custom.",
            "ONNX model inspected and installed into data/models/custom.",
          ),
        );
        return;
      }
      const res = await invoke<OnnxInstallResult>("inspect_and_install_onnx", {
        sourcePaths: onnxOnly,
      });
      setOnnxReports(res.reports);
      setModelsList(res.models);
      setOkBanner(
        tr(
          `Установлено ONNX-моделей: ${res.reports.length} (готовы к выбору в шаге 02).`,
          `Installed ${res.reports.length} custom ONNX model(s) (ready in Step 02).`,
        ),
      );
    } catch (e) {
      setErrorBanner(String(e));
    } finally {
      setOnnxInstalling(false);
    }
  };

  const onDropPaths = useEffectEvent((paths: string[]) => { void installOnnxPaths(paths); });
  useEffect(() => {
    if (!isTauriEnv()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void getCurrentWebview()
      .onDragDropEvent((ev) => {
        if (disposed) return;
        if (ev.payload.type === "over" || ev.payload.type === "enter") {
          setOnnxDrag(true);
        } else if (ev.payload.type === "leave") {
          setOnnxDrag(false);
        } else if (ev.payload.type === "drop") {
          setOnnxDrag(false);
          if (ev.payload.paths.length > 0) {
            onDropPaths(ev.payload.paths);
          }
        }
      })
      .then((fn) => {
        if (disposed) fn(); else unlisten = fn;
      });
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, []);

  const handleBrowseOnnx = async () => {
    if (!isTauriEnv()) {
      await installOnnxPaths(["D:\\Models\\4x_AnimeCustom_fp16.onnx"]);
      return;
    }
    const picked = await open({
      multiple: true,
      title: tr("Выберите файлы моделей .onnx", "Select .onnx model files"),
      filters: [{ name: "ONNX Models", extensions: ["onnx"] }],
    });
    if (!picked) return;
    const list = Array.isArray(picked) ? picked : [picked];
    await installOnnxPaths(list);
  };

  const handleRemoveCustomOnnx = async (modelId: string) => {
    setErrorBanner(null);
    try {
      if (!isTauriEnv()) {
        setModelsList(models.filter((m) => m.id !== modelId));
        return;
      }
      const next = await invoke<ModelInfo[]>("remove_custom_onnx_cmd", { modelId });
      setModelsList(next);
    } catch (e) {
      setErrorBanner(String(e));
    }
  };

  useEffect(() => {
    if (!isTauriEnv()) return;
    let disposed = false;
    let unlisten: (() => void) | undefined;
    void listen<{ label?: string; pct: number; done?: boolean }>("prewarm-progress", (ev) => {
        if (disposed) return;
      if (ev.payload.done) {
        setPrewarmProg(null);
      } else {
        setPrewarmProg({ label: ev.payload.label, pct: ev.payload.pct });
      }
    }).then((fn) => {
      if (disposed) fn(); else unlisten = fn;
    });
    return () => {
      disposed = true;
      if (unlisten) unlisten();
    };
  }, []);

  const handleRefreshEngines = async () => {
    if (!isTauriEnv()) return;
    const list = await invoke<TrtEngineEntry[]>("list_trt_engines_cmd");
    setTrtEngines(list);
  };

  const handleDeleteEngine = async (targetPath: string) => {
    setErrorBanner(null);
    try {
      if (!isTauriEnv()) {
        setTrtEngines(trtEngines.filter((x) => x.path !== targetPath));
        return;
      }
      const next = await invoke<TrtEngineEntry[]>("delete_trt_engine_cmd", { targetPath });
      setTrtEngines(next);
      await refreshStorageStats();
    } catch (e) {
      setErrorBanner(String(e));
    }
  };

  const handlePrewarm = async () => {
    if (warmResList.length === 0) return;
    setPrewarmBusy(true);
    setErrorBanner(null);
    setOkBanner(null);
    try {
      if (!isTauriEnv()) {
        const fake: TrtEngineEntry = {
          file_name: `${warmModelId}_${warmResList[0]}.engine`,
          path: `data/models/${warmModelId}_${warmResList[0]}.engine`,
          size_bytes: 28_400_000,
          modified_at: "2026-12-01 14:40",
        };
        setTrtEngines([...trtEngines, fake]);
        setOkBanner(
          tr(
            `Скомпилировано заранее движков TensorRT: ${warmResList.length}.`,
            `Pre-warmed ${warmResList.length} TensorRT engine(s).`,
          ),
        );
        return;
      }
      const res = await invoke<PrewarmResult>("prewarm_trt_engines_cmd", {
        resolutions: warmResList,
        modelIds: [warmModelId],
      });
      setTrtEngines(res.engines);
      await refreshStorageStats();
      setOkBanner(res.summary);
    } catch (e) {
      setErrorBanner(String(e));
    } finally {
      setPrewarmBusy(false);
      setPrewarmProg(null);
    }
  };

  const toggleWarmRes = (r: string) => {
    setWarmResList((prev) => (prev.includes(r) ? prev.filter((x) => x !== r) : [...prev, r]));
  };

  const handleCheckLinks = async () => {
    setCheckingLinks(true);
    setErrorBanner(null);
    try {
      if (!isTauriEnv()) {
        setLinkResults([
          {
            id: "vsdrba",
            asset: "VapourSynth64-Portable-R82.zip",
            url: "https://github.com/vapoursynth/vapoursynth/releases/download/R82/VapourSynth64-Portable-R82.zip",
            ok: true,
            http_status: 206,
            remote_bytes: 31_801_679,
            error: null,
          },
          {
            id: "trt-runtime",
            asset: "trt-runtime-11.4.0.106.7z",
            url: "https://github.com/the-database/animejanai-inference",
            ok: true,
            http_status: 206,
            remote_bytes: 167_328_448,
            error: null,
          },
        ]);
        return;
      }
      const res = await invoke<LinkCheckItem[]>("check_component_links");
      setLinkResults(res);
      const bad = res.filter((r) => !r.ok).length;
      if (bad === 0) {
        setOkBanner(
          tr(
            `Доступно ссылок — ${res.length} из ${res.length}. Полная загрузка и проверка SHA-256 выполняются при установке.`,
            `${res.length}/${res.length} links reachable. Files are downloaded and verified with SHA-256 during installation.`,
          ),
        );
      } else {
        setErrorBanner(
          tr(
            `Недоступных ссылок: ${bad} из ${res.length}. Подробности в таблице ниже.`,
            `${bad} of ${res.length} download links returned an error. See details below.`,
          ),
        );
      }
    } catch (e) {
      setErrorBanner(String(e));
    } finally {
      setCheckingLinks(false);
    }
  };

  const handleVerify = async (id: string) => {
    if (!isTauriEnv()) return;
    setOkBanner(null);
    setErrorBanner(null);
    try {
      const msg = await invoke<string>("verify_component", { id });
      setOkBanner(msg);
    } catch (e) {
      setErrorBanner(String(e));
    }
  };

  const handleInstall = async (id: string) => {
    if (!isTauriEnv()) return;
    setOkBanner(null);
    setErrorBanner(null);
    try {
      await invoke("install_component", { id });
      await refreshStorageStats();
      if (id === "models" || id.startsWith("extra-")) {
        await refreshModels();
      }
      if (id === "engine" || id === "ffmpeg" || id.startsWith("trt")) {
        await refreshHardware();
      }
      setOkBanner(
        tr(
          "Компонент успешно загружен, проверен и распакован.",
          "Component downloaded, verified, and unpacked successfully.",
        ),
      );
    } catch (e) {
      setErrorBanner(String(e));
    }
  };

  const handleCancel = async (id: string) => {
    if (!isTauriEnv()) return;
    await invoke("cancel_component", { id });
  };

  const handleRemove = async (component: ComponentStatus) => {
    setConfirmRemoval(null);
    setRemovingId(component.id);
    setOkBanner(null);
    setErrorBanner(null);
    try {
      if (isTauriEnv()) {
        await invoke("remove_component", { id: component.id });
        await Promise.all([refreshComponents(), refreshStorageStats()]);
      } else {
        useStudioStore.setState(({ components }) => ({
          components: components.map((item) => item.id === component.id
            ? { ...item, can_remove: false, state: "missing", checksum_state: "unchecked", error: null }
            : item),
        }));
      }
      setOkBanner(tr("Компонент удалён", "Component removed") + " · " + component.name);
    } catch (e) {
      setErrorBanner(String(e));
    } finally {
      setRemovingId(null);
    }
  };

  const componentBusy = removingId !== null || components.some((item) => item.state === "busy");

  const core = components.filter((item) => item.category === "core");
  const missingCore = core.filter((item) => item.state !== "installed");
  const runtimeError = useStudioStore(s => s.hardware.error);
  const coreDownload = missingCore.reduce((sum, item) => sum + item.download_bytes, 0);
  const activePack = components.find((item) => item.state === "busy");
  const needsRepair = missingCore.some((item) => item.state === "partial" || item.state === "error");
  const [filter, setFilter] = useState("");
  const query = filter.trim().toLocaleLowerCase();

  const groups: { key: string; title: string; subtitle: string; items: ComponentStatus[] }[] = [
    {
      key: "core",
      title: tr("Базовые компоненты обработки", "Core Processing Components"),
      subtitle: tr(
        "AnimeJaNai v0.35.1 (CUDA, Vulkan, DirectML), FFmpeg 9.1, модели V3.1 и RIFE",
        "AnimeJaNai v0.35.1 (CUDA, Vulkan, DirectML), FFmpeg 9.1, V3.1 & RIFE models",
      ),
      items: core,
    },
    {
      key: "tensorrt",
      title: tr("Пакеты ускорения NVIDIA TensorRT", "NVIDIA TensorRT Acceleration Packs"),
      subtitle: tr(
        "Автоматически подключаются через data/components/engine/aji-runtime.json с относительными путями",
        "Automatically linked via relative paths in data/components/engine/aji-runtime.json",
      ),
      items: components.filter((c) => c.category === "tensorrt"),
    },
    {
      key: "optional",
      title: tr("Опциональные расширения", "Optional Extensions"),
      subtitle: tr(
        "Дополнительные модели и инструменты загружаются по запросу",
        "Download additional models and tools on demand",
      ),
      items: components.filter((c) => c.category === "optional"),
    },
    {
      key: "models_extra",
      title: tr(
        "Дополнительные ONNX-модели для видео, иллюстраций и манги",
        "Extra ONNX models for video, illustrations, and manga",
      ),
      subtitle: tr(
        "Приложение проверяет SHA-256 перед установкой в data/models/custom",
        "The app verifies SHA-256 before installing in data/models/custom",
      ),
      items: components.filter((c) => c.category === "models_extra"),
    },
  ];

  const visibleGroups = groups.map((group) => query ? {
    ...group, items: group.items.filter((item) =>
      [item.id, item.name, item.version, item.purpose, group.title].join(" ").toLocaleLowerCase().includes(query)),
  } : group).filter((group) => group.items.length > 0);

  return (
    <div className="studio-page catalog-page">
      <section className="catalog-heading" aria-labelledby="comp-top-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h1 id="comp-top-title">
              {tr("Компоненты", "Components")}
            </h1>
            {freeBytes != null && (
              <span className="panel-sub">
                {tr("Свободно на диске:", "Free disk space:")}{" "}
                <span className="spec-v-gold">{formatBytes(freeBytes, isEn)}</span>
              </span>
            )}
          </div>

          <div className="seg-row" style={{ flexWrap: "wrap" }}>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={checkingVersions||downloading}
              onClick={() => void checkVersions()}
            >
              {checkingVersions ? tr("Проверяем версии…", "Checking versions…") : tr("Проверить обновления", "Check for updates")}
            </button>
            <button type="button" className="btn btn-secondary btn-sm"
              disabled={checkingLinks}
              onClick={() => void handleCheckLinks()}
            >
              {checkingLinks
                ? tr("Проверка ссылок…", "Checking links…")
                : tr("Проверить ссылки", "Check download links")}
            </button>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => setTrtModalOpen(true)}
              disabled={componentBusy || prewarmBusy}
            >
              {tr("Настроить ускорение", "Set up acceleration")}
            </button>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => {
                void refreshComponents();
                void refreshModels();
                void refreshStorageStats();
              }}
            >
              {tr("Обновить список", "Refresh list")}
            </button>
          </div>
        </div>

        <label className="check-row"><input type="checkbox" checked={auto} onChange={e=>{
          setAuto(e.target.checked);savePreference("aus.autoUpdates",e.target.checked?"yes":"no");
        }}/>{tr("Проверять версию Studio при открытии компонентов","Check Studio on opening Components")}</label>
        <label className="check-row"><input type="checkbox" checked={autoEngine} onChange={e=>{
          setAutoEngine(e.target.checked);savePreference("aus.autoEngine",e.target.checked?"yes":"no");
        }}/>{tr("При запуске обновлять установленный движок до версии, проверенной для этой Studio","At startup, update the installed engine to the version verified for this Studio")}</label>
        {autoEngine&&engineResult&&<small role="status">{engineResult==="updated"?tr("Движок обновлён","Engine updated"):engineResult==="checked"?tr("Проверка движка завершена","Engine check complete"):engineResult}</small>}
        {release!==undefined && <div className="setup-readiness" role="status"><div>
          <strong>Anime Upscale Studio {release?.current}</strong>
          <p>{!release ? tr("Релиз недоступен. Проверьте подключение и доступ к GitHub.","Release unavailable. Check network and GitHub access.")
            : downloaded ? tr("SHA-256 совпала. Закройте Studio и запустите новый файл. Предыдущий EXE сохранён.","SHA-256 verified. Close Studio and launch the new file. Previous EXE retained.")
            : release.newer ? tr("Доступна версия ","Available version ")+release.version+" · "+formatBytes(release.size,isEn)
            : tr("Установлена актуальная версия","Studio is up to date")}</p>
          {downloaded && <button className="btn btn-secondary btn-sm" onClick={()=>void invoke("reveal_path",{path:downloaded})}>{tr("Показать файл","Show file")}</button>}
          {release?.newer && !downloaded && <button className="btn btn-secondary btn-sm" disabled={downloading||checkingVersions} onClick={()=>void getUpdate()}>
            {downloading?tr("Загрузка и проверка…","Downloading and verifying…"):tr("Скачать обновление Studio","Download Studio update")}
          </button>}
        </div></div>}
        {versions.length > 0 && (
          <div className="setup-readiness" role="status">
            <div>
              <strong>{tr("Проверенные версии проектов", "Reviewed project versions")}</strong>
              {versions.map(v => <p key={v.name}>
                {v.name} {v.current} · {v.latest === null ? tr("Не удалось проверить", "Check failed")
                  : v.newer ? tr("Вышла версия ", "New release ") + v.latest
                  : tr("Обновлений нет", "Up to date")}
              </p>)}
              <p>{tr("Сравнение с GitHub. Новая версия VideoJaNai может содержать те же модели. Файлы не изменены.",
                "Compared with GitHub. New VideoJaNai releases may contain the same models. No files changed.")}</p>
            </div>
          </div>
        )}
        {core.length > 0 && (
          <div className="setup-readiness">
            <div role="status">
              <strong>{activePack ? activePack.name
                : needsRepair ? tr("Восстановите базовые пакеты", "Repair the core packs")
                : missingCore.length ? tr("Установите базовые пакеты", "Install the core packs")
                : tr("Базовые пакеты установлены", "Core packs installed")}</strong>
              <p>{activePack
                ? [activePack.stage_label ?? tr("Подготовка…", "Preparing…"),
                    activePack.progress_pct == null ? "" : `${activePack.progress_pct.toFixed(0)}%`].join(" ")
                : missingCore.length
                  ? tr(`Осталось установить пакетов — ${missingCore.length}. После установки можно обрабатывать видео без интернета.`,
                      `${missingCore.length} pack(s) remaining. Once installed, you can process videos offline.`)
                  : tr("Для базовой обработки не нужны дополнительные загрузки.", "Basic processing is available offline.")}</p>
            </div>
            {!activePack && runtimeError && core.some(c => c.id === "engine" && c.state === "installed") &&
              <p role="alert">{runtimeError}</p>}
            {activePack ? (
              <button type="button" className="btn btn-secondary" onClick={() => void handleCancel(activePack.id)}>
                {tr("Отменить", "Cancel")}
              </button>
            ) : missingCore.length ? (
              <button type="button" className="btn btn-primary" disabled={componentBusy || prewarmBusy || queueRunning}
                onClick={() => setTrtModalOpen(true)}>
                {needsRepair ? tr("Восстановить", "Repair") : tr("Установить", "Install")} ({formatBytes(coreDownload, isEn)})
              </button>
            ) : (
              <button type="button" className="btn btn-secondary" onClick={() => setTab("render")}>
                {tr("К обработке", "Open render")}
              </button>
            )}
          </div>
        )}

        {(okBanner || errorBanner || linkResults) && (
          <div className="panel-body">
            {okBanner && (
              <div className="notice notice-ok" role="status">
                <span>{okBanner}</span>
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => setOkBanner(null)}>
                  {tr("Скрыть", "Dismiss")}
                </button>
              </div>
            )}
            {errorBanner && (
              <div className="notice notice-error" role="alert">
                <span>{errorBanner}</span>
                <button type="button" className="btn btn-ghost btn-sm" onClick={() => setErrorBanner(null)}>
                  {tr("Скрыть", "Dismiss")}
                </button>
              </div>
            )}
            {linkResults && (
              <div className="table-wrap" style={{ marginTop: "var(--space-2xs)" }}>
                <div className="field-head" style={{ marginBottom: "var(--space-3xs)" }}>
                  <strong style={{ fontSize: "var(--text-xs)" }}>
                    {tr("Статус зеркал загрузки компонентов", "Component Download Link Health")} (
                    {linkResults.filter((x) => x.ok).length}/{linkResults.length} OK)
                  </strong>
                  <button
                    type="button"
                    className="btn btn-ghost btn-sm"
                    onClick={() => setLinkResults(null)}
                  >
                    {tr("Закрыть таблицу", "Close")}
                  </button>
                </div>
                <table className="data-table">
                  <thead>
                    <tr>
                      <th>{tr("Пакет", "Package")}</th>
                      <th>{tr("Архив", "Asset")}</th>
                      <th>HTTP</th>
                      <th>{tr("Размер на сервере", "Remote size")}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {linkResults.map((lr, i) => (
                      <tr key={`${lr.id}-${i}`}>
                        <td className="mono-path">{lr.id}</td>
                        <td className="mono-path" title={lr.url}>
                          {middleEllipsis(lr.asset, 44)}
                        </td>
                        <td>
                          <span className={lr.ok ? "tag tag-ok num" : "tag tag-err num"}>
                            {lr.ok ? `HTTP ${lr.http_status}` : lr.error ?? `HTTP ${lr.http_status}`}
                          </span>
                        </td>
                        <td className="num">
                          {lr.remote_bytes != null ? formatBytes(lr.remote_bytes, isEn) : "-"}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>
        )}
      </section>

      {components.length > 0 && (
        <div className="setup-catalog-search">
          <label htmlFor="pack-search">{tr("Каталог пакетов", "Package catalog")}</label>
          <input id="pack-search" type="search" className="control" value={filter}
            placeholder={tr("Модель, название или версия", "Model, name or version")}
            onChange={(e) => setFilter(e.target.value)} />
          {filter && <button type="button" className="btn btn-ghost btn-sm" onClick={() => setFilter("")}>
            {tr("Очистить", "Clear")}
          </button>}
        </div>
      )}
      {components.length === 0 ? (
        <section className="panel">
          <div className="panel-body">
            <div className="empty-state">
              <div>{tr("Список компонентов ещё не загружен", "Component list not loaded yet")}</div>
              <div className="field-hint">
                {tr(
                  "Состояние пакетов и контрольные суммы SHA-256 считываются из локального манифеста приложения.",
                  "Package statuses and SHA-256 checksums are read from the embedded application manifest.",
                )}
              </div>
              <button
                type="button"
                className="btn btn-primary"
                onClick={() => void refreshComponents()}
              >
                {tr("Обновить состояние", "Refresh status")}
              </button>
            </div>
          </div>
        </section>
      ) : (
        visibleGroups.length === 0 ? (
          <p role="status">{tr("Пакеты не найдены. Проверьте название или версию.", "No matching packs. Check the name or version.")}</p>
        ) : visibleGroups.map(
          (g) =>
            g.items.length > 0 && (
              <details key={g.key} className="catalog-disclosure" open={Boolean(query)}>
                <summary>
                  <span className="optic-component" data-assembling={g.items.some((item) => item.state === "busy")}>
                    <OpticArt name={g.key === "tensorrt" ? "accelerator" : g.key === "models_extra" ? "models" : g.key === "optional" ? "extension" : "engine"} />
                  </span>
                  <span><strong>{g.title}</strong><small>{g.subtitle}</small></span>
                  <span className="catalog-status num" title={tr("Установлено из доступных", "Installed out of available")}>
                    {g.items.filter((item) => item.state === "installed").length}/{g.items.length}
                  </span>
                  {g.items.some((item) => item.state === "busy") && <span className="tag tag-gold">{tr("Выполняется", "In progress")}</span>}
                  <StudioIcon className="disclosure-arrow" name="chevron" />
                </summary>
                <div className="panel-body catalog-items">
                  {g.items.map((c, idx) => {
                    const sb = stateBadge(c, isEn);
                    const cb = checksumBadge(c, isEn);
                    return (
                      <div key={c.id} className={`catalog-component ${idx > 0 ? "ledger-row" : ""}`}
                        data-component-state={c.state}
                        style={{ "--component-fill": `${Math.min(100, Math.max(0, c.progress_pct ?? 0))}%` } as CSSProperties}>
                        <div className="field-head" style={{ flexWrap: "wrap" }}>
                          <div style={{ display: "flex", alignItems: "center", gap: "var(--space-xs)", flexWrap: "wrap" }}>
                            <span className={sb.cls}>{sb.text}</span>
                            {cb && <span className={cb.cls}>{cb.text}</span>}
                            {c.recommended && g.key === "tensorrt" && (
                              <span className="tag tag-gold">
                                {tr("Для вашей видеокарты", "For your GPU")}
                              </span>
                            )}
                            <strong style={{ fontSize: "var(--text-sm)" }}>{c.name}</strong>
                          </div>

                          <div className="seg-row">
                            {c.state === "busy" ? (
                              <button
                                type="button"
                                className="btn btn-secondary btn-sm"
                                onClick={() => void handleCancel(c.id)}
                              >
                                {tr("Отменить", "Cancel")}
                              </button>
                            ) : (
                              <>
                                {c.state === "installed" && (
                                  <button
                                    type="button"
                                    className="btn btn-secondary btn-sm"
                                    onClick={() => void handleVerify(c.id)}
                                  >
                                    {tr("Проверить SHA-256", "Verify SHA-256")}
                                  </button>
                                )}
                                <button
                                  type="button"
                                  className={
                                    c.state === "installed"
                                        ? "btn btn-ghost btn-sm"
                                        : "btn btn-secondary btn-sm"
                                  }
                                  onClick={() => void handleInstall(c.id)}
                                  disabled={queueRunning || componentBusy || prewarmBusy}
                                >
                                  {c.state === "installed"
                                    ? tr("Переустановить", "Reinstall")
                                    : c.state === "error" || c.state === "partial"
                                      ? tr("Повторить", "Retry")
                                      : tr("Установить", "Install")}
                                </button>
                                <button
                                  type="button"
                                  className="btn btn-ghost btn-sm"
                                  onClick={() => void invoke("reveal_path", { path: c.path })}
                                >
                                  {tr("Папка", "Folder")}
                                </button>
                                {(c.can_remove ?? (c.state === "installed" || c.state === "partial")) && (
                                  <button
                                    type="button"
                                    className="btn btn-ghost btn-sm component-remove"
                                    onClick={() => setConfirmRemoval(c)}
                                    disabled={queueRunning || componentBusy || prewarmBusy}
                                    title={queueRunning ? tr("Дождитесь окончания рендера", "Wait for rendering to finish") : undefined}
                                  >
                                    {removingId === c.id ? tr("Удаление…", "Removing…") : tr("Удалить", "Remove")}
                                  </button>
                                )}
                              </>
                            )}
                          </div>
                        </div>

                        <p className="field-hint" style={{ marginTop: "var(--space-2xs)" }}>
                          {c.purpose}
                        </p>

                        <div className="spec-grid" style={{ marginTop: "var(--space-xs)" }}>
                          <div className="spec-item">
                            <span className="spec-k">{tr("Версия", "Version")}</span>
                            <span className="spec-v num">{c.version}</span>
                          </div>
                          <div className="spec-item">
                            <span className="spec-k">
                              {tr("Размер архива / на диске", "Download / installed size")}
                            </span>
                            <span className="spec-v-gold">
                              {formatBytes(c.download_bytes, isEn)} / {formatBytes(c.installed_bytes, isEn)}
                            </span>
                          </div>
                          <div className="spec-item">
                            <span className="spec-k">{tr("Расположение", "Location")}</span>
                            <PathLabel path={c.path} />
                          </div>
                          <div className="spec-item">
                            <span className="spec-k">
                              {tr("Эталонная сумма архива", "Archive SHA-256")}
                            </span>
                            <span className="mono-path" title={c.sha256}>
                              {c.sha256.length > 20 ? `${c.sha256.slice(0, 16)}…` : c.sha256}
                            </span>
                          </div>
                        </div>

                        {c.state === "busy" && (
                          <div style={{ marginTop: "var(--space-xs)", display: "flex", flexDirection: "column", gap: "var(--space-3xs)" }}>
                            <div className="field-head">
                              <span className="field-hint">
                                {c.stage_label ?? tr("Выполнение…", "Working…")}
                              </span>
                              {c.progress_pct != null && (
                                <span className="field-val">{c.progress_pct.toFixed(0)}%</span>
                              )}
                            </div>
                            <div className="progress-track">
                              {c.progress_pct != null ? (
                                <div
                                  className="progress-bar-scale"
                                  style={{ transform: `scaleX(${Math.max(0.02, c.progress_pct / 100)})` }}
                                />
                              ) : (
                                <div className="progress-indeterminate" />
                              )}
                            </div>
                          </div>
                        )}

                        {c.error && (
                          <div className="notice notice-error" style={{ marginTop: "var(--space-xs)" }} role="alert">
                            <span>{c.error}</span>
                          </div>
                        )}
                      </div>
                    );
                  })}
                </div>
              </details>
            ),
        )
      )}
      {/* Feature #45: Custom .onnx Drag-and-Drop Inspector & Installer */}
      <details className="catalog-disclosure catalog-tools">
        <summary><span className="optic-component"><OpticArt name="models" /></span><span><strong>{tr("Свои модели ONNX", "Custom ONNX models")}</strong><small>{tr("Импорт и установленные пользовательские модели", "Import and manage custom models")}</small></span><StudioIcon className="disclosure-arrow" name="chevron" /></summary>
      <section className="panel" aria-labelledby="custom-onnx-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h2 id="custom-onnx-title" className="panel-title">
              {tr("Инспектор и установка своих моделей (.onnx)", "Custom .onnx Model Inspector & Installer")}
            </h2>
            <span className="panel-sub">
              {tr(
                "Автоопределение кратности (1×..4×), точности (FP16 / FP32 / FP8) и версии ONNX IR",
                "Auto-detects scale (1×..4×), precision (FP16 / FP32 / FP8), and ONNX IR version",
              )}
            </span>
          </div>
          <div className="seg-row">
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              disabled={onnxInstalling}
              onClick={() => void handleBrowseOnnx()}
            >
              {onnxInstalling
                ? tr("Проверка .onnx…", "Inspecting .onnx…")
                : tr("Импортировать .onnx модель", "Import .onnx model")}
            </button>
          </div>
        </div>
        <div className="panel-body">
          <div
            className="dropzone"
            data-drag={onnxDrag}
            style={{ minHeight: "88px", padding: "var(--space-sm)" }}
            onDragOver={(e) => {
              e.preventDefault();
              setOnnxDrag(true);
            }}
            onDragLeave={() => setOnnxDrag(false)}
            onDrop={(e) => {
              e.preventDefault();
              setOnnxDrag(false);
            }}
          >
            <div>
              <div className="dropzone-title" style={{ fontSize: "var(--text-sm)" }}>
                {tr(
                  "Перетащите любой файл .onnx (OpenModelDB / AnimeJaNai / MangaJaNai) в это поле",
                  "Drag & drop any .onnx model file (OpenModelDB / AnimeJaNai / MangaJaNai) here",
                )}
              </div>
              <div className="field-hint">
                {tr(
                  "Модель копируется в портативную папку data/models/custom и сразу появляется в цепочке апскейла.",
                  "Copied cleanly into portable data/models/custom and immediately available in Step 02.",
                )}
              </div>
            </div>
          </div>

          {onnxReports.length > 0 && (
            <div className="seg-row" style={{ flexWrap: "wrap", marginTop: "var(--space-xs)" }}>
              {onnxReports.map((r) => (
                <span key={r.id} className="tag tag-ok num">
                  {r.file_name}: {r.scale}× · {r.precision} · IR v{r.ir_version} (
                  {formatBytes(r.size_bytes, isEn)})
                </span>
              ))}
            </div>
          )}

          {customModels.length > 0 && (
            <div className="table-wrap" style={{ marginTop: "var(--space-xs)" }}>
              <table className="data-table">
                <thead>
                  <tr>
                    <th>{tr("Установленная модель", "Installed custom model")}</th>
                    <th>{tr("Масштаб", "Scale")}</th>
                    <th>{tr("Точность", "Precision")}</th>
                    <th>{tr("Размер", "Size")}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {customModels.map((cm) => (
                    <tr key={cm.id}>
                      <td className="mono-path">{cm.name}</td>
                      <td className="num">{cm.scale}×</td>
                      <td>
                        <span className="tag tag-gold num">{cm.precision ?? "FP16"}</span>
                      </td>
                      <td className="num">
                        {cm.size_bytes ? formatBytes(cm.size_bytes, isEn) : "-"}
                      </td>
                      <td>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          onClick={() => void handleRemoveCustomOnnx(cm.id)}
                        >
                          {tr("Удалить", "Remove")}
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </section>
      </details>

      {/* Wave 5 (#54): TensorRT Pre-Warm Engine Builder & .engine Cache Manager */}
      <details className="catalog-disclosure catalog-tools">
        <summary><span className="optic-component"><OpticArt name="gpu" /></span><span><strong>{tr("Кэш TensorRT", "TensorRT cache")}</strong><small>{tr("Сборка и управление движками", "Build and manage engines")}</small></span><StudioIcon className="disclosure-arrow" name="chevron" /></summary>
      <section className="panel" aria-labelledby="trt-cache-title">
        <div className="panel-head">
          <div className="panel-title-wrap">
            <h2 id="trt-cache-title" className="panel-title">
              {tr("Предкомпиляция и кэш движков TensorRT (.engine)", "TensorRT Engine Pre-Warm & Cache Manager")}
            </h2>
            <span className="panel-sub">
              {tr(
                `Файлов в кэше: ${trtEngines.length}`,
                `Cached engines: ${trtEngines.length}`,
              )}
            </span>
          </div>
          <div className="seg-row" style={{ flexWrap: "wrap" }}>
            <button
              type="button"
              className="btn btn-secondary btn-sm"
              onClick={() => void handleRefreshEngines()}
            >
              {tr("Обновить кэш", "Refresh cache")}
            </button>
            <button
              type="button"
              className="btn btn-primary btn-sm"
              disabled={!prewarmBusy && (queueRunning || warmResList.length === 0)}
              onClick={() => prewarmBusy ? void invoke("cancel_gpu_benchmark").catch(()=>{}) : void handlePrewarm()}
            >
              {prewarmBusy
                ? tr("Отменить компиляцию", "Cancel pre-warm")
                : tr("Скомпилировать заранее", "Pre-Warm Engines")}
            </button>
          </div>
        </div>
        <div className="panel-body">
          <div className="field-grid">
            <div className="field">
              <span className="field-label">
                {tr("Типовые входные разрешения", "Target source resolutions")}
              </span>
              <div className="seg-row" style={{ flexWrap: "wrap" }}>
                {["1920x1080", "1500x844", "1280x720", "854x480"].map((resStr) => (
                  <button
                    key={resStr}
                    type="button"
                    className="seg-btn seg-btn-sm"
                    data-active={warmResList.includes(resStr)}
                    aria-pressed={warmResList.includes(resStr)}
                    onClick={() => toggleWarmRes(resStr)}
                  >
                    {resStr.replace("x", "×")}
                  </button>
                ))}
              </div>
            </div>
            <div className="field">
              <span className="field-label">{tr("Модель для предкомпиляции", "Model to pre-build")}</span>
              <div className="select-wrap">
                <GlassSelect
                  aria-label={tr("Модель TensorRT", "TensorRT model")}
                  value={warmModelId}
                  onValueChange={(value) => setWarmModelId(value)}
                >
                  {models
                    .filter((m) => m.kind === "upscale" && m.installed)
                    .map((m) => (
                      <option key={m.id} value={m.id}>
                        {m.name}
                      </option>
                    ))}
                </GlassSelect>
              </div>
            </div>
          </div>

          {prewarmProg && (
            <div style={{ marginTop: "var(--space-xs)" }}>
              <div className="field-head">
                <span className="field-hint">
                  {prewarmProg.label ?? tr("Компиляция графа TensorRT…", "Building TensorRT graph…")}
                </span>
                <span className="field-val num">{prewarmProg.pct}%</span>
              </div>
              <div className="progress-track">
                <div
                  className="progress-bar-scale"
                  style={{ transform: `scaleX(${Math.max(0.03, prewarmProg.pct / 100)})` }}
                />
              </div>
            </div>
          )}

          {trtEngines.length > 0 && (
            <div className="table-wrap" style={{ marginTop: "var(--space-xs)" }}>
              <table className="data-table">
                <thead>
                  <tr>
                    <th>{tr("Файл движка TensorRT", "TensorRT engine file")}</th>
                    <th>{tr("Размер", "Size")}</th>
                    <th>{tr("Дата сборки", "Built at")}</th>
                    <th />
                  </tr>
                </thead>
                <tbody>
                  {trtEngines.map((eng) => (
                    <tr key={eng.path}>
                      <td className="mono-path" title={eng.path}>
                        {middleEllipsis(eng.file_name, 48)}
                      </td>
                      <td className="num">{formatBytes(eng.size_bytes, isEn)}</td>
                      <td className="num">{eng.modified_at || "-"}</td>
                      <td>
                        <button
                          type="button"
                          className="btn btn-ghost btn-sm"
                          onClick={() => void handleDeleteEngine(eng.path)}
                        >
                          {tr("Удалить", "Delete")}
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </div>
      </section>
      </details>

      {confirmRemoval && (
        <GlassDialog
          title={tr("Удалить компонент?", "Remove component?")}
          closeLabel={tr("Закрыть", "Close")}
          onClose={() => setConfirmRemoval(null)}
        >
          <div className="panel-body">
            <p><strong>{confirmRemoval.name}</strong></p>
            <p className="field-hint">
              {confirmRemoval.category === "core"
                ? tr("Для использующих этот компонент заданий потребуется его повторная установка.", "Tasks that use this component will require it to be reinstalled.")
                  : tr("Компонент можно установить снова на этой вкладке.", "You can reinstall the component from this tab.")}
            </p>
            <div className="seg-row" style={{ justifyContent: "flex-end", marginTop: "var(--space-sm)" }}>
              <button type="button" className="btn btn-secondary" onClick={() => setConfirmRemoval(null)}>
                {tr("Отмена", "Cancel")}
              </button>
              <button type="button" className="btn btn-primary" onClick={() => void handleRemove(confirmRemoval)}>
                {tr("Удалить компонент", "Remove component")}
              </button>
            </div>
          </div>
        </GlassDialog>
      )}
    </div>
  );
}
