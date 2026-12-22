// Anime Upscale Studio — portable native Windows 11 x64 studio
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod updates;
mod advisor;
mod lab;
mod faces;
mod catalog;
mod track_audit;
mod director;
mod analytics;
mod automation;
mod commands;
mod components;
mod engine;
mod gpu_telemetry;
mod hw;
mod jobs;
mod lan;
mod lut;
mod manga;
mod models;
mod portable;
mod preview;
mod render_probe;
mod queue_probe;
mod probe;
mod proc;
mod settings;
mod sidecar;
mod sizecalc;
mod studio_extra;
mod texture_preview;
mod passthrough;
mod vsdrba;
mod wave5;

fn show_unwritable_dialog(msg: &str, en: bool) {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let title_str = if en {
        "Anime Upscale Studio — Portable Folder Error"
    } else {
        "Anime Upscale Studio — Ошибка портативной папки"
    };
    let title: Vec<u16> = std::ffi::OsStr::new(title_str)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let body: Vec<u16> = std::ffi::OsStr::new(msg)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

#[cfg(windows)]
fn apply_win32_window_polish(win: &tauri::WebviewWindow) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_ROUND,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, LoadImageW, SendMessageW, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED,
        SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, WM_SETICON,
    };

    let Ok(raw_hwnd) = win.hwnd() else {
        return;
    };
    let hwnd = raw_hwnd.0;

    unsafe {
        // Native Windows 11 dark frame & rounded DWM corners
        let dark_mode: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            &dark_mode as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        let corner_pref: i32 = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            &corner_pref as *const _ as *const _,
            std::mem::size_of::<i32>() as u32,
        );

        // Bind embedded PE RT_GROUP_ICON (#1) to both taskbar (ICON_BIG) and caption/Alt+Tab (ICON_SMALL)
        let hinst = GetModuleHandleW(std::ptr::null());
        let res_id = 1usize as *const u16;
        let big_w = GetSystemMetrics(SM_CXICON).max(64);
        let big_h = GetSystemMetrics(SM_CYICON).max(64);
        let sm_w = GetSystemMetrics(SM_CXSMICON).max(16);
        let sm_h = GetSystemMetrics(SM_CYSMICON).max(16);

        let hicon_big = LoadImageW(hinst, res_id, IMAGE_ICON, big_w, big_h, LR_SHARED);
        if !hicon_big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG as usize, hicon_big as isize);
        }
        let hicon_sm = LoadImageW(hinst, res_id, IMAGE_ICON, sm_w, sm_h, LR_SHARED);
        if !hicon_sm.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL as usize, hicon_sm as isize);
        }
    }
}

fn main() {
    // Child processes inherit this mode. A missing DLL must not block setup
    // with an interactive Windows loader dialog during a concurrent file change.
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug::{GetErrorMode, SetErrorMode, SEM_FAILCRITICALERRORS};
        SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS);
    }
    if let Some(code) = automation::try_run_headless_cli() {
        std::process::exit(code);
    }
    let paths = portable::PortablePaths::resolve();

    // Never silently fall back to %LOCALAPPDATA% if the portable folder is read-only.
    // CLI flag `--test-unwritable-exit` lets automated tests verify non-zero exit without blocking on MessageBox.
    if let Some(err) = &paths.error {
        let en = settings::system_language() == "en";
        let full_msg = if en {
            format!(
                "{err}\n\nThis application runs strictly in portable mode and never stores data silently in AppData."
            )
        } else {
            format!(
                "{err}\n\nПриложение работает строго портативно и не сохраняет данные скрытно в AppData."
            )
        };
        if std::env::args().any(|a| a == "--test-unwritable-exit") {
            eprintln!("{full_msg}");
            std::process::exit(2);
        }
        show_unwritable_dialog(&full_msg, en);
        std::process::exit(2);
    }

    let startup_settings = settings::load(&paths);
    let _instance_lock = match paths.lock_studio() {
        Ok(lock) => lock,
        Err(error) => {
            let en = settings::is_english(&startup_settings.language);
            let message = if error.raw_os_error() == Some(32) {
                if en { "Anime Upscale Studio is already open from this folder.".into() }
                else { "Anime Upscale Studio из этой папки уже открыта.".into() }
            } else if en {
                format!("Could not lock the portable studio folder: {error}")
            } else {
                format!("Не удалось заблокировать папку портативной студии: {error}")
            };
            show_unwritable_dialog(&message, en);
            std::process::exit(2);
        }
    };
    if let Err(error) = paths.backup_before_v2() {
        let message = if settings::is_english(&startup_settings.language) {
            format!("Cannot back up the studio configuration. Check disk space and permissions. {error}")
        } else {
            format!("Не удалось сохранить копию настроек. Проверьте место на диске и права записи. {error}")
        };
        show_unwritable_dialog(&message, settings::is_english(&startup_settings.language));
        std::process::exit(2);
    }
    paths.cleanup_startup(startup_settings.keep_logs_days);
    components::sync_aji_runtime_json(&paths);

    let startup_files = automation::StartupArgsState(std::sync::Mutex::new(
        automation::collect_startup_file_args(),
    ));
    let queue = jobs::Queue::load(&paths);
    let webview_dir = paths.webview.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(paths)
        .manage(queue)
        .manage(preview::PreviewState::default())
        .manage(texture_preview::PreviewSurface::default())
        .manage(components::ComponentManager::default())
        .manage(commands::BenchmarkState::default())
        .manage(commands::ExportApprovals::default())
        .manage(lan::LanState::default())
        .manage(automation::WatchState::default())
        .manage(automation::ScheduleState::default())
        .manage(automation::GameGuardState::default())
        .manage(startup_files)
        .setup(move |app| {
            let mut builder = tauri::WebviewWindowBuilder::new(
                app,
                "main",
                tauri::WebviewUrl::App("index.html".into()),
            )
            .title("Anime Upscale Studio")
            .inner_size(1360.0, 880.0)
            .min_inner_size(860.0, 600.0)
            .decorations(false)
            .shadow(true)
            .center()
            .data_directory(webview_dir);

            let embedded_icon =
                tauri::image::Image::from_bytes(include_bytes!("../icons/128x128@2x.png"))
                    .ok()
                    .or_else(|| app.default_window_icon().cloned());
            if let Some(icon) = embedded_icon {
                builder = builder.icon(icon)?;
            }

            let window = builder.build()?;
            #[cfg(windows)]
            apply_win32_window_polish(&window);

            let win_cl = window.clone();
            window.on_window_event(move |ev| {
                automation::handle_window_event(&win_cl, ev);
            });

            automation::setup_tray(app.handle());
            lan::sync_server(app.handle());
            automation::sync_watcher(app.handle());
            automation::sync_scheduler(app.handle());
            automation::sync_game_guard(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::refresh_hardware,
            commands::probe_paths,
            commands::plan_render,
            commands::encoder_meta,
            commands::enqueue_jobs,
            commands::resolve_track_approval,
            commands::queue_start,
            commands::enqueue_model_comparison,
            commands::scan_interpolation_motion,
            commands::queue_stop_after_current,
            commands::queue_cancel,
            commands::queue_retry,
            commands::queue_remove,
            commands::queue_clear_finished,
            commands::queue_move,
            commands::read_job_log,
            commands::preview_frame,
            commands::close_preview,
            commands::wizard_source_frame,
            commands::get_live_job_frame,
            texture_preview::texture_preview_surface,
            commands::queue_source_frame,
            commands::queue_live_clip,
            commands::queue_preview_frame,
            commands::queue_interpolation_frames,
            commands::queue_preview_clip,
            commands::get_components,
            commands::install_component,
            components::update_managed_engine,
            commands::remove_component,
            commands::cancel_component,
            commands::verify_component,
            commands::save_app_settings,
            commands::save_profile,
            commands::delete_profile,
            commands::get_storage_stats,
            commands::clear_caches,
            commands::read_notices,
            commands::reveal_path,
            commands::open_path_default,
            commands::get_gpu_telemetry,
            commands::refresh_models,
            commands::queue_toggle_pause,
            commands::save_png_bytes,
            commands::trigger_power_action,
            commands::run_gpu_benchmark,
            render_probe::run_render_probe,
            queue_probe::probe_render_queue,
            queue_probe::apply_queue_probe_backend,
            commands::cancel_gpu_benchmark,
            commands::detect_crop_bounds,
            commands::analyze_source_media,
            advisor::cancel_source_analysis,
            commands::get_filmstrip,
            lab::scan_quality,
            catalog::episode_details,
            catalog::local_catalog,
            director::project_art,
            director::episode_map,
            director::cancel_inspection,
            director::cancel_audit,
            director::audit_result,
            director::screen_result,
            director::capture_result,
            commands::screening_tracks,
            commands::read_preferences,
            commands::read_workspace,
            commands::save_workspace,
            commands::replace_user_profiles,
            commands::export_split_video,
            commands::inspect_output_file,
            commands::export_job_contact_sheet,
            commands::export_job_animated,
            commands::queue_update_job,
            commands::export_profile_json,
            commands::import_profile_json,
            commands::export_bat_file,
            commands::get_lan_info,
            commands::export_lan_certificate,
            commands::check_component_links,
            components::check_upstream_versions,
            updates::studio_release,
            updates::download_studio,
            commands::inspect_and_install_onnx,
            commands::remove_custom_onnx_cmd,
            commands::probe_sequence_folder,
            commands::preview_quad_models,
            commands::preview_roi_models,
            commands::optimize_crf_cmd,
            commands::extract_oped_cmd,
            commands::preflight_batch_cmd,
            commands::generate_release_sheet_cmd,
            commands::save_text_file,
            commands::hunt_wallpapers_cmd,
            commands::export_live_wallpaper_cmd,
            commands::test_webhook_cmd,
            commands::get_studio_analytics,
            commands::reset_studio_analytics,
            commands::get_explorer_menu_status,
            commands::set_explorer_menu_cmd,
            commands::detect_native_res_cmd,
            commands::compute_vmaf_cambi_cmd,
            commands::compare_external_videos_cmd,
            commands::list_trt_engines_cmd,
            commands::delete_trt_engine_cmd,
            commands::prewarm_trt_engines_cmd,
            commands::open_mpv_compare_cmd,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Anime Upscale Studio");
}
