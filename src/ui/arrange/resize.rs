//! A native border drag owns the active window. Mirror only the connected
//! edges of its tiled neighbors, then commit the result to the live group.
use super::*;

pub(super) struct Resize {
    screen: String,
    work: Rect,
    source: Key,
    slot: usize,
    start: Rect,
    original: Layout,
    members: Vec<(usize, Key)>,
    last: Rect,
}

fn near(a: Rect, b: Rect) -> bool {
    [a.x - b.x, a.y - b.y, a.r - b.r, a.b - b.b]
        .into_iter()
        .all(|d| d.abs() <= 4)
}

pub(super) fn still_tiled(key: Key, target: Rect) -> bool {
    !native::minimized(key)
        && !native::maximized(key)
        && native::movable(key)
        && native::visible_bounds(key).is_some_and(|actual| near(actual, target))
}

// Derive each sample from the initial split, without accumulating rounding
// errors. Use physical edge movement, keeping DWM's invisible borders out.
fn adjusted(base: &Layout, slot: usize, work: Rect, start: Rect, now: Rect) -> Layout {
    let mut result = base.clone();
    for vertical in [true, false] {
        let (a, b) = start.edges(vertical);
        let (c, d) = now.edges(vertical);
        let (end, delta) = match (c - a, d - b) {
            (0, delta) if delta != 0 => (true, delta),
            (delta, 0) if delta != 0 => (false, delta),
            _ => continue,
        };
        let (lo, hi) = work.edges(vertical);
        let (l, r) = base.zones[slot].on(work).edges(vertical);
        let (u, v) = base.zones[slot].edges(vertical);
        let pos = (if end { r } else { l }) + delta - lo;
        let relative = (pos as f64 * UNIT as f64 / (hi - lo).max(1) as f64).round() as i32;
        result.adjust(slot, vertical, end, relative - if end { v } else { u });
    }
    result
}

impl Resize {
    pub(super) fn start(manager: &Manager, key: Key, start: Rect, now: Rect) -> Option<Self> {
        let (screen, group, slot) = manager
            .groups
            .iter()
            .find_map(|(id, g)| Some((id, g, g.find(key)?)))?;
        if group.layout.free || native::maximized(key) {
            return None;
        }
        let work = manager.screen(screen)?.work;
        let original = group.layout.clone();
        let target = original.zones[slot].on(work);
        // The active window may already have moved several pixels since
        // MOVESIZESTART. Verify its original frame, not its current size.
        let frame = native::visible_bounds(key)?;
        let previous = Rect {
            x: start.x + frame.x - now.x,
            y: start.y + frame.y - now.y,
            r: start.r + frame.r - now.r,
            b: start.b + frame.b - now.b,
        };
        if !near(previous, target) && !near(frame, target) {
            return None;
        }
        let mut members = vec![];
        for (i, stack) in group.slots.iter().enumerate() {
            for &k in stack {
                if k != key
                    && !group.minimized.contains(&k)
                    && still_tiled(k, original.zones[i].on(work))
                {
                    members.push((i, k));
                }
            }
        }
        if !members.iter().any(|(i, _)| *i != slot) {
            return None;
        }
        Some(Self {
            screen: screen.clone(),
            work,
            source: key,
            slot,
            start,
            original,
            members,
            last: start,
        })
    }
    fn layout(&self, now: Rect) -> Layout {
        adjusted(&self.original, self.slot, self.work, self.start, now)
    }
    fn connected(&self, layout: &Layout) -> bool {
        self.members
            .iter()
            .any(|&(i, _)| i != self.slot && self.original.zones[i] != layout.zones[i])
    }
    pub(super) fn update(&mut self, now: Rect) {
        if now == self.last {
            return;
        }
        let next = self.layout(now);
        let prior = self.layout(self.last);
        self.last = now;
        let linked = self.connected(&next);
        for &(i, k) in &self.members {
            let rect = if linked {
                next.zones[i]
            } else {
                self.original.zones[i]
            };
            if rect != prior.zones[i] {
                native::resize_neighbor(k, rect.on(self.work));
            }
        }
    }
    pub(super) fn cancel(self) {
        let prior = self.layout(self.last);
        for (i, k) in self.members {
            if prior.zones[i] != self.original.zones[i] && !native::maximized(k) {
                native::place(k, self.original.zones[i].on(self.work));
            }
        }
    }
    pub(super) fn finish(self, manager: &mut Manager) {
        let Some(now) = native::bounds(self.source) else {
            return self.cancel();
        };
        let next = self.layout(now);
        if !self.connected(&next)
            || !native::movable(self.source)
            || native::maximized(self.source)
            || !manager
                .groups
                .get(&self.screen)
                .is_some_and(|g| g.layout == self.original)
        {
            return self.cancel();
        }
        // Final synchronous placement also detects applications that enforce
        // a larger minimum than the new zone. Preserve a usable split on failure.
        let mut success = true;
        let affected = self
            .members
            .iter()
            .copied()
            .chain([(self.slot, self.source)])
            .filter(|(i, _)| next.zones[*i] != self.original.zones[*i])
            .collect::<Vec<_>>();
        for &(i, k) in &affected {
            if native::maximized(k) || !native::place(k, next.zones[i].on(self.work)) {
                success = false;
            }
        }
        if success {
            if let Some(group) = manager.groups.get_mut(&self.screen) {
                group.layout = next;
            }
        } else {
            for (i, k) in affected {
                if !native::maximized(k) {
                    native::place(k, self.original.zones[i].on(self.work));
                }
            }
            manager.message =
                "A window reached its minimum size. The previous split was restored.".into();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, Rect, adjusted};
    use crate::tiling::presets;
    const MON: Rect = Rect {
        x: -1920,
        y: 0,
        r: 0,
        b: 1050,
    };
    #[test]
    fn either_side_moves_the_same_divider_and_keeps_outer_edges() {
        let l = &presets()[0];
        let a = l.zones[0].on(MON);
        let b = l.zones[1].on(MON);
        for offset in [-230, 0, 375] {
            let left = adjusted(
                l,
                0,
                MON,
                a,
                Rect {
                    r: a.r + offset,
                    ..a
                },
            );
            let right = adjusted(
                l,
                1,
                MON,
                b,
                Rect {
                    x: b.x + offset,
                    ..b
                },
            );
            assert_eq!(left, right);
            assert_eq!(left.zones[0].on(MON).r, b.x + offset);
            assert_eq!(left.zones[1].on(MON).x, b.x + offset);
            assert!(left.valid());
        }
    }
    #[test]
    fn shared_edges_follow_t_junctions_and_rows() {
        let l = &presets()[2];
        let a = l.zones[0].on(MON);
        let moved = adjusted(l, 0, MON, a, Rect { r: a.r - 125, ..a });
        for i in [1, 2] {
            assert_eq!(moved.zones[i].on(MON).x, a.r - 125)
        }
        let b = l.zones[1].on(MON);
        let rows = adjusted(l, 1, MON, b, Rect { b: b.b + 123, ..b });
        assert_eq!(rows.zones[2].on(MON).y, b.b + 123);
        assert_eq!(rows.zones[0], l.zones[0]);
    }
    #[test]
    fn freeform_move_or_outer_resize_keeps_the_layout() {
        let l = &presets()[0];
        let a = l.zones[0].on(MON);
        for r in [
            Rect { x: a.x + 20, ..a },
            Rect {
                x: a.x + 35,
                r: a.r + 35,
                ..a
            },
        ] {
            assert_eq!(&adjusted(l, 0, MON, a, r), l);
        }
        let free = Layout {
            free: true,
            ..l.clone()
        };
        assert_eq!(adjusted(&free, 0, MON, a, Rect { r: a.r - 80, ..a }), free);
    }
}
