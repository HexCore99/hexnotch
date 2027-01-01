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
use notch_geometry::notch_center;
use ui::notch::Notch;
use windows::display::{cursor_monitor, monitors, placement_monitor};

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--meter-sensors")) {
        let _ = windows::meter::run_sensor_worker();
        return;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--task-manager-worker"))
    {
        let _ = windows::task_manager::run_worker();
        return;
    }
    if windows::snip::handle_activation()
        || windows::file_drag::run_desktop_worker()
        || windows::notifications::run_click_worker()
    {
        return;
    }
    let mut settings = AppearanceSettings::load();
    use windows::startup::administrator::{self, Launch};
    let launch = administrator::plan(settings.run_as_administrator);
    if launch == Launch::Exit {
        return;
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
    if launch == Launch::Register {
        administrator::remember();
    }
    if launch == Launch::RequestApproval {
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
        let edge = settings.notch_edge;
        let area = monitor.work_area;
        let surface = Notch::surface_size(height, area.size, settings.flyout_search, edge);
        let center = notch_center(
            edge.screen(area),
            settings.resting_span(),
            settings.position(),
        );
        let origin = edge.origin(area, surface, px(height), settings.gap(), center);
        let bounds = Bounds::new(origin, surface);
        let appearance = cx.new(|_| settings);
        ui::observe_wallpaper(&appearance, cx);
        ui::switcher::observe(&appearance, cx);

        let notch = cx
            .open_window(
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
        ui::switcher::attach_notch(notch, cx);
        cx.activate(true);
        update::confirm_startup();
    });
}
