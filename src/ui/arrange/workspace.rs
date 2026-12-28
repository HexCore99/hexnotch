use super::*;
use crate::tiling::{SavedApp, SavedScreen, Workspace};

pub(super) struct Restore {
    pub workspace: Workspace,
    topology: Vec<(String, Rect)>,
    destinations: Vec<(String, usize)>,
    pub picks: Vec<Option<Key>>,
    pub pending: Option<(usize, Vec<Key>)>,
    pub skip: HashSet<usize>,
    pub launched: HashSet<PathBuf>,
    pub missing: bool,
    pub confirmed: bool,
    pub waiting: bool,
    pub preview: Vec<(String, Layout, Vec<String>)>,
}

fn match_window(
    app: &SavedApp,
    apps: &[AppWindow],
    taken: &[Option<Key>],
) -> Result<Option<Key>, Vec<Key>> {
    let candidates: Vec<_> = apps
        .iter()
        .filter(|a| a.path == app.path && !taken.contains(&Some(a.key)))
        .collect();
    if candidates.len() < 2 {
        return Ok(candidates.first().map(|a| a.key));
    }
    let exact: Vec<_> = candidates.iter().filter(|a| a.title == app.title).collect();
    if exact.len() == 1 {
        return Ok(Some(exact[0].key));
    }
    Err(candidates.into_iter().map(|a| a.key).collect())
}
fn fitted(n: usize, screen: &Screen) -> Group {
    let mut group = Group::new(Layout::single("Adapted", false));
    for i in 0..n {
        group.insert(
            Key {
                id: i as isize,
                pid: 1,
            },
            screen.work,
            screen.scale(),
        )
    }
    group
}
impl Manager {
    pub(in crate::ui) fn capture(
        &mut self,
        name: String,
        launch: bool,
        cx: &mut Context<Self>,
    ) -> Option<Workspace> {
        self.scan(cx);
        let mut screens = vec![];
        for s in &self.screens {
            let monitor = s.name();
            let mut apps = vec![];
            let mut layout = Layout::single("Captured", true);
            layout.zones.clear();
            let group = self.groups.get(&monitor);
            let mut windows: Vec<_> = self.apps.iter().filter(|a| a.screen == monitor).collect();
            // When a layout is active, capture just its members. Otherwise
            // capture the current freeform arrangement in desktop z-order.
            let managed = group.filter(|g| windows.iter().any(|a| g.find(a.key).is_some()));
            if let Some(g) = managed {
                layout = g.layout.clone()
            }
            windows.reverse();
            for a in windows {
                let zone = if let Some(g) = managed {
                    let Some(i) = g.find(a.key) else { continue };
                    i
                } else {
                    let r = a.rect.relative(s.work).fit();
                    if let Some(i) = layout.zones.iter().position(|z| *z == r) {
                        i
                    } else if layout.zones.len() < LIMIT {
                        layout.zones.push(r);
                        layout.zones.len() - 1
                    } else {
                        return None;
                    }
                };
                apps.push(SavedApp {
                    path: a.path.clone(),
                    title: a.title.clone(),
                    zone,
                });
            }
            if !apps.is_empty() {
                screens.push(SavedScreen {
                    monitor,
                    layout,
                    apps,
                })
            }
        }
        (!screens.is_empty()).then_some(Workspace {
            name,
            launch,
            screens,
        })
    }
    pub(in crate::ui) fn start_restore(&mut self, workspace: Workspace, cx: &mut Context<Self>) {
        self.close(cx);
        self.scan(cx);
        if self.screens.is_empty() {
            return;
        }
        let missing = workspace
            .screens
            .iter()
            .any(|s| self.screen(&s.monitor).is_none());
        let count = workspace.screens.iter().map(|s| s.apps.len()).sum();
        let mut state = Restore {
            workspace,
            topology: self.screens.iter().map(|s| (s.name(), s.work)).collect(),
            destinations: vec![Default::default(); count],
            picks: vec![None; count],
            pending: None,
            skip: HashSet::new(),
            launched: HashSet::new(),
            missing,
            confirmed: false,
            waiting: false,
            preview: vec![],
        };
        for (i, s) in self.screens.iter().enumerate() {
            let mut names = vec![];
            let mut offset = 0;
            let mut indices = vec![];
            let mut layout = None;
            for (j, saved) in state.workspace.screens.iter().enumerate() {
                if saved.monitor == s.name()
                    || (self.screen(&saved.monitor).is_none() && j % self.screens.len() == i)
                {
                    for (n, app) in saved.apps.iter().enumerate() {
                        indices.push(offset + n);
                        state.destinations[offset + n] = (s.name(), app.zone);
                    }
                    names.extend(saved.apps.iter().map(|a| {
                        a.path
                            .file_stem()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .into_owned()
                    }));
                    layout = Some(saved.layout.clone());
                }
                offset += saved.apps.len();
            }
            if let Some(mut layout) = layout {
                if missing {
                    let fitted = fitted(names.len(), s);
                    for (zone, slot) in fitted.slots.iter().enumerate() {
                        for k in slot {
                            let n = k.id as usize;
                            state.destinations[indices[n]].1 = zone;
                            names[n] = format!("{}  {}", zone + 1, names[n]);
                        }
                    }
                    layout = fitted.layout;
                }
                state.preview.push((s.name(), layout, names))
            }
        }
        self.restore = Some(state);
        self.message.clear();
        if missing {
            self.show(View::Restore, cx)
        } else {
            self.resume(cx)
        }
    }
    pub(super) fn choose(&mut self, key: Option<Key>, cx: &mut Context<Self>) {
        let Some(state) = self.restore.as_mut() else {
            return;
        };
        if let Some((index, _)) = state.pending.take() {
            state.picks[index] = key;
            if key.is_none() {
                state.skip.insert(index);
            }
        }
        state.confirmed = true;
        self.resume(cx);
    }
    fn resume(&mut self, cx: &mut Context<Self>) {
        let Some(mut state) = self.restore.take() else {
            return;
        };
        if state.missing && !state.confirmed {
            self.restore = Some(state);
            return;
        }
        self.scan_windows(cx, true);
        if self
            .screens
            .iter()
            .map(|s| (s.name(), s.work))
            .ne(state.topology.iter().cloned())
        {
            self.message = "Displays changed. Restore the workspace again.".into();
            self.show(View::Saved, cx);
            return;
        }
        // Reserve exact title matches before a renamed window can take one.
        for (i, app) in state
            .workspace
            .screens
            .iter()
            .flat_map(|s| &s.apps)
            .enumerate()
        {
            if state.skip.contains(&i) || state.picks[i].is_some() {
                continue;
            }
            if let Ok(Some(key)) = match_window(app, &self.apps, &state.picks)
                && self.app(key).is_some_and(|w| w.title == app.title)
            {
                state.picks[i] = Some(key);
            }
        }
        let mut launch = vec![];
        for (i, a) in state
            .workspace
            .screens
            .iter()
            .flat_map(|s| &s.apps)
            .enumerate()
        {
            if state.skip.contains(&i)
                || state.picks[i].is_some_and(|k| self.app(k).is_some_and(|w| w.path == a.path))
            {
                continue;
            }
            state.picks[i] = None;
            match match_window(a, &self.apps, &state.picks) {
                Ok(Some(k)) => state.picks[i] = Some(k),
                Ok(None) => {
                    if state.workspace.launch
                        && !self
                            .options
                            .excluded
                            .iter()
                            .chain(&self.settings.read(cx).meter_games.included)
                            .any(|p| {
                                p.to_string_lossy()
                                    .eq_ignore_ascii_case(&a.path.to_string_lossy())
                            })
                        && !state.launched.contains(&a.path)
                        && !launch.contains(&a.path)
                    {
                        launch.push(a.path.clone())
                    }
                }
                Err(keys) => {
                    state.pending = Some((i, keys));
                    self.restore = Some(state);
                    self.load_icons(cx);
                    self.show(View::Restore, cx);
                    return;
                }
            }
        }
        if !launch.is_empty() {
            for path in &launch {
                if !native::launch(path) {
                    self.message = "Some apps could not be opened.".into()
                }
            }
            state.launched.extend(launch);
            state.waiting = true;
            self.restore = Some(state);
            self.show(View::Restore, cx);
            let generation = self.generation;
            cx.spawn(async move |weak, cx| {
                for attempt in 0..20 {
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    if !weak
                        .update(cx, |m, cx| {
                            if m.generation != generation || m.restore.is_none() {
                                return false;
                            }
                            m.scan_windows(cx, true);
                            if attempt < 19
                                && m.restore.as_ref().is_some_and(|s| {
                                    s.launched
                                        .iter()
                                        .any(|p| !m.apps.iter().any(|a| a.path == *p))
                                })
                            {
                                return true;
                            }
                            if let Some(s) = &mut m.restore {
                                s.waiting = false
                            }
                            m.resume(cx);
                            false
                        })
                        .unwrap_or(false)
                    {
                        break;
                    }
                }
            })
            .detach();
            return;
        }
        let mut planned: HashMap<String, Group> = state
            .preview
            .iter()
            .map(|(id, l, _)| (id.clone(), Group::new(l.clone())))
            .collect();
        let mut skipped = 0;
        for (pick, (id, zone)) in state.picks.into_iter().zip(state.destinations) {
            let Some(k) = pick.filter(|k| native::restore_minimized(*k)) else {
                skipped += 1;
                continue;
            };
            planned.get_mut(&id).unwrap().slots[zone].push(k);
            self.detached.remove(&k);
            for group in self.groups.values_mut() {
                group.forget(k)
            }
        }
        for (id, g) in planned {
            if g.slots.iter().all(Vec::is_empty) {
                continue;
            }
            self.groups.insert(id.clone(), g);
            self.place(&id, false);
        }
        if self.options.mode == Mode::Automatic {
            self.queue_change(cx)
        }
        if skipped > 0 {
            self.message = format!("Restored with {skipped} unfilled slots.")
        }
        if self.message.is_empty() {
            self.close(cx)
        } else {
            self.show(View::Saved, cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{AppWindow, Key, Rect, SavedApp, match_window};
    #[test]
    fn ambiguous_windows_need_a_picker() {
        let app = SavedApp {
            path: "chrome.exe".into(),
            title: "Repo".into(),
            zone: 0,
        };
        let make = |id, title: &str| AppWindow {
            path: app.path.clone(),
            key: Key { id, pid: 7 },
            title: title.into(),
            rect: Rect::FULL,
            screen: "A".into(),
        };
        let mut list = vec![make(1, "Video"), make(2, "Repo")];
        assert_eq!(match_window(&app, &list, &[]), Ok(Some(list[1].key)));
        list[1].title = "Other".into();
        assert!(match_window(&app, &list, &[]).is_err());
        assert_eq!(
            match_window(&app, &list, &[Some(list[0].key)]),
            Ok(Some(list[1].key))
        );
    }
}
