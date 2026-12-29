//! Layout geometry in ten-thousandths of the monitor work area. Templates
//! never contain live handles. The same rectangles drive previews and drops.
mod fit;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const UNIT: i32 = 10000;
const MIN: i32 = 800;
pub const LIMIT: usize = 12;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Smart,
    Manual,
    Automatic,
}

#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub enabled: bool,
    pub mode: Mode,
    pub layouts: Vec<Layout>,
    pub order: Vec<String>,
    pub excluded: Vec<PathBuf>,
    pub workspaces: Vec<Workspace>,
}

impl Options {
    pub fn validate(&mut self) {
        self.layouts.retain(Layout::valid);
        self.workspaces.retain(|w| {
            !w.screens.is_empty()
                && w.screens.iter().all(|s| {
                    s.layout.valid() && s.apps.iter().all(|a| a.zone < s.layout.zones.len())
                })
        });
    }
    pub fn choices(&self) -> Vec<Layout> {
        let mut all = self.layouts.clone();
        for preset in presets() {
            if !all.iter().any(|l| l.name == preset.name) {
                all.push(preset);
            }
        }
        if !self.order.is_empty() {
            all.sort_by_cached_key(|l| {
                self.order
                    .iter()
                    .position(|name| name == &l.name)
                    .unwrap_or(usize::MAX)
            });
        }
        all
    }
    pub fn swap_layouts(&mut self, a: usize, b: usize) {
        let mut names: Vec<_> = self.choices().into_iter().map(|l| l.name).collect();
        if a != b && a < names.len() && b < names.len() {
            names.swap(a, b);
            self.order = names;
        }
    }
    pub fn delete(&mut self, i: usize) {
        let removed = self.layouts.remove(i);
        if !presets().iter().any(|p| p.name == removed.name) {
            self.order.retain(|n| *n != removed.name);
        }
    }
    pub fn save(&mut self, l: Layout) {
        if let Some(old) = self.layouts.iter_mut().find(|old| old.name == l.name) {
            *old = l
        } else {
            if !self.order.is_empty() && !self.order.contains(&l.name) {
                self.order.push(l.name.clone());
            }
            self.layouts.insert(0, l)
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub name: String,
    pub launch: bool,
    pub screens: Vec<SavedScreen>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedScreen {
    pub monitor: String,
    pub layout: Layout,
    pub apps: Vec<SavedApp>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedApp {
    pub path: PathBuf,
    pub title: String,
    pub zone: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub r: i32,
    pub b: i32,
}
impl Rect {
    pub const FULL: Self = Self {
        x: 0,
        y: 0,
        r: UNIT,
        b: UNIT,
    };
    pub fn width(self) -> i32 {
        self.r - self.x
    }
    pub fn height(self) -> i32 {
        self.b - self.y
    }
    pub fn area(self) -> i64 {
        i64::from(self.width()) * i64::from(self.height())
    }
    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.r).contains(&x) && (self.y..self.b).contains(&y)
    }
    pub fn on(self, screen: Self) -> Self {
        let x = |n: i32| screen.x + (n * screen.width() + UNIT / 2) / UNIT;
        let y = |n: i32| screen.y + (n * screen.height() + UNIT / 2) / UNIT;
        Self {
            x: x(self.x),
            y: y(self.y),
            r: x(self.r),
            b: y(self.b),
        }
    }
    pub fn relative(self, screen: Self) -> Self {
        let x = |n: i32| ((n - screen.x) * UNIT / screen.width().max(1)).clamp(0, UNIT);
        let y = |n: i32| ((n - screen.y) * UNIT / screen.height().max(1)).clamp(0, UNIT);
        Self {
            x: x(self.x),
            y: y(self.y),
            r: x(self.r),
            b: y(self.b),
        }
    }
    fn join(self, o: Self) -> Option<Self> {
        let both = Self {
            x: self.x.min(o.x),
            r: self.r.max(o.r),
            y: self.y.min(o.y),
            b: self.b.max(o.b),
        };
        (both.area() == self.area() + o.area() && !self.overlaps(o)).then_some(both)
    }
    fn overlaps(self, o: Self) -> bool {
        self.x < o.r && o.x < self.r && self.y < o.b && o.y < self.b
    }
    pub fn moved(self, dx: i32, dy: i32) -> Self {
        let dx = dx.clamp(-self.x, UNIT - self.r);
        let dy = dy.clamp(-self.y, UNIT - self.b);
        Self {
            x: self.x + dx,
            r: self.r + dx,
            y: self.y + dy,
            b: self.b + dy,
        }
    }
    pub fn fit(mut self) -> Self {
        self.x = self.x.clamp(0, UNIT - MIN);
        self.y = self.y.clamp(0, UNIT - MIN);
        self.r = self.r.clamp(self.x + MIN, UNIT);
        self.b = self.b.clamp(self.y + MIN, UNIT);
        self
    }
    pub fn edges(self, vertical: bool) -> (i32, i32) {
        if vertical {
            (self.x, self.r)
        } else {
            (self.y, self.b)
        }
    }
    fn edge(&mut self, vertical: bool, end: bool) -> &mut i32 {
        match (vertical, end) {
            (true, true) => &mut self.r,
            (true, false) => &mut self.x,
            (false, true) => &mut self.b,
            (false, false) => &mut self.y,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub free: bool,
    pub zones: Vec<Rect>,
}
impl Layout {
    pub fn single(name: &str, free: bool) -> Self {
        Self {
            name: name.into(),
            free,
            zones: vec![Rect::FULL],
        }
    }
    pub fn grid(columns: usize, rows: usize) -> Option<Self> {
        let count = columns.checked_mul(rows)?;
        if !(1..=LIMIT).contains(&count) {
            return None;
        }
        let edge = |i: usize, n: usize| (i * UNIT as usize / n) as i32;
        let zones = (0..count)
            .map(|i| {
                let (x, y) = (i % columns, i / columns);
                Rect {
                    x: edge(x, columns),
                    r: edge(x + 1, columns),
                    y: edge(y, rows),
                    b: edge(y + 1, rows),
                }
            })
            .collect();
        Some(Self {
            name: String::new(),
            free: false,
            zones,
        })
    }
    pub fn valid(&self) -> bool {
        (1..=LIMIT).contains(&self.zones.len())
            && self.zones.iter().all(|z| z.fit() == *z)
            && (self.free
                || (self.zones.iter().map(|z| z.area()).sum::<i64>() == Rect::FULL.area()
                    && self
                        .zones
                        .iter()
                        .enumerate()
                        .all(|(i, z)| !self.zones[..i].iter().any(|o| o.overlaps(*z)))))
    }
    pub fn split(&mut self, i: usize, vertical: bool) -> bool {
        if self.free || self.zones.len() >= LIMIT {
            return false;
        }
        let Some(z) = self.zones.get_mut(i) else {
            return false;
        };
        let (a, b) = z.edges(vertical);
        if b - a < MIN * 2 {
            return false;
        }
        let mut next = *z;
        *z.edge(vertical, true) = (a + b) / 2;
        *next.edge(vertical, false) = (a + b) / 2;
        self.zones.push(next);
        true
    }
    pub fn remove(&mut self, i: usize) -> bool {
        if i >= self.zones.len() || self.zones.len() == 1 {
            return false;
        }
        if !self.free {
            let z = self.zones[i];
            let Some((other, merged)) = self
                .zones
                .iter()
                .enumerate()
                .find_map(|(j, o)| z.join(*o).map(|m| (j, m)))
            else {
                return false;
            };
            self.zones[other] = merged;
        }
        self.zones.remove(i);
        true
    }
    // Move only the connected part of a divider. At a T junction a pane
    // touching two neighbors must move both shared edges together.
    pub fn adjust(&mut self, i: usize, vertical: bool, end: bool, delta: i32) -> bool {
        if self.free || i >= self.zones.len() {
            return false;
        }
        let edge = *self.zones[i].edge(vertical, end);
        if edge == 0 || edge == UNIT {
            return false;
        }
        let parts = self.divider(i, vertical, edge);
        let mut offset = delta;
        for &(j, last) in &parts {
            let (a, b) = self.zones[j].edges(vertical);
            if last {
                offset = offset.max(MIN - (b - a))
            } else {
                offset = offset.min(b - a - MIN)
            }
        }
        for (j, last) in parts {
            *self.zones[j].edge(vertical, last) += offset;
        }
        offset != 0
    }
    fn divider(&self, i: usize, vertical: bool, edge: i32) -> Vec<(usize, bool)> {
        let (mut lo, mut hi) = self.zones[i].edges(!vertical);
        let mut parts = vec![];
        loop {
            let span = (lo, hi);
            parts.clear();
            for (j, z) in self.zones.iter().enumerate() {
                let (a, b) = z.edges(vertical);
                let (l, h) = z.edges(!vertical);
                if (a == edge || b == edge) && l < hi && h > lo {
                    parts.push((j, b == edge));
                    lo = lo.min(l);
                    hi = hi.max(h);
                }
            }
            if span == (lo, hi) {
                return parts;
            }
        }
    }
    pub fn grow(&mut self, i: usize, vertical: bool, delta: i32) -> bool {
        let (a, b) = self.zones[i].edges(vertical);
        if b != UNIT {
            self.adjust(i, vertical, true, delta)
        } else if a != 0 {
            self.adjust(i, vertical, false, -delta)
        } else {
            false
        }
    }
    pub fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.zones
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, z)| z.contains(x, y))
            .min_by_key(|(_, z)| z.area())
            .map(|(i, _)| i)
    }
}

pub fn presets() -> Vec<Layout> {
    let mut halves = Layout::single("Halves", false);
    halves.split(0, true);
    let mut wide = halves.clone();
    wide.name = "Focus".into();
    wide.grow(0, true, 1500);
    let mut side = wide.clone();
    side.name = "Sidebar".into();
    side.split(1, false);
    let mut grid = halves.clone();
    grid.name = "Grid".into();
    grid.split(0, false);
    grid.split(1, false);
    let mut rows = Layout::single("Rows", false);
    rows.split(0, false);
    let mut thirds = halves.clone();
    thirds.name = "Thirds".into();
    thirds.grow(0, true, -1667);
    thirds.split(1, true);
    vec![
        halves,
        wide,
        side,
        grid,
        thirds,
        rows,
        Layout::single("Full", false),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Key {
    pub id: isize,
    pub pid: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub layout: Layout,
    pub slots: Vec<Vec<Key>>,
    pub minimized: Vec<Key>,
}
impl Group {
    pub fn new(layout: Layout) -> Self {
        Self {
            slots: vec![vec![]; layout.zones.len()],
            layout,
            minimized: vec![],
        }
    }
    pub fn find(&self, k: Key) -> Option<usize> {
        self.slots.iter().position(|s| s.contains(&k))
    }
    pub fn active(&self, i: usize) -> Option<Key> {
        self.slots[i]
            .iter()
            .rev()
            .copied()
            .find(|k| !self.minimized.contains(k))
    }
    pub fn forget(&mut self, k: Key) {
        self.minimized.retain(|a| *a != k);
        for s in &mut self.slots {
            s.retain(|a| *a != k)
        }
    }
    pub fn insert(&mut self, k: Key, screen: Rect, scale: f32) {
        if self.find(k).is_some() {
            return;
        }
        if let Some(i) = self
            .slots
            .iter()
            .position(Vec::is_empty)
            .or_else(|| (0..self.slots.len()).find(|&i| self.active(i).is_none()))
        {
            self.slots[i].push(k);
            return;
        }
        if !self.layout.free {
            let candidate = self
                .layout
                .zones
                .iter()
                .enumerate()
                .filter_map(|(i, z)| {
                    let r = z.on(screen);
                    let w = r.width() as f32 / (380. * scale);
                    let h = r.height() as f32 / (260. * scale);
                    (w.max(h) >= 2. && w.min(h) >= 1.).then_some((r.area(), i, w >= h))
                })
                .max();
            if let Some((_, i, vertical)) = candidate
                && self.layout.split(i, vertical)
            {
                self.slots.push(vec![k]);
                return;
            }
        }
        let i = self
            .slots
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| s.len())
            .unwrap()
            .0;
        self.slots[i].push(k);
    }
    /// Compact a copy, preserving every original slot for restore.
    pub fn visible(&self) -> Vec<Rect> {
        let mut result = self.layout.zones.clone();
        if self.layout.free {
            return result;
        }
        let mut empty: Vec<_> = (0..result.len())
            .filter(|&i| self.active(i).is_none())
            .collect();
        let mut removed = vec![false; result.len()];
        // A hole can touch several shorter panes along one edge. Extend
        // them together only if their union spans that edge exactly.
        'compact: loop {
            for (n, &i) in empty.iter().enumerate() {
                let hole = result[i];
                for axis in [true, false] {
                    let (a, b) = hole.edges(axis);
                    let (lo, hi) = hole.edges(!axis);
                    for (end, from, to) in [(true, a, b), (false, b, a)] {
                        let mut neighbors = Vec::new();
                        let mut span = 0;
                        for (j, z) in result.iter().enumerate() {
                            let (l, h) = z.edges(!axis);
                            let (start, finish) = z.edges(axis);
                            if !removed[j]
                                && l >= lo
                                && h <= hi
                                && (if end { finish } else { start }) == from
                            {
                                span += h - l;
                                neighbors.push(j);
                            }
                        }
                        if span == hi - lo {
                            for j in neighbors {
                                *result[j].edge(axis, end) = to;
                            }
                            removed[i] = true;
                            empty.remove(n);
                            continue 'compact;
                        }
                    }
                }
            }
            break;
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(id: isize) -> Key {
        Key { id, pid: 10 }
    }
    #[test]
    fn custom_and_builtin_layout_order_survives_save_reload_and_delete() {
        let mut options = Options::default();
        options.save(Layout::single("Custom", true));
        options.swap_layouts(0, 6);
        let order = options.choices();
        assert_eq!(order[6].name, "Custom");
        assert_eq!(order[0].name, "Rows");
        options.save(order[1].clone());
        let mut reloaded: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        reloaded.validate();
        assert_eq!(reloaded.choices(), order);
        reloaded.delete(0);
        assert_eq!(reloaded.choices(), order);
        reloaded.delete(0);
        assert!(!reloaded.order.iter().any(|n| n == "Custom"));
        assert_eq!(reloaded.choices()[0].name, "Rows");
    }
    #[test]
    fn custom_grids_partition_the_full_screen_in_reading_order() {
        for cols in 0..=LIMIT + 1 {
            for rows in 0..=LIMIT + 1 {
                let layout = Layout::grid(cols, rows);
                assert_eq!(layout.is_some(), (1..=LIMIT).contains(&(cols * rows)));
                if let Some(l) = layout {
                    assert!(l.valid());
                    assert_eq!(l.hit(0, 0), Some(0));
                    assert_eq!(l.hit(UNIT - 1, UNIT - 1), Some(rows * cols - 1));
                }
            }
        }
    }
    #[test]
    fn presets_cover_work_area_after_resize() {
        for mut l in presets() {
            for i in 0..l.zones.len() {
                for axis in [true, false] {
                    for delta in [-6000, 700, 8000] {
                        l.grow(i, axis, delta);
                        assert!(l.valid(), "{l:?}");
                    }
                }
            }
        }
    }
    #[test]
    fn signed_screen_coordinates_share_edges() {
        let s = Rect {
            x: -1919,
            y: -400,
            r: 0,
            b: 641,
        };
        let z = presets()[0].zones.clone();
        assert_eq!(z[0].on(s).r, z[1].on(s).x);
        assert_eq!(z[1].on(s).r, 0);
    }
    #[test]
    fn minimize_is_reversible() {
        let mut g = Group::new(presets()[2].clone());
        for (i, slot) in g.slots.iter_mut().enumerate() {
            slot.push(key(i as isize))
        }
        g.minimized.push(key(2));
        assert_eq!(g.visible()[1].b, UNIT);
        g.minimized.clear();
        assert_eq!(g.visible(), g.layout.zones);
    }
    #[test]
    fn compaction_fills_every_preset_with_any_nonempty_subset() {
        for l in presets() {
            for mask in 1..(1 << l.zones.len()) {
                let mut group = Group::new(l.clone());
                for (i, slot) in group.slots.iter_mut().enumerate() {
                    if mask & (1 << i) != 0 {
                        slot.push(key(i as isize))
                    }
                }
                let mut visible = l.clone();
                visible.zones = group
                    .visible()
                    .into_iter()
                    .enumerate()
                    .filter_map(|(i, z)| group.active(i).map(|_| z))
                    .collect();
                assert!(visible.valid(), "{visible:?}, mask {mask}");
            }
        }
    }
    #[test]
    fn freeform_hit_prefers_smallest_and_latest_zone() {
        let mut layout = Layout::single("Float", true);
        let inset = Rect {
            x: 1000,
            y: 1000,
            r: 5000,
            b: 5000,
        };
        layout.zones.extend([inset, inset]);
        assert_eq!(layout.hit(1500, 2000), Some(2));
        assert_eq!(layout.hit(5000, 5000), Some(0));
        assert_eq!(Group::new(layout.clone()).visible(), layout.zones);
    }
    #[test]
    fn old_settings_default_to_opt_in_and_invalid_zones_are_discarded() {
        let mut options: Options = serde_json::from_str("{}").unwrap();
        assert!(!options.enabled);
        assert_eq!(options.mode, Mode::Smart);
        let mut l = Layout::single("invalid", false);
        l.zones[0].r = i32::MIN;
        options.layouts.push(l);
        options.workspaces.push(Workspace {
            name: "bad".into(),
            launch: false,
            screens: vec![SavedScreen {
                monitor: "a".into(),
                layout: presets()[0].clone(),
                apps: vec![SavedApp {
                    path: "editor.exe".into(),
                    title: "title".into(),
                    zone: 2,
                }],
            }],
        });
        options.validate();
        assert_eq!(options, Options::default());
    }
    #[test]
    fn overflow_respects_freeform() {
        for free in [true, false] {
            let mut g = Group::new(Layout::single("Desk", free));
            for id in 0..10 {
                g.insert(
                    key(id),
                    Rect {
                        x: 0,
                        y: 0,
                        r: 1000,
                        b: 700,
                    },
                    1.,
                )
            }
            assert_eq!(g.slots.len(), if free { 1 } else { 4 });
            assert_eq!(g.slots.iter().map(Vec::len).sum::<usize>(), 10);
            assert!(g.layout.valid());
        }
    }
}
