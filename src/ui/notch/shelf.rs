use crate::ui::{button::PressFeedback, notifications::render_image};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};

use super::{
    ClosingPanel, Mode, Notch, PAGE_ARROW_WIDTH, Page, crossed_drag_threshold, render_icon_pixels,
};
use crate::windows::app_icons::read_file_icon;
use crate::windows::file_drag::{self, DropEvent, DropState, TransferMode};

const TILE_HEIGHT: f32 = 82.0;
const GAP: f32 = 6.0;
const REFRESH_INTERVAL: Duration = Duration::from_millis(750);
const MAX_CARD_ICONS: usize = 64;

struct FileIcon {
    folder: bool,
    thumbnail: bool,
    modified: Option<std::time::SystemTime>,
    image: Option<Arc<RenderImage>>,
}

struct Item {
    id: usize,
    path: PathBuf,
}

#[derive(Default)]
pub(super) struct Shelf {
    items: Vec<Item>,
    selected: HashSet<usize>,
    next_id: usize,
    pub(super) preview: Option<usize>,
    icons: HashMap<usize, FileIcon>,
    viewport: Rc<Cell<(usize, usize)>>,
    refresh: Option<(async_channel::Sender<()>, Task<()>)>,
    mode: TransferMode,
    status: Option<&'static str>,
    show_tips: bool,
    pub(super) native: Option<DropState>,
    pub(super) incoming: Option<ClosingPanel>,
    pub(super) gesture: Option<(Point<Pixels>, usize)>,
    pub(super) dragging: bool,
}

impl Shelf {
    fn add(&mut self, paths: Vec<PathBuf>) {
        for path in paths {
            if self
                .items
                .iter()
                .any(|item| file_drag::same_path(&item.path, &path))
            {
                continue;
            }
            self.items.push(Item {
                id: self.next_id,
                path,
            });
            self.next_id += 1;
        }
    }

    fn prune(&mut self, missing: &HashSet<usize>) {
        self.preview = self.preview.filter(|id| !missing.contains(id));
        self.items.retain(|item| !missing.contains(&item.id));
        self.selected.retain(|id| !missing.contains(id));
        self.icons.retain(|id, _| !missing.contains(id));
    }

    fn select_all(&mut self) {
        self.selected = self.items.iter().map(|item| item.id).collect();
    }

    pub(super) fn select_only(&mut self, id: usize) {
        self.selected.clear();
        if self.items.iter().any(|item| item.id == id) {
            self.selected.insert(id);
        }
    }

    fn press_item(&mut self, id: usize, position: Point<Pixels>, ctrl: bool) {
        self.status = None;
        if ctrl {
            self.gesture = None;
            if !self.selected.remove(&id) {
                self.selected.insert(id);
            }
        } else {
            if !self.selected.contains(&id) {
                self.select_only(id);
            }
            self.gesture = Some((position, id));
        }
    }

    fn selected_paths(&self) -> Vec<(usize, PathBuf)> {
        self.items
            .iter()
            .filter(|item| self.selected.contains(&item.id))
            .map(|item| (item.id, item.path.clone()))
            .collect()
    }

    fn columns(width: f32) -> usize {
        let available = (width - PAGE_ARROW_WIDTH * 2.0).max(1.0);
        ((available + GAP) / (78.0 + GAP)).floor().max(1.0) as usize
    }

    fn icon_items(&self) -> impl Iterator<Item = &Item> {
        let (start, end) = self.viewport.get();
        let end = end.min(self.items.len());
        let start = start.min(end);
        let end = end.min(start + MAX_CARD_ICONS);
        let preview = self
            .preview
            .and_then(|id| self.items.binary_search_by_key(&id, |item| item.id).ok())
            .filter(|index| !(start..end).contains(index))
            .map(|index| &self.items[index]);
        self.items[start..end].iter().chain(preview)
    }

    pub(super) fn release_previews(&mut self) {
        // Keep staged paths and selection through close. Reload previews on demand.
        self.icons.clear();
        self.viewport.set((0, 0));
    }
}

// The list's row builder also runs for measurement. A decoration receives
// the actual visible range once the scroll offset and viewport are known.
struct ShelfViewport {
    range: Rc<Cell<(usize, usize)>>,
    columns: usize,
    wake: Option<async_channel::Sender<()>>,
}

impl UniformListDecoration for ShelfViewport {
    fn compute(
        &self,
        rows: Range<usize>,
        _: Bounds<Pixels>,
        _: Point<Pixels>,
        _: Pixels,
        _: usize,
        _: &mut Window,
        _: &mut App,
    ) -> AnyElement {
        let range = (rows.start * self.columns, rows.end * self.columns);
        if self.range.replace(range) != range
            && let Some(wake) = &self.wake
        {
            let _ = wake.try_send(());
        }
        div().into_any_element()
    }
}

fn path_is_missing(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

// Only decode PNG files on the shelf worker. Never read a cloud placeholder
// just because the shelf is visible, and bound the peak cost of large captures.
fn png_preview(path: &Path, metadata: &fs::Metadata) -> Option<Arc<RenderImage>> {
    use std::os::windows::fs::MetadataExt;
    use windows::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_REPARSE_POINT,
    };
    if !metadata.is_file()
        || !path.extension()?.eq_ignore_ascii_case("png")
        || metadata.file_attributes()
            & (FILE_ATTRIBUTE_OFFLINE.0
                | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
                | FILE_ATTRIBUTE_REPARSE_POINT.0)
            != 0
    {
        return None;
    }
    let mut reader = image::ImageReader::open(path).ok()?;
    reader.set_format(image::ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    limits.max_alloc = Some(192 * 1024 * 1024);
    reader.limits(limits);
    let image = reader.decode().ok()?;
    let bounded = if image.width() > 512 || image.height() > 256 {
        image.thumbnail(512, 256)
    } else {
        image
    };
    Some(render_image(bounded.into_rgba8()))
}

fn load_file_icon(path: &Path, metadata: &fs::Metadata) -> FileIcon {
    use std::os::windows::fs::FileTypeExt;
    let preview = png_preview(path, metadata);
    FileIcon {
        folder: metadata.is_dir() || metadata.file_type().is_symlink_dir(),
        thumbnail: preview.is_some(),
        modified: metadata.modified().ok(),
        image: preview
            .or_else(|| read_file_icon(path).and_then(|pixels| render_icon_pixels(&pixels))),
    }
}

impl Notch {
    pub(super) fn close_shelf_tips(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = std::mem::take(&mut self.shelf.show_tips);
        if was_open {
            cx.notify();
        }
        was_open
    }

    pub(super) fn add_to_shelf(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        self.shelf.preview = None;
        self.shelf.add(paths);
        self.shelf.status = None;
        self.finish_shelf_intake(true, cx);
        self.refresh_shelf(cx);
        if let Some((wake, _)) = &self.shelf.refresh {
            let _ = wake.try_send(());
        }
    }

    pub(super) fn shelf_drop(&mut self, event: DropEvent, window: &Window, cx: &mut Context<Self>) {
        if !matches!(event, DropEvent::Entered) {
            let inside = crate::windows::window::cursor_in_client_bounds(
                window,
                self.visible_bounds(window.viewport_size()),
            );
            self.track_hover(inside, std::time::Instant::now(), cx);
        }
        match event {
            DropEvent::Entered if self.appearance.read(cx).page_visible(Page::FileShelf) => {
                if self.shelf.incoming.is_none() {
                    self.shelf.incoming = Some(ClosingPanel {
                        mode: self.mode,
                        calendar: self.calendar.or(self.selection.suspended_calendar),
                    });
                    self.page_switch = None;
                    self.set_mode(Mode::Expanded(Some(Page::FileShelf)), cx);
                    self.closing_panel = None;
                    self.calendar = None;
                    cx.notify();
                }
            }
            DropEvent::Left => self.finish_shelf_intake(false, cx),
            DropEvent::Dropped(paths) if self.appearance.read(cx).page_visible(Page::FileShelf) => {
                self.add_to_shelf(paths, cx);
            }
            _ => self.finish_shelf_intake(false, cx),
        }
    }

    pub(super) fn sync_shelf(&mut self, enabled: bool, cx: &mut Context<Self>) {
        if enabled {
            self.refresh_shelf(cx);
            return;
        }
        self.shelf.preview = None;
        self.shelf.refresh = None;
        self.shelf.selected = Default::default();
        self.shelf.gesture = None;
        self.shelf.viewport.set((0, 0));
        for (_, icon) in self.shelf.icons.drain() {
            if let Some(image) = icon.image {
                cx.drop_image(image, None);
            }
        }
    }

    pub(super) fn refresh_shelf(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Expanded(Some(Page::FileShelf))
            || self.calendar.is_some()
            || self.shelf.items.is_empty()
            || !self.appearance.read(cx).page_visible(Page::FileShelf)
        {
            self.shelf.refresh = None;
            if self.shelf.items.is_empty() {
                self.shelf.release_previews();
            }
            return;
        }
        if self.shelf.refresh.is_some() {
            return;
        }
        let (wake, changed) = async_channel::bounded(1);
        self.shelf.refresh = Some((
            wake,
            cx.spawn(async move |this, cx| {
                let executor = cx.background_executor().clone();
                let mut next_scan = Instant::now();
                loop {
                    let scan = Instant::now() >= next_scan;
                    let Ok((paths, icons)) = this.read_with(cx, |notch, _| {
                        let shelf = &notch.shelf;
                        let icons = shelf
                            .icon_items()
                            .map(|item| {
                                (
                                    item.id,
                                    item.path.clone(),
                                    shelf.icons.get(&item.id).map(|icon| icon.modified),
                                )
                            })
                            .collect::<Vec<_>>();
                        let paths = if scan {
                            let visible: HashSet<_> = icons.iter().map(|(id, _, _)| *id).collect();
                            shelf
                                .items
                                .iter()
                                .filter(|item| !visible.contains(&item.id))
                                .map(|item| (item.id, item.path.clone()))
                                .collect::<Vec<_>>()
                        } else {
                            Vec::new()
                        };
                        (paths, icons)
                    }) else {
                        break;
                    };

                    let (missing, icons) = executor
                        .spawn(async move {
                            let mut missing = HashSet::new();
                            let mut updated = Vec::new();
                            for (id, path, loaded) in icons {
                                match fs::symlink_metadata(&path) {
                                    Ok(metadata) if loaded != Some(metadata.modified().ok()) => {
                                        updated.push((id, load_file_icon(&path, &metadata)))
                                    }
                                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                                        missing.insert(id);
                                    }
                                    _ => {}
                                }
                            }
                            missing.extend(
                                paths
                                    .into_iter()
                                    .filter_map(|(id, path)| path_is_missing(&path).then_some(id)),
                            );
                            (missing, updated)
                        })
                        .await;
                    if this
                        .update(cx, |notch, cx| {
                            let shelf = &mut notch.shelf;
                            if !missing.is_empty() {
                                shelf.prune(&missing);
                            }
                            let wanted: HashSet<_> =
                                shelf.icon_items().map(|item| item.id).collect();
                            shelf.icons.retain(|id, _| wanted.contains(id));
                            let mut redraw = !missing.is_empty();
                            for (id, icon) in icons {
                                if wanted.contains(&id) {
                                    shelf.icons.insert(id, icon);
                                    redraw = true;
                                }
                            }
                            if redraw {
                                cx.notify();
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    if scan {
                        next_scan = Instant::now() + REFRESH_INTERVAL;
                    }
                    futures_lite::future::race(
                        async {
                            let _ = changed.recv().await;
                        },
                        executor.timer(next_scan.saturating_duration_since(Instant::now())),
                    )
                    .await;
                }
            }),
        ));
    }

    pub(super) fn finish_shelf_intake(&mut self, accepted: bool, cx: &mut Context<Self>) {
        let previous = self.shelf.incoming.take();
        if accepted {
            self.selection.select_page(Page::FileShelf);
            self.set_mode(self.hover_mode(), cx);
        } else if let Some(previous) = previous {
            // A cancelled drag only borrowed the shelf. Restore the panel even
            // when the pointer left the notch before the drag ended.
            let mode = self.hover_mode();
            self.set_mode(mode, cx);
            if matches!(mode, Mode::Expanded(_) | Mode::Notifications) {
                self.closing_panel = None;
                self.calendar = previous.calendar;
            } else {
                self.selection.suspended_calendar = previous.calendar;
            }
        } else {
            return;
        }
        cx.notify();
    }

    pub(super) fn shelf_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.pressed_button != Some(MouseButton::Left) {
            self.shelf.gesture = None;
            return;
        }
        let Some((start, _)) = &self.shelf.gesture else {
            return;
        };
        if !crossed_drag_threshold(*start, event.position) {
            return;
        }
        self.shelf.gesture = None;
        let Some(native) = self.shelf.native.clone() else {
            return;
        };
        let offered = self.shelf.selected_paths();
        if offered.is_empty() {
            return;
        }
        let mode = self.shelf.mode;
        self.shelf.dragging = true;
        self.shelf.status = None;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let (available, mut missing) = executor
                .spawn(async move {
                    let mut available = Vec::new();
                    let mut missing = HashSet::new();
                    for (id, path) in offered {
                        if path_is_missing(&path) {
                            missing.insert(id);
                        } else {
                            available.push((id, path));
                        }
                    }
                    (available, missing)
                })
                .await;
            let paths = available
                .iter()
                .map(|(_, path)| path.clone())
                .collect::<Vec<_>>();
            let result = if paths.is_empty() {
                Ok(false)
            } else {
                file_drag::drag(&paths, mode, &native, &executor).await
            };
            if let Err(error) = &result {
                crate::diagnostic_error!("File Shelf drag failed: {error}");
            }
            // Explorer can finish a transfer without reporting MOVE, or finish it later.
            // Check the original paths now and let the regular refresh catch later changes.
            if mode == TransferMode::Move {
                missing = executor
                    .spawn(async move {
                        missing.extend(
                            available
                                .into_iter()
                                .filter_map(|(id, path)| path_is_missing(&path).then_some(id)),
                        );
                        missing
                    })
                    .await;
            }
            let _ = this.update(cx, |notch, cx| {
                notch.shelf.prune(&missing);
                if result.is_err() {
                    notch.shelf.status = Some("Windows couldn’t start the transfer.");
                }
                notch.end_shelf_drag(cx);
            });
        })
        .detach();
        cx.notify();
    }

    fn end_shelf_drag(&mut self, cx: &mut Context<Self>) {
        self.shelf.dragging = false;
        if self.mode == Mode::Expanded(Some(Page::FileShelf)) {
            self.set_mode(self.hover_mode(), cx);
        }
        cx.notify();
    }

    pub(super) fn shelf_panel(&self, width: f32, height: f32, cx: &Context<Self>) -> Stateful<Div> {
        let theme = self.palette;
        let muted = theme.muted();

        let shelf = &self.shelf;
        let body_width = (width - 2.0 * PAGE_ARROW_WIDTH).max(1.0);
        if shelf.incoming.is_none()
            && let Some(id) = shelf.preview
            && let Some(item) = shelf.items.iter().find(|item| item.id == id)
            && let Some(icon) = shelf.icons.get(&id).filter(|icon| icon.thumbnail)
            && let Some(image) = &icon.image
        {
            let name = item
                .path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let close = cx.listener(|view, _, _, cx| {
                view.shelf.preview = None;
                cx.notify();
            });
            return div()
                .id("file-shelf")
                .w(px(body_width))
                .h(px(height))
                .flex_none()
                .flex()
                .flex_col()
                .py(px(5.))
                .gap(px(5.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .flex_none()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.))
                                .truncate()
                                .text_size(px(12.))
                                .text_color(rgb(theme.ink()))
                                .child(name),
                        )
                        .child(shelf_button(theme, "Back", false, true).on_press(close)),
                )
                .child(
                    div()
                        .id("shelf-image-preview")
                        .flex_1()
                        .min_h(px(0.))
                        .w_full()
                        .rounded_md()
                        .overflow_hidden()
                        .bg(rgb(theme.card))
                        .cursor_pointer()
                        .child(
                            img(self.list_images.visible(Page::FileShelf, image.clone()))
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .on_click(cx.listener(|notch, _, _, cx| {
                            notch.shelf.preview = None;
                            cx.notify();
                        })),
                );
        }
        let columns = Shelf::columns(width);
        let card_width = ((body_width - (columns - 1) as f32 * GAP) / columns as f32).floor();
        let can_drag = shelf.native.is_some() && !shelf.dragging && shelf.incoming.is_none();
        let count = shelf.items.len();
        let selected_count = shelf.selected.len();
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(4.0))
            .h(px(26.0))
            .flex_none()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .truncate()
                    .child(Page::FileShelf.label()),
            )
            .child(
                div()
                    .flex()
                    .gap(px(3.0))
                    .items_center()
                    .child(
                        shelf_button(
                            theme,
                            "Copy",
                            shelf.mode == TransferMode::Copy,
                            !shelf.dragging,
                        )
                        .on_press(cx.listener(|notch, _, _, cx| {
                            if !notch.shelf.dragging {
                                notch.shelf.mode = TransferMode::Copy;
                                cx.notify();
                            }
                        })),
                    )
                    .child(
                        shelf_button(
                            theme,
                            "Move",
                            shelf.mode == TransferMode::Move,
                            !shelf.dragging,
                        )
                        .on_press(cx.listener(|notch, _, _, cx| {
                            if !notch.shelf.dragging {
                                notch.shelf.mode = TransferMode::Move;
                                cx.notify();
                            }
                        })),
                    )
                    .when(count > 0, |toolbar| {
                        toolbar.child(
                            shelf_button(theme, "Select all", selected_count == count, can_drag)
                                .on_press(cx.listener(move |notch, _, _, cx| {
                                    if can_drag {
                                        notch.shelf.select_all();
                                        notch.shelf.status = None;
                                        cx.notify();
                                    }
                                })),
                        )
                    })
                    .child(
                        shelf_button(theme, "Clear", false, count > 0 && !shelf.dragging).on_press(
                            cx.listener(|notch, _, _, cx| {
                                if !notch.shelf.dragging {
                                    notch.shelf.items.clear();
                                    notch.shelf.icons.clear();
                                    notch.shelf.selected.clear();
                                    notch.shelf.status = None;
                                    cx.notify();
                                }
                            }),
                        ),
                    )
                    .child(
                        super::tips::button(theme, "Shelf tips", 26., shelf.show_tips).on_press(
                            cx.listener(|notch, _, _, cx| {
                                notch.shelf.show_tips = !notch.shelf.show_tips;
                                cx.notify();
                            }),
                        ),
                    ),
            );

        let status = if shelf.native.is_none() {
            Some("Windows drag and drop is unavailable.".into())
        } else if shelf.incoming.is_some() {
            Some("Drop to add to the shelf".into())
        } else if shelf.dragging {
            Some("Waiting for the drop to finish…".into())
        } else if let Some(status) = shelf.status {
            Some(status.into())
        } else if count == 0 {
            None
        } else if selected_count > 0 {
            Some(format!(
                "{selected_count} selected · Drag to {}",
                if shelf.mode == TransferMode::Copy {
                    "copy"
                } else {
                    "move"
                }
            ))
        } else {
            Some(format!(
                "{count} {} · Ctrl+click to select multiple",
                if count == 1 { "item" } else { "items" }
            ))
        };
        let notch = cx.entity();
        let contents = uniform_list(
            "file-shelf-scroll",
            count.div_ceil(columns),
            move |range, window, cx| {
                let view = notch.read(cx);
                range
                    .map(|row| {
                        let cards = view.shelf.items.iter().skip(row * columns).take(columns);
                        div()
                            .w_full()
                            .h(px(TILE_HEIGHT + GAP))
                            .flex()
                            .gap(px(GAP))
                            .children(cards.map(|item| {
                                view.shelf_card(item, card_width, can_drag, &notch, window)
                            }))
                    })
                    .collect()
            },
        )
        .with_decoration(ShelfViewport {
            range: shelf.viewport.clone(),
            columns,
            wake: shelf.refresh.as_ref().map(|(wake, _)| wake.clone()),
        })
        .size_full();
        let incoming = shelf.incoming.is_some();
        div()
            .id("file-shelf")
            .w(px(body_width))
            .h(px(height))
            .flex_none()
            .flex()
            .flex_col()
            .pt(px(4.0))
            .pb(px(8.0))
            .gap(px(4.0))
            .relative()
            .child(header)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .relative()
                    .child(if count == 0 {
                        div()
                            .id("file-shelf-empty")
                            .size_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .border_1()
                            .border_color(if incoming {
                                rgb(theme.accent())
                            } else {
                                rgb(theme.border)
                            })
                            .text_color(if incoming {
                                rgb(theme.accent())
                            } else {
                                rgb(muted)
                            })
                            .text_size(px(12.0))
                            .child("Drop files or folders here")
                    } else {
                        div()
                            .id("file-shelf-grid")
                            .size_full()
                            .overflow_hidden()
                            .child(contents)
                    })
                    .when(incoming && count > 0, |grid| {
                        grid.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded_md()
                                .border_1()
                                .border_color(rgb(theme.accent()))
                                .bg(rgba((theme.accent() << 8) | 0x18)),
                        )
                    }),
            )
            .when_some(status, |panel, status| {
                panel.child(
                    div()
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(if incoming {
                            rgb(theme.accent())
                        } else {
                            rgb(muted)
                        })
                        .truncate()
                        .child(status),
                )
            })
            .when(shelf.show_tips && !incoming && !shelf.dragging, |panel| {
                panel.child(super::tips::popover(
                    theme,
                    "Shelf tips",
                    &[
                        ("Drop files", "Stage files or folders on the Shelf"),
                        ("Ctrl+click", "Select or deselect individual items"),
                        ("Select all", "Select every staged item"),
                        ("Drag out", "Copy or move the selected items"),
                        ("Clear", "Remove everything from the Shelf"),
                    ],
                    4.,
                    26.,
                    height,
                    cx.listener(|notch, _, _, cx| {
                        notch.close_shelf_tips(cx);
                    }),
                ))
            })
    }

    fn shelf_card(
        &self,
        item: &Item,
        width: f32,
        can_drag: bool,
        entity: &Entity<Self>,
        window: &Window,
    ) -> Stateful<Div> {
        let name = item
            .path
            .file_name()
            .unwrap_or(item.path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let id = item.id;
        let theme = self.palette;
        let selected = self.shelf.selected.contains(&id);
        let file_icon = self.shelf.icons.get(&id);
        let thumbnail = file_icon.is_some_and(|icon| icon.thumbnail);
        let icon = if let Some(image) = file_icon.and_then(|icon| icon.image.clone()) {
            div().size_full().child(
                img(self.list_images.visible(Page::FileShelf, image))
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            )
        } else if file_icon.is_some_and(|icon| icon.folder) {
            div()
                .relative()
                .w(px(31.0))
                .h(px(23.0))
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .w(px(12.0))
                        .h(px(7.0))
                        .rounded_sm()
                        .bg(rgb(0xe1a94e)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(5.0))
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .rounded_sm()
                        .bg(rgb(0xffcb72)),
                )
        } else {
            div()
                .w(px(23.0))
                .h(px(29.0))
                .rounded_sm()
                .bg(rgb(0xdce4f1))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(3.0))
                .child(div().w(px(12.0)).h(px(2.0)).bg(rgb(0x8792a6)))
                .child(div().w(px(12.0)).h(px(2.0)).bg(rgb(0x8792a6)))
        };
        div()
            .id(("shelf-item", id))
            .relative()
            .w(px(width))
            .h(px(TILE_HEIGHT))
            .flex_none()
            .rounded_md()
            .border_1()
            .border_color(rgb(if selected { theme.accent() } else { theme.card }))
            .bg(rgb(if selected { theme.selected } else { theme.card }))
            .text_color(rgb(theme.ink()))
            .hover(move |card| card.bg(rgb(theme.hover)))
            .child(
                div()
                    .id("drag-item")
                    .size_full()
                    .px(px(4.0))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .items_center()
                    .gap(px(5.0))
                    .when(can_drag, |card| card.cursor(CursorStyle::OpenHand))
                    .child(
                        div()
                            .when(thumbnail, |area| area.w_full().h(px(49.)))
                            .when(!thumbnail, |area| area.size(px(36.)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_center()
                            .text_size(px(11.0))
                            .truncate()
                            .child(name),
                    )
                    .when(thumbnail, |card| {
                        card.cursor_pointer().on_click(window.listener_for(
                            entity,
                            move |notch, event: &ClickEvent, _, cx| {
                                if !event.modifiers().control
                                    && !notch.shelf.dragging
                                    && notch.shelf.incoming.is_none()
                                {
                                    notch.shelf.preview = Some(id);
                                    cx.notify();
                                }
                            },
                        ))
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        window.listener_for(entity, move |notch, event: &MouseDownEvent, _, cx| {
                            if can_drag {
                                notch
                                    .shelf
                                    .press_item(id, event.position, event.modifiers.control);
                                cx.notify();
                            }
                        }),
                    ),
            )
            .child(
                div()
                    .id("remove-item")
                    .absolute()
                    .top(px(2.0))
                    .right(px(3.0))
                    .size(px(18.0))
                    .rounded_sm()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(rgb(crate::icons::red(theme.light())))
                    .cursor_pointer()
                    .hover(|button| button.bg(rgb(theme.hover)).text_color(rgb(theme.ink())))
                    .child("×")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_press(window.listener_for(entity, move |notch, _, _, cx| {
                        if !notch.shelf.dragging {
                            notch.shelf.prune(&HashSet::from([id]));
                            notch.shelf.status = None;
                            cx.notify();
                        }
                    })),
            )
    }
}

fn shelf_button(
    theme: crate::ui::palette::Palette,
    label: &'static str,
    selected: bool,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(label)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(5.))
        .rounded_full()
        .h(px(25.))
        .px(px(10.))
        .text_size(px(11.))
        .bg(rgb(if selected {
            theme.selected
        } else {
            theme.control
        }))
        .text_color(rgb(if label == "Clear" {
            theme.warning()
        } else {
            theme.ink()
        }))
        .when(!matches!(label, "Select all" | "Back"), |d| {
            let icon = match label {
                "Clear" => "trash.svg",
                "Copy" => "copy.svg",
                _ => "arrow-right.svg",
            };
            d.child(theme.icon(icon, 13.))
        })
        .opacity(if enabled { 1.0 } else { 0.45 })
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(rgb(theme.hover)))
        })
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::{Shelf, path_is_missing};
    use gpui::point;
    use std::{collections::HashSet, fs, io, path::PathBuf};

    #[test]
    fn shelf_images_are_bounded_and_invalid_png_falls_back_to_file_icon() -> io::Result<()> {
        use super::png_preview;
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("test.PNG");
        let fixture = image::RgbaImage::from_pixel(835, 326, image::Rgba([251, 61, 82, 255]));
        fixture.save(&path).unwrap();
        let thumb = png_preview(&path, &fs::metadata(&path)?).unwrap();
        let size = thumb.size(0);
        assert_eq!(size.width.0, 512);
        assert!((198..=201).contains(&size.height.0));
        fs::write(&path, b"invalid")?;
        assert!(png_preview(&path, &fs::metadata(&path)?).is_none());
        Ok(())
    }

    #[test]
    fn shelf_limits_icons_to_the_viewport_and_open_preview() {
        let mut shelf = Shelf::default();
        shelf.add(
            (0..125)
                .map(|i| PathBuf::from(format!("{i}.png")))
                .collect(),
        );
        shelf.viewport.set((0, 125));
        assert_eq!(shelf.icon_items().count(), super::MAX_CARD_ICONS);
        shelf.viewport.set((116, 132));
        shelf.preview = Some(1);
        let ids: Vec<_> = shelf.icon_items().map(|item| item.id).collect();
        assert_eq!(ids, (116..125).chain([1]).collect::<Vec<_>>());
        shelf.preview = Some(119);
        assert_eq!(shelf.icon_items().count(), 9);
        shelf.prune(&(0..121).collect());
        assert_eq!(shelf.icon_items().count(), 0);
        shelf.viewport.set((0, 16));
        assert_eq!(shelf.icon_items().count(), 4);
    }

    #[test]
    fn stages_each_path_once_and_keeps_large_selections() {
        let mut shelf = Shelf::default();
        let folder = PathBuf::from(r"C:\test\Folder");
        shelf.add(vec![folder.clone(), PathBuf::from(r"c:\TEST\folder")]);
        assert_eq!(shelf.items.len(), 1);
        assert_eq!(shelf.items[0].path, folder);

        shelf.add(
            (0..50)
                .map(|index| PathBuf::from(format!(r"C:\test\{index}.txt")))
                .collect(),
        );
        assert_eq!(shelf.items.len(), 51);
    }

    #[test]
    fn select_all_and_control_click_determine_the_dragged_group() {
        let mut shelf = Shelf::default();
        let paths = (0..5)
            .map(|id| PathBuf::from(format!(r"C:\test\{id}.txt")))
            .collect::<Vec<_>>();
        shelf.add(paths.clone());
        shelf.select_all();
        assert_eq!(
            shelf.selected_paths(),
            paths.iter().cloned().enumerate().collect::<Vec<_>>()
        );

        let position = point(gpui::px(0.0), gpui::px(0.0));
        shelf.press_item(1, position, true);
        shelf.press_item(3, position, true);
        assert!(shelf.gesture.is_none());
        shelf.press_item(2, position, false);
        assert_eq!(shelf.gesture, Some((position, 2)));
        assert_eq!(
            shelf.selected_paths(),
            [0, 2, 4].map(|id| (id, paths[id].clone()))
        );

        shelf.press_item(1, position, false);
        assert_eq!(shelf.selected_paths(), vec![(1, paths[1].clone())]);
        shelf.press_item(3, position, true);
        shelf.press_item(4, position, true);
        assert_eq!(
            shelf.selected_paths(),
            [1, 3, 4].map(|id| (id, paths[id].clone()))
        );
    }

    #[test]
    fn a_partial_move_only_removes_paths_confirmed_gone() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let relocated = directory.path().join("relocated.txt");
        let retained = directory.path().join("retained.txt");
        fs::write(&relocated, "moves")?;
        fs::write(&retained, "stays")?;
        let offered = vec![relocated.clone(), retained.clone()];
        let mut shelf = Shelf::default();
        shelf.add(offered.clone());
        shelf.select_all();
        assert!(offered.iter().all(|path| !path_is_missing(path)));
        fs::rename(&relocated, directory.path().join("destination.txt"))?;
        let missing: HashSet<_> = shelf
            .items
            .iter()
            .filter(|item| path_is_missing(&item.path))
            .map(|item| item.id)
            .collect();
        shelf.prune(&missing);
        assert_eq!(shelf.items.len(), 1);
        assert_eq!(shelf.items[0].path, retained);
        assert_eq!(shelf.selected_paths(), vec![(1, retained)]);

        fs::write(&relocated, "different file at the same path")?;
        shelf.add(vec![relocated.clone()]);
        shelf.prune(&missing);
        assert_eq!(shelf.items.len(), 2);
        assert_eq!(shelf.items[1].path, relocated);
        assert_eq!(shelf.selected.len(), 1);
        Ok(())
    }
}
