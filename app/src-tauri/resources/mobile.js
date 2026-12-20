const en = document.documentElement.lang === "en";
const text = {
  remote: ["На телефоне", "Remote"], connecting: ["Подключение", "Connecting"],
  running: ["В эфире", "Live"], ready: ["Подключено", "Connected"],
  paused: ["На паузе", "Paused"], offline: ["Связь прервана", "Offline"],
  pairing: ["Нужен QR-код", "Pairing needed"], idle: ["Ожидание рендера", "Waiting for a render"],
  stage: ["Текущее задание", "Current job"], preview: ["Предпросмотр", "Preview"],
  progress: ["Готовность", "Progress"], pause: ["Пауза GPU", "Pause GPU"],
  resume: ["Продолжить рендер", "Resume render"], after: ["После очереди", "After the queue"],
  none: ["Ничего", "Do nothing"], notify: ["Звук", "Play a sound"],
  sleep: ["Сон ПК", "Sleep PC"], shutdown: ["Выключить ПК", "Shut down PC"],
  gpu: ["Видеокарта", "Graphics card"], load: ["Нагрузка", "Load"],
  temperature: ["Температура", "Temperature"], power: ["Питание", "Power"],
  queue: ["Очередь", "Queue"], done: ["Готово", "Done"], empty: ["Очередь пуста", "Queue is empty"],
  more: ["Ещё в очереди", "More queued"], frame: ["Кадр", "Frame"], fps: ["кадр/с", "fps"],
  eta: ["Осталось", "Remaining"], seconds: ["с", "s"], watts: ["Вт", "W"],
  openQr: ["Отсканируй актуальный QR-код на ПК, чтобы подключить эту вкладку.", "Scan the current QR code on the PC to pair this tab."],
  retry: ["Проверь, что студия запущена и телефон в той же сети. Переподключаемся…", "Check that Studio is running and both devices are on the same network. Reconnecting…"],
  commandError: ["Не удалось применить действие. Попробуй ещё раз.", "The action failed. Try again."],
};
const label = key => text[key][en ? 1 : 0];
const get = id => document.getElementById(id);
for (const el of document.querySelectorAll("[data-label]")) el.textContent = label(el.dataset.label);
for (const el of document.querySelectorAll("[data-aria]")) el.setAttribute("aria-label", label(el.dataset.aria));
const tokenFormat = /^[a-f0-9]{32}$/;
const sessionKey = "anime-upscale-studio-pairing";
let token = location.hash.slice(1);
try {
  if (tokenFormat.test(token)) sessionStorage.setItem(sessionKey, token);
  else token = sessionStorage.getItem(sessionKey) ?? "";
} catch { /* The QR also works when session storage is disabled. */ }
if (location.hash) history.replaceState(null, "", location.pathname);
let frameUrl;
let frameJob;
let polling = false;
let actionBusy = false;
let last;
let queueKey = "";
let errorUntil = 0;
const auth = (path, method, signal) => fetch(path, {
  method, signal, headers: { Authorization: "Bearer " + token }, cache: "no-store", credentials: "omit",
});
function status(state, message = "") {
  get("status").dataset.state = state;
  get("status-text").textContent = label(state);
  get("notice").hidden = !message;
  get("notice").textContent = message;
}
function releaseFrame() {
  get("screen").hidden = true;
  get("frame").removeAttribute("src");
  if (frameUrl) URL.revokeObjectURL(frameUrl);
  frameUrl = undefined;
}
function formatTime(seconds) {
  const mins = Math.floor(seconds / 60);
  const secs = Math.floor(seconds % 60);
  return mins ? `${mins}:${String(secs).padStart(2, "0")}` : `${secs} ${label("seconds")}`;
}
function update(snapshot) {
  last = snapshot;
  const job = snapshot.job;
  const progress = job?.progress;
  status(job ? snapshot.paused ? "paused" : "running" : "ready",
    errorUntil > Date.now() ? label("commandError") : "");
  get("pause").disabled = actionBusy || !job;
  get("pause-text").textContent = label(snapshot.paused ? "resume" : "pause");
  get("pause-icon").setAttribute("d", snapshot.paused ? "m8 5 12 7-12 7z" : "M9 5v14m6-14v14");
  get("action").disabled = actionBusy;
  if (!actionBusy) get("action").value = snapshot.post_action || "none";
  get("stage").textContent = progress?.stage_label || label("stage");
  get("job").textContent = job?.file_name || label("idle");
  get("summary").textContent = job?.summary || "";
  get("summary").hidden = !job?.summary;
  get("render-progress").hidden = !job;
  const pct = Math.max(0, Math.min(100, progress?.pct ?? 0));
  get("progress").value = pct;
  get("percent").textContent = progress?.pct == null ? "—" : pct.toFixed(1) + "%";
  get("frames").textContent = progress?.frame > 0
    ? label("frame") + " " + progress.frame + (progress.total > 0 ? " / " + progress.total : "") : "";
  get("fps").textContent = progress?.fps != null ? progress.fps.toFixed(1) + " " + label("fps") : "";
  get("eta").textContent = progress?.eta_secs != null ? label("eta") + " " + formatTime(progress.eta_secs) : "";

  const gpu = snapshot.gpu;
  get("hardware").hidden = !gpu;
  if (gpu) {
    get("gpu-title").textContent = gpu.gpu_name;
    get("gpu-load").textContent = gpu.gpu_load_pct != null ? gpu.gpu_load_pct + "%" : "—";
    get("gpu-temp").textContent = gpu.temp_c != null ? gpu.temp_c + " °C" : "—";
    get("gpu-power").textContent = gpu.power_w != null ? Math.round(gpu.power_w) + " " + label("watts") : "—";
    get("gpu-memory").textContent = gpu.vram_total_bytes > 0
      ? `${(gpu.vram_used_bytes / 1073741824).toFixed(1)} / ${(gpu.vram_total_bytes / 1073741824).toFixed(1)} GiB` : "—";
  }
  const queued = snapshot.queued ?? [];
  get("done").textContent = label("done") + " " + snapshot.done_count;
  get("empty").hidden = queued.length > 0;
  const remaining = snapshot.queued_count - queued.length;
  get("more").hidden = remaining <= 0;
  get("more").textContent = label("more") + " " + remaining;
  const nextQueueKey = JSON.stringify(queued);
  if (nextQueueKey !== queueKey) {
    queueKey = nextQueueKey;
    get("jobs").replaceChildren(...queued.map(item => {
      const li = document.createElement("li");
      const name = document.createElement("strong");
      const desc = document.createElement("span");
      name.textContent = item.file_name;
      desc.textContent = item.summary;
      li.append(name, desc);
      return li;
    }));
  }
  const nextId = job?.id;
  if (frameJob !== nextId) { releaseFrame(); frameJob = nextId; }
}
async function poll() {
  if (polling || actionBusy || document.hidden) return;
  if (!tokenFormat.test(token)) {
    status("pairing", label("openQr"));
    return;
  }
  polling = true;
  const control = new AbortController();
  const timeout = setTimeout(() => control.abort(), 6500);
  try {
    const response = await auth("/api/state", "GET", control.signal);
    if (response.status === 403) {
      token = "";
      try { sessionStorage.removeItem(sessionKey); } catch { /* optional storage */ }
      releaseFrame();
      status("pairing", label("openQr"));
      get("pause").disabled = get("action").disabled = true;
      return;
    }
    if (!response.ok) throw new Error();
    const current = await response.json();
    if (actionBusy) return;
    update(current);
    if (current.job && !current.paused) {
      const image = await auth("/api/frame.jpg", "GET", control.signal);
      if (image.status === 200) {
        const url = URL.createObjectURL(await image.blob());
        const old = frameUrl;
        frameUrl = url;
        get("frame").src = url;
        get("screen").hidden = false;
        if (old) URL.revokeObjectURL(old);
      }
    }
  } catch {
    status("offline", label("retry"));
    get("pause").disabled = get("action").disabled = true;
  } finally { clearTimeout(timeout); polling = false; }
}
async function act(path) {
  if (actionBusy || !tokenFormat.test(token)) return;
  actionBusy = true;
  get("pause").disabled = get("action").disabled = true;
  const control = new AbortController();
  const timeout = setTimeout(() => control.abort(), 6500);
  try {
    const response = await auth(path, "POST", control.signal);
    if (!response.ok || !(await response.json()).ok) throw new Error();
  } catch { errorUntil = Date.now() + 4500; }
  finally {
    clearTimeout(timeout);
    actionBusy = false;
    if (last) update(last);
    void poll();
  }
}
get("frame").alt = label("preview");
get("job").textContent = label("idle");
get("stage").textContent = label("stage");
get("pause").addEventListener("click", () => void act("/api/toggle-pause"));
get("action").addEventListener("change", event => void act("/api/post-action?action=" + encodeURIComponent(event.target.value)));
addEventListener("pagehide", releaseFrame);
document.addEventListener("visibilitychange", () => { if (!document.hidden) void poll(); });
status("connecting");
void poll();
setInterval(poll, 1800);
