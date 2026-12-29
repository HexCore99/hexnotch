use super::*;
use crate::notch_geometry::notch_center;

pub(super) const WIDTH: f32 = 500.;
pub(super) const TILE: f32 = 84.;
pub(super) const COLS: usize = 5;
pub(super) const TOP: f32 = 36.;
pub(super) const HEIGHT: f32 = 52.;
pub(super) const SWAP: f32 = 130.;
pub(super) const PICKER_HEIGHT: f32 = 184.;

pub(super) fn panel_origin(
    screen: &Screen,
    settings: &AppearanceSettings,
    height: f32,
) -> Point<Pixels> {
    let area = screen.monitor.work_area;
    let edge = settings.notch_edge;
    let center = notch_center(
        edge.screen(area),
        settings.resting_span(),
        settings.position(),
    );
    let panel = size(px(WIDTH), px(height));
    edge.origin(
        area,
        panel,
        edge.dimensions(panel).height,
        settings.gap(),
        center,
    ) - screen.monitor.bounds.origin
}

fn over_notch(screen: &Screen, settings: &AppearanceSettings, cursor: Point<Pixels>) -> bool {
    let edge = settings.notch_edge;
    let area = screen.monitor.work_area;
    let center = notch_center(
        edge.screen(area),
        settings.resting_span(),
        settings.position(),
    );
    let reach = settings.resting_span().max(180.) + 48.;
    let depth = 78. + settings.gap() as f32;
    let local = Bounds::new(
        point(center - edge.screen(area).origin.x - px(reach / 2.), px(0.)),
        size(px(reach), px(depth)),
    );
    let hit = edge.on_surface(area.size, local);
    hit.contains(&(cursor + screen.monitor.bounds.origin - area.origin))
}

pub(super) struct Drag {
    pub key: Key,
    start: Rect,
    pub guard: native::DragGuard,
    pub screen: String,
    pub layouts: Vec<Layout>,
    pub selected: Option<(usize, usize)>,
    pub page: usize,
    pub offers: Vec<Key>,
    pub assignments: Vec<Option<Key>>,
    minimums: HashMap<Key, (i32, i32)>,
    changed: bool,
    moved: bool,
    was_maximized: bool,
    pub(super) resize: Option<resize::Resize>,
    previous: Option<(i32, i32)>,
    hover: Option<(usize, Instant)>,
    released: Option<Instant>,
}
impl Drag {
    fn new(k: Key, start: Rect, layouts: Vec<Layout>) -> Self {
        Self {
            key: k,
            start,
            guard: native::DragGuard::start(),
            moved: false,
            was_maximized: false,
            resize: None,
            screen: String::new(),
            layouts,
            selected: None,
            page: 0,
            offers: vec![],
            assignments: vec![],
            minimums: HashMap::new(),
            changed: false,
            previous: None,
            hover: None,
            released: None,
        }
    }

    pub fn layout(&self) -> Option<&Layout> {
        self.selected.map(|(i, _)| &self.layouts[i])
    }
    // Use the same fit for the desktop preview and the final drop. Always
    // keep the dragged app in the selected slot. Suggested apps are optional.
    pub(super) fn plan(&self, work: Rect) -> Option<(Layout, Vec<Option<Key>>)> {
        let (index, selected) = self.selected?;
        let layout = &self.layouts[index];
        let fit = |slots: &[Option<Key>]| {
            let sizes: Vec<_> = slots
                .iter()
                .map(|key| {
                    key.and_then(|k| self.minimums.get(&k).copied())
                        .unwrap_or_default()
                })
                .collect();
            layout.fitted(work, &sizes)
        };
        if let Some(result) = fit(&self.assignments) {
            return Some((result, self.assignments.clone()));
        }
        let mut slots = vec![None; layout.zones.len()];
        slots[selected] = Some(self.key);
        let mut result = fit(&slots)?;
        // Keep compatible suggestions in their original zones first.
        for (i, &key) in self.assignments.iter().enumerate() {
            if i == selected || key.is_none() {
                continue;
            }
            slots[i] = key;
            if let Some(next) = fit(&slots) {
                result = next
            } else {
                slots[i] = None
            }
        }
        for i in 0..slots.len() {
            if slots[i].is_some() {
                continue;
            }
            for &key in &self.offers {
                if slots.contains(&Some(key)) {
                    continue;
                }
                slots[i] = Some(key);
                if let Some(next) = fit(&slots) {
                    result = next;
                    break;
                }
                slots[i] = None;
            }
        }
        Some((result, slots))
    }
    fn select(&mut self, i: usize, zone: usize) {
        self.selected = Some((i, zone));
        let mut offers = self.offers.iter().copied();
        self.assignments = (0..self.layouts[i].zones.len())
            .map(|n| {
                if n == zone {
                    Some(self.key)
                } else {
                    offers.next()
                }
            })
            .collect();
        self.previous = None;
    }
    // Use the same hit test for the preview and the final mouse-up.
    // A release can land in the next zone between two drag frames.
    fn point_at_tile(&mut self, x: f32, y: f32) -> bool {
        let previous = self.selected;
        let hit = if (30. ..470.).contains(&x) {
            let column = ((x - 30.) / 88.) as usize;
            let i = self.page * COLS + column;
            let u = (((x - 30. - column as f32 * 88.) / TILE) * UNIT as f32) as i32;
            let v = (((y - TOP) / HEIGHT) * UNIT as f32) as i32;
            self.layouts
                .get(i)
                .and_then(|l| l.hit(u, v))
                .map(|n| (i, n))
        } else {
            None
        };
        if previous == hit {
            return false;
        }
        if let Some((i, n)) = hit {
            self.select(i, n)
        } else {
            self.selected = None
        }
        true
    }
    fn dwell(&mut self, action: usize) -> bool {
        if let Some((a, t)) = self.hover
            && a == action
        {
            if t.elapsed() < Duration::from_millis(480) {
                return false;
            }
        } else {
            self.hover = Some((action, Instant::now()));
            return false;
        }
        self.hover = Some((action, Instant::now()));
        true
    }
    fn swap(&mut self, n: usize) {
        let Some((_, zone)) = self.selected else {
            return;
        };
        if n == zone || self.offers.is_empty() {
            return;
        }
        let old = self.assignments[n];
        let start = self
            .offers
            .iter()
            .position(|k| Some(*k) == old)
            .map_or(0, |v| v + 1);
        let new = self
            .offers
            .iter()
            .cycle()
            .skip(start)
            .take(self.offers.len())
            .find(|k| !self.assignments.contains(&Some(**k)))
            .copied()
            .or_else(|| self.offers.get(start % self.offers.len()).copied());
        if let Some(other) = self.assignments.iter().position(|k| *k == new) {
            self.assignments[other] = old
        }
        self.assignments[n] = new;
    }
    fn adjust(&mut self, x: i32, y: i32, lock: bool) -> bool {
        let Some((i, n)) = self.selected else {
            self.guard.scroll(false);
            self.changed = false;
            self.previous = None;
            return false;
        };
        let layout = &mut self.layouts[i];
        let steps = self.guard.scroll(!layout.free && layout.zones.len() > 1);
        let z = layout.zones[n];
        let mut modified = false;
        if steps != 0 {
            modified = layout.grow(n, z.width() != UNIT, steps * 500)
        }
        if lock && let Some((a, b)) = self.previous {
            let (dx, dy) = (x - a, y - b);
            let vertical = z.height() == UNIT || (z.width() != UNIT && dx.abs() >= dy.abs());
            let delta = if vertical { dx } else { dy };
            let grow = if z.edges(vertical).1 == UNIT {
                -delta
            } else {
                delta
            };
            modified |= layout.grow(n, vertical, grow * 20);
        }
        self.changed = lock || modified || (self.changed && self.previous == Some((x, y)));
        self.previous = Some((x, y));
        modified
    }
}

impl Manager {
    pub(super) fn begin(&mut self, k: Key, cx: &mut Context<Self>) {
        if self.restore.is_some()
            || self.drag.as_ref().is_some_and(|d| d.key == k)
            || !native::held()
            || !native::movable(k)
        {
            return;
        }
        let Some((start, was_maximized)) =
            native::drag_origin(k).or_else(|| native::bounds(k).map(|r| (r, native::maximized(k))))
        else {
            return;
        };
        self.close(cx);
        self.screens = native::screens();
        self.message.clear();
        let mut drag = Drag::new(k, start, self.options.choices());
        drag.was_maximized = was_maximized;
        self.drag = Some(drag);
        // The first mouse sample may already be over the notch.
        self.tick(cx);
        if self.drag.is_none() {
            return;
        }
        self.tracking = Some(cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(8))
                    .await;
                if !weak
                    .update(cx, |m, cx| {
                        m.tick(cx);
                        m.drag.is_some()
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        }));
    }
    fn tick(&mut self, cx: &mut Context<Self>) {
        let Some(d) = self.drag.as_mut() else { return };
        let k = d.key;
        if native::cancelled() || !native::alive(k) {
            self.close(cx);
            return;
        }
        if !native::held() {
            // Custom title bars can omit MOVESIZEEND. Give the source a
            // chance to finish its own placement before applying our drop.
            if d.released.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(60) {
                if native::release_point(k).is_some() {
                    self.end(k, cx)
                } else {
                    self.close(cx)
                }
            }
            return;
        }
        if let Some(resize) = d.resize.as_mut() {
            if let Some(now) = native::bounds(k) {
                resize.update(now)
            }
            return;
        }
        if !d.moved {
            let Some(now) = native::bounds(k) else { return };
            if now == d.start {
                return;
            }
            if !d.was_maximized
                && (now.width() != d.start.width() || now.height() != d.start.height())
            {
                let start = d.start;
                if let Some(mut resize) = resize::Resize::start(self, k, start, now) {
                    resize.update(now);
                    self.drag.as_mut().unwrap().resize = Some(resize);
                } else {
                    self.close(cx)
                }
                return;
            }
            d.moved = true;
        }
        let Some((px, py)) = native::cursor() else {
            return;
        };
        let Some(screen) = self
            .screens
            .iter()
            .find(|s| s.bounds.contains(px, py))
            .cloned()
        else {
            return;
        };
        let a = self.settings.read(cx);
        let origin = panel_origin(&screen, a, PICKER_HEIGHT);
        let scale = screen.scale();
        let cursor = point(
            gpui::px((px - screen.bounds.x) as f32 / scale),
            gpui::px((py - screen.bounds.y) as f32 / scale),
        );
        let x = f32::from(cursor.x - origin.x);
        let y = f32::from(cursor.y - origin.y);
        let id = screen.name();
        let hit = over_notch(&screen, a, cursor);
        if d.screen != id {
            d.screen.clear();
            d.selected = None;
            d.guard.scroll(false);
            if self.view == View::Preview {
                self.hide(cx)
            }
            if !hit {
                return;
            }
            self.scan_windows(false);
            if self.app(k).is_none() {
                self.close(cx);
                return;
            }
            let d = self.drag.as_mut().unwrap();
            d.screen = id.clone();
            d.offers = self
                .apps
                .iter()
                .filter(|app| {
                    app.key != k
                        && app.screen == id
                        && !self.detached.contains(&app.key)
                        && self.options.mode != Mode::Manual
                })
                .map(|app| app.key)
                .collect();
            // Keep cross-process messages off the input and render paths.
            let keys: Vec<_> = std::iter::once(k).chain(d.offers.iter().copied()).collect();
            let screen_id = id.clone();
            cx.spawn(async move |weak, cx| {
                let sizes: HashMap<_, _> = cx
                    .background_executor()
                    .spawn(async move {
                        keys.into_iter()
                            .map(|key| (key, native::minimum_size(key)))
                            .collect()
                    })
                    .await;
                let _ = weak.update(cx, |m, cx| {
                    if let Some(d) = m
                        .drag
                        .as_mut()
                        .filter(|d| d.key == k && d.screen == screen_id)
                    {
                        d.minimums = sizes;
                        cx.notify()
                    }
                });
            })
            .detach();
            self.show(View::Preview, cx);
        }
        let d = self.drag.as_mut().unwrap();
        let shift = native::shift() && d.selected.is_some();
        let lock = shift
            || (d.selected.is_some()
                && d.changed
                && d.previous == Some((x.round() as i32, y.round() as i32)));
        if !lock && !hit && (!(-20. ..WIDTH + 20.).contains(&x) || !(-20. ..210.).contains(&y)) {
            d.screen.clear();
            d.selected = None;
            d.guard.scroll(false);
            self.hide(cx);
            return;
        }
        if !lock {
            let mut dwell = None;
            if (TOP..TOP + HEIGHT).contains(&y) {
                if d.point_at_tile(x, y) {
                    cx.notify()
                }
                if !(30. ..470.).contains(&x) && d.layouts.len() > COLS {
                    dwell = Some(if x < 30. { 100 } else { 101 });
                }
            } else if (SWAP..SWAP + 48.).contains(&y)
                && (10. ..490.).contains(&x)
                && !d.assignments.is_empty()
            {
                let slot = ((x - 10.) * d.assignments.len() as f32 / 480.) as usize;
                let chip = 480. / d.assignments.len() as f32;
                if (x - 10.) % chip < 25.
                    && d.layout().is_some_and(|l| l.free)
                    && d.selected.is_some_and(|(_, n)| n != slot)
                {
                    d.select(d.selected.unwrap().0, slot);
                    cx.notify();
                } else {
                    dwell = Some(slot)
                }
            } else if y < TOP && d.selected.take().is_some() {
                cx.notify()
            }
            if let Some(action) = dwell {
                if d.dwell(action) {
                    if action >= 100 {
                        let pages = d.layouts.len().div_ceil(COLS);
                        d.page = (d.page + if action == 100 { pages - 1 } else { 1 }) % pages;
                        d.selected = None;
                        d.assignments.clear();
                    } else {
                        d.swap(action)
                    }
                    cx.notify()
                }
            } else {
                d.hover = None
            }
        }
        if d.adjust((x.round()) as i32, (y.round()) as i32, shift) {
            cx.notify()
        }
    }
    pub(super) fn end(&mut self, k: Key, cx: &mut Context<Self>) {
        if self.drag.as_ref().is_none_or(|d| d.key != k) {
            return;
        }
        if native::held() {
            return;
        }
        let mut d = self.drag.take().unwrap();
        self.tracking = None;
        self.hide(cx);
        if let Some(resize) = d.resize.take() {
            if native::cancelled() {
                resize.cancel()
            } else {
                resize.finish(self)
            }
            if !self.message.is_empty() {
                self.show(View::Saved, cx);
            }
            return;
        }
        if !d.moved
            && !d.was_maximized
            && !native::cancelled()
            && let Some(now) = native::bounds(k)
            && (now.width() != d.start.width() || now.height() != d.start.height())
            && let Some(resize) = resize::Resize::start(self, k, d.start, now)
        {
            resize.finish(self);
            return;
        }
        if !d.moved || native::cancelled() || !native::movable(k) {
            return;
        }
        let id = d.screen.clone();
        let inside = self.screen(&id).is_some_and(|s| {
            let Some((px, py)) = native::release_point(k).or_else(native::cursor) else {
                return false;
            };
            let a = self.settings.read(cx);
            let origin = panel_origin(s, a, PICKER_HEIGHT);
            let x = (px - s.bounds.x) as f32 / s.scale() - f32::from(origin.x);
            let y = (py - s.bounds.y) as f32 / s.scale() - f32::from(origin.y);
            let locked = d.selected.is_some()
                && (native::shift()
                    || d.changed && d.previous == Some((x.round() as i32, y.round() as i32)));
            if !locked && (TOP..TOP + HEIGHT).contains(&y) {
                d.point_at_tile(x, y);
            }
            s.bounds.contains(px, py)
                && (locked || ((-20. ..WIDTH + 20.).contains(&x) && (TOP..210.).contains(&y)))
        });
        let Some((i, _)) = d.selected.filter(|_| inside) else {
            if self.options.mode == Mode::Automatic && native::bounds(k) != Some(d.start) {
                let mut changed = vec![];
                for (name, g) in &mut self.groups {
                    if g.find(k).is_some() {
                        g.forget(k);
                        self.detached.insert(k);
                        changed.push(name.clone());
                    }
                }
                for name in changed {
                    self.place(&name, true)
                }
            }
            return;
        };
        self.scan_windows(false);
        if self.screen(&id).is_none() || self.app(k).is_none() {
            return;
        }
        let work = self.screen(&id).unwrap().work;
        // A quick release can beat the asynchronous probe.
        for key in d.assignments.iter().flatten() {
            d.minimums
                .entry(*key)
                .or_insert_with(|| native::minimum_size(*key));
        }
        d.offers
            .retain(|key| self.app(*key).is_some() && d.minimums.contains_key(key));
        let Some((fitted, assignments)) = d.plan(work) else {
            self.save = None;
            self.message = self.size_message(k, d.minimums[&k]);
            self.show(View::Saved, cx);
            return;
        };
        let layout = d.layouts[i].clone();
        let adjusted = self.options.choices().get(i) != Some(&layout);
        let mut group = Group::new(fitted);
        for (slot, assign) in group.slots.iter_mut().zip(&assignments) {
            if let Some(key) = assign
                && self.app(*key).is_some()
            {
                slot.push(*key)
            }
        }
        // Two independent manual drops onto the same split still form a
        // linked pair. Never pull a previously moved window back into place.
        if self.options.mode == Mode::Manual
            && let Some(prior) = self.groups.get(&id)
            && prior.layout.zones == group.layout.zones
            && let Some(screen) = self.screen(&id)
        {
            for (i, slot) in group.slots.iter_mut().enumerate() {
                if slot.is_empty() {
                    slot.extend(prior.slots[i].iter().copied().filter(|&old| {
                        old != k
                            && self.app(old).is_some()
                            && resize::still_tiled(old, group.layout.zones[i].on(screen.work))
                    }));
                }
            }
        }
        self.detached.remove(&k);
        let mut previous = vec![];
        for (name, g) in &mut self.groups {
            if name != &id && g.find(k).is_some() {
                g.forget(k);
                previous.push(name.clone())
            }
        }
        self.groups.insert(id.clone(), group);
        for old in previous {
            self.place(&old, true)
        }
        self.place_with_sizes(&id, false, d.minimums);
        self.save = adjusted.then_some(layout);
        if self.options.mode == Mode::Automatic {
            self.queue_change(cx)
        }
        if self.options.mode == Mode::Manual && self.groups[&id].slots.iter().any(Vec::is_empty) {
            self.load_icons(cx);
            self.show(View::Manual(id), cx);
        } else if adjusted || !self.message.is_empty() {
            self.show(View::Saved, cx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Drag, Key, Rect};
    use crate::tiling::presets;

    fn key(id: isize) -> Key {
        Key { id, pid: 1 }
    }

    #[test]
    fn swapping_suggestions_leaves_the_dragged_app_in_place() {
        let mut d = Drag::new(key(1), Rect::FULL, presets());
        d.offers = vec![key(2), key(3), key(4)];
        d.select(2, 1);
        assert_eq!(
            d.assignments,
            vec![Some(key(2)), Some(key(1)), Some(key(3))]
        );
        d.swap(0);
        assert_eq!(
            d.assignments,
            vec![Some(key(4)), Some(key(1)), Some(key(3))]
        );
        d.swap(1);
        assert_eq!(d.assignments[1], Some(key(1)));
        d.offers.pop();
        d.select(2, 1);
        d.swap(2);
        assert_eq!(
            d.assignments,
            vec![Some(key(3)), Some(key(1)), Some(key(2))]
        );
    }

    #[test]
    fn release_tracks_the_last_tile_without_resetting_swaps() {
        let mut drag = Drag::new(key(1), Rect::FULL, presets());
        drag.offers = vec![key(2), key(3)];
        assert!(drag.point_at_tile(40., 55.));
        drag.swap(1);
        assert!(!drag.point_at_tile(45., 55.));
        assert_eq!(drag.assignments[1], Some(key(3)));
        assert!(drag.point_at_tile(102., 55.));
        assert_eq!(drag.assignments[1], Some(key(1)));
        assert!(drag.point_at_tile(481., 55.));
        assert!(drag.selected.is_none());
    }
    #[test]
    fn manual_selection_does_not_fill_neighbors() {
        let mut d = Drag::new(key(1), Rect::FULL, presets());
        d.select(3, 2);
        assert_eq!(d.assignments, vec![None, None, Some(key(1)), None]);
        d.swap(3);
        assert_eq!(d.assignments[3], None);
        d.select(0, 1);
        assert_eq!(d.assignments, vec![None, Some(key(1))]);
    }
}
