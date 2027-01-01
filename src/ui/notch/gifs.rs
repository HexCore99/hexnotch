mod klipy;

use super::{Mode, Notch, PAGE_ARROW_WIDTH, Page, filters};
use crate::ui::{
    button::PressFeedback,
    scrollbar,
    settings::text_input::{TextChanged, TextInput},
};
use crate::windows::{
    clipboard,
    file_drag::{self, ClipboardOffer},
};
use gpui::{prelude::*, *};
use klipy::{Animation, COUNT, Item};
use serde::{Deserialize, Serialize};
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const HOVER_DELAY: Duration = Duration::from_millis(350);

#[derive(Clone, Copy)]
struct Zoom {
    from: f32,
    velocity: f32,
    to: f32,
    start: Instant,
    duration: Duration,
}

impl Zoom {
    fn opening(now: Instant) -> Self {
        Self {
            from: 0.,
            velocity: 0.,
            to: 1.,
            start: now,
            duration: Duration::from_millis(230),
        }
    }

    fn sample(self, now: Instant) -> (f32, f32, bool) {
        let t = (now.saturating_duration_since(self.start).as_secs_f32()
            / self.duration.as_secs_f32())
        .min(1.);
        if t >= 1. {
            return (self.to, 0., false);
        }
        let tangent = self.velocity * self.duration.as_secs_f32();
        let value = (2. * t * t * t - 3. * t * t + 1.) * self.from
            + (t * t * t - 2. * t * t + t) * tangent
            + (-2. * t * t * t + 3. * t * t) * self.to;
        let velocity = ((6. * t * t - 6. * t) * self.from
            + (3. * t * t - 4. * t + 1.) * tangent
            + (-6. * t * t + 6. * t) * self.to)
            / self.duration.as_secs_f32();
        (value.clamp(0., 1.), velocity, true)
    }

    fn redirect(&mut self, to: f32, now: Instant) {
        if self.to == to {
            return;
        }
        let (from, velocity, _) = self.sample(now);
        *self = Self {
            from,
            velocity,
            to,
            start: now,
            duration: Duration::from_millis(if to == 0. { 180 } else { 230 }),
        };
    }
}

fn tile_rect(index: usize, viewport: Size<Pixels>, scroll: Pixels) -> Bounds<Pixels> {
    let width = (f32::from(viewport.width) - scrollbar::GUTTER - 10.) / 3.;
    Bounds::new(
        point(
            px((index % 3) as f32 * (width + 5.)),
            px((index / 3) as f32 * 92.) + scroll,
        ),
        size(px(width), px(87.)),
    )
}

fn zoom_rect(from: Bounds<Pixels>, to: Bounds<Pixels>, zoom: f32) -> Bounds<Pixels> {
    Bounds::new(
        from.origin + (to.origin - from.origin) * zoom,
        size(
            from.size.width + (to.size.width - from.size.width) * zoom,
            from.size.height + (to.size.height - from.size.height) * zoom,
        ),
    )
}

fn tile_at(
    pointer: Point<Pixels>,
    viewport: Bounds<Pixels>,
    scroll: Pixels,
    count: usize,
) -> Option<usize> {
    if !viewport.contains(&pointer) {
        return None;
    }
    let width = (f32::from(viewport.size.width) - scrollbar::GUTTER - 10.) / 3.;
    let x = f32::from(pointer.x - viewport.left());
    let y = f32::from(pointer.y - viewport.top() - scroll);
    if y < 0. || width <= 0. {
        return None;
    }
    let col = (x / (width + 5.)) as usize;
    let row = (y / 92.) as usize;
    let index = row * 3 + col;
    (col < 3 && index < count && x % (width + 5.) < width && y % 92. < 87.).then_some(index)
}

fn raised_rect(index: usize, viewport: Size<Pixels>, scroll: Pixels) -> Bounds<Pixels> {
    let tile_width = (f32::from(viewport.width) - scrollbar::GUTTER - 10.) / 3.;
    let width = (tile_width * 1.65)
        .min(f32::from(viewport.width) - 16.)
        .max(1.);
    let height = 190f32.min(f32::from(viewport.height) - 16.).max(1.);
    let x = (index % 3) as f32 * (tile_width + 5.) + tile_width / 2. - width / 2.;
    let y = (index / 3) as f32 * 92. + f32::from(scroll) + 43.5 - height / 2. - 6.;
    Bounds::new(
        point(
            px(x.clamp(8., (f32::from(viewport.width) - width - 8.).max(8.))),
            px(y.clamp(8., (f32::from(viewport.height) - height - 8.).max(8.))),
        ),
        size(px(width), px(height)),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Trending,
    Favorites,
    Recent,
}
const TABS: [(Tab, &str); 3] = [
    (Tab::Trending, "Trending"),
    (Tab::Favorites, "Favorites"),
    (Tab::Recent, "Recent"),
];

#[derive(Serialize, Deserialize, Default)]
struct Library {
    favorites: Vec<String>,
    recent: Vec<String>,
}
impl Library {
    fn path() -> Option<PathBuf> {
        Some(crate::appearance::settings_directory()?.join("gifs.json"))
    }
    fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
    fn save(&self) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("No settings directory"))?;
        let dir = path.parent().unwrap();
        std::fs::create_dir_all(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }
    fn used(&mut self, slug: String) {
        self.recent.retain(|s| s != &slug);
        self.recent.insert(0, slug);
        self.recent.truncate(48);
    }
    fn toggle(&mut self, slug: String) {
        if let Some(i) = self.favorites.iter().position(|s| s == &slug) {
            self.favorites.remove(i);
        } else {
            self.favorites.insert(0, slug);
        }
    }
}

struct Tile {
    item: Item,
    preview: Option<klipy::Response<Arc<RenderImage>>>,
}
pub(super) struct Picker {
    pub(super) input: Entity<TextInput>,
    tab: Tab,
    filters: filters::FilterRail,
    scroll: UniformListScrollHandle,
    library: Library,
    tiles: Vec<Tile>,
    open: bool,
    session: u64,
    hover_index: Option<usize>,
    display_index: Option<usize>,
    zoom: Option<Zoom>,
    raised: bool,
    hover_preview: Option<Animation>,
    hover_task: Option<Task<()>>,
    hover_started: Option<Instant>,
    hover_frame: usize,
    hover_frame_task: Option<(Instant, Task<()>)>,
    grid_bounds: Rc<Cell<Bounds<Pixels>>>,
    preview_bounds: Rc<Cell<Bounds<Pixels>>>,
    page: usize,
    more: bool,
    status: Option<&'static str>,
    show_tips: bool,
    pub(super) notice: Option<&'static str>,
    timer: Option<Task<()>>,
    loading: Option<Task<()>>,
    workers: Vec<Task<()>>,
    scrolling: Option<Task<()>>,
    transfer: Option<Task<()>>,
    pub(super) gesture: Option<(Point<Pixels>, usize)>,
    click: Option<usize>,
    preparing: Option<Task<()>>,
    pub(super) dragging: bool,
}

impl Picker {
    pub(super) fn new(cx: &mut Context<Notch>) -> Self {
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            TextInput::new("gif-query", "Search GIFs", cx)
                .search_field()
                .in_notch(owner)
        });
        cx.subscribe(&input, |n, _, _: &TextChanged, cx| {
            n.gifs.page = 1;
            if n.gifs.open {
                n.load_gifs(cx);
            }
        })
        .detach();
        Self {
            input,
            tab: Tab::Trending,
            filters: Default::default(),
            scroll: Default::default(),
            library: Library::load(),
            tiles: Vec::new(),
            open: false,
            session: 0,
            hover_index: None,
            display_index: None,
            zoom: None,
            raised: false,
            hover_preview: None,
            hover_task: None,
            hover_started: None,
            hover_frame: 0,
            hover_frame_task: None,
            grid_bounds: Default::default(),
            preview_bounds: Default::default(),
            page: 1,
            more: false,
            status: None,
            show_tips: false,
            notice: None,
            timer: None,
            loading: None,
            workers: vec![],
            scrolling: None,
            transfer: None,
            gesture: None,
            click: None,
            preparing: None,
            dragging: false,
        }
    }
    pub(super) fn hold_open(&self) -> bool {
        self.open
            && (self.transfer.is_some()
                || self.dragging
                || (self.gesture.is_some() && file_drag::left_button_pressed()))
    }

    fn reset(&mut self) {
        self.clear_hover();
        self.gesture = None;
        self.click = None;
        if self.preparing.take().is_some() {
            self.dragging = false;
        }
        self.tiles.clear();
        self.workers.clear();
        self.loading = None;
        self.scrolling = None;
        self.more = false;
        self.scroll = Default::default();
    }

    fn clear_hover(&mut self) -> bool {
        let changed = self.hover_index.take().is_some() || self.display_index.is_some();
        self.display_index = None;
        self.zoom = None;
        self.raised = false;
        self.hover_task = None;
        self.clear_hover_preview();
        self.preview_bounds.set(Bounds::default());
        changed
    }

    fn clear_hover_preview(&mut self) {
        self.hover_preview = None;
        self.hover_started = None;
        self.hover_frame = 0;
        self.hover_frame_task = None;
    }

    fn dismiss_hover(&mut self, now: Instant, reduced: bool) -> bool {
        if reduced {
            return self.clear_hover();
        }
        let changed = self.hover_index.take().is_some() || self.raised;
        self.raised = false;
        self.hover_task = None;
        if let Some(zoom) = &mut self.zoom {
            zoom.redirect(0., now);
        }
        changed
    }

    // Retain the player and decoded frames through the exit, then release them.
    fn step_hover(&mut self, now: Instant, reduced: bool) -> (f32, bool) {
        let Some(zoom) = self.zoom else {
            return (0., false);
        };
        let (value, _, moving) = if reduced {
            (zoom.to, 0., false)
        } else {
            zoom.sample(now)
        };
        if value == 0. && !moving {
            self.display_index = None;
            self.zoom = None;
            self.clear_hover_preview();
            self.preview_bounds.set(Bounds::default());
            // One final frame also retires the player's uploaded images.
            return (0., true);
        }
        (value, moving)
    }
}

impl Notch {
    pub(super) fn advance_gif_hover(&mut self, window: &mut Window, cx: &Context<Self>) {
        let now = Instant::now();
        let picker = &mut self.gifs;
        let reduced = cx.reduce_motion();
        let (_, moving) = picker.step_hover(now, reduced);
        if moving {
            window.request_animation_frame();
        }

        let Some(preview) = picker.hover_preview.as_ref().filter(|_| !reduced) else {
            picker.hover_frame_task = None;
            picker.hover_started = None;
            picker.hover_frame = 0;
            return;
        };
        // Pointer-only opens deliberately leave focus with the previous app.
        if !window.is_window_active() && !window.is_window_hovered() {
            picker.hover_frame_task = None;
            picker.hover_started = None;
            return;
        }
        let start = *picker.hover_started.get_or_insert(now);
        let elapsed = now.saturating_duration_since(start);
        let (frame, next) = preview.frame_at(elapsed);
        picker.hover_frame = frame;
        let Some(delay) = next.filter(|_| !moving) else {
            picker.hover_frame_task = None;
            return;
        };
        // Reuse the same timer when unrelated changes redraw the notch.
        let elapsed_ms = elapsed.as_millis() as u64;
        let deadline = start + Duration::from_millis(elapsed_ms) + delay;
        if picker
            .hover_frame_task
            .as_ref()
            .is_some_and(|(at, _)| *at == deadline)
        {
            return;
        }
        picker.hover_frame_task = Some((
            deadline,
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(deadline.saturating_duration_since(Instant::now()))
                    .await;
                let _ = this.update(cx, |n, cx| {
                    n.gifs.hover_frame_task = None;
                    cx.notify();
                });
            }),
        ));
    }

    fn gif_hover_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.gifs.open
            || event.pressed_button.is_some()
            || self.gifs.dragging
            || self.gifs.show_tips
        {
            return;
        }
        if self.gifs.raised && self.gifs.preview_bounds.get().contains(&event.position) {
            return;
        }
        let index = tile_at(
            event.position,
            self.gifs.grid_bounds.get(),
            self.gifs.scroll.0.borrow().base_handle.offset().y,
            self.gifs.tiles.len(),
        );
        if self.gifs.hover_index == index {
            return;
        }
        let now = Instant::now();
        self.gifs.dismiss_hover(now, cx.reduce_motion());
        self.gifs.hover_index = index;
        if let Some(index) = index {
            let returning = self.gifs.display_index == Some(index);
            if returning {
                self.gifs.raised = true;
                if let Some(zoom) = &mut self.gifs.zoom {
                    zoom.redirect(1., now);
                }
            }
            let session = self.gifs.session;
            let item = self.gifs.tiles[index].item.clone();
            self.gifs.hover_task = Some(cx.spawn(async move |this, cx| {
                if !returning {
                    cx.background_executor().timer(HOVER_DELAY).await;
                }
                let play = this
                    .update(cx, |n, cx| {
                        if n.gifs.session != session
                            || n.gifs.hover_index != Some(index)
                            || !n.gifs.open
                            || n.gifs.scrolling.is_some()
                            || n.gifs.gesture.is_some()
                        {
                            return false;
                        }
                        n.gifs.raised = true;
                        if n.gifs.display_index != Some(index) {
                            n.gifs.display_index = Some(index);
                            n.gifs.clear_hover_preview();
                            n.gifs.zoom = Some(Zoom::opening(Instant::now()));
                        }
                        cx.notify();
                        !cx.reduce_motion() && n.gifs.hover_preview.is_none()
                    })
                    .unwrap_or(false);
                if !play {
                    return;
                }
                let slug = item.slug.clone();
                let preview = cx
                    .background_executor()
                    .spawn(async move { item.hover_preview() })
                    .await;
                let _ = this.update(cx, |n, cx| {
                    if n.gifs.session == session
                        && n.gifs.hover_index == Some(index)
                        && n.gifs
                            .tiles
                            .get(index)
                            .is_some_and(|tile| tile.item.slug == slug)
                    {
                        n.gifs.hover_preview = preview.ok();
                        cx.notify();
                    }
                });
            }));
        }
        cx.notify();
    }

    pub(super) fn close_gif_tips(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = std::mem::take(&mut self.gifs.show_tips);
        if was_open {
            cx.notify();
        }
        was_open
    }

    pub(super) fn gif_hit_area(&self, area: clipboard::GifArea) -> impl IntoElement + use<> {
        let watch = self.clipboard.watch.clone();
        canvas(
            move |bounds, window, _| {
                if let Some(watch) = watch {
                    watch.set_gif_area(area, bounds.scale(window.scale_factor()));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0()
    }

    pub(super) fn sync_gifs(&mut self, cx: &mut Context<Self>) {
        let open = self.mode == Mode::Expanded(Some(Page::Gifs)) && self.calendar.is_none();
        if !open {
            self.close_gif_tips(cx);
        }
        if open == self.gifs.open {
            return;
        }
        self.gifs.open = open;
        self.gifs.session = self.gifs.session.wrapping_add(1);
        if let Some(watch) = &self.clipboard.watch {
            watch.set_gif_open(open);
        }
        if open {
            self.load_gifs(cx);
        } else {
            self.reset_gif_results();
        }
    }

    pub(in crate::ui) fn gif_key_changed(&mut self, cx: &mut Context<Self>) {
        if self.gifs.open {
            self.load_gifs(cx);
        }
    }

    fn reset_gif_results(&mut self) {
        self.gifs.reset();
    }

    fn load_gifs(&mut self, cx: &mut Context<Self>) {
        self.reset_gif_results();
        let g = &mut self.gifs;
        let query = g.input.read(cx).value().trim().to_owned();
        let mut saved = None;
        if query.is_empty() && g.tab != Tab::Trending {
            let ids = if g.tab == Tab::Favorites {
                &g.library.favorites
            } else {
                &g.library.recent
            };
            if ids.is_empty() {
                g.status = Some(if g.tab == Tab::Favorites {
                    "Star a GIF to save it here"
                } else {
                    "Your recently used GIFs will appear here"
                });
                cx.notify();
                return;
            }
            g.page = g.page.min(ids.len().div_ceil(COUNT));
            g.more = ids.len() > g.page * COUNT;
            saved = Some(
                ids.iter()
                    .skip((g.page - 1) * COUNT)
                    .take(COUNT)
                    .cloned()
                    .collect(),
            );
        }
        let page = g.page;
        g.status = Some("Loading GIFs…");
        g.loading = Some(cx.spawn(async move |this, cx| {
            let remote = saved.is_none();
            if !query.is_empty() {
                cx.background_executor()
                    .timer(Duration::from_millis(400))
                    .await;
            }
            let result = cx
                .background_executor()
                .spawn(async move { klipy::fetch(query, page, saved) })
                .await;
            let _ = this.update(cx, |n, cx| {
                let g = &mut n.gifs;
                match result {
                    Err(e) => g.status = Some(e),
                    Ok(result) => {
                        if remote {
                            g.more = result.has_next;
                        }
                        g.status = result.data.is_empty().then_some("No GIFs found");
                        g.tiles = result
                            .data
                            .into_iter()
                            .map(|item| Tile {
                                item,
                                preview: None,
                            })
                            .collect();
                        // Keep at most three parallel image requests per page.
                        for start in 0..3 {
                            let jobs = g
                                .tiles
                                .iter()
                                .enumerate()
                                .skip(start)
                                .step_by(3)
                                .map(|(i, t)| (i, t.item.clone()))
                                .collect::<Vec<_>>();
                            g.workers.push(cx.spawn(async move |this, cx| {
                                for (i, item) in jobs {
                                    let preview = cx
                                        .background_executor()
                                        .spawn(async move { item.preview() })
                                        .await;
                                    if this
                                        .update(cx, |n, cx| {
                                            if let Some(tile) = n.gifs.tiles.get_mut(i) {
                                                tile.preview = Some(preview);
                                                cx.notify();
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
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn gif_notice(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.gifs.notice = Some(message);
        self.gifs.timer = Some(cx.spawn(async |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |n, cx| {
                n.gifs.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn gif_used(&mut self, slug: String, cx: &mut Context<Self>) {
        self.gifs.library.used(slug);
        if self.gifs.library.save().is_err() {
            self.gif_notice("Couldn’t save recent GIFs", cx);
        }
    }

    pub(super) fn gif_release(&mut self, event: &MouseUpEvent, cx: &mut Context<Self>) {
        if self.gifs.preparing.take().is_some() {
            self.gifs.dragging = false;
            self.gif_notice("Hold until the GIF is ready to drop", cx);
        }
        if let Some((start, index)) = self.gifs.gesture.take() {
            self.gifs.click =
                (!super::crossed_drag_threshold(start, event.position)).then_some(index);
        }
    }

    pub(super) fn gif_mouse_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((start, index)) = self.gifs.gesture else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.gifs.gesture = None;
            return;
        }
        if !super::crossed_drag_threshold(start, event.position) {
            return;
        }
        self.gifs.gesture = None;
        let Some(tile) = self.gifs.tiles.get(index) else {
            return;
        };
        let item = tile.item.clone();
        let state = self.shelf.native.clone().unwrap_or_default();
        self.gifs.dragging = true;
        self.gifs.clear_hover();
        cx.notify();
        self.gifs.preparing = Some(cx.spawn(async move |this, cx| {
            let slug = item.slug.clone();
            let offer = cx
                .background_executor()
                .spawn(async move {
                    ClipboardOffer::gif(&item.download()?).map_err(|_| "Couldn’t prepare GIF")
                })
                .await;
            // Enter the native drag loop outside the GPUI update. Once OLE
            // takes over, it handles release and Escape itself.
            let active = this
                .update(cx, |n, _| {
                    if let Some(task) = n.gifs.preparing.take() {
                        task.detach();
                    }
                    n.gifs.open && n.gifs.dragging
                })
                .unwrap_or(false);
            if active && file_drag::left_button_pressed() && !file_drag::escape_pressed() {
                let result = match offer {
                    Ok(offer) => offer
                        .drag("GIF", &state, cx.background_executor())
                        .await
                        .map_err(|_| "Couldn’t start GIF drag"),
                    Err(message) => Err(message),
                };
                let _ = this.update(cx, |n, cx| match result {
                    Ok(Some(path)) => {
                        n.retain_attachment(path, cx);
                        n.gif_used(slug, cx);
                    }
                    Ok(None) => {}
                    Err(message) => n.gif_notice(message, cx),
                });
            }
            let _ = this.update(cx, |n, cx| {
                n.gifs.dragging = false;
                cx.notify();
            });
        }));
    }

    fn select_gif(&mut self, item: Item, link: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.gifs.transfer.is_some() || self.gifs.dragging {
            return;
        }
        let Some(watch) = self.clipboard.watch.clone() else {
            return self.gif_notice("Clipboard unavailable", cx);
        };
        if link {
            let Ok(url) = item.link() else {
                return self.gif_notice("Link unavailable", cx);
            };
            if watch
                .restore(
                    &clipboard::Payload::Text(url.to_owned()),
                    clipboard::sequence(),
                )
                .is_ok()
            {
                self.gif_notice("GIF link copied", cx);
                self.gif_used(item.slug, cx);
            } else {
                self.gif_notice("Couldn’t copy link", cx);
            }
            return;
        }
        let session = self.gifs.session;
        let capture = self.clipboard.gif_capture();
        let target = watch.paste_destination();
        let whatsapp = target.is_some_and(clipboard::PasteDestination::is_whatsapp);
        self.keyboard_activation = None;
        window.blur(cx);
        let sequence = clipboard::sequence();
        self.gifs.transfer = Some(cx.spawn_in(window, async move |this, cx| {
            let slug = item.slug.clone();
            let download = cx.background_executor().spawn(async move {
                let bytes = item.download()?;
                let transfer =
                    clipboard::GifTransfer::for_destination(&bytes, whatsapp).map_err(|_| {
                        if whatsapp {
                            "Couldn’t encode video for WhatsApp"
                        } else {
                            "Couldn’t prepare GIF attachment"
                        }
                    })?;
                let entry = capture.and_then(|(epoch, persistent)| {
                    super::clipboard::Prepared::gif(bytes, persistent).map(|entry| (epoch, entry))
                });
                Ok((transfer, entry))
            });
            let still_open = |n: &Notch, _: &App| n.gifs.open && n.gifs.session == session;
            // Restore the editor before the clipboard changes. This lets the
            // app process activation while KLIPY is delivering the GIF.
            let destination = if this.read_with(cx, still_open).unwrap_or(false) {
                watch.prepare_paste(target, cx.background_executor()).await
            } else {
                Err("GIF copied. Picker closed.")
            };
            let mut pasted = false;
            let message = match download.await {
                Err(e) => Some(e),
                Ok(_) if clipboard::sequence() != sequence => {
                    Some("Clipboard changed. Select the GIF again.")
                }
                Ok((transfer, entry)) => match watch.copy_gif(transfer, sequence) {
                    Err(_) => Some("Couldn’t copy GIF"),
                    Ok(restored) => {
                        let outcome = destination.and_then(|dest| {
                            if !this.read_with(cx, still_open).unwrap_or(false) {
                                return Err("GIF copied. Picker closed.");
                            }
                            dest.paste(&watch, restored)
                        });
                        pasted = outcome.is_ok();
                        let _ = this.update(cx, |n, cx| {
                            if let Some((epoch, entry)) = entry {
                                n.clipboard.record_gif(epoch, entry, cx);
                            }
                            n.gif_used(slug, cx);
                        });
                        outcome.err()
                    }
                },
            };
            let _ = this.update_in(cx, |n, window, cx| {
                n.gifs.transfer = None;
                if let Some(msg) = message {
                    n.gif_notice(msg, cx);
                }
                if pasted && n.gifs.open && n.gifs.session == session {
                    window.blur(cx);
                    n.clipboard.dismissed = true;
                    n.hovered = false;
                    n.set_mode(n.hover_mode(), cx);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn gif_tile(
        &self,
        owner: &Entity<Self>,
        i: usize,
        tile: &Tile,
        tile_size: Size<Pixels>,
        raised: bool,
    ) -> Div {
        let theme = self.palette;
        let item = tile.item.clone();
        let right = item.clone();
        let slug = item.slug.clone();
        let selected = self.gifs.library.favorites.contains(&slug);
        let star = owner.clone();
        let press = owner.clone();
        let click = owner.clone();
        let copy = owner.clone();
        let poster = tile.preview.as_ref().and_then(|p| p.as_ref().ok());
        let animation = self.gifs.hover_preview.as_ref().filter(|_| raised);
        let picture = match (animation, poster) {
            (Some(animation), _) => {
                let image = self
                    .list_images
                    .visible(Page::Gifs, animation.image.clone());
                let index = self.gifs.hover_frame;
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let fit = ObjectFit::Contain.get_bounds(bounds, image.size(index));
                        let _ = window.paint_image(
                            bounds,
                            fit,
                            Corners::all(px(9.)),
                            image.clone(),
                            index,
                            false,
                        );
                    },
                )
                .size_full()
                .into_any_element()
            }
            (None, Some(poster)) => img(self.list_images.visible(Page::Gifs, poster.clone()))
                .size_full()
                .rounded(px(9.))
                .object_fit(if raised {
                    ObjectFit::Contain
                } else {
                    ObjectFit::Cover
                })
                .into_any_element(),
            _ => div()
                .w_full()
                .px(px(8.))
                .text_size(px(11.))
                .text_color(rgb(theme.muted()))
                .truncate()
                .child(item.title.clone())
                .into_any_element(),
        };
        let credit = item.credit().map(str::to_owned);
        div()
            .relative()
            .w(tile_size.width)
            .h(tile_size.height)
            .rounded(px(9.))
            .overflow_hidden()
            .bg(rgb(theme.card))
            .child(
                div()
                    .id((
                        if raised {
                            "gif-select-raised"
                        } else {
                            "gif-select"
                        },
                        i,
                    ))
                    .size_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .when(!raised, |d| d.hover(|s| s.opacity(0.83)))
                    .child(picture)
                    .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                        cx.stop_propagation();
                        press.update(cx, |n, _| {
                            n.gifs.click = None;
                            if n.gifs.transfer.is_none() && !n.gifs.dragging {
                                n.gifs.gesture = Some((event.position, i));
                            }
                        });
                    })
                    .on_mouse_down(MouseButton::Right, move |_, window, cx| {
                        cx.stop_propagation();
                        copy.update(cx, |n, cx| n.select_gif(right.clone(), true, window, cx))
                    })
                    .on_press(move |event, window, cx| {
                        click.update(cx, |n, cx| {
                            if matches!(event, ClickEvent::Keyboard(_))
                                || n.gifs.click.take() == Some(i)
                            {
                                n.select_gif(item.clone(), false, window, cx)
                            }
                        })
                    }),
            )
            .when_some(credit, |d, name| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .w_full()
                        .truncate()
                        .px(px(4.))
                        .text_size(px(10.))
                        .bg(rgba(0x000000aa))
                        .text_color(rgb(0xffffff))
                        .child(name),
                )
            })
            .child(
                div()
                    .id((
                        if raised {
                            "gif-favorite-raised"
                        } else {
                            "gif-favorite"
                        },
                        i,
                    ))
                    .absolute()
                    .top(px(4.))
                    .right(px(4.))
                    .size(px(23.))
                    .rounded_full()
                    .bg(rgba(0x000000aa))
                    .hover(|s| s.bg(rgb(0x191919)))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(16.))
                    .text_color(rgb(if selected { 0xffd45b } else { 0xffffff }))
                    .child(if selected { "★" } else { "☆" })
                    .on_press(move |_, _, cx| {
                        cx.stop_propagation();
                        star.update(cx, |n, cx| {
                            n.gifs.library.toggle(slug.clone());
                            if n.gifs.library.save().is_err() {
                                n.gif_notice("Couldn’t save favorites", cx);
                            }
                            if n.gifs.tab == Tab::Favorites
                                && n.gifs.input.read(cx).value().trim().is_empty()
                            {
                                n.load_gifs(cx);
                            }
                            cx.notify();
                        })
                    }),
            )
    }
    pub(super) fn gif_panel(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let zoom = self.gifs.zoom.map_or(0., |z| {
            if cx.reduce_motion() {
                z.to
            } else {
                z.sample(Instant::now()).0
            }
        });
        let g = &self.gifs;
        let theme = self.palette;
        let body = (width - 2. * PAGE_ARROW_WIDTH).max(1.);
        let widths = [64., 66., 52.];
        let index = TABS.iter().position(|t| t.0 == g.tab).unwrap();
        let tabs = g.filters.render(theme, widths, index, window, cx).children(
            TABS.into_iter().zip(widths).map(|((tab, label), w)| {
                filters::segment(theme, label, w, g.tab == tab).on_press(cx.listener(
                    move |n, _, _, cx| {
                        n.gifs.tab = tab;
                        n.gifs.page = 1;
                        if n.gifs.input.read(cx).value().is_empty() {
                            n.load_gifs(cx);
                        } else {
                            n.gifs.input.update(cx, |input, cx| input.clear(cx));
                        }
                    },
                ))
            }),
        );
        let tile_width = (body - scrollbar::GUTTER - 10.) / 3.;
        let grid_bounds = g.grid_bounds.clone();
        // Capture pointer movement even when the raised player occludes the
        // grid. A grid hover listener would dismiss its own preview on repaint.
        let hover = cx.listener(|n, event: &MouseMoveEvent, _, cx| n.gif_hover_move(event, cx));
        let leave = cx.listener(|n, _: &MouseExitEvent, _, cx| {
            if n.gifs.dismiss_hover(Instant::now(), cx.reduce_motion()) {
                cx.notify();
            }
        });
        let owner = cx.entity();
        let content = if let Some(msg) = g.status {
            filters::empty(theme, "gif.svg", msg).when(msg == crate::ui::klipy_key::MISSING, |d| {
                d.child(
                    filters::segment(theme, "Open Settings", 96., true)
                        .bg(rgb(theme.control))
                        .on_press(cx.listener(|n, _, _, cx| {
                            n.open_settings_page(Some(super::SettingsPage::Gifs), cx)
                        })),
                )
            })
        } else {
            let rows = uniform_list(
                "gif-grid",
                g.tiles.len().div_ceil(3),
                move |range, _, cx| {
                    let n = owner.read(cx);
                    let g = &n.gifs;
                    range
                        .map(|row| {
                            div().w_full().h(px(92.)).flex().gap(px(5.)).children(
                                g.tiles.iter().enumerate().skip(row * 3).take(3).map(
                                    |(i, tile)| {
                                        n.gif_tile(
                                            &owner,
                                            i,
                                            tile,
                                            size(px(tile_width), px(87.)),
                                            false,
                                        )
                                    },
                                ),
                            )
                        })
                        .collect()
                },
            );
            scrollbar::with_scrollbar(theme, "gif-bar", rows, &g.scroll)
        };
        let notice = if g.preparing.is_some() {
            Some("Preparing GIF… Keep holding")
        } else if g.dragging {
            Some("Drop GIF to attach")
        } else if g.transfer.is_some() {
            Some("Preparing GIF…")
        } else {
            g.notice
        };
        let icon_button = |label: &'static str, icon, enabled: bool| {
            div()
                .id(label)
                .aria_label(label)
                .tooltip(crate::ui::settings::tip(label))
                .flex_none()
                .size(px(30.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .child(theme.icon(icon, 15.))
                .when(enabled, |button| {
                    button.cursor_pointer().hover(|s| s.bg(rgb(theme.control)))
                })
                .when(!enabled, |button| button.opacity(0.35).cursor_default())
        };
        div()
            .id("gif-panel")
            .relative()
            .child(self.gif_hit_area(clipboard::GifArea::Panel))
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, (), window, _| {
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                hover(event, window, cx);
                            }
                        });
                        window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                leave(event, window, cx);
                            }
                        });
                    },
                )
                .absolute()
                .size(px(0.)),
            )
            .w(px(width))
            .h(px(height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(6.))
            .py(px(5.))
            .child(
                div()
                    .w(px(body))
                    .mx(px(PAGE_ARROW_WIDTH))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .child(self.gif_hit_area(clipboard::GifArea::Search))
                            .child(g.input.clone()),
                    )
                    .child(tabs)
                    .child(
                        icon_button("Reload GIFs", "reload.svg", true)
                            .on_press(cx.listener(|n, _, _, cx| n.load_gifs(cx))),
                    )
                    .child(
                        super::tips::button(theme, "GIF tips", 30., g.show_tips).on_press(
                            cx.listener(|notch, _, _, cx| {
                                notch.gifs.show_tips = !notch.gifs.show_tips;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("gif-grid-viewport")
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .w(px(body))
                            .mx(px(PAGE_ARROW_WIDTH))
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(
                                canvas(
                                    move |bounds, _, _| grid_bounds.set(bounds),
                                    |_, _, _, _| {},
                                )
                                .absolute()
                                .inset_0(),
                            )
                            .child(content),
                    )
                    .child(
                        div()
                            .absolute()
                            .left_0()
                            .top_0()
                            .bottom_0()
                            .w(px(PAGE_ARROW_WIDTH))
                            .flex()
                            .items_center()
                            .child(
                                icon_button("Previous GIF page", "chevron-left.svg", g.page > 1)
                                    .w(px(PAGE_ARROW_WIDTH))
                                    .when(g.page > 1, |button| {
                                        button.on_press(cx.listener(|n, _, _, cx| {
                                            n.gifs.page = n.gifs.page.saturating_sub(1).max(1);
                                            n.load_gifs(cx);
                                        }))
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .right_0()
                            .top_0()
                            .bottom_0()
                            .w(px(PAGE_ARROW_WIDTH))
                            .flex()
                            .items_center()
                            .child(
                                icon_button("Next GIF page", "chevron-right.svg", g.more)
                                    .w(px(PAGE_ARROW_WIDTH))
                                    .when(g.more, |button| {
                                        button.on_press(cx.listener(|n, _, _, cx| {
                                            n.gifs.page += 1;
                                            n.load_gifs(cx);
                                        }))
                                    }),
                            ),
                    )
                    .when(g.display_index.is_some(), |grid| {
                        let Some((index, tile)) =
                            g.display_index.and_then(|i| g.tiles.get(i).map(|t| (i, t)))
                        else {
                            return grid;
                        };
                        let rect = zoom_rect(
                            tile_rect(
                                index,
                                g.grid_bounds.get().size,
                                g.scroll.0.borrow().base_handle.offset().y,
                            ),
                            raised_rect(
                                index,
                                g.grid_bounds.get().size,
                                g.scroll.0.borrow().base_handle.offset().y,
                            ),
                            zoom,
                        );
                        let bounds = g.preview_bounds.clone();
                        let preview = div()
                            .id(("gif-raised", index))
                            .absolute()
                            .left(px(PAGE_ARROW_WIDTH) + rect.left())
                            .top(rect.top())
                            .w(rect.size.width)
                            .h(rect.size.height)
                            .rounded(px(10.))
                            .border_1()
                            .border_color(rgb(theme.border))
                            .shadow_lg()
                            .opacity(zoom)
                            .occlude()
                            .child(self.gif_tile(&cx.entity(), index, tile, rect.size, true))
                            .child(
                                canvas(move |rect, _, _| bounds.set(rect), |_, _, _, _| {})
                                    .absolute()
                                    .inset_0(),
                            );
                        grid.child(preview)
                    })
                    .on_scroll(cx.listener(|n, _, _, cx| {
                        n.gifs.clear_hover();
                        n.gifs.scrolling = Some(cx.spawn(async |this, cx| {
                            cx.background_executor()
                                .timer(Duration::from_millis(180))
                                .await;
                            let _ = this.update(cx, |n, cx| {
                                n.gifs.scrolling = None;
                                cx.notify();
                            });
                        }));
                        cx.notify();
                    })),
            )
            .when_some(notice, |panel, notice| {
                panel.child(
                    div()
                        .absolute()
                        .bottom(px(5.))
                        .left(px(PAGE_ARROW_WIDTH))
                        .right(px(PAGE_ARROW_WIDTH))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .bg(rgb(theme.control))
                        .text_size(px(11.))
                        .text_color(rgb(theme.ink()))
                        .truncate()
                        .child(notice),
                )
            })
            .when(g.show_tips, |panel| {
                panel.child(
                    super::tips::popover(
                        theme,
                        "GIF tips",
                        &[
                            ("Left-click", "Copy and try to paste"),
                            ("Right-click", "Copy the GIF link"),
                            ("Hover", "Play an uncropped preview"),
                            ("Drag", "Attach the GIF to another app"),
                            ("Star", "Add or remove a favorite"),
                        ],
                        5.,
                        30.,
                        height,
                        cx.listener(|notch, _, _, cx| {
                            notch.close_gif_tips(cx);
                        }),
                    )
                    .right(px(PAGE_ARROW_WIDTH)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::{Library, Zoom, raised_rect, tile_at, tile_rect, zoom_rect};
    use gpui::{Bounds, point, px, size};
    use std::time::{Duration, Instant};
    #[test]
    fn hover_zoom_grows_and_shrinks_then_stops() {
        let start = Instant::now();
        let mut zoom = Zoom::opening(start);
        let mut previous = 0.;
        for ms in (0..=230).step_by(10) {
            let value = zoom.sample(start + Duration::from_millis(ms)).0;
            assert!(value >= previous && value <= 1.);
            previous = value;
        }
        assert_eq!(
            zoom.sample(start + Duration::from_millis(230)),
            (1., 0., false)
        );
        let leave = start + Duration::from_millis(300);
        zoom.redirect(0., leave);
        for ms in (0..=180).step_by(10) {
            let value = zoom.sample(leave + Duration::from_millis(ms)).0;
            assert!(value <= previous && value >= 0.);
            previous = value;
        }
        assert_eq!(
            zoom.sample(leave + Duration::from_millis(180)),
            (0., 0., false)
        );
    }
    #[test]
    fn hover_zoom_reversals_preserve_size_and_velocity() {
        let start = Instant::now();
        let mut zoom = Zoom::opening(start);
        for (ms, target) in [(90, 0.), (120, 1.), (165, 0.), (190, 1.)] {
            let now = start + Duration::from_millis(ms);
            let before = zoom.sample(now);
            zoom.redirect(target, now);
            let after = zoom.sample(now);
            assert!((before.0 - after.0).abs() < 0.00001);
            assert!((before.1 - after.1).abs() < 0.00001);
        }
    }
    #[test]
    fn hover_zoom_returns_to_its_own_tile() {
        let viewport = size(px(480.), px(295.));
        for index in 0..12 {
            let tile = tile_rect(index, viewport, px(-70.));
            let raised = raised_rect(index, viewport, px(-70.));
            assert_eq!(zoom_rect(tile, raised, 0.), tile);
            assert_eq!(zoom_rect(tile, raised, 1.), raised);
            let middle = zoom_rect(tile, raised, 0.5);
            assert!(middle.size.width > tile.size.width && middle.size.width < raised.size.width);
        }
    }
    #[test]
    fn hover_hit_testing_excludes_gaps_scrollbar_and_offscreen_tiles() {
        let viewport = Bounds::new(point(px(200.), px(40.)), size(px(480.), px(300.)));
        assert_eq!(
            tile_at(point(px(210.), px(50.)), viewport, px(0.), 12),
            Some(0)
        );
        assert_eq!(
            tile_at(point(px(210.), px(50.)), viewport, px(-92.), 12),
            Some(3)
        );
        assert_eq!(
            tile_at(point(px(357.), px(50.)), viewport, px(0.), 12),
            None
        );
        assert_eq!(
            tile_at(point(px(210.), px(129.)), viewport, px(0.), 12),
            None
        );
        assert_eq!(
            tile_at(point(px(678.), px(50.)), viewport, px(0.), 12),
            None
        );
        assert_eq!(
            tile_at(point(px(210.), px(50.)), viewport, px(-368.), 12),
            None
        );
    }
    #[test]
    fn raised_previews_fit_inside_the_grid_at_every_edge_and_scroll_position() {
        let viewport = size(px(480.), px(295.));
        for scroll in [px(0.), px(-80.), px(-200.)] {
            for index in 0..12 {
                let rect = raised_rect(index, viewport, scroll);
                assert!(rect.left() >= px(8.) && rect.right() <= viewport.width - px(8.));
                assert!(rect.top() >= px(8.) && rect.bottom() <= viewport.height - px(8.));
                assert!(rect.size.width > px(153.) && rect.size.height > px(87.));
            }
        }
    }
    #[test]
    fn recent_is_unique_and_bounded() {
        let mut library = Library::default();
        for i in 0..60 {
            library.used(i.to_string());
        }
        library.used("45".into());
        assert_eq!(library.recent.len(), 48);
        assert_eq!(library.recent[0], "45");
        assert_eq!(library.recent.iter().filter(|id| *id == "45").count(), 1);
        library.toggle("45".into());
        assert_eq!(library.favorites, ["45"]);
        library.toggle("45".into());
        assert!(library.favorites.is_empty());
    }
}
