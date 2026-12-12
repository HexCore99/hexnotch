mod clipboard;
mod playback_wave;
mod pomodoro;
mod shelf;

use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use super::animation::{PageDirection, SizeAnimation, page_transition_frame};
use super::calendar::{self, Calendar};
use super::music_player::MusicPlayer;
use super::notifications::{
    MAX_LIST_HEIGHT, Notifications, PREVIEW_HEIGHT, TOOLBAR_HEIGHT, render_artwork, render_icon,
    render_icon_pixels,
};
use super::prayer_times;
use super::settings::{Page as SettingsPage, SettingsView};
use super::updates::{Updates, claim_notice};
use super::volume::{VOLUME_HUD_SIZE, VolumeFeedback, volume_bar};
use crate::appearance::{AlertSound, AppearanceSettings, Corners, NotchPage as Page};
use crate::notch_geometry::{COLLAPSED_SIZE, EXPANDED_SIZE};
use crate::prayer::{PrayerReminder, PrayerReminders, Schedule, city};
use crate::ui::clock::Clock;
use crate::windows::app_icons::{read_registered_icon, read_shell_icon};
use crate::windows::audio::{VolumeKeyWatch, play_alert_sound, read_default_output};
use crate::windows::display::{Monitor, monitors, selected_monitor};
use crate::windows::file_drag::{self, DropState};
use crate::windows::media::SessionManager;
use crate::windows::notifications::{
    Access, Listener, Snapshot, Toast, ToastKey, open_notification, read_artwork, read_icon,
};
use crate::windows::tray::{Command as TrayCommand, Tray};
use chrono::{DateTime, Local, NaiveDate, Utc};
use clipboard::Clipboard;
use gpui::{prelude::*, *};
use playback_wave::{PEAK_INTERVAL, ReactiveWave, WaveFrame};
use pomodoro::{PROMPT_HEIGHT, Pomodoro};
use semver::Version;
use shelf::Shelf;

const PLAYBACK_POLL_INTERVAL: Duration = Duration::from_millis(150);
const PAGE_ARROW_WIDTH: f32 = 24.0;
const PAGE_ARROW_HEIGHT: f32 = 32.0;
const HOVER_EXIT_DELAY: Duration = Duration::from_secs(2);
const PREVIEW_WIDTH: f32 = 340.0;
const SURFACE_PADDING: f32 = 20.0;
const UPDATE_BANNER_DURATION: Duration = Duration::from_secs(8);
pub(super) const PAGE_BODY_WIDTH: f32 = EXPANDED_SIZE.0 - PAGE_ARROW_WIDTH * 2.0;

impl Page {
    fn neighbor(self, direction: PageDirection, settings: &AppearanceSettings) -> Option<Self> {
        let order = settings.page_order;
        let index = order.iter().position(|page| *page == self)?;
        let step = match direction {
            PageDirection::Left => order.len() - 1,
            PageDirection::Right => 1,
        };
        (1..order.len())
            .map(|distance| order[(index + distance * step) % order.len()])
            .find(|page| settings.page_visible(*page))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Compact,
    Collapsed,
    Expanded(Option<Page>),
    Notifications,
    Preview(ToastKey),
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
    pub width: f32,
    pub height: f32,

    compact_size: (f32, f32),
    hovered: bool,
    playback_started: Option<Instant>,
    reactive_wave: ReactiveWave,
    always_minimal: bool,
    idle_since: Option<Instant>,
    mode: Mode,
    page: Option<Page>,
    target_size: (f32, f32),
    animation: Option<SizeAnimation>,
    closing_panel: Option<ClosingPanel>,
    page_switch: Option<(Instant, PageDirection, Page)>,
    hover_exit: Option<(Instant, Task<()>)>,
    volume_stretch: f32,
    displays: Vec<Monitor>,
    _placement_watch: Task<()>,
    _playback_watch: Task<()>,
    _volume_watch: Task<()>,
    _notification_watch: Option<Task<()>>,
    preview_timeout: Option<Task<()>>,
    shown_preview: Option<ShownPreview>,
    opening_notification: bool,

    clock: Entity<Clock>,
    calendar: Option<Calendar>,
    music_player: Entity<MusicPlayer>,
    prayer_schedule: Option<Schedule>,
    prayer_refresh: Option<Task<()>>,
    prayer_reminders: PrayerReminders,
    prayer_banner: Option<(PrayerReminder, Instant)>,
    pomodoro: Pomodoro,
    shelf: Shelf,
    clipboard: Clipboard,
    volume_feedback: VolumeFeedback,
    volume_keys: Option<VolumeKeyWatch>,
    notifications: Notifications,
    appearance: Entity<AppearanceSettings>,
    updates: Entity<Updates>,
    last_update_notice: Option<Version>,
    update_banner_until: Option<Instant>,
    settings_window: Option<WindowHandle<SettingsView>>,
}

impl Notch {
    pub fn surface_size(compact_height: f32, screen: Size<Pixels>) -> Size<Pixels> {
        size(
            px(EXPANDED_SIZE.0 + SURFACE_PADDING).min(screen.width),
            px(compact_height + TOOLBAR_HEIGHT + MAX_LIST_HEIGHT + PROMPT_HEIGHT)
                .max(px(compact_height
                    + shelf::MAX_BODY_HEIGHT.max(clipboard::BODY_HEIGHT)
                    + PROMPT_HEIGHT))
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
            this.pomodoro
                .clear_removed_session(&settings.pomodoro_session_names);
            if !settings.sync_visualizer {
                this.reactive_wave = ReactiveWave::default();
            }
            let page = this
                .page
                .filter(|page| settings.page_visible(*page))
                .or_else(|| settings.visible_pages().next());
            if this
                .page_switch
                .is_some_and(|(_, _, previous)| !settings.page_visible(previous))
            {
                this.page_switch = None;
            }
            if this.page != page {
                this.page = page;
                this.page_switch = None;
                if matches!(this.mode, Mode::Expanded(_)) {
                    this.set_mode(Mode::Expanded(page), cx);
                }
            }
            let shelf_visible = appearance.read(cx).page_visible(Page::FileShelf);
            if let Some(state) = &this.shelf.native {
                state.set_enabled(shelf_visible);
            }
            if !shelf_visible {
                this.finish_shelf_intake(false, cx);
            }
            this.clipboard
                .sync_capture(appearance.read(cx).page_visible(Page::Clipboard));
            this.sync_prayer_settings(cx);
            this.sync_pomodoro_reminder(cx);
            this.sync_idle_policy(cx);
            this.sync_placement(window, cx);
            cx.notify();
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| {
            if !window.is_window_active() && this.mode == Mode::Notifications {
                this.set_mode(Mode::Compact, cx);
            }
        })
        .detach();
        // A primary-display change can leave the notch off screen without a render.
        let placement_watch = cx.spawn_in(window, async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(Duration::from_millis(500)).await;
                let displays = executor.spawn(async { monitors() }).await;
                if this
                    .update_in(cx, |notch, window, cx| {
                        notch.displays = displays;
                        notch.sync_placement(window, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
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
        let volume_watch = cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                let Ok(read_peak) = this.read_with(cx, |notch, cx| notch.should_read_peak(cx))
                else {
                    break;
                };
                let reading = executor
                    .spawn(async move { read_default_output(read_peak) })
                    .await;
                if this
                    .update(cx, |notch, cx| {
                        let now = Instant::now();
                        let wave_changed = read_peak
                            && notch.should_read_peak(cx)
                            && notch
                                .reactive_wave
                                .push_peak(reading.as_ref().and_then(|output| output.peak), now);
                        let presses = notch
                            .volume_keys
                            .as_ref()
                            .map(VolumeKeyWatch::take_presses)
                            .unwrap_or_default();
                        let volume_changed = notch.volume_feedback.update(reading, now, presses);
                        if wave_changed || volume_changed {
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
        let always_minimal = settings.always_minimal;
        let page = settings.visible_pages().next();
        let shelf_visible = settings.page_visible(Page::FileShelf);
        let prayer_reminders = PrayerReminders::new(
            settings.prayer_city_id,
            settings.prayer_reminders,
            Utc::now(),
        );
        let compact_size = (width, height);
        let (mode, (width, height)) = if always_minimal {
            (Mode::Collapsed, COLLAPSED_SIZE)
        } else {
            (Mode::Compact, compact_size)
        };
        let clock = cx.new(Clock::new);
        let updates = cx.new(Updates::new);
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        if updates.read(cx).error.is_some() {
            cx.defer_in(window, |notch, _, cx| {
                notch.open_settings_page(Some(SettingsPage::Update), cx);
            });
        }
        cx.observe(&clock, |this, _, cx| {
            if this.calendar.is_some() {
                cx.notify();
            }
        })
        .detach();
        match Tray::register(window) {
            Ok((tray, commands)) => {
                cx.on_app_quit(move |_, _| {
                    tray.remove();
                    async {}
                })
                .detach();
                cx.spawn(async move |this, cx| {
                    while let Ok(command) = commands.recv().await {
                        if this
                            .update(cx, |notch, cx| match command {
                                TrayCommand::Settings => notch.open_settings_page(None, cx),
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
            Err(error) => eprintln!("Could not initialize the tray icon: {error}"),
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
            Err(error) => eprintln!("Failed to register the File Shelf drop target: {error}"),
        }
        let clipboard = Clipboard::new(
            appearance.read(cx).page_visible(Page::Clipboard),
            window,
            cx,
        );
        let mut notch = Self {
            width,
            height,
            compact_size,
            hovered: false,
            playback_started: None,
            reactive_wave: ReactiveWave::default(),
            always_minimal,
            idle_since: None,
            mode,
            page,
            target_size: (width, height),
            animation: None,
            closing_panel: None,
            page_switch: None,
            hover_exit: None,
            volume_stretch: 0.0,
            displays,
            _placement_watch: placement_watch,
            _playback_watch: playback_watch,
            _volume_watch: volume_watch,
            _notification_watch: notification_watch,
            preview_timeout: None,
            shown_preview: None,
            opening_notification: false,

            clock,
            calendar: None,
            music_player: cx.new(|_| MusicPlayer::default()),
            prayer_schedule: None,
            prayer_refresh: None,
            prayer_reminders,
            prayer_banner: None,
            pomodoro: Pomodoro::default(),
            shelf,
            clipboard,
            volume_feedback: VolumeFeedback::default(),
            volume_keys: VolumeKeyWatch::start()
                .inspect_err(|error| eprintln!("Failed to watch volume keys: {error}"))
                .ok(),
            notifications: Notifications::new(access),
            appearance,
            updates,
            last_update_notice: None,
            update_banner_until: None,
            settings_window: None,
        };
        notch.update_idle_start(cx);
        notch.sync_prayer_refresh(cx);
        notch.sync_placement(window, cx);
        notch
    }

    fn track_hover(&mut self, inside: bool, now: Instant, cx: &mut Context<Self>) {
        if self.hovered && !inside && matches!(self.mode, Mode::Expanded(_) | Mode::Notifications) {
            // Wake the renderer even when the mouse stays still. Recheck the pointer
            // on that frame so a return before the deadline cancels the collapse.
            let (deadline, _) = self.hover_exit.get_or_insert_with(|| {
                let wake = cx.spawn(async move |notch, cx| {
                    cx.background_executor().timer(HOVER_EXIT_DELAY).await;
                    let _ = notch.update(cx, |_, cx| cx.notify());
                });
                (now + HOVER_EXIT_DELAY, wake)
            });
            if now < *deadline {
                return;
            }
        }
        self.hover_exit = None;
        self.hovered = inside;
    }

    fn hover_mode(&self) -> Mode {
        if self.hovered {
            Mode::Expanded(self.page)
        } else if self.always_minimal {
            Mode::Collapsed
        } else {
            Mode::Compact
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
        self.mode = mode;
        if mode == Mode::Expanded(Some(Page::Clipboard)) {
            self.clipboard_opened(cx);
        }
        if mode != Mode::Compact {
            self.reactive_wave = ReactiveWave::default();
        }
        self.calendar = None;
        self.sync_prayer_refresh(cx);
        if mode != Mode::Expanded(Some(Page::Pomodoro)) {
            self.close_pomodoro_menu(cx);
        }
        if !matches!(mode, Mode::Expanded(_)) && self.closing_panel.is_none() {
            self.page_switch = None;
        }
        if !matches!(mode, Mode::Expanded(_) | Mode::Notifications) {
            self.hover_exit = None;
        }
        if !matches!(mode, Mode::Preview(_)) {
            self.preview_timeout = None;
        }
        self.update_idle_start(cx);
        cx.notify();
    }

    fn sync_prayer_settings(&mut self, cx: &mut Context<Self>) {
        let settings = self.appearance.read(cx);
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
        let needed = self.mode == Mode::Expanded(Some(Page::PrayerTimes))
            || self.appearance.read(cx).prayer_reminders.enabled();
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

    fn update_prayer_schedule(&mut self, city_id: u32, now: DateTime<Utc>) {
        let selected = city(city_id);
        if !self
            .prayer_schedule
            .as_ref()
            .is_some_and(|schedule| schedule.is_current(selected.id, now))
        {
            self.prayer_schedule = Some(Schedule::new(selected, now));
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
            self.update_prayer_schedule(settings.prayer_city_id, now);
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

    fn should_read_peak(&self, cx: &App) -> bool {
        self.mode == Mode::Compact
            && self.playback_started.is_some()
            && self.appearance.read(cx).sync_visualizer
    }

    fn update_idle_start(&mut self, cx: &App) {
        if self.mode == Mode::Compact
            && !self.hovered
            && self.playback_started.is_none()
            && !self.pomodoro.in_cycle()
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
                || self.pomodoro.in_cycle())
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
        if self.mode == Mode::Notifications {
            self.set_mode(self.hover_mode(), cx);
        } else {
            self.notifications.open();
            self.set_mode(Mode::Notifications, cx);
        }
    }

    fn toggle_calendar(&mut self, cx: &mut Context<Self>) {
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
        }
        cx.notify();
    }

    pub(super) fn show_calendar_month(
        &mut self,
        month: NaiveDate,
        today: NaiveDate,
        cx: &mut Context<Self>,
    ) {
        if let Some(calendar) = &mut self.calendar {
            calendar.show_month(month, today);
            cx.notify();
        }
    }

    fn date_label(&self, today: NaiveDate, cx: &Context<Self>) -> Stateful<Div> {
        div()
            .id("notch-date")
            .child(today.format("%a %d %b %Y").to_string())
            .when(
                self.page_switch.is_none()
                    && matches!(self.mode, Mode::Expanded(_) | Mode::Notifications),
                |date| {
                    date.cursor_pointer()
                        .hover(|style| style.text_color(rgb(0xba9cff)))
                        .on_click(cx.listener(|notch, _, _, cx| notch.toggle_calendar(cx)))
                },
            )
    }

    fn switch_page(&mut self, direction: PageDirection, cx: &mut Context<Self>) {
        if self.page_switch.is_some() {
            return;
        }
        let Mode::Expanded(Some(previous)) = self.mode else {
            return;
        };
        let Some(page) = previous.neighbor(direction, self.appearance.read(cx)) else {
            return;
        };
        self.page = Some(page);
        self.page_switch = Some((Instant::now(), direction, previous));
        self.set_mode(Mode::Expanded(self.page), cx);
    }

    fn page_arrow(
        &self,
        direction: PageDirection,
        opacity: f32,
        prompt_height: f32,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let left = matches!(direction, PageDirection::Left);
        let (id, icon) = if left {
            ("previous-page", "‹")
        } else {
            ("next-page", "›")
        };
        div()
            .id(id)
            .absolute()
            .top(px(((self.height + prompt_height - PAGE_ARROW_HEIGHT)
                / 2.0)
                .max(0.0)))
            .when(left, |arrow| arrow.left(px(0.0)))
            .when(!left, |arrow| arrow.right(px(0.0)))
            .w(px(PAGE_ARROW_WIDTH))
            .h(px(PAGE_ARROW_HEIGHT))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .text_size(px(26.0))
            .text_color(rgb(0xffffff))
            .opacity(opacity)
            .cursor_pointer()
            .hover(|arrow| arrow.bg(rgba(0xffffff20)))
            .child(icon)
            .on_click(cx.listener(move |this, _, _, cx| this.switch_page(direction, cx)))
    }

    fn open_notification_app(&mut self, key: ToastKey, cx: &mut Context<Self>) {
        if self.opening_notification {
            return;
        }
        let Some(toast) = self.notifications.find(key).cloned() else {
            return;
        };
        self.opening_notification = true;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let result = open_notification(toast, &executor).await;
            let _ = this.update(cx, |this, cx| {
                this.opening_notification = false;
                match result {
                    Ok(()) if this.mode == Mode::Notifications => this.set_mode(Mode::Compact, cx),
                    Ok(()) => {}
                    Err(error) => {
                        eprintln!("Failed to open the notification's source app: {error}");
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
            return;
        }
        let Ok(listener) = Listener::connect() else {
            return;
        };
        match listener.dismiss(key) {
            Ok(()) => {
                self.notifications.dismiss(key);
                if self.mode == Mode::Preview(key) {
                    self.set_mode(self.hover_mode(), cx);
                }
            }
            Err(error) => {
                eprintln!("Failed to dismiss a Windows notification: {error}");
                self.notifications.action_error =
                    Some((key, "Windows couldn’t dismiss this notification."));
            }
        }
        cx.notify();
    }

    fn clear_notifications(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Notifications || !self.notifications.can_clear() {
            return;
        }
        self.notifications.clear_failed = true;
        if let Ok(listener) = Listener::connect() {
            match listener.clear_all() {
                Ok(()) => self.notifications.clear_all(Instant::now()),
                Err(error) => eprintln!("Failed to clear Windows notifications: {error}"),
            }
        }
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
                && !self.always_minimal
                && !self.pomodoro.awaiting_choice()
                && self.prayer_banner.is_none()
                && matches!(
                    self.mode,
                    Mode::Compact | Mode::Collapsed | Mode::Preview(_)
                )
            {
                self.set_mode(Mode::Preview(key), cx);
                self.preview_timeout = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(4)).await;
                    let _ = this.update(cx, |notch, cx| {
                        if notch.mode == Mode::Preview(key) {
                            notch.set_mode(notch.hover_mode(), cx);
                        }
                    });
                }));
            }
            if changed {
                cx.notify();
            }
        }

        if let Mode::Preview(key) = self.mode
            && self.notifications.find(key).is_none()
        {
            self.set_mode(self.hover_mode(), cx);
        }
        if access_changed {
            cx.notify();
        }
    }

    fn sync_notification_artwork(&mut self, toasts: &[Toast], cx: &mut Context<Self>) {
        let keys: HashSet<_> = toasts.iter().map(|toast| toast.key).collect();
        let preview_key = self.shown_preview.as_ref().map(|preview| preview.toast.key);
        let clearing = self.notifications.is_clearing();
        self.notifications.artwork.retain(|key, image| {
            if clearing || preview_key == Some(*key) || keys.contains(key) {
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
        let clearing = self.notifications.is_clearing();
        self.notifications.icons.retain(|id, icon| {
            if clearing || preview_app == Some(id) || apps.contains_key(id) {
                return true;
            }
            if let Some(image) = icon.take() {
                cx.drop_image(image, None);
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
                            .and_then(render_icon)
                            .or_else(|| render_icon(&read_registered_icon(&id)?))
                            .or_else(|| render_icon_pixels(&read_shell_icon(&id)?));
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

    fn sync_placement(&self, window: &Window, cx: &App) {
        let settings = self.appearance.read(cx);
        let Some(monitor) = selected_monitor(&self.displays, settings.monitor.as_deref()) else {
            return;
        };
        let surface = Self::surface_size(self.compact_size.1, monitor.bounds.size);
        if let Err(error) = crate::windows::window::place_notch(
            window,
            cx,
            surface,
            self.visible_bounds(surface.width),
            settings.top_gap,
            monitor,
        ) {
            eprintln!("Failed to position the notch: {error}");
        }
    }

    fn visible_bounds(&self, surface_width: Pixels) -> Bounds<Pixels> {
        let width = self.width + self.volume_stretch.abs();
        let width = px(width).min(surface_width);
        let left = ((surface_width - width + px(self.volume_stretch)) / 2.0)
            .clamp(px(0.0), surface_width - width);
        Bounds::new(point(left, px(0.0)), size(width, px(self.height)))
    }

    fn open_settings(&mut self, cx: &mut Context<Self>) {
        let page = match self.mode {
            Mode::Expanded(Some(Page::PrayerTimes)) => Some(SettingsPage::PrayerTimes),
            Mode::Expanded(Some(Page::Pomodoro)) => Some(SettingsPage::Pomodoro),
            _ => None,
        };
        self.open_settings_page(page, cx);
    }

    fn open_settings_page(&mut self, page: Option<SettingsPage>, cx: &mut Context<Self>) {
        if self.calendar.is_some() {
            self.toggle_calendar(cx);
        }
        if self.page_switch.take().is_some() {
            cx.notify();
        }
        if let Some(handle) = self.settings_window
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

        self.settings_window = match SettingsView::open(
            self.appearance.clone(),
            self.updates.clone(),
            page.unwrap_or(SettingsPage::General),
            cx,
        ) {
            Ok(handle) => Some(handle),
            Err(error) => {
                eprintln!("Failed to open settings: {error}");
                None
            }
        };
    }
}

impl Render for Notch {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .relative()
            .size_full()
            .child(self.render_notch(window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::{AppearanceSettings, Page, PageDirection};

    #[test]
    fn page_arrows_follow_the_configured_order_and_wrap() {
        let mut settings = AppearanceSettings::default();
        settings.page_order = [
            Page::PrayerTimes,
            Page::Music,
            Page::Pomodoro,
            Page::FileShelf,
            Page::Clipboard,
        ];
        assert_eq!(
            Page::Music.neighbor(PageDirection::Left, &settings),
            Some(Page::PrayerTimes)
        );
        assert_eq!(
            Page::Music.neighbor(PageDirection::Right, &settings),
            Some(Page::Pomodoro)
        );
        assert_eq!(
            Page::PrayerTimes.neighbor(PageDirection::Left, &settings),
            Some(Page::Clipboard)
        );
        assert_eq!(
            Page::Clipboard.neighbor(PageDirection::Right, &settings),
            Some(Page::PrayerTimes)
        );
    }

    #[test]
    fn page_arrows_skip_hidden_pages_in_both_directions() {
        let mut settings = AppearanceSettings::default();
        settings.toggle_page_visibility(Page::FileShelf);
        settings.toggle_page_visibility(Page::Clipboard);
        settings.toggle_page_visibility(Page::PrayerTimes);
        assert_eq!(
            Page::Music.neighbor(PageDirection::Right, &settings),
            Some(Page::Pomodoro)
        );
        assert_eq!(
            Page::Pomodoro.neighbor(PageDirection::Left, &settings),
            Some(Page::Music)
        );

        settings.toggle_page_visibility(Page::Music);
        assert_eq!(settings.visible_pages().next(), Some(Page::Pomodoro));
        assert_eq!(
            Page::Pomodoro.neighbor(PageDirection::Right, &settings),
            None
        );
        assert_eq!(
            Page::Pomodoro.neighbor(PageDirection::Left, &settings),
            None
        );

        settings.toggle_page_visibility(Page::Pomodoro);
        assert_eq!(settings.visible_pages().next(), None);
        settings.toggle_page_visibility(Page::PrayerTimes);
        assert_eq!(settings.visible_pages().next(), Some(Page::PrayerTimes));
    }
}

impl Notch {
    fn update_banner(&mut self, now: Instant, cx: &mut Context<Self>) -> Option<String> {
        if self.pomodoro.awaiting_choice()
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
            .map(|_| format!("wi-notch {version} is available"))
    }

    fn render_notch(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let settings = self.appearance.read(cx);
        let screen = selected_monitor(&self.displays, settings.monitor.as_deref())
            .map(|monitor| monitor.bounds.size)
            .unwrap_or_else(|| window.viewport_size());
        let surface = Self::surface_size(self.compact_size.1, screen);
        let page_width = f32::from(screen.width).min(EXPANDED_SIZE.0);
        let update_banner = self.update_banner(now, cx);
        let pomodoro_prompt = self.pomodoro.awaiting_choice();
        let prompt_height = if pomodoro_prompt { PROMPT_HEIGHT } else { 0.0 };
        let panel_top = self.compact_size.1 + prompt_height;
        let resting_size = match self.mode {
            Mode::Compact => Some(self.compact_size),
            Mode::Collapsed if pomodoro_prompt => Some(self.compact_size),
            Mode::Collapsed => Some(COLLAPSED_SIZE),
            _ => None,
        };
        let window_hovered = if self.clipboard.dismissed
            || matches!(
                self.mode,
                Mode::Expanded(Some(Page::FileShelf | Page::Clipboard))
            ) {
            crate::windows::window::cursor_in_client_bounds(
                window,
                self.visible_bounds(surface.width),
            )
        } else {
            window.is_window_hovered()
        };
        if self.clipboard.dismissed && !window_hovered {
            self.clipboard.dismissed = false;
        }
        let hovered = !self.clipboard.dismissed
            && update_banner.is_none()
            && window_hovered
            && resting_size.is_none_or(|(width, height)| {
                // During a resize, only the centered resting area should open the player.
                let width = width.min(self.width);
                let height = height.min(self.height);
                let inset = (surface.width - px(width)) / 2.0;
                let bounds = Bounds::new(point(inset, px(0.0)), size(px(width), px(height)));
                crate::windows::window::cursor_in_client_bounds(window, bounds)
            });
        let was_hovered = self.hovered;
        self.track_hover(hovered, now, cx);
        if self.hovered != was_hovered {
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

        let page_transition = self.page_switch.and_then(|(started, direction, previous)| {
            page_transition_frame(now.saturating_duration_since(started), direction)
                .map(|frame| (frame, previous))
        });
        if page_transition.is_none() {
            self.page_switch = None;
        }
        let page_opacity = page_transition
            .as_ref()
            .map_or(1.0, |(frame, _)| frame.opacity);
        let page_offset = px(page_transition
            .as_ref()
            .map_or(0.0, |(frame, _)| frame.offset_x));

        let settings = self.appearance.read(cx);
        let background = settings.background.color();
        let rounded = settings.corners == Corners::Rounded;
        let sync_visualizer = settings.sync_visualizer;
        let prayer_city_id = settings.prayer_city_id;
        let can_switch_page = settings.visible_pages().count() > 1;
        let clear_opacity = self.notifications.clear_opacity(now);
        let show_notification_toolbar = self.notifications.can_clear() || clear_opacity.is_some();
        let toolbar_height = if show_notification_toolbar {
            TOOLBAR_HEIGHT
        } else {
            0.0
        };
        let calendar_open = self.calendar.is_some();
        let screen_height = f32::from(screen.height);
        let shelf_height = self
            .shelf
            .body_height(page_width)
            .min((screen_height - panel_top).max(0.0));
        let clipboard_height = clipboard::BODY_HEIGHT.min((screen_height - panel_top).max(0.0));
        let volume = self.volume_feedback.frame(now);
        let standalone_reminder = self.prayer_banner.filter(|_| {
            !pomodoro_prompt
                && matches!(
                    self.mode,
                    Mode::Compact | Mode::Collapsed | Mode::Preview(_)
                )
        });
        let volume_hud = volume.filter(|_| {
            !pomodoro_prompt
                && standalone_reminder.is_none()
                && update_banner.is_none()
                && matches!(self.mode, Mode::Compact | Mode::Collapsed)
        });
        let target = if calendar_open {
            (
                EXPANDED_SIZE.0,
                self.compact_size.1 + calendar::PANEL_HEIGHT,
            )
        } else if standalone_reminder.is_some() || update_banner.is_some() {
            (PREVIEW_WIDTH, PREVIEW_HEIGHT)
        } else if volume_hud.is_some() {
            VOLUME_HUD_SIZE
        } else {
            match self.mode {
                Mode::Compact => self.compact_size,
                Mode::Collapsed if pomodoro_prompt => self.compact_size,
                Mode::Collapsed => COLLAPSED_SIZE,
                Mode::Expanded(Some(Page::FileShelf)) => {
                    (page_width, self.compact_size.1 + shelf_height)
                }
                Mode::Expanded(Some(Page::Clipboard)) => {
                    (page_width, self.compact_size.1 + clipboard_height)
                }
                Mode::Expanded(Some(_)) => (page_width, EXPANDED_SIZE.1),
                Mode::Expanded(None) => (EXPANDED_SIZE.0, self.compact_size.1),
                Mode::Notifications => (
                    EXPANDED_SIZE.0,
                    self.compact_size.1 + toolbar_height + self.notifications.list_height(),
                ),
                Mode::Preview(_) => (PREVIEW_WIDTH, PREVIEW_HEIGHT),
            }
        };
        let target = (
            if pomodoro_prompt {
                page_width
            } else {
                target.0.min(page_width)
            },
            (target.1 + prompt_height).min(screen_height),
        );
        let current_size = (self.width, self.height);
        if target != self.target_size {
            let expanding =
                target.1 > self.height || (target.1 == self.height && target.0 > self.width);
            let duration = Duration::from_millis(settings.animation.duration_ms(expanding).into());
            self.target_size = target;
            self.animation = (current_size != target)
                .then(|| SizeAnimation::new(current_size, target, now, duration));
        }
        if let Some(animation) = &self.animation {
            let (width, height, finished) = animation.sample(now);
            self.width = width;
            self.height = height.min(screen_height);
            if finished {
                self.animation = None;
            }
        }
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
        let visible_page = match (shown_mode, &page_transition) {
            (Mode::Expanded(_), Some((frame, previous))) if !frame.incoming => Some(*previous),
            (Mode::Expanded(page), _) => page,
            _ => None,
        }
        .filter(|page| settings.page_visible(*page));
        let prayer_visible = visible_page == Some(Page::PrayerTimes);
        let prayer = if prayer_visible || self.mode == Mode::Expanded(Some(Page::PrayerTimes)) {
            let now = Utc::now();
            self.update_prayer_schedule(prayer_city_id, now);
            self.prayer_schedule
                .as_ref()
                .filter(|_| prayer_visible)
                .map(|schedule| (schedule, now))
        } else {
            None
        };
        let today = prayer.map_or_else(
            || Local::now().date_naive(),
            |(schedule, now)| now.with_timezone(&schedule.city.zone).date_naive(),
        );
        let volume_stretch = volume_hud.map_or(0.0, |frame| frame.stretch);
        if (self.width, self.height) != current_size || self.volume_stretch != volume_stretch {
            self.volume_stretch = volume_stretch;
            self.sync_placement(window, cx);
        }
        let bounds = self.visible_bounds(surface.width);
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
        let expansion = ((self.width - self.compact_size.0)
            / (full_width - self.compact_size.0).max(1.0))
        .clamp(0.0, 1.0);
        let list_height = self
            .notifications
            .list_height()
            .min((screen_height - panel_top - toolbar_height).max(0.0));
        // The prompt keeps the notch wide while the panel beneath it shrinks.
        let panel_expansion = if pomodoro_prompt && shown_mode != Mode::Expanded(None) {
            let panel_height = if shown_mode == Mode::Notifications {
                toolbar_height + list_height
            } else if visible_page == Some(Page::FileShelf) {
                shelf_height
            } else if visible_page == Some(Page::Clipboard) {
                clipboard_height
            } else {
                EXPANDED_SIZE.1 - self.compact_size.1
            };
            expansion.min(((self.height - panel_top) / panel_height.max(1.0)).clamp(0.0, 1.0))
        } else {
            expansion
        };

        let date_opacity = if volume_hud.is_some() || self.shown_preview.is_some() {
            0.0
        } else {
            ((expansion - 0.25) / 0.75).clamp(0.0, 1.0)
        };
        let wave = self
            .playback_started
            .filter(|_| {
                self.mode == Mode::Compact
                    && !calendar_open
                    && standalone_reminder.is_none()
                    && volume_hud.is_none()
                    && date_opacity == 0.0
                    && self.width >= self.compact_size.0 - 1.0
            })
            .map(|started| {
                let elapsed = now.saturating_duration_since(started);
                if sync_visualizer {
                    self.reactive_wave.frame(now, elapsed)
                } else {
                    WaveFrame::looping(elapsed)
                }
            });
        if self.animation.is_some()
            || page_transition.is_some()
            || clear_opacity.is_some()
            || volume.is_some_and(|frame| frame.animating)
            || wave.as_ref().is_some_and(|frame| frame.animating)
        {
            window.request_animation_frame();
        }
        let player_opacity = if closing.is_some() && switching_panels {
            1.0
        } else {
            ((panel_expansion - 0.55) / 0.40).clamp(0.0, 1.0)
        };
        let content_opacity = player_opacity * page_opacity;
        let page_body_visible = shown_calendar.is_none() && content_opacity > 0.0;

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
                self.mode == Mode::Expanded(Some(Page::FileShelf)) || self.shelf.gesture.is_some(),
                |notch| notch.child(Self::shelf_pointer_tracking(cx)),
            )
            .bg(rgb(background))
            .when(rounded, |notch| notch.rounded_xl())
            .text_color(rgb(0xffffff))
            .font_weight(FontWeight(600.0));

        if let Some((reminder, _)) = standalone_reminder {
            return notch
                .justify_center()
                .child(prayer_times::reminder_banner(reminder).opacity(player_opacity));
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
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update_banner_until = None;
                        this.open_settings_page(Some(SettingsPage::Update), cx);
                        cx.notify();
                    })),
            );
        }

        if let Some(volume) = volume_hud {
            let opacity = ((self.height - COLLAPSED_SIZE.1) / 22.0).clamp(0.0, 1.0);
            return notch.justify_center().child(
                volume_bar(volume)
                    .w(px((width - 30.0).max(0.0)))
                    .opacity(opacity),
            );
        }

        if self.mode == Mode::Collapsed && self.height <= COLLAPSED_SIZE.1 && !pomodoro_prompt {
            return notch;
        }

        if let Mode::Preview(key) = self.mode
            && let Some(toast) = self.notifications.find(key)
        {
            self.shown_preview = Some(ShownPreview {
                toast: toast.clone(),
                size: bounds.size,
            });
            let view = cx.weak_entity();
            return notch.child(
                self.notifications
                    .preview(
                        toast,
                        Some(move |key, cx: &mut App| {
                            let _ =
                                view.update(cx, |notch, cx| notch.dismiss_notification(key, cx));
                        }),
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_notifications(cx))),
            );
        }

        let header_opacity = if self.height < self.compact_size.1 && !pomodoro_prompt {
            ((self.height - COLLAPSED_SIZE.1) / (self.compact_size.1 - COLLAPSED_SIZE.1))
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        let header = div()
            .h(px(self.compact_size.1))
            .flex_none()
            .flex()
            .items_center()
            .opacity(header_opacity * clock_opacity);
        let header = if let Some((reminder, _)) = self.prayer_banner {
            header.child(prayer_times::reminder_banner(reminder))
        } else if let Some(volume) = volume {
            let available_width = (self.width - 88.0).clamp(0.0, 226.0);
            header.child(
                volume_bar(volume)
                    .w(px(available_width + volume.stretch.abs()))
                    .relative()
                    .left(px(volume.stretch / 2.0)),
            )
        } else {
            let header = header.when(page_transition.is_some(), |header| {
                header.relative().left(page_offset).opacity(page_opacity)
            });
            if let Some((schedule, now)) = prayer {
                header
                    .relative()
                    .w_full()
                    .justify_center()
                    .child(
                        prayer_times::header(
                            schedule,
                            now,
                            self.date_label(today, cx),
                            date_opacity,
                        )
                        .opacity(player_opacity),
                    )
                    .when(player_opacity < 1.0, |header| {
                        header.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(1.0 - player_opacity)
                                .child(self.clock.clone()),
                        )
                    })
            } else if self.mode == Mode::Compact && self.pomodoro.in_cycle() && date_opacity == 0.0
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
                            .child(self.compact_pomodoro(now)),
                    )
            } else {
                header
                    .when(date_opacity > 0.0, |header| {
                        let date_width = 104.0;
                        let gap = 8.0;
                        let shift = (date_width + gap) * (1.0 - date_opacity) / 2.0;
                        header
                            .relative()
                            .left(page_offset - px(shift))
                            .gap(px(gap))
                            .child(
                                self.date_label(today, cx)
                                    .w(px(date_width))
                                    .whitespace_nowrap()
                                    .opacity(date_opacity)
                                    .text_size(px(12.0)),
                            )
                    })
                    .child(self.clock.clone())
            }
        };

        let header = header.when_some(wave, |header, frame| {
            header.relative().w_full().justify_center().child(
                frame
                    .bars()
                    .absolute()
                    .right(px(10.0))
                    .top(px(0.0))
                    .bottom(px(0.0)),
            )
        });

        notch
            .child(header)
            .when(pomodoro_prompt, |notch| {
                notch.child(self.pomodoro_prompt(cx))
            })
            .when_some(shown_calendar, |notch, calendar| {
                notch.child(calendar.panel(today, cx).opacity(player_opacity))
            })
            .when(
                visible_page == Some(Page::Music) && page_body_visible,
                |notch| {
                    notch.child(
                        div()
                            .relative()
                            .flex_none()
                            .left(page_offset)
                            .opacity(content_opacity)
                            .child(self.music_player.clone()),
                    )
                },
            )
            .when_some(
                prayer.filter(|_| page_body_visible),
                |notch, (schedule, now)| {
                    notch.child(
                        prayer_times::panel(schedule, now, background)
                            .relative()
                            .flex_none()
                            .left(page_offset)
                            .opacity(content_opacity),
                    )
                },
            )
            .when(
                visible_page == Some(Page::Pomodoro) && page_body_visible,
                |notch| {
                    notch.child(
                        self.pomodoro_panel(now, cx)
                            .relative()
                            .flex_none()
                            .left(page_offset)
                            .opacity(content_opacity),
                    )
                },
            )
            .when(
                visible_page == Some(Page::FileShelf) && page_body_visible,
                |notch| {
                    notch.child(
                        self.shelf_panel(page_width, shelf_height, cx)
                            .relative()
                            .left(page_offset)
                            .opacity(content_opacity),
                    )
                },
            )
            .when(
                visible_page == Some(Page::Clipboard) && page_body_visible,
                |notch| {
                    notch.child(
                        self.clipboard_panel(page_width, clipboard_height, cx)
                            .relative()
                            .left(page_offset)
                            .opacity(content_opacity),
                    )
                },
            )
            .when(page_transition.is_some(), |notch| {
                notch.child(
                    div()
                        .absolute()
                        .top(px(panel_top))
                        .bottom(px(0.0))
                        .left(px(PAGE_ARROW_WIDTH))
                        .right(px(PAGE_ARROW_WIDTH))
                        .occlude(),
                )
            })
            .when(
                shown_calendar.is_none()
                    && can_switch_page
                    && matches!(shown_mode, Mode::Expanded(Some(_)))
                    && player_opacity > 0.0,
                |notch| {
                    notch
                        .child(self.page_arrow(
                            PageDirection::Left,
                            player_opacity,
                            prompt_height,
                            cx,
                        ))
                        .child(self.page_arrow(
                            PageDirection::Right,
                            player_opacity,
                            prompt_height,
                            cx,
                        ))
                },
            )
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
                                    cx.listener(|this, _, _, cx| this.clear_notifications(cx)),
                                ))
                            })
                            .child(self.notifications.panel(
                                list_height,
                                window,
                                cx.listener(move |this, event: &ScrollEvent, window, cx| {
                                    if this.notifications.scroll(
                                        list_height,
                                        event.delta,
                                        window.line_height(),
                                    ) {
                                        cx.notify();
                                    }
                                }),
                                cx.listener(|this, _, _, cx| this.request_notification_access(cx)),
                                move |key, cx| {
                                    let _ = view
                                        .update(cx, |this, cx| this.open_notification_app(key, cx));
                                },
                                move |key, cx| {
                                    let _ = dismiss_view.update(cx, |notch, cx| {
                                        notch.dismiss_notification(key, cx)
                                    });
                                },
                            ))
                            .when(clear_opacity.is_some(), |panel| {
                                panel.child(div().absolute().inset_0().occlude())
                            })
                            .opacity(player_opacity * clear_opacity.unwrap_or(1.0)),
                    )
                },
            )
            .when(
                matches!(shown_mode, Mode::Expanded(_) | Mode::Notifications)
                    && player_opacity > 0.0,
                |notch| {
                    notch
                        .child(
                            self.notifications.bell().opacity(player_opacity).on_click(
                                cx.listener(|this, _, _, cx| this.toggle_notifications(cx)),
                            ),
                        )
                        .child(
                            div()
                                .id("open-settings")
                                .absolute()
                                .top(px(5.0))
                                .right(px(12.0))
                                .size(px(25.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded_md()
                                .opacity(player_opacity)
                                .cursor_pointer()
                                .hover(|style| style.bg(rgba(0xffffff20)))
                                .font_family("Segoe UI Symbol")
                                .text_size(px(16.0))
                                .child("⚙")
                                .on_click(cx.listener(|this, _, _, cx| this.open_settings(cx))),
                        )
                },
            )
            .when(closing.is_some() && player_opacity > 0.0, |notch| {
                notch.child(
                    div()
                        .absolute()
                        .top(px(if pomodoro_prompt { panel_top } else { 0.0 }))
                        .right(px(0.0))
                        .bottom(px(0.0))
                        .left(px(0.0))
                        .occlude(),
                )
            })
            .when_some(
                self.shown_preview
                    .as_ref()
                    .filter(|_| preview_opacity > 0.0),
                |notch, preview| {
                    notch.child(
                        self.notifications
                            .preview(&preview.toast, None::<fn(ToastKey, &mut App)>)
                            .absolute()
                            .top(px(0.0))
                            .left((bounds.size.width - preview.size.width) / 2.0)
                            .w(preview.size.width)
                            .h(preview.size.height)
                            .opacity(preview_opacity),
                    )
                },
            )
    }
}
