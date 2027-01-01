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
use klipy::{COUNT, Item, Preview};
use serde::{Deserialize, Serialize};
use std::{path::PathBuf, time::Duration};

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
    preview: Option<klipy::Response<Preview>>,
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
    hover_row: Option<usize>,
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
            hover_row: None,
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
        self.gesture = None;
        self.click = None;
        if self.preparing.take().is_some() {
            self.dragging = false;
        }
        self.tiles.clear();
        self.hover_row = None;
        self.workers.clear();
        self.loading = None;
        self.scrolling = None;
        self.more = false;
        self.scroll = Default::default();
    }
}

impl Notch {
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
        tile_width: f32,
        animate: bool,
    ) -> Div {
        let theme = self.palette;
        let item = tile.item.clone();
        let right = item.clone();
        let slug = item.slug.clone();
        let selected = self.gifs.library.favorites.contains(&slug);
        let hover = owner.clone();
        let star = owner.clone();
        let press = owner.clone();
        let click = owner.clone();
        let copy = owner.clone();
        let picture = match &tile.preview {
            Some(Ok(preview)) => {
                let image = if animate {
                    preview.animation.as_ref().unwrap_or(&preview.poster)
                } else {
                    &preview.poster
                };
                img(self.list_images.visible(Page::Gifs, image.clone()))
                    .id(("gif-preview", i))
                    .size_full()
                    .rounded(px(9.))
                    .object_fit(ObjectFit::Cover)
                    .into_any_element()
            }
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
            .w(px(tile_width))
            .h(px(87.))
            .rounded(px(9.))
            .overflow_hidden()
            .bg(rgb(theme.card))
            .child(
                div()
                    .id(("gif-select", i))
                    .on_hover(move |inside, _, cx| {
                        hover.update(cx, |n, cx| {
                            let row = i / 3;
                            if *inside {
                                n.gifs.hover_row = Some(row);
                            } else if n.gifs.hover_row == Some(row) {
                                n.gifs.hover_row = None;
                            }
                            cx.notify();
                        })
                    })
                    .size_full()
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.83))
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
                    .id(("gif-favorite", i))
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
                    let first = g
                        .hover_row
                        .filter(|r| range.contains(r))
                        .unwrap_or(range.start);
                    range
                        .map(|row| {
                            let animate = g.open
                                && g.scrolling.is_none()
                                && row == first
                                && !cx.reduce_motion();
                            div().w_full().h(px(92.)).flex().gap(px(5.)).children(
                                g.tiles.iter().enumerate().skip(row * 3).take(3).map(
                                    |(i, tile)| n.gif_tile(&owner, i, tile, tile_width, animate),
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
        let page_button = |label, width, enabled: bool| {
            filters::segment(theme, label, width, false)
                .bg(rgb(theme.control))
                .border_1()
                .border_color(rgb(theme.border))
                .text_color(rgb(theme.ink()))
                .when(!enabled, |button| button.opacity(0.45).cursor_default())
        };
        div()
            .id("gif-panel")
            .relative()
            .child(self.gif_hit_area(clipboard::GifArea::Panel))
            .w(px(body))
            .h(px(height))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(6.))
            .py(px(5.))
            .child(
                div()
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
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(content)
                    .on_scroll(cx.listener(|n, _, _, cx| {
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
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(11.))
                    .text_color(rgb(theme.muted()))
                    .child(div().flex_1().truncate().children(notice))
                    .when(g.page > 1, |d| {
                        d.child(page_button("Back", 46., true).on_press(cx.listener(
                            |n, _, _, cx| {
                                n.gifs.page = n.gifs.page.saturating_sub(1).max(1);
                                n.load_gifs(cx);
                            },
                        )))
                    })
                    .child(
                        page_button("Reload", 58., true)
                            .on_press(cx.listener(|n, _, _, cx| n.load_gifs(cx))),
                    )
                    .child(page_button("Next", 48., g.more).when(g.more, |button| {
                        button.on_press(cx.listener(|n, _, _, cx| {
                            n.gifs.page += 1;
                            n.load_gifs(cx);
                        }))
                    })),
            )
            .when(g.show_tips, |panel| {
                panel.child(super::tips::popover(
                    theme,
                    "GIF tips",
                    &[
                        ("Left-click", "Copy and try to paste"),
                        ("Right-click", "Copy the GIF link"),
                        ("Drag", "Attach the GIF to another app"),
                        ("Star", "Add or remove a favorite"),
                    ],
                    5.,
                    30.,
                    height,
                    cx.listener(|notch, _, _, cx| {
                        notch.close_gif_tips(cx);
                    }),
                ))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::Library;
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
