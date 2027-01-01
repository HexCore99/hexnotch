use std::borrow::Cow;

use gpui::{AssetSource, Div, SharedString, div, prelude::*, px, rgb, svg};

pub(crate) const TOMATO_RED: u32 = 0xff5846;

pub(crate) fn red(light: bool) -> u32 {
    if light { 0xb02232 } else { 0xffa69b }
}

// SVGs are monochrome masks in GPUI. Keep each symbol's hue across surfaces,
// using deeper shades on light backgrounds and brighter shades on dark ones.
pub(crate) fn color(path: &str, light: bool) -> u32 {
    let (day, night) = match path {
        "music.svg" | "mic.svg" | "feedback.svg" | "quote.svg" => (0xb01862, 0xff9fce),
        "timer.svg" | "calendar.svg" | "calendar-week.svg" | "task-late.svg" | "trash.svg"
        | "volume-mute.svg" | "x.svg" => return red(light),
        "shelf.svg" | "search-archive.svg" | "awake.svg" | "menu-pin.svg" | "focus-chart.svg" => {
            (0x9e4008, 0xffad71)
        }
        "notes.svg" | "bell.svg" | "brightness.svg" | "search-star.svg" | "search-folder.svg"
        | "menu-shield.svg" | "lightbulb.svg" => (0x885500, 0xffd361),
        "tasks.svg"
        | "checklist.svg"
        | "task-done.svg"
        | "battery.svg"
        | "search-spreadsheet.svg"
        | "search-torrent.svg"
        | "chevrons-up.svg"
        | "play.svg"
        | "pause.svg" => (0x08703d, 0x73e59d),
        "controls.svg" | "prayer.svg" | "monitor.svg" | "search-image.svg"
        | "menu-terminal.svg" | "open-external.svg" | "task-board.svg" => (0x006b63, 0x55e1cc),
        "clock.svg" | "volume-low.svg" | "volume-medium.svg" | "volume-high.svg" | "wifi.svg"
        | "display-fill.svg" | "task-open.svg" | "search-code.svg" => (0x006489, 0x65dbff),
        "gif.svg" | "moon.svg" | "circle-half.svg" | "search-video.svg" | "easing-curve.svg"
        | "list-bullets.svg" => (0x7924b8, 0xdcaeff),
        "clipboard.svg" | "settings.svg" | "keyboard.svg" | "task-all.svg" | "next.svg"
        | "previous.svg" | "screen-off.svg" => (0x4c3abf, 0xc0b6ff),
        "hourglass.svg" => (0xa54400, 0xffbb47),
        // Search, navigation arrows, links and other utility actions.
        _ => (0x1456b7, 0x88c2ff),
    };
    if light { day } else { night }
}

pub(crate) fn colored(path: &'static str, size: f32, light: bool) -> gpui::Svg {
    svg()
        .path(path)
        .size(px(size))
        .text_color(rgb(color(path, light)))
}

pub(crate) struct Icons;

impl AssetSource for Icons {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let bytes: &[u8] = match path {
            "hexnotch-window.png" => include_bytes!("../assets/icons/hexnotch-window.png"),
            "snip.svg" => include_bytes!("../assets/icons/snip.svg"),
            "focus-chart.svg" => include_bytes!("../assets/icons/focus-chart.svg"),
            "focus.svg" => include_bytes!("../assets/icons/focus.svg"),
            "power-leaf.svg" => include_bytes!("../assets/icons/power-leaf.svg"),
            "power-balanced.svg" => include_bytes!("../assets/icons/power-balanced.svg"),
            "power-bolt.svg" => include_bytes!("../assets/icons/power-bolt.svg"),
            "power-rocket.svg" => include_bytes!("../assets/icons/power-rocket.svg"),
            "arrow-up.svg" => include_bytes!("../assets/icons/arrow-up.svg"),
            "arrow-down.svg" => include_bytes!("../assets/icons/arrow-down.svg"),
            "arrow-left.svg" => include_bytes!("../assets/icons/arrow-left.svg"),
            "arrow-right.svg" => include_bytes!("../assets/icons/arrow-right.svg"),
            "menu-pin.svg" => include_bytes!("../assets/icons/menu-pin.svg"),
            "menu-info.svg" => include_bytes!("../assets/icons/menu-info.svg"),
            "menu-shield.svg" => include_bytes!("../assets/icons/menu-shield.svg"),
            "menu-terminal.svg" => include_bytes!("../assets/icons/menu-terminal.svg"),
            "copy.svg" => include_bytes!("../assets/icons/copy.svg"),
            "gif.svg" => include_bytes!("../assets/icons/gif.svg"),
            "music.svg" => include_bytes!("../assets/icons/music.svg"),
            "prayer.svg" => include_bytes!("../assets/icons/prayer.svg"),
            "prayer/skyline.svg" => include_bytes!("../assets/prayer/skyline.svg"),
            "prayer/night.svg" => include_bytes!("../assets/prayer/night.svg"),
            "prayer/fajr.svg" => include_bytes!("../assets/prayer/fajr.svg"),
            "prayer/asr.svg" => include_bytes!("../assets/prayer/asr.svg"),
            "prayer/maghrib.svg" => include_bytes!("../assets/prayer/maghrib.svg"),
            "timer.svg" => include_bytes!("../assets/icons/timer.svg"),
            "hourglass.svg" => include_bytes!("../assets/icons/hourglass.svg"),
            "shelf.svg" => include_bytes!("../assets/icons/shelf.svg"),
            "clipboard.svg" => include_bytes!("../assets/icons/clipboard.svg"),
            "search-star.svg" => include_bytes!("../assets/icons/search-star.svg"),
            "task-board.svg" => include_bytes!("../assets/icons/task-board.svg"),
            "task-all.svg" => include_bytes!("../assets/icons/task-all.svg"),
            "task-open.svg" => include_bytes!("../assets/icons/task-open.svg"),
            "task-done.svg" => include_bytes!("../assets/icons/task-done.svg"),
            "task-late.svg" => include_bytes!("../assets/icons/task-late.svg"),
            "checklist.svg" => include_bytes!("../assets/icons/checklist.svg"),
            "quote.svg" => include_bytes!("../assets/icons/quote.svg"),
            "link.svg" => include_bytes!("../assets/icons/link.svg"),
            "notes.svg" => include_bytes!("../assets/icons/notes.svg"),
            "tasks.svg" => include_bytes!("../assets/icons/tasks.svg"),
            "clock.svg" => include_bytes!("../assets/icons/clock.svg"),
            "monitor.svg" => include_bytes!("../assets/icons/monitor.svg"),
            "calendar-week.svg" => include_bytes!("../assets/icons/calendar-week.svg"),
            "calendar.svg" => include_bytes!("../assets/icons/calendar.svg"),
            "bell.svg" => include_bytes!("../assets/icons/bell.svg"),
            "keyboard.svg" => include_bytes!("../assets/icons/keyboard.svg"),
            "feedback.svg" => include_bytes!("../assets/icons/feedback.svg"),
            "settings.svg" => include_bytes!("../assets/icons/settings.svg"),
            "play.svg" => include_bytes!("../assets/icons/play.svg"),
            "pause.svg" => include_bytes!("../assets/icons/pause.svg"),
            "next.svg" => include_bytes!("../assets/icons/next.svg"),
            "previous.svg" => include_bytes!("../assets/icons/previous.svg"),
            "chevron-down.svg" => include_bytes!("../assets/icons/chevron-down.svg"),
            "chevron-left.svg" => include_bytes!("../assets/icons/chevron-left.svg"),
            "chevron-right.svg" => include_bytes!("../assets/icons/chevron-right.svg"),
            "reload.svg" => include_bytes!("../assets/icons/reload.svg"),
            "chevrons-up.svg" => include_bytes!("../assets/icons/chevrons-up.svg"),
            "circle-half.svg" => include_bytes!("../assets/icons/circle-half.svg"),
            "display-fill.svg" => include_bytes!("../assets/icons/display-fill.svg"),
            "easing-curve.svg" => include_bytes!("../assets/icons/easing-curve.svg"),
            "list-bullets.svg" => include_bytes!("../assets/icons/list-bullets.svg"),
            "open-external.svg" => include_bytes!("../assets/icons/open-external.svg"),
            "tomato.svg" => include_bytes!("../assets/icons/tomato.svg"),
            "tomato-leaves.svg" => include_bytes!("../assets/icons/tomato-leaves.svg"),
            "volume-high.svg" => include_bytes!("../assets/icons/volume-high.svg"),
            "brightness.svg" => include_bytes!("../assets/icons/brightness.svg"),
            "lightbulb.svg" => include_bytes!("../assets/icons/lightbulb.svg"),
            "volume-low.svg" => include_bytes!("../assets/icons/volume-low.svg"),
            "volume-medium.svg" => include_bytes!("../assets/icons/volume-medium.svg"),
            "volume-mute.svg" => include_bytes!("../assets/icons/volume-mute.svg"),
            "search-folder.svg" => include_bytes!("../assets/icons/search-folder.svg"),
            "search-file.svg" => include_bytes!("../assets/icons/search-file.svg"),
            "search-video.svg" => include_bytes!("../assets/icons/search-video.svg"),
            "search-image.svg" => include_bytes!("../assets/icons/search-image.svg"),
            "search-torrent.svg" => include_bytes!("../assets/icons/search-torrent.svg"),
            "search-archive.svg" => include_bytes!("../assets/icons/search-archive.svg"),
            "search-code.svg" => include_bytes!("../assets/icons/search-code.svg"),
            "search-document.svg" => include_bytes!("../assets/icons/search-document.svg"),
            "search-spreadsheet.svg" => include_bytes!("../assets/icons/search-spreadsheet.svg"),
            "search.svg" => include_bytes!("../assets/icons/search.svg"),
            "trash.svg" => include_bytes!("../assets/icons/trash.svg"),
            "x.svg" => include_bytes!("../assets/icons/x.svg"),
            "controls.svg" => include_bytes!("../assets/icons/controls.svg"),
            "wifi.svg" => include_bytes!("../assets/icons/wifi.svg"),
            "bluetooth.svg" => include_bytes!("../assets/icons/bluetooth.svg"),
            "mic.svg" => include_bytes!("../assets/icons/mic.svg"),
            "moon.svg" => include_bytes!("../assets/icons/moon.svg"),
            "battery.svg" => include_bytes!("../assets/icons/battery.svg"),
            "awake.svg" => include_bytes!("../assets/icons/awake.svg"),
            "screen-off.svg" => include_bytes!("../assets/icons/screen-off.svg"),
            _ => return Ok(None),
        };
        Ok(Some(Cow::Borrowed(bytes)))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub(crate) fn tomato(size: f32) -> Div {
    // GPUI tints each SVG as a mask, so the fruit and leaves use separate layers.
    div()
        .relative()
        .flex_none()
        .size(px(size))
        .child(
            svg()
                .path("tomato.svg")
                .size_full()
                .text_color(rgb(TOMATO_RED)),
        )
        .child(
            svg()
                .path("tomato-leaves.svg")
                .absolute()
                .top(px(0.0))
                .left(px(0.0))
                .size_full()
                .text_color(rgb(0x7cc34b)),
        )
}

pub(crate) fn page_icon(page: crate::appearance::NotchPage) -> &'static str {
    use crate::appearance::NotchPage as Page;
    match page {
        Page::Music => "music.svg",
        Page::PrayerTimes => "prayer.svg",
        Page::Pomodoro => "timer.svg",
        Page::Timer => "hourglass.svg",
        Page::FileShelf => "shelf.svg",
        Page::Clipboard => "clipboard.svg",
        Page::Gifs => "gif.svg",
        Page::Notes => "notes.svg",
        Page::Tasks => "tasks.svg",
        Page::ScreenTime => "clock.svg",
        Page::TaskManager => "monitor.svg",
        Page::Controls => "controls.svg",
        Page::Search => "search.svg",
    }
}
