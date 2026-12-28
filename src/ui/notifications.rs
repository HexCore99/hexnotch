use crate::ui::button::PressFeedback;
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    sync::Arc,
    time::{Duration, Instant},
};

use ::image::{
    DynamicImage, Frame, ImageReader, Limits, RgbaImage,
    imageops::{FilterType, crop_imm},
};
use gpui::{prelude::*, *};

use crate::windows::notifications::{Access, Toast, ToastKey};

const ROW_HEIGHT: f32 = 70.0;
const ROW_GAP: f32 = 6.0;
const ROW_STRIDE: f32 = ROW_HEIGHT + ROW_GAP;
const LIST_PADDING: f32 = 4.0;
const MAX_ROWS: usize = 6;
pub(super) const MAX_LIST_HEIGHT: f32 = rows_height(MAX_ROWS);
pub(super) const TOOLBAR_HEIGHT: f32 = 28.0;
const SCROLL_DURATION: Duration = Duration::from_millis(120);
const ROW_FADE_DURATION: Duration = Duration::from_millis(240);
const CLEAR_FADE_DURATION: Duration = Duration::from_millis(220);
const ICON_SIZE: u32 = 18;
pub const PREVIEW_HEIGHT: f32 = 64.0;

pub(super) struct NotificationIcon {
    pub image: Arc<RenderImage>,
    brightness: u8,
}

impl NotificationIcon {
    fn backdrop(&self, theme: super::palette::Palette) -> Option<u32> {
        match (theme.light(), self.brightness) {
            (true, 192..) => Some(0x343642),
            (false, ..=64) => Some(0xe5e6ed),
            _ => None,
        }
    }
}

#[derive(Default)]
struct ScrollAnimation {
    from: f32,
    target: f32,
    started: Option<Instant>,
}

impl ScrollAnimation {
    fn position(&self, now: Instant) -> (f32, bool) {
        let Some(started) = self.started else {
            return (self.target, false);
        };
        let progress =
            (now.duration_since(started).as_secs_f32() / SCROLL_DURATION.as_secs_f32()).min(1.0);
        let eased = 1.0 - (1.0 - progress).powi(2);
        (
            self.from + (self.target - self.from) * eased,
            progress < 1.0,
        )
    }

    fn scroll_by(&mut self, delta: f32, max: f32, precise: bool, now: Instant) -> bool {
        let current = self.position(now).0.clamp(0.0, max);
        let target = self.target.clamp(0.0, max);
        // Reverse immediately if the user spins the wheel the other way.
        let base = if precise || (target - current) * delta < 0.0 {
            current
        } else {
            target
        };
        let next = (base + delta).clamp(0.0, max);
        if next == target && !precise {
            return false;
        }

        self.from = current;
        self.target = next;
        self.started = (!precise && next != current).then_some(now);
        true
    }
}

const fn rows_height(count: usize) -> f32 {
    (count as f32 * ROW_STRIDE - ROW_GAP).max(0.0) + 2.0 * LIST_PADDING
}

fn row_opacity(top: f32, viewport_height: f32) -> f32 {
    let visible = ((top + ROW_HEIGHT).min(viewport_height) - top.max(0.0)).max(0.0);
    (visible / ROW_HEIGHT).clamp(0.0, 1.0)
}

fn fade_in_progress(entered: Instant, now: Instant) -> f32 {
    (now.duration_since(entered).as_secs_f32() / ROW_FADE_DURATION.as_secs_f32()).min(1.0)
}

struct ClearingRows {
    items: Vec<Toast>,
    scroll_offset: f32,
    started: Instant,
}

pub struct Notifications {
    pub access: Access,
    pub requesting: bool,
    pub icons: HashMap<String, Option<NotificationIcon>>,
    pub artwork: HashMap<ToastKey, Option<Arc<RenderImage>>>,
    pub action_error: Option<(ToastKey, &'static str)>,
    pub clear_failed: bool,
    pub clearing: bool,
    cleared_at: Option<Instant>,
    clearing_rows: Option<ClearingRows>,
    scroll: ScrollAnimation,
    visible_since: HashMap<ToastKey, Instant>,
    items: Vec<Toast>,
    unread: HashSet<ToastKey>,
    dismissed: HashSet<ToastKey>,
    initialized: bool,
}

impl Notifications {
    pub fn new(access: Access) -> Self {
        Self {
            access,
            requesting: false,
            icons: HashMap::new(),
            artwork: HashMap::new(),
            action_error: None,
            clear_failed: false,
            clearing: false,
            cleared_at: None,
            clearing_rows: None,
            scroll: ScrollAnimation::default(),
            visible_since: HashMap::new(),
            items: Vec::new(),
            unread: HashSet::new(),
            dismissed: HashSet::new(),
            initialized: false,
        }
    }

    pub fn set_access(
        &mut self,
        access: Access,
        mut drop_image: impl FnMut(Arc<RenderImage>),
    ) -> bool {
        if self.access == access {
            return false;
        }
        self.access = access;
        if access != Access::Allowed {
            self.items.clear();
            self.unread.clear();
            self.dismissed.clear();
            self.action_error = None;
            self.clear_failed = false;
            self.clearing_rows = None;
            self.initialized = false;
            self.scroll = ScrollAnimation::default();
            self.visible_since.clear();
            for image in self.icons.drain().filter_map(|(_, image)| image) {
                drop_image(image.image);
            }
            for image in self.artwork.drain().filter_map(|(_, image)| image) {
                drop_image(image);
            }
        }
        true
    }

    pub fn sync(&mut self, mut items: Vec<Toast>, open: bool) -> (bool, Option<ToastKey>) {
        if !self.dismissed.is_empty() {
            // A poll started before the click can still contain the dismissed toast.
            self.dismissed
                .retain(|key| items.iter().any(|toast| toast.key == *key));
            items.retain(|toast| !self.dismissed.contains(&toast.key));
        }
        let changed = !self.initialized || self.items != items;
        if !changed {
            return (false, None);
        }

        let current: HashSet<_> = items.iter().map(|toast| toast.key).collect();
        self.unread.retain(|key| current.contains(key));
        let mut newest = None;
        if self.initialized {
            let previous: HashSet<_> = self.items.iter().map(|toast| toast.key).collect();
            for toast in items.iter().filter(|toast| !previous.contains(&toast.key)) {
                newest.get_or_insert(toast.key);
                if !open {
                    self.unread.insert(toast.key);
                }
            }
        }
        if open && self.scroll.target > 0.0 {
            let offset = self.scroll.position(Instant::now()).0;
            let first = ((offset - LIST_PADDING) / ROW_STRIDE).floor().max(0.0) as usize;
            if let Some(anchor) = self.items.get(first)
                && let Some(index) = items.iter().position(|toast| toast.key == anchor.key)
            {
                // Keep the first visible card in place when the rows above it change.
                let shift = (index as f32 - first as f32) * ROW_STRIDE;
                self.scroll.from = (self.scroll.from + shift).max(0.0);
                self.scroll.target = (self.scroll.target + shift).max(0.0);
            }
        }
        self.initialized = true;
        self.items = items;
        (true, newest)
    }

    pub fn open(&mut self) {
        self.clearing_rows = None;
        self.mark_read();
        self.action_error = None;
        self.clear_failed = false;
        self.scroll = ScrollAnimation::default();
        self.visible_since.clear();
    }

    pub fn mark_read(&mut self) {
        self.unread.clear();
    }

    pub fn find(&self, key: ToastKey) -> Option<&Toast> {
        self.items.iter().find(|toast| toast.key == key)
    }

    pub fn dismiss(&mut self, key: ToastKey) {
        self.dismissed.insert(key);
        self.items.retain(|toast| toast.key != key);
        self.unread.remove(&key);
        self.visible_since.remove(&key);
    }

    pub fn clear_all(&mut self, now: Instant) {
        let items = std::mem::take(&mut self.items);
        self.dismissed.extend(items.iter().map(|toast| toast.key));
        self.clearing_rows = Some(ClearingRows {
            items,
            scroll_offset: self.scroll.position(now).0,
            started: now,
        });
        self.cleared_at = Some(now);
        self.mark_read();
        self.action_error = None;
        self.clear_failed = false;
        self.scroll = ScrollAnimation::default();
    }

    pub fn begin_clear(&mut self) -> Vec<ToastKey> {
        self.clearing = true;
        self.clear_failed = false;
        self.items.iter().map(|toast| toast.key).collect()
    }

    pub fn finish_clear(&mut self, requested: &[ToastKey], cleared: &[ToastKey], now: Instant) {
        self.clearing = false;
        let failed = requested.iter().any(|key| !cleared.contains(key));
        if !failed && self.items.iter().all(|toast| cleared.contains(&toast.key)) {
            self.clear_all(now);
        } else {
            // Keep notifications arriving while Windows was clearing the snapshot.
            for key in cleared {
                self.dismiss(*key);
            }
            self.cleared_at = Some(now);
        }
        self.clear_failed = failed;
    }

    pub fn is_clearing(&self) -> bool {
        self.clearing_rows.is_some()
    }

    pub fn clear_opacity(&mut self, now: Instant) -> Option<f32> {
        let clearing = self.clearing_rows.as_ref()?;
        let elapsed = now.saturating_duration_since(clearing.started);
        if elapsed >= CLEAR_FADE_DURATION {
            self.clearing_rows = None;
            self.visible_since.clear();
            return None;
        }
        Some(1.0 - elapsed.as_secs_f32() / CLEAR_FADE_DURATION.as_secs_f32())
    }

    pub fn was_cleared_since(&self, started: Instant) -> bool {
        self.cleared_at
            .is_some_and(|cleared_at| cleared_at >= started)
    }

    pub fn can_clear(&self) -> bool {
        self.access == Access::Allowed
            && !self.clearing
            && !self.is_clearing()
            && !self.items.is_empty()
    }

    pub fn list_height(&self) -> f32 {
        let items = self
            .clearing_rows
            .as_ref()
            .map_or(&self.items, |clearing| &clearing.items);
        if items.is_empty() {
            84.0
        } else {
            rows_height(items.len().min(MAX_ROWS))
        }
    }

    pub fn scroll(&mut self, height: f32, delta: ScrollDelta, line_height: Pixels) -> bool {
        let pixels = delta.pixel_delta(line_height);
        let distance = -f32::from(if pixels.y == px(0.0) {
            pixels.x
        } else {
            pixels.y
        });
        let max = (rows_height(self.items.len()) - height.max(0.0)).max(0.0);
        distance != 0.0
            && self
                .scroll
                .scroll_by(distance, max, delta.precise(), Instant::now())
    }

    pub fn has_unread(&self) -> bool {
        !self.unread.is_empty()
    }

    pub fn toolbar(
        &self,
        theme: super::palette::Palette,
        clear: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Div {
        div()
            .h(px(TOOLBAR_HEIGHT))
            .px(px(12.0))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .when(self.clear_failed, |toolbar| {
                toolbar.child(
                    div()
                        .text_color(rgb(theme.warning()))
                        .child("Some notifications couldn’t be cleared."),
                )
            })
            .child(
                div()
                    .id("clear-all-notifications")
                    .ml_auto()
                    .h(px(24.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .rounded_md()
                    .bg(rgb(theme.control))
                    .text_color(rgb(theme.ink()))
                    .child(if self.clearing {
                        "Clearing…"
                    } else {
                        "Clear all"
                    })
                    .when(!self.clearing, |button| {
                        button
                            .cursor_pointer()
                            .hover(|button| button.bg(rgb(theme.hover)))
                            .on_press(clear)
                    }),
            )
    }

    pub fn panel(
        &mut self,
        theme: super::palette::Palette,
        height: f32,
        window: &Window,
        enable: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        open_app: impl Fn(ToastKey, &mut App) + Clone + 'static,
        dismiss: impl Fn(ToastKey, &mut App) + Clone + 'static,
    ) -> Stateful<Div> {
        let height = height.max(0.0);
        let panel = div()
            .id("notifications-scroll")
            .w_full()
            .h(px(height))
            .relative()
            .overflow_hidden()
            .px(px(12.0));
        let clearing = self.clearing_rows.as_ref();
        let items = clearing.map_or(self.items.as_slice(), |rows| rows.items.as_slice());
        if self.access == Access::Allowed && !items.is_empty() {
            let now = Instant::now();
            let (offset, mut animating) = clearing.map_or_else(
                || self.scroll.position(now),
                |rows| (rows.scroll_offset, false),
            );
            let offset = offset.clamp(0.0, (rows_height(items.len()) - height).max(0.0));

            // Lay out one extra card at each edge before it starts entering the viewport.
            let first_visible = ((offset - LIST_PADDING) / ROW_STRIDE).floor().max(0.0) as usize;
            let first = first_visible.saturating_sub(1);
            let end = ((offset + height - LIST_PADDING) / ROW_STRIDE)
                .ceil()
                .max(0.0) as usize;
            let end = (end + 1).min(items.len());
            let first_top = LIST_PADDING + first as f32 * ROW_STRIDE - offset;
            let visible = &items[first..end];
            self.visible_since
                .retain(|key, _| visible.iter().any(|toast| toast.key == *key));
            let mut rows = Vec::with_capacity(visible.len());
            for (index, toast) in visible.iter().enumerate() {
                let top = first_top + index as f32 * ROW_STRIDE;
                let edge = row_opacity(top, height);
                let opacity = if edge == 0.0 {
                    self.visible_since.remove(&toast.key);
                    0.0
                } else {
                    let entered = *self.visible_since.entry(toast.key).or_insert(now);
                    let fade = fade_in_progress(entered, now);
                    animating |= fade < 1.0;
                    edge * fade
                };
                rows.push(
                    self.row(theme, toast, open_app.clone(), dismiss.clone())
                        .opacity(opacity),
                );
            }
            if animating {
                window.request_animation_frame();
            }
            return panel.child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .right(px(12.0))
                    .top(px(first_top))
                    .flex()
                    .flex_col()
                    .gap(px(ROW_GAP))
                    .children(rows),
            );
        }
        self.visible_since.clear();

        let message = match self.access {
            Access::Unavailable => "Windows notification access is unavailable.",
            Access::Denied => {
                "Allow HexNotch in Windows Settings under Privacy & security → Notifications."
            }
            Access::Unspecified if self.requesting => "Waiting for Windows permission…",
            Access::Unspecified => {
                "Allow HexNotch to read the notifications Windows shows from your apps."
            }
            Access::Allowed if !self.initialized => "Checking Windows notifications…",
            Access::Allowed => "No notifications",
        };
        panel.overflow_y_scroll().child(
            div()
                .py(px(8.0))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(6.0))
                .text_size(px(12.0))
                .text_color(rgb(theme.muted()))
                .child(message)
                .when(
                    self.access == Access::Unspecified && !self.requesting,
                    |body| {
                        body.child(
                            div()
                                .id("enable-notifications")
                                .px(px(8.0))
                                .py(px(4.0))
                                .rounded_md()
                                .bg(rgb(theme.control))
                                .text_color(rgb(theme.ink()))
                                .cursor_pointer()
                                .hover(|style| style.bg(rgb(theme.hover)))
                                .child("Enable Windows notifications")
                                .on_press(enable),
                        )
                    },
                ),
        )
    }

    pub fn preview(
        &self,
        theme: super::palette::Palette,
        toast: &Toast,
        dismiss: Option<impl Fn(ToastKey, &mut App) + 'static>,
    ) -> Stateful<Div> {
        let key = toast.key;
        div()
            .id("notification-preview")
            .size_full()
            .pl(px(14.0))
            .pr(px(34.0))
            .relative()
            .flex()
            .items_center()
            .gap(px(8.0))
            .when(dismiss.is_some(), |preview| preview.cursor_pointer())
            .child(
                div()
                    .relative()
                    .flex_none()
                    .child(self.icon_tile(theme, toast, None))
                    .when(!self.unread.is_empty(), |icon| {
                        icon.child(
                            div()
                                .absolute()
                                .top(px(-2.0))
                                .right(px(-2.0))
                                .size(px(7.0))
                                .rounded_full()
                                .bg(rgb(0xf54b55)),
                        )
                    }),
            )
            .child(message(theme, toast, self.error_message(key), true))
            .children(self.artwork_thumbnail(key))
            .child(
                div()
                    .absolute()
                    .right(px(5.0))
                    .bottom(px(8.0))
                    .w(px(25.0))
                    .text_center()
                    .text_size(px(10.0))
                    .text_color(rgb(theme.muted()))
                    .child("now"),
            )
            .child(dismiss_button(
                theme,
                dismiss.map(|dismiss| move |cx: &mut App| dismiss(key, cx)),
            ))
    }

    fn row(
        &self,
        theme: super::palette::Palette,
        toast: &Toast,
        open_app: impl Fn(ToastKey, &mut App) + 'static,
        dismiss: impl Fn(ToastKey, &mut App) + 'static,
    ) -> Stateful<Div> {
        let key = toast.key;
        div()
            .id(SharedString::from(format!(
                "notification-{}-{}",
                key.id, key.created
            )))
            .h(px(ROW_HEIGHT))
            .flex_none()
            .relative()
            .rounded_lg()
            .bg(rgb(theme.card))
            .text_color(rgb(theme.ink()))
            .flex()
            .items_center()
            .gap(px(10.0))
            .px(px(8.0))
            .pr(px(34.0))
            .child(self.icon_tile(theme, toast, Some(app_accent(toast))))
            .child(message(theme, toast, self.error_message(key), false))
            .children(self.artwork_thumbnail(key))
            .child(dismiss_button(
                theme,
                Some(move |cx: &mut App| dismiss(key, cx)),
            ))
            .when(!toast.app_id.is_empty(), |row| {
                row.cursor_pointer()
                    .hover(|style| style.bg(rgb(theme.hover)))
                    .on_press(move |_, _, cx| open_app(key, cx))
            })
    }

    fn error_message(&self, key: ToastKey) -> Option<&'static str> {
        self.action_error
            .filter(|(failed_key, _)| *failed_key == key)
            .map(|(_, message)| message)
    }

    fn artwork_thumbnail(&self, key: ToastKey) -> Option<Img> {
        let image = self.artwork.get(&key)?.as_ref()?;
        let size = image.size(0);
        // Reserve only the displayed width so square and portrait art don't
        // take text space with empty horizontal padding.
        let width = (48.0 * size.width.0 as f32 / size.height.0.max(1) as f32).clamp(1.0, 68.0);
        Some(
            img(image.clone())
                .w(px(width))
                .h(px(48.0))
                .flex_none()
                .rounded_md()
                .object_fit(ObjectFit::Contain),
        )
    }

    fn icon_tile(&self, theme: super::palette::Palette, toast: &Toast, accent: Option<u32>) -> Div {
        let fallback = || {
            toast
                .app_name
                .chars()
                .next()
                .unwrap_or('W')
                .to_uppercase()
                .to_string()
        };
        let tile = div()
            .size(px(24.0))
            .flex_none()
            .rounded_md()
            .text_size(px(12.0))
            .flex()
            .items_center()
            .justify_center();
        match self.icons.get(&toast.app_id).and_then(Option::as_ref) {
            Some(icon) => tile
                .when_some(icon.backdrop(theme), |tile, color| tile.bg(rgb(color)))
                .child(
                    img(icon.image.clone())
                        .size(px(ICON_SIZE as f32))
                        .object_fit(ObjectFit::Contain),
                ),
            None => tile
                .bg(rgb(accent.unwrap_or(theme.control)))
                .when(accent.is_some(), |tile| tile.text_color(rgb(0x151515)))
                .child(fallback()),
        }
    }
}

fn dismiss_button(
    theme: super::palette::Palette,
    dismiss: Option<impl Fn(&mut App) + 'static>,
) -> Stateful<Div> {
    div()
        .id("dismiss-notification")
        .absolute()
        .top(px(5.0))
        .right(px(5.0))
        .size(px(25.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded_md()
        .text_size(px(17.0))
        .text_color(rgb(crate::icons::red(theme.light())))
        .child("×")
        .when_some(dismiss, |button, dismiss| {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(theme.hover)).text_color(rgb(theme.ink())))
                .on_press(move |_, _, cx| {
                    cx.stop_propagation();
                    dismiss(cx);
                })
        })
}

fn app_accent(toast: &Toast) -> u32 {
    const COLORS: [u32; 4] = [0x64db88, 0x66acff, 0xbea6f5, 0xf2b974];
    let source = if toast.app_id.is_empty() {
        &toast.app_name
    } else {
        &toast.app_id
    };
    let index = source.bytes().map(usize::from).sum::<usize>() % COLORS.len();
    COLORS[index]
}

pub(super) fn render_icon_pixels(pixels: &RgbaImage) -> Option<Arc<RenderImage>> {
    Some(render_image(resize_icon(trim_transparent_padding(pixels)?)))
}

pub(super) fn render_notification_icon(bytes: &[u8]) -> Option<NotificationIcon> {
    render_notification_icon_pixels(&decode_image(bytes, 2048)?.into_rgba8())
}

pub(super) fn render_notification_icon_pixels(pixels: &RgbaImage) -> Option<NotificationIcon> {
    let pixels = trim_transparent_padding(pixels)?;
    let brightness = icon_brightness(&pixels);
    Some(NotificationIcon {
        image: render_image(resize_icon(pixels)),
        brightness,
    })
}

fn icon_brightness(pixels: &RgbaImage) -> u8 {
    // Ignore transparent padding and weight antialiased edges by coverage.
    // Compute once during loading, never during rendering or theme transitions.
    let (mut light, mut coverage) = (0_u64, 0_u64);
    for pixel in pixels.pixels() {
        let alpha = u64::from(pixel[3]);
        light += (54 * u64::from(pixel[0]) + 183 * u64::from(pixel[1]) + 19 * u64::from(pixel[2]))
            * alpha;
        coverage += alpha;
    }
    (light / (coverage.max(1) * 256)) as u8
}

pub(super) fn render_artwork(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let pixels = decode_image(bytes, 2048)?.thumbnail(136, 96).into_rgba8();
    Some(render_image(pixels))
}

fn decode_image(bytes: &[u8], max_dimension: u32) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(max_dimension);
    limits.max_image_height = Some(max_dimension);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);

    reader.decode().ok()
}

pub(super) fn render_image(mut pixels: RgbaImage) -> Arc<RenderImage> {
    // GPUI stores render images in BGRA format.
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(pixels)]))
}

fn resize_icon(mut pixels: RgbaImage) -> RgbaImage {
    // Filter a 2× image before GPUI draws it. Premultiply alpha so transparent
    // pixels don't darken the edges of the logo during downscaling.
    for pixel in pixels.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel.0[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    let mut resized = DynamicImage::ImageRgba8(pixels)
        .resize(ICON_SIZE * 2, ICON_SIZE * 2, FilterType::Lanczos3)
        .into_rgba8();

    for pixel in resized.pixels_mut() {
        let alpha = u16::from(pixel[3]);
        if alpha > 0 {
            for channel in &mut pixel.0[..3] {
                *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
    resized
}

fn trim_transparent_padding(pixels: &RgbaImage) -> Option<RgbaImage> {
    let (mut left, mut top, mut right, mut bottom) = (pixels.width(), pixels.height(), 0, 0);
    for (x, y, pixel) in pixels.enumerate_pixels() {
        if pixel[3] >= 16 {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x + 1);
            bottom = bottom.max(y + 1);
        }
    }
    if right <= left || bottom <= top {
        return None;
    }

    Some(crop_imm(pixels, left, top, right - left, bottom - top).to_image())
}

fn message(
    theme: super::palette::Palette,
    toast: &Toast,
    error: Option<&str>,
    preview: bool,
) -> Div {
    let subtitle = error.unwrap_or(if toast.body.is_empty() {
        &toast.app_name
    } else {
        &toast.body
    });
    div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .when(preview, |title| {
                    title.line_height(px(15.0)).line_clamp(2).text_ellipsis()
                })
                .when(!preview, |title| title.truncate())
                .child(toast.title.clone()),
        )
        .child(
            div()
                .overflow_hidden()
                .line_clamp(2)
                .when(preview, |body| body.line_height(px(14.0)).text_ellipsis())
                .text_size(px(11.0))
                .font_weight(FontWeight::NORMAL)
                .text_color(rgb(theme.muted()))
                .child(subtitle.to_owned()),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn transparent_logos_get_contrast_only_on_the_theme_that_needs_it() {
        use super::render_notification_icon_pixels;
        use crate::appearance::Background;
        let light = Background::Light.into();
        let dark = Background::Black.into();
        let mut pixels = RgbaImage::from_pixel(32, 32, Rgba([0, 0, 0, 0]));
        pixels.put_pixel(16, 16, Rgba([255, 255, 255, 255]));
        pixels.put_pixel(17, 16, Rgba([255, 255, 255, 64]));
        let white = render_notification_icon_pixels(&pixels).unwrap();
        assert_eq!(white.backdrop(light), Some(0x343642));
        assert_eq!(white.backdrop(dark), None);
        pixels.put_pixel(16, 16, Rgba([0, 0, 0, 255]));
        pixels.put_pixel(17, 16, Rgba([0, 0, 0, 64]));
        let black = render_notification_icon_pixels(&pixels).unwrap();
        assert_eq!(black.backdrop(light), None);
        assert_eq!(black.backdrop(dark), Some(0xe5e6ed));
        let blue = render_notification_icon_pixels(&RgbaImage::from_pixel(
            18,
            18,
            Rgba([0, 150, 240, 255]),
        ))
        .unwrap();
        assert_eq!(blue.backdrop(light), None);
        assert_eq!(blue.backdrop(dark), None);
    }

    use super::{
        CLEAR_FADE_DURATION, ICON_SIZE, Notifications, ROW_FADE_DURATION, ROW_HEIGHT, ROW_STRIDE,
        SCROLL_DURATION, ScrollAnimation, fade_in_progress, resize_icon, row_opacity,
        trim_transparent_padding,
    };
    use crate::windows::notifications::{Access, Toast, ToastKey};
    use ::image::{Rgba, RgbaImage};
    use std::time::{Duration, Instant};

    #[test]
    fn wheel_animation_accumulates_and_reverses_from_the_visible_offset() {
        let start = Instant::now();
        let mut scroll = ScrollAnimation::default();
        assert!(scroll.scroll_by(60.0, 100.0, false, start));
        assert_eq!(scroll.position(start), (0.0, true));

        let next = start + Duration::from_millis(40);
        let visible = scroll.position(next).0;
        assert!((0.0..60.0).contains(&visible));
        assert!(scroll.scroll_by(60.0, 100.0, false, next));
        assert_eq!(scroll.position(next).0, visible);
        assert_eq!(scroll.target, 100.0);

        assert!(scroll.scroll_by(-60.0, 100.0, false, next));
        assert_eq!(scroll.position(next).0, visible);
        assert_eq!(scroll.position(next + SCROLL_DURATION), (0.0, false));
    }

    #[test]
    fn rows_fade_at_both_viewport_edges() {
        let viewport = 300.0;
        assert_eq!(row_opacity(-ROW_HEIGHT, viewport), 0.0);
        assert_eq!(row_opacity(-ROW_HEIGHT / 2.0, viewport), 0.5);
        assert_eq!(row_opacity(0.0, viewport), 1.0);
        assert_eq!(row_opacity(viewport - ROW_HEIGHT, viewport), 1.0);
        assert_eq!(row_opacity(viewport - ROW_HEIGHT / 2.0, viewport), 0.5);
        assert_eq!(row_opacity(viewport, viewport), 0.0);
    }

    #[test]
    fn entering_rows_keep_fading_after_the_wheel_stops() {
        let start = Instant::now();
        assert_eq!(fade_in_progress(start, start), 0.0);
        assert!(fade_in_progress(start, start + SCROLL_DURATION) < 1.0);
        assert_eq!(fade_in_progress(start, start + ROW_FADE_DURATION), 1.0);
    }

    #[test]
    fn a_new_notification_keeps_the_scrolled_rows_in_place() {
        let mut notifications = Notifications::new(Access::Allowed);
        let mut items: Vec<_> = (1..=12).rev().map(|id| toast(id, id.into())).collect();
        notifications.sync(items.clone(), true);
        let start = Instant::now();
        let offset = 2.5 * ROW_STRIDE;
        notifications.scroll.scroll_by(offset, 300.0, true, start);

        items.insert(0, toast(13, 13));
        notifications.sync(items, true);
        assert_eq!(
            notifications.scroll.position(start),
            (offset + ROW_STRIDE, false)
        );
    }

    fn toast(id: u32, created: i64) -> Toast {
        Toast {
            key: ToastKey { id, created },
            app_name: "Test".into(),
            app_id: String::new(),
            title: "Message".into(),
            body: String::new(),
        }
    }

    #[test]
    fn app_logo_uses_its_visible_pixels_instead_of_the_padded_canvas() {
        let mut logo = RgbaImage::new(150, 150);
        assert!(trim_transparent_padding(&logo).is_none());
        logo.put_pixel(0, 0, Rgba([255, 255, 255, 1]));
        let green = Rgba([0, 200, 100, 255]);
        for x in 50..105 {
            for y in 45..100 {
                logo.put_pixel(x, y, green);
            }
        }

        let cropped = trim_transparent_padding(&logo).unwrap();
        assert_eq!(cropped.dimensions(), (55, 55));
        assert!(cropped.pixels().all(|pixel| *pixel == green));
    }

    #[test]
    fn icon_downscaling_preserves_aspect_ratio_and_edge_color() {
        let mut logo = RgbaImage::new(72, 36);
        for x in 0..36 {
            for y in 0..36 {
                logo.put_pixel(x, y, Rgba([0, 255, 0, 255]));
            }
        }
        let resized = resize_icon(logo);
        assert_eq!(resized.dimensions(), (ICON_SIZE * 2, ICON_SIZE));
        assert!(resized.pixels().any(|pixel| pixel[3] > 0 && pixel[3] < 255));
        assert!(
            resized
                .pixels()
                .filter(|pixel| pixel[3] > 0)
                .all(|pixel| pixel[1] == 255)
        );
    }

    #[test]
    fn arrivals_are_reported_once_and_visible_items_stay_read() {
        let mut list = Notifications::new(Access::Allowed);
        assert_eq!(list.sync(vec![toast(1, 10)], false), (true, None));
        assert_eq!(list.sync(vec![toast(1, 10)], false), (false, None));
        assert_eq!(
            list.sync(vec![toast(2, 20), toast(1, 10)], true),
            (true, Some(ToastKey { id: 2, created: 20 }))
        );
        assert!(list.unread.is_empty());
        assert_eq!(
            list.sync(vec![toast(2, 20), toast(1, 10)], false),
            (false, None)
        );
    }

    #[test]
    fn stale_poll_does_not_restore_a_dismissed_card() {
        let mut list = Notifications::new(Access::Allowed);
        let selected = toast(1, 10);
        let other = toast(2, 20);
        list.sync(vec![other.clone(), selected.clone()], true);

        list.dismiss(selected.key);
        list.sync(vec![other.clone(), selected.clone()], true);
        assert_eq!(list.items, [other.clone()]);

        let replacement = toast(selected.key.id, 30);
        list.sync(vec![replacement.clone(), other.clone()], true);
        assert_eq!(list.items, [replacement, other]);
        assert!(list.dismissed.is_empty());
    }

    #[test]
    fn clear_all_empties_the_list_and_keeps_new_notifications() {
        let mut list = Notifications::new(Access::Allowed);
        list.sync(Vec::new(), false);
        let items: Vec<_> = (1..=8).map(|id| toast(id, i64::from(id))).collect();
        list.sync(items.clone(), false);
        let before = Instant::now();
        list.scroll.target = ROW_STRIDE;
        list.clear_failed = true;
        assert!(list.can_clear());
        let old_height = list.list_height();

        let cleared_at = before + Duration::from_millis(1);
        list.clear_all(cleared_at);
        assert!(!list.can_clear());
        assert!(list.items.is_empty());
        assert!(list.unread.is_empty());
        assert!(!list.clear_failed);
        assert_eq!(list.scroll.position(cleared_at), (0.0, false));
        assert_eq!(
            list.clearing_rows.as_ref().unwrap().scroll_offset,
            ROW_STRIDE
        );
        assert_eq!(list.list_height(), old_height);
        assert_eq!(list.clear_opacity(cleared_at), Some(1.0));
        assert_eq!(
            list.clear_opacity(cleared_at + CLEAR_FADE_DURATION / 2),
            Some(0.5)
        );
        assert!(list.was_cleared_since(before));
        assert!(!list.was_cleared_since(cleared_at + Duration::from_millis(1)));

        let fresh = toast(1, 20);
        let mut snapshot = items;
        snapshot.insert(0, fresh.clone());
        assert_eq!(list.sync(snapshot, true), (true, Some(fresh.key)));
        assert_eq!(list.items, [fresh]);
        assert!(!list.can_clear());
        assert_eq!(list.list_height(), old_height);

        assert_eq!(list.clear_opacity(cleared_at + CLEAR_FADE_DURATION), None);
        assert!(list.can_clear());
        assert!(list.list_height() < old_height);
    }

    #[test]
    fn bursts_keep_all_rows_and_reused_ids_count_as_new() {
        let mut list = Notifications::new(Access::Allowed);
        list.sync(vec![toast(1, 10)], false);
        let items = (1..=8)
            .rev()
            .map(|id| toast(id, 30 + i64::from(id)))
            .collect();
        assert_eq!(
            list.sync(items, false),
            (true, Some(ToastKey { id: 8, created: 38 }))
        );
        assert_eq!(list.unread.len(), 8);
        assert_eq!(list.items.len(), 8);
        list.open();
        assert!(list.unread.is_empty());
    }

    #[test]
    fn partial_clear_keeps_rejected_notifications_and_new_arrivals() {
        let mut list = Notifications::new(Access::Allowed);
        let rejected = toast(1, 10);
        let removed = toast(2, 20);
        let fresh = toast(2, 30); // Windows reused the ID during the operation.
        list.sync(vec![rejected.clone(), removed.clone()], true);
        let requested = list.begin_clear();
        assert!(!list.can_clear());
        list.sync(vec![fresh.clone(), rejected.clone(), removed.clone()], true);
        let now = Instant::now();
        list.finish_clear(&requested, &[removed.key], now);
        assert_eq!(list.items, [fresh, rejected]);
        assert!(list.clear_failed);
        assert!(list.can_clear());
        assert!(!list.is_clearing());
        assert!(list.was_cleared_since(now));
    }

    #[test]
    fn successful_async_clear_preserves_new_notifications() {
        let mut list = Notifications::new(Access::Allowed);
        let old = toast(1, 10);
        list.sync(vec![old.clone()], true);
        let requested = list.begin_clear();
        let fresh = toast(2, 20);
        list.sync(vec![fresh.clone(), old], true);
        list.finish_clear(&requested, &requested, Instant::now());
        assert_eq!(list.items, [fresh]);
        assert!(!list.clear_failed);
        assert!(list.can_clear());
    }

    #[test]
    fn revoked_access_clears_messages_and_starts_a_new_baseline() {
        let mut list = Notifications::new(Access::Allowed);
        list.sync(vec![toast(1, 10)], false);
        list.sync(vec![toast(2, 20), toast(1, 10)], false);
        assert!(!list.items.is_empty());
        assert!(!list.unread.is_empty());
        assert!(list.set_access(Access::Denied, drop));
        assert!(list.items.is_empty());
        assert!(list.unread.is_empty());
        assert!(list.set_access(Access::Allowed, drop));
        assert_eq!(list.sync(vec![toast(2, 20)], false), (true, None));
    }
}
