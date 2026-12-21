mod frames;
mod overlay;
mod sensors;

use super::{display::Monitor, task_manager::sys};
use serde::{Deserialize, Serialize};

// Call after dropping the meter so the SDK can close before Windows tears down its threads.
pub fn finish_capture() {
    #[cfg(frameview)]
    frames::frameview::finish_session();
}

pub const GROUPS: [&str; 4] = ["FPS", "CPU", "GPU", "RAM"];
pub const METRIC_GROUP: [usize; LABELS.len()] = [0, 0, 0, 0, 1, 2, 3, 2, 1, 2, 1, 2];

pub const LABELS: [&str; 12] = [
    "FPS", "AVG", "1% LOW", "FRAME", "CPU", "GPU", "RAM", "VRAM", "CPU °C", "GPU °C", "CPU W",
    "GPU W",
];
use crate::appearance::Background;

// Older builds stored the surface as an RGB number. Keep the closest theme.
fn read_theme<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Background>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved {
        Theme(Background),
        Rgb(u32),
    }
    Ok(Option::<Saved>::deserialize(d)?.map(|saved| match saved {
        Saved::Theme(t) => t,
        Saved::Rgb(0x14233b) => Background::Ocean,
        Saved::Rgb(0x281d36) => Background::Violet,
        Saved::Rgb(_) => Background::Black,
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub enabled: bool,
    pub games: bool,
    pub x: u32,
    pub y: u32,
    pub rows: usize,
    pub mask: u16,
    pub accent: Option<u32>,
    pub order: [usize; LABELS.len()],
    pub grouped: bool,
    pub group_rows: usize,
    pub group_order: [usize; GROUPS.len()],
    #[serde(alias = "background", deserialize_with = "read_theme")]
    pub theme: Option<Background>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: false,
            games: true,
            x: 2,
            y: 4,
            rows: 2,
            mask: 0xf7,
            accent: None,
            order: std::array::from_fn(|i| i),
            grouped: false,
            group_rows: GROUPS.len(),
            group_order: std::array::from_fn(|i| i),
            theme: Some(Background::Black),
        }
    }
}
impl Options {
    pub fn ordered(self) -> [usize; LABELS.len()] {
        valid_order(self.order)
    }
    pub fn ordered_groups(self) -> [usize; GROUPS.len()] {
        valid_order(self.group_order)
    }
    pub fn move_group(&mut self, group: usize, to: usize) {
        self.group_order = self.ordered_groups();
        move_item(&mut self.group_order, group, to);
    }
    pub fn label_color(self) -> u32 {
        self.accent
            .unwrap_or_else(|| self.theme.map_or(0x69efca, Background::accent))
    }
    pub fn ink(self) -> u32 {
        self.theme.map_or(0xffffff, Background::ink)
    }
    pub fn move_label(&mut self, metric: usize, to: usize) {
        self.order = self.ordered();
        move_item(&mut self.order, metric, to);
    }
    pub fn selected(self) -> impl Iterator<Item = usize> + Clone {
        let bits = if self.mask & 0xfff == 0 { 1 } else { self.mask };
        let mut order = self.ordered();
        if self.grouped {
            let mut rank = [0; GROUPS.len()];
            for (i, group) in self.ordered_groups().into_iter().enumerate() {
                rank[group] = i;
            }
            order.sort_by_key(|&metric| rank[METRIC_GROUP[metric]]);
        }
        order.into_iter().filter(move |i| bits & (1 << i) != 0)
    }
    pub fn grid(self, max_cols: usize) -> Vec<Vec<usize>> {
        let max_cols = max_cols.max(1);
        if self.grouped {
            return self.grouped_grid(max_cols);
        }
        let mut iter = self.selected();
        let count = iter.clone().count();
        let rows = self.rows.clamp(1, count).max(count.div_ceil(max_cols));
        (0..rows)
            .map(|i| {
                iter.by_ref()
                    .take(count / rows + usize::from(i < count % rows))
                    .collect()
            })
            .collect()
    }

    fn grouped_grid(self, max_cols: usize) -> Vec<Vec<usize>> {
        let mut groups: Vec<Vec<usize>> = Vec::new();
        for metric in self.selected() {
            if let Some(group) = groups.last_mut()
                && METRIC_GROUP[group[0]] == METRIC_GROUP[metric]
            {
                group.push(metric);
            } else {
                groups.push(vec![metric]);
            }
        }

        let count = groups.len();
        let requested_rows = self.group_rows.clamp(1, count);
        let mut groups = groups.into_iter();
        let mut rows = Vec::new();
        for i in 0..requested_rows {
            let mut row = Vec::new();
            let groups_in_row = count / requested_rows + usize::from(i < count % requested_rows);
            for group in groups.by_ref().take(groups_in_row) {
                // Move whole groups to the next row when space is tight.
                // Only groups wider than the monitor need to be split.
                for chunk in group.chunks(max_cols) {
                    if row.len() + chunk.len() > max_cols {
                        rows.push(std::mem::take(&mut row));
                    }
                    row.extend_from_slice(chunk);
                }
            }
            rows.push(row);
        }
        rows
    }
}

fn valid_order<const N: usize>(order: [usize; N]) -> [usize; N] {
    let mut seen = 0u16;
    for i in order {
        if i >= N || seen & (1 << i) != 0 {
            return std::array::from_fn(|i| i);
        }
        seen |= 1 << i;
    }
    order
}

fn move_item(order: &mut [usize], item: usize, to: usize) {
    let Some(from) = order.iter().position(|&id| id == item) else {
        return;
    };
    let to = to.min(order.len() - 1);
    if to < from {
        order[to..=from].rotate_right(1);
    } else {
        order[from..=to].rotate_left(1);
    }
}

#[derive(Default)]
pub struct Meter {
    overlay: Option<overlay::Overlay>,
    sensors: Option<sensors::Worker>,
    trace: Option<frames::Trace>,
    tracing: bool,
    values: [Option<f64>; 12],
}
impl Meter {
    pub fn active(&self) -> bool {
        self.tracing || self.sensors.is_some() || self.overlay.is_some()
    }
    pub fn unavailable(&self) -> bool {
        self.tracing && self.trace.as_ref().is_none_or(frames::Trace::failed)
    }
    pub fn preview(&mut self, options: Options, m: &Monitor) {
        if let Some(view) = &mut self.overlay {
            view.draw(m, options, &self.values)
        }
    }
    pub fn sync(&mut self, options: Options, monitor: Option<&Monitor>) {
        let Some(m) = monitor.filter(|_| options.enabled) else {
            *self = Self::default();
            return;
        };
        let frames = options.mask & 15 != 0 || options.mask & 0xfff == 0;
        if self.tracing != frames {
            self.tracing = frames;
            self.trace = if frames { frames::Trace::start() } else { None };
        }
        let rates = self
            .trace
            .as_ref()
            .map(|t| t.sample(options.games))
            .unwrap_or_default();
        self.values[..4].copy_from_slice(&rates);
        let mask = options.mask & 0xff0;
        if self.sensors.as_ref().map_or(0, |s| s.mask) != mask {
            self.sensors = (mask != 0).then(|| sensors::Worker::start(mask));
            self.values[4..].fill(None);
        }
        if let Some(worker) = &self.sensors
            && let Ok(sample) = worker.rx.try_recv()
        {
            self.values[4..].copy_from_slice(&sample);
        }
        if self.overlay.is_none() {
            self.overlay = overlay::Overlay::new()
        }
        if let Some(view) = &mut self.overlay {
            view.draw(m, options, &self.values)
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "shows the actual overlay on an interactive Windows desktop"]
    fn live_meter() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let m = crate::windows::display::monitors()
            .into_iter()
            .find(|m| m.primary)
            .unwrap();
        let mut meter = Meter::default();
        let options = Options {
            enabled: true,
            games: false,
            mask: 0xfff,
            x: 0,
            y: 0,
            rows: 3,
            ..Default::default()
        };
        for i in 0..10 {
            meter.sync(options, Some(&m));
            let mut message = MSG::default();
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            if i == 6 {
                eprintln!(
                    "scale={} trace={} sample={:?}",
                    m.scale,
                    meter.trace.is_some(),
                    meter.values
                );
                assert!(meter.values[4].is_some() && meter.values[6].is_some());
                meter.overlay.as_ref().unwrap().verify_position(0, 0);
            }
            if i == 8 {
                let bottom = Options {
                    x: 100,
                    y: 100,
                    rows: 12,
                    ..options
                };
                meter.preview(bottom, &m);
                let scale = |v: f32| (v * m.scale).round() as i32;
                meter.overlay.as_ref().unwrap().verify_position(
                    scale(m.bounds.size.width.into()) - scale(146.),
                    scale(m.bounds.size.height.into()) - scale(360.),
                );
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        meter.sync(Options::default(), Some(&m));
        finish_capture();
        assert!(meter.overlay.is_none() && meter.trace.is_none() && meter.sensors.is_none());
    }

    #[test]
    #[ignore = "interactive: run a foreground game for 45 seconds with the meter enabled"]
    fn game_frame_capture() {
        use windows::Win32::UI::WindowsAndMessaging::*;
        let m = crate::windows::display::monitors()
            .into_iter()
            .find(|m| m.primary)
            .unwrap();
        let mut meter = Meter::default();
        let opts = Options {
            enabled: true,
            games: true,
            x: 0,
            y: 0,
            mask: 15,
            rows: 1,
            ..Default::default()
        };
        let mut complete = false;
        for _ in 0..90 {
            meter.sync(opts, Some(&m));
            let mut message = MSG::default();
            unsafe {
                while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&message);
                }
            }
            if let Some(trace) = &meter.trace {
                complete |= meter.values[..3]
                    .iter()
                    .all(|v| v.is_some_and(|v| v.is_finite() && v > 0.));
                trace.report(&meter.values[..4]);
            }
            std::thread::sleep(std::time::Duration::from_millis(500));
        }
        drop(meter);
        finish_capture();
        assert!(complete, "no complete game FPS sample");
    }
    #[test]
    fn grouped_grid_keeps_categories_together_after_reordering() {
        let mut options = Options {
            grouped: true,
            mask: (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5) | (1 << 7),
            ..Default::default()
        };
        options.move_group(2, 0);
        options.move_label(7, 0);
        assert_eq!(options.grid(4), [vec![7, 5], vec![0, 1], vec![4]]);
        assert_eq!(
            options.grid(1),
            [vec![7], vec![5], vec![0], vec![1], vec![4]]
        );
        let mut restored: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(restored.grid(4), options.grid(4));
        restored.group_rows = 1;
        assert_eq!(restored.grid(12), [vec![7, 5, 0, 1, 4]]);
        assert_eq!(restored.grid(3), [vec![7, 5], vec![0, 1, 4]]);
        restored.group_rows = 2;
        assert_eq!(restored.grid(12), [vec![7, 5, 0, 1], vec![4]]);
        restored.grouped = false;
        assert_eq!(restored.selected().collect::<Vec<_>>(), [7, 0, 1, 4, 5]);
    }

    #[test]
    fn themes_and_drag_order_survive_saving() {
        let mut o: Options =
            serde_json::from_str(r#"{"background":0,"mask":7,"accent":123,"label_colors":[null]}"#)
                .unwrap();
        assert_eq!(o.label_color(), 123);
        assert_eq!(o.theme, Some(Background::Black));
        o.theme = None;
        o.move_label(2, 0);
        o.mask &= !1;
        let saved: Options = serde_json::from_str(&serde_json::to_string(&o).unwrap()).unwrap();
        assert_eq!(saved, o);
        assert_eq!(saved.grid(12), vec![vec![2], vec![1]]);
        o.mask |= 1;
        o.move_label(2, 2);
        assert_eq!(o.selected().collect::<Vec<_>>(), [0, 1, 2]);
        o.order[0] = usize::MAX;
        assert_eq!(o.selected().collect::<Vec<_>>(), [0, 1, 2]);
    }

    #[test]
    fn layouts_fit_and_keep_all_metrics() {
        for rows in 0..=14 {
            for max_cols in 1..=12 {
                let opts = Options {
                    rows,
                    mask: 0xfff,
                    ..Default::default()
                };
                let grid = opts.grid(max_cols);
                assert!(grid.iter().all(|r| !r.is_empty() && r.len() <= max_cols));
                assert_eq!(
                    grid.into_iter().flatten().collect::<Vec<_>>(),
                    (0..12).collect::<Vec<_>>()
                );
            }
        }
    }
}
