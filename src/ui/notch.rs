mod brightness;
mod clipboard;
mod controls;
mod filters;
mod flyout;
mod focus_history;
mod gifs;
mod navigation;
mod notes;
mod panorama;
mod playback_wave;
mod pomodoro;
mod reposition;
mod screen_time;
mod search;
mod shelf;
mod task_manager;
mod tasks;
mod timer;
mod tips;
mod volume;

use crate::ui::button::PressFeedback;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use super::animation::{PageDirection, PageSwitch, SizeAnimation, panel_fades};
use super::brightness::{BrightnessFeedback, brightness_bar};
use super::calendar::Calendar;
use super::meter_strip::MeterStrip;
use super::music_player::MusicPlayer;
use super::notifications::{
    MAX_LIST_HEIGHT, Notifications, PREVIEW_HEIGHT, TOOLBAR_HEIGHT, render_artwork,
    render_icon_pixels, render_notification_icon, render_notification_icon_pixels,
};
use super::prayer_times;
use super::settings::{Page as SettingsPage, SettingsView};
use super::updates::{Updates, claim_notice};
use super::volume::{VOLUME_HUD_SIZE, VolumeFeedback, volume_bar};
use crate::appearance::{AlertSound, AmbientStyle, AppearanceSettings, NotchPage as Page};
use crate::notch_geometry::{
    CHROME_HEIGHT, COLLAPSED_SIZE, EXPANDED_SIZE, Edge, FOOTER_HEIGHT, HEADER_HEIGHT,
    MAX_OPEN_HEIGHT, MAX_OPEN_WIDTH, Placement, anchored_left, notch_center, resting_hover_bounds,
};
use crate::prayer::{PrayerCalculation, PrayerReminder, PrayerReminders, Schedule, city};
use crate::ui::clock::Clock;
use crate::windows::app_icons::{read_registered_icon, read_shell_icon};
use crate::windows::audio::{VolumeKeyWatch, play_alert_sound, read_levels};
use crate::windows::display::{Monitor, cursor_monitor, monitors, placement_monitor};
use crate::windows::file_drag::{self, DropState};
use crate::windows::hotkeys::{Action as Shortcut, Event as KeyEvent, Hotkeys};
use crate::windows::media::SessionManager;
use crate::windows::notifications::{
    Access, Listener, OpenOutcome, Snapshot, Toast, ToastKey, open_notification, read_artwork,
    read_icon,
};
use crate::windows::tray::{Command as TrayCommand, Tray};
use chrono::{DateTime, NaiveDate, Utc};
use clipboard::Clipboard;
use gpui::{prelude::*, *};
use playback_wave::{PEAK_INTERVAL, ReactiveWave, WaveFrame};
use pomodoro::{PROMPT_HEIGHT, Pomodoro};
use semver::Version;
use shelf::Shelf;

const PLAYBACK_POLL_INTERVAL: Duration = Duration::from_millis(150);
const SIDE_DOCK: f32 = 60.;
const PAGE_ARROW_WIDTH: f32 = 24.0;

use crate::windows::popups::{Status, Watch};
const PREVIEW_WIDTH: f32 = 340.0;
const MIN_PREVIEW_TIME: Duration = Duration::from_millis(900);
const SURFACE_PADDING: f32 = 52.0;
const UPDATE_BANNER_DURATION: Duration = Duration::from_secs(8);
#[cfg(test)]
pub(super) const PAGE_BODY_WIDTH: f32 = EXPANDED_SIZE.0 - PAGE_ARROW_WIDTH * 2.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Compact,
    Collapsed,
    Expanded(Option<Page>),
    Notifications,
    Preview(ToastKey),
}

// Keep the selected panel independent of the temporary compact and preview modes.
#[derive(Default)]
struct PanelSelection {
    page: Option<Page>,
    before_search: Option<Page>,
    notifications: bool,
    suspended_calendar: Option<Calendar>,
}

impl PanelSelection {
    fn select_page(&mut self, page: Page) {
        if page == Page::Search && self.page != Some(page) {
            self.before_search = self.page;
        }
        self.page = Some(page);
        self.notifications = false;
        self.suspended_calendar = None;
    }

    fn transition_calendar(
        &mut self,
        from: Mode,
        to: Mode,
        calendar: Option<Calendar>,
    ) -> Option<Calendar> {
        let expanded = |mode| matches!(mode, Mode::Expanded(_) | Mode::Notifications);
        match (expanded(from), expanded(to)) {
            (true, false) => {
                self.suspended_calendar = calendar;
                None
            }
            (false, true) => self.suspended_calendar.take(),
            _ => None,
        }
    }

    fn hover_mode(&self, hovered: bool, always_minimal: bool) -> Mode {
        match (hovered, self.notifications, always_minimal) {
            (true, true, _) => Mode::Notifications,
            (true, false, _) => Mode::Expanded(self.page),
            (false, _, true) => Mode::Collapsed,
            (false, _, false) => Mode::Compact,
        }
    }
}

fn shortcut_page(key: Shortcut) -> Option<Page> {
    match key {
        Shortcut::Search => Some(Page::Search),
        Shortcut::Music => Some(Page::Music),
        Shortcut::Gifs => Some(Page::Gifs),
        Shortcut::Clipboard => Some(Page::Clipboard),
        _ => None,
    }
}

impl Mode {
    fn closes_with_shortcut(self, key: Shortcut, calendar_open: bool) -> bool {
        match key {
            Shortcut::Expand => matches!(self, Self::Expanded(_) | Self::Notifications),
            Shortcut::Shrink => matches!(
                self,
                Self::Expanded(_) | Self::Notifications | Self::Preview(_)
            ),
            Shortcut::Next
            | Shortcut::Previous
            | Shortcut::Meter
            | Shortcut::MeterInclude
            | Shortcut::MeterExclude
            | Shortcut::Snip
            | Shortcut::SnipFullscreen
            | Shortcut::Minimal => false,
            Shortcut::Calendar => calendar_open,
            Shortcut::Search | Shortcut::Music | Shortcut::Clipboard | Shortcut::Gifs => {
                !calendar_open && self == Self::Expanded(shortcut_page(key))
            }
        }
    }
}

#[derive(Clone, Copy)]
struct ClosingPanel {
    mode: Mode,
    calendar: Option<Calendar>,
}

struct ShownPreview {
    toast: Toast,
    size: Size<Pixels>,
}

pub struct Notch {
    pub(super) palette: super::palette::Palette,
    theme_transition: super::palette::ThemeTransition,
    pub width: f32,
    pub height: f32,

    edge: Edge,
    compact_size: (f32, f32),
    hovered: bool,
    floating_hover: bool,
    last_resting_minimal: bool,
    keyboard_open: bool,
    keyboard_activation: Option<Task<()>>,
    height_preview: Option<Page>,
    suppress_hover: bool,
    hotkeys: std::rc::Rc<Hotkeys>,
    shortcut_retry: Option<Task<()>>,
    playback_started: Option<Instant>,
    reactive_wave: ReactiveWave,
    sample_audio_peak: bool,
    always_minimal: bool,
    idle_since: Option<Instant>,
    mode: Mode,
    selection: PanelSelection,
    target_size: (f32, f32),
    animation: Option<SizeAnimation>,
    closing_panel: Option<ClosingPanel>,
    page_switch: Option<PageSwitch>,
    hover_timer: Option<(Instant, Task<()>)>,
    status: Option<(Status, Instant)>,
    volume_stretch: f32,
    /// Where the notch and its window were last placed.
    placement: std::cell::Cell<Option<Placement>>,
    reposition: Option<reposition::Reposition>,
    nav_hint: navigation::Hint,
    displays: Vec<Monitor>,
    cursor_display: Option<DisplayId>,
    _placement_watch: Task<()>,
    playback_watch: Option<Task<()>>,
    _volume_watch: Task<()>,
    _notification_watch: Option<Task<()>>,
    preview_timeout: Option<Task<()>>,
    preview_toast: Option<Toast>,
    next_preview: Option<Toast>,
    shown_preview: Option<ShownPreview>,
    opening_notification: bool,

    clock: Entity<Clock>,
    ambient: Option<(AmbientStyle, Instant)>,
    pub(super) calendar: Option<Calendar>,
    music_player: Entity<MusicPlayer>,
    panorama: panorama::Panorama,
    prayer_schedule: Option<Schedule>,
    prayer_refresh: Option<Task<()>>,
    prayer_reminders: PrayerReminders,
    prayer_banner: Option<(PrayerReminder, Instant)>,
    pomodoro: Pomodoro,
    timer: timer::Countdown,
    shelf: Shelf,
    clipboard: Clipboard,
    gifs: gifs::Picker,
    tasks: tasks::TaskPanel,
    notes: notes::Notes,
    screen_time: screen_time::ScreenTime,
    flyout: Option<flyout::Flight>,
    search: search::Search,
    controls: controls::Panel,
    meter: crate::windows::meter::Meter,
    meter_strip: Option<MeterStrip>,
    fps_unavailable: Entity<bool>,
    task_manager: task_manager::TaskManager,
    list_images: ListImages,
    volume_feedback: VolumeFeedback,
    volume_drag: Option<(String, Bounds<Pixels>)>,
    volume_request: Option<(String, u8)>,
    volume_hovered: bool,
    brightness_feedback: BrightnessFeedback,
    brightness_control: crate::windows::popups::BrightnessControl,
    brightness_drag: Option<(String, Bounds<Pixels>)>,
    brightness_pending: Option<Instant>,
    brightness_hovered: bool,
    volume_keys: Option<VolumeKeyWatch>,
    notifications: Notifications,
    appearance: Entity<AppearanceSettings>,
    updates: Entity<Updates>,
    last_update_notice: Option<Version>,
    update_banner_until: Option<Instant>,
    settings_window: Option<WindowHandle<SettingsView>>,
}

// GPUI keeps uploaded textures independently of the source images. Release
// them when a page disappears, or after an item leaves the rendered range.
// Keep the original previews available for the next visit.
#[derive(Default)]
struct ListImages {
    images: RefCell<HashMap<usize, ListImage>>,
}

struct ListImage {
    page: Page,
    image: Arc<RenderImage>,
    seen: bool,
}

impl ListImages {
    fn clipboard_preview(&self, window: &mut Window, image: Option<&Arc<RenderImage>>) {
        let id = image.map(|image| image.id.0);
        self.images.borrow_mut().retain(|&key, entry| {
            if entry.page == Page::Clipboard && Some(key) != id {
                let _ = window.drop_image(entry.image.clone());
                return false;
            }
            true
        });
    }

    fn visible(&self, page: Page, image: Arc<RenderImage>) -> Arc<RenderImage> {
        let mut images = self.images.borrow_mut();
        let entry = images.entry(image.id.0).or_insert_with(|| ListImage {
            page,
            image: image.clone(),
            seen: true,
        });
        entry.page = page;
        entry.seen = true;
        image
    }

    fn begin_frame(&mut self, window: &mut Window, visible: impl Fn(Page) -> bool) {
        self.images.get_mut().retain(|_, entry| {
            if !entry.seen || !visible(entry.page) {
                let _ = window.drop_image(entry.image.clone());
                return false;
            }
            entry.seen = false;
            true
        });
    }
}

fn crossed_drag_threshold(start: Point<Pixels>, position: Point<Pixels>) -> bool {
    let delta = position - start;
    delta.x.abs() >= px(5.0) || delta.y.abs() >= px(5.0)
}

impl Notch {
    fn drag_pointer_tracking(cx: &Context<Self>) -> impl IntoElement {
        let motion = cx.listener(|notch, event: &MouseMoveEvent, window, cx| {
            if notch.gifs.gesture.is_some() {
                notch.gif_mouse_move(event, cx);
            } else if notch.clipboard.gesture.is_some() {
                notch.clipboard_mouse_move(event, cx);
            } else if notch.shelf.gesture.is_some() {
                notch.shelf_mouse_move(event, window, cx);
            }
        });
        let release = cx.listener(|notch, event: &MouseUpEvent, _, cx| {
            if event.button != MouseButton::Left {
                return;
            }
            notch.gif_release(event, cx);
            notch.clipboard_release(event, cx);
            if let Some((start, id)) = notch.shelf.gesture.take() {
                if !crossed_drag_threshold(start, event.position) {
                    // A plain click selects one card. Starting a drag consumes the gesture
                    // first, so an existing group is preserved for the transfer.
                    notch.shelf.select_only(id);
                    cx.notify();
                }
                if !notch.hovered && notch.mode == Mode::Expanded(Some(Page::FileShelf)) {
                    notch.set_mode(notch.hover_mode(), cx);
                }
            }
        });
        // Track the captured pointer even when its first movement leaves the notch.
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        motion(event, window, cx);
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        release(event, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.0))
    }

    pub fn surface_size(
        compact_height: f32,
        screen: Size<Pixels>,
        flyout: bool,
        edge: Edge,
    ) -> Size<Pixels> {
        let compact_height = compact_height.max(CHROME_HEIGHT);
        size(
            px(MAX_OPEN_WIDTH as f32
                + SURFACE_PADDING
                + if edge.vertical() { SIDE_DOCK } else { 0. })
            .min(screen.width),
            px(compact_height + TOOLBAR_HEIGHT + MAX_LIST_HEIGHT + PROMPT_HEIGHT)
                .max(px(MAX_OPEN_HEIGHT as f32 + PROMPT_HEIGHT + SURFACE_PADDING))
                .max(if flyout {
                    px(flyout::SURFACE_HEIGHT)
                } else {
                    px(0.)
                })
                .min(screen.height),
        )
    }

    pub fn new(
        width: f32,
        height: f32,
        displays: Vec<Monitor>,
        appearance: Entity<AppearanceSettings>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe_in(&appearance, window, |this, appearance, window, cx| {
            let settings = appearance.read(cx);
            if this.edge != settings.notch_edge {
                this.reposition = None;
                this.edge = settings.notch_edge;
                if matches!(this.mode, Mode::Compact | Mode::Collapsed) && this.flyout.is_none() {
                    let (w, h) = this.resting_size(this.mode == Mode::Collapsed);
                    this.target_size = this.edge.axes((w, h));
                    (this.width, this.height) = this.target_size;
                    this.animation = None;
                }
            }
            this.compact_size = (
                settings.layout.closed_width as f32,
                settings.layout.closed_height as f32,
            );
            let style = (
                this.palette,
                settings.layout.open_width as f32 - 2. * PAGE_ARROW_WIDTH,
                settings.page_height(Page::Music) as f32 - CHROME_HEIGHT,
                settings.music_layout,
            );
            this.music_player
                .update(cx, |player, cx| player.set_style(style, cx));
            let settings = appearance.read(cx);
            this.pomodoro
                .set_enabled(settings.page_visible(Page::Pomodoro));
            this.pomodoro
                .clear_removed_session(&settings.pomodoro_session_names);
            if !settings.sync_visualizer {
                this.reactive_wave = ReactiveWave::default();
            }
            let page = this
                .selection
                .page
                .filter(|page| settings.page_visible(*page) || this.height_preview == Some(*page))
                .or_else(|| settings.visible_pages().next());
            if this
                .page_switch
                .as_ref()
                .is_some_and(|switch| !switch.valid(|p| settings.page_visible(p)))
            {
                this.page_switch = None;
            }
            if this.selection.page != page {
                this.selection.page = page;
                this.page_switch = None;
                if matches!(this.mode, Mode::Expanded(_)) {
                    this.set_mode(Mode::Expanded(page), cx);
                }
            }
            let shelf_visible = appearance.read(cx).page_visible(Page::FileShelf);
            if let Some(state) = &this.shelf.native {
                state.set_enabled(shelf_visible);
            }
            this.sync_shelf(shelf_visible, cx);
            if !shelf_visible {
                this.finish_shelf_intake(false, cx);
            }
            this.clipboard
                .sync_visibility(appearance.read(cx).page_visible(Page::Clipboard), cx);
            this.clipboard
                .sync_options(appearance.read(cx).clipboard, cx);
            if !appearance.read(cx).popups.notifications && matches!(this.mode, Mode::Preview(_)) {
                this.set_mode(this.hover_mode(), cx);
            }
            this.sync_task_manager(window, cx);
            this.sync_search(cx);
            this.sync_shortcut_retry(cx);
            this.sync_music(cx);
            this.sync_screen_time(cx);
            this.sync_prayer_settings(cx);
            this.sync_pomodoro_reminder(cx);
            this.sync_timer_alarm(cx);
            this.sync_idle_policy(cx);
            this.refresh_cursor_display(cx);
            this.sync_placement(window, cx);
            this.sync_meter(cx);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.keyboard_open {
                if this.flyout.is_some() && this.mode == Mode::Expanded(Some(Page::Search)) {
                    this.hovered = false;
                    this.suppress_hover = true;
                    this.set_mode(this.hover_mode(), cx);
                }
                this.keyboard_open = false;
                this.keyboard_activation = None;
                cx.notify();
            }
            if !window.is_window_active() && this.mode == Mode::Notifications {
                this.set_mode(Mode::Compact, cx);
            }
        })
        .detach();
        // A primary-display change can leave the notch off screen without a render.
        // GPUI resolves weak entity updates through the last window that read
        // the entity. Placement must always target the original notch HWND.
        let notch_window = window
            .window_handle()
            .downcast::<Self>()
            .expect("notch root");
        let placement_watch = cx.spawn_in(window, async move |this, cx| {
            let executor = cx.background_executor().clone();
            let refresh_interval = Duration::from_millis(500);
            let mut last_refresh = Instant::now();
            loop {
                let Ok((follows_mouse, floating)) = this.read_with(cx, |notch, cx| {
                    let settings = notch.appearance.read(cx);
                    (
                        settings.follows_mouse(),
                        settings.layout.floating && notch.flyout.is_none(),
                    )
                }) else {
                    break;
                };
                // Floating windows can move underneath a stationary cursor
                // without a fresh backend enter/leave event. Reuse the existing
                // placement watcher and redraw only when the native hit changes.
                let interval = if follows_mouse || floating {
                    Duration::from_millis(100)
                } else {
                    refresh_interval
                };
                executor.timer(interval).await;
                let displays = if last_refresh.elapsed() >= refresh_interval {
                    last_refresh = Instant::now();
                    Some(executor.spawn(async { monitors() }).await)
                } else {
                    None
                };
                if notch_window
                    .update(cx, |notch, window, cx| {
                        let refresh = displays.is_some();
                        let topology_changed = displays.is_some_and(|displays| {
                            let changed = notch.displays != displays;
                            notch.displays = displays;
                            changed
                        });
                        let cursor_changed = notch.refresh_cursor_display(cx);
                        if refresh || cursor_changed {
                            notch.sync_placement(window, cx);
                            notch.sync_meter(cx);
                        }
                        let floating =
                            notch.appearance.read(cx).layout.floating && notch.flyout.is_none();
                        let hit = floating
                            && (crate::windows::window::cursor_on_window(window)
                                || notch.floating_gap_hover(window, cx));
                        let hover_changed =
                            std::mem::replace(&mut notch.floating_hover, hit) != hit;
                        // If the pointer remains over the resting notch, recover
                        // an entering hover even when a backend event or its
                        // delayed redraw was missed. No extra redraws at idle.
                        let retry_resting_hover = floating
                            && hit
                            && notch.resting_notch_settled()
                            && !notch.suppress_hover
                            && !notch.clipboard.dismissed
                            && notch
                                .hover_timer
                                .as_ref()
                                .is_none_or(|(deadline, _)| Instant::now() >= *deadline);
                        if topology_changed
                            || cursor_changed
                            || (floating && hover_changed)
                            || retry_resting_hover
                        {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let mut watcher = Watch::new(window);
        let brightness_control = watcher.brightness_control.clone();
        let volume_watch = cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut next_mic = Instant::now();
            loop {
                let Ok((output, read_peak, need_mic, request)) = this.update(cx, |notch, cx| {
                    let popups = notch.appearance.read(cx).popups;
                    let dashboard = notch.controls_dashboard_visible();
                    let output = dashboard
                        || notch.sample_audio_peak
                        || notch.mode == Mode::Expanded(Some(Page::Music))
                        || (popups.volume && notch.level_hud_allowed())
                        || notch.volume_request.is_some();
                    (
                        output,
                        notch.sample_audio_peak,
                        popups.microphone || dashboard,
                        notch.volume_request.take(),
                    )
                }) else {
                    break;
                };
                let check_mic = need_mic && Instant::now() >= next_mic;
                if check_mic {
                    next_mic = Instant::now() + Duration::from_millis(200);
                }
                let (reading, mic) = if output || check_mic {
                    executor
                        .spawn(async move {
                            if let Some((device, level)) = request
                                && let Err(error) =
                                    crate::windows::audio::set_output_level(&device, level)
                            {
                                crate::diagnostic_error!("Could not adjust audio output: {error}");
                            }
                            read_levels(output, read_peak, check_mic)
                        })
                        .await
                } else {
                    (None, None)
                };
                if this
                    .update(cx, |notch, cx| {
                        let now = Instant::now();
                        let wave_changed = read_peak
                            && notch.sample_audio_peak
                            && notch
                                .reactive_wave
                                .push_peak(reading.as_ref().and_then(|output| output.peak), now);
                        let presses = notch
                            .volume_keys
                            .as_ref()
                            .map(VolumeKeyWatch::take_presses)
                            .unwrap_or_default();
                        if output && notch.mode == Mode::Expanded(Some(Page::Music)) {
                            let volume = reading.as_ref().map(|read| read.volume);
                            notch
                                .music_player
                                .update(cx, |player, cx| player.set_volume(volume, cx));
                        }
                        let panel_open = notch.mode == Mode::Expanded(Some(Page::Controls))
                            && notch.calendar.is_none();
                        if output
                            && notch.controls_dashboard_visible()
                            && notch.controls.update(
                                reading.as_ref().map(|r| r.volume),
                                check_mic,
                                mic,
                                notch.panel_brightness(cx),
                            )
                        {
                            cx.notify();
                        }
                        let settings = notch.appearance.read(cx);
                        let duration = settings.animation.popup_time();
                        let popups = settings.popups;
                        notch.volume_feedback.display_time = Some(duration);
                        if notch.volume_drag.is_some() || notch.volume_hovered {
                            notch.volume_feedback.hold(now);
                        }
                        let allow_level_hud = notch.level_hud_allowed();
                        let volume_changed = notch.volume_feedback.update(reading, now, presses);
                        if !allow_level_hud {
                            notch.dismiss_level_huds();
                        }
                        if notch.volume_drag.as_ref().is_some_and(|(device, _)| {
                            notch.volume_feedback.device_id() != Some(device.as_str())
                        }) {
                            notch.volume_drag = None;
                            notch.volume_request = None;
                        }
                        let mut status_changed = false;
                        if (notch.brightness_drag.is_some() || notch.brightness_hovered)
                            && let Some((event, until)) = &mut notch.status
                            && event.brightness().is_some()
                        {
                            *until = now + duration;
                        }
                        let editing_brightness = notch.brightness_drag.is_some()
                            || notch.brightness_pending.is_some_and(|until| until > now);
                        let status_ready = notch.flyout.is_none()
                            && notch.volume_drag.is_none()
                            && !editing_brightness
                            && notch.status.as_ref().is_none_or(|(event, until)| {
                                now >= *until || !event.enabled(popups)
                            });
                        let current_status = notch
                            .status
                            .as_ref()
                            .filter(|(_, until)| {
                                *until > now && notch.flyout.is_none() && !editing_brightness
                            })
                            .map(|(event, _)| event);
                        if let Some(event) = watcher.poll(
                            mic,
                            popups,
                            status_ready,
                            current_status,
                            panel_open,
                            allow_level_hud,
                        ) {
                            notch.status = Some((event, now + duration));
                            status_changed = true;
                        } else if notch
                            .status
                            .as_ref()
                            .is_some_and(|(event, until)| now >= *until || !event.enabled(popups))
                            || (volume_changed
                                && popups.volume
                                && notch.volume_feedback.frame(now).is_some())
                        {
                            status_changed = notch.status.take().is_some();
                        }
                        if wave_changed
                            || (allow_level_hud && volume_changed && popups.volume)
                            || status_changed
                        {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
                let interval = if read_peak {
                    PEAK_INTERVAL
                } else {
                    Duration::from_millis(125)
                };
                executor.timer(interval).await;
            }
        });
        let listener = Listener::connect();
        let access = listener
            .as_ref()
            .map_or_else(|access| *access, Listener::access);
        let notification_watch = listener.is_ok().then(|| {
            cx.spawn_in(window, async move |this, cx| {
                let executor = cx.background_executor().clone();
                loop {
                    let poll_started = Instant::now();
                    let (access, snapshot) = executor.spawn(async { Listener::poll() }).await;
                    if this
                        .update_in(cx, |notch, _, cx| {
                            if !notch.notifications.was_cleared_since(poll_started) {
                                notch.sync_notifications(access, snapshot, cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    executor.timer(Duration::from_secs(1)).await;
                }
            })
        });
        let settings = appearance.read(cx);
        let cursor_display = settings.follows_mouse().then(cursor_monitor).flatten();
        let style = (
            settings.background.into(),
            settings.layout.open_width as f32 - 2. * PAGE_ARROW_WIDTH,
            settings.page_height(Page::Music) as f32 - CHROME_HEIGHT,
            settings.music_layout,
        );
        let always_minimal = settings.always_minimal;
        let page = settings.visible_pages().next();
        let shelf_visible = settings.page_visible(Page::FileShelf);
        let prayer_reminders = PrayerReminders::new(
            settings.prayer_city_id,
            settings.prayer_reminders,
            Utc::now(),
        );
        let edge = settings.notch_edge;
        let compact_size = (width, height);
        let (mode, (width, height)) = if always_minimal {
            (Mode::Collapsed, COLLAPSED_SIZE)
        } else {
            (Mode::Compact, compact_size)
        };
        let (width, height) = edge.axes((width, height));
        let clock = cx.new(Clock::new);
        let updates = cx.new(Updates::new);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        if updates.read(cx).error.is_some() {
            cx.defer_in(window, |notch, _, cx| {
                notch.open_settings_page(Some(SettingsPage::Update), cx);
            });
        }
        cx.observe(&clock, |this, _, cx| {
            if this.calendar.is_some() || (this.edge.vertical() && this.mode == Mode::Compact) {
                cx.notify();
            }
        })
        .detach();
        cx.on_app_quit(|notch, _| {
            notch.meter = Default::default();
            crate::windows::meter::finish_capture();
            notch.pomodoro.checkpoint(Instant::now(), true);
            // Commit the final snapshot before GPUI's short async shutdown window starts.
            notch.clipboard.flush();
            notch.notes.flush();
            let screen_time = notch.shutdown_screen_time();
            async move {
                if let Some(done) = screen_time {
                    let _ = done.recv().await;
                }
            }
        })
        .detach();
        match Tray::register(window) {
            Ok((tray, commands)) => {
                tray.set_monitor(appearance.read(cx).monitor.clone());
                tray.set_always_minimal(appearance.read(cx).always_minimal);
                let settings_tray = tray.clone();
                cx.observe(&appearance, move |_, appearance, cx| {
                    let settings = appearance.read(cx);
                    settings_tray.set_monitor(settings.monitor.clone());
                    settings_tray.set_always_minimal(settings.always_minimal);
                })
                .detach();
                cx.on_app_quit(move |_, _| {
                    tray.remove();
                    async {}
                })
                .detach();
                cx.spawn(async move |this, cx| {
                    while let Ok(command) = commands.recv().await {
                        if this
                            .update(cx, |notch, cx| match command {
                                TrayCommand::Snip => notch.start_snip(false, cx),
                                TrayCommand::Settings => notch.open_settings_page(None, cx),
                                TrayCommand::Display(monitor) => {
                                    if let Err(error) = super::settings::update_settings(
                                        &notch.appearance,
                                        |settings| settings.monitor = monitor,
                                        cx,
                                    ) {
                                        crate::diagnostic_error!(
                                            "Failed to save the tray display selection: {error}"
                                        );
                                    }
                                }
                                TrayCommand::Minimal(minimal) => {
                                    if let Err(error) = super::settings::update_settings(
                                        &notch.appearance,
                                        |settings| settings.always_minimal = minimal,
                                        cx,
                                    ) {
                                        crate::diagnostic_error!(
                                            "Failed to save the tray notch mode: {error}"
                                        );
                                    }
                                }
                                TrayCommand::Quit => cx.quit(),
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => crate::diagnostic_error!("Could not initialize the tray icon: {error}"),
        }
        let drop_state = DropState::default();
        drop_state.set_enabled(shelf_visible);
        let mut shelf = Shelf::default();
        match file_drag::register(window, drop_state.clone()) {
            Ok(events) => {
                shelf.native = Some(drop_state);
                cx.spawn_in(window, async move |this, cx| {
                    while let Ok(event) = events.recv().await {
                        if this
                            .update_in(cx, |notch, window, cx| notch.shelf_drop(event, window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => {
                crate::diagnostic_error!("Failed to register the File Shelf drop target: {error}")
            }
        }
        let clipboard = Clipboard::new(
            appearance.read(cx).page_visible(Page::Clipboard),
            appearance.read(cx).clipboard,
            window,
            cx,
        );
        let (hotkeys, keys) = Hotkeys::install(window, appearance.read(cx).shortcuts);
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(key) = keys.recv().await {
                if this
                    .update_in(cx, |n, window, cx| match key {
                        KeyEvent::Shortcut(key) => n.shortcut(key, window, cx),
                        KeyEvent::Escape if n.pomodoro.picking() => n.close_pomodoro_menu(cx),
                        KeyEvent::Escape if n.close_clipboard_tips(cx) => {}
                        KeyEvent::Escape if n.close_shelf_tips(cx) => {}
                        KeyEvent::Escape if n.close_gif_tips(cx) => {}
                        KeyEvent::Escape => n.dismiss_notch(window, cx),
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let music_player = cx.new(|_| MusicPlayer::new(style));
        cx.subscribe(
            &music_player,
            |this, _, art: &super::music_player::ArtworkChanged, cx| {
                let visible =
                    this.mode == Mode::Expanded(Some(Page::Music)) && this.calendar.is_none();
                this.panorama.replace(
                    art.0.clone(),
                    visible
                        && this.appearance.read(cx).music_layout
                            == crate::appearance::MusicLayout::Panorama,
                    cx,
                );
                if visible {
                    cx.notify();
                }
            },
        )
        .detach();
        let mut notch = Self {
            palette: style.0,
            theme_transition: super::palette::ThemeTransition::new(style.0),
            width,
            height,
            compact_size,
            edge,
            hovered: false,
            floating_hover: false,
            last_resting_minimal: always_minimal,
            keyboard_open: false,
            keyboard_activation: None,
            height_preview: None,
            suppress_hover: false,
            hotkeys,
            shortcut_retry: None,
            playback_started: None,
            reactive_wave: ReactiveWave::default(),
            sample_audio_peak: false,
            always_minimal,
            idle_since: None,
            mode,
            selection: PanelSelection {
                page,
                ..Default::default()
            },
            target_size: (width, height),
            animation: None,
            closing_panel: None,
            page_switch: None,
            hover_timer: None,
            status: None,
            volume_stretch: 0.0,
            placement: Default::default(),
            reposition: None,
            nav_hint: Default::default(),
            displays,
            cursor_display,
            _placement_watch: placement_watch,
            playback_watch: None,
            _volume_watch: volume_watch,
            _notification_watch: notification_watch,
            preview_timeout: None,
            preview_toast: None,
            next_preview: None,
            shown_preview: None,
            opening_notification: false,

            clock,
            ambient: None,
            calendar: None,
            music_player,
            panorama: Default::default(),
            prayer_schedule: None,
            prayer_refresh: None,
            prayer_reminders,
            prayer_banner: None,
            pomodoro: Pomodoro::default(),
            timer: timer::Countdown::new(cx),
            shelf,
            clipboard,
            gifs: gifs::Picker::new(cx),
            tasks: tasks::TaskPanel::new(cx),
            notes: notes::Notes::new(cx),
            screen_time: screen_time::ScreenTime::default(),
            flyout: None,
            search: search::Search::new(cx),
            controls: Default::default(),
            meter: Default::default(),
            meter_strip: None,
            fps_unavailable: cx.new(|_| false),
            task_manager: task_manager::TaskManager::default(),
            list_images: ListImages::default(),
            volume_feedback: VolumeFeedback::default(),
            volume_drag: None,
            volume_request: None,
            volume_hovered: false,
            brightness_feedback: BrightnessFeedback::default(),
            brightness_control,
            brightness_drag: None,
            brightness_pending: None,
            brightness_hovered: false,
            volume_keys: VolumeKeyWatch::start()
                .inspect_err(|error| {
                    crate::diagnostic_error!("Failed to watch volume keys: {error}")
                })
                .ok(),
            notifications: Notifications::new(access),
            appearance,
            updates,
            last_update_notice: None,
            update_banner_until: None,
            settings_window: None,
        };
        notch
            .pomodoro
            .set_enabled(notch.appearance.read(cx).page_visible(Page::Pomodoro));
        notch.sync_shortcut_retry(cx);
        notch.sync_music(cx);
        notch.sync_screen_time(cx);
        notch.update_idle_start(cx);
        notch.sync_prayer_refresh(cx);
        notch.sync_placement(window, cx);
        notch.sync_meter(cx);
        notch
    }

    fn sync_shortcut_retry(&mut self, cx: &mut Context<Self>) {
        if !self.hotkeys.pending(self.appearance.read(cx).shortcuts) {
            self.shortcut_retry = None;
        } else if self.shortcut_retry.is_none() {
            self.shortcut_retry = Some(cx.spawn(async |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    if this
                        .update(cx, |n, cx| {
                            let bindings = n.appearance.read(cx).shortcuts;
                            if n.hotkeys.retry(bindings) {
                                if let Some(handle) = n.settings_window {
                                    let _ = handle.update(cx, |_, _, cx| cx.notify());
                                }
                                n.sync_shortcut_retry(cx);
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
    }

    fn toggle_meter(&mut self, cx: &mut Context<Self>) {
        if let Err(err) = super::settings::update_settings(
            &self.appearance,
            |s| s.meter.enabled = !s.meter.enabled,
            cx,
        ) {
            crate::diagnostic_error!("Failed to save FPS meter setting: {err}");
        }
    }

    fn start_snip(&self, fullscreen: bool, cx: &mut Context<Self>) {
        self.run_snip(fullscreen, None, cx);
    }

    fn snip_from_notch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let visibility = match crate::windows::window::CaptureVisibility::hide(window) {
            Ok(Some(visibility)) => visibility,
            Ok(None) => return,
            Err(error) => {
                crate::diagnostic_error!("Could not hide the notch for HexSnip: {error}");
                return;
            }
        };
        self.dismiss_notch(window, cx);
        self.animation = None;
        self.closing_panel = None;
        self.target_size = self
            .edge
            .axes(self.resting_size(self.mode == Mode::Collapsed));
        (self.width, self.height) = self.target_size;
        self.sync_placement(window, cx);
        self.run_snip(false, Some(visibility), cx);
    }

    fn run_snip(
        &self,
        fullscreen: bool,
        mut visibility: Option<crate::windows::window::CaptureVisibility>,
        cx: &mut Context<Self>,
    ) {
        use crate::windows::snip::{self, Request};
        let settings = self.appearance.read(cx);
        let requests = snip::start(
            settings.background,
            settings.corners,
            settings.page_visible(Page::FileShelf),
            fullscreen,
            visibility.is_some(),
        );
        cx.spawn(async move |this, cx| {
            while let Ok(request) = requests.recv().await {
                if this
                    .update(cx, |notch, cx| match request {
                        Request::Settings(resume) => {
                            notch.open_settings_page(Some(SettingsPage::Snip), cx);
                            // open_settings_page defers window creation until after this update.
                            let owner = cx.weak_entity();
                            cx.defer(move |cx| {
                                if let Ok(Some(handle)) =
                                    owner.read_with(cx, |notch, _| notch.settings_window)
                                {
                                    let _ = handle.update(cx, |_, _, cx| {
                                        cx.on_release(move |_, _| drop(resume)).detach();
                                    });
                                }
                            });
                        }
                        Request::Shelf(path) => notch.add_to_shelf(vec![path], cx),
                        Request::CaptureClosed => drop(visibility.take()),
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn shortcut(&mut self, key: Shortcut, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(handle) = self.settings_window
            && handle
                .update(cx, |v, w, cx| v.capture_registered(key, w, cx))
                .unwrap_or(false)
        {
            return;
        }
        if matches!(key, Shortcut::Snip | Shortcut::SnipFullscreen) {
            self.start_snip(key == Shortcut::SnipFullscreen, cx);
            return;
        }
        if key == Shortcut::Meter {
            self.toggle_meter(cx);
            return;
        }
        if matches!(key, Shortcut::MeterInclude | Shortcut::MeterExclude) {
            if let Some(path) = crate::windows::meter::foreground_executable()
                && let Err(err) = super::settings::update_settings(
                    &self.appearance,
                    |s| s.meter_games.set(path, key == Shortcut::MeterInclude),
                    cx,
                )
            {
                crate::diagnostic_error!("Failed to save game detection rule: {err}");
            }
            return;
        }
        if self.shelf.incoming.is_some()
            || self.shelf.dragging
            || self.gifs.dragging
            || self.clipboard.dragging.is_some()
        {
            return;
        }
        if key == Shortcut::Minimal {
            if let Err(error) = super::settings::update_settings(
                &self.appearance,
                |settings| settings.always_minimal = !settings.always_minimal,
                cx,
            ) {
                crate::diagnostic_error!("Failed to save minimal mode: {error}");
            }
            return;
        }
        if self.mode.closes_with_shortcut(key, self.calendar.is_some()) {
            self.dismiss_notch(window, cx);
            return;
        }
        if let Some(page) = shortcut_page(key) {
            if !self.appearance.read(cx).page_visible(page) {
                return;
            }
            self.selection.select_page(page);
        }
        self.update_banner_until = None;
        self.clipboard.dismissed = false;
        self.hovered = true;
        self.keyboard_open = true;
        self.suppress_hover = false;
        self.hover_timer = None;
        self.closing_panel = None;
        match key {
            Shortcut::Next => self.switch_page(PageDirection::Right, cx),
            Shortcut::Previous => self.switch_page(PageDirection::Left, cx),
            Shortcut::Music | Shortcut::Search | Shortcut::Clipboard | Shortcut::Gifs
                if self.calendar.is_none() && matches!(self.mode, Mode::Expanded(Some(_))) =>
            {
                if let Some(page) = shortcut_page(key) {
                    self.select_notch_page(page, cx);
                }
            }
            _ => {
                self.page_switch = None;
                self.calendar = None;
                self.set_mode(self.hover_mode(), cx);
                if key == Shortcut::Calendar && self.calendar.is_none() {
                    self.toggle_calendar(cx);
                }
            }
        }
        if !matches!(key, Shortcut::Next | Shortcut::Previous)
            || (self.mode == Mode::Expanded(Some(Page::Search)) && self.calendar.is_none())
        {
            self.request_keyboard_activation(window, cx);
        }
        match key {
            Shortcut::Search => self
                .search
                .input
                .update(cx, |input, cx| input.focus_field(window, cx)),
            Shortcut::Gifs => self
                .gifs
                .input
                .update(cx, |input, cx| input.focus_field(window, cx)),
            Shortcut::Clipboard => self
                .clipboard
                .search
                .update(cx, |input, cx| input.focus_field(window, cx)),
            _ => window.blur(cx),
        }
        cx.notify();
    }

    fn request_keyboard_activation(&mut self, window: &Window, cx: &mut Context<Self>) {
        if self.keyboard_activation.is_some() {
            return;
        }
        if let Some(watch) = &self.clipboard.watch {
            watch.remember_foreground();
        }
        self.hotkeys.remember_focus();
        let hotkeys = self.hotkeys.clone();
        let handle = window.window_handle();
        self.keyboard_activation = Some(cx.spawn(async move |this, cx| {
            let wants_focus = |notch: &Notch, _: &App| {
                notch.keyboard_open && matches!(notch.mode, Mode::Expanded(_) | Mode::Notifications)
            };
            if this.read_with(cx, wants_focus).unwrap_or(false) && !hotkeys.activate_without_input()
            {
                // GPUI's fallback sends a synthetic Alt press and release. Delay
                // that fallback if Alt is down so a held shortcut can continue
                // switching pages without losing its modifier.
                let executor = cx.background_executor().clone();
                while Hotkeys::alt_is_down() && this.read_with(cx, wants_focus).unwrap_or(false) {
                    executor.timer(Duration::from_millis(30)).await;
                }
                if this.read_with(cx, wants_focus).unwrap_or(false)
                    && !hotkeys.activate_without_input()
                {
                    let _ = handle.update(cx, |_, window, _| window.activate_window());
                }
            }
            let _ = this.update(cx, |notch, _| notch.keyboard_activation = None);
        }));
    }

    fn dismiss_notch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .mode
            .closes_with_shortcut(Shortcut::Shrink, self.calendar.is_some())
            || self.shelf.incoming.is_some()
            || self.shelf.dragging
            || self.gifs.dragging
            || self.clipboard.dragging.is_some()
        {
            return;
        }
        self.keyboard_open = false;
        self.keyboard_activation = None;
        self.suppress_hover = true;
        self.hovered = false;
        self.hover_timer = None;
        self.page_switch = None;
        self.hotkeys.set_escape_enabled(false);
        window.blur(cx);
        self.hotkeys.restore_focus();
        self.set_mode(self.hover_mode(), cx);
        cx.notify();
    }

    fn track_hover(&mut self, inside: bool, now: Instant, cx: &mut Context<Self>) {
        let timing = self.appearance.read(cx).animation;
        let delay = if !self.hovered
            && inside
            && !self.keyboard_open
            && matches!(self.mode, Mode::Compact | Mode::Collapsed)
        {
            timing.hover_ms.min(1000)
        } else if self.hovered
            && !inside
            && matches!(self.mode, Mode::Expanded(_) | Mode::Notifications)
        {
            timing.leave_ms.min(2000)
        } else {
            0
        };
        if delay > 0 {
            let delay = Duration::from_millis(delay.into());
            // Wake the renderer even when the mouse stays still. Recheck the pointer
            // on that frame so a return before the deadline cancels the collapse.
            let (deadline, _) = self.hover_timer.get_or_insert_with(|| {
                let wake = cx.spawn(async move |notch, cx| {
                    cx.background_executor().timer(delay).await;
                    let _ = notch.update(cx, |_, cx| cx.notify());
                });
                (now + delay, wake)
            });
            if now < *deadline {
                return;
            }
        }
        self.hover_timer = None;
        self.hovered = inside;
    }

    fn hover_mode(&self) -> Mode {
        self.selection.hover_mode(self.hovered, self.always_minimal)
    }

    pub(in crate::ui) fn preview_page_height(&mut self, page: Page, cx: &mut Context<Self>) {
        self.height_preview = Some(page);
        self.selection.select_page(page);
        self.calendar = None;
        self.keyboard_open = true;
        self.hovered = true;
        self.suppress_hover = false;
        self.page_switch = None;
        self.set_mode(Mode::Expanded(Some(page)), cx);
        cx.notify();
    }

    pub(in crate::ui) fn end_page_height_preview(&mut self, cx: &mut Context<Self>) {
        if self.height_preview.take().is_some() {
            self.keyboard_open = false;
            self.hovered = false;
            self.suppress_hover = true;
            self.hover_timer = None;
            let settings = self.appearance.read(cx);
            if self
                .selection
                .page
                .is_some_and(|page| !settings.page_visible(page))
            {
                self.selection.page = settings.visible_pages().next();
            }
            self.set_mode(self.hover_mode(), cx);
        }
    }

    // Convert the meter's upright screen dimensions to span and depth along the edge.
    fn resting_size(&self, minimal: bool) -> (f32, f32) {
        if let Some(strip) = &self.meter_strip {
            self.edge.axes(strip.size)
        } else if minimal {
            COLLAPSED_SIZE
        } else {
            self.compact_size
        }
    }

    fn floating_gap_hover(&self, window: &Window, cx: &App) -> bool {
        let settings = self.appearance.read(cx);
        if !settings.layout.floating || settings.gap() == 0 || self.flyout.is_some() {
            return false;
        }
        let width = match self.mode {
            Mode::Collapsed | Mode::Compact => self.resting_size(self.mode == Mode::Collapsed).0,
            Mode::Expanded(_) | Mode::Notifications => {
                // Keep the hover bridge the same width as the notch that opened.
                self.resting_size(settings.always_minimal || self.last_resting_minimal)
                    .0
            }
            Mode::Preview(_) => return false,
        };
        crate::windows::window::cursor_in_notch_gap(window, width, self.edge)
    }

    fn resting_notch_settled(&self) -> bool {
        let resting_size = match self.mode {
            Mode::Collapsed | Mode::Compact => self.resting_size(self.mode == Mode::Collapsed),
            _ => return false,
        };
        let resting_size = self.edge.axes(resting_size);
        self.animation.is_none()
            && self.target_size == resting_size
            && (self.width, self.height) == resting_size
    }

    fn level_hud_allowed(&self) -> bool {
        matches!(self.mode, Mode::Compact | Mode::Collapsed)
            && self.calendar.is_none()
            && self.closing_panel.is_none()
    }

    fn dismiss_level_huds(&mut self) {
        self.volume_feedback.dismiss();
        self.volume_drag = None;
        self.volume_hovered = false;
        self.brightness_drag = None;
        self.brightness_hovered = false;
        if self
            .status
            .as_ref()
            .is_some_and(|(event, _)| event.brightness().is_some())
        {
            self.status = None;
        }
    }

    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        let mode = if self.shelf.incoming.is_some() {
            Mode::Expanded(Some(Page::FileShelf))
        } else if self.always_minimal && !(self.hovered && mode == Mode::Notifications) {
            self.hover_mode()
        } else {
            mode
        };
        if self.mode == mode {
            return;
        }
        self.shelf.preview = None;
        // Capture the editor on hover expansion, before a click on any
        // navigation icon can activate the notch.
        if matches!(mode, Mode::Expanded(_) | Mode::Notifications)
            && !matches!(self.mode, Mode::Expanded(_) | Mode::Notifications)
            && let Some(watch) = &self.clipboard.watch
        {
            watch.remember_foreground();
        }
        self.nav_hint = Default::default();
        if self
            .height_preview
            .is_some_and(|page| mode != Mode::Expanded(Some(page)))
        {
            self.height_preview = None;
        }
        if mode == Mode::Expanded(Some(Page::Search)) {
            self.search
                .input
                .update(cx, |input, cx| input.select_all(cx));
        }
        if mode != Mode::Expanded(Some(Page::Search)) {
            self.search.wheel.cancel();
        }
        if mode != Mode::Expanded(Some(Page::Clipboard)) {
            self.close_clipboard_tips(cx);
            self.clipboard.wheel.cancel();
            self.clipboard.gesture = None;
            self.clipboard.paste_task = None;
        }
        if mode != Mode::Expanded(Some(Page::FileShelf)) {
            self.close_shelf_tips(cx);
        }
        let music_visible = mode == Mode::Expanded(Some(Page::Music));
        if (self.mode == Mode::Expanded(Some(Page::Music))) != music_visible {
            self.music_player
                .update(cx, |player, cx| player.set_visible(music_visible, cx));
        }
        let outgoing = self.closing_panel.unwrap_or(ClosingPanel {
            mode: self.mode,
            calendar: self.calendar,
        });
        self.closing_panel = match mode {
            Mode::Compact | Mode::Collapsed
                if matches!(outgoing.mode, Mode::Expanded(_) | Mode::Notifications) =>
            {
                Some(outgoing)
            }
            Mode::Expanded(_) | Mode::Notifications
                if outgoing.mode == Mode::Notifications || outgoing.calendar.is_some() =>
            {
                Some(outgoing)
            }
            _ => None,
        };
        self.calendar = self
            .selection
            .transition_calendar(self.mode, mode, self.calendar);
        if mode == Mode::Notifications && self.calendar.is_none() {
            self.notifications.mark_read();
        }
        if matches!(mode, Mode::Compact | Mode::Collapsed) {
            self.last_resting_minimal = mode == Mode::Collapsed;
        }
        self.mode = mode;
        self.sync_search_input(cx);
        self.sync_gifs(cx);
        if !self.level_hud_allowed() {
            self.dismiss_level_huds();
        }
        if !matches!(mode, Mode::Expanded(_) | Mode::Notifications) {
            self.keyboard_open = false;
            self.keyboard_activation = None;
            self.hotkeys.restore_focus();
        }
        if mode == Mode::Expanded(Some(Page::Clipboard)) && self.calendar.is_none() {
            self.clipboard_opened(cx);
        }
        if mode != Mode::Compact {
            self.reactive_wave = ReactiveWave::default();
        }
        self.sync_prayer_refresh(cx);
        self.notes
            .set_open(mode == Mode::Expanded(Some(Page::Notes)), cx);
        if mode != Mode::Expanded(Some(Page::Tasks)) {
            self.tasks.close();
        }
        if mode != Mode::Expanded(Some(Page::Pomodoro)) {
            self.close_pomodoro_menu(cx);
        }
        if !matches!(mode, Mode::Expanded(_)) && self.closing_panel.is_none() {
            self.page_switch = None;
        }
        if !matches!(mode, Mode::Expanded(_) | Mode::Notifications) {
            self.hover_timer = None;
        }
        if !matches!(mode, Mode::Preview(_)) {
            self.preview_timeout = None;
            self.preview_toast = None;
            self.next_preview = None;
        }
        self.update_idle_start(cx);
        cx.notify();
    }

    fn sync_music(&mut self, cx: &mut Context<Self>) {
        let enabled = self.appearance.read(cx).page_visible(Page::Music);
        if self.playback_watch.is_some() == enabled {
            return;
        }
        if !enabled {
            self.playback_watch = None;
            self.playback_started = None;
            self.reactive_wave = Default::default();
            self.music_player.update(cx, |player, cx| player.unload(cx));
            return;
        }
        let playback_watch = cx.spawn(async move |this, cx| {
            let mut manager = None;
            loop {
                if manager.is_none() {
                    manager = SessionManager::connect().await;
                }
                let playing = manager.as_ref().is_some_and(SessionManager::is_playing);
                if this
                    .update(cx, |notch, cx| {
                        if notch.playback_started.is_some() != playing {
                            notch.playback_started = playing.then(Instant::now);
                            notch.reactive_wave = ReactiveWave::default();
                            cx.notify();
                        }
                        notch.sync_idle_policy(cx);
                    })
                    .is_err()
                {
                    break;
                }
                let interval = if manager.is_some() {
                    PLAYBACK_POLL_INTERVAL
                } else {
                    Duration::from_secs(1)
                };
                cx.background_executor().timer(interval).await;
            }
        });
        self.playback_watch = Some(playback_watch);
    }

    fn sync_prayer_settings(&mut self, cx: &mut Context<Self>) {
        let settings = self.appearance.read(cx);
        if !settings.page_visible(Page::PrayerTimes) {
            self.prayer_schedule = None;
            self.prayer_refresh = None;
            self.prayer_banner = None;
            self.prayer_reminders =
                PrayerReminders::new(settings.prayer_city_id, Default::default(), Utc::now());
            return;
        }
        if self.prayer_reminders.configure(
            settings.prayer_city_id,
            settings.prayer_reminders,
            Utc::now(),
        ) {
            self.prayer_banner = None;
            self.sync_prayer_refresh(cx);
        }
    }

    fn sync_prayer_refresh(&mut self, cx: &mut Context<Self>) {
        let settings = self.appearance.read(cx);
        let needed = settings.page_visible(Page::PrayerTimes)
            && (self.mode == Mode::Expanded(Some(Page::PrayerTimes))
                || settings.prayer_reminders.enabled());
        if needed == self.prayer_refresh.is_some() {
            return;
        }
        self.prayer_refresh = needed.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    if this
                        .update(cx, |notch, cx| notch.refresh_prayers(Utc::now(), cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
    }

    fn update_prayer_schedule(
        &mut self,
        city_id: u32,
        calculation: PrayerCalculation,
        now: DateTime<Utc>,
    ) {
        if !self
            .prayer_schedule
            .as_ref()
            .is_some_and(|schedule| schedule.is_current(city_id, calculation, now))
        {
            self.prayer_schedule = Some(Schedule::new(city(city_id), calculation, now));
        }
    }

    fn refresh_prayers(&mut self, now: DateTime<Utc>, cx: &mut Context<Self>) {
        let instant = Instant::now();
        let expired = self
            .prayer_banner
            .is_some_and(|(_, until)| instant >= until);
        if expired {
            self.prayer_banner = None;
        }

        let settings = self.appearance.read(cx);
        if settings.prayer_reminders.enabled() {
            self.update_prayer_schedule(settings.prayer_city_id, settings.prayer_calculation, now);
            if let Some(schedule) = &self.prayer_schedule
                && let Some(reminder) = self.prayer_reminders.check(schedule, now)
            {
                play_alert_sound(AlertSound::Prayer, &settings.notification_sounds);
                self.prayer_banner = Some((reminder, instant + Duration::from_secs(4)));
                cx.notify();
                return;
            }
        }

        if expired || self.mode == Mode::Expanded(Some(Page::PrayerTimes)) {
            cx.notify();
        }
    }

    fn update_idle_start(&mut self, cx: &App) {
        if self.mode == Mode::Compact
            && !self.hovered
            && self.playback_started.is_none()
            && !self.pomodoro.in_cycle()
            && !self.timer.running()
            && !self.timer.awaiting_dismissal()
            && self.appearance.read(cx).auto_minimal
        {
            self.idle_since.get_or_insert_with(Instant::now);
        } else {
            self.idle_since = None;
        }
    }

    fn sync_idle_policy(&mut self, cx: &mut Context<Self>) {
        let settings = self.appearance.read(cx);
        let was_always_minimal = self.always_minimal;
        self.always_minimal = settings.always_minimal;
        let auto_minimal = settings.auto_minimal;
        let delay = Duration::from_secs(settings.idle_collapse_seconds().into());

        if self.always_minimal {
            // Apply the preference to the current panel, including when it changes in Settings.
            self.set_mode(self.mode, cx);
            return;
        }

        if self.mode == Mode::Collapsed
            && (was_always_minimal
                || !auto_minimal
                || self.playback_started.is_some()
                || self.pomodoro.in_cycle()
                || self.timer.running()
                || self.timer.awaiting_dismissal())
        {
            self.set_mode(self.hover_mode(), cx);
        }

        self.update_idle_start(cx);
        if self
            .idle_since
            .is_some_and(|since| since.elapsed() >= delay)
        {
            self.set_mode(Mode::Collapsed, cx);
        }
    }

    fn toggle_notifications(&mut self, cx: &mut Context<Self>) {
        self.selection.notifications = self.mode != Mode::Notifications;
        if self.mode == Mode::Notifications {
            self.set_mode(self.hover_mode(), cx);
        } else {
            self.notifications.open();
            self.set_mode(Mode::Notifications, cx);
        }
    }

    fn toggle_calendar(&mut self, cx: &mut Context<Self>) {
        self.close_pomodoro_menu(cx);
        let outgoing_calendar = self.calendar.take();
        self.closing_panel = outgoing_calendar.map(|calendar| ClosingPanel {
            mode: self.mode,
            calendar: Some(calendar),
        });
        if outgoing_calendar.is_some() {
            if self.mode == Mode::Notifications {
                self.notifications.mark_read();
            }
        } else {
            self.calendar = Some(Calendar::default());
            self.tasks.open_calendar();
        }
        self.sync_search_input(cx);
        self.sync_gifs(cx);
        cx.notify();
    }

    fn date_label(&self, today: NaiveDate, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("notch-date")
            .child(today.format("%A, %d %b").to_string())
            .when(
                self.page_switch.is_none()
                    && matches!(self.mode, Mode::Expanded(_) | Mode::Notifications),
                |date| {
                    date.cursor_pointer()
                        .hover(|style| style.text_color(rgb(0xba9cff)))
                        .on_press(cx.listener(|notch, _, _, cx| notch.toggle_calendar(cx)))
                },
            )
    }

    fn page_arrow(
        &self,
        direction: PageDirection,
        opacity: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let left = matches!(direction, PageDirection::Left);
        let dock = self.appearance.read(cx).dock_edge();
        let icon = match (self.edge.vertical(), left) {
            (false, true) => "arrow-left.svg",
            (false, false) => "arrow-right.svg",
            (true, true) => "arrow-up.svg",
            (true, false) => "arrow-down.svg",
        };
        let bottom = self.flyout.is_none() && dock == Edge::Bottom;
        let adjacent = self.flyout.is_none()
            && ((left && dock == Edge::Left) || (!left && dock == Edge::Right));
        let inset = px(14. + if adjacent { SIDE_DOCK } else { 0. });
        let margin = px((HEADER_HEIGHT - 24.) / 2.);
        let theme = self.palette;
        div()
            .id(icon)
            .absolute()
            .when(!bottom, |d| d.top(margin))
            .when(bottom, |d| d.bottom(margin))
            .when(left, |d| d.left(inset))
            .when(!left, |d| d.right(inset))
            .w(px(34.))
            .h(px(24.))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(theme.control))
            .opacity(opacity)
            .cursor_pointer()
            .hover(|d| d.bg(rgb(theme.hover)))
            .child(theme.icon(icon, 17.))
            .on_press(cx.listener(move |this, _, _, cx| this.switch_page(direction, cx)))
    }

    fn open_notification_app(&mut self, key: ToastKey, cx: &mut Context<Self>) {
        if self.opening_notification {
            return;
        }
        let Some(toast) = self.notifications.find(key).cloned() else {
            if self.mode == Mode::Preview(key) {
                self.finish_preview(cx);
            }
            return;
        };
        if self.mode == Mode::Preview(key) && self.preview_toast.as_ref() != Some(&toast) {
            self.finish_preview(cx);
            return;
        }
        if toast.app_id.is_empty() {
            if self.mode == Mode::Preview(key) {
                self.toggle_notifications(cx);
            }
            return;
        }
        self.opening_notification = true;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = open_notification(toast, &executor).await;
            let _ = this.update(cx, |this, cx| {
                this.opening_notification = false;
                match result {
                    Ok(OpenOutcome::Cancelled) => {}
                    Ok(OpenOutcome::Stale) => {
                        if this.mode == Mode::Preview(key) {
                            this.finish_preview(cx);
                        }
                        this.notifications.action_error =
                            Some((key, "This notification is no longer available."));
                        cx.notify();
                    }
                    Ok(outcome) => {
                        if outcome == OpenOutcome::AppOnly {
                            crate::diagnostic_error!(
                                "Opened only the source app. Notification action unavailable."
                            );
                        }
                        if this.mode == Mode::Preview(key) {
                            this.finish_preview(cx);
                        } else if this.mode == Mode::Notifications {
                            this.set_mode(Mode::Compact, cx);
                        }
                    }
                    Err(error) => {
                        crate::diagnostic_error!(
                            "Failed to open the notification's source app: {error}"
                        );
                        this.notifications.action_error =
                            Some((key, "Windows couldn’t open this app."));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    fn dismiss_notification(&mut self, key: ToastKey, cx: &mut Context<Self>) {
        if self.notifications.find(key).is_none() {
            if self.mode == Mode::Preview(key) {
                self.finish_preview(cx);
            }
            return;
        }
        let Ok(listener) = Listener::connect() else {
            return;
        };
        match listener.dismiss(key) {
            Ok(()) => {
                self.notifications.dismiss(key);
                if self.mode == Mode::Preview(key) {
                    self.finish_preview(cx);
                }
            }
            Err(error) => {
                crate::diagnostic_error!("Failed to dismiss a Windows notification: {error}");
                self.notifications.action_error =
                    Some((key, "Windows couldn’t dismiss this notification."));
            }
        }
        cx.notify();
    }

    fn show_preview(&mut self, toast: Toast, cx: &mut Context<Self>) {
        self.set_mode(Mode::Preview(toast.key), cx);
        self.preview_toast = Some(toast);
        self.preview_timeout = None;
    }

    fn finish_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.next_preview.take()
            && !self.pomodoro.awaiting_choice()
            && !self.timer.awaiting_dismissal()
            && self.prayer_banner.is_none()
        {
            self.show_preview(next, cx);
        } else {
            self.set_mode(self.hover_mode(), cx);
        }
    }

    fn hold_preview(&mut self, duration: Duration, cx: &mut Context<Self>) {
        if let Mode::Preview(key) = self.mode
            && self.animation.is_none()
            && self.preview_timeout.is_none()
        {
            // Give the notification its full reading time after the notch has opened.
            let duration = duration.max(MIN_PREVIEW_TIME);
            self.preview_timeout = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(duration).await;
                let _ = this.update(cx, |notch, cx| {
                    if notch.mode == Mode::Preview(key) {
                        notch.finish_preview(cx);
                    }
                });
            }));
        }
    }

    fn clear_notifications(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Notifications || !self.notifications.can_clear() {
            return;
        }
        let keys = self.notifications.begin_clear();
        cx.spawn(async move |this, cx| {
            let requested = keys.clone();
            let result = cx
                .background_executor()
                .spawn(async move { Listener::clear_all(keys) })
                .await;
            let _ = this.update(cx, |notch, cx| {
                match result {
                    Ok(cleared) => {
                        notch
                            .notifications
                            .finish_clear(&requested, &cleared, Instant::now())
                    }
                    Err(error) => {
                        crate::diagnostic_error!("Failed to clear Windows notifications: {error}");
                        notch.notifications.clearing = false;
                        notch.notifications.clear_failed = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_notification_access(&mut self, cx: &mut Context<Self>) {
        if self.notifications.requesting {
            return;
        }
        self.notifications.requesting = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let access = match Listener::connect() {
                Ok(listener) => listener.request_access().await,
                Err(access) => access,
            };
            let _ = this.update(cx, |notch, cx| {
                notch.notifications.requesting = false;
                notch.sync_notifications(access, None, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn sync_notifications(
        &mut self,
        access: Access,
        snapshot: Option<Snapshot>,
        cx: &mut Context<Self>,
    ) {
        let access_changed = self
            .notifications
            .set_access(access, |image| cx.drop_image(image, None));
        if let Some(snapshot) = snapshot {
            self.sync_notification_artwork(&snapshot.toasts, cx);
            let (changed, newest) = self.notifications.sync(
                snapshot.toasts,
                self.mode == Mode::Notifications && self.calendar.is_none(),
            );
            self.sync_notification_icons(snapshot.apps, cx);

            if newest.is_some() {
                play_alert_sound(
                    AlertSound::Notification,
                    &self.appearance.read(cx).notification_sounds,
                );
            }
            if let Some(key) = newest
                && self.appearance.read(cx).popups.notifications
                && !self.always_minimal
                && !self.pomodoro.awaiting_choice()
                && !self.timer.awaiting_dismissal()
                && self.prayer_banner.is_none()
                && matches!(
                    self.mode,
                    Mode::Compact | Mode::Collapsed | Mode::Preview(_)
                )
                && let Some(toast) = self.notifications.find(key).cloned()
            {
                if matches!(self.mode, Mode::Preview(_)) {
                    self.next_preview = Some(toast);
                } else {
                    self.show_preview(toast, cx);
                }
            }
            if changed {
                cx.notify();
            }
        }

        if access != Access::Allowed && matches!(self.mode, Mode::Preview(_)) {
            self.shown_preview = None;
            self.set_mode(self.hover_mode(), cx);
        }
        if access_changed {
            cx.notify();
        }
    }

    fn sync_notification_artwork(&mut self, toasts: &[Toast], cx: &mut Context<Self>) {
        let keys: HashSet<_> = toasts.iter().map(|toast| toast.key).collect();
        let preview_key = self.shown_preview.as_ref().map(|preview| preview.toast.key);
        let active_key = self.preview_toast.as_ref().map(|toast| toast.key);
        let next_key = self.next_preview.as_ref().map(|toast| toast.key);
        let clearing = self.notifications.is_clearing();
        self.notifications.artwork.retain(|key, image| {
            if clearing
                || [preview_key, active_key, next_key].contains(&Some(*key))
                || keys.contains(key)
            {
                return true;
            }
            if let Some(image) = image.take() {
                cx.drop_image(image, None);
            }
            false
        });

        let pending: Vec<_> = toasts
            .iter()
            .filter(|toast| !self.notifications.artwork.contains_key(&toast.key))
            .cloned()
            .collect();
        if pending.is_empty() {
            return;
        }
        self.notifications
            .artwork
            .extend(pending.iter().map(|toast| (toast.key, None)));
        cx.spawn(async move |this, cx| {
            let images = cx
                .background_executor()
                .spawn(async move {
                    read_artwork(&pending)
                        .map(|images| {
                            images
                                .filter_map(|(key, bytes)| Some((key, render_artwork(&bytes)?)))
                                .collect::<Vec<_>>()
                        })
                        .ok_or(pending)
                })
                .await;
            let _ = this.update(cx, |notch, cx| match images {
                Ok(images) => {
                    for (key, image) in images {
                        if let Some(slot) = notch.notifications.artwork.get_mut(&key) {
                            *slot = Some(image);
                            cx.notify();
                        }
                    }
                }
                Err(pending) => {
                    for toast in pending {
                        notch.notifications.artwork.remove(&toast.key);
                    }
                }
            });
        })
        .detach();
    }

    fn sync_notification_icons(
        &mut self,
        apps: std::collections::HashMap<
            String,
            Option<::windows::ApplicationModel::AppDisplayInfo>,
        >,
        cx: &mut Context<Self>,
    ) {
        let preview_app = self
            .shown_preview
            .as_ref()
            .map(|preview| &preview.toast.app_id);
        let active_app = self.preview_toast.as_ref().map(|toast| &toast.app_id);
        let next_app = self.next_preview.as_ref().map(|toast| &toast.app_id);
        let clearing = self.notifications.is_clearing();
        self.notifications.icons.retain(|id, icon| {
            if clearing
                || [preview_app, active_app, next_app].contains(&Some(id))
                || apps.contains_key(id)
            {
                return true;
            }
            if let Some(image) = icon.take() {
                cx.drop_image(image.image, None);
            }
            false
        });

        for (id, app) in apps {
            if self.notifications.icons.contains_key(&id) {
                continue;
            }
            self.notifications.icons.insert(id.clone(), None);
            cx.spawn(async move |this, cx| {
                let logo = match app {
                    Some(app) => read_icon(app).await,
                    None => None,
                };
                let (id, icon) = cx
                    .background_executor()
                    .spawn(async move {
                        let icon = logo
                            .as_deref()
                            .and_then(render_notification_icon)
                            .or_else(|| render_notification_icon(&read_registered_icon(&id)?))
                            .or_else(|| render_notification_icon_pixels(&read_shell_icon(&id)?));
                        (id, icon)
                    })
                    .await;
                let _ = this.update(cx, |notch, cx| {
                    if let Some(entry) = notch.notifications.icons.get_mut(&id) {
                        *entry = icon;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    fn refresh_cursor_display(&mut self, cx: &App) -> bool {
        // Keep the source on its display while the pointer visits a drop target.
        if self.clipboard.dragging.is_some() || self.gifs.dragging {
            return false;
        }
        let display = self
            .appearance
            .read(cx)
            .follows_mouse()
            .then(cursor_monitor)
            .flatten();
        std::mem::replace(&mut self.cursor_display, display) != display
    }

    pub(super) fn preview_meter(&mut self, cx: &App) {
        let settings = self.appearance.read(cx);
        if settings.meter.enabled
            && let Some(m) = self.placement_monitor(settings).cloned()
        {
            self.meter.preview(settings.meter, &m)
        }
    }

    fn sync_meter(&mut self, cx: &mut Context<Self>) {
        if let Some(position) = self.meter.take_position()
            && let Err(err) = super::settings::update_settings(
                &self.appearance,
                |s| s.meter.set_position(position),
                cx,
            )
        {
            crate::diagnostic_error!("Failed to save FPS meter position: {err}");
        }
        let settings = self.appearance.read(cx);
        if !settings.meter.enabled && !self.meter.active() && self.meter_strip.is_none() {
            return;
        }
        let monitor = self.placement_monitor(settings).cloned();
        let strip = self
            .meter
            .sync_with_rules(settings.meter, &settings.meter_games, monitor.as_ref())
            .map(|values| {
                let available = monitor.as_ref().map_or(MAX_OPEN_WIDTH as f32, |m| {
                    f32::from(self.edge.dimensions(m.work_area.size).width) - 24.
                });
                MeterStrip::new(
                    settings.meter,
                    values,
                    settings.layout,
                    self.edge,
                    available,
                )
            });
        // Compare displayed text so sub-digit changes don't invalidate the notch.
        if strip != self.meter_strip {
            self.meter_strip = strip;
            if matches!(self.mode, Mode::Compact | Mode::Collapsed) && self.flyout.is_none() {
                cx.notify();
            }
        }
        let unavailable = self.meter.unavailable();
        if *self.fps_unavailable.read(cx) != unavailable {
            self.fps_unavailable.update(cx, |status, cx| {
                *status = unavailable;
                cx.notify()
            });
        }
    }

    fn placement_monitor(&self, settings: &AppearanceSettings) -> Option<&Monitor> {
        placement_monitor(
            &self.displays,
            settings.monitor.as_deref(),
            self.cursor_display,
        )
    }

    fn sync_placement(&self, window: &Window, cx: &App) {
        if window.window_handle().downcast::<Self>().is_none() {
            return;
        }
        let settings = self.appearance.read(cx);
        let Some(monitor) = self.placement_monitor(settings) else {
            return;
        };
        let mut surface = Self::surface_size(
            self.compact_size.1,
            monitor.work_area.size,
            settings.flyout_search || self.flyout.is_some(),
            self.edge,
        );
        let edge = self.edge;
        if let Some(flight) = self.flyout {
            surface = flight.surface(edge, surface, monitor.work_area.size);
        }
        let screen = edge.screen(monitor.work_area);
        let notch = notch_center(
            screen,
            settings.resting_span(),
            self.notch_position(settings),
        );
        let window_center = if self.flyout.is_some() {
            screen.origin.x + screen.size.width / 2.0
        } else {
            notch
        };
        self.placement.set(Some(Placement {
            screen,
            window_center,
            notch_center: notch,
        }));
        if self.repositioning() {
            let mut axes = edge.dimensions(surface);
            axes.width = screen.size.width;
            surface = edge.dimensions(axes);
        }
        if let Err(error) = crate::windows::window::place_notch(
            window,
            cx,
            surface,
            self.visible_bounds(surface),
            crate::notch_geometry::Anchor {
                edge,
                gap: settings.gap(),
                center: window_center,
                guide: self.start_guide(surface, settings),
            },
            self.shoulder(settings),
            monitor,
        ) {
            crate::diagnostic_error!("Failed to position the notch: {error}");
        }
    }

    fn surface_palette(&self, minimal_color: Option<u32>, opacity: u32) -> super::palette::Palette {
        if minimal_color.is_none() && opacity == 100 {
            return self.palette;
        }
        // Fade the strip color with the last part of its size transition.
        // Every settled clock, popup and expanded panel keeps the main theme.
        let fade_end = (self.compact_size.1 + COLLAPSED_SIZE.1) / 2.;
        let amount = ((fade_end - self.edge.axes((self.width, self.height)).1)
            / (fade_end - COLLAPSED_SIZE.1))
            .clamp(0., 1.);
        self.palette
            .with_minimal_color(minimal_color, opacity, amount)
    }

    fn shoulder(&self, s: &AppearanceSettings) -> f32 {
        if s.layout.floating || self.flyout.is_some() {
            0.
        } else {
            12_f32.min(self.height).min(self.width)
        }
    }

    /// The notch's horizontal offset from the center of a surface this wide.
    fn shift(&self, surface_width: Pixels) -> f32 {
        self.placement
            .get()
            .map_or(0.0, |placement| placement.shift(surface_width))
    }

    pub(in crate::ui) fn visible_bounds(&self, surface: Size<Pixels>) -> Bounds<Pixels> {
        if let Some(flight) = &self.flyout {
            let span = self.edge.dimensions(surface).width;
            return flight.client_bounds(self.edge, surface, self.shift(span));
        }
        let axes = self.edge.dimensions(surface);
        let (span, depth) = self
            .edge
            .axes((self.width + self.volume_stretch.abs(), self.height));
        let span = px(span).min(axes.width);
        let stretch = if self.edge.vertical() {
            0.
        } else {
            self.volume_stretch / 2.
        };
        let left = anchored_left(axes.width, span, self.shift(axes.width) + stretch);
        self.edge.on_surface(
            surface,
            Bounds::new(point(left, px(0.)), size(span, px(depth).min(axes.height))),
        )
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        let page = match self.mode {
            Mode::Expanded(Some(Page::Music)) => Some(SettingsPage::Music),
            Mode::Expanded(Some(Page::Search)) => Some(SettingsPage::Search),
            Mode::Expanded(Some(Page::Gifs)) => Some(SettingsPage::Gifs),
            Mode::Expanded(Some(Page::Clipboard)) => Some(SettingsPage::Clipboard),
            Mode::Expanded(Some(Page::PrayerTimes)) => Some(SettingsPage::PrayerTimes),
            Mode::Expanded(Some(Page::Pomodoro)) => Some(SettingsPage::Pomodoro),
            Mode::Expanded(Some(Page::Timer)) => Some(SettingsPage::Notifications),
            _ => None,
        };
        self.open_settings_page(page, cx);
    }

    fn open_settings_page(&mut self, page: Option<SettingsPage>, cx: &mut Context<Self>) {
        self.keyboard_activation = None;
        if self.calendar.is_some() {
            self.toggle_calendar(cx);
        }
        if self.page_switch.take().is_some() {
            cx.notify();
        }
        // Settings can synchronously end a page-height preview by updating
        // the notch. Open or update its window only after this entity update
        // has returned, so that callback can borrow the notch safely.
        let owner = cx.weak_entity();
        cx.defer(move |cx| {
            let Ok((existing, appearance, updates, hotkeys, fps_unavailable)) =
                owner.read_with(cx, |notch, _| {
                    (
                        notch.settings_window,
                        notch.appearance.clone(),
                        notch.updates.clone(),
                        notch.hotkeys.clone(),
                        notch.fps_unavailable.clone(),
                    )
                })
            else {
                return;
            };
            if let Some(handle) = existing
                && handle
                    .update(cx, |view, window, cx| {
                        if let Some(page) = page {
                            view.show_page(page, cx);
                        }
                        window.activate_window();
                    })
                    .is_ok()
            {
                return;
            }
            let handle = match SettingsView::open(
                owner.clone(),
                appearance,
                updates,
                hotkeys,
                fps_unavailable,
                page.unwrap_or(SettingsPage::General),
                cx,
            ) {
                Ok(handle) => Some(handle),
                Err(error) => {
                    crate::diagnostic_error!("Failed to open settings: {error}");
                    None
                }
            };
            let _ = owner.update(cx, |notch, _| notch.settings_window = handle);
        });
    }
}

pub(super) fn round_notch<T: Styled>(body: T, radius: Pixels, edge: Edge, floating: bool) -> T {
    if floating {
        return body.rounded(radius);
    }
    match edge {
        Edge::Top => body.rounded_b(radius),
        Edge::Bottom => body.rounded_t(radius),
        Edge::Left => body.rounded_r(radius),
        Edge::Right => body.rounded_l(radius),
    }
}

pub(super) fn shoulders(
    radius: f32,
    theme: super::palette::Palette,
    edge: Edge,
) -> impl IntoElement + Styled {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            for side in [-1., 1.] {
                let span = edge.dimensions(bounds.size).width;
                let start = if side < 0. { px(0.) } else { span };
                let at = |along, depth| {
                    bounds.origin + edge.surface_point(bounds.size, point(start + along, depth))
                };
                let mut path = PathBuilder::fill();
                path.move_to(at(px(0.), px(0.)));
                for step in 0..=24 {
                    let angle = std::f32::consts::FRAC_PI_2 * step as f32 / 24.;
                    path.line_to(at(
                        px(side * radius * (1. - angle.sin())),
                        px(radius * (1. - angle.cos())),
                    ));
                }
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, rgba(theme.fill()));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

impl Notch {
    pub(crate) fn switcher_bounds(&self, window: &Window) -> Bounds<Pixels> {
        let local = self.visible_bounds(window.viewport_size());
        Bounds::new(window.bounds().origin + local.origin, local.size)
    }
}

impl Render for Notch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(watch) = &self.clipboard.watch {
            watch.clear_gif_areas();
        }
        let target = self.appearance.read(cx).background.into();
        let (palette, animating) =
            self.theme_transition
                .sample(self.palette, target, Instant::now(), cx.reduce_motion());
        if animating {
            window.request_animation_frame();
        }
        self.palette = palette;
        if self.music_player.read(cx).theme != palette {
            self.music_player
                .update(cx, |player, _| player.theme = palette);
        }
        if let Some(flyout) = self.render_flyout(window, cx) {
            self.sample_audio_peak = false;
            return flyout;
        }
        let body = self.render_notch(window, cx);
        let settings = self.appearance.read(cx);
        let radius = self.shoulder(settings);
        let surface = window.viewport_size();
        let bounds = self.visible_bounds(surface);
        div()
            .relative()
            .size_full()
            .children(self.start_outline(surface, settings))
            .child(body)
            .when(radius > 0., |root| {
                root.child(
                    shoulders(
                        radius,
                        self.surface_palette(settings.minimal_color, settings.minimal_opacity),
                        self.edge,
                    )
                    .left(bounds.origin.x)
                    .top(bounds.origin.y)
                    .w(bounds.size.width)
                    .h(bounds.size.height),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Calendar, Mode, Page, PanelSelection, Shortcut, shortcut_page};

    #[test]
    fn every_page_and_its_calendar_survive_repeated_hover_cycles() {
        for minimal in [false, true] {
            let mut selection = PanelSelection::default();
            for page in Page::DEFAULT_ORDER {
                selection.select_page(page);
                let expected = Mode::Expanded(Some(page));
                for with_calendar in [false, true] {
                    let mut calendar = with_calendar.then(Calendar::default);
                    for _ in 0..3 {
                        let open = selection.hover_mode(true, minimal);
                        assert!(open == expected, "{page:?}");
                        let closed = selection.hover_mode(false, minimal);
                        assert!(matches!(closed, Mode::Compact | Mode::Collapsed));
                        assert!(
                            selection
                                .transition_calendar(open, closed, calendar)
                                .is_none()
                        );
                        let reopened = selection.hover_mode(true, minimal);
                        assert!(reopened == expected, "{page:?}");
                        calendar = selection.transition_calendar(closed, reopened, None);
                        assert_eq!(calendar.is_some(), with_calendar, "{page:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn calendar_over_notifications_survives_collapse_until_dismissed() {
        for minimal in [false, true] {
            let mut selection = PanelSelection {
                notifications: true,
                ..Default::default()
            };
            let open = selection.hover_mode(true, minimal);
            let closed = selection.hover_mode(false, minimal);
            let calendar = Some(Calendar::default());
            assert!(
                selection
                    .transition_calendar(open, closed, calendar)
                    .is_none()
            );
            assert!(selection.transition_calendar(closed, open, None).is_some());

            // Closing Calendar explicitly reveals Notifications on the next hover.
            selection.transition_calendar(open, closed, None);
            assert!(selection.transition_calendar(closed, open, None).is_none());
            assert!(open == Mode::Notifications);

            selection.transition_calendar(open, closed, calendar);
            selection.select_page(Page::Search);
            let search = selection.hover_mode(true, minimal);
            assert!(
                selection
                    .transition_calendar(closed, search, None)
                    .is_none()
            );
        }
    }

    #[test]
    fn notifications_survive_hover_collapse_until_another_page_is_selected() {
        let mut selection = PanelSelection {
            page: Some(Page::Music),
            notifications: true,
            ..Default::default()
        };
        for minimal in [false, true] {
            let resting = if minimal {
                Mode::Collapsed
            } else {
                Mode::Compact
            };
            assert!(selection.hover_mode(false, minimal) == resting);
            assert!(selection.hover_mode(true, minimal) == Mode::Notifications);
        }
        selection.select_page(Page::Search);
        assert!(selection.hover_mode(true, false) == Mode::Expanded(Some(Page::Search)));
    }

    #[test]
    fn direct_shortcuts_close_their_view_and_switch_from_other_views() {
        for key in [
            Shortcut::Music,
            Shortcut::Search,
            Shortcut::Clipboard,
            Shortcut::Gifs,
        ] {
            let target = Mode::Expanded(shortcut_page(key));
            assert!(!Mode::Compact.closes_with_shortcut(key, false));
            assert!(target.closes_with_shortcut(key, false));
            assert!(!target.closes_with_shortcut(key, true));
            assert!(!Mode::Expanded(Some(Page::FileShelf)).closes_with_shortcut(key, false));
        }
        let music = Mode::Expanded(Some(Page::Music));
        assert!(!music.closes_with_shortcut(Shortcut::Calendar, false));
        assert!(music.closes_with_shortcut(Shortcut::Calendar, true));
    }

    #[test]
    fn notch_shortcuts_toggle_and_navigation_shortcuts_stay_open() {
        let music = Mode::Expanded(Some(Page::Music));
        for key in [Shortcut::Expand, Shortcut::Shrink] {
            assert!(!Mode::Compact.closes_with_shortcut(key, false));
            assert!(!Mode::Collapsed.closes_with_shortcut(key, false));
            assert!(music.closes_with_shortcut(key, false));
            assert!(Mode::Notifications.closes_with_shortcut(key, false));
        }
        for key in [Shortcut::Next, Shortcut::Previous] {
            assert!(!music.closes_with_shortcut(key, false));
            assert!(!music.closes_with_shortcut(key, true));
            assert!(!Mode::Compact.closes_with_shortcut(key, false));
        }
    }
}

impl Notch {
    fn update_banner(&mut self, now: Instant, cx: &mut Context<Self>) -> Option<String> {
        if self.pomodoro.awaiting_choice()
            || self.timer.awaiting_dismissal()
            || self.prayer_banner.is_some()
            || self.calendar.is_some()
            || !matches!(self.mode, Mode::Compact | Mode::Collapsed)
        {
            return None;
        }
        let version = &self.updates.read(cx).release.as_ref()?.version;
        if self.last_update_notice.as_ref() != Some(version) {
            self.last_update_notice = Some(version.clone());
            self.update_banner_until =
                claim_notice(version).then_some(now + UPDATE_BANNER_DURATION);
            if self.update_banner_until.is_some() {
                cx.spawn(async |this, cx| {
                    cx.background_executor().timer(UPDATE_BANNER_DURATION).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        }
        self.update_banner_until
            .filter(|deadline| *deadline > now)
            .map(|_| format!("HexNotch {version} is available"))
    }

    fn render_notch(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        self.advance_gif_hover(window, cx);
        self.update_reposition(window, cx);
        let now = Instant::now();
        let settings = self.appearance.read(cx);
        let screen = self
            .placement_monitor(settings)
            .map(|monitor| monitor.work_area.size)
            .unwrap_or_else(|| window.viewport_size());
        // Lay out against the window as it is. It spans the display while the notch moves,
        // and the resize lands a frame after the request.
        let surface = window.viewport_size();
        let edge = self.edge;
        let vertical = edge.vertical();
        let dock = settings.dock_edge();
        let dock_at_top = dock == Edge::Top;
        let side_width = if vertical { SIDE_DOCK } else { 0. };
        let page_width = (f32::from(screen.width) - side_width)
            .max(1.)
            .min(settings.layout.open_width as f32);
        let gif_banner = matches!(self.mode, Mode::Compact | Mode::Collapsed)
            .then_some(self.gifs.notice)
            .flatten();
        let update_banner = gif_banner
            .map(String::from)
            .or_else(|| self.update_banner(now, cx));
        let timer_prompt = self.timer.awaiting_dismissal();
        let alert_prompt = !matches!(self.mode, Mode::Preview(_))
            && (self.pomodoro.awaiting_choice() || timer_prompt);
        let prompt_height = if alert_prompt { PROMPT_HEIGHT } else { 0.0 };
        let header_height = if dock_at_top {
            HEADER_HEIGHT
        } else {
            FOOTER_HEIGHT
        };
        let footer_height = CHROME_HEIGHT - header_height;
        let panel_top = header_height + prompt_height;
        let reserved = panel_top + footer_height;
        let resting_size = match self.mode {
            Mode::Compact | Mode::Collapsed if alert_prompt => Some(self.compact_size),
            Mode::Compact | Mode::Collapsed => {
                Some(self.resting_size(self.mode == Mode::Collapsed))
            }
            _ => None,
        };
        let settings = self.appearance.read(cx);
        let floating = settings.layout.floating;
        // The settled floating notch already has a native region matching its
        // visible size. A second logical-coordinate check can reject a real
        // Windows hit if the backend still has stale display or DPI geometry.
        // When opening would shrink a long meter away from the pointer,
        // only start a hover inside the future panel to avoid a resize loop.
        let panel_span = if vertical {
            self.selection
                .page
                .map_or(settings.layout.open_height, |p| settings.page_height(p)) as f32
        } else {
            page_width
        };
        let long_meter =
            self.meter_strip.is_some() && resting_size.is_some_and(|size| size.0 > panel_span);
        let native_resting_hover = floating && !long_meter && self.resting_notch_settled();
        let native_hit = floating && crate::windows::window::cursor_on_window(window);
        let gap_hover = floating && !native_hit && self.floating_gap_hover(window, cx);
        if floating {
            self.floating_hover = native_hit || gap_hover;
        }
        let window_hovered = if gap_hover {
            true
        } else if self.clipboard.dismissed
            || matches!(
                self.mode,
                Mode::Expanded(Some(Page::FileShelf | Page::Clipboard | Page::Gifs))
            )
        {
            crate::windows::window::cursor_in_client_bounds(window, self.visible_bounds(surface))
        } else if floating {
            native_hit
        } else {
            window.is_window_hovered()
        };
        if self.clipboard.dismissed && !window_hovered {
            self.clipboard.dismissed = false;
        }
        let brightness_hud = self.level_hud_allowed()
            && self
                .status
                .as_ref()
                .is_some_and(|(event, until)| event.brightness().is_some() && *until > now);
        let volume_hud = self.level_hud_allowed()
            && self.appearance.read(cx).popups.volume
            && self.volume_feedback.frame(now).is_some()
            && !self.status.as_ref().is_some_and(|(_, until)| *until > now);
        let hovered = !brightness_hud
            && !volume_hud
            && !(timer_prompt && matches!(self.mode, Mode::Compact | Mode::Collapsed))
            && !self.clipboard.dismissed
            && update_banner.is_none()
            && window_hovered
            && (native_resting_hover
                || gap_hover
                || resting_size.is_none_or(|(width, height)| {
                    let width = if long_meter { panel_span } else { width };
                    // Include the visible shoulders, while keeping the resting target during resize.
                    let surface_width = edge.dimensions(surface).width;
                    let bounds = resting_hover_bounds(
                        surface_width,
                        (width, height),
                        edge.axes((self.width, self.height)),
                        floating,
                        self.shift(surface_width),
                    );
                    crate::windows::window::cursor_in_client_bounds(
                        window,
                        edge.on_surface(surface, bounds),
                    )
                }));
        // Moving the notch shows its resting size, so the panel can't open under the pointer.
        let hovered = hovered && !self.repositioning();
        if hovered {
            self.keyboard_open = false;
        }
        if !window_hovered {
            self.suppress_hover = false;
        }
        let was_hovered = self.hovered;
        self.track_hover(
            self.keyboard_open
                || (self.pomodoro.naming() && window.is_window_active())
                || self.gifs.hold_open()
                || self.clipboard.paste_task.is_some()
                || self.height_preview.is_some()
                || self.clipboard.dragging.is_some()
                || (self.clipboard.gesture.is_some() && file_drag::left_button_pressed())
                || (hovered && !self.suppress_hover),
            now,
            cx,
        );
        if self.hovered != was_hovered
            || (native_resting_hover && self.hovered && hovered && !self.suppress_hover)
        {
            let hovered = self.hovered;
            match self.mode {
                Mode::Compact | Mode::Collapsed if hovered => {
                    self.set_mode(self.hover_mode(), cx);
                }
                Mode::Expanded(_) | Mode::Notifications
                    if !hovered
                        && self.shelf.incoming.is_none()
                        && self.shelf.gesture.is_none()
                        && !self.shelf.dragging =>
                {
                    self.set_mode(self.hover_mode(), cx);
                }
                _ => {}
            }
            self.update_idle_start(cx);
        }

        self.hotkeys.set_escape_enabled(
            self.mode
                .closes_with_shortcut(Shortcut::Shrink, self.calendar.is_some())
                && !self.pomodoro.naming()
                && (window_hovered || window.is_window_active() || self.keyboard_open)
                && self.shelf.incoming.is_none()
                && !self.shelf.dragging
                && !self.gifs.dragging
                && self.clipboard.dragging.is_none(),
        );

        self.sync_controls(cx);
        self.refresh_shelf(cx);
        self.sync_task_manager(window, cx);
        self.sync_search(cx);
        let reduced = cx.reduce_motion();
        let page_switch = self.page_switch.as_ref().filter(|switch| {
            !reduced && self.mode == Mode::Expanded(Some(switch.target)) && self.calendar.is_none()
        });
        let page_transition = page_switch.and_then(|switch| switch.sample(now));
        let settings = self.appearance.read(cx);
        let theme = self.palette;
        let minimal_color = settings.minimal_color;
        let minimal_opacity = settings.minimal_opacity;
        let layout = settings.layout;
        let ambient = settings.ambient;
        // Only the unobstructed clock restores this state. Banners and panels end the gesture.
        let previous_mark = self.ambient.take();
        let sync_visualizer = settings.sync_visualizer;
        let prayer_city_id = settings.prayer_city_id;
        let prayer_calculation = settings.prayer_calculation;
        let clear_opacity = self.notifications.clear_opacity(now);
        let show_notification_toolbar = self.notifications.can_clear()
            || self.notifications.clearing
            || self.notifications.clear_failed
            || clear_opacity.is_some();
        let toolbar_height = if show_notification_toolbar {
            TOOLBAR_HEIGHT
        } else {
            0.0
        };
        let calendar_open = self.calendar.is_some();
        let screen_height = f32::from(screen.height);
        let calendar_height =
            (MAX_OPEN_HEIGHT as f32 - CHROME_HEIGHT).min((screen_height - reserved).max(0.));
        let page_height = |page| {
            (settings.page_height(page) as f32 - CHROME_HEIGHT)
                .min((screen_height - reserved).max(0.))
        };
        let shelf_height = page_height(Page::FileShelf);
        let prayer_height = page_height(Page::PrayerTimes);
        let clipboard_height = page_height(Page::Clipboard);
        let search_height = page_height(Page::Search);
        let controls_height = page_height(Page::Controls);
        let task_height = page_height(Page::TaskManager);
        let gif_height = page_height(Page::Gifs);
        let notes_height = page_height(Page::Notes);
        let tasks_height = page_height(Page::Tasks);
        let timer_height = page_height(Page::Timer);
        let screen_time_height = page_height(Page::ScreenTime);
        let allow_level_hud = self.level_hud_allowed();
        let status = self
            .status
            .as_ref()
            .filter(|(event, until)| {
                event.enabled(settings.popups)
                    && *until > now
                    && (allow_level_hud || event.brightness().is_none())
            })
            .map(|(event, _)| event.label());
        let was_brightness = self.brightness_feedback.visible();
        let brightness_reading = self
            .status
            .as_ref()
            .filter(|(event, until)| {
                allow_level_hud && event.enabled(settings.popups) && *until > now
            })
            .and_then(|(event, _)| event.brightness());
        let brightness = self.brightness_feedback.frame(brightness_reading, now);
        let volume = self
            .volume_feedback
            .frame(now)
            .filter(|_| allow_level_hud && settings.popups.volume && status.is_none());
        let standalone_reminder = self
            .prayer_banner
            .filter(|_| !alert_prompt && matches!(self.mode, Mode::Compact | Mode::Collapsed));
        let volume_hud = (volume.is_some() || status.is_some())
            .then_some(())
            .filter(|_| {
                !alert_prompt
                    && standalone_reminder.is_none()
                    && update_banner.is_none()
                    && matches!(self.mode, Mode::Compact | Mode::Collapsed)
            });
        let meter_size = self.meter_strip.as_ref().map(|s| s.size).filter(|_| {
            matches!(self.mode, Mode::Compact | Mode::Collapsed)
                && !calendar_open
                && !alert_prompt
                && standalone_reminder.is_none()
                && update_banner.is_none()
                && volume_hud.is_none()
        });
        let target = if calendar_open {
            (page_width, CHROME_HEIGHT + calendar_height)
        } else if standalone_reminder.is_some() || update_banner.is_some() {
            (PREVIEW_WIDTH, PREVIEW_HEIGHT)
        } else if volume_hud.is_some() {
            VOLUME_HUD_SIZE
        } else {
            match self.mode {
                Mode::Compact => self.compact_size,
                Mode::Collapsed if alert_prompt => self.compact_size,
                Mode::Collapsed => COLLAPSED_SIZE,
                Mode::Expanded(Some(page)) => (page_width, settings.page_height(page) as f32),
                Mode::Expanded(None) => (page_width, CHROME_HEIGHT),
                Mode::Notifications => (
                    page_width,
                    CHROME_HEIGHT + toolbar_height + self.notifications.list_height(),
                ),
                Mode::Preview(_) => (page_width, PREVIEW_HEIGHT),
            }
        };
        let extra_height = if !calendar_open
            && self.mode == Mode::Notifications
            && standalone_reminder.is_none()
            && update_banner.is_none()
        {
            (layout.open_height as f32 - target.1).max(0.)
        } else {
            0.
        };
        let standalone_timer = timer_prompt && matches!(self.mode, Mode::Compact | Mode::Collapsed);
        let target = if standalone_timer {
            (
                timer::ALERT_WIDTH.min(page_width),
                timer::ALERT_HEIGHT.min(screen_height),
            )
        } else {
            (
                if alert_prompt {
                    page_width
                } else {
                    target.0.min(page_width)
                },
                (target.1 + extra_height + prompt_height).min(screen_height),
            )
        };
        let target = if let Some(size) = meter_size {
            size
        } else if matches!(self.mode, Mode::Expanded(_) | Mode::Notifications) {
            (
                target.0 + side_width,
                if vertical {
                    target.1.max(EXPANDED_SIZE.1).min(screen_height)
                } else {
                    target.1
                },
            )
        } else if !alert_prompt
            && standalone_reminder.is_none()
            && update_banner.is_none()
            && volume_hud.is_none()
            && matches!(self.mode, Mode::Compact | Mode::Collapsed)
        {
            edge.axes(target)
        } else {
            target
        };
        let current_size = (self.width, self.height);
        if reduced {
            self.animation = None;
            self.target_size = target;
            (self.width, self.height) = target;
        } else if target != self.target_size {
            let (span, depth) = edge.axes(current_size);
            let (next_span, next_depth) = edge.axes(target);
            let expanding = (next_depth, next_span) > (depth, span);
            let duration =
                Duration::from_millis(settings.animation.notch_duration_ms(expanding).into());
            self.target_size = target;
            self.animation = (current_size != target).then(|| {
                if let Some(switch) = page_switch {
                    switch.resize(current_size, target)
                } else if brightness.is_some()
                    || was_brightness
                    || matches!(self.mode, Mode::Preview(_))
                {
                    SizeAnimation::smooth(current_size, target, now, duration)
                } else {
                    let duration = self.animation.as_ref().map_or(duration, |previous| {
                        previous.reversal_duration(current_size, target, duration)
                    });
                    if settings.animation.style == crate::appearance::MotionStyle::SoftSpring {
                        SizeAnimation::spring(current_size, target, now, duration)
                    } else {
                        SizeAnimation::new(current_size, target, now, duration)
                    }
                }
            });
        }
        if page_transition.is_none() {
            self.page_switch = None;
        }
        if let Some(animation) = &self.animation {
            let (width, height, finished) = animation.sample(now);
            self.width = width;
            self.height = height.min(screen_height);
            if finished {
                self.animation = None;
            }
        }
        let preview_duration = settings.animation.popup_time();
        let switching_panels = matches!(self.mode, Mode::Expanded(_) | Mode::Notifications);
        // Keep the taller panel visible while it is being clipped to the next panel's height.
        if self.closing_panel.is_some()
            && (self.animation.is_none() || (switching_panels && self.height <= target.1))
        {
            self.closing_panel = None;
            self.page_switch = None;
        }
        let closing = self.closing_panel;
        let shown_mode = closing.map_or(self.mode, |panel| panel.mode);
        let shown_calendar = closing.map_or(self.calendar, |panel| panel.calendar);
        let visible_page = match shown_mode {
            Mode::Expanded(page) => page,
            _ => None,
        }
        .filter(|page| settings.page_visible(*page) || self.height_preview == Some(*page));
        let pomodoro_height = page_height(Page::Pomodoro);
        let prayer_visible = visible_page == Some(Page::PrayerTimes)
            || page_transition
                .as_ref()
                .is_some_and(|layers| layers.iter().any(|l| l.page == Page::PrayerTimes));
        self.hold_preview(preview_duration, cx);
        let prayer = if prayer_visible || self.mode == Mode::Expanded(Some(Page::PrayerTimes)) {
            let now = Utc::now();
            self.update_prayer_schedule(prayer_city_id, prayer_calculation, now);
            self.prayer_schedule
                .as_ref()
                .filter(|_| prayer_visible)
                .map(|schedule| (schedule, now))
        } else {
            None
        };
        let volume_stretch = volume_hud.and(volume).map_or(0.0, |frame| frame.stretch);
        if (self.width, self.height) != current_size || self.volume_stretch != volume_stretch {
            self.volume_stretch = volume_stretch;
            self.sync_placement(window, cx);
        }
        let bounds = self.visible_bounds(surface);
        let width = f32::from(bounds.size.width);
        // Keep the last preview layout while the shell shrinks around it.
        let closing_preview = matches!(self.mode, Mode::Compact | Mode::Collapsed)
            && self.animation.is_some()
            && standalone_reminder.is_none()
            && volume_hud.is_none();
        if !closing_preview {
            self.shown_preview = None;
        }
        let preview_shrink_progress = self
            .animation
            .as_ref()
            .filter(|_| self.shown_preview.is_some())
            .map_or(1.0, |animation| animation.progress(now));
        // Stagger the fades so the preview text and clock only overlap briefly.
        let preview_opacity = (1.0 - preview_shrink_progress / 0.6).max(0.0);
        let clock_opacity = ((preview_shrink_progress - 0.4) / 0.6).clamp(0.0, 1.0);

        let full_width = if standalone_reminder.is_some() {
            PREVIEW_WIDTH.min(page_width)
        } else {
            page_width
        };
        let closed_width = edge.axes(self.compact_size).0;
        // The meter can be longer than the panel. Measure expansion inward
        // from the docked edge so the fade works for any number of readings.
        let transitioning_meter = meter_size.is_some() || (switching_panels && !alert_prompt);
        let expansion = if let Some(strip) = &self.meter_strip
            && transitioning_meter
        {
            let open_height = if shown_mode == Mode::Expanded(None) {
                CHROME_HEIGHT
            } else {
                EXPANDED_SIZE.1.min(screen_height)
            };
            let depth = edge.axes((self.width, self.height)).1;
            let closed = edge.axes(strip.size).1;
            let open = edge.axes((page_width + side_width, open_height)).1;
            ((depth - closed) / (open - closed).max(1.)).clamp(0., 1.)
        } else {
            ((self.width - closed_width) / (full_width + side_width - closed_width).max(1.0))
                .clamp(0.0, 1.0)
        };
        let list_height = self
            .notifications
            .list_height()
            .min((screen_height - reserved - toolbar_height).max(0.0));
        // The prompt keeps the notch wide while the panel beneath it shrinks.
        let panel_expansion = if alert_prompt && shown_mode != Mode::Expanded(None) {
            let panel_height = if shown_calendar.is_some() {
                calendar_height
            } else if shown_mode == Mode::Notifications {
                toolbar_height + list_height
            } else if visible_page == Some(Page::FileShelf) {
                shelf_height
            } else if visible_page == Some(Page::Clipboard) {
                clipboard_height
            } else if visible_page == Some(Page::Gifs) {
                gif_height
            } else if visible_page == Some(Page::Notes) {
                notes_height
            } else if visible_page == Some(Page::Tasks) {
                tasks_height
            } else if visible_page == Some(Page::Timer) {
                timer_height
            } else if visible_page == Some(Page::ScreenTime) {
                screen_time_height
            } else if visible_page == Some(Page::Controls) {
                controls_height
            } else if visible_page == Some(Page::TaskManager) {
                task_height
            } else if visible_page == Some(Page::Search) {
                search_height
            } else {
                EXPANDED_SIZE.1 - CHROME_HEIGHT
            };
            expansion.min(((self.height - reserved) / panel_height.max(1.0)).clamp(0.0, 1.0))
        } else {
            expansion
        };

        let (mut compact_opacity, mut player_opacity) = panel_fades(panel_expansion);
        if volume_hud.is_some() || self.shown_preview.is_some() {
            compact_opacity = 1.;
        }
        if closing.is_some() && switching_panels {
            player_opacity = 1.;
        }
        let wave = self
            .playback_started
            .filter(|_| {
                self.mode == Mode::Compact
                    && self.meter_strip.is_none()
                    && !calendar_open
                    && standalone_reminder.is_none()
                    && volume_hud.is_none()
                    && update_banner.is_none()
                    && !standalone_timer
                    && compact_opacity == 1.
                    && player_opacity == 0.
                    && self.width >= closed_width - 1.0
            })
            .map(|started| {
                let elapsed = now.saturating_duration_since(started);
                if reduced {
                    WaveFrame::still()
                } else if sync_visualizer {
                    self.reactive_wave.frame(now, elapsed)
                } else {
                    WaveFrame::looping(elapsed)
                }
            });
        // Keep sampling a silent but visible wave so it can wake up on sound.
        self.sample_audio_peak = wave.is_some() && sync_visualizer && !reduced;
        let already_animating = self.animation.is_some()
            || brightness.as_ref().is_some_and(|frame| frame.animating)
            || page_transition.is_some()
            || clear_opacity.is_some()
            || volume.is_some_and(|frame| frame.animating)
            || wave.as_ref().is_some_and(|frame| frame.animating);
        if already_animating {
            window.request_animation_frame();
        }
        let page_body_visible = shown_calendar.is_none() && player_opacity > 0.0;
        // A fading list still paints its textures until the final blend frame.
        let page_visible = |page| {
            page_body_visible
                && (visible_page == Some(page)
                    || page_transition
                        .as_ref()
                        .is_some_and(|layers| layers.iter().any(|layer| layer.page == page)))
        };
        self.list_images.begin_frame(window, page_visible);
        if !page_visible(Page::FileShelf) {
            self.shelf.release_previews();
        }
        // Route keys to Search regardless of how the page was opened.
        if self.mode == Mode::Expanded(Some(Page::Search))
            && self.calendar.is_none()
            && visible_page == Some(Page::Search)
            && page_body_visible
        {
            self.search
                .input
                .update(cx, |input, cx| input.focus_field(window, cx));
        }

        if self.mode == Mode::Expanded(Some(Page::Clipboard))
            && self.calendar.is_none()
            && visible_page == Some(Page::Clipboard)
            && page_body_visible
        {
            self.sync_clipboard_focus(window, cx);
        }

        let radius = px((layout.closed_corners as f32 * (1. - expansion)
            + layout.open_corners as f32 * expansion)
            .min(self.height.min(self.width) / 2.));
        let music_opacity = if !page_body_visible {
            0.
        } else if let Some(layers) = &page_transition {
            layers
                .iter()
                .find(|l| l.page == Page::Music)
                .map_or(0., |l| l.opacity * player_opacity)
        } else if visible_page == Some(Page::Music) {
            player_opacity
        } else {
            0.
        };
        let panorama = self.panorama.render(
            music_opacity,
            radius,
            (edge, layout.floating),
            theme.light(),
            window,
            cx,
        );
        let notch = div()
            .id("notch")
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .h(bounds.size.height)
            .flex()
            .flex_col()
            .items_center()
            .overflow_hidden()
            .when(
                matches!(
                    self.mode,
                    Mode::Expanded(Some(Page::FileShelf | Page::Clipboard | Page::Gifs))
                ) || self.shelf.gesture.is_some()
                    || self.clipboard.gesture.is_some(),
                |notch| notch.child(Self::drag_pointer_tracking(cx)),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press_to_reposition))
            .when(self.holding_reposition(), |notch| {
                notch.child(Self::reposition_release(cx))
            })
            .bg(rgba(
                self.surface_palette(minimal_color, minimal_opacity).fill(),
            ))
            .map(|n| round_notch(n, radius, edge, layout.floating))
            .text_color(rgb(theme.ink()))
            .font_weight(FontWeight(600.0))
            .children(panorama);

        if standalone_timer {
            let opacity = ((width - 190.) / 80.).clamp(0., 1.);
            return notch
                .justify_center()
                .child(self.timer_prompt(cx).opacity(opacity));
        }

        if let Some((reminder, _)) = standalone_reminder {
            return notch
                .justify_center()
                .child(prayer_times::reminder_banner(theme, reminder).opacity(player_opacity));
        }

        if let Some(message) = gif_banner {
            return notch
                .justify_center()
                .child(div().text_size(px(13.)).child(message));
        }
        if let Some(message) = update_banner {
            return notch.justify_center().child(
                div()
                    .id("available-update")
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(2.0))
                    .text_size(px(13.0))
                    .cursor_pointer()
                    .child(message)
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(0xb7d8ff))
                            .child("Open Update settings"),
                    )
                    .on_press(cx.listener(|this, _, _, cx| {
                        this.update_banner_until = None;
                        this.open_settings_page(Some(SettingsPage::Update), cx);
                        cx.notify();
                    })),
            );
        }

        if volume_hud.is_some()
            && let Some(frame) = brightness.as_ref()
        {
            // Keep the label and percentage out of the narrow opening frames.
            let opacity = ((self.height - COLLAPSED_SIZE.1) / 22.).clamp(0., 1.)
                * ((width - 210.) / 90.).clamp(0., 1.);
            return notch.justify_center().child(
                brightness_bar(theme, frame, cx)
                    .w(px((width - 30.).max(0.)))
                    .opacity(opacity),
            );
        }
        if volume_hud.is_some()
            && let Some(text) = status.as_ref()
        {
            return notch.justify_center().child(
                div()
                    .max_w(px(290.))
                    .truncate()
                    .text_size(px(14.))
                    .child(text.clone()),
            );
        }
        if let Some(volume) = volume_hud.and(volume) {
            let opacity = ((self.height - COLLAPSED_SIZE.1) / 22.0).clamp(0.0, 1.0);
            return notch.justify_center().child(
                volume_bar(theme, volume, cx)
                    .w(px((width - 30.0).max(0.0)))
                    .opacity(opacity),
            );
        }

        if self.mode == Mode::Collapsed
            && edge.axes((self.width, self.height)).1 <= COLLAPSED_SIZE.1
            && !alert_prompt
        {
            return notch;
        }

        if let Mode::Preview(_) = self.mode
            && let Some(toast) = self.preview_toast.as_ref()
        {
            self.shown_preview = Some(ShownPreview {
                toast: toast.clone(),
                size: bounds.size,
            });
            let view = cx.weak_entity();
            return notch.child(
                self.notifications
                    .preview(
                        theme,
                        toast,
                        Some(move |key, cx: &mut App| {
                            let _ =
                                view.update(cx, |notch, cx| notch.dismiss_notification(key, cx));
                        }),
                    )
                    .on_press(cx.listener({
                        let key = toast.key;
                        move |this, _, _, cx| {
                            if this.mode == Mode::Preview(key) {
                                this.open_notification_app(key, cx);
                            }
                        }
                    })),
            );
        }

        let show_navigation =
            matches!(shown_mode, Mode::Expanded(_) | Mode::Notifications) && player_opacity > 0.;
        let fading_preview = self
            .shown_preview
            .as_ref()
            .filter(|_| preview_opacity > 0.)
            .map(|preview| {
                self.notifications
                    .preview(theme, &preview.toast, None::<fn(ToastKey, &mut App)>)
                    .absolute()
                    .top(px(0.0))
                    .left((bounds.size.width - preview.size.width) / 2.0)
                    .w(preview.size.width)
                    .h(preview.size.height)
                    .opacity(preview_opacity)
            });
        if let Some(strip) = &self.meter_strip
            && transitioning_meter
            && !show_navigation
        {
            let span = f32::from(edge.dimensions(bounds.size).width);
            let opacity = ((span / edge.axes(strip.size).0 - 0.75) * 4.).clamp(0., 1.)
                * (1. - expansion * 1.8).max(0.);
            return notch
                .justify_center()
                .child(strip.render(theme).opacity(opacity * clock_opacity))
                .children(fading_preview);
        }
        if vertical && !show_navigation && !alert_prompt && self.shown_preview.is_none() {
            let opacity = ((width - COLLAPSED_SIZE.1) / (self.compact_size.1 - COLLAPSED_SIZE.1))
                .clamp(0., 1.)
                * (1. - expansion * 1.8).max(0.);
            let time = self.clock.read(cx).face();
            let mut clock = div()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(1.))
                .text_size(px(16.))
                .child(time.hour.clone())
                .child(div().w(px(12.)).h(px(1.)).bg(rgb(theme.muted())))
                .child(time.minutes.clone())
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(rgb(theme.muted()))
                        .child(time.period.clone()),
                );
            if self.timer.running() || self.pomodoro.in_cycle() {
                clock = clock.child(
                    if self.timer.running() {
                        self.compact_timer(now)
                    } else {
                        self.compact_pomodoro(now)
                    }
                    .absolute()
                    .top(px(-32.)),
                );
            } else if ambient != AmbientStyle::None && opacity > 0. {
                let start = previous_mark
                    .filter(|(style, _)| *style == ambient)
                    .map_or(now, |(_, start)| start);
                self.ambient = Some((ambient, start));
                clock = clock.child(div().absolute().top(px(-30.)).child(super::ambient::mark(
                    ambient,
                    theme,
                    20.,
                    Some(start),
                    already_animating,
                )));
            }
            return notch
                .justify_center()
                .child(
                    clock
                        .relative()
                        .opacity(opacity)
                        .when_some(wave, |d, frame| {
                            d.child(
                                frame
                                    .bars(theme.ink())
                                    .absolute()
                                    .bottom(px(-28.))
                                    .h(px(18.)),
                            )
                        }),
                );
        }

        let header_opacity = if self.height < self.compact_size.1 && !alert_prompt {
            ((self.height - COLLAPSED_SIZE.1) / (self.compact_size.1 - COLLAPSED_SIZE.1))
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        let header = div()
            .h(px(
                self.compact_size.1 + (HEADER_HEIGHT - self.compact_size.1) * expansion
            ))
            .flex_none()
            .flex()
            .items_center()
            .opacity(header_opacity * clock_opacity);
        let header = if show_navigation {
            header
                .w(px(if vertical {
                    SIDE_DOCK
                } else {
                    page_width - 104.
                }))
                .when(vertical, |d| d.h_full())
                .justify_center()
                .opacity(player_opacity * clock_opacity)
                .child(self.navigation(cx))
        } else if let Some((reminder, _)) = self.prayer_banner {
            header.child(prayer_times::reminder_banner(theme, reminder))
        } else if let Some(volume) = volume {
            let available_width = (self.width - 88.0).clamp(0.0, 226.0);
            header.child(
                volume_bar(theme, volume, cx)
                    .w(px(available_width + volume.stretch.abs()))
                    .relative()
                    .left(px(volume.stretch / 2.0)),
            )
        } else if self.mode == Mode::Compact
            && (self.timer.running() || self.pomodoro.in_cycle())
            && compact_opacity == 1.
        {
            header
                .relative()
                .w_full()
                .justify_center()
                .child(self.clock.clone())
                .child(
                    div()
                        .absolute()
                        .left(px(10.0))
                        .top(px(0.0))
                        .bottom(px(0.0))
                        .flex()
                        .items_center()
                        .child(if self.timer.running() {
                            self.compact_timer(now)
                        } else {
                            self.compact_pomodoro(now)
                        }),
                )
        } else {
            let header = header
                .opacity(header_opacity * clock_opacity * compact_opacity)
                .child(self.clock.clone());
            // Keep the mark through the closing rebound, but fade it before the
            // shrinking header could bring it into the clock's text.
            let opacity = super::ambient::visibility(self.width, expansion);
            let opening = previous_mark.is_some()
                && matches!(self.mode, Mode::Expanded(_) | Mode::Notifications);
            if ambient != AmbientStyle::None
                && !self.timer.running()
                && (self.mode == Mode::Compact || opening)
                && !alert_prompt
                && !calendar_open
                && self.shown_preview.is_none()
                && opacity > 0.
            {
                let start = previous_mark
                    .filter(|(style, _)| *style == ambient)
                    .map_or(now, |(_, start)| start);
                self.ambient = Some((ambient, start));
                header.relative().w_full().justify_center().child(
                    div()
                        .absolute()
                        .left(px(10.))
                        .top_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .opacity(opacity)
                        .child(super::ambient::mark(
                            ambient,
                            theme,
                            20.,
                            Some(start),
                            already_animating,
                        )),
                )
            } else {
                header
            }
        };

        let header = header.when_some(wave, |header, frame| {
            header.relative().w_full().justify_center().child(
                frame
                    .bars(theme.ink())
                    .absolute()
                    .right(px(10.0))
                    .top(px(0.0))
                    .bottom(px(0.0)),
            )
        });

        let today = || {
            prayer.map_or_else(
                || self.clock.read(cx).face().date,
                |(schedule, now)| now.with_timezone(&schedule.city.zone).date_naive(),
            )
        };
        let bottom_offset = px(self
            .animation
            .as_ref()
            .map_or(0., |a| a.bottom_offset(self.height)));
        let bottom = show_navigation.then(|| {
            let footer = div()
                .when(dock_at_top, |footer| {
                    footer.absolute().bottom(bottom_offset)
                })
                .when(!dock_at_top, |footer| footer.flex_none())
                .w_full()
                .h(px(FOOTER_HEIGHT))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .opacity(player_opacity * clock_opacity);
            if let Some((reminder, _)) = self.prayer_banner {
                footer.child(prayer_times::reminder_banner(theme, reminder))
            } else if let Some(text) = status {
                footer.child(div().truncate().text_size(px(13.)).child(text))
            } else {
                let (label, time) = if let Some((schedule, time)) = prayer {
                    (
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(self.date_label(today(), cx))
                            .max_w(px(230.))
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(theme.muted()))
                            .child(schedule.city.name)
                            .into_any_element(),
                        div()
                            .text_size(px(11.))
                            .child(
                                time.with_timezone(&schedule.city.zone)
                                    .format("%-I:%M %p")
                                    .to_string(),
                            )
                            .into_any_element(),
                    )
                } else {
                    (
                        self.date_label(today(), cx)
                            .text_color(rgb(theme.muted()))
                            .text_size(px(11.))
                            .into_any_element(),
                        self.clock.clone().into_any_element(),
                    )
                };
                footer.child(label).child(time)
            }
        });
        // Side docks sit beside the page, with the status row above the content.
        // Compact clocks and alert-only panels retain their existing header.
        let (header, bottom) = if !dock_at_top {
            match bottom {
                Some(status) if vertical => (
                    status,
                    Some(
                        header
                            .absolute()
                            .top_0()
                            .when(dock == Edge::Left, |d| d.left_0())
                            .when(dock == Edge::Right, |d| d.right_0()),
                    ),
                ),
                Some(status) => (
                    status,
                    Some(
                        header
                            .absolute()
                            .bottom(bottom_offset)
                            .left(px(52. + (width - page_width) * 0.5)),
                    ),
                ),
                None => (header, None),
            }
        } else {
            (header, bottom)
        };
        notch
            .when(show_navigation && dock == Edge::Left, |d| {
                d.pl(px(SIDE_DOCK))
            })
            .when(show_navigation && dock == Edge::Right, |d| {
                d.pr(px(SIDE_DOCK))
            })
            .child(header)
            .when(alert_prompt, |notch| {
                notch.child(if timer_prompt {
                    self.timer_prompt(cx)
                } else {
                    self.pomodoro_prompt(cx)
                })
            })
            .when_some(
                shown_calendar.filter(|_| player_opacity > 0.),
                |notch, calendar| {
                    notch.child(
                        self.calendar_panel(
                            calendar,
                            today(),
                            size(page_width - 2. * PAGE_ARROW_WIDTH, calendar_height),
                            cx,
                        )
                        .opacity(player_opacity),
                    )
                },
            )
            .when_some(
                visible_page.filter(|_| page_body_visible),
                |notch, current| {
                    let mut panel = |page: Page| match page {
                        Page::Music => div().child(self.music_player.clone()).into_any_element(),
                        Page::PrayerTimes => div()
                            .when_some(prayer, |d, (schedule, time)| {
                                d.child(prayer_times::panel(
                                    schedule,
                                    time,
                                    theme,
                                    size(page_width - 2. * PAGE_ARROW_WIDTH, prayer_height),
                                ))
                            })
                            .into_any_element(),
                        Page::Pomodoro => self
                            .pomodoro_panel(now, page_width, pomodoro_height, cx)
                            .into_any_element(),
                        Page::Timer => self
                            .timer_panel(now, page_width, timer_height, cx)
                            .into_any_element(),
                        Page::FileShelf => self
                            .shelf_panel(page_width, shelf_height, cx)
                            .into_any_element(),
                        Page::Clipboard => self
                            .clipboard_panel(page_width, clipboard_height, window, cx)
                            .into_any_element(),
                        Page::Gifs => self
                            .gif_panel(page_width, gif_height, window, cx)
                            .into_any_element(),
                        Page::Notes => self
                            .notes_panel(page_width, notes_height, window, cx)
                            .into_any_element(),
                        Page::Tasks => self
                            .tasks_panel(page_width, tasks_height, cx)
                            .into_any_element(),
                        Page::ScreenTime => self
                            .screen_time_panel(page_width, screen_time_height, cx)
                            .into_any_element(),
                        Page::Controls => self
                            .controls_panel(page_width, controls_height, cx)
                            .into_any_element(),
                        Page::TaskManager => self
                            .task_manager_panel(page_width, task_height, cx)
                            .into_any_element(),
                        Page::Search => self
                            .search_panel(page_width, search_height, window, cx)
                            .into_any_element(),
                    };
                    let body = |page: Page| {
                        div()
                            .id(("notch-page", page as usize))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .items_center()
                            .w(px(page_width))
                    };
                    let Some(layers) = page_transition.as_ref() else {
                        return notch
                            .child(body(current).opacity(player_opacity).child(panel(current)));
                    };
                    let mut stack = div()
                        .relative()
                        .flex_none()
                        .overflow_hidden()
                        .w(px(page_width))
                        .h(px((self.height - reserved).max(0.)));
                    // Keep outgoing layers behind a hit-test barrier. The live destination
                    // stays interactive and keeps its element IDs throughout the fade.
                    for layer in layers
                        .iter()
                        .filter(|l| l.page != current)
                        .chain(layers.iter().filter(|l| l.page == current))
                    {
                        if layer.page == current {
                            stack = stack.child(div().absolute().inset_0().occlude());
                        }
                        stack = stack.child(
                            body(layer.page)
                                .absolute()
                                .top(px(if vertical { layer.x } else { 0. }))
                                .left(px(if vertical { 0. } else { layer.x }))
                                .opacity(layer.opacity * player_opacity)
                                .child(panel(layer.page)),
                        );
                    }
                    notch.child(stack)
                },
            )
            .when(show_navigation, |notch| {
                // Clip the arrows with the navigation row instead of sliding
                // them over the icons as the shell changes width.
                notch.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom(if dock == Edge::Bottom {
                            bottom_offset
                        } else {
                            px(0.)
                        })
                        .left(px((width - page_width - side_width) * 0.5))
                        .w(px(page_width + side_width))
                        .child(self.page_arrow(PageDirection::Left, player_opacity, cx))
                        .child(self.page_arrow(PageDirection::Right, player_opacity, cx)),
                )
            })
            .when(
                shown_calendar.is_none()
                    && shown_mode == Mode::Notifications
                    && player_opacity > 0.0,
                |notch| {
                    let view = cx.weak_entity();
                    let dismiss_view = view.clone();
                    notch.child(
                        div()
                            .w(px(page_width))
                            .flex_none()
                            .flex()
                            .flex_col()
                            .relative()
                            .when(show_notification_toolbar, |panel| {
                                panel.child(self.notifications.toolbar(
                                    theme,
                                    cx.listener(|this, _, _, cx| this.clear_notifications(cx)),
                                ))
                            })
                            .child(
                                self.notifications
                                    .panel(
                                        theme,
                                        list_height,
                                        window,
                                        cx.listener(|this, _, _, cx| {
                                            this.request_notification_access(cx)
                                        }),
                                        move |key, cx| {
                                            let _ = view.update(cx, |this, cx| {
                                                this.open_notification_app(key, cx)
                                            });
                                        },
                                        move |key, cx| {
                                            let _ = dismiss_view.update(cx, |notch, cx| {
                                                notch.dismiss_notification(key, cx)
                                            });
                                        },
                                    )
                                    .when(
                                        show_notification_toolbar && clear_opacity.is_none(),
                                        |panel| {
                                            panel.on_scroll(cx.listener(
                                                move |this, event: &ScrollEvent, window, cx| {
                                                    if this.notifications.scroll(
                                                        list_height,
                                                        event.delta,
                                                        window.line_height(),
                                                    ) {
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                        },
                                    ),
                            )
                            .when(clear_opacity.is_some(), |panel| {
                                panel.child(div().absolute().inset_0().occlude())
                            })
                            .opacity(player_opacity * clear_opacity.unwrap_or(1.0)),
                    )
                },
            )
            .children(bottom)
            .when(closing.is_some() && player_opacity > 0.0, |notch| {
                notch.child(
                    div()
                        .absolute()
                        .top(px(if alert_prompt { panel_top } else { 0.0 }))
                        .right(px(0.0))
                        .bottom(px(0.0))
                        .left(px(0.0))
                        .occlude(),
                )
            })
            .children(fading_preview)
    }
}
