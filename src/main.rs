#![windows_subsystem = "windows"]
mod appearance;
mod icons;
mod notch_geometry;
mod prayer;
mod telemetry;
mod ui;
mod update;
mod windows;

use appearance::AppearanceSettings;
use gpui::{prelude::*, *};
use notch_geometry::notch_origin;
use ui::notch::Notch;
use windows::display::{cursor_monitor, monitors, placement_monitor};

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--task-manager-worker"))
    {
        let _ = windows::task_manager::run_worker();
        return;
    }
    if windows::file_drag::run_desktop_worker() || windows::notifications::run_click_worker() {
        return;
    }
    let mut settings = AppearanceSettings::load();
    let update_startup = std::env::var_os("WI_NOTCH_UPDATE_STARTUP_MARKER").is_some();
    if settings.run_as_administrator && !update_startup {
        if windows::startup::is_administrator() {
            if let Err(error) = windows::startup::register_administrator_task() {
                crate::diagnostic_error!("Couldn’t remember administrator permission: {error}");
            }
        } else if windows::startup::launch_administrator_task() {
            return;
        }
    }
    let _instance = match windows::startup::claim_instance() {
        Ok(Some(instance)) => instance,
        Ok(None) => return,
        Err(error) => {
            crate::diagnostic_error!("Couldn’t acquire the HexNotch instance lock: {error}");
            return;
        }
    };
    telemetry::init(settings.error_reporting);
    // The updater must confirm this exact process before its rollback deadline.
    if settings.run_as_administrator
        && !windows::startup::is_administrator()
        && std::env::var_os("WI_NOTCH_UPDATE_STARTUP_MARKER").is_none()
    {
        match windows::startup::restart(true) {
            Ok(()) => return,
            Err(error) => {
                crate::diagnostic_error!("Continuing without administrator access: {error}")
            }
        }
    }
    let app = gpui_platform::application().with_assets(icons::Icons);
    app.run(move |cx: &mut App| {
        if let Some(path) = &settings.meter_font_file
            && let Err(error) = ui::meter_fonts::load_saved(path, cx)
        {
            crate::diagnostic_error!("Couldn’t restore the FPS font: {error}");
        }
        let width = settings.layout.closed_width as f32;
        let height = settings.layout.closed_height as f32;
        cx.spawn(async move |cx| {
            let executor = cx.background_executor().clone();
            let watch = executor.spawn(async { windows::wallpaper::watch() }).await;
            loop {
                if executor.spawn(async { windows::wallpaper::load() }).await {
                    cx.update(App::refresh_windows);
                }
                let Some((_, events)) = &watch else {
                    break;
                };
                if events.recv().await.is_err() {
                    break;
                }
                executor.timer(std::time::Duration::from_millis(300)).await;
                let _ = events.try_recv();
            }
        })
        .detach();
        if !windows::startup::is_packaged()
            && let Err(error) = windows::startup::set_portable_enabled(settings.open_on_startup)
        {
            crate::diagnostic_error!("Couldn’t configure HexNotch to open on startup: {error}");
        }
        let displays = monitors();
        let cursor_display = settings.follows_mouse().then(cursor_monitor).flatten();
        let monitor = placement_monitor(&displays, settings.monitor.as_deref(), cursor_display)
            .expect("Failed to get a display");
        if settings.monitor.as_deref() == Some(monitor.device.as_str())
            && monitor.identity() != monitor.device
        {
            settings.monitor = Some(monitor.identity().to_owned());
            if let Err(error) = settings.save() {
                crate::diagnostic_error!("Failed to save the monitor selection: {error}");
            }
        }
        let surface = Notch::surface_size(height, monitor.bounds.size, settings.flyout_search);
        let origin = notch_origin(monitor.bounds, surface.width, settings.gap());
        let bounds = Bounds::new(origin, surface);
        let appearance = cx.new(|_| settings);

        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                display_id: Some(monitor.display_id),
                titlebar: None,
                kind: WindowKind::PopUp,
                // The notch animates on hover without taking keyboard focus.
                inactive_frame_interval: None,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            },
            |window, cx| {
                window.set_window_title("HexNotch");
                windows::window::configure_window(window)
                    .expect("Failed to remove the window border");
                cx.new(|cx| Notch::new(width, height, displays, appearance, window, cx))
            },
        )
        .expect("Failed to open the notch window");
        cx.activate(true);
        update::confirm_startup();
    });
}
