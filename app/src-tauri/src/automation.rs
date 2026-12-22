//! Background automation, Windows 11 system tray, Watch Folder auto-ingest,
//! drag-and-drop startup CLI file loading, headless `--cli` batch runner,
//! and `.bat` script export.

use crate::engine;
use crate::jobs::{self, Queue};
use crate::portable::PortablePaths;
use crate::probe;
use crate::proc;
use crate::settings::{self, RenderSettings};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};

#[derive(Default)]
pub struct StartupArgsState(pub Mutex<Vec<String>>);

#[derive(Default)]
pub struct WatchState {
    running: Mutex<Option<(String, Arc<AtomicBool>)>>,
    pub seen: Mutex<HashSet<String>>,
}

#[derive(Default)]
pub struct ScheduleState {
    running: Mutex<Option<Arc<AtomicBool>>>,
    last_triggered: Mutex<String>,
}

#[derive(Default)]
pub struct GameGuardState {
    running: Mutex<Option<Arc<AtomicBool>>>,
}

fn absolutize_arg_path(raw: &str) -> PathBuf {
    let p = PathBuf::from(raw);
    if p.is_absolute() {
        p
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p
    }
}

/// Collects media files or folders dragged onto `AnimeUpscaleStudio.exe` or passed via shell.
pub fn collect_startup_file_args() -> Vec<String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--cli" || a == "--help" || a == "-h") {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let raw = &args[i];
        if matches!(raw.as_str(), "-o" | "--output-dir" | "-p" | "--profile" | "-i" | "--input") {
            i += 2;
            continue;
        }
        if raw.starts_with('-') {
            i += 1;
            continue;
        }
        let p = absolutize_arg_path(raw);
        if p.is_dir() || (p.is_file() && probe::is_media(&p)) {
            out.push(p.to_string_lossy().into_owned());
        }
        i += 1;
    }
    out
}

fn build_tray_menu(app: &AppHandle, en: bool) -> Option<tauri::menu::Menu<tauri::Wry>> {
    let show_lbl = if en { "Open Anime Upscale Studio" } else { "Открыть Anime Upscale Studio" };
    let pause_lbl = if en { "Pause / Resume GPU" } else { "Пауза / Продолжить GPU" };
    let quit_lbl = if en { "Quit" } else { "Выход" };

    let show_i = MenuItemBuilder::with_id("show", show_lbl).build(app).ok()?;
    let pause_i = MenuItemBuilder::with_id("pause", pause_lbl).build(app).ok()?;
    let quit_i = MenuItemBuilder::with_id("quit", quit_lbl).build(app).ok()?;
    MenuBuilder::new(app).items(&[&show_i, &pause_i, &quit_i]).build().ok()
}

/// Registers the Windows 11 system tray icon and context menu.
pub fn setup_tray(app: &AppHandle) {
    let paths = app.state::<PortablePaths>();
    let en = settings::is_english(&settings::load(&paths).language);
    let Some(menu) = build_tray_menu(app, en) else { return };

    let icon_opt = tauri::image::Image::from_bytes(include_bytes!("../icons/128x128@2x.png"))
        .ok()
        .or_else(|| app.default_window_icon().cloned());

    let mut builder = TrayIconBuilder::with_id("aus-tray")
        .tooltip("Anime Upscale Studio")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, ev| match ev.id().as_ref() {
            "show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            "pause" => {
                let _ = jobs::toggle_pause(app);
            }
            "quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, ev| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = ev
            {
                if let Some(w) = tray.app_handle().get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
        });

    if let Some(ic) = icon_opt {
        builder = builder.icon(ic);
    }
    let _ = builder.build(app);
}

pub fn refresh_tray_language(app: &AppHandle) {
    let paths = app.state::<PortablePaths>();
    let en = settings::is_english(&settings::load(&paths).language);
    if let (Some(tray), Some(menu)) = (app.tray_by_id("aus-tray"), build_tray_menu(app, en)) {
        let _ = tray.set_menu(Some(menu));
    }
}

pub fn update_tray_tooltip(app: &AppHandle, text: &str) {
    if let Some(tray) = app.tray_by_id("aus-tray") {
        let _ = tray.set_tooltip(Some(text));
    }
}

pub fn handle_window_event(window: &tauri::WebviewWindow, event: &WindowEvent) {
    if let WindowEvent::CloseRequested { api, .. } = event {
        let app = window.app_handle();
        let paths = app.state::<PortablePaths>();
        let cfg = settings::load(&paths);
        let q = app.state::<Queue>();
        if cfg.minimize_to_tray && (q.snapshot().running || cfg.watch_folder_enabled || cfg.schedule_enabled) {
            api.prevent_close();
            let _ = window.hide();
        }
    }
}

pub fn mark_watched_output(app: &AppHandle, out_path: &Path) {
    if let Some(ws) = app.try_state::<WatchState>() {
        ws.seen
            .lock()
            .unwrap()
            .insert(out_path.to_string_lossy().to_lowercase());
    }
}

/// Starts or stops the background Watch Folder scanner according to `AppSettings`.
pub fn sync_watcher(app: &AppHandle) {
    let paths = app.state::<PortablePaths>().inner().clone();
    let cfg = settings::load(&paths);
    let ws = app.state::<WatchState>();
    let target_dir = cfg.watch_folder_path.trim().to_string();
    let want_active = cfg.watch_folder_enabled && !target_dir.is_empty() && Path::new(&target_dir).is_dir();

    let mut guard = ws.running.lock().unwrap();
    if let Some((cur_dir, stop_flag)) = guard.as_ref() {
        if want_active && cur_dir.eq_ignore_ascii_case(&target_dir) {
            return;
        }
        stop_flag.store(true, Ordering::SeqCst);
        *guard = None;
    }
    if !want_active {
        return;
    }

    let stop = Arc::new(AtomicBool::new(false));
    *guard = Some((target_dir.clone(), stop.clone()));
    drop(guard);

    let app_cl = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut pending_meta: HashMap<String, (u64, u64)> = HashMap::new();
        loop {
            tokio::time::sleep(Duration::from_secs(4)).await;
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let dir_path = PathBuf::from(&target_dir);
            if !dir_path.is_dir() {
                continue;
            }
            let p_state = app_cl.state::<PortablePaths>().inner().clone();
            let ffprobe = p_state.ffprobe_exe();
            if !ffprobe.is_file() {
                continue;
            }

            let candidates = probe::scan_folder(&dir_path, false);
            let mut ready_files: Vec<String> = Vec::new();
            for f in candidates {
                let low = f.to_lowercase();
                if low.contains(".partial.") || low.ends_with(".part") {
                    continue;
                }
                {
                    let ws_ref = app_cl.state::<WatchState>();
                    if ws_ref.seen.lock().unwrap().contains(&low) {
                        continue;
                    }
                }
                let q_ref = app_cl.state::<Queue>();
                let already_queued = q_ref.jobs.lock().unwrap().iter().any(|j| {
                    j.input.eq_ignore_ascii_case(&f) || j.output.eq_ignore_ascii_case(&f)
                });
                if already_queued {
                    app_cl.state::<WatchState>().seen.lock().unwrap().insert(low);
                    continue;
                }

                let Ok(meta) = fs::metadata(&f) else { continue };
                let sz = meta.len();
                if sz < 512 {
                    continue;
                }
                let mtime = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs())
                    .unwrap_or(0);

                if let Some(&(prev_sz, prev_mt)) = pending_meta.get(&low) {
                    if prev_sz == sz && prev_mt == mtime {
                        pending_meta.remove(&low);
                        ready_files.push(f);
                    } else {
                        pending_meta.insert(low, (sz, mtime));
                    }
                } else {
                    pending_meta.insert(low, (sz, mtime));
                }
            }

            if ready_files.is_empty() {
                continue;
            }

            let app_cfg = settings::load(&p_state);
            let en = settings::is_english(&app_cfg.language);
            let hw = {
                let q = app_cl.state::<Queue>();
                let cached = q.hw.lock().unwrap().clone();
                match cached {
                    Some(h) => h,
                    None => {
                        let aji = p_state.aji_exe();
                        let h = tokio::task::spawn_blocking(move || crate::hw::detect(&aji, en))
                            .await
                            .unwrap_or_default();
                        *q.hw.lock().unwrap() = Some(h.clone());
                        h
                    }
                }
            };

            let profiles = settings::load_profiles(&p_state, en);
            let mut to_add = Vec::new();
            let mut reserved = app_cl.state::<Queue>().reserved_outputs();
            for f in ready_files {
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                let fp = ffprobe.clone();
                let f_cl = f.clone();
                let Ok(Ok(media)) =
                    tokio::task::spawn_blocking(move || probe::probe(&fp, Path::new(&f_cl), en)).await
                else {
                    continue;
                };
                let (routed_name, eff_render) = settings::match_routing_rule(&media, &app_cfg, &profiles, &app_cfg.render)
                    .map(|(n, r)| (Some(n), r))
                    .unwrap_or_else(|| (None, app_cfg.render.clone()));
                let pl = engine::plan(&eff_render, &app_cfg, &media, &p_state, &hw);
                if !pl.errors.is_empty() {
                    continue;
                }
                if eff_render.skip_existing_outputs {
                    let (p, r, m, plan) = (p_state.clone(), eff_render.clone(), media.clone(), pl.clone());
                    if tokio::task::spawn_blocking(move || jobs::existing_output(&p, &r, &m, &plan, en))
                        .await.is_ok_and(|result| result.is_some())
                    {
                        mark_watched_output(&app_cl, Path::new(&f));
                        continue;
                    }
                }
                if let Ok(out_path) = engine::output_path(&eff_render, &media, &pl, &reserved) {
                    reserved.push(out_path.clone());
                    let mut job = jobs::make_job(&f, media, eff_render, &pl, out_path);
                    if let Some(pname) = routed_name {
                        job.note = Some(if en {
                            format!("Auto-routed: {pname}")
                        } else {
                            format!("Автоправило: {pname}")
                        });
                    }
                    to_add.push(job);
                }
            }

            if !stop.load(Ordering::SeqCst) && !to_add.is_empty() {
                let watched_paths: Vec<_> = to_add.iter()
                    .flat_map(|job| [job.input.to_lowercase(), job.output.to_lowercase()])
                    .collect();
                jobs::add(&app_cl, to_add);
                app_cl.state::<WatchState>().seen.lock().unwrap().extend(watched_paths);
                jobs::start(&app_cl);
            }
        }
    });
}

/// Feature #33: Starts or stops the Scheduled Night Start queue trigger.
pub fn sync_scheduler(app: &AppHandle) {
    let paths = app.state::<PortablePaths>().inner().clone();
    let cfg = settings::load(&paths);
    let st = app.state::<ScheduleState>();
    let mut guard = st.running.lock().unwrap();
    if let Some(stop_flag) = guard.take() {
        stop_flag.store(true, Ordering::SeqCst);
    }
    if !cfg.schedule_enabled || cfg.schedule_start_hhmm.trim().is_empty() {
        return;
    }

    let stop = Arc::new(AtomicBool::new(false));
    *guard = Some(stop.clone());
    drop(guard);

    let app_cl = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if stop.load(Ordering::SeqCst) {
                break;
            }
            let p_state = app_cl.state::<PortablePaths>().inner().clone();
            let cur_cfg = settings::load(&p_state);
            if !cur_cfg.schedule_enabled {
                break;
            }
            let target_hhmm = cur_cfg.schedule_start_hhmm.trim();
            let now = jiff::Zoned::now();
            let now_hhmm = now.strftime("%H:%M").to_string();
            if now_hhmm == target_hhmm {
                let day_key = format!("{}@{}", now.strftime("%Y-%m-%d"), target_hhmm);
                let should_fire = {
                    let st_ref = app_cl.state::<ScheduleState>();
                    let mut last = st_ref.last_triggered.lock().unwrap();
                    if *last != day_key {
                        *last = day_key;
                        true
                    } else {
                        false
                    }
                };
                if should_fire {
                    let q_ref = app_cl.state::<Queue>();
                    let has_queued = q_ref
                        .jobs
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|j| j.status == jobs::Status::Queued);
                    if has_queued && !q_ref.snapshot().running {
                        if let Some(pv) = app_cl.try_state::<crate::preview::PreviewState>() {
                            *pv.session.lock().unwrap() = None;
                        }
                        jobs::start(&app_cl);
                    }
                }
            }
        }
    });
}

const KNOWN_GAME_EXES: &[&str] = &[
    "cs2.exe",
    "dota2.exe",
    "valorant-win64-shipping.exe",
    "genshinimpact.exe",
    "yuanshen.exe",
    "starrail.exe",
    "zenlesszonezero.exe",
    "client-win64-shipping.exe",
    "eldenring.exe",
    "cyberpunk2077.exe",
    "bg3.exe",
    "bg3_dx11.exe",
    "helldivers2.exe",
    "r5apex.exe",
    "overwatch.exe",
    "fortniteclient-win64-shipping.exe",
    "league of legends.exe",
    "stalker2-win64-shipping.exe",
    "b1-win64-shipping.exe",
    "gtav.exe",
    "playgtav.exe",
    "rdr2.exe",
    "witcher3.exe",
    "monsterhunterwilds.exe",
    "pathofexilesteam.exe",
    "pathofexile_x64.exe",
    "warframe.x64.exe",
    "escapefromtarkov.exe",
    "rustclient.exe",
    "tslgame.exe",
    "deadlock.exe",
    "marvel-win64-shipping.exe",
];

const NON_GAME_FG_EXES: &[&str] = &[
    "explorer.exe",
    "dwm.exe",
    "shellexperiencehost.exe",
    "searchhost.exe",
    "startmenuexperiencehost.exe",
    "applicationframehost.exe",
    "lockapp.exe",
    "taskmgr.exe",
    "chrome.exe",
    "msedge.exe",
    "msedgewebview2.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
    "yandex.exe",
    "mpv.exe",
    "vlc.exe",
    "mpc-hc64.exe",
    "mpc-be64.exe",
    "potplayer64.exe",
    "potplayermini64.exe",
    "code.exe",
    "devenv.exe",
    "windowsterminal.exe",
    "powershell.exe",
    "pwsh.exe",
    "cmd.exe",
    "discord.exe",
    "telegram.exe",
    "steamwebhelper.exe",
    "animeupscalestudio.exe",
];

#[cfg(windows)]
fn detect_active_game(custom_list: &str) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE, RECT};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetSystemMetrics, GetWindowRect, GetWindowThreadProcessId,
        SM_CXSCREEN, SM_CYSCREEN,
    };

    let custom_set: HashSet<String> = custom_list
        .split(|c: char| c == ',' || c == ';' || c == '\n' || c == '\r')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .map(|s| if s.ends_with(".exe") { s } else { format!("{s}.exe") })
        .collect();

    let mut pid_names: HashMap<u32, String> = HashMap::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return false;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let len = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
                if KNOWN_GAME_EXES.contains(&exe.as_str()) || custom_set.contains(&exe) {
                    CloseHandle(snap);
                    return true;
                }
                pid_names.insert(entry.th32ProcessID, exe);
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);

        // Also detect borderless / exclusive fullscreen foreground 3D applications
        let hwnd = GetForegroundWindow();
        if !hwnd.is_null() {
            let mut fg_pid: u32 = 0;
            GetWindowThreadProcessId(hwnd, &mut fg_pid);
            if fg_pid != 0 && fg_pid != std::process::id() {
                let mut rect: RECT = std::mem::zeroed();
                if GetWindowRect(hwnd, &mut rect) != 0 {
                    let scr_w = GetSystemMetrics(SM_CXSCREEN);
                    let scr_h = GetSystemMetrics(SM_CYSCREEN);
                    if scr_w >= 800
                        && scr_h >= 600
                        && rect.left <= 0
                        && rect.top <= 0
                        && (rect.right - rect.left) >= scr_w
                        && (rect.bottom - rect.top) >= scr_h
                    {
                        if let Some(fg_exe) = pid_names.get(&fg_pid) {
                            if !NON_GAME_FG_EXES.contains(&fg_exe.as_str()) {
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

#[cfg(not(windows))]
fn detect_active_game(_custom_list: &str) -> bool {
    false
}

/// Feature #41: Starts or stops the Game-Aware Auto-Pause monitor (`0%` GPU load while gaming).
pub fn sync_game_guard(app: &AppHandle) {
    let paths = app.state::<PortablePaths>().inner().clone();
    let cfg = settings::load(&paths);
    let gg = app.state::<GameGuardState>();
    let mut guard = gg.running.lock().unwrap();
    if let Some(stop_flag) = guard.take() {
        stop_flag.store(true, Ordering::SeqCst);
    }
    if !cfg.game_autopause_enabled {
        drop(guard);
        jobs::set_game_pause(app, false);
        return;
    }

    let stop = Arc::new(AtomicBool::new(false));
    *guard = Some(stop.clone());
    drop(guard);

    let app_cl = app.clone();
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(3)).await;
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if !app_cl.state::<Queue>().is_running() {continue;}
            let p_state = app_cl.state::<PortablePaths>().inner().clone();
            let cur_cfg = settings::load(&p_state);
            if !cur_cfg.game_autopause_enabled {
                jobs::set_game_pause(&app_cl, false);
                break;
            }
            let custom = cur_cfg.game_process_list.clone();
            let game_on = tokio::task::spawn_blocking(move || detect_active_game(&custom))
                .await
                .unwrap_or(false);
            jobs::set_game_pause(&app_cl, game_on);
        }
    });
}

const EXPLORER_MENU_EXTS: &[&str] = &[
    ".mkv", ".mp4", ".avi", ".mov", ".webm", ".m4v", ".ts", ".cbz", ".png", ".jpg", ".jpeg", ".webp",
];

/// Feature #46: Checks whether the opt-in `HKCU` Explorer context menu entry is registered.
pub fn is_explorer_menu_registered() -> bool {
    proc::std_command(Path::new("reg.exe"))
        .args([
            "query",
            r"HKCU\Software\Classes\SystemFileAssociations\.mkv\shell\AnimeUpscaleStudio\command",
        ])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Feature #46: Registers or cleanly removes the Windows Explorer context menu under `HKCU\Software\Classes` (zero admin rights).
pub fn set_explorer_menu(paths: &PortablePaths, enabled: bool, en: bool) -> Result<bool, String> {
    let exe_path = std::env::current_exe()
        .ok()
        .filter(|p| p.is_file())
        .unwrap_or_else(|| paths.root.join("AnimeUpscaleStudio.exe"));
    let exe_str = exe_path.to_string_lossy().into_owned();
    let label = if en {
        "Open in Anime Upscale Studio"
    } else {
        "Открыть в Anime Upscale Studio"
    };
    let icon_val = format!("\"{exe_str}\",0");
    let cmd_val = format!("\"{exe_str}\" \"%1\"");

    let mut base_keys: Vec<String> = EXPLORER_MENU_EXTS
        .iter()
        .map(|ext| format!(r"HKCU\Software\Classes\SystemFileAssociations\{ext}\shell\AnimeUpscaleStudio"))
        .collect();
    base_keys.push(r"HKCU\Software\Classes\Directory\shell\AnimeUpscaleStudio".to_string());
    let reg_exe = Path::new("reg.exe");

    if enabled {
        for key in &base_keys {
            let r1 = proc::std_command(reg_exe)
                .args(["add", key, "/ve", "/d", label, "/f"])
                .output()
                .map_err(|e| e.to_string())?;
            if !r1.status.success() {
                return Err(String::from_utf8_lossy(&r1.stderr).trim().to_string());
            }
            let _ = proc::std_command(reg_exe)
                .args(["add", key, "/v", "Icon", "/d", &icon_val, "/f"])
                .output();
            let cmd_key = format!(r"{key}\command");
            let r2 = proc::std_command(reg_exe)
                .args(["add", &cmd_key, "/ve", "/d", &cmd_val, "/f"])
                .output()
                .map_err(|e| e.to_string())?;
            if !r2.status.success() {
                return Err(String::from_utf8_lossy(&r2.stderr).trim().to_string());
            }
        }
        Ok(true)
    } else {
        for key in &base_keys {
            let _ = proc::std_command(reg_exe)
                .args(["delete", key, "/f"])
                .output();
        }
        Ok(false)
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct CliArgs {
    pub help: bool,
    pub inputs: Vec<String>,
    pub profile: Option<String>,
    pub output_dir: Option<String>,
    pub recursive: bool,
}

pub fn parse_cli_args(raw: &[String]) -> Option<CliArgs> {
    if !raw.iter().any(|a| a == "--cli") {
        return None;
    }
    let mut parsed = CliArgs::default();
    let mut i = 0;
    while i < raw.len() {
        match raw[i].as_str() {
            "--cli" => {}
            "--help" | "-h" => parsed.help = true,
            "--recursive" | "-r" => parsed.recursive = true,
            "--input" | "-i" => {
                if let Some(v) = raw.get(i + 1) {
                    parsed.inputs.push(v.clone());
                    i += 1;
                }
            }
            "--profile" | "-p" => {
                if let Some(v) = raw.get(i + 1) {
                    parsed.profile = Some(v.clone());
                    i += 1;
                }
            }
            "--output-dir" | "-o" => {
                if let Some(v) = raw.get(i + 1) {
                    parsed.output_dir = Some(v.clone());
                    i += 1;
                }
            }
            other if !other.starts_with('-') => parsed.inputs.push(other.to_string()),
            _ => {}
        }
        i += 1;
    }
    Some(parsed)
}

/// Runs headless batch rendering when `--cli` is passed on the command line.
pub fn try_run_headless_cli() -> Option<i32> {
    let raw: Vec<String> = std::env::args().skip(1).collect();
    let cli = parse_cli_args(&raw)?;

    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::System::Console::{
            AttachConsole, GetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
        };
        let h_out = GetStdHandle(STD_OUTPUT_HANDLE);
        if h_out.is_null() || h_out == INVALID_HANDLE_VALUE {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
    }

    if cli.help || cli.inputs.is_empty() {
        println!(
            "Anime Upscale Studio v{} -- Headless CLI Batch Runner\n\
             Usage:\n  \
               AnimeUpscaleStudio.exe --cli --input <video_or_folder> [--profile <name>] [--output-dir <dir>] [--recursive]\n\n\
             Options:\n  \
               -i, --input <path>       Input video, image, or folder (can be specified multiple times)\n  \
               -p, --profile <name>     Saved user profile name from data/settings/profiles.json\n  \
               -o, --output-dir <dir>   Override output folder\n  \
               -r, --recursive          Scan input folders recursively\n  \
               -h, --help               Show this help message",
            env!("CARGO_PKG_VERSION")
        );
        return Some(if cli.help { 0 } else { 1 });
    }

    let mut paths = PortablePaths::resolve();
    if let Some(error) = &paths.error {
        eprintln!("{error}");
        return Some(2);
    }
    crate::components::sync_aji_runtime_json(&paths);
    let app_cfg = settings::load(&paths);
    let en = settings::is_english(&app_cfg.language);
    let mut render = app_cfg.render.clone();

    if let Some(prof_name) = &cli.profile {
        let profiles = settings::load_profiles(&paths, en);
        if let Some(found) = profiles.into_iter().find(|p| p.name.eq_ignore_ascii_case(prof_name)) {
            render = found.render;
        } else {
            eprintln!("Error: profile '{prof_name}' was not found in data/settings/profiles.json.");
            return Some(2);
        }
    }
    if let Some(od) = &cli.output_dir {
        render.output_dir = absolutize_arg_path(od).to_string_lossy().into_owned();
    }

    let ffprobe = paths.ffprobe_exe();
    let aji = paths.aji_exe();
    if !ffprobe.is_file() || !aji.is_file() {
        eprintln!("Error: engine or ffprobe is missing in data/components/engine.");
        return Some(2);
    }

    let hw = crate::hw::detect(&aji, en);
    let mut files: Vec<(String, Option<String>)> = Vec::new();
    for raw_in in &cli.inputs {
        let p = absolutize_arg_path(raw_in);
        if p.is_dir() {
            let root_s = Some(p.to_string_lossy().into_owned());
            for f in probe::scan_folder(&p, cli.recursive) {
                files.push((f, root_s.clone()));
            }
        } else if p.is_file() {
            files.push((p.to_string_lossy().into_owned(), None));
        } else {
            eprintln!("Warning: input not found: {raw_in}");
        }
    }
    if files.is_empty() {
        eprintln!("Error: no media files found in specified inputs.");
        return Some(1);
    }

    struct CliScratch(PathBuf);
    impl Drop for CliScratch {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }
    let scratch = paths.effective_temp(&app_cfg.custom_temp_dir).join(uuid::Uuid::new_v4().to_string());
    if let Err(error) = fs::create_dir_all(&scratch) {
        eprintln!("{}: {error}", scratch.display());
        return Some(2);
    }
    let _scratch = CliScratch(scratch.clone());
    paths.temp = scratch;
    let paths = &paths;

    let rt = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("Tokio runtime error: {e}");
            return Some(2);
        }
    };

    let mut reserved = Vec::new();
    let mut ok_count = 0usize;
    let mut fail_count = 0usize;
    let mut skipped_count = 0usize;
    let total = files.len();

    for (idx, (f_path, root_opt)) in files.into_iter().enumerate() {
        println!("[{}/{}] Probing {}...", idx + 1, total, f_path);
        let mut media = match probe::probe(&ffprobe, Path::new(&f_path), en) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("  Probe error: {e}");
                fail_count += 1;
                continue;
            }
        };
        media.source_root = root_opt;
        let pl = engine::plan(&render, &app_cfg, &media, paths, &hw);
        if !pl.errors.is_empty() {
            eprintln!("  Plan validation failed: {}", pl.errors.join("; "));
            fail_count += 1;
            continue;
        }
        if let Some(ideal) = jobs::existing_output(paths, &render, &media, &pl, en) {
            println!("  Skipped (verified existing output): {}", ideal.display());
            skipped_count += 1;
            continue;
        }
        let out_path = match engine::output_path(&render, &media, &pl, &reserved) {
            Ok(o) => o,
            Err(e) => {
                eprintln!("  Output path error: {e}");
                fail_count += 1;
                continue;
            }
        };
        reserved.push(out_path.clone());
        println!("  -> Output: {}", out_path.display());

        let res = rt.block_on(run_cli_single(paths, &hw, &render, &app_cfg, &media, &pl, &out_path, None, None));
        match res {
            Ok(()) => {
                println!("  Done: {}", out_path.display());
                ok_count += 1;
            }
            Err(e) => {
                eprintln!("  Failed: {e}");
                fail_count += 1;
            }
        }
    }

    println!("Batch finished: {ok_count} succeeded, {fail_count} failed, {skipped_count} skipped.");
    Some(if fail_count == 0 { 0 } else { 1 })
}

pub(crate) async fn run_cli_single(
    paths: &PortablePaths,
    hw: &crate::hw::Hardware,
    render: &RenderSettings,
    app_cfg: &settings::AppSettings,
    media: &probe::MediaInfo,
    plan: &engine::Plan,
    final_out: &Path,
    approved_tracks: Option<&crate::passthrough::PreparedTracks>,
    engine_log: Option<&Path>,
) -> Result<(), String> {
    run_cli_cancellable(paths,hw,render,app_cfg,media,plan,final_out,approved_tracks,
        engine_log,Arc::new(AtomicBool::new(false))).await
}

pub(crate) async fn run_cli_cancellable(
    paths: &PortablePaths,
    hw: &crate::hw::Hardware,
    render: &RenderSettings,
    app_cfg: &settings::AppSettings,
    media: &probe::MediaInfo,
    plan: &engine::Plan,
    final_out: &Path,
    approved_tracks: Option<&crate::passthrough::PreparedTracks>,
    engine_log: Option<&Path>,
    stop: Arc<AtomicBool>,
) -> Result<(), String> {
    let en = settings::is_english(&app_cfg.language);
    if let Some(parent) = final_out.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let ext = final_out.extension().unwrap_or_default().to_string_lossy();
    let partial = final_out.with_file_name(format!(".aus-{id}.partial.{ext}"));
    if stop.load(std::sync::atomic::Ordering::SeqCst) { return Err("cancelled".into()); }
    let orig_input = PathBuf::from(&media.path);

    if media.is_cbz {
        let cancelled = Arc::new(AtomicBool::new(false));
        crate::manga::run_cbz_volume(
            paths,
            hw,
            render,
            app_cfg,
            &orig_input,
            &partial,
            None,
            &cancelled,
            |cur_p, tot_p| {
                println!("    manga page {cur_p}/{tot_p}");
            },
        )
        .await?;
        fs::rename(&partial, final_out).map_err(|e| e.to_string())?;
        return Ok(());
    }

    if media.is_image {
        jobs::run_standalone_image(paths, render, app_cfg, media, plan, &partial, None, None).await?;
        fs::rename(&partial, final_out).map_err(|e| e.to_string())?;
        if render.media_server_ready {
            crate::sidecar::copy_media_server_assets_with_ffmpeg(&orig_input, final_out, Some(&paths.ffmpeg_exe()));
        }
        return Ok(());
    }

    let manifest = if crate::passthrough::is_video_export(render, media) {
        let (p, r, m, approved) = (paths.clone(), render.clone(), media.clone(), approved_tracks.cloned());
        Some(tokio::task::spawn_blocking(move || crate::passthrough::preflight(&p, &r, &m, approved.as_ref(), en))
            .await.map_err(|e| e.to_string())??)
    } else { None };
    let multi = render.trim_enabled && !render.multi_trim_ranges.is_empty();
    let trim_active = multi || (render.trim_enabled && (render.trim_start_sec > 0.001 || render.trim_end_sec > 0.001));
    let tonemap_active = render.color_mode == "tonemap_sdr" && engine::is_hdr_media(media);
    let (raw_sw, raw_sh) = media.video.as_ref().map(|v| (v.width, v.height)).unwrap_or((0, 0));
    let orig_crop_opt = engine::effective_crop_rect(render, raw_sw, raw_sh);
    let crop_active = orig_crop_opt.is_some();
    let restore_active = jobs::has_active_restore(render);
    let dims = orig_crop_opt.map(|(w,h,_,_)| (w,h)).unwrap_or((raw_sw,raw_sh));
    let descale = crate::wave5::effective_descaling_dims(render.descaling_height, dims.0, dims.1);
    let credit_mask = descale.filter(|_| render.protect_1080p_credits && !multi && !media.is_sequence)
        .map(|size| (size, dims, orig_crop_opt));
    let orig_trim_offset_sec = if trim_active && !multi { render.trim_start_sec.max(0.0) } else { 0.0 };
    let pre_mkv = paths.temp.join(format!("cli_{id}.pre.mkv"));

    let (stage_input, work_media, stage_settings, work_plan) =
        if media.is_sequence || trim_active || tonemap_active || crop_active || restore_active || descale.is_some() {
            let pre_filtered = tonemap_active || crop_active || restore_active || descale.is_some();
            jobs::run_pre_stage(None, en, paths, &orig_input, &pre_mkv, render, media, trim_active,
                tonemap_active, &stop).await?;
            let mut probed = probe::probe(&paths.ffprobe_exe(), &pre_mkv, en).map_err(|e| {
                let _ = fs::remove_file(&pre_mkv);
                e
            })?;
            probed.source_root = media.source_root.clone();
            probed.season_episode = media.season_episode;
            probed.attached_pics = media.attached_pics;

            let mut st_set = render.clone();
            st_set.multi_trim_ranges.clear();
            st_set.descaling_height = 0;
            st_set.internal_force_ffv1 = credit_mask.is_some();
            if trim_active && st_set.rife.exclude_enabled {
                st_set.rife.exclude_start_sec = (st_set.rife.exclude_start_sec - orig_trim_offset_sec).max(0.0);
                st_set.rife.exclude_end_sec = (st_set.rife.exclude_end_sec - orig_trim_offset_sec).max(0.0);
            }
            st_set.trim_enabled = false;
            st_set.trim_start_sec = 0.0;
            st_set.trim_end_sec = 0.0;
            st_set.crop.enabled = false;
            st_set.restore.enabled = false;
            if pre_filtered {
                st_set.deinterlace = "off".into();
            }
            if tonemap_active {
                st_set.color_mode = "preserve".into();
            }
            let wplan = engine::plan(&st_set, app_cfg, &probed, paths, hw);
            (pre_mkv.clone(), probed, st_set, wplan)
        } else {
            (orig_input.clone(), media.clone(), render.clone(), plan.clone())
        };

    let external = engine::rife_active_for_media(&stage_settings, &work_media).0
        && engine::uses_external_interpolation(&stage_settings);
    let interpolation = if external {
        println!("    {}", engine::interpolation_name(&stage_settings));
        let raw = engine::effective_rife_exclude_zones(render, media);
        let zones: Vec<_> = if multi {
            engine::project_interpolation_zones(&raw, &engine::effective_trim_segments(render, media.duration_ms.unwrap_or(0) as f64 / 1000.0))
        } else { raw.into_iter()
            .filter_map(|(start, end)| {
                let start = (start - orig_trim_offset_sec).max(0.0);
                let end = (end - orig_trim_offset_sec).max(0.0);
                (end > start).then_some((start, end))
            }).collect() };
        Some(crate::vsdrba::InterpolationScript::new(
            paths, &stage_input, &format!("cli_{id}"), &stage_settings,
            &zones,
        )?)
    } else {
        None
    };
    let mut pipe = interpolation.as_ref().map(|script| script.stream(None)).transpose()?;
    let aji_input = if external { Path::new("pipe:0") } else { &stage_input };
    let mut stream_cfg = app_cfg.clone();
    if external { stream_cfg.decoder = "cpu".into(); }
    let conf = paths.temp.join(format!("cli_{id}.conf"));
    fs::write(&conf, engine::conf_ini(&stage_settings, app_cfg, &work_media, &work_plan.backend, work_plan.native_fp8)).map_err(|e| e.to_string())?;
    let force_remux = work_plan.needs_remux || external || credit_mask.is_some();
    let aji_out = if force_remux {
        paths.temp.join(format!("cli_{id}.aji.mkv"))
    } else {
        partial.clone()
    };
    let inv = engine::aji_args(
        &stage_settings,
        &stream_cfg,
        &work_media,
        &work_plan,
        paths,
        aji_input,
        &aji_out,
        &conf,
        force_remux,
    );

    crate::components::require_runtime(&paths.aji_exe(), en)?;
    let mut cmd = proc::command(&paths.aji_exe());
    cmd.args(&inv.args)
        .stdin(pipe.as_mut().and_then(|stream| stream.input.take()).unwrap_or_else(std::process::Stdio::null))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    if let Some(log) = engine_log {
        cmd.arg("--log").arg(log);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    drop(cmd);
    if let Some(stdout) = child.stdout.take() {
        use tokio::io::{AsyncBufReadExt, BufReader};
        let mut lines = BufReader::new(stdout).lines();
        loop {
            let l = tokio::select! {
                line = lines.next_line() => match line { Ok(Some(l)) => l, _ => break },
                _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {
                    if stop.load(std::sync::atomic::Ordering::SeqCst) {
                        let _ = child.start_kill();
                        break;
                    }
                    continue;
                }
            };
            if let Some(p) = jobs::parse_progress(&l) {
                if p.phase == "encode" && p.frame % 48 == 0 {
                    println!("    frame {}/{} ({:.1} fps, {}%)", p.frame, p.total, p.fps, p.pct);
                }
            }
        }
    }
    let st = loop {
        if stop.load(std::sync::atomic::Ordering::SeqCst) { let _ = child.start_kill(); }
        tokio::select! {
            result = child.wait() => break result.map_err(|e| e.to_string())?,
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
    };
    let input_status = if let Some(mut stream) = pipe {
        if !st.success() { let _ = stream.child.start_kill(); }
        stream.finish().await
    } else { Ok(()) };
    let _ = fs::remove_file(&conf);
    if !st.success() || input_status.is_err() {
        let _ = fs::remove_file(&pre_mkv);
        let _ = fs::remove_file(&aji_out);
        let _ = fs::remove_file(&partial);
        return input_status.and_then(|_| Err(format!("aji_encode exited with {:?}", st.code())));
    }

    if matches!(render.container.as_str(), "seq_png" | "seq_webp") {
        let result = jobs::write_sequence(paths, &stage_settings, &aji_out, final_out).await;
        let _ = fs::remove_file(&aji_out);
        let _ = fs::remove_file(&pre_mkv);
        return result;
    }

    if force_remux {
        let mid = probe::probe(&paths.ffprobe_exe(), &aji_out, en)?;
        let post_vfs = jobs::post_video_filters(paths, &stage_settings);
        let combined_vf = if post_vfs.is_empty() { None } else { Some(post_vfs.join(",")) };
        let trim_dur_opt = if trim_active {
            work_media.duration_ms.map(|d| (d as f64 / 1000.0).max(0.1))
        } else {
            None
        };

        let result = async {
            let args = jobs::remux_args(
                &stage_settings, &work_media, &mid, &work_plan, combined_vf.as_deref(),
                &aji_out, &orig_input, manifest.as_ref(), &paths.ffprobe_exe(),
                orig_trim_offset_sec, trim_dur_opt, credit_mask, &partial,
            )?;
            proc::command(&paths.ffmpeg_exe()).args(&args).output().await.map_err(|e| e.to_string())
        }.await;
        let _ = fs::remove_file(&aji_out);
        let _ = fs::remove_file(&pre_mkv);
        let out = result?;
        if !out.status.success() {
            let _ = fs::remove_file(&partial);
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
    } else {
        let _ = fs::remove_file(&pre_mkv);
    }

    let verified = (|| {
        let out_media = probe::probe(&paths.ffprobe_exe(), &partial, en)?;
        jobs::verify(&work_media, &out_media, &work_plan, &stage_settings, en)?;
        if let Some(source) = &manifest {
            let actual = crate::passthrough::Manifest::read(&paths.ffprobe_exe(), &partial)?;
            crate::passthrough::verify(source, &actual, en)?;
        }
        Ok::<_, String>(out_media)
    })();
    let out_media = verified.map_err(|e| {
        let _ = fs::remove_file(&partial);
        format!("Output verification failed: {e}")
    })?;

    if let Err(error)=jobs::decode_check(None,&paths.ffmpeg_exe(),&partial,app_cfg.deep_verify,
        en,out_media.duration_ms.unwrap_or(0)).await {
        let _=fs::remove_file(&partial);
        return Err(error);
    }
    fs::rename(&partial, final_out).map_err(|e| e.to_string())?;
    if render.media_server_ready {
        crate::sidecar::copy_media_server_assets_with_ffmpeg(&orig_input, final_out, Some(&paths.ffmpeg_exe()));
    }
    if matches!(render.scene_cut_mode.as_str(), "markers" | "clips") {
        let fps_val = work_plan.out_fps_num.max(1) as f64 / work_plan.out_fps_den.max(1) as f64;
        let _ = crate::advisor::process_scene_cuts(
            &paths.ffmpeg_exe(),
            final_out,
            out_media.duration_ms,
            fps_val,
            &render.scene_cut_mode,
        );
    }
    Ok(())
}

/// Generates a portable Windows `.bat` script for scheduled or unattended CLI batch execution.
pub fn generate_bat_script(
    paths: &PortablePaths,
    render: &RenderSettings,
    profile_name: Option<&str>,
    inputs: &[String],
) -> String {
    let exe_path = std::env::current_exe()
        .ok()
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("AnimeUpscaleStudio.exe")))
        .unwrap_or_else(|| paths.root.join("AnimeUpscaleStudio.exe"));
    let q = |s: &str| {
        let mut clean = s.replace('"', "").replace('%', "%%");
        if clean.ends_with('\\') {
            clean.push('\\');
        }
        format!("\"{clean}\"")
    };
    let mut cmd_parts = vec![q(&exe_path.to_string_lossy()), "--cli".to_string()];
    if let Some(prof) = profile_name.filter(|s| !s.trim().is_empty()) {
        cmd_parts.push("--profile".into());
        cmd_parts.push(q(prof.trim()));
    }
    if !render.output_dir.trim().is_empty() {
        cmd_parts.push("--output-dir".into());
        cmd_parts.push(q(render.output_dir.trim()));
    }
    if inputs.is_empty() {
        cmd_parts.push("--input".into());
        cmd_parts.push("\"%~1\"".into());
    } else {
        for inp in inputs {
            cmd_parts.push("--input".into());
            cmd_parts.push(q(inp));
        }
    }

    format!(
        "@echo off\r\n\
         chcp 65001 >nul\r\n\
         echo ========================================================\r\n\
         echo   Anime Upscale Studio -- Batch CLI Runner\r\n\
         echo ========================================================\r\n\
         {}\r\n\
         if errorlevel 1 (\r\n\
           echo.\r\n\
           echo [ERROR] Batch completed with errors.\r\n\
           pause\r\n\
           exit /b 1\r\n\
         )\r\n\
         echo.\r\n\
         echo [OK] All tasks completed successfully.\r\n\
         pause\r\n",
        cmd_parts.join(" ")
    )
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires bundled Windows engine, Vulkan and media fixtures; see app/README.md"]
    fn passthrough_render_smoke() {
        use super::*;
        use std::collections::BTreeMap;

        fn required(name: &str) -> PathBuf {
            PathBuf::from(std::env::var_os(name).unwrap_or_else(|| panic!("Set {name}")))
        }
        fn inspect(paths: &PortablePaths, file: &Path) -> probe::MediaInfo {
            probe::probe(&paths.ffprobe_exe(), file, true).unwrap()
        }
        #[derive(Debug)]
        struct Packet {
            hash: String,
            pts: Option<f64>,
        }
        fn payload(paths: &PortablePaths, file: &Path, media: &probe::MediaInfo) -> BTreeMap<u32, Vec<Packet>> {
            let indexes: Vec<_> = media.audio.iter().chain(&media.subtitles).map(|t| t.index).collect();
            let ffprobe = paths.ffprobe_exe();
            let start = crate::passthrough::Manifest::read(&ffprobe, file).unwrap().video_start();
            let result = proc::std_command(&ffprobe)
                .args(["-v", "error", "-of", "json", "-show_packets", "-show_data_hash", "sha256",
                    "-show_entries", "packet=stream_index,pts_time,data_hash"]).arg(file).output().unwrap();
            assert!(result.status.success());
            let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            let mut tracks = BTreeMap::<u32, Vec<Packet>>::new();
            for packet in json["packets"].as_array().unwrap() {
                let stream = packet["stream_index"].as_u64().unwrap() as u32;
                if let Some(position) = indexes.iter().position(|&i| i == stream) {
                    tracks.entry(position as u32).or_default().push(Packet {
                        hash: packet["data_hash"].as_str().unwrap().into(),
                        pts: packet["pts_time"].as_str().and_then(|value| value.parse::<f64>().ok()).map(|pts| pts - start),
                    });
                }
            }
            tracks
        }
        fn video_timestamps(paths: &PortablePaths, file: &Path) -> Vec<f64> {
            let result = proc::std_command(&paths.ffprobe_exe())
                .args(["-v", "error", "-select_streams", "V:0", "-show_packets",
                    "-show_entries", "packet=pts_time", "-of", "json"])
                .arg(file).output().unwrap();
            assert!(result.status.success());
            let json: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
            let mut pts: Vec<f64> = json["packets"].as_array().unwrap().iter()
                .map(|packet| packet["pts_time"].as_str().unwrap().parse().unwrap()).collect();
            pts.sort_by(f64::total_cmp);
            pts
        }

        let fixtures = required("STUDIO_PASSTHROUGH_FIXTURES");
        let runtime = required("STUDIO_PASSTHROUGH_COMPONENTS");
        let work = fixtures.join(format!("results-{}", uuid::Uuid::new_v4()));
        let mut paths = PortablePaths::resolve_at(work.clone());
        paths.engine = runtime.join("data/components/engine");
        paths.models = runtime.join("data/models");
        paths.rife_models = paths.models.join("rife");
        let hw = crate::hw::detect(&paths.aji_exe(), true);
        let config = settings::AppSettings { backend: "vulkan".into(), decoder: "cpu".into(), language: "en".into(), ..Default::default() };
        let mut options = RenderSettings::default();
        options.encode.encoder = "libx264".into();
        options.encode.pix_fmt = "yuv420p".into();
        options.encode.preset = "ultrafast".into();
        let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let input = |name: &str| fixtures.join(name);
        let render = |name: &str, target: &str, settings: &RenderSettings| {
            let file = input(name);
            let src = inspect(&paths, &file);
            let plan = engine::plan(settings, &config, &src, &paths, &hw);
            assert!(plan.errors.is_empty(), "{} {:?}", name, plan.errors);
            let dest = work.join(target);
            rt.block_on(run_cli_single(&paths, &hw, settings, &config, &src, &plan, &dest, None, None))
                .unwrap_or_else(|e| panic!("{target}: {e}"));
            (file, src, dest)
        };

        let incompatible = inspect(&paths, &input("original.mkv"));
        let mut mp4 = options.clone();
        mp4.container = "mp4".into();
        let problems = engine::plan(&mp4, &config, &incompatible, &paths, &hw).errors;
        assert!(problems.iter().any(|e| e.contains("attachments")), "{problems:?}");
        let error = crate::passthrough::preflight(&paths, &mp4, &incompatible, None, true).unwrap_err();
        assert!(error.contains("Choose MKV"), "{error}");
        assert!(!work.join("incompatible.mp4").exists());
        let mut clipped = options.clone();
        clipped.trim_enabled = true;
        clipped.trim_start_sec = 0.4;
        assert!(engine::plan(&clipped, &config, &incompatible, &paths, &hw).errors.iter().any(|e| e.contains("timeline")));
        assert!(engine::plan_preview(&clipped, &config, &incompatible, &paths, &hw).errors.is_empty());

        let named = inspect(&paths, &input("named.mkv"));
        let prepared = crate::passthrough::prepare(&paths, &mp4, &named, true).unwrap();
        assert!(prepared.changes.is_empty(), "{:?}", prepared.changes);
        let mut dnx = options.clone();
        dnx.container = "mov".into();
        dnx.encode.encoder = "dnxhd".into();
        dnx.encode.pix_fmt = "yuv420p10".into();
        dnx.encode.preset.clear();
        let (_, _, mov) = render("named.mkv", "dnxhr.mov", &dnx);
        assert_eq!(inspect(&paths, &mov).video.unwrap().profile.as_deref(), Some("DNXHR HQX"));

        let mut skip = mp4.clone();
        skip.output_dir = work.to_string_lossy().into_owned();
        let skip_plan = engine::plan(&skip, &config, &named, &paths, &hw);
        let ideal = engine::ideal_output_path(&skip, &named, &skip_plan).unwrap();
        fs::write(&ideal, [0; 2048]).unwrap();
        assert!(jobs::existing_output(&paths, &skip, &named, &skip_plan, true).is_none());
        let new_output = engine::output_path(&skip, &named, &skip_plan, &[]).unwrap();
        assert_ne!(ideal, new_output);
        let (_, _, verified_output) = render("named.mkv", "skip-control.mp4", &mp4);
        fs::copy(&verified_output, &ideal).unwrap();
        for _ in 0..std::env::var("STUDIO_MP4_CHECKS").ok().and_then(|n| n.parse::<usize>().ok()).unwrap_or(5) {
            assert_eq!(jobs::existing_output(&paths, &skip, &named, &skip_plan, true), Some(ideal.clone()));
        }
        let copied = inspect(&paths, &ideal);
        assert!(skip.skip_existing_outputs, "skip must be enabled for this test");
        jobs::verify(&named, &copied, &skip_plan, &skip, true).unwrap();
        assert!(copied.container.split(',').any(|entry| entry=="mov"), "{}", copied.container);
        assert_eq!(jobs::existing_output(&paths, &skip, &named, &skip_plan, true), Some(ideal));

        let mut trim = options.clone();
        trim.trim_enabled = true;
        trim.trim_start_sec = 0.6;
        trim.trim_end_sec = 1.4;
        let (_, _, clip) = render("silent.mp4", "accurate-trim.mkv", &trim);
        assert_eq!(video_timestamps(&paths, &clip).len(), 19);

        let source = input("convert.mkv");
        let source_media = inspect(&paths, &source);
        let plan = engine::plan(&mp4, &config, &source_media, &paths, &hw);
        assert!(plan.errors.is_empty(), "{:?}", plan.errors);
        let dest = work.join("approved.mp4");
        let rejected = rt.block_on(run_cli_single(&paths, &hw, &mp4, &config, &source_media, &plan, &dest, None, None)).unwrap_err();
        assert!(rejected.contains("approve track conversion") && !dest.exists(), "{rejected}");
        let approved = crate::passthrough::prepare(&paths, &mp4, &source_media, true).unwrap();
        let codecs: Vec<_> = approved.changes.iter().map(|track| (track.from.as_str(), track.to.as_str())).collect();
        assert_eq!(codecs, [("wavpack", "alac"), ("ass", "mov_text")]);
        rt.block_on(run_cli_single(&paths, &hw, &mp4, &config, &source_media, &plan, &dest, Some(&approved), None)).unwrap();
        let actual = inspect(&paths, &dest);
        assert_eq!(actual.audio.iter().map(|t| t.codec.as_str()).collect::<Vec<_>>(), ["aac", "alac"]);
        assert_eq!(actual.audio[0].title.as_deref(), Some("Named AAC"));
        assert_eq!(actual.audio[1].title.as_deref(), Some("Commentary"));
        assert_eq!(actual.subtitles[0].codec, "mov_text");
        let original_audio = payload(&paths, &source, &source_media);
        let final_audio = payload(&paths, &dest, &actual);
        assert!(original_audio[&0].iter().map(|p| &p.hash).eq(final_audio[&0].iter().map(|p| &p.hash)));
        let text = proc::std_command(&paths.ffmpeg_exe())
            .args(["-v", "error", "-i"]).arg(&dest)
            .args(["-map", "0:s:0", "-f", "srt", "pipe:1"]).output().unwrap();
        assert!(text.status.success() && String::from_utf8_lossy(&text.stdout).contains("Fixture"));
        println!("approved.mp4: named AAC copied, delayed WavPack to ALAC, ASS to mov_text");

        for (src_name, out_name, container, interpolate) in [
            ("original.mkv", "copied.mkv", "mkv", false),
            ("named.mkv", "named.mp4", "mp4", false),
            ("baked.mp4", "baked.mp4", "mp4", false),
            ("baked.mp4", "baked.mov", "mov", false),
            ("timed.mp4", "cropped.mp4", "mp4", false),
            ("shifted.mkv", "shifted.mkv", "mkv", false),
            ("vfr.mp4", "vfr.mp4", "mp4", false),
            ("silent.mp4", "silent.mkv", "mkv", false),
            ("original.mkv", "rife.mkv", "mkv", true),
        ] {
            let mut settings = options.clone();
            settings.container = container.into();
            settings.rife.enabled = interpolate;
            settings.preserve_vfr = out_name == "vfr.mp4";
            if out_name == "cropped.mp4" {
                settings.crop = settings::CropSettings { enabled: true, w: 304, h: 224, x: 8, y: 8 };
            }
            let (file, src, dest) = render(src_name, out_name, &settings);
            let actual = inspect(&paths, &dest);
            if settings.preserve_vfr {
                assert!(src.video.as_ref().unwrap().vfr);
                let expected = video_timestamps(&paths, &file);
                let produced = video_timestamps(&paths, &dest);
                assert_eq!(expected.len(), produced.len(), "{out_name}");
                for (a, b) in expected.iter().zip(produced) {
                    assert!((a - b).abs() <= 0.003, "{out_name} video timestamp: {a} vs {b}");
                }
            }
            let original_packets = payload(&paths, &file, &src);
            let exported_packets = payload(&paths, &dest, &actual);
            assert!(original_packets.keys().eq(exported_packets.keys()), "{out_name}");
            for (track, expected) in &original_packets {
                let produced = &exported_packets[track];
                assert_eq!(expected.len(), produced.len(), "{out_name} track {track}");
                for (idx, (a, b)) in expected.iter().zip(produced).enumerate() {
                    assert_eq!(a.hash, b.hash, "{out_name} track {track} packet {idx}");
                    let same_time = match (a.pts, b.pts) {
                        (Some(a), Some(b)) => (a - b).abs() <= 0.003,
                        (None, None) => true,
                        _ => false,
                    };
                    assert!(same_time, "{out_name} track {track} packet {idx}: {:?} vs {:?}", a.pts, b.pts);
                }
            }
            assert!(src.duration_ms.unwrap().abs_diff(actual.duration_ms.unwrap()) <= 45, "{out_name}");
            if interpolate {
                let video = actual.video.as_ref().unwrap();
                assert_eq!(video.fps_num, 48 * video.fps_den);
            }
            println!("{out_name}: stream order, flags, metadata, relative timing and packet hashes verified");
        }
        for ext in ["png", "webp"] {
            let mut settings = options.clone();
            settings.container = format!("seq_{ext}");
            let (_, _, dest) = render("original.mkv", &format!("frames-{ext}"), &settings);
            let files: Vec<_> = std::fs::read_dir(dest).unwrap().map(|e| e.unwrap().path()).collect();
            assert_eq!(files.len(), 48);
            assert!(files.iter().all(|file| file.extension().is_some_and(|e| e == ext)));
        }
        println!("Fixtures exported to {}", work.display());
    }
    use super::*;

    #[test]
    fn cli_args_and_bat_generation_work() {
        assert!(parse_cli_args(&["Ep01.mkv".into()]).is_none());
        let parsed = parse_cli_args(&[
            "--cli".into(),
            "--profile".into(),
            "4K Blu-ray".into(),
            "--input".into(),
            "D:\\Anime\\Ep01.mkv".into(),
            "--recursive".into(),
        ])
        .unwrap();
        assert_eq!(parsed.profile.as_deref(), Some("4K Blu-ray"));
        assert_eq!(parsed.inputs, vec!["D:\\Anime\\Ep01.mkv"]);
        assert!(parsed.recursive);

        let tmp = std::env::temp_dir();
        let p = PortablePaths {
            root: tmp.clone(),
            data: tmp.join("data"),
            components: tmp.join("data/components"),
            engine: tmp.join("data/components/engine"),
            vsdrba: tmp.join("data/components/vsdrba"),
            models: tmp.join("data/models"),
            rife_models: tmp.join("data/models/rife"),
            runtime: tmp.join("data/runtime"),
            cache: tmp.join("data/cache"),
            downloads: tmp.join("data/downloads"),
            settings_dir: tmp.join("data/settings"),
            queue_dir: tmp.join("data/queue"),
            logs: tmp.join("data/logs"),
            previews: tmp.join("data/previews"),
            temp: tmp.join("data/temp"),
            webview: tmp.join("data/webview"),
            error: None,
        };
        let mut r = RenderSettings::default();
        r.output_dir = "D:\\Out\\".into();
        let bat = generate_bat_script(&p, &r, Some("100% Clean"), &["D:\\Mob 100% - 01.mkv".into()]);
        assert!(bat.contains("chcp 65001"));
        assert!(bat.contains("--cli --profile \"100%% Clean\" --output-dir \"D:\\Out\\\\\" --input \"D:\\Mob 100%% - 01.mkv\""));
    }
}
