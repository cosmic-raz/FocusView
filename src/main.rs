#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod agent_ui;
mod ai_workspace;
mod analysis_ui;
mod association_ui;
mod audio_sessions;
mod background_ui;
mod browser;
mod browser_ui;
mod catalog;
mod components_ui;
mod decoder;
mod edit_model;
mod edit_pixels;
mod edit_ui;
mod edit_worker;
mod erase_ui;
mod external_runtime;
mod external_ui;
mod favorite_availability;
mod favorite_labels;
mod favorite_paths;
mod favorite_projection_runtime;
mod favorite_projection_ui;
mod favorites_ui;
mod file_actions;
mod folder_index;
mod geometry;
mod gpu_cache;
mod handoff_runtime;
mod handoff_ui;
mod held_navigation;
mod library_jobs;
mod library_jobs_runtime;
mod library_jobs_ui;
mod library_ui;
mod live_folder;
#[cfg(all(test, windows))]
mod m5_acceptance;
mod m5_animation;
#[cfg(windows)]
mod m5_avif;
#[cfg(windows)]
mod m5_color;
#[cfg(windows)]
mod m5_display;
mod m5_formats;
mod m5_gif;
#[cfg(windows)]
mod m5_hdr;
mod m5_heif;
mod m5_icon;
#[cfg(windows)]
mod m5_jxl;
mod m5_pixels;
#[cfg(windows)]
mod m5_png;
#[cfg(windows)]
mod m5_system_media;
mod m5_webp;
#[cfg(windows)]
mod metadata_edit_ui;
#[cfg(windows)]
mod metadata_recovery;
#[cfg(windows)]
mod metadata_recovery_ui;
#[cfg(windows)]
mod metadata_runtime;
#[cfg(all(test, windows))]
mod metadata_stage_tests;
#[cfg(windows)]
mod metadata_transaction;
#[cfg(windows)]
mod metadata_ui;
#[cfg(windows)]
mod metadata_writer;
mod model;
mod model_input;
mod model_ui;
#[cfg(windows)]
mod native_shell;
#[cfg(windows)]
mod native_window_gestures;
mod opening;
mod path_identity;
mod performance;
mod preferences;
mod preferences_file;
mod preferences_runtime;
mod preferences_transforms;
mod preferences_value;
mod preferences_window;
mod quicklook;
mod refinement;
mod semantic_ui;
mod shutdown;
mod telemetry_pixels;
mod telemetry_runtime;
mod telemetry_ui;
#[cfg(windows)]
mod thumbnail_drag;
mod thumbnails;
mod toolbar_proximity;
#[cfg(windows)]
mod tray_handoff;
mod ui_accessibility;
mod ui_chrome;
mod ui_fonts;
mod ui_motion;
mod upscale_ui;
mod view_handoff;
mod viewer;
mod viewer_background;
mod viewer_shortcuts;
#[cfg(windows)]
mod windows_imaging;
mod worker_slots;

use std::path::PathBuf;

#[cfg(windows)]
fn harden_dll_search_order() {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetDefaultDllDirectories(directory_flags: u32) -> i32;
    }
    const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x0000_1000;
    // SAFETY: Restricts implicit DLL search paths to the application folder,
    // System32, and explicit AddDllDirectory directories before loading modules.
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    }
}

#[cfg(windows)]
fn show_error_dialog(title: &str, message: &str) {
    use windows::{
        Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW},
        core::PCWSTR,
    };
    let wide_title: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    let wide_msg: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
    // SAFETY: NUL-terminated UTF-16 buffers outlive the modal call.
    unsafe {
        let _ = MessageBoxW(
            None,
            PCWSTR(wide_msg.as_ptr()),
            PCWSTR(wide_title.as_ptr()),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn report_startup_error(title: &str, message: &str) {
    eprintln!("{title}: {message}");
    #[cfg(windows)]
    if std::env::var_os("FOCUSVIEW_NO_ERROR_DIALOG").is_none() {
        show_error_dialog(title, message);
    }
}

fn crash_log_path() -> Option<PathBuf> {
    std::env::var_os("FOCUSVIEW_PROFILE_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join("FocusView"))
        })
        .map(|dir| dir.join("crash.log"))
}

fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
            (*s).to_owned()
        } else if let Some(s) = info.payload().downcast_ref::<String>() {
            s.clone()
        } else {
            "unknown panic payload".to_owned()
        };
        let location = info.location().map_or_else(
            || "unknown location".to_owned(),
            |loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()),
        );
        let thread = std::thread::current()
            .name()
            .unwrap_or("unnamed")
            .to_owned();
        let build = option_env!("FOCUSVIEW_BUILD_IDENTITY").unwrap_or("0.1.0");
        let timestamp = chrono::Utc::now().to_rfc3339();
        let entry = format!(
            "[{timestamp}] FocusView {build} panic on thread '{thread}' at {location}: {payload}\n"
        );
        let mut logged_to = None;
        if let Some(path) = crash_log_path()
            && let Some(parent) = path.parent()
            && std::fs::create_dir_all(parent).is_ok()
        {
            let rotate = std::fs::metadata(&path).is_ok_and(|m| m.len() > 1024 * 1024);
            if rotate {
                let _ = std::fs::rename(&path, path.with_extension("log.old"));
            }
            if let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                use std::io::Write;
                if file.write_all(entry.as_bytes()).is_ok() {
                    let _ = file.flush();
                    logged_to = Some(path);
                }
            }
        }
        previous(info);
        #[cfg(all(windows, not(debug_assertions)))]
        if std::env::var_os("FOCUSVIEW_NO_ERROR_DIALOG").is_none() {
            let detail = match logged_to {
                Some(path) => format!(
                    "FocusView encountered an unexpected internal error and must close.\n\nLocation: {location}\nDiagnostic log: {}",
                    path.display()
                ),
                None => format!(
                    "FocusView encountered an unexpected internal error and must close.\n\nLocation: {location}"
                ),
            };
            show_error_dialog("FocusView Unexpected Error", &detail);
        }
        #[cfg(not(all(windows, not(debug_assertions))))]
        let _ = logged_to;
    }));
}

fn load_app_icon() -> Option<std::sync::Arc<eframe::egui::IconData>> {
    const ICON_PNG: &[u8] = include_bytes!("../assets/focusview-icon.png");
    let decoded = image::load_from_memory_with_format(ICON_PNG, image::ImageFormat::Png).ok()?;
    let rgba = decoded.into_rgba8();
    let (width, height) = rgba.dimensions();
    Some(std::sync::Arc::new(eframe::egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    }))
}

fn main() -> eframe::Result {
    #[cfg(windows)]
    harden_dll_search_order();
    install_panic_hook();

    let diagnostics = performance::Trace::from_env().unwrap_or_else(|error| {
        report_startup_error(
            "FocusView Startup Error",
            &format!("Cannot start isolated performance session: {error}"),
        );
        std::process::exit(2);
    });
    let benchmark = diagnostics.active();
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "focusview_rust=info,warn".into()),
        )
        .with_target(false)
        .init();

    let mut start_in_tray = false;
    let mut request_quit = false;
    let mut opening: Option<PathBuf> = None;
    for arg in std::env::args_os().skip(1) {
        if arg == "--tray" {
            start_in_tray = true;
        } else if arg == "--quit" {
            request_quit = true;
        } else if opening.is_none() {
            opening = Some(PathBuf::from(arg));
        }
    }
    if request_quit {
        #[cfg(windows)]
        let _ = tray_handoff::request_quit_existing_instances();
        return Ok(());
    }
    #[cfg(windows)]
    if !benchmark
        && std::env::var_os("FOCUSVIEW_PROFILE_DIR").is_none()
        && !(start_in_tray && opening.is_none())
        && tray_handoff::try_handoff_to_tray_instance(opening.as_deref())
    {
        return Ok(());
    }
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(crate::ui_chrome::window_label())
        .with_decorations(false)
        // The legacy client includes its 40-point custom title area.
        .with_inner_size([1138.0, 586.0])
        .with_min_inner_size([600.0, 400.0]);
    if start_in_tray && opening.is_none() {
        viewport = viewport.with_visible(false);
    }
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions {
        viewport,
        centered: true,
        #[cfg(windows)]
        windows_owned_viewports: viewer::windows_owned_viewport_ids(),
        persist_window: false, // Joined atomic settings worker owns all persistence.
        persistence_path: preferences::isolated_path().unwrap_or_else(|error| {
            report_startup_error(
                "FocusView Startup Error",
                &format!("Cannot use isolated FocusView preferences: {error}"),
            );
            std::process::exit(2);
        }),
        ..Default::default()
    };
    #[cfg(windows)]
    if eframe::wgpu::Backends::from_env().is_none() {
        // Prefer Vulkan on Windows (with automatic fallback in eframe):
        // wgpu-hal's DX12 backend creates a live ID3D12Device per enumerated
        // adapter, and egui_wgpu::RenderState retains `available_adapters` for
        // the entire process lifetime—which pins hybrid laptops' discrete GPU
        // awake even when LowPower selects the integrated GPU. Vulkan adapters
        // hold only a VkPhysicalDevice until a device is opened on the single
        // chosen LowPower adapter, keeping discrete GPUs completely idle (0 MiB).
        options.preferred_wgpu_backends = Some(eframe::wgpu::Backends::VULKAN);
    }
    // Allow 2 queued swapchain frames (`HIGH_THROUGHPUT`) and pooled `Performance`
    // staging memory so integrated GPUs (especially AMD Vulkan on Windows) avoid
    // frame-present stalls and 4K texture-upload hitches while remaining 0% idle CPU.
    options.wgpu_options.surface = eframe::egui_wgpu::SurfaceConfig::HIGH_THROUGHPUT;
    let high_performance_gpu = if benchmark {
        false
    } else {
        preferences_file::read_high_performance_gpu()
    };
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        if std::env::var_os("WGPU_POWER_PREF").is_none() {
            setup.power_preference = if high_performance_gpu {
                eframe::wgpu::PowerPreference::HighPerformance
            } else {
                eframe::wgpu::PowerPreference::LowPower
            };
        }
        let descriptor = setup.device_descriptor.clone();
        setup.device_descriptor = std::sync::Arc::new(move |adapter| {
            let mut descriptor = descriptor(adapter);
            descriptor.memory_hints = eframe::wgpu::MemoryHints::Performance;
            descriptor
        });
    }
    tracing::info!("FocusView Rust native viewer starting");
    let result = eframe::run_native(
        if benchmark {
            "FocusView Rust Benchmark"
        } else {
            preferences_file::APP_ID
        },
        options,
        Box::new(move |cc| {
            Ok(Box::new(viewer::Viewer::new_with_startup(
                cc,
                opening.clone(),
                diagnostics,
                start_in_tray && opening.is_none(),
            )))
        }),
    );
    if let Err(error) = &result {
        report_startup_error(
            "FocusView Graphics Error",
            &format!("FocusView could not start its window or graphics device: {error}"),
        );
    }
    result
}
