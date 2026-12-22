use super::{HEADER_HEIGHT, Notch, PAGE_ARROW_WIDTH, Page, SettingsPage, render_icon_pixels};
use crate::ui::{
    button::PressFeedback,
    scrollbar::{GUTTER, with_scroll_handle, with_scrollbar},
};
use crate::{
    ui::settings::text_input::{TextChanged, TextInput},
    windows::search::{self, Action, Hit, Kind, Request, Results},
};
use gpui::{prelude::*, *};
use std::{collections::HashMap, path::PathBuf, sync::Arc};

const FILTERS: [(&str, Kind); 4] = [
    ("All", Kind::All),
    ("Apps", Kind::App),
    ("Files", Kind::File),
    ("Folders", Kind::Folder),
];

fn next_filter(current: Kind, reverse: bool) -> Kind {
    let index = FILTERS
        .iter()
        .position(|&(_, kind)| kind == current)
        .unwrap();
    let step = if reverse { FILTERS.len() - 1 } else { 1 };
    FILTERS[(index + step) % FILTERS.len()].1
}

const FLYOUT_ROW: f32 = 46.;
const TILE_GAP: f32 = 6.;
const SECTION_HEIGHT: f32 = 28.;

fn section(hit: &Hit) -> &'static str {
    match hit.kind {
        Kind::App if hit.is_system_setting() => "Settings",
        Kind::App => "Apps",
        _ => "Files and folders",
    }
}

fn file_visual(name: &str) -> (&'static str, &'static str, u32) {
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "mp4" | "mkv" | "avi" | "mov" | "wmv" | "webm" | "m4v" | "mpeg" | "mpg" | "mts"
        | "m2ts" | "flv" => ("search-video.svg", "Video", 0xb178e8),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tif" | "tiff"
        | "heic" | "avif" | "raw" => ("search-image.svg", "Image", 0x3c9e80),
        "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" => {
            ("music.svg", "Audio", 0xd17a40)
        }
        "torrent" => ("search-torrent.svg", "Torrent", 0x639638),
        "zip" | "rar" | "7z" | "gz" | "tar" | "bz2" | "xz" | "zst" | "iso" => {
            ("search-archive.svg", "Archive", 0xc89438)
        }
        "rs" | "py" | "js" | "jsx" | "ts" | "tsx" | "json" | "toml" | "yaml" | "yml" | "html"
        | "css" | "svelte" | "c" | "cpp" | "h" | "hpp" | "cs" | "go" | "java" | "sql" | "sh"
        | "ps1" => ("search-code.svg", "Code", 0x599ee0),
        "pdf" => ("search-document.svg", "PDF", 0xd96161),
        "xls" | "xlsx" | "ods" | "csv" => ("search-spreadsheet.svg", "Spreadsheet", 0x3c9e68),
        "txt" | "md" | "rtf" | "doc" | "docx" | "odt" | "log" | "ppt" | "pptx" | "odp" => {
            ("search-document.svg", "Document", 0x699fe0)
        }
        _ => ("search-file.svg", "File", 0x8ebffb),
    }
}

// Headings occupy scroll children, but never result indices or keyboard stops.
fn result_child(hits: &[Hit], selected: usize) -> usize {
    let headings = hits
        .iter()
        .take(selected + 1)
        .enumerate()
        .filter(|(i, hit)| *i == 0 || section(hit) != section(&hits[*i - 1]))
        .count();
    selected + headings
}
fn favorite_columns(body_width: f32) -> usize {
    ((body_width + TILE_GAP) / 70.).floor().max(1.) as usize
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Results,
    Recent,
    Favorites,
    Both,
}

impl View {
    fn toggle(self, tab: Self, empty: bool) -> Self {
        match (self, tab) {
            (Self::Both, Self::Recent) => Self::Favorites,
            (Self::Both, Self::Favorites) => Self::Recent,
            (Self::Results, _) => tab,
            _ if self == tab && !empty => Self::Results,
            _ => Self::Both,
        }
    }

    fn flyout_rows(self, recent: usize, total: usize) -> usize {
        let rows = if self == Self::Both {
            recent.max(total - recent)
        } else {
            total
        };
        rows.clamp(5, 14)
    }

    fn columns(self, body: f32, flyout: bool) -> usize {
        if flyout {
            return if self == Self::Both { 2 } else { 1 };
        }
        let count = favorite_columns(body - GUTTER);
        match self {
            Self::Results => 1,
            Self::Both => 2 * (count / 2).max(1),
            _ => count,
        }
    }

    // Map visual cells to result indices. Keep the right column aligned
    // even when the two groups have different numbers of rows.
    fn cells(self, columns: usize, recent: usize, total: usize) -> Vec<Option<usize>> {
        if self != Self::Both {
            return (0..total).map(Some).collect();
        }
        let half = columns / 2;
        let rows = recent.max(total - recent).div_ceil(half);
        (0..rows * columns)
            .map(|i| {
                let local = i / columns * half + i % half;
                if i % columns < half {
                    (local < recent).then_some(local)
                } else {
                    (recent + local < total).then_some(recent + local)
                }
            })
            .collect()
    }
}

fn remember_app(paths: &mut Vec<PathBuf>, path: PathBuf) {
    paths.retain(|p| *p != path);
    paths.insert(0, path);
    paths.truncate(12);
}

pub(super) struct Search {
    view: View,
    recent_count: usize,
    pub(super) input: Entity<TextInput>,
    kind: Kind,
    menu: Option<(Hit, f32)>,
    locations: Vec<PathBuf>,
    generation: u64,
    awaiting: bool,
    pending: Option<(Action, AnyWindowHandle, std::time::Instant)>,
    scan_id: u64,
    rescan: Option<async_channel::Sender<()>>,
    live: Option<(crossbeam_channel::Sender<Request>, Task<()>)>,
    icons: HashMap<PathBuf, Option<Arc<RenderImage>>>,
    hits: Vec<Hit>,
    selected: usize,
    navigated: bool,
    scroll: UniformListScrollHandle,
    result_scroll: ScrollHandle,
    busy: bool,
    message: Option<&'static str>,
}

impl Search {
    fn clear_input_when_hidden(&mut self, enabled: bool, visible: bool, cx: &mut App) {
        if !enabled || visible || self.input.read(cx).value().is_empty() {
            return;
        }
        // Invalidate in-flight results and deferred Enter actions immediately.
        // TextChanged then restores the normal empty-query recent/favorites view.
        self.generation += 1;
        self.pending = None;
        self.menu = None;
        self.view = View::Both;
        self.input.update(cx, TextInput::clear);
    }

    pub(super) fn flyout_height(&self) -> Option<f32> {
        if self.awaiting {
            return None;
        }
        let split = self.view == View::Both;
        let rows = self.view.flyout_rows(self.recent_count, self.hits.len());
        // Input, filters, key hints and padding, plus the optional section headings.
        let chrome = HEADER_HEIGHT
            + 135.
            + if split { 26. } else { 0. }
            + if self.message.is_some() { 20. } else { 0. };
        let headings = if self.view == View::Results {
            self.hits
                .iter()
                .enumerate()
                .filter(|(i, hit)| *i == 0 || section(hit) != section(&self.hits[*i - 1]))
                .count()
        } else {
            0
        };
        Some(chrome + FLYOUT_ROW * rows as f32 + SECTION_HEIGHT * headings as f32)
    }

    // Enter can beat the worker. Consume it once for the first response,
    // never on a later filesystem refresh or after switching away.
    fn dispatch_pending(&mut self, cx: &mut Context<Notch>) {
        let Some((action, handle, pressed)) = self.pending.take() else {
            return;
        };
        let Some(hit) = self.hits.first().cloned() else {
            return;
        };
        let generation = self.generation;
        let owner = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                if !window.is_window_active()
                    || pressed.elapsed() >= std::time::Duration::from_secs(1)
                {
                    return;
                }
                let _ = owner.update(cx, |n, cx| {
                    if n.search.generation == generation
                        && n.mode == super::Mode::Expanded(Some(Page::Search))
                        && n.calendar.is_none()
                        && n.search.hits.first() == Some(&hit)
                    {
                        n.search_action(&hit, action, window, cx);
                    }
                });
            });
        });
    }

    pub(super) fn new(cx: &mut Context<Notch>) -> Self {
        let owner = cx.weak_entity();
        let input = cx.new(|cx| {
            TextInput::new("search-query", "Search apps, files and folders", cx)
                .in_notch(owner)
                .select_words_on_click()
        });
        cx.subscribe(&input, |n, _, _: &TextChanged, cx| {
            n.search.view = if n.search.input.read(cx).value().trim().is_empty() {
                View::Both
            } else {
                View::Results
            };
            n.run_search(cx);
        })
        .detach();
        Self {
            input,
            view: View::Both,
            recent_count: 0,
            kind: Kind::All,
            menu: None,
            locations: vec![],
            generation: 0,
            awaiting: false,
            pending: None,
            scan_id: 0,
            rescan: None,
            live: None,
            icons: HashMap::new(),
            hits: vec![],
            selected: 0,
            navigated: false,
            scroll: UniformListScrollHandle::new(),
            result_scroll: ScrollHandle::new(),
            busy: false,
            message: None,
        }
    }
}

impl Notch {
    pub(in crate::ui) fn rescan_search(
        &mut self,
        done: async_channel::Sender<()>,
        cx: &mut Context<Self>,
    ) {
        self.sync_search(cx);
        if self.search.live.is_some() && !self.search.locations.is_empty() {
            self.search.scan_id += 1;
            self.search.rescan = Some(done);
            self.run_search(cx);
        }
    }

    pub(super) fn sync_search_input(&mut self, cx: &mut Context<Self>) {
        let settings = self.appearance.read(cx);
        let enabled = settings.search_clear_on_close;
        let visible = self.mode == super::Mode::Expanded(Some(Page::Search))
            && self.calendar.is_none()
            && settings.page_visible(Page::Search);
        self.search.clear_input_when_hidden(enabled, visible, cx);
    }

    pub(super) fn sync_search(&mut self, cx: &mut Context<Self>) {
        self.sync_search_input(cx);
        let state = &mut self.search;
        if self.mode != super::Mode::Expanded(Some(Page::Search)) || self.calendar.is_some() {
            state.menu = None;
            state.pending = None;
        }
        let settings = self.appearance.read(cx);
        if !settings.page_visible(Page::Search) {
            if state.live.take().is_some() {
                for image in state.icons.drain().filter_map(|(_, image)| image) {
                    cx.drop_image(image, None);
                }
                *state = Search::new(cx);
            }
            return;
        }
        let roots = &settings.search_locations;
        if state.live.is_some() && state.locations == *roots {
            return;
        }
        state.rescan = None;
        state.locations = roots.clone();
        if state.live.is_none() {
            let (send, requests) = crossbeam_channel::unbounded();
            let (results, receive) = async_channel::unbounded::<Results>();
            if std::thread::Builder::new()
                .name("notch-search".into())
                .spawn(move || search::worker(requests, results))
                .is_err()
            {
                state.message = Some("Couldn’t start search");
                return;
            }
            let watch = cx.spawn(async move |this, cx| {
                while let Ok(result) = receive.recv().await {
                    let _ = this.update(cx, |n, cx| {
                        if result.id != n.search.generation {
                            return;
                        }
                        let s = &mut n.search;
                        if result.scan_finished
                            && let Some(done) = s.rescan.take()
                        {
                            let _ = done.try_send(());
                        }
                        let previous = s.hits.get(s.selected).filter(|_| s.navigated);
                        s.selected = previous
                            .and_then(|old| result.hits.iter().position(|r| r == old))
                            .unwrap_or(0);
                        s.busy = result.busy;
                        s.message = if result.busy && !result.hits.is_empty() {
                            Some("Indexing… More results may appear")
                        } else {
                            None
                        };
                        if s.menu
                            .as_ref()
                            .is_some_and(|(hit, _)| !result.hits.contains(hit))
                        {
                            s.menu = None;
                        }
                        s.recent_count = result.recent_count;
                        s.hits = result.hits;
                        s.awaiting = false;
                        s.dispatch_pending(cx);
                        // Bound decoded artwork even after many unrelated app queries.
                        if s.icons.len() > search::LIMIT {
                            s.icons.retain(|path, icon| {
                                if s.hits.iter().any(|hit| hit.path == *path) {
                                    return true;
                                }
                                if let Some(image) = icon.take() {
                                    cx.drop_image(image, None);
                                }
                                false
                            });
                        }
                        let missing = s
                            .hits
                            .iter()
                            .filter(|r| r.kind == Kind::App && !s.icons.contains_key(&r.path))
                            .map(|r| r.path.clone())
                            .collect::<Vec<_>>();
                        for path in &missing {
                            s.icons.insert(path.clone(), None);
                        }
                        if !missing.is_empty() {
                            cx.spawn(async move |this, cx| {
                                let images = cx
                                    .background_executor()
                                    .spawn(async move {
                                        search::app_icons(missing)
                                            .map(|(path, pixels)| {
                                                (path, pixels.as_ref().and_then(render_icon_pixels))
                                            })
                                            .collect::<Vec<_>>()
                                    })
                                    .await;
                                let _ = this.update(cx, |n, cx| {
                                    for (path, image) in images {
                                        if let Some(slot) = n.search.icons.get_mut(&path) {
                                            *slot = image;
                                        }
                                    }
                                    cx.notify();
                                });
                            })
                            .detach();
                        }
                        cx.notify();
                    });
                }
            });
            state.live = Some((send, watch));
        }
        self.run_search(cx);
    }

    fn run_search(&mut self, cx: &mut Context<Self>) {
        let s = &mut self.search;
        let Some((send, _)) = &s.live else { return };
        s.menu = None;
        s.generation += 1;
        s.pending = None;
        s.hits.clear();
        s.recent_count = 0;
        s.result_scroll.set_offset(point(px(0.), px(0.)));
        s.scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        s.selected = 0;
        s.navigated = false;
        s.busy = false;
        s.message = None;
        let request = Request {
            scan_id: s.scan_id,
            id: s.generation,
            query: if s.view == View::Results {
                s.input.read(cx).value().trim().to_owned()
            } else {
                String::new()
            },
            recent: if s.view != View::Favorites {
                self.appearance.read(cx).recent_apps.clone()
            } else {
                vec![]
            },
            kind: s.kind,
            roots: s.locations.clone(),
            favorites: if s.view != View::Recent {
                self.appearance.read(cx).search_favorites.clone()
            } else {
                vec![]
            },
        };
        s.awaiting = send.try_send(request).is_ok();
        if !s.awaiting {
            s.rescan = None;
        }
        cx.notify();
    }

    fn search_action(
        &mut self,
        hit: &Hit,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.search.menu = None;
        if action == Action::Favorite {
            let saved = crate::ui::settings::update_settings(
                &self.appearance,
                |settings| {
                    let paths = &mut settings.search_favorites;
                    if paths.contains(&hit.path) {
                        paths.retain(|p| p != &hit.path);
                    } else {
                        paths.insert(0, hit.path.clone());
                    }
                },
                cx,
            );
            self.run_search(cx);
            if saved.is_err() {
                self.search.message = Some("Couldn’t save favorites");
            }
            return;
        }
        if action == Action::Copy {
            let copied = self.clipboard.copy_path_item(hit.path.clone());
            self.search.message = Some(if copied { "Copied" } else { "Couldn’t copy" });
            cx.notify();
            return;
        }
        let executable = hit.kind == Kind::File
            && hit
                .path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"));
        let launch = ((hit.kind == Kind::App || executable)
            && matches!(action, Action::Open | Action::Admin))
        .then(|| hit.path.clone());
        let result = hit.clone().perform(action);
        let handle = window.window_handle();
        let generation = self.search.generation;
        if !matches!(action, Action::CopyPath | Action::Shortcut) {
            window.blur(cx);
        }
        self.search.message = None;
        cx.spawn(async move |this, cx| {
            let result = result.recv().await;
            let _ = this.update(cx, |n, cx| {
                if let Some(path) = launch
                    && matches!(result, Ok(Ok(None)))
                {
                    let close_search = n.search.generation == generation
                        && n.mode == super::Mode::Expanded(Some(Page::Search));
                    let saved = crate::ui::settings::update_settings(
                        &n.appearance,
                        |settings| remember_app(&mut settings.recent_apps, path),
                        cx,
                    );
                    if matches!(n.search.view, View::Both | View::Recent) {
                        n.run_search(cx);
                    }
                    if saved.is_err() {
                        n.search.message = Some("Couldn’t save recent apps");
                    }
                    if close_search {
                        let owner = cx.weak_entity();
                        let current_generation = n.search.generation;
                        cx.defer(move |cx| {
                            let _ = handle.update(cx, |_, window, cx| {
                                let _ = owner.update(cx, |n, cx| {
                                    if n.search.generation == current_generation
                                        && n.mode == super::Mode::Expanded(Some(Page::Search))
                                    {
                                        n.dismiss_notch(window, cx);
                                    }
                                });
                            });
                        });
                    }
                    cx.notify();
                    return;
                }
                let message = match result {
                    Ok(Ok(Some(path))) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(path));
                        "Path copied"
                    }
                    Ok(Ok(None)) if action == Action::Shortcut => "Shortcut created",
                    Ok(Ok(None)) => "Opened",
                    _ if action == Action::Admin => "Elevation unavailable or canceled",
                    _ => "Action unavailable or canceled",
                };
                if n.search.generation == generation {
                    n.search.message = Some(message);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn result_menu(&self, hit: &Hit, left: f32, height: f32, cx: &Context<Self>) -> Stateful<Div> {
        use Action::*;
        let pinned = self
            .appearance
            .read(cx)
            .search_favorites
            .contains(&hit.path);
        let folder = hit.kind == Kind::Folder;
        let theme = self.palette;
        let (file_symbol, file_label, file_color) = file_visual(&hit.name);
        let (title, symbol, color, second) = match hit.kind {
            Kind::App if hit.is_system_setting() => (
                hit.system_setting_label().unwrap_or("Settings"),
                "settings.svg",
                theme.accent(),
                (Admin, "Run as administrator", "menu-shield.svg"),
            ),
            Kind::App => (
                "Application",
                "display-fill.svg",
                0xc1a6ff,
                (Admin, "Run as administrator", "menu-shield.svg"),
            ),
            Kind::Folder => (
                "Folder",
                "search-folder.svg",
                0xf2c15a,
                (Terminal, "Open in terminal", "menu-terminal.svg"),
            ),
            _ => (
                file_label,
                file_symbol,
                file_color,
                (OpenWith, "Open with", "display-fill.svg"),
            ),
        };
        let mut items = vec![
            (Open, "Open", "open-external.svg"),
            second,
            (
                Location,
                if folder {
                    "Open parent folder"
                } else {
                    "Open file location"
                },
                "search-folder.svg",
            ),
            (
                Favorite,
                if pinned {
                    "Unpin from favorites"
                } else {
                    "Pin to favorites"
                },
                "menu-pin.svg",
            ),
        ];
        if hit.kind != Kind::App {
            items.push((
                Copy,
                if folder { "Copy folder" } else { "Copy file" },
                "copy.svg",
            ));
        }
        items.push((CopyPath, "Copy path", "clipboard.svg"));
        if hit.kind == Kind::App {
            items.push((Shortcut, "Create desktop shortcut", "monitor.svg"));
        }
        items.push((Properties, "Properties", "menu-info.svg"));
        if hit.is_system_setting() {
            items.retain(|(action, _, _)| {
                matches!(action, Open | Favorite)
                    || (*action == Admin && hit.system_setting_label() == Some("Control Panel"))
            });
        }
        let h = height.min(220.);
        div()
            .id("search-context-menu")
            .absolute()
            .left(px(left))
            .top(px((height - h) * 0.5))
            .w(px(211.))
            .h(px(h))
            .occlude()
            .shadow_lg()
            .rounded(px(12.))
            .border_1()
            .border_color(rgb(theme.border))
            .bg(rgb(theme.card))
            .text_color(rgb(theme.ink()))
            .flex()
            .flex_col()
            .p(px(5.))
            .text_size(px(12.))
            .line_height(px(16.))
            .on_mouse_down_out(cx.listener(|n, _, _, cx| {
                n.search.menu = None;
                cx.notify();
            }))
            .child(
                div()
                    .flex_none()
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(svg().path(symbol).size(px(14.)).text_color(rgb(color)))
                    .child(title),
            )
            .child(
                div()
                    .id("search-context-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(
                        items
                            .into_iter()
                            .enumerate()
                            .map(|(i, (action, label, icon))| {
                                let hit = hit.clone();
                                div()
                                    .when(matches!(i, 0 | 3 | 6), |d| {
                                        d.child(
                                            div()
                                                .mx(px(7.))
                                                .my(px(2.))
                                                .h(px(1.))
                                                .bg(rgb(theme.border)),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("search-command", i))
                                            .flex()
                                            .h(px(23.))
                                            .items_center()
                                            .gap(px(9.))
                                            .px(px(8.))
                                            .rounded_md()
                                            .cursor_pointer()
                                            .hover(|d| d.bg(rgb(theme.hover)))
                                            .child(
                                                svg()
                                                    .path(icon)
                                                    .size(px(13.))
                                                    .text_color(rgb(theme.muted())),
                                            )
                                            .child(label)
                                            .on_press(cx.listener(move |n, _, window, cx| {
                                                n.search_action(&hit, action, window, cx)
                                            })),
                                    )
                            }),
                    ),
            )
    }

    fn search_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let width = self.appearance.read(cx).layout.open_width as f32;
        let s = &mut self.search;
        if event.keystroke.key == "enter" && s.menu.is_none() {
            cx.stop_propagation();
            if event.is_held {
                return;
            }
            let action = if event.keystroke.modifiers.control {
                Action::Location
            } else {
                Action::Open
            };
            if let Some(hit) = s.hits.get(s.selected).cloned() {
                self.search_action(&hit, action, window, cx);
            } else if s.awaiting && s.view == View::Results {
                s.pending = Some((action, window.window_handle(), std::time::Instant::now()));
            }
            return;
        }
        s.pending = None;
        let columns = s
            .view
            .columns(width - 2. * PAGE_ARROW_WIDTH, self.flyout.is_some());
        let cells = s.view.cells(columns, s.recent_count, s.hits.len());
        let Some(pos) = cells.iter().position(|&cell| cell == Some(s.selected)) else {
            return;
        };
        let next = match event.keystroke.key.as_str() {
            "up" if s.view == View::Results => Some((pos + cells.len() - 1) % cells.len()),
            "down" if s.view == View::Results => Some((pos + 1) % cells.len()),
            "up" | "down" => {
                let row = if event.keystroke.key == "up" {
                    (pos / columns).saturating_sub(1)
                } else {
                    pos / columns + 1
                };
                (row * columns..(row + 1) * columns)
                    .filter(|&i| cells.get(i).is_some_and(Option::is_some))
                    .min_by_key(|i| (i % columns).abs_diff(pos % columns))
            }
            "left" if columns > 1 => (0..pos).rev().find(|&i| cells[i].is_some()),
            "right" if columns > 1 => (pos + 1..cells.len()).find(|&i| cells[i].is_some()),
            _ => return,
        }
        .unwrap_or(pos);
        s.navigated = true;
        s.selected = cells[next].unwrap();
        if s.view == View::Results {
            s.result_scroll
                .scroll_to_item(result_child(&s.hits, s.selected));
        } else {
            s.scroll
                .scroll_to_item(next / columns, ScrollStrategy::Nearest);
        }
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn search_panel(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.palette;
        let muted = theme.muted();

        let s = &self.search;
        let flyout = self.flyout.is_some();
        let grid = s.view != View::Results;
        let tiles = grid && !flyout;
        let row_height = if flyout { FLYOUT_ROW } else { 43. };
        let body = width - 2. * PAGE_ARROW_WIDTH;
        let columns = s.view.columns(body, flyout);
        let split = s.view == View::Both;
        let divider_gap = if split { TILE_GAP + 1. } else { 0. };
        let tile_width = (body - GUTTER + TILE_GAP - divider_gap) / columns as f32 - TILE_GAP;
        let tab = |label: &'static str, icon: &'static str, view: View| {
            let active = s.view == view || s.view == View::Both;
            let tint = rgb(if active { theme.accent() } else { muted });
            div()
                .id(label)
                .flex()
                .items_center()
                .gap(px(4.))
                .px(px(5.))
                .py(px(4.))
                .rounded_md()
                .cursor_pointer()
                .text_color(tint)
                .when(active, |d| d.bg(rgba((theme.accent() << 8) | 0x24)))
                .hover(|d| d.bg(rgba(theme.overlay(0x20))))
                .child(svg().path(icon).size(px(13.)).text_color(tint))
                .when(body >= 380. && !(flyout && split), |d| d.child(label))
                .on_press(cx.listener(move |n, _, _, cx| {
                    let empty = n.search.input.read(cx).value().trim().is_empty();
                    n.search.view = n.search.view.toggle(view, empty);
                    n.run_search(cx);
                }))
        };
        let tabs = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .text_size(px(11.))
            .children(FILTERS.map(|(label, kind)| {
                div()
                    .id(label)
                    .px(px(10.))
                    .py(px(4.))
                    .rounded_full()
                    .cursor_pointer()
                    .text_color(rgb(muted))
                    .when(s.kind == kind, |d| {
                        d.bg(rgb(theme.selected)).text_color(rgb(theme.ink()))
                    })
                    .hover(|d| d.bg(rgba(theme.overlay(0x24))))
                    .child(label)
                    .on_press(cx.listener(move |n, _, _, cx| {
                        if n.search.kind == kind {
                            return;
                        }
                        n.search.kind = kind;
                        n.run_search(cx);
                    }))
            }))
            .child(div().flex_1())
            .child(tab("Recent", "clock.svg", View::Recent))
            .when(!flyout || !split, |d| {
                d.child(div().text_color(rgb(muted)).child("|"))
            })
            .child(tab("Favorites", "search-star.svg", View::Favorites));
        let empty = if s.busy {
            "Indexing…"
        } else if s.locations.is_empty() && matches!(s.kind, Kind::File | Kind::Folder) {
            "Add search locations in Settings"
        } else {
            "No matches"
        };
        let notch = cx.entity();
        let cells = s.view.cells(columns, s.recent_count, s.hits.len());
        let rows = if (!grid || flyout) && cells.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(rgb(muted))
                .text_size(px(13.))
                .child(if flyout && s.awaiting {
                    ""
                } else if grid && !s.busy && s.kind == Kind::All {
                    "No saved items yet"
                } else {
                    empty
                })
        } else {
            let row_count = cells.len().div_ceil(columns);
            let rows_owner = notch.clone();
            let render_rows = move |view: &Notch,
                                    range: std::ops::Range<usize>,
                                    window: &mut Window,
                                    cx: &App| {
                let s = &view.search;
                let item = |(i, hit): (usize, &Hit)| {
                    let icon = s.icons.get(&hit.path).cloned().flatten();
                    let (symbol, kind, color) = match hit.kind {
                        Kind::App if hit.is_system_setting() => (
                            "settings.svg",
                            hit.system_setting_label().unwrap_or("Settings"),
                            theme.accent(),
                        ),
                        Kind::Folder => ("search-folder.svg", "Folder", 0xf2c15a),
                        Kind::File => file_visual(&hit.name),
                        _ => ("display-fill.svg", "App", 0x70e7d1),
                    };
                    let target = hit.clone();
                    let context = target.clone();
                    div()
                        .id(("result", i))
                        .flex()
                        .when(tiles, |tile| {
                            tile.w(px(tile_width))
                                .h(px(61.))
                                .flex_none()
                                .flex_col()
                                .justify_center()
                                .gap(px(4.))
                                .px(px(4.))
                                .bg(rgba(theme.overlay(0x0c)))
                        })
                        .when(!tiles, |row| {
                            row.h(px(row_height))
                                .px(px(8.))
                                .gap(px(10.))
                                .when(split, |r| r.w(px(tile_width)).flex_none())
                                .when(!split, |r| r.w_full())
                        })
                        .items_center()
                        .rounded_md()
                        .cursor_pointer()
                        .when(
                            s.selected == i && (!tiles || s.navigated || s.menu.is_some()),
                            |d| d.bg(rgb(theme.selected)),
                        )
                        .hover(|d| d.bg(rgba(theme.overlay(0x20))))
                        .child(
                            div()
                                .size(px(if tiles { 28. } else { 23. }))
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(icon.is_none(), |d| {
                                    d.child(
                                        svg()
                                            .path(symbol)
                                            .size(px(if tiles { 25. } else { 20. }))
                                            .text_color(rgb(color)),
                                    )
                                })
                                .when_some(icon, |d, image| {
                                    d.child(img(view.list_images.visible(image)).size_full())
                                }),
                        )
                        .when(tiles, |tile| {
                            tile.child(
                                div()
                                    .w_full()
                                    .text_center()
                                    .truncate()
                                    .text_size(px(11.))
                                    .line_height(px(14.))
                                    .child(hit.name.clone()),
                            )
                        })
                        .when(!tiles, |row| {
                            row.child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .child(
                                        div().truncate().text_size(px(13.)).child(hit.name.clone()),
                                    )
                                    .when(hit.kind != Kind::App, |d| {
                                        d.child(
                                            div()
                                                .text_size(px(10.))
                                                .text_color(rgb(muted))
                                                .truncate()
                                                .child(parent_label(&hit.path)),
                                        )
                                    }),
                            )
                            .child(div().text_size(px(10.)).text_color(rgb(muted)).child(kind))
                            .when(
                                view.appearance
                                    .read(cx)
                                    .search_favorites
                                    .contains(&hit.path),
                                |row| {
                                    row.child(
                                        svg()
                                            .path("menu-pin.svg")
                                            .size(px(13.))
                                            .text_color(rgb(theme.accent())),
                                    )
                                },
                            )
                        })
                        .on_mouse_down(
                            MouseButton::Right,
                            window.listener_for(
                                &notch,
                                move |n, event: &MouseDownEvent, window, cx| {
                                    let x = f32::from(event.position.x)
                                        - (f32::from(window.viewport_size().width) - body) * 0.5;
                                    let left = if x + 211. <= body { x } else { x - 211. };
                                    n.search.menu = Some((
                                        context.clone(),
                                        left.clamp(0., (body - 211.).max(0.)),
                                    ));
                                    n.search.selected = i;
                                    cx.stop_propagation();
                                    cx.notify();
                                },
                            ),
                        )
                        .on_press(window.listener_for(&notch, move |n, _, window, cx| {
                            n.search_action(&target, Action::Open, window, cx)
                        }))
                };

                range
                    .map(|row| {
                        if !tiles && !split {
                            return item((row, &s.hits[row])).into_any_element();
                        }
                        let row_cells = cells.iter().skip(row * columns).take(columns);
                        div()
                            .flex()
                            .w_full()
                            .h(px(if tiles { 61. + TILE_GAP } else { row_height }))
                            .gap(px(TILE_GAP))
                            .children(row_cells.enumerate().flat_map(|(col, index)| {
                                let divider = (split && col == columns / 2).then(|| {
                                    div()
                                        .w(px(1.))
                                        .flex_none()
                                        .my(px(3.))
                                        .bg(rgba(0x9999aa55))
                                        .into_any_element()
                                });
                                let tile = match *index {
                                    Some(i) => item((i, &s.hits[i])).into_any_element(),
                                    None => div()
                                        .w(px(tile_width))
                                        .flex_none()
                                        .when(flyout && row == 0, |d| {
                                            d.flex()
                                                .items_center()
                                                .pl(px(8.))
                                                .text_size(px(12.))
                                                .text_color(rgb(muted))
                                                .child(if s.kind != Kind::All {
                                                    "No matches"
                                                } else if col == 0 {
                                                    "No recent apps"
                                                } else {
                                                    "No favorites yet"
                                                })
                                        })
                                        .into_any_element(),
                                };
                                divider.into_iter().chain([tile])
                            }))
                            .into_any_element()
                    })
                    .collect()
            };
            if !grid {
                // Search is capped at 60 hits. A regular scroll container lets
                // headings be shorter than result rows, without padding every item.
                let rendered: Vec<AnyElement> = render_rows(self, 0..s.hits.len(), window, cx);
                let mut children = Vec::with_capacity(rendered.len() + 3);
                for (i, row) in rendered.into_iter().enumerate() {
                    let title = section(&s.hits[i]);
                    if i == 0 || title != section(&s.hits[i - 1]) {
                        children.push(
                            div()
                                .h(px(SECTION_HEIGHT))
                                .flex_none()
                                .flex()
                                .items_center()
                                .px(px(8.))
                                .text_size(px(11.))
                                .text_color(rgb(muted))
                                .child(title)
                                .into_any_element(),
                        );
                    }
                    children.push(row);
                }
                let content = div()
                    .id("grouped-search-results")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .track_scroll(&s.result_scroll)
                    .children(children);
                with_scroll_handle(theme, "search-bar", content, &s.result_scroll)
            } else {
                let rows = uniform_list("search-results", row_count, move |range, window, cx| {
                    render_rows(rows_owner.read(cx), range, window, cx)
                });
                with_scrollbar(theme, "search-bar", rows, &s.scroll)
            }
        };
        div()
            .w(px(body))
            .h(px(height))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(6.))
            .py(px(8.))
            .relative()
            .capture_key_down(cx.listener(move |n, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke;
                if key.key == "tab"
                    && !key.modifiers.control
                    && !key.modifiers.alt
                    && !key.modifiers.platform
                    && n.mode == super::Mode::Expanded(Some(Page::Search))
                    && n.calendar.is_none()
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    n.search.kind = next_filter(n.search.kind, key.modifiers.shift);
                    n.run_search(cx);
                    return;
                }
                if grid
                    && matches!(event.keystroke.key.as_str(), "left" | "right")
                    && n.search.menu.is_none()
                {
                    n.search_key(event, window, cx);
                    return;
                }
                if n.search.menu.is_some() && event.keystroke.key == "escape" {
                    n.search.menu = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(Self::search_key))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().min_w_0().child(s.input.clone()))
                    .child(
                        div()
                            .id("search-locations")
                            .px(px(9.))
                            .py(px(6.))
                            .rounded_md()
                            .bg(rgba(theme.overlay(0x16)))
                            .hover(|d| d.bg(rgba(theme.overlay(0x2a))))
                            .cursor_pointer()
                            .text_size(px(12.))
                            .child("Locations")
                            .on_press(cx.listener(|n, _, _, cx| {
                                n.open_settings_page(Some(SettingsPage::Search), cx)
                            })),
                    ),
            )
            .child(tabs)
            .when(flyout && split, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(2. * TILE_GAP + 1.))
                        .h(px(20.))
                        .flex_none()
                        .text_size(px(12.))
                        .text_color(rgb(muted))
                        .children(
                            [
                                ("Recent", s.recent_count),
                                ("Favorites", s.hits.len() - s.recent_count),
                            ]
                            .map(|(title, count)| {
                                div()
                                    .w(px(tile_width))
                                    .pl(px(8.))
                                    .child(format!("{title}  {count}"))
                            }),
                        ),
                )
            })
            .when_some(s.message, |d, msg| {
                d.child(div().text_color(rgb(muted)).text_size(px(10.)).child(msg))
            })
            .child(rows)
            .when(flyout, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(18.))
                        .h(px(24.))
                        .flex_none()
                        .border_t_1()
                        .border_color(rgb(theme.border))
                        .text_size(px(11.))
                        .text_color(rgb(muted))
                        .child("Enter  Open")
                        .child("Ctrl+Enter  Show in folder")
                        .child("Tab  Filter")
                        .child(div().flex_1())
                        .child("Esc  Close"),
                )
            })
            .when_some(s.menu.as_ref(), |d, (hit, left)| {
                d.child(self.result_menu(hit, *left, height, cx))
            })
    }
}

fn parent_label(path: &std::path::Path) -> String {
    let parent = path.parent().unwrap_or(path);
    let full = parent.display().to_string();
    if full.chars().count() <= 58 {
        return full;
    }
    let mut tail = PathBuf::new();
    for part in parent.components().rev() {
        let mut next = PathBuf::from(part.as_os_str());
        if !tail.as_os_str().is_empty() {
            next.push(&tail);
        }
        if !tail.as_os_str().is_empty() && next.display().to_string().chars().count() > 48 {
            break;
        }
        tail = next;
    }
    format!(
        "{}…\\{}",
        full.chars().take(3).collect::<String>(),
        tail.display()
    )
}

#[cfg(test)]
mod tests {
    use super::{Kind, PathBuf, View, next_filter, remember_app};

    #[test]
    fn file_categories_use_registered_icons_and_unambiguous_extensions() {
        use gpui::AssetSource;
        let cases = [
            ("Clip.MP4", "Video"),
            ("recording.m2ts", "Video"),
            ("photo.HEIC", "Image"),
            ("download.torrent", "Torrent"),
            ("song.flac", "Audio"),
            ("backup.tar.gz", "Archive"),
            ("source.ts", "Code"),
            ("report.PDF", "PDF"),
            ("budget.csv", "Spreadsheet"),
            ("বাংলা.txt", "Document"),
            ("README", "File"),
            ("clip.mp4.unknown", "File"),
        ];
        for (name, expected) in cases {
            let (icon, label, _) = super::file_visual(name);
            assert_eq!(label, expected, "{name}");
            assert!(crate::icons::Icons.load(icon).unwrap().is_some(), "{icon}");
        }
    }

    #[test]
    fn result_scrolling_counts_headings_but_selection_counts_hits() {
        use super::{Hit, result_child, section};
        let hit = |name: &str, kind, path: &str| Hit {
            name: name.into(),
            kind,
            path: path.into(),
        };
        let hits = vec![
            hit("App", Kind::App, "C:/test.exe"),
            hit("Second app", Kind::App, "C:/other.exe"),
            hit(
                "Environment",
                Kind::App,
                "winotch-settings:environment-system",
            ),
            hit(
                "Account environment",
                Kind::App,
                "winotch-settings:environment-account",
            ),
            hit("Folder", Kind::Folder, "C:/folder"),
            hit("File", Kind::File, "C:/file.txt"),
        ];
        assert_eq!(
            (0..hits.len())
                .map(|i| result_child(&hits, i))
                .collect::<Vec<_>>(),
            [1, 2, 4, 5, 7, 8]
        );
        assert_eq!(section(&hits[2]), "Settings");
        assert_eq!(section(&hits[4]), section(&hits[5]));
        assert_eq!(result_child(&hits[2..4], 0), 1);
    }

    #[test]
    fn tab_cycles_search_filters_in_both_directions() {
        let mut current = Kind::All;
        for next in [Kind::App, Kind::File, Kind::Folder, Kind::All] {
            assert_eq!(next_filter(current, false), next);
            assert_eq!(next_filter(next, true), current);
            current = next;
        }
    }
    #[test]
    fn flyout_uses_longer_list_and_limits_visible_rows() {
        assert_eq!(View::Both.flyout_rows(0, 0), 5);
        assert_eq!(View::Both.flyout_rows(8, 10), 8);
        assert_eq!(View::Both.flyout_rows(2, 10), 8);
        assert_eq!(View::Results.flyout_rows(0, 60), 14);
        assert_eq!(View::Both.columns(632., true), 2);
        assert_eq!(
            View::Both.cells(2, 1, 3),
            vec![Some(0), Some(1), None, Some(2)]
        );
    }

    #[test]
    fn split_grid_keeps_empty_cells_and_keyboard_order() {
        assert_eq!(
            View::Both.cells(4, 1, 4),
            vec![Some(0), None, Some(1), Some(2), None, None, Some(3), None]
        );
        assert_eq!(View::Both.cells(4, 0, 1), vec![None, None, Some(0), None]);
        assert!(View::Both.cells(4, 0, 0).is_empty());
    }
    #[test]
    fn toggle_returns_to_results_only_with_query() {
        use View::*;
        assert!(Both.toggle(Recent, true) == Favorites);
        assert!(Favorites.toggle(Favorites, true) == Both);
        assert!(Results.toggle(Recent, false) == Recent);
        assert!(Recent.toggle(Recent, false) == Results);
    }
    #[test]
    fn recent_launches_are_unique_bounded_and_newest_first() {
        let mut paths = Vec::new();
        for i in 0..14 {
            remember_app(&mut paths, i.to_string().into());
        }
        remember_app(&mut paths, "7".into());
        assert_eq!(paths.len(), 12);
        assert_eq!(paths[0], PathBuf::from("7"));
        assert_eq!(paths[1], PathBuf::from("13"));
        assert_eq!(
            paths
                .iter()
                .filter(|p| p.as_path() == std::path::Path::new("7"))
                .count(),
            1
        );
    }
}
