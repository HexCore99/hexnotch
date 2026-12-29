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
    changed: bool,
    moved: bool,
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
            screen: String::new(),
            layouts,
            selected: None,
            page: 0,
            offers: vec![],
            assignments: vec![],
            changed: false,
            previous: None,
            hover: None,
            released: None,
        }
    }

    pub fn layout(&self) -> Option<&Layout> {
        self.selected.map(|(i, _)| &self.layouts[i])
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
        if self.restore.is_some() || !native::held() || !native::movable(k) {
            return;
        }
        let Some(start) = native::bounds(k) else {
            return;
        };
        self.close(cx);
        self.screens = native::screens();
        self.message.clear();
        self.drag = Some(Drag::new(k, start, self.options.choices()));
        self.tracking = Some(cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(12))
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
            if d.released.get_or_insert_with(Instant::now).elapsed() > Duration::from_millis(350) {
                self.close(cx)
            }
            return;
        }
        if !d.moved {
            let Some(now) = native::bounds(k) else { return };
            if now == d.start {
                return;
            }
            if now.width() != d.start.width() || now.height() != d.start.height() {
                self.close(cx);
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
        if d.screen != id {
            d.screen.clear();
            d.selected = None;
            d.guard.scroll(false);
            let hit = over_notch(&screen, a, cursor);
            if self.view == View::Preview {
                self.hide(cx)
            }
            if !hit {
                return;
            }
            self.scan(cx);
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
            self.show(View::Preview, cx);
            return;
        }
        let d = self.drag.as_mut().unwrap();
        let shift = native::shift() && d.selected.is_some();
        let lock = shift
            || (d.selected.is_some()
                && d.changed
                && d.previous == Some((x.round() as i32, y.round() as i32)));
        if !lock && (!(-20. ..WIDTH + 20.).contains(&x) || !(-20. ..210.).contains(&y)) {
            d.screen.clear();
            d.selected = None;
            d.guard.scroll(false);
            self.hide(cx);
            return;
        }
        if !lock {
            let mut dwell = None;
            if (TOP..TOP + HEIGHT).contains(&y) {
                if (30. ..470.).contains(&x) {
                    let col = ((x - 30.) / 88.) as usize;
                    let i = d.page * COLS + col;
                    if let Some(l) = d.layouts.get(i) {
                        let u = (((x - 30. - col as f32 * 88.) / TILE) * UNIT as f32) as i32;
                        let v = (((y - TOP) / HEIGHT) * UNIT as f32) as i32;
                        let zone = l.hit(u, v);
                        if let Some(n) = zone
                            && d.selected != Some((i, n))
                        {
                            d.select(i, n);
                            cx.notify()
                        } else if zone.is_none() && d.selected.take().is_some() {
                            cx.notify()
                        }
                    } else if d.selected.take().is_some() {
                        cx.notify()
                    }
                } else if d.layouts.len() > COLS {
                    if d.selected.take().is_some() {
                        cx.notify()
                    }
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
        let d = self.drag.take().unwrap();
        self.tracking = None;
        self.hide(cx);
        if !d.moved || native::held() || native::cancelled() || !native::movable(k) {
            return;
        }
        let id = d.screen.clone();
        let target = d.selected.filter(|_| {
            let Some(s) = self.screen(&id) else {
                return false;
            };
            let Some((px, py)) = native::cursor() else {
                return false;
            };
            let a = self.settings.read(cx);
            let origin = panel_origin(s, a, PICKER_HEIGHT);
            let x = (px - s.bounds.x) as f32 / s.scale() - f32::from(origin.x);
            let y = (py - s.bounds.y) as f32 / s.scale() - f32::from(origin.y);
            s.bounds.contains(px, py)
                && (native::shift()
                    || d.changed && d.previous == Some((x.round() as i32, y.round() as i32))
                    || ((-20. ..WIDTH + 20.).contains(&x) && (TOP..210.).contains(&y)))
        });
        let Some((i, _)) = target else {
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
        self.scan(cx);
        if self.screen(&id).is_none() || self.app(k).is_none() {
            return;
        }
        let layout = d.layouts[i].clone();
        let adjusted = self.options.choices().get(i) != Some(&layout);
        let mut group = Group::new(layout.clone());
        for (slot, assign) in group.slots.iter_mut().zip(&d.assignments) {
            if let Some(key) = assign
                && self.app(*key).is_some()
            {
                slot.push(*key)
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
        self.place(&id, false);
        self.save = adjusted.then_some(layout);
        if self.options.mode == Mode::Automatic {
            self.queue_change(cx)
        }
        if self.options.mode == Mode::Manual && self.groups[&id].slots.len() > 1 {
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
