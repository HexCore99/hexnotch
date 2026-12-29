//! One controller owns the live layout. GPUI windows are short-lived views
//! over it, so closing a picker cannot discard a saved workspace.
mod drag;
pub(super) mod panel;
mod resize;
mod workspace;

use super::{palette::Palette, settings::update_settings};
use crate::{
    appearance::AppearanceSettings,
    tiling::*,
    windows::{
        arrange::{self as native, AppWindow, Event, Screen},
        hotkeys::Action,
        meter::GameRules,
    },
};
use drag::Drag;
use gpui::{prelude::*, *};
use panel::{Panel, View};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use workspace::Restore;

pub(super) struct Manager {
    settings: Entity<AppearanceSettings>,
    options: Options,
    watch: Option<native::Watch>,
    snap: native::Snap,
    snap_ok: bool,
    tx: async_channel::Sender<Event>,
    drag: Option<Drag>,
    tracking: Option<Task<()>>,
    refresh: Option<Task<()>>,
    catalog: native::Catalog,
    screens: Vec<Screen>,
    apps: Vec<AppWindow>,
    groups: HashMap<String, Group>,
    detached: HashSet<Key>,
    icons: HashMap<PathBuf, Arc<RenderImage>>,
    panel: Option<WindowHandle<Panel>>,
    view: View,
    generation: u64,
    save: Option<Layout>,
    restore: Option<Restore>,
    message: String,
    page: usize,
}
impl Manager {
    pub(super) fn new(settings: Entity<AppearanceSettings>, cx: &mut Context<Self>) -> Self {
        let (tx, rx) = async_channel::unbounded();
        let mut this = Self {
            settings: settings.clone(),
            options: Options::default(),
            watch: None,
            snap: Default::default(),
            snap_ok: true,
            tx,
            drag: None,
            tracking: None,
            refresh: None,
            catalog: Default::default(),
            screens: vec![],
            apps: vec![],
            groups: HashMap::new(),
            detached: HashSet::new(),
            icons: HashMap::new(),
            panel: None,
            view: View::Closed,
            generation: 0,
            save: None,
            restore: None,
            message: String::new(),
            page: 0,
        };
        this.sync(cx);
        cx.on_app_quit(|manager, _| {
            manager.watch = None;
            manager.snap.sync(false);
            async {}
        })
        .detach();
        cx.observe(&settings, |m, _, cx| m.sync(cx)).detach();
        cx.spawn(async move |weak, cx| {
            while let Ok(e) = rx.recv().await {
                if weak.update(cx, |m, cx| m.event(e, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        this
    }
    fn sync(&mut self, cx: &mut Context<Self>) {
        let options = &self.settings.read(cx).arranger;
        if self.options == *options {
            return;
        }
        let reset = self.options.enabled != options.enabled || self.options.mode != options.mode;
        self.options = options.clone();
        if reset {
            self.watch = None;
            self.close(cx);
            self.groups.clear();
            self.detached.clear();
            self.save = None;
            self.refresh = None;
            if self.options.enabled {
                self.watch =
                    native::Watch::install(self.tx.clone(), self.options.mode == Mode::Automatic);
                if self.watch.is_none() {
                    self.message =
                        "Could not start window tracking. Toggle Window Manager to retry.".into();
                }
            }
            self.snap_ok = self.snap.sync(self.watch.is_some());
            if self.watch.is_some() {
                self.prepare_panel(cx);
            } else {
                self.discard_panel(cx);
            }
        } else if self.options.mode == Mode::Automatic {
            self.queue_change(cx)
        }
        if self.showing() {
            cx.notify()
        }
    }
    pub(super) fn snap_status(&self) -> &'static str {
        if !self.snap_ok {
            "Windows could not change Snap. Check Snap windows in Multitasking."
        } else if !self.options.enabled {
            "HexNotch pauses Windows edge snapping while Window Manager is on."
        } else if self.watch.is_none() {
            "Window tracking failed. Toggle Window Manager to retry."
        } else {
            "Edge snapping is paused. You can still drag a maximized window by its title bar."
        }
    }
    pub(super) fn showing(&self) -> bool {
        self.view != View::Closed
    }
    fn event(&mut self, e: Event, cx: &mut Context<Self>) {
        if !self.options.enabled {
            return;
        }
        match e {
            Event::Begin(k) => self.begin(k, cx),
            Event::End(k) => self.end(k, cx),
            Event::Cancel => self.close(cx),
            Event::Changed => self.queue_change(cx),
        }
    }
    fn queue_change(&mut self, cx: &mut Context<Self>) {
        self.refresh = Some(cx.spawn(async move |weak, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(175))
                .await;
            let _ = weak.update(cx, |m, cx| {
                native::clear_changes();
                if m.drag.is_none()
                    && m.restore.is_none()
                    && !m.groups.is_empty()
                    && m.options.mode == Mode::Automatic
                {
                    m.reconcile(cx)
                }
            });
        }));
    }
    fn scan_windows(&mut self, include_minimized: bool) {
        self.screens = native::screens();
        // FPS meter overrides are independent of tiling exclusions.
        let rules = GameRules {
            excluded: self.options.excluded.clone(),
            ..Default::default()
        };
        self.apps = self.catalog.list(&self.screens, &rules, include_minimized);
        self.detached.retain(|k| native::alive(*k));
    }
    fn load_icons(&mut self, cx: &mut Context<Self>) {
        let paths = self
            .apps
            .iter()
            .map(|a| a.path.clone())
            .filter(|p| !self.icons.contains_key(p))
            .take(40)
            .collect::<HashSet<_>>();
        if paths.is_empty() {
            return;
        }
        cx.spawn(async move |weak, cx| {
            let images = cx
                .background_executor()
                .spawn(async move {
                    crate::windows::search::app_icons(paths.into_iter().collect())
                        .filter_map(|(p, i)| Some((p, super::notifications::render_image(i?))))
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = weak.update(cx, |m, cx| {
                if m.icons.len() > 96 {
                    m.icons.retain(|p, _| m.apps.iter().any(|a| &a.path == p));
                }
                m.icons.extend(images);
                if m.showing() {
                    cx.notify()
                }
            });
        })
        .detach();
    }
    fn app(&self, k: Key) -> Option<&AppWindow> {
        self.apps.iter().find(|a| a.key == k)
    }
    fn screen(&self, id: &str) -> Option<&Screen> {
        self.screens.iter().find(|s| s.monitor.identity() == id)
    }
    fn pointer_screen(&self) -> Option<&Screen> {
        let cursor = native::cursor();
        self.screens
            .iter()
            .find(|s| cursor.is_some_and(|(x, y)| s.bounds.contains(x, y)))
            .or_else(|| self.screens.first())
    }
    fn size_message(&self, key: Key, (width, height): (i32, i32)) -> String {
        let name = self
            .app(key)
            .map(AppWindow::label)
            .unwrap_or_else(|| "This app".into());
        format!("{name} needs {width} × {height} px. Choose a larger zone.")
    }
    fn place(&mut self, id: &str, compact: bool) {
        self.place_with_sizes(id, compact, HashMap::new())
    }
    fn place_with_sizes(&mut self, id: &str, compact: bool, mut sizes: HashMap<Key, (i32, i32)>) {
        let (Some(work), Some(group)) = (self.screen(id).map(|s| s.work), self.groups.get(id))
        else {
            return;
        };
        let mut limits = vec![(0, 0); group.slots.len()];
        for (i, slot) in group.slots.iter().enumerate() {
            for &k in slot {
                if group.minimized.contains(&k) || self.app(k).is_none() {
                    continue;
                }
                let &(w, h) = &*sizes.entry(k).or_insert_with(|| native::minimum_size(k));
                limits[i].0 = limits[i].0.max(w);
                limits[i].1 = limits[i].1.max(h);
            }
        }
        let group = self.groups.get_mut(id).unwrap();
        if let Some(layout) = group.layout.fitted(work, &limits) {
            group.layout = layout;
        }
        let zones = if compact && self.options.mode == Mode::Automatic {
            group.visible()
        } else {
            group.layout.zones.clone()
        };
        let group = &self.groups[id];
        for (slot, z) in group.slots.iter().zip(zones) {
            let target = z.on(work);
            for &k in slot {
                if group.minimized.contains(&k) {
                    continue;
                }
                let Some(app) = self.app(k) else { continue };
                let (w, h) = sizes[&k];
                if w > target.width() || h > target.height() {
                    self.message = self.size_message(k, (w, h));
                } else if !native::place(k, target) {
                    self.message = format!("{} could not move to this zone.", app.label());
                }
            }
        }
    }
    fn reconcile(&mut self, cx: &mut Context<Self>) {
        self.scan_windows(false);
        // A monitor that has gone away must not retain ownership of
        // windows which Windows has migrated to another display.
        self.groups
            .retain(|id, _| self.screens.iter().any(|s| s.monitor.identity() == id));
        let mut changed = vec![];
        for (id, g) in &mut self.groups {
            let Some(s) = self.screens.iter().find(|s| s.monitor.identity() == id) else {
                continue;
            };
            let before = g.clone();
            g.minimized.clear();
            for slot in &mut g.slots {
                slot.retain(|&k| {
                    if !native::alive(k) {
                        return false;
                    }
                    if native::minimized(k) {
                        g.minimized.push(k);
                        return true;
                    }
                    self.apps.iter().any(|a| a.key == k && a.screen == *id)
                });
            }
            for a in &self.apps {
                if &a.screen == id && !self.detached.contains(&a.key) && !native::maximized(a.key) {
                    g.insert(a.key, s.work, s.scale());
                }
            }
            if *g != before {
                changed.push(id.clone())
            }
        }
        for id in changed {
            self.place(&id, true)
        }
        if self.showing() {
            cx.notify()
        }
    }
    pub(super) fn shortcut(&mut self, key: Action, cx: &mut Context<Self>) {
        if key == Action::WindowManager {
            if self.showing() {
                self.close(cx)
            } else {
                self.dashboard(cx)
            }
            return;
        }
        let k = native::foreground();
        for g in self.groups.values() {
            if let Some(i) = g.find(k) {
                let stack: Vec<_> = g.slots[i]
                    .iter()
                    .copied()
                    .filter(|a| native::alive(*a) && !native::minimized(*a))
                    .collect();
                if let Some(at) = stack.iter().position(|a| *a == k) {
                    let n = stack.len();
                    let next = if key == Action::StackNext {
                        (at + 1) % n
                    } else {
                        (at + n - 1) % n
                    };
                    native::activate(stack[next]);
                }
                return;
            }
        }
    }
    pub(super) fn dashboard(&mut self, cx: &mut Context<Self>) {
        if !self.options.enabled {
            return;
        }
        if self.watch.is_some() {
            self.message.clear()
        }
        self.scan_windows(false);
        self.load_icons(cx);
        self.show(View::Home, cx);
    }
    fn save_layout(&mut self, cx: &mut Context<Self>) {
        if let Some(l) = self.save.take() {
            self.message = if update_settings(&self.settings, |s| s.arranger.save(l), cx).is_ok() {
                "Layout saved"
            } else {
                "Changes apply until exit"
            }
            .into();
            cx.notify()
        }
    }
}
