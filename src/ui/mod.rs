mod ambient;
pub mod animation;
mod brightness;
mod button;
mod calendar;
pub mod clock;
mod klipy_key;
mod meter_strip;
mod music_player;
pub mod notch;
mod note_format;
mod notifications;
mod palette;
mod prayer_times;
mod scrollbar;
mod settings;
pub(crate) mod switcher;
mod tooltip;
mod updates;
mod volume;

pub(crate) mod meter_fonts;

use crate::appearance::{AppearanceSettings, Background};
use gpui::{App, Entity, Task};
use std::rc::{Rc, Weak};

// The notch and the Appearance swatch share a single watcher. The last
// consumer dropping its task also closes the native directory watcher.
#[derive(Default)]
struct WallpaperTask(Weak<Task<()>>);
impl gpui::Global for WallpaperTask {}

fn watch_wallpaper(cx: &mut App) -> Rc<Task<()>> {
    if let Some(task) = cx.default_global::<WallpaperTask>().0.upgrade() {
        return task;
    }
    let task = Rc::new(cx.spawn(async move |cx| {
        let executor = cx.background_executor().clone();
        let watch = executor
            .spawn(async { crate::windows::wallpaper::watch() })
            .await;
        loop {
            if executor
                .spawn(async { crate::windows::wallpaper::load() })
                .await
            {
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
    }));
    cx.default_global::<WallpaperTask>().0 = Rc::downgrade(&task);
    task
}

pub(crate) fn observe_wallpaper(appearance: &Entity<AppearanceSettings>, cx: &mut App) {
    let mut watch =
        (appearance.read(cx).background == Background::Wallpaper).then(|| watch_wallpaper(cx));
    cx.observe(appearance, move |settings, cx| {
        if settings.read(cx).background == Background::Wallpaper {
            watch.get_or_insert_with(|| watch_wallpaper(cx));
        } else {
            watch = None;
        }
    })
    .detach();
}
