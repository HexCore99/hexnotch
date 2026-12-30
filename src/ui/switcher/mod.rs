//! Alt+Tab has no window or frame loop until the user holds the shortcut.
mod carousel;
mod overlay;

use crate::{
    appearance::AppearanceSettings,
    windows::{
        hotkeys::Hotkeys,
        switcher::{self, Command, Hook, Target},
    },
};
use carousel::Row;
use gpui::{prelude::*, *};
use overlay::Overlay;
use std::time::{Duration, Instant};

const SHOW_AFTER: Duration = Duration::from_millis(90);
const WATCH_ALT: Duration = Duration::from_millis(120);

#[derive(Default)]
struct Service(Option<Hook>);
impl Global for Service {}

pub fn available(cx: &App) -> bool {
    cx.try_global::<Service>().is_some_and(|s| s.0.is_some())
}

pub fn observe(settings: &Entity<AppearanceSettings>, cx: &mut App) {
    sync(settings, cx);
    cx.observe(settings, |settings, cx| sync(&settings, cx))
        .detach();
}

fn sync(settings: &Entity<AppearanceSettings>, cx: &mut App) {
    if !settings.read(cx).alt_tab {
        cx.default_global::<Service>().0 = None;
        return;
    }
    if available(cx) {
        return;
    }
    let (hook, input) = match Hook::install() {
        Ok(pair) => pair,
        Err(error) => {
            crate::diagnostic_error!("Could not start Alt+Tab: {error}");
            return;
        }
    };
    cx.default_global::<Service>().0 = Some(hook);
    let settings = settings.clone();
    cx.spawn(async move |cx| {
        let mut pending: Option<Selection> = None;
        let mut show_at: Option<Instant> = None;
        let mut popup: Option<WindowHandle<Overlay>> = None;
        let mut watching = false;
        loop {
            // The timeout recovers from a lost Alt release, e.g. a secure desktop.
            let event = if watching {
                let delay =
                    show_at.map_or(WATCH_ALT, |at| at.saturating_duration_since(Instant::now()));
                futures_lite::future::or(async { input.recv().await.ok() }, async {
                    cx.background_executor().timer(delay).await;
                    None
                })
                .await
            } else {
                input.recv().await.ok()
            };
            if input.is_closed() {
                break;
            }
            let command = match event {
                Some(cmd) => cmd,
                None if !Hotkeys::alt_is_down() => Command::Accept,
                None => {
                    if show_at.take().is_some()
                        && let Some(selection) = &pending
                    {
                        let theme = settings.read_with(cx, |s, _| s.background);
                        // Even when the overlay fails, Alt release still switches.
                        popup = cx.update(|cx| Overlay::open(selection.clone(), theme, cx));
                        if popup.is_some() {
                            pending = None;
                        }
                    }
                    continue;
                }
            };
            if let Command::Start(by) = command {
                if let Some(old) = popup.take() {
                    let _ = old.update(cx, |view, window, _| view.dismiss(window));
                }
                show_at = Some(Instant::now() + SHOW_AFTER);
                let (targets, active) = switcher::tasks();
                pending = Selection::new(targets, active, by);
                watching = pending.is_some();
                continue;
            }
            if matches!(command, Command::Cancel | Command::Accept) {
                watching = false;
            }
            if let Some(selection) = pending.as_mut() {
                match command {
                    Command::Step(by) => selection.step(by),
                    Command::Accept => selection.chosen().activate(),
                    // Only ask a window to close once its card is visible.
                    _ => {}
                }
                if !watching {
                    pending = None;
                }
            } else if let Some(handle) = popup {
                let _ = handle.update(cx, |view, window, cx| view.command(command, window, cx));
            }
        }
        if let Some(handle) = popup {
            let _ = handle.update(cx, |view, window, _| view.dismiss(window));
        }
    })
    .detach();
}

#[derive(Clone)]
struct Selection {
    targets: Vec<Target>,
    row: Row,
}

impl Selection {
    fn new(targets: Vec<Target>, active: bool, by: i32) -> Option<Self> {
        if targets.is_empty() {
            return None;
        }
        let mut selection = Self {
            targets,
            row: Row::default(),
        };
        // From the desktop, the first task is already the previous window.
        if active || by < 0 {
            selection.step(by);
        }
        Some(selection)
    }

    fn step(&mut self, by: i32) {
        self.row.go(by, self.targets.len());
    }

    fn chosen(&self) -> Target {
        self.targets[self.row.chosen(self.targets.len())]
    }

    fn remove(&mut self, index: usize) {
        self.targets.remove(index);
        let n = self.targets.len();
        self.row = Row::default();
        self.row.go_to(index.min(n.saturating_sub(1)), n);
        self.row.arrive();
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RectF {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl RectF {
    fn bounds(self) -> Bounds<Pixels> {
        Bounds::new(point(px(self.x), px(self.y)), size(px(self.w), px(self.h)))
    }

    fn fit(self, ratio: f32) -> Bounds<Pixels> {
        let w = self.w.min(self.h * ratio);
        let h = w / ratio;
        Bounds::new(
            point(
                px(self.x + (self.w - w) / 2.),
                px(self.y + (self.h - h) / 2.),
            ),
            size(px(w), px(h)),
        )
    }
}
