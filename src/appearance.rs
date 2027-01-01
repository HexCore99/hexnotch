use std::{
    env, fs, io,
    path::{Path, PathBuf},
    process,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::prayer::{DHAKA_ID, PrayerCalculation, ReminderSettings};

pub const MIN_IDLE_COLLAPSE_DELAY_SECS: u32 = 5;
pub const MAX_IDLE_COLLAPSE_DELAY_SECS: u32 = 300;
pub const MIN_ANIMATION_MS: u32 = 100;
pub const MAX_ANIMATION_MS: u32 = 1500;
pub const MIN_CLIPBOARD_ITEMS: u32 = 5;
pub const MAX_CLIPBOARD_ITEMS: u32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct ClipboardSettings {
    pub persistent: bool,
    pub history_limit: u32,
}

impl Default for ClipboardSettings {
    fn default() -> Self {
        Self {
            persistent: true,
            history_limit: MAX_CLIPBOARD_ITEMS,
        }
    }
}

impl ClipboardSettings {
    pub fn limit(self) -> u32 {
        self.history_limit
            .clamp(MIN_CLIPBOARD_ITEMS, MAX_CLIPBOARD_ITEMS)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MotionStyle {
    Classic,
    #[default]
    SoftSpring,
}

fn classic_style() -> MotionStyle {
    MotionStyle::Classic
}
fn legacy_animation() -> AnimationSettings {
    AnimationSettings {
        style: MotionStyle::Classic,
        ..Default::default()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct AnimationSettings {
    #[serde(default = "classic_style")]
    pub style: MotionStyle,
    pub hover_ms: u32,
    pub leave_ms: u32,
    pub popup_ms: u32,
    expand_ms: u32,
    shrink_ms: u32,
}

impl Default for AnimationSettings {
    fn default() -> Self {
        Self {
            style: MotionStyle::SoftSpring,
            hover_ms: 250,
            leave_ms: 1000,
            popup_ms: 2650,
            expand_ms: 800,
            shrink_ms: 750,
        }
    }
}

impl AnimationSettings {
    pub fn popup_time(self) -> std::time::Duration {
        std::time::Duration::from_millis(self.popup_ms.clamp(250, 8000).into())
    }

    pub fn notch_duration_ms(self, expanding: bool) -> u32 {
        match self.style {
            MotionStyle::Classic => self.duration_ms(expanding),
            MotionStyle::SoftSpring if expanding => 350,
            MotionStyle::SoftSpring => 260,
        }
    }

    pub fn duration_ms(self, expanding: bool) -> u32 {
        let duration = if expanding {
            self.expand_ms
        } else {
            self.shrink_ms
        };
        duration.clamp(MIN_ANIMATION_MS, MAX_ANIMATION_MS)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AmbientStyle {
    #[default]
    Ribbon,
    Glint,
    Fan,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Background {
    #[default]
    Black,
    Charcoal,
    Wallpaper,
    Glass,
    Light,
    Cream,
    Ocean,
    Forest,
    Sunset,
    Rose,
    Violet,
}

impl Background {
    pub const THEMES: [(Self, &'static str); 11] = [
        (Self::Wallpaper, "Wallpaper"),
        (Self::Glass, "Glass"),
        (Self::Black, "Black"),
        (Self::Charcoal, "Graphite"),
        (Self::Light, "Light"),
        (Self::Cream, "Cream"),
        (Self::Ocean, "Ocean"),
        (Self::Forest, "Forest"),
        (Self::Sunset, "Sunset"),
        (Self::Rose, "Rose"),
        (Self::Violet, "Violet"),
    ];
    pub fn is_light(self) -> bool {
        matches!(self, Self::Light | Self::Cream)
    }

    pub fn ink(self) -> u32 {
        if self.is_light() { 0x181922 } else { 0xffffff }
    }
    pub fn muted(self) -> u32 {
        if self.is_light() { 0x505260 } else { 0xb0b0b6 }
    }
    pub fn accent(self) -> u32 {
        match self {
            Self::Wallpaper => crate::windows::wallpaper::palette().1,
            Self::Glass | Self::Charcoal => 0x2ce0eb,
            Self::Black => 0x7568ff,
            Self::Light => 0x5146ce,
            Self::Cream => 0x845811,
            Self::Ocean => 0x63cfff,
            Self::Forest => 0x82e5a1,
            Self::Sunset => 0xffa569,
            Self::Rose => 0xff94c7,
            Self::Violet => 0xbca3ff,
        }
    }

    pub fn color(self) -> u32 {
        match self {
            Self::Black => 0x000000,
            Self::Charcoal => 0x29292e,
            Self::Wallpaper => crate::windows::wallpaper::palette().0,
            Self::Glass => 0x26272b,
            Self::Light => 0xe5e6ee,
            Self::Cream => 0xf3eddf,
            Self::Ocean => 0x142d40,
            Self::Forest => 0x162f25,
            Self::Sunset => 0x502d24,
            Self::Rose => 0x422637,
            Self::Violet => 0x322a47,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Corners {
    #[default]
    Rounded,
    Square,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertSound {
    Notification,
    Prayer,
    Pomodoro,
    Timer,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct NotificationSounds {
    notification: SoundSetting,
    prayer: SoundSetting,
    pomodoro: SoundSetting,
    timer: SoundSetting,
}

impl NotificationSounds {
    pub fn get(&self, sound: AlertSound) -> &SoundSetting {
        match sound {
            AlertSound::Notification => &self.notification,
            AlertSound::Prayer => &self.prayer,
            AlertSound::Pomodoro => &self.pomodoro,
            AlertSound::Timer => &self.timer,
        }
    }

    pub fn get_mut(&mut self, sound: AlertSound) -> &mut SoundSetting {
        match sound {
            AlertSound::Notification => &mut self.notification,
            AlertSound::Prayer => &mut self.prayer,
            AlertSound::Pomodoro => &mut self.pomodoro,
            AlertSound::Timer => &mut self.timer,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct SoundSetting {
    pub enabled: bool,
    pub custom_file: Option<PathBuf>,
}

impl Default for SoundSetting {
    fn default() -> Self {
        Self {
            enabled: true,
            custom_file: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
#[derive(PartialOrd, Ord)]
pub enum NotchPage {
    Music,
    PrayerTimes,
    Pomodoro,
    FileShelf,
    Clipboard,
    ScreenTime,
    TaskManager,
    Search,
    Controls,
    Tasks,
    Timer,
    Notes,
    Gifs,
}

impl NotchPage {
    pub const fn minimum_height(self) -> u32 {
        match self {
            Self::ScreenTime => 225,
            Self::Tasks | Self::Notes | Self::Gifs => 340,
            Self::Timer => 300,
            Self::Pomodoro => 261,
            _ => 211,
        }
    }

    pub const DEFAULT_ORDER: [Self; 13] = [
        Self::Music,
        Self::Search,
        Self::Clipboard,
        Self::FileShelf,
        Self::ScreenTime,
        Self::TaskManager,
        Self::Pomodoro,
        Self::PrayerTimes,
        Self::Controls,
        Self::Tasks,
        Self::Timer,
        Self::Notes,
        Self::Gifs,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Music => "Music",
            Self::PrayerTimes => "Prayer Times",
            Self::Pomodoro => "Pomodoro",
            Self::FileShelf => "Shelf",
            Self::Clipboard => "Clipboard",
            Self::ScreenTime => "Screen Time",
            Self::TaskManager => "Task Manager",
            Self::Search => "Search",
            Self::Controls => "Control Panel",
            Self::Tasks => "Tasks",
            Self::Timer => "Timer",
            Self::Notes => "Notes",
            Self::Gifs => "GIFs",
        }
    }
}

fn legacy_page_order() -> [NotchPage; 13] {
    use NotchPage::*;
    [
        Music,
        PrayerTimes,
        Pomodoro,
        FileShelf,
        Clipboard,
        ScreenTime,
        TaskManager,
        Search,
        Controls,
        Tasks,
        Timer,
        Notes,
        Gifs,
    ]
}

fn deserialize_page_order<'de, D>(deserializer: D) -> Result<[NotchPage; 13], D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    let order = serde_json::from_value::<Vec<NotchPage>>(value)
        .ok()
        .and_then(|mut order| {
            if order.len() == 3
                && !order.contains(&NotchPage::FileShelf)
                && !order.contains(&NotchPage::Clipboard)
            {
                order.push(NotchPage::FileShelf);
            }
            if order.len() == 4 && !order.contains(&NotchPage::Clipboard) {
                order.push(NotchPage::Clipboard);
            }
            if order.len() == 5 && !order.contains(&NotchPage::ScreenTime) {
                order.push(NotchPage::ScreenTime);
            }
            if order.len() == 6 && !order.contains(&NotchPage::TaskManager) {
                order.push(NotchPage::TaskManager);
            }
            if order.len() == 7 && !order.contains(&NotchPage::Search) {
                order.push(NotchPage::Search);
            }
            if order.len() == 8 {
                order.push(NotchPage::Controls);
            }
            if order.len() == 9 {
                order.push(NotchPage::Tasks);
            }
            if order.len() == 10 && !order.contains(&NotchPage::Timer) {
                order.push(NotchPage::Timer);
            }
            if order.len() == 11 && !order.contains(&NotchPage::Notes) {
                order.push(NotchPage::Notes);
            }
            if order.len() == 12 {
                order.push(NotchPage::Gifs);
            }
            <[NotchPage; 13]>::try_from(order).ok()
        })
        .filter(|order| {
            NotchPage::DEFAULT_ORDER
                .iter()
                .all(|page| order.contains(page))
        });
    Ok(order.unwrap_or(NotchPage::DEFAULT_ORDER))
}

fn deserialize_hidden_pages<'de, D>(deserializer: D) -> Result<Vec<NotchPage>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Layout {
    pub floating: bool,
    pub closed_width: u32,
    pub closed_height: u32,
    pub open_width: u32,
    pub open_height: u32,
    pub closed_corners: u32,
    pub open_corners: u32,
}
impl Default for Layout {
    fn default() -> Self {
        Self {
            floating: false,
            closed_width: 160,
            closed_height: 30,
            open_width: 505,
            open_height: crate::notch_geometry::STANDARD_HEIGHT,
            closed_corners: 8,
            open_corners: 9,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct Popups {
    pub volume: bool,
    pub microphone: bool,
    pub caps_lock: bool,
    pub brightness: bool,
    pub bluetooth: bool,
    pub notifications: bool,
}
impl Default for Popups {
    fn default() -> Self {
        Self {
            volume: true,
            microphone: true,
            caps_lock: true,
            brightness: true,
            bluetooth: true,
            notifications: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicLayout {
    Classic,
    #[default]
    #[serde(other)]
    Panorama,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitcherLayout {
    AllWindows,
    #[default]
    #[serde(other)]
    Carousel,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct SwitcherSettings {
    pub layout: SwitcherLayout,
    pub remember_order: bool,
    pub focus_single_match: bool,
}

impl Default for SwitcherSettings {
    fn default() -> Self {
        Self {
            layout: SwitcherLayout::Carousel,
            remember_order: true,
            focus_single_match: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub meter: crate::windows::meter::Options,
    pub meter_font_file: Option<PathBuf>,
    pub meter_games: crate::windows::meter::GameRules,
    pub page_heights: std::collections::BTreeMap<NotchPage, u32>,
    pub popups: Popups,
    pub layout: Layout,
    pub background: Background,
    pub minimal_color: Option<u32>,
    pub minimal_opacity: u32,
    pub ambient: AmbientStyle,
    pub corners: Corners,
    #[serde(default = "legacy_animation")]
    pub animation: AnimationSettings,
    pub music_layout: MusicLayout,
    pub clipboard: ClipboardSettings,
    pub notification_sounds: NotificationSounds,
    pub top_gap: u32,
    pub notch_edge: crate::notch_geometry::Edge,
    /// Position in thousandths of the travel along the selected edge.
    pub notch_position: u32,
    #[serde(default)]
    pub brightness_display: Option<String>,
    pub monitor: Option<String>,
    pub open_on_startup: bool,
    pub run_as_administrator: bool,
    pub alt_tab: bool,
    pub switcher: SwitcherSettings,
    pub error_reporting: bool,
    pub auto_minimal: bool,
    pub always_minimal: bool,
    pub sync_visualizer: bool,
    #[serde(deserialize_with = "crate::windows::hotkeys::read_bindings")]
    pub shortcuts: crate::windows::hotkeys::Bindings,
    pub recent_apps: Vec<PathBuf>,
    pub flyout_search: bool,
    pub flyout_search_animation: bool,
    pub search_clear_on_close: bool,
    pub page_dock_at_top: bool,
    pub search_favorites: Vec<PathBuf>,
    pub search_locations: Vec<PathBuf>,
    #[serde(
        default = "legacy_page_order",
        deserialize_with = "deserialize_page_order"
    )]
    pub page_order: [NotchPage; 13],
    #[serde(default, deserialize_with = "deserialize_hidden_pages")]
    hidden_pages: Vec<NotchPage>,
    pub idle_collapse_delay_secs: u32,
    pub prayer_city_id: u32,
    #[serde(deserialize_with = "PrayerCalculation::deserialize_lenient")]
    pub prayer_calculation: PrayerCalculation,
    pub prayer_reminders: ReminderSettings,
    pub pomodoro_session_names: Vec<String>,
    pub pomodoro_repeat_sound: bool,
    pub timer_presets: Vec<u64>,
    pub timer_repeat_sound: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            meter: Default::default(),
            meter_font_file: None,
            meter_games: Default::default(),
            background: Background::Black,
            minimal_color: None,
            minimal_opacity: 100,
            ambient: AmbientStyle::Ribbon,
            popups: Popups::default(),
            layout: Layout::default(),
            corners: Corners::Rounded,
            animation: AnimationSettings::default(),
            music_layout: MusicLayout::Panorama,
            clipboard: ClipboardSettings::default(),
            notification_sounds: NotificationSounds::default(),
            top_gap: 1,
            notch_edge: Default::default(),
            notch_position: CENTERED_NOTCH,
            page_heights: Default::default(),
            brightness_display: None,
            monitor: Some(crate::windows::display::FOLLOW_MOUSE.to_owned()),
            open_on_startup: true,
            run_as_administrator: false,
            alt_tab: false,
            switcher: SwitcherSettings::default(),
            error_reporting: false,
            auto_minimal: false,
            always_minimal: false,
            sync_visualizer: false,
            shortcuts: crate::windows::hotkeys::default_bindings(),
            recent_apps: Vec::new(),
            flyout_search: true,
            flyout_search_animation: true,
            search_clear_on_close: false,
            page_dock_at_top: true,
            search_favorites: Vec::new(),
            search_locations: crate::windows::search::defaults(),
            page_order: NotchPage::DEFAULT_ORDER,
            hidden_pages: vec![NotchPage::PrayerTimes, NotchPage::Pomodoro],
            idle_collapse_delay_secs: 5,
            prayer_city_id: DHAKA_ID,
            prayer_calculation: PrayerCalculation::default(),
            prayer_reminders: ReminderSettings {
                before: true,
                at_start: true,
            },
            pomodoro_session_names: Vec::new(),
            pomodoro_repeat_sound: true,
            timer_presets: Vec::new(),
            timer_repeat_sound: true,
        }
    }
}

/// `notch_position` for a notch centered on its display.
pub const CENTERED_NOTCH: u32 = 500;
pub const MAX_NOTCH_POSITION: u32 = 1000;

impl AppearanceSettings {
    pub fn follows_mouse(&self) -> bool {
        self.monitor.as_deref() == Some(crate::windows::display::FOLLOW_MOUSE)
    }

    pub fn gap(&self) -> u32 {
        if self.layout.floating {
            self.top_gap
        } else {
            0
        }
    }

    /// The notch's position along the edge, from left to right or top to bottom.
    pub fn position(&self) -> f32 {
        self.notch_position.min(MAX_NOTCH_POSITION) as f32 / MAX_NOTCH_POSITION as f32
    }

    /// The existing dock preference selects the attached or opposite edge.
    pub fn dock_edge(&self) -> crate::notch_geometry::Edge {
        use crate::notch_geometry::Edge::*;
        match (self.notch_edge, self.page_dock_at_top) {
            (edge, true) => edge,
            (Top, false) => Bottom,
            (Bottom, false) => Top,
            (Left, false) => Right,
            (Right, false) => Left,
        }
    }

    /// The resting notch's length including attached shoulders, which sets how
    /// far it can move along the selected edge.
    pub fn resting_span(&self) -> f32 {
        let shoulders = if self.layout.floating { 0. } else { 24. };
        self.layout.closed_width as f32 + shoulders
    }

    pub fn page_height(&self, page: NotchPage) -> u32 {
        self.page_heights
            .get(&page)
            .copied()
            .unwrap_or(match page {
                NotchPage::Tasks | NotchPage::Notes | NotchPage::Gifs => {
                    crate::notch_geometry::MAX_OPEN_HEIGHT
                }
                NotchPage::Timer => self.layout.open_height.max(340),
                _ => self.layout.open_height,
            })
            .clamp(
                page.minimum_height(),
                crate::notch_geometry::MAX_OPEN_HEIGHT,
            )
    }

    pub fn page_visible(&self, page: NotchPage) -> bool {
        !self.hidden_pages.contains(&page)
    }

    pub fn visible_pages(&self) -> impl Iterator<Item = NotchPage> + '_ {
        self.page_order
            .into_iter()
            .filter(|page| self.page_visible(*page))
    }

    pub fn toggle_page_visibility(&mut self, page: NotchPage) {
        if self.page_visible(page) {
            self.hidden_pages.push(page);
        } else {
            self.hidden_pages.retain(|hidden| *hidden != page);
        }
    }

    pub fn idle_collapse_seconds(&self) -> u32 {
        self.idle_collapse_delay_secs
            .clamp(MIN_IDLE_COLLAPSE_DELAY_SECS, MAX_IDLE_COLLAPSE_DELAY_SECS)
    }

    pub fn load() -> Self {
        settings_directory()
            .as_deref()
            .map(Self::load_from)
            .unwrap_or_default()
    }

    pub fn save(&self) -> io::Result<()> {
        let directory =
            settings_directory().ok_or_else(|| io::Error::other("LOCALAPPDATA is unavailable"))?;
        self.save_to(&directory)
    }

    fn load_from(directory: &Path) -> Self {
        let Ok(bytes) = fs::read(directory.join("settings.json")) else {
            return Self::default();
        };
        let Ok(mut data) = serde_json::from_slice::<Value>(&bytes) else {
            return Self::default();
        };
        if let Some(settings) = data.as_object_mut()
            && !settings.contains_key("pomodoro_session_names")
            && let Some(Value::Array(mut names)) = settings.remove("pomodoro_labels")
        {
            // The old list started with a built-in name, even before the user added one.
            if names.first().and_then(Value::as_str) == Some("Study (DSA)") {
                names.remove(0);
            }
            settings.insert("pomodoro_session_names".to_owned(), Value::Array(names));
        }
        let legacy = data.get("layout").is_none();
        let legacy_floating = data
            .get("top_gap")
            .and_then(Value::as_u64)
            .is_some_and(|gap| gap > 0);
        let previous_default = data.get("page_heights").is_none()
            && data.pointer("/layout/open_height").and_then(Value::as_u64) == Some(211);
        let mut settings: Self = serde_json::from_value(data).unwrap_or_default();
        if legacy {
            settings.layout.floating = legacy_floating;
            if settings.corners == Corners::Square {
                settings.layout.closed_corners = 0;
                settings.layout.open_corners = 0;
            }
        }
        settings.minimal_color = settings.minimal_color.filter(|color| *color <= 0xffffff);
        settings.minimal_opacity = settings.minimal_opacity.min(100);
        settings.notch_position = settings.notch_position.min(MAX_NOTCH_POSITION);
        settings.meter.label_opacity = settings.meter.label_opacity.min(100);
        let l = &mut settings.layout;
        if previous_default {
            l.open_height = crate::notch_geometry::STANDARD_HEIGHT;
        }
        l.closed_width = l.closed_width.clamp(150, 320);
        l.closed_height = l.closed_height.clamp(30, 54);
        l.open_width = l
            .open_width
            .clamp(480, crate::notch_geometry::MAX_OPEN_WIDTH);
        l.open_height = l.open_height.clamp(
            crate::notch_geometry::EXPANDED_SIZE.1 as u32,
            crate::notch_geometry::MAX_OPEN_HEIGHT,
        );
        l.closed_corners = l.closed_corners.min(28);
        l.open_corners = l.open_corners.min(48);
        // Migrate old individual file selections without losing offline drives.
        settings.search_locations.retain(|path| !path.is_file());
        settings
    }

    fn save_to(&self, directory: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::create_dir_all(directory)?;
        let temp = directory.join(format!("settings.{}.tmp", process::id()));
        let result = fs::write(&temp, bytes)
            .and_then(|()| fs::rename(&temp, directory.join("settings.json")));
        if result.is_err() {
            let _ = fs::remove_file(&temp);
        }
        result
    }
}

pub(crate) fn settings_directory() -> Option<PathBuf> {
    // Keep the WiNotch directory so upgrades and rollbacks see the same data.
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|path| path.join("wi-notch"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_opacity_defaults_to_opaque_and_round_trips_independently() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("settings.json"),
            r#"{"minimal_color":2653430,"meter":{"accent":6942666}}"#,
        )?;
        let mut settings = AppearanceSettings::load_from(dir.path());
        assert_eq!(settings.minimal_opacity, 100);
        assert_eq!(settings.meter.label_opacity, 100);
        settings.minimal_opacity = 25;
        settings.meter.label_opacity = 60;
        settings.save_to(dir.path())?;
        assert_eq!(AppearanceSettings::load_from(dir.path()), settings);
        settings.minimal_opacity = 999;
        settings.meter.label_opacity = 999;
        settings.save_to(dir.path())?;
        let restored = AppearanceSettings::load_from(dir.path());
        assert_eq!(restored.minimal_opacity, 100);
        assert_eq!(restored.meter.label_opacity, 100);
        assert_eq!(restored.minimal_color, settings.minimal_color);
        Ok(())
    }

    #[test]
    fn search_clear_on_close_is_opt_in_and_survives_restart() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut settings = AppearanceSettings::load_from(dir.path());
        assert!(!settings.search_clear_on_close);
        for enabled in [true, false] {
            settings.search_clear_on_close = enabled;
            settings.save_to(dir.path())?;
            assert_eq!(
                AppearanceSettings::load_from(dir.path()).search_clear_on_close,
                enabled
            );
        }
        Ok(())
    }

    #[test]
    fn error_reporting_requires_opt_in_and_persists_both_choices() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let mut settings = AppearanceSettings::load_from(dir.path());
        assert!(!settings.error_reporting);
        for enabled in [true, false] {
            settings.error_reporting = enabled;
            settings.save_to(dir.path())?;
            assert_eq!(
                AppearanceSettings::load_from(dir.path()).error_reporting,
                enabled
            );
        }
        Ok(())
    }

    #[test]
    fn old_styles_preserve_position_and_square_corners() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("settings.json"),
            r#"{"top_gap":8,"corners":"square"}"#,
        )?;
        let mut s = AppearanceSettings::load_from(dir.path());
        assert_eq!(s.gap(), 8);
        assert_eq!((s.layout.closed_corners, s.layout.open_corners), (0, 0));
        s.layout.floating = false;
        s.save_to(dir.path())?;
        let saved = AppearanceSettings::load_from(dir.path());
        assert_eq!(saved.gap(), 0);
        assert_eq!(saved.top_gap, 8);
        Ok(())
    }

    #[test]
    fn edge_migration_and_dock_direction() -> io::Result<()> {
        use crate::notch_geometry::Edge::*;
        let dir = tempfile::tempdir()?;
        for json in [
            r#"{"notch_position":100}"#,
            r#"{"notch_edge":"unknown","notch_position":100}"#,
        ] {
            fs::write(dir.path().join("settings.json"), json)?;
            let settings = AppearanceSettings::load_from(dir.path());
            assert_eq!(settings.notch_edge, Top);
            assert_eq!(settings.notch_position, 100);
        }
        for (edge, opposite) in [(Top, Bottom), (Bottom, Top), (Left, Right), (Right, Left)] {
            let mut settings = AppearanceSettings {
                notch_edge: edge,
                ..Default::default()
            };
            settings.save_to(dir.path())?;
            assert_eq!(AppearanceSettings::load_from(dir.path()).dock_edge(), edge);
            settings.page_dock_at_top = false;
            assert_eq!(settings.dock_edge(), opposite);
        }
        Ok(())
    }

    #[test]
    fn notch_position_defaults_to_center_clamps_and_survives_restart() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(dir.path().join("settings.json"), r#"{"top_gap":0}"#)?;
        let mut s = AppearanceSettings::load_from(dir.path());
        assert_eq!(s.notch_position, CENTERED_NOTCH);
        assert_eq!(s.position(), 0.5);
        s.notch_position = 125;
        s.save_to(dir.path())?;
        assert_eq!(
            AppearanceSettings::load_from(dir.path()).notch_position,
            125
        );
        fs::write(
            dir.path().join("settings.json"),
            r#"{"notch_position":4000}"#,
        )?;
        let s = AppearanceSettings::load_from(dir.path());
        assert_eq!((s.notch_position, s.position()), (MAX_NOTCH_POSITION, 1.0));
        Ok(())
    }

    #[test]
    fn page_height_defaults_and_overrides_survive_reordering() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        fs::write(
            dir.path().join("settings.json"),
            r#"{"layout":{"open_height":211}}"#,
        )?;
        let mut s = AppearanceSettings::load_from(dir.path());
        for page in s.page_order {
            assert_eq!(
                s.page_height(page),
                match page {
                    NotchPage::Tasks | NotchPage::Notes | NotchPage::Gifs => 420,
                    NotchPage::Timer => 340,
                    _ => 264,
                }
            );
        }
        s.page_heights.insert(NotchPage::Clipboard, 350);
        s.page_order.rotate_left(2);
        s.save_to(dir.path())?;
        let saved = AppearanceSettings::load_from(dir.path());
        assert_eq!(saved.page_height(NotchPage::Clipboard), 350);
        assert_eq!(saved.page_height(NotchPage::Music), 264);
        Ok(())
    }

    #[test]
    fn music_layout_defaults_to_panorama_and_saves_classic() {
        for json in [r#"{}"#, r#"{"music_layout":"unknown"}"#] {
            let mut settings: AppearanceSettings = serde_json::from_str(json).unwrap();
            assert_eq!(settings.music_layout, MusicLayout::Panorama);
            settings.music_layout = MusicLayout::Classic;
            let saved = serde_json::to_string(&settings).unwrap();
            assert_eq!(
                serde_json::from_str::<AppearanceSettings>(&saved)
                    .unwrap()
                    .music_layout,
                MusicLayout::Classic
            );
        }
    }

    #[test]
    fn old_timing_preferences_gain_popup_and_hover_defaults() {
        let old: AppearanceSettings =
            serde_json::from_str(r#"{"animation":{"expand_ms":425,"shrink_ms":500}}"#).unwrap();
        assert_eq!(old.animation.expand_ms, 425);
        assert_eq!(old.animation.notch_duration_ms(true), 425);
        assert_eq!(old.animation.style, MotionStyle::Classic);
        let fresh = AppearanceSettings::default();
        assert_eq!(fresh.animation.notch_duration_ms(true), 350);
        assert_eq!(fresh.animation.notch_duration_ms(false), 260);
        let saved = serde_json::to_string(&fresh).unwrap();
        assert_eq!(
            serde_json::from_str::<AppearanceSettings>(&saved)
                .unwrap()
                .animation
                .style,
            MotionStyle::SoftSpring
        );
        assert_eq!(old.animation.leave_ms, 1000);
        assert_eq!(old.animation.hover_ms, 250);
        assert_eq!(old.animation.popup_time().as_millis(), 2650);
        assert_eq!(old.popups, Popups::default());
    }

    #[test]
    fn themes_and_custom_dimensions_round_trip() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        for (background, _) in Background::THEMES {
            let s = AppearanceSettings {
                background,
                top_gap: 8,
                layout: Layout {
                    floating: true,
                    closed_width: 254,
                    closed_height: 41,
                    open_width: 660,
                    open_height: 270,
                    closed_corners: 17,
                    open_corners: 28,
                },
                ..Default::default()
            };
            s.save_to(dir.path())?;
            assert_eq!(AppearanceSettings::load_from(dir.path()), s);
        }
        Ok(())
    }

    #[test]
    fn ambient_preferences_survive_restart() {
        let dir = tempfile::tempdir().unwrap();
        let mut settings: AppearanceSettings =
            serde_json::from_str(r#"{"background":"rose"}"#).unwrap();
        assert_eq!(settings.ambient, AmbientStyle::Ribbon);
        for style in [
            AmbientStyle::Glint,
            AmbientStyle::Fan,
            AmbientStyle::None,
            AmbientStyle::Ribbon,
        ] {
            settings.ambient = style;
            settings.save_to(dir.path()).unwrap();
            let restored = AppearanceSettings::load_from(dir.path());
            assert_eq!(restored.ambient, style);
            assert_eq!(restored.background, Background::Rose);
        }
    }

    #[test]
    fn missing_and_malformed_files_use_defaults() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let defaults = AppearanceSettings {
            meter: Default::default(),
            meter_font_file: None,
            meter_games: Default::default(),
            background: Background::Black,
            minimal_color: None,
            minimal_opacity: 100,
            ambient: AmbientStyle::Ribbon,
            popups: Popups::default(),
            layout: Layout::default(),
            corners: Corners::Rounded,
            animation: AnimationSettings::default(),
            music_layout: MusicLayout::Panorama,
            clipboard: ClipboardSettings::default(),
            notification_sounds: NotificationSounds::default(),
            top_gap: 1,
            notch_edge: Default::default(),
            notch_position: CENTERED_NOTCH,
            page_heights: Default::default(),
            brightness_display: None,
            monitor: Some(crate::windows::display::FOLLOW_MOUSE.to_owned()),
            open_on_startup: true,
            run_as_administrator: false,
            alt_tab: false,
            switcher: SwitcherSettings::default(),
            error_reporting: false,
            auto_minimal: false,
            always_minimal: false,
            sync_visualizer: false,
            shortcuts: crate::windows::hotkeys::default_bindings(),
            recent_apps: Vec::new(),
            flyout_search: true,
            flyout_search_animation: true,
            search_clear_on_close: false,
            page_dock_at_top: true,
            search_favorites: Vec::new(),
            search_locations: crate::windows::search::defaults(),
            page_order: NotchPage::DEFAULT_ORDER,
            hidden_pages: vec![NotchPage::PrayerTimes, NotchPage::Pomodoro],
            idle_collapse_delay_secs: 5,
            prayer_city_id: DHAKA_ID,
            prayer_calculation: PrayerCalculation::default(),
            prayer_reminders: ReminderSettings {
                before: true,
                at_start: true,
            },
            pomodoro_session_names: Vec::new(),
            pomodoro_repeat_sound: true,
            timer_presets: Vec::new(),
            timer_repeat_sound: true,
        };

        let fresh = AppearanceSettings::load_from(directory.path());
        assert_eq!(fresh, defaults);
        assert_eq!(
            fresh.visible_pages().collect::<Vec<_>>(),
            [
                NotchPage::Music,
                NotchPage::Search,
                NotchPage::Clipboard,
                NotchPage::FileShelf,
                NotchPage::ScreenTime,
                NotchPage::TaskManager,
                NotchPage::Controls,
                NotchPage::Tasks,
                NotchPage::Timer,
                NotchPage::Notes,
                NotchPage::Gifs,
            ]
        );
        assert_eq!(
            fresh.page_order[6..],
            [
                NotchPage::Pomodoro,
                NotchPage::PrayerTimes,
                NotchPage::Controls,
                NotchPage::Tasks,
                NotchPage::Timer,
                NotchPage::Notes,
                NotchPage::Gifs,
            ]
        );
        fs::write(directory.path().join("settings.json"), "invalid JSON")?;
        assert_eq!(AppearanceSettings::load_from(directory.path()), defaults);
        Ok(())
    }

    #[test]
    fn older_settings_get_the_new_defaults() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        fs::write(
            directory.path().join("settings.json"),
            r#"{"background":"charcoal","corners":"square"}"#,
        )?;

        let settings = AppearanceSettings::load_from(directory.path());
        assert_eq!(settings.background, Background::Charcoal);
        assert_eq!(settings.corners, Corners::Square);
        assert!(settings.open_on_startup);
        assert!(!settings.run_as_administrator);
        assert!(!settings.alt_tab);
        assert!(!settings.error_reporting);
        assert_eq!(settings.animation, legacy_animation());
        for sound in [
            AlertSound::Notification,
            AlertSound::Prayer,
            AlertSound::Pomodoro,
            AlertSound::Timer,
        ] {
            let sound = settings.notification_sounds.get(sound);
            assert!(sound.enabled);
            assert!(sound.custom_file.is_none());
        }
        assert_eq!(settings.top_gap, 1);
        assert!(settings.follows_mouse());
        assert!(!settings.layout.floating);
        assert!(!settings.auto_minimal);
        assert!(!settings.always_minimal);
        assert!(!settings.sync_visualizer);
        assert_eq!(settings.page_order, legacy_page_order());
        assert_eq!(
            settings.visible_pages().count(),
            NotchPage::DEFAULT_ORDER.len()
        );
        assert_eq!(settings.idle_collapse_seconds(), 5);
        assert_eq!(settings.prayer_city_id, DHAKA_ID);
        assert_eq!(settings.prayer_calculation, PrayerCalculation::default());
        assert!(settings.prayer_reminders.before && settings.prayer_reminders.at_start);
        assert!(settings.pomodoro_session_names.is_empty());
        assert!(settings.pomodoro_repeat_sound);
        assert!(settings.timer_repeat_sound);
        Ok(())
    }

    #[test]
    fn legacy_page_order_appends_the_shelf_and_preserves_hidden_pages() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        fs::write(
            directory.path().join("settings.json"),
            r#"{"page_order":["pomodoro","music","prayer_times"],"hidden_pages":["music"]}"#,
        )?;
        let settings = AppearanceSettings::load_from(directory.path());
        assert_eq!(
            settings.page_order,
            [
                NotchPage::Pomodoro,
                NotchPage::Music,
                NotchPage::PrayerTimes,
                NotchPage::FileShelf,
                NotchPage::Clipboard,
                NotchPage::ScreenTime,
                NotchPage::TaskManager,
                NotchPage::Search,
                NotchPage::Controls,
                NotchPage::Tasks,
                NotchPage::Timer,
                NotchPage::Notes,
                NotchPage::Gifs,
            ]
        );
        assert!(!settings.page_visible(NotchPage::Music));
        assert!(settings.page_visible(NotchPage::FileShelf));
        assert!(settings.page_visible(NotchPage::Clipboard));
        Ok(())
    }

    #[test]
    fn four_page_order_appends_clipboard() {
        let settings: AppearanceSettings = serde_json::from_str(
            r#"{"page_order":["file_shelf","prayer_times","music","pomodoro"],"hidden_pages":["file_shelf"]}"#,
        )
        .unwrap();
        assert_eq!(
            settings.page_order,
            [
                NotchPage::FileShelf,
                NotchPage::PrayerTimes,
                NotchPage::Music,
                NotchPage::Pomodoro,
                NotchPage::Clipboard,
                NotchPage::ScreenTime,
                NotchPage::TaskManager,
                NotchPage::Search,
                NotchPage::Controls,
                NotchPage::Tasks,
                NotchPage::Timer,
                NotchPage::Notes,
                NotchPage::Gifs,
            ],
        );
        assert!(!settings.page_visible(NotchPage::FileShelf));
    }

    #[test]
    fn five_page_order_appends_screen_time_without_unhiding_pages() {
        let settings: AppearanceSettings = serde_json::from_str(
            r#"{"page_order":["clipboard","music","prayer_times","pomodoro","file_shelf"],"hidden_pages":["music"]}"#,
        ).unwrap();
        assert_eq!(settings.page_order[0], NotchPage::Clipboard);
        assert_eq!(settings.page_order[5], NotchPage::ScreenTime);
        assert!(!settings.page_visible(NotchPage::Music));
    }

    #[test]
    fn six_page_order_preserves_screen_time_and_appends_task_manager() {
        let settings: AppearanceSettings = serde_json::from_str(
            r#"{"page_order":["screen_time","pomodoro","music","prayer_times","clipboard","file_shelf"],"hidden_pages":["screen_time"]}"#,
        ).unwrap();
        assert_eq!(settings.page_order[0], NotchPage::ScreenTime);
        assert_eq!(settings.page_order[6], NotchPage::TaskManager);
        assert!(!settings.page_visible(NotchPage::ScreenTime));
    }

    #[test]
    fn nine_page_order_appends_tasks_without_reordering() {
        let settings: AppearanceSettings = serde_json::from_str(
            r#"{"page_order":["controls","music","clipboard","screen_time","task_manager","file_shelf","pomodoro","prayer_times","search"],"hidden_pages":["clipboard"]}"#,
        ).unwrap();
        assert_eq!(settings.page_order[0], NotchPage::Controls);
        assert_eq!(settings.page_order[8], NotchPage::Search);
        assert_eq!(settings.page_order[9], NotchPage::Tasks);
        assert!(settings.page_visible(NotchPage::Tasks));
        assert!(!settings.page_visible(NotchPage::Clipboard));
    }

    #[test]
    fn existing_layout_appends_notes_without_resetting_preferences() {
        let settings:AppearanceSettings=serde_json::from_str(r#"{"page_order":["timer","tasks","controls","search","task_manager","screen_time","clipboard","file_shelf","pomodoro","prayer_times","music"],"hidden_pages":["tasks"]}"#).unwrap();
        assert_eq!(settings.page_order[0], NotchPage::Timer);
        assert_eq!(settings.page_order[11], NotchPage::Notes);
        assert!(settings.page_visible(NotchPage::Notes));
        assert!(!settings.page_visible(NotchPage::Tasks));
    }

    #[test]
    fn ten_page_order_appends_timer_without_reordering() {
        let settings: AppearanceSettings = serde_json::from_str(
            r#"{"page_order":["tasks","controls","search","task_manager","screen_time","clipboard","file_shelf","pomodoro","prayer_times","music"],"hidden_pages":["tasks"]}"#,
        ).unwrap();
        assert_eq!(settings.page_order[0], NotchPage::Tasks);
        assert_eq!(settings.page_order[9], NotchPage::Music);
        assert_eq!(settings.page_order[10], NotchPage::Timer);
        assert!(settings.page_visible(NotchPage::Timer));
        assert!(!settings.page_visible(NotchPage::Tasks));
    }

    #[test]
    fn eight_page_order_appends_controls_without_reordering() {
        let settings:AppearanceSettings=serde_json::from_str(r#"{"page_order":["search","music","clipboard","screen_time","task_manager","file_shelf","pomodoro","prayer_times"],"hidden_pages":["clipboard"]}"#).unwrap();
        assert_eq!(settings.page_order[0], NotchPage::Search);
        assert_eq!(settings.page_order[8], NotchPage::Controls);
        assert!(!settings.page_visible(NotchPage::Clipboard));
    }

    #[test]
    fn existing_order_adds_search_and_empty_scope_stays_empty() {
        let settings: AppearanceSettings = serde_json::from_str(
            r#"{"page_order":["task_manager","screen_time","pomodoro","music","prayer_times","clipboard","file_shelf"],"search_locations":[]}"#,
        ).unwrap();
        assert_eq!(settings.page_order[0], NotchPage::TaskManager);
        assert_eq!(settings.page_order[7], NotchPage::Search);
        assert!(settings.search_locations.is_empty());
        assert!(settings.flyout_search);
        assert!(settings.flyout_search_animation);
    }

    #[test]
    fn legacy_search_files_are_ignored_and_never_deleted() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("notes.txt");
        fs::write(&file, "keep")?;
        let mut settings = AppearanceSettings::default();
        settings.search_locations = vec![file.clone(), dir.path().to_owned()];
        settings.save_to(dir.path())?;
        assert_eq!(
            AppearanceSettings::load_from(dir.path()).search_locations,
            vec![dir.path().to_owned()]
        );
        assert_eq!(fs::read_to_string(file)?, "keep");
        Ok(())
    }

    #[test]
    fn invalid_page_order_preserves_other_preferences() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("settings.json");
        for order in [
            r#"["music","music","pomodoro"]"#,
            r#"["music","pomodoro"]"#,
            r#"["music","prayer_times","unknown"]"#,
        ] {
            fs::write(
                &file,
                format!(r#"{{"background":"charcoal","page_order":{order}}}"#),
            )?;
            let settings = AppearanceSettings::load_from(directory.path());
            assert_eq!(settings.page_order, NotchPage::DEFAULT_ORDER);
            assert_eq!(settings.background, Background::Charcoal);
        }
        Ok(())
    }

    #[test]
    fn legacy_pomodoro_settings_keep_custom_names_only() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("settings.json");
        fs::write(&file, r#"{"pomodoro_labels":["Study (DSA)"]}"#)?;
        assert!(
            AppearanceSettings::load_from(directory.path())
                .pomodoro_session_names
                .is_empty()
        );

        fs::write(
            &file,
            r#"{"background":"charcoal","pomodoro_labels":["Study (DSA)","Work","Reading"]}"#,
        )?;
        let settings = AppearanceSettings::load_from(directory.path());
        assert_eq!(settings.pomodoro_session_names, ["Work", "Reading"]);
        assert_eq!(settings.background, Background::Charcoal);
        Ok(())
    }

    #[test]
    fn explicitly_saved_gap_survives_new_defaults() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        fs::write(directory.path().join("settings.json"), r#"{"top_gap":100}"#)?;
        assert_eq!(AppearanceSettings::load_from(directory.path()).top_gap, 100);
        Ok(())
    }

    #[test]
    fn saved_choices_are_loaded_and_can_be_overwritten() -> io::Result<()> {
        let temp = tempfile::tempdir()?;
        let directory = temp.path().join("wi-notch");
        let settings = AppearanceSettings {
            meter_games: crate::windows::meter::GameRules {
                included: vec![PathBuf::from(r"D:\Arcade\game.exe")],
                excluded: vec![PathBuf::from(r"D:\Arcade\setup.exe")],
            },
            meter_font_file: None,
            meter: crate::windows::meter::Options {
                enabled: true,
                rows: 3,
                x: 75,
                ..Default::default()
            },
            background: Background::Charcoal,
            minimal_color: Some(0x287cf6),
            minimal_opacity: 55,
            ambient: AmbientStyle::Glint,
            popups: Popups::default(),
            layout: Layout::default(),
            corners: Corners::Square,
            animation: AnimationSettings {
                expand_ms: 400,
                shrink_ms: 850,
                ..Default::default()
            },
            music_layout: MusicLayout::Classic,
            clipboard: ClipboardSettings {
                persistent: true,
                history_limit: 17,
            },
            notification_sounds: NotificationSounds {
                notification: SoundSetting {
                    enabled: false,
                    custom_file: Some(PathBuf::from(r"C:\Sounds\message.wav")),
                },
                prayer: SoundSetting {
                    enabled: true,
                    custom_file: Some(PathBuf::from(r"C:\Sounds\prayer.wav")),
                },
                ..Default::default()
            },
            top_gap: 125,
            notch_edge: crate::notch_geometry::Edge::Right,
            notch_position: 240,
            page_heights: Default::default(),
            brightness_display: Some("DISPLAY1".into()),
            monitor: Some("DISPLAY2".into()),
            open_on_startup: false,
            run_as_administrator: true,
            alt_tab: true,
            switcher: SwitcherSettings::default(),
            error_reporting: true,
            auto_minimal: true,
            always_minimal: true,
            sync_visualizer: true,
            shortcuts: crate::windows::hotkeys::default_bindings(),
            recent_apps: Vec::new(),
            flyout_search: false,
            flyout_search_animation: false,
            search_clear_on_close: true,
            page_dock_at_top: false,
            search_favorites: vec![PathBuf::from("D:/Projects/Notes.txt")],
            search_locations: vec![PathBuf::from(r"D:\Projects")],
            page_order: [
                NotchPage::Pomodoro,
                NotchPage::Music,
                NotchPage::PrayerTimes,
                NotchPage::FileShelf,
                NotchPage::Clipboard,
                NotchPage::ScreenTime,
                NotchPage::TaskManager,
                NotchPage::Search,
                NotchPage::Controls,
                NotchPage::Tasks,
                NotchPage::Timer,
                NotchPage::Notes,
                NotchPage::Gifs,
            ],
            hidden_pages: vec![NotchPage::Music],
            idle_collapse_delay_secs: 45,
            prayer_city_id: 5_128_581,
            prayer_calculation: PrayerCalculation {
                method: crate::prayer::CalculationMethod::NorthAmerica,
                asr: crate::prayer::AsrMadhab::Standard,
                high_latitude: crate::prayer::HighLatitude::SeventhOfTheNight,
            },
            prayer_reminders: ReminderSettings {
                before: true,
                at_start: false,
            },
            pomodoro_session_names: vec!["Study (DSA)".to_owned(), "Work".to_owned()],
            pomodoro_repeat_sound: false,
            timer_presets: vec![15, 60],
            timer_repeat_sound: false,
        };

        settings.save_to(&directory)?;
        assert_eq!(AppearanceSettings::load_from(&directory), settings);

        let defaults = AppearanceSettings::default();
        defaults.save_to(&directory)?;
        assert_eq!(AppearanceSettings::load_from(&directory), defaults);
        Ok(())
    }
}
