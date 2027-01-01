//! Alt+Tab has no window or frame loop until the user holds the shortcut.
mod carousel;
mod overlay;

use crate::{
    appearance::AppearanceSettings,
    windows::{
        hotkeys::Hotkeys,
        switcher::{self, Command, Hook, Session, Target},
    },
};
use carousel::Row;
use gpui::{prelude::*, *};
use overlay::Overlay;
use std::time::{Duration, Instant};

const SHOW_AFTER: Duration = Duration::from_millis(90);
const WATCH_ALT: Duration = Duration::from_millis(120);

#[derive(Default)]
struct Service {
    hook: Option<Hook>,
    notch: Option<WindowHandle<crate::ui::notch::Notch>>,
    order: Vec<Target>,
}
impl Global for Service {}

pub fn available(cx: &App) -> bool {
    cx.try_global::<Service>().is_some_and(|s| s.hook.is_some())
}

pub fn observe(settings: &Entity<AppearanceSettings>, cx: &mut App) {
    sync(settings, cx);
    cx.observe(settings, |settings, cx| sync(&settings, cx))
        .detach();
}

fn sync(settings: &Entity<AppearanceSettings>, cx: &mut App) {
    if !settings.read(cx).alt_tab {
        cx.default_global::<Service>().hook = None;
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
    let mut session = hook.session();
    cx.default_global::<Service>().hook = Some(hook);
    let settings = settings.clone();
    cx.spawn(async move |cx| {
        let mut pending: Option<Selection> = None;
        let mut show_at: Option<Instant> = None;
        let mut popup: Option<WindowHandle<Overlay>> = None;
        let mut watching = false;
        loop {
            // The timeout recovers from a lost Alt release, e.g. a secure desktop.
            let event = if watching && (!session.pinned() || show_at.is_some()) {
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
                Some(event) => {
                    if matches!(event.command, Command::Start(_)) {
                        session = event.session;
                    } else if !session.same(&event.session) {
                        continue;
                    }
                    event.command
                }
                None if !session.active() => {
                    watching = false;
                    continue;
                }
                None if !session.pinned() && !Hotkeys::alt_is_down() => Command::Accept,
                None => {
                    if show_at.take().is_some()
                        && let Some(selection) = &pending
                    {
                        let options = settings.read_with(cx, |s, _| s.clone());
                        // Even when the overlay fails, Alt release still switches.
                        popup = cx.update(|cx| {
                            Overlay::open(selection.clone(), options, session.clone(), cx)
                        });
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
                let remembered = cx.update(|cx| cx.default_global::<Service>().order.clone());
                let remember = settings.read_with(cx, |s, _| s.switcher.remember_order);
                pending = Selection::new(targets, active, by);
                if remember && let Some(selection) = pending.as_mut() {
                    selection.restore_order(&remembered);
                }
                watching = pending.is_some();
                if !watching {
                    session.end();
                }
                continue;
            }
            if matches!(command, Command::Cancel | Command::Accept) {
                watching = false;
                session.end();
            }
            if pending.is_some()
                && matches!(
                    command,
                    Command::Text(_) | Command::Backspace | Command::Number(_)
                )
            {
                show_at = None;
                let selection = pending.take().unwrap();
                let options = settings.read_with(cx, |s, _| s.clone());
                popup = cx.update(|cx| Overlay::open(selection, options, session.clone(), cx));
            }
            if let Some(selection) = pending.as_mut() {
                match command {
                    Command::Step(by) => selection.step(by),
                    Command::Accept => {
                        if let Some(target) = selection.chosen() {
                            target.activate();
                        }
                    }
                    // Only ask a window to close once its card is visible.
                    _ => {}
                }
                if !watching {
                    pending = None;
                }
            } else if let Some(handle) = popup
                && handle
                    .update(cx, |view, window, cx| view.command(command, window, cx))
                    .is_err()
            {
                session.end();
                watching = false;
            }
        }
        if let Some(handle) = popup {
            let _ = handle.update(cx, |view, window, _| view.dismiss(window));
        }
    })
    .detach();
}

pub fn attach_notch(handle: WindowHandle<crate::ui::notch::Notch>, cx: &mut App) {
    cx.default_global::<Service>().notch = Some(handle);
}

#[derive(Clone)]
struct Selection {
    targets: Vec<Target>,
    titles: Vec<String>,
    order: Vec<usize>,
    visible: Vec<usize>,
    query: String,
    row: Row,
}

impl Selection {
    fn new(targets: Vec<Target>, active: bool, by: i32) -> Option<Self> {
        if targets.is_empty() {
            return None;
        }
        let n = targets.len();
        let mut selection = Self {
            titles: targets.iter().map(|t| t.title()).collect(),
            targets,
            order: (0..n).collect(),
            visible: (0..n).collect(),
            query: String::new(),
            row: Row::default(),
        };
        if active || by < 0 {
            selection.step(by);
        }
        Some(selection)
    }

    fn restore_order(&mut self, remembered: &[Target]) {
        let chosen = self.index();
        self.order.sort_by_key(|&i| {
            remembered
                .iter()
                .position(|t| *t == self.targets[i])
                .unwrap_or(remembered.len() + i)
        });
        self.refilter(chosen);
    }

    fn step(&mut self, by: i32) {
        self.row.go(by, self.visible.len());
    }
    fn index(&self) -> Option<usize> {
        self.visible
            .get(self.row.chosen(self.visible.len()))
            .copied()
    }
    fn chosen(&self) -> Option<Target> {
        self.index().map(|i| self.targets[i])
    }

    fn refilter(&mut self, chosen: Option<usize>) {
        self.visible = filtered(&self.titles, &self.order, &self.query);
        self.row.clear();
        if let Some(pos) = chosen.and_then(|i| self.visible.iter().position(|&v| v == i)) {
            self.row.go_to(pos, self.visible.len());
        }
        self.row.arrive();
    }

    fn search(&mut self, text: Option<char>) {
        let chosen = self.index();
        if let Some(c) = text {
            self.query.push(c);
        } else {
            self.query.pop();
        }
        self.refilter(chosen);
    }

    fn reorder(&mut self, from: usize, to: usize) {
        let Some(&source) = self.visible.get(from) else {
            return;
        };
        let Some(&target) = self.visible.get(to) else {
            return;
        };
        let start = self.order.iter().position(|&v| v == source).unwrap();
        let end = self.order.iter().position(|&v| v == target).unwrap();
        self.order.remove(start);
        self.order.insert(end, source);
        self.refilter(Some(source));
    }

    fn swap_slots(&mut self, from: usize, to: usize) {
        let source = self.visible[from];
        let target = self.visible[to];
        let a = self.order.iter().position(|&i| i == source).unwrap();
        let b = self.order.iter().position(|&i| i == target).unwrap();
        self.order.swap(a, b);
        self.visible.swap(from, to);
        self.row.go_to(to, self.visible.len());
        self.row.arrive();
        // Keep the dragged identity selected and centred as its neighbour
        // crosses behind it to the other side.
    }

    fn number(&self, index: usize) -> Option<usize> {
        self.visible
            .iter()
            .position(|&i| i == index)
            .map(|pos| pos + 1)
    }

    fn cycle_around(&mut self, anchor: usize, direction: i32) -> bool {
        let n = self.visible.len();
        if n < 2 {
            return false;
        }
        let from = self.visible.iter().position(|&i| i == anchor).unwrap();
        let to = (from as i32 + direction).rem_euclid(n as i32) as usize;
        self.row.enable_circular();
        self.swap_slots(from, to);
        true
    }

    fn remove(&mut self, index: usize) {
        let position = self.row.chosen(self.visible.len());
        self.targets.remove(index);
        self.titles.remove(index);
        self.order.retain(|&i| i != index);
        for i in &mut self.order {
            if *i > index {
                *i -= 1;
            }
        }
        self.refilter(None);
        self.row.go_to(
            position.min(self.visible.len().saturating_sub(1)),
            self.visible.len(),
        );
        self.row.arrive();
    }
}

fn filtered(titles: &[String], order: &[usize], query: &str) -> Vec<usize> {
    let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    order
        .iter()
        .copied()
        .filter(|&i| {
            let title = titles[i].to_lowercase();
            words.iter().all(|word| title.contains(word))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn selection() -> Selection {
        Selection {
            targets: (0..4).map(Target::identity_fixture).collect(),
            titles: [
                "Notes — project plan",
                "Browser — Rust docs",
                "Terminal — project",
                "Notes — shopping",
            ]
            .map(str::to_owned)
            .to_vec(),
            order: vec![0, 1, 2, 3],
            visible: vec![0, 1, 2, 3],
            query: String::new(),
            row: Row::default(),
        }
    }

    #[test]
    fn search_preserves_selected_target_and_recovers_from_no_results() {
        let mut s = selection();
        s.step(2);
        for c in "PROJECT".chars() {
            s.search(Some(c));
        }
        assert_eq!(s.visible, [0, 2]);
        assert_eq!(s.index(), Some(2));
        s.search(Some('x'));
        assert!(s.visible.is_empty());
        assert_eq!(s.chosen(), None);
        s.step(-1);
        s.search(None);
        assert_eq!(s.visible, [0, 2]);
        for _ in 0..7 {
            s.search(None);
        }
        assert_eq!(s.visible, [0, 1, 2, 3]);
    }

    #[test]
    fn filtered_reorder_remember_and_close_keep_target_identity() {
        let mut s = selection();
        s.query = "notes".into();
        s.refilter(None);
        s.reorder(1, 0);
        assert_eq!(s.order, [3, 0, 1, 2]);
        assert_eq!(s.index(), Some(3));
        let remembered: Vec<_> = s.order.iter().map(|&i| s.targets[i]).collect();
        s.remove(0);
        assert_eq!(s.visible, [2]);
        assert_eq!(s.chosen(), Some(Target::identity_fixture(3)));
        let mut next = selection();
        next.restore_order(&remembered);
        assert_eq!(next.order, [3, 0, 1, 2]);
        assert_eq!(next.index(), Some(0));
    }

    #[test]
    fn words_match_independently_with_unicode_case_folding() {
        let titles = ["Résumé — NOTES", "Notes", "Terminal"].map(str::to_owned);
        assert_eq!(filtered(&titles, &[2, 1, 0], "notes RÉSUMÉ"), [0]);
        assert_eq!(filtered(&titles, &[2, 1, 0], "  "), [2, 1, 0]);
    }

    #[test]
    fn carousel_exchange_keeps_the_dragged_window_selected() {
        let mut s = selection();
        s.step(1);
        s.row.arrive();
        s.swap_slots(1, 0);
        assert_eq!(s.order, [1, 0, 2, 3]);
        assert_eq!(s.index(), Some(1));
        assert_eq!(s.row.pos, 0.);
        s.swap_slots(0, 1);
        assert_eq!(s.order, [0, 1, 2, 3]);
        assert_eq!(s.index(), Some(1));
        s.query = "notes".into();
        s.refilter(None);
        s.swap_slots(0, 1);
        assert_eq!(s.order, [3, 1, 2, 0]);
        assert_eq!(s.visible, [3, 0]);
        assert_eq!(s.index(), Some(0));
    }

    #[test]
    fn held_carousel_changes_badges_and_keeps_the_dragged_identity_selected() {
        let mut s = selection();
        s.step(1);
        s.row.arrive();
        let before = s.order.clone();
        let mut numbers = Vec::new();
        for _ in 0..4 {
            assert!(s.cycle_around(1, -1));
            assert_eq!(s.index(), Some(1));
            let number = s.number(1).unwrap();
            assert_eq!(
                s.visible[number - 1],
                1,
                "number shortcuts must select the displayed badge"
            );
            numbers.push(number);
            assert_eq!(s.row.distance(number - 1, s.visible.len()), 0.);
        }
        assert_eq!(numbers, [1, 4, 3, 2]);
        for _ in 0..4 {
            s.cycle_around(1, 1);
        }
        assert_eq!(s.order, before);
        s.query = "notes".into();
        s.refilter(None);
        assert!(s.cycle_around(0, -1));
        assert_eq!(s.number(0), Some(2));
        assert_eq!(s.index(), Some(0));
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
