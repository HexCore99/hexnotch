pub(crate) mod fonts;
mod frames;
mod games;
mod overlay;
mod positioning;
mod sensors;
pub(super) mod text;

use super::{display::Monitor, task_manager::sys};
pub use games::{GameRules, foreground_executable, is_executable};
use positioning::POSITION_RANGE;
pub use sensors::run_sensor_worker;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

// Call after dropping the meter so the SDK can close before Windows tears down its threads.
pub fn finish_capture() {
    #[cfg(frameview)]
    frames::frameview::finish_session();
}

pub const GROUPS: [&str; 4] = ["FPS", "CPU", "GPU", "RAM"];
pub const METRIC_GROUP: [usize; LABELS.len()] = [0, 0, 0, 0, 1, 2, 3, 2, 1, 2, 1, 2];

pub const LABELS: [&str; 12] = [
    "FPS", "AVG", "1% LOW", "FRAME", "CPU", "GPU", "RAM", "VRAM", "CPU", "GPU", "CPU", "GPU",
];

pub const METRIC_NAMES: [&str; 12] = [
    "FPS",
    "Average FPS",
    "1% low",
    "Frame time",
    "CPU usage",
    "GPU usage",
    "RAM usage",
    "VRAM usage",
    "CPU temperature",
    "GPU temperature",
    "CPU power",
    "GPU power",
];
pub fn metric_unit(index: usize) -> &'static str {
    match index {
        0..=2 => "FPS",
        3 => "ms",
        4 | 5 => "%",
        6 | 7 => "GiB",
        8 | 9 => "°C",
        10 | 11 => "W",
        _ => "",
    }
}

/// Bounded UTF-8 storage keeps the frequently sampled meter options Copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MetricLabel([u8; 96]);
impl Default for MetricLabel {
    fn default() -> Self {
        Self([0; 96])
    }
}
impl MetricLabel {
    pub fn new(text: &str) -> Result<Self, &'static str> {
        let text = text.trim();
        if text.chars().take(25).count() > 24 {
            return Err("Use a label of up to 24 characters.");
        }
        if text.chars().any(char::is_control) {
            return Err("Use a single-line label without control characters.");
        }
        let mut label = Self::default();
        label.0[..text.len()].copy_from_slice(text.as_bytes());
        Ok(label)
    }
    pub fn as_str(&self) -> &str {
        let end = self
            .0
            .iter()
            .position(|&byte| byte == 0)
            .unwrap_or(self.0.len());
        std::str::from_utf8(&self.0[..end]).unwrap_or_default()
    }
}
impl Serialize for MetricLabel {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}
fn labels_are_default(labels: &[MetricLabel; 12]) -> bool {
    labels.iter().all(|label| label.as_str().is_empty())
}
fn read_labels<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[MetricLabel; 12], D::Error> {
    let values = Vec::<serde_json::Value>::deserialize(deserializer)?;
    Ok(std::array::from_fn(|index| {
        values
            .get(index)
            .and_then(|value| value.as_str())
            .and_then(|text| MetricLabel::new(text).ok())
            .unwrap_or_default()
    }))
}

pub fn format_value(i: usize, value: Option<f64>) -> String {
    let Some(v) = value else { return "—".into() };
    match i {
        3 => format!("{v:.1}ms"),
        4 | 5 => format!("{v:.0}%"),
        6 | 7 => format!("{v:.1} GiB"),
        8 | 9 => format!("{v:.0} °C"),
        10 | 11 => format!("{v:.0} W"),
        _ => format!("{v:.0}"),
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub enabled: bool,
    pub on_notch: bool,
    pub games: bool,
    pub x: u32,
    pub y: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) precise_position: Option<[u32; 2]>,
    pub rows: usize,
    pub mask: u16,
    pub accent: Option<u32>,
    pub label_opacity: u32,
    #[serde(
        default,
        deserialize_with = "read_labels",
        skip_serializing_if = "labels_are_default"
    )]
    pub custom_labels: [MetricLabel; 12],
    pub font_family: fonts::FontFamily,
    pub font_size: u32,
    pub font_weight: u32,
    pub font_revision: u32,
    pub order: [usize; LABELS.len()],
    pub grouped: bool,
    pub group_rows: usize,
    pub vertical_groups: bool,
    pub group_order: [usize; GROUPS.len()],
}
impl Default for Options {
    fn default() -> Self {
        Self {
            enabled: false,
            on_notch: false,
            games: true,
            x: 2,
            y: 4,
            precise_position: None,
            rows: 2,
            mask: 0xf7,
            accent: None,
            label_opacity: 100,
            custom_labels: [MetricLabel::default(); 12],
            font_family: Default::default(),
            font_size: 16,
            font_weight: 600,
            font_revision: 0,
            order: std::array::from_fn(|i| i),
            grouped: false,
            group_rows: GROUPS.len(),
            vertical_groups: false,
            group_order: std::array::from_fn(|i| i),
        }
    }
}
impl Options {
    fn position(self) -> [u32; 2] {
        if let Some(position) = self.precise_position {
            return position.map(|axis| axis.min(POSITION_RANGE));
        }
        [self.x.min(100) * 100, self.y.min(100) * 100]
    }
    pub fn set_position(&mut self, position: [u32; 2]) {
        let position = position.map(|axis| axis.min(POSITION_RANGE));
        self.x = (position[0] + 50) / 100;
        self.y = (position[1] + 50) / 100;
        self.precise_position = Some(position);
    }
    pub fn set_position_axis(&mut self, axis: usize, percent: u32) {
        let mut position = self.position();
        position[axis] = percent.min(100) * 100;
        self.set_position(position);
    }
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
    pub fn label(&self, index: usize) -> &str {
        let custom = self.custom_labels[index].as_str();
        if custom.is_empty() {
            LABELS[index]
        } else {
            custom
        }
    }
    pub fn set_label(&mut self, index: usize, text: &str) -> Result<(), &'static str> {
        let label = MetricLabel::new(text)?;
        let slot = self
            .custom_labels
            .get_mut(index)
            .ok_or("Unknown reading.")?;
        *slot = if label.as_str() == LABELS[index] {
            MetricLabel::default()
        } else {
            label
        };
        Ok(())
    }
    pub fn text_size(self) -> u32 {
        self.font_size.clamp(10, 32)
    }
    pub fn text_weight(self) -> u32 {
        ((self.font_weight.clamp(100, 900) + 50) / 100) * 100
    }
    pub fn label_rgba(self) -> u32 {
        (self.label_color() << 8) | ((self.label_opacity.min(100) * 255 + 50) / 100)
    }
    pub fn label_color(self) -> u32 {
        self.accent.unwrap_or(0x69efca)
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

    fn metric_groups(self) -> Vec<Vec<usize>> {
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

        groups
    }

    pub fn layout(self, max_cols: usize) -> Vec<Vec<Option<usize>>> {
        if !self.grouped || !self.vertical_groups {
            return self
                .grid(max_cols)
                .into_iter()
                .map(|row| row.into_iter().map(Some).collect())
                .collect();
        }
        let groups = self.metric_groups();
        let mut rows = Vec::new();
        for columns in groups.chunks(max_cols.max(1)) {
            let height = columns.iter().map(Vec::len).max().unwrap_or(0);
            for row in 0..height {
                rows.push(
                    columns
                        .iter()
                        .map(|group| group.get(row).copied())
                        .collect(),
                );
            }
        }
        rows
    }

    fn grouped_grid(self, max_cols: usize) -> Vec<Vec<usize>> {
        let groups = self.metric_groups();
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tracking {
    Hidden,
    Probe,
    Visible,
}

fn tracking(games_only: bool, game: games::Match, fullscreen: bool) -> Tracking {
    match game {
        games::Match::Excluded => Tracking::Hidden,
        _ if !games_only => Tracking::Visible,
        games::Match::Game => Tracking::Visible,
        games::Match::Candidate if fullscreen => Tracking::Visible,
        games::Match::Candidate => Tracking::Probe,
        games::Match::Unknown => Tracking::Hidden,
    }
}

#[derive(Default)]
pub struct Meter {
    detector: Option<games::Detector>,
    overlay: Option<overlay::Overlay>,
    sensors: Option<sensors::Worker>,
    trace: Option<frames::Trace>,
    tracing: bool,
    confirmed_pid: Option<u32>,
    last_frame_target: Option<Instant>,
    values: [Option<f64>; 12],
}
impl Meter {
    pub fn take_position(&mut self) -> Option<[u32; 2]> {
        self.overlay.as_mut()?.take_position()
    }
    pub fn active(&self) -> bool {
        self.detector.is_some() || self.tracing || self.sensors.is_some() || self.overlay.is_some()
    }
    pub fn unavailable(&self) -> bool {
        self.tracing && self.trace.as_ref().is_none_or(frames::Trace::failed)
    }
    pub fn preview(&mut self, options: Options, m: &Monitor) {
        if let Some(view) = &mut self.overlay {
            view.draw(m, options, &self.values)
        }
    }
    #[cfg(test)]
    pub fn sync(&mut self, options: Options, monitor: Option<&Monitor>) {
        self.sync_with_rules(options, &GameRules::default(), monitor);
    }

    pub fn sync_with_rules(
        &mut self,
        options: Options,
        rules: &GameRules,
        monitor: Option<&Monitor>,
    ) -> Option<&[Option<f64>; LABELS.len()]> {
        let Some(m) = monitor.filter(|_| options.enabled) else {
            *self = Self::default();
            return None;
        };
        let (hwnd, pid) = games::foreground();
        let game = if options.games || !rules.excluded.is_empty() {
            self.detector
                .get_or_insert_default()
                .classify(pid, options.games, rules)
        } else {
            self.detector = None;
            games::Match::Unknown
        };
        let fullscreen = game == games::Match::Candidate && games::fullscreen(hwnd);
        let on_notch =
            self.sync_readings(options, m, pid, tracking(options.games, game, fullscreen));
        if options.games
            && let Some(view) = &self.overlay
        {
            view.keep_above_game(hwnd);
        }
        on_notch.then_some(&self.values)
    }

    #[cfg(test)]
    fn sync_target(&mut self, options: Options, m: &Monitor, pid: u32) {
        let game = if pid == 0 {
            games::Match::Unknown
        } else {
            games::Match::Game
        };
        self.sync_readings(options, m, pid, tracking(options.games, game, false));
    }

    // Return whether the notch should present this sample. Both destinations
    // share game detection, frame capture and the same sensor worker.
    fn sync_readings(
        &mut self,
        options: Options,
        m: &Monitor,
        pid: u32,
        tracking: Tracking,
    ) -> bool {
        let pid = if tracking == Tracking::Hidden { 0 } else { pid };
        // A pause or a loading screen should not retract an already confirmed
        // game. Never carry that confirmation across focus or mode changes.
        if !options.games || pid == 0 || self.confirmed_pid != Some(pid) {
            self.confirmed_pid = None;
        }
        let probe = tracking == Tracking::Probe && self.confirmed_pid.is_none();
        let frame_mask = if options.mask & 0xfff == 0 {
            1
        } else {
            options.mask & 15
        };
        if pid != 0 {
            self.last_frame_target = Some(Instant::now());
        }
        // Keep capture warm across brief focus changes without tracing the
        // desktop indefinitely in Games mode.
        let frames = probe
            || frame_mask != 0
                && (!options.games
                    || self
                        .last_frame_target
                        .is_some_and(|at| at.elapsed() < Duration::from_secs(4)));
        if self.tracing != frames {
            self.tracing = frames;
            self.trace = if frames { frames::Trace::start() } else { None };
        }
        let (rates, sustained) = self
            .trace
            .as_mut()
            .map(|t| t.sample(pid, frame_mask))
            .unwrap_or_default();
        self.values[..4].copy_from_slice(&rates);
        if probe && sustained {
            self.confirmed_pid = Some(pid);
        }
        if tracking == Tracking::Hidden || (probe && !sustained) {
            self.overlay = None;
            self.sensors = None;
            self.values[4..].fill(None);
            return false;
        }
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
        if options.on_notch {
            self.overlay = None;
            return true;
        }
        if self.overlay.is_none() {
            self.overlay = overlay::Overlay::new()
        }
        if let Some(view) = &mut self.overlay {
            view.draw(m, options, &self.values)
        }
        false
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabling_a_hidden_meter_releases_the_game_detector() {
        let mut meter = Meter {
            detector: Some(games::Detector::default()),
            ..Default::default()
        };
        assert!(meter.active());
        meter.sync(Options::default(), None);
        assert!(!meter.active());
        assert!(meter.detector.is_none());
    }

    #[test]
    fn notch_destination_is_opt_in_and_preserves_overlay_settings() {
        let mut options: Options =
            serde_json::from_str(r#"{"enabled":true,"x":70,"rows":3}"#).unwrap();
        assert!(!options.on_notch);
        options.on_notch = true;
        let restored: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(restored, options);
    }

    #[test]
    #[ignore = "samples local hardware on a Windows desktop"]
    fn notch_hardware_readings_use_one_worker_without_an_overlay() {
        let monitor = crate::windows::display::monitors()
            .into_iter()
            .find(|m| m.primary)
            .unwrap();
        let mut meter = Meter::default();
        let options = Options {
            enabled: true,
            on_notch: true,
            games: false,
            mask: (1 << 4) | (1 << 6),
            ..Default::default()
        };
        let rules = GameRules::default();
        let mut ready = false;
        for _ in 0..16 {
            let sample = meter
                .sync_with_rules(options, &rules, Some(&monitor))
                .unwrap();
            ready = sample[4].is_some() && sample[6].is_some();
            assert!(meter.overlay.is_none() && !meter.tracing);
            if ready {
                break;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        assert!(ready);
        assert!(!meter.sync_readings(options, &monitor, 0, Tracking::Hidden));
        assert!(meter.sensors.is_none() && meter.overlay.is_none());
        assert!(
            meter
                .sync_with_rules(Options::default(), &rules, Some(&monitor))
                .is_none()
        );
        assert!(!meter.active());
    }

    #[test]
    fn games_mode_tracks_candidates_without_requiring_fullscreen_and_frames_together() {
        use games::Match::*;
        for fullscreen in [false, true] {
            assert_eq!(tracking(true, Game, fullscreen), Tracking::Visible);
            assert_eq!(tracking(true, Unknown, fullscreen), Tracking::Hidden);
            assert_eq!(tracking(false, Unknown, fullscreen), Tracking::Visible);
            assert_eq!(tracking(true, Excluded, fullscreen), Tracking::Hidden);
            assert_eq!(tracking(false, Excluded, fullscreen), Tracking::Hidden);
        }
        assert_eq!(tracking(true, Candidate, true), Tracking::Visible);
        assert_eq!(tracking(true, Candidate, false), Tracking::Probe);
    }

    #[test]
    fn custom_metric_names_are_independent_and_never_change_units() {
        let mut options = Options::default();
        options.set_label(4, "Processor load").unwrap();
        options.set_label(8, "CPU temperature (socket)").unwrap();
        options.set_label(10, "Package power").unwrap();
        options.set_label(6, "System memory").unwrap();
        options.set_label(7, "Video memory").unwrap();
        options.move_label(8, 0);
        assert_eq!(
            options.label(options.ordered()[0]),
            "CPU temperature (socket)"
        );
        assert_eq!(metric_unit(options.ordered()[0]), "°C");
        let restored: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(restored, options);
        assert_eq!(restored.label(4), "Processor load");
        assert_eq!(restored.label(8), "CPU temperature (socket)");
        assert_eq!(restored.label(9), "GPU");
        assert_eq!(format_value(8, Some(64.)), "64 °C");
        assert_eq!(format_value(10, Some(54.)), "54 W");
        assert_eq!(format_value(6, Some(18.9)), "18.9 GiB");
        assert_eq!(format_value(7, Some(2.)), "2.0 GiB");
        assert_eq!(format_value(4, Some(16.)), "16%");
        assert_eq!(format_value(3, Some(6.9)), "6.9ms");
        assert_eq!(format_value(6, None), "—");
        assert_eq!(metric_unit(8), "°C");
        assert_eq!(metric_unit(10), "W");
        assert_eq!(metric_unit(6), "GiB");
        options.set_label(8, " ").unwrap();
        assert_eq!(options.label(8), LABELS[8]);
    }

    #[test]
    fn old_and_malformed_names_keep_defaults_and_other_preferences() {
        let old: Options = serde_json::from_str(r#"{"font_size":22}"#).unwrap();
        for (index, label) in LABELS.iter().enumerate() {
            assert_eq!(old.label(index), *label);
        }
        let mut options = old;
        assert!(options.set_label(0, &"x".repeat(25)).is_err());
        assert!(options.set_label(0, "line\nbreak").is_err());
        options.set_label(0, "幀率 — FPS").unwrap();
        let restored: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(restored.label(0), "幀率 — FPS");
        let short: Options =
            serde_json::from_str(r#"{"font_size":22,"custom_labels":["Frame rate",false]}"#)
                .unwrap();
        assert_eq!(short.font_size, 22);
        assert_eq!(short.label(0), "Frame rate");
        assert_eq!(short.label(1), LABELS[1]);
        assert_eq!(short.label(11), LABELS[11]);
    }

    #[test]
    fn typography_defaults_and_custom_choices_round_trip() {
        let defaults: Options = serde_json::from_str("{}").unwrap();
        assert_eq!(defaults.font_family.name(), "Segoe UI");
        assert_eq!(defaults.text_size(), 16);
        assert_eq!(defaults.text_weight(), 600);
        let mut options = defaults;
        options.font_family = fonts::FontFamily::new("Consolas").unwrap();
        options.font_size = 24;
        options.font_weight = 400;
        let restored: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(restored, options);
        options.font_size = u32::MAX;
        options.font_weight = u32::MAX;
        assert_eq!(options.text_size(), 32);
        assert_eq!(options.text_weight(), 900);
        options.font_size = 0;
        options.font_weight = 0;
        assert_eq!(options.text_size(), 10);
        assert_eq!(options.text_weight(), 100);
    }

    #[test]
    #[ignore = "shows the overlay on an interactive Windows desktop"]
    fn live_tracking_modes_control_overlay_visibility() {
        let monitor = crate::windows::display::monitors()
            .into_iter()
            .find(|m| m.primary)
            .unwrap();
        let mut meter = Meter::default();
        let mut options = Options {
            enabled: true,
            games: true,
            mask: 1 << 6,
            x: 0,
            y: 0,
            ..Default::default()
        };
        meter.sync_target(options, &monitor, 0);
        assert!(meter.overlay.is_none());
        assert!(meter.sensors.is_none());

        meter.sync_target(options, &monitor, 42);
        meter.overlay.as_ref().unwrap().verify_position(0, 0);

        meter.sync_target(options, &monitor, 0);
        meter.preview(options, &monitor);
        assert!(meter.overlay.is_none());
        assert!(meter.sensors.is_none());

        options.games = false;
        meter.sync_target(options, &monitor, 0);
        meter.overlay.as_ref().unwrap().verify_position(0, 0);

        options.games = true;
        meter.sync_target(options, &monitor, 0);
        assert!(meter.overlay.is_none());
    }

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
    fn vertical_layout_preserves_group_columns_and_reading_order() {
        let mut options = Options {
            grouped: true,
            vertical_groups: true,
            mask: (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5) | (1 << 7) | (1 << 9),
            ..Default::default()
        };
        options.move_group(2, 0);
        options.move_label(9, 0);
        assert_eq!(
            options.layout(4),
            [
                vec![Some(9), Some(0), Some(4)],
                vec![Some(5), Some(1), None],
                vec![Some(7), None, None],
            ]
        );
        assert_eq!(
            options.layout(2),
            [
                vec![Some(9), Some(0)],
                vec![Some(5), Some(1)],
                vec![Some(7), None],
                vec![Some(4)],
            ]
        );
        assert_eq!(format_value(9, Some(54.)), "54 °C");
        assert_eq!(format_value(11, Some(31.)), "31 W");
    }

    #[test]
    fn dragged_position_survives_save_and_single_axis_edit() {
        let mut options: Options = serde_json::from_str(r#"{"x":42,"y":7}"#).unwrap();
        assert_eq!(options.position(), [4200, 700]);
        options.set_position([4217, 718]);
        let mut saved: Options =
            serde_json::from_str(&serde_json::to_string(&options).unwrap()).unwrap();
        assert_eq!(saved.position(), [4217, 718]);
        saved.set_position_axis(0, 19);
        assert_eq!(saved.position(), [1900, 718]);
    }

    #[test]
    fn legacy_themes_are_ignored_and_drag_order_survives_saving() {
        let mut o: Options = serde_json::from_str(
            r#"{"background":0,"theme":"Black","mask":7,"accent":123,"label_colors":[null]}"#,
        )
        .unwrap();
        assert_eq!(o.label_color(), 123);
        o.move_label(2, 0);
        o.mask &= !1;
        let json = serde_json::to_string(&o).unwrap();
        assert!(!json.contains("theme") && !json.contains("background"));
        let saved: Options = serde_json::from_str(&json).unwrap();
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
