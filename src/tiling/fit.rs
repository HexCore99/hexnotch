use super::{Layout, MIN, Rect, UNIT};

impl Layout {
    /// Fit the live split to the minimum visible size of each app. Try both
    /// axes first because moving one divider can turn a crossing into a T.
    pub fn fitted(&self, work: Rect, minimum: &[(i32, i32)]) -> Option<Self> {
        if self.zones.len() != minimum.len() || work.width() <= 0 || work.height() <= 0 {
            return None;
        }
        let fits = |layout: &Self| {
            layout.zones.iter().zip(minimum).all(|(z, &(w, h))| {
                let r = z.on(work);
                r.width() >= w && r.height() >= h
            })
        };
        if fits(self) {
            return Some(self.clone());
        }
        if self.free {
            return None;
        }
        [true, false].into_iter().find_map(|first| {
            let mut layout = self.clone();
            for vertical in [first, !first] {
                let length = if vertical {
                    work.width()
                } else {
                    work.height()
                };
                let sizes: Vec<_> = minimum
                    .iter()
                    .map(|&(w, h)| if vertical { w } else { h })
                    .collect();
                layout.fit_axis(vertical, length, &sizes)?;
            }
            (layout.valid() && fits(&layout)).then_some(layout)
        })
    }

    fn fit_axis(&mut self, vertical: bool, length: i32, sizes: &[i32]) -> Option<()> {
        if sizes.iter().any(|&size| size > length) {
            return None;
        }
        let pixel = |p: i32| (p * length + UNIT / 2) / UNIT;
        let unit = |p: i32| (p * UNIT + length / 2) / length;
        let mut order: Vec<_> = (0..self.zones.len()).collect();
        order.sort_by_key(|&i| self.zones[i].edges(vertical).1);
        let mut seen = vec![false; order.len()];
        let mut starts = vec![0; order.len()];
        let mut dividers = vec![];
        // Walk from left to right (or top to bottom) to reserve the least
        // space needed by all the windows before each connected divider.
        for i in order {
            let edge = self.zones[i].edges(vertical).1;
            if seen[i] || edge == UNIT {
                continue;
            }
            let parts = self.divider(i, vertical, edge);
            let mut low = 0;
            for &(j, end) in &parts {
                if end {
                    seen[j] = true;
                    low = low
                        .max(starts[j] + MIN)
                        .max(unit(pixel(starts[j]) + sizes[j]));
                }
            }
            if low > UNIT - MIN {
                return None;
            }
            for &(j, end) in &parts {
                if !end {
                    starts[j] = low;
                }
            }
            dividers.push((parts, edge, low));
        }
        // Work back from the fixed outer edge. Keep each requested position
        // whenever it still leaves enough room on the other side.
        for (parts, edge, low) in dividers.into_iter().rev() {
            let mut high = UNIT;
            for &(j, end) in &parts {
                if !end {
                    let right = self.zones[j].edges(vertical).1;
                    high = high.min(right - MIN).min(unit(pixel(right) - sizes[j]));
                }
            }
            if high < low {
                return None;
            }
            for (j, end) in parts {
                *self.zones[j].edge(vertical, end) = edge.clamp(low, high);
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tiling::presets;
    const WORK: Rect = Rect {
        x: -1920,
        y: 0,
        r: 0,
        b: 1032,
    };

    #[test]
    fn tall_top_window_only_borrows_from_its_own_column() {
        let grid = &presets()[3];
        let fitted = grid
            .fitted(WORK, &[(136, 32), (480, 600), (400, 270), (402, 271)])
            .unwrap();
        assert_eq!(fitted.zones[0], grid.zones[0]);
        assert_eq!(fitted.zones[1].on(WORK).b, 600);
        assert_eq!(fitted.zones[3].on(WORK).y, 600);
        assert_eq!(grid.zones[1].on(WORK).b, 516);
        assert!(fitted.valid());
    }
    #[test]
    fn fit_t_junction_or_decline_an_impossible_pair() {
        let side = &presets()[2];
        let fit = side
            .fitted(WORK, &[(480, 600), (642, 701), (400, 331)])
            .unwrap();
        assert_eq!(fit.zones[1].on(WORK).b, 701);
        assert_eq!(fit.zones[2].on(WORK).height(), 331);
        assert!(
            side.fitted(WORK, &[(480, 600), (642, 701), (642, 481)])
                .is_none()
        );
        assert!(
            Layout {
                free: true,
                ..side.clone()
            }
            .fitted(WORK, &[(480, 600), (642, 701), (400, 331)])
            .is_none()
        );
    }
    #[test]
    fn narrow_center_can_borrow_from_both_neighbors() {
        let thirds = &presets()[4];
        let fit = thirds
            .fitted(WORK, &[(400, 1), (1000, 1), (520, 1)])
            .unwrap();
        assert_eq!(fit.zones[1].on(WORK).width(), 1000);
        assert!(fit.valid());
    }
}
