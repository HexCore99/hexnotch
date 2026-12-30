mod drag;
mod storage;

use crate::ui::button::PressFeedback;
use std::{
    borrow::Cow,
    cell::RefCell,
    io::Cursor,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};
use image::{
    DynamicImage, ImageDecoder, ImageFormat, ImageReader, Limits, RgbaImage,
    codecs::bmp::BmpDecoder,
};
use sha2::{Digest, Sha256};

use super::{Mode, Notch, PAGE_ARROW_WIDTH, Page};
use crate::appearance::{ClipboardSettings, MAX_CLIPBOARD_ITEMS};
use crate::ui::{
    notifications::render_image,
    settings::text_input::{TextChanged, TextInput},
};
use crate::windows::clipboard::{self as native, GifData, ImageKind, Payload, Watch};

const MAX_BYTES: usize = 128 * 1024 * 1024;
const CLEAR_TIMEOUT: Duration = Duration::from_secs(3);
const GRID_COLUMNS: usize = 3;
const GRID_GAP: f32 = 5.;
const CARD_HEIGHT: f32 = 72.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Category {
    All,
    Text,
    Links,
    Images,
    Files,
}

impl Category {
    const OPTIONS: [(Self, &'static str); 5] = [
        (Self::All, "All"),
        (Self::Text, "Text"),
        (Self::Links, "Links"),
        (Self::Images, "Images"),
        (Self::Files, "Files"),
    ];

    fn kind(self) -> &'static str {
        match self {
            Self::All | Self::Text => "Text",
            Self::Links => "Link",
            Self::Images => "Image",
            Self::Files => "Files",
        }
    }
}

pub(super) struct Prepared {
    title: SharedString,
    payload: Arc<Payload>,
    category: Category,
    bytes: usize,
    thumbnail: Option<RgbaImage>,
    image_dimensions: Option<(u32, u32)>,
    image_hash: Option<[u8; 32]>,
    missing: usize,
    search: String,
}

impl Prepared {
    #[cfg(test)]
    fn new(payload: Payload) -> Option<Self> {
        Self::prepare(payload, false)
    }

    pub(super) fn gif(bytes: Vec<u8>, persistent: bool) -> Option<Self> {
        Self::prepare(Payload::Gif(GifData::Memory(bytes)), persistent)
    }

    fn prepare(mut payload: Payload, persistent: bool) -> Option<Self> {
        let mut prepared = Self {
            title: SharedString::default(),
            category: Category::Text,
            bytes: 0,
            thumbnail: None,
            image_dimensions: None,
            image_hash: None,
            missing: 0,
            search: String::new(),
            payload: Arc::new(Payload::Text(String::new())),
        };
        match &mut payload {
            Payload::Text(text) => {
                prepared.category = text_category(text);
                prepared.bytes = text.capacity();
                if !text.is_ascii() {
                    prepared.search = text.to_lowercase();
                }
            }
            Payload::Files(paths) => {
                prepared.category = Category::Files;
                prepared.bytes = paths.iter().map(|path| path.capacity()).sum::<usize>()
                    + paths.capacity() * std::mem::size_of::<PathBuf>();
                prepared.missing = missing_paths(paths);
                prepared.search = paths
                    .iter()
                    .map(|path| path.to_string_lossy().to_lowercase())
                    .collect::<Vec<_>>()
                    .join("\0");
            }
            Payload::Gif(GifData::Memory(bytes)) => {
                let image = gif_poster(bytes)?;
                prepared.category = Category::Images;
                prepared.image_dimensions = Some((image.width(), image.height()));
                // Animations with the same first frame may differ later.
                prepared.image_hash = Some(Sha256::digest(bytes.as_slice()).into());
                let thumbnail = image.thumbnail(256, 96).into_rgba8();
                prepared.bytes = bytes.capacity() + thumbnail.as_raw().capacity();
                prepared.thumbnail = Some(thumbnail);
                if persistent && let Ok(file) = storage::cache_image(bytes) {
                    payload = Payload::Gif(GifData::Cached(file));
                }
            }
            Payload::Gif(GifData::Cached(_)) | Payload::CachedPng(_) => return None,
            Payload::Image(formats) => {
                prepared.category = Category::Images;
                // Prefer a valid PNG; legacy histories may also contain two
                // full bitmap copies. Decode only the first usable source.
                let (i, image) = formats
                    .iter()
                    .enumerate()
                    .find_map(|(i, format)| decode_image(format).map(|image| (i, image)))?;
                let source = formats.swap_remove(i);
                formats.clear();
                let image = image.into_rgba8();
                let dimensions = image.dimensions();
                prepared.image_hash = Some(
                    Sha256::new()
                        .chain_update(dimensions.0.to_le_bytes())
                        .chain_update(dimensions.1.to_le_bytes())
                        .chain_update(image.as_raw())
                        .finalize()
                        .into(),
                );
                prepared.image_dimensions = Some(dimensions);
                let png = if source.kind == ImageKind::Png {
                    source.bytes
                } else {
                    use image::ImageEncoder;
                    let mut bytes = Vec::new();
                    image::codecs::png::PngEncoder::new(&mut bytes)
                        .write_image(
                            image.as_raw(),
                            dimensions.0,
                            dimensions.1,
                            image::ExtendedColorType::Rgba8,
                        )
                        .ok()?;
                    bytes
                };
                let thumbnail = DynamicImage::ImageRgba8(image)
                    .thumbnail(256, 96)
                    .into_rgba8();
                prepared.bytes = png.len() + thumbnail.as_raw().capacity();
                if persistent && let Ok(file) = storage::cache_image(&png) {
                    payload = Payload::CachedPng(file);
                } else {
                    formats.push(native::ImageFormat {
                        kind: ImageKind::Png,
                        bytes: png,
                    });
                }
                prepared.thumbnail = Some(thumbnail);
            }
        }
        let title = match &payload {
            Payload::Text(text) => text
                .trim()
                .chars()
                .take(240)
                .map(|ch| if ch.is_control() { ' ' } else { ch })
                .collect(),
            Payload::Files(paths) => file_title(paths),
            Payload::Gif(_) => {
                let (w, h) = prepared.image_dimensions?;
                prepared.search = format!("gif {w}×{h}");
                format!("GIF · {w}×{h}")
            }
            Payload::Image(_) | Payload::CachedPng(_) => prepared
                .image_dimensions
                .map_or_else(String::new, |(w, h)| format!("{w}×{h}")),
        };
        let title = if title.is_empty() {
            "Whitespace".into()
        } else {
            title
        };
        prepared.bytes += prepared.search.capacity() + title.len();
        prepared.title = title.into();
        prepared.payload = Arc::new(payload);
        Some(prepared)
    }

    fn matches(&self, category: Category, query: &str) -> bool {
        if category != Category::All && category != self.category {
            return false;
        }
        if query.is_empty() {
            return true;
        }
        match self.payload.as_ref() {
            Payload::Text(text) if self.search.is_empty() => ascii_contains(text, query),
            _ => self.search.contains(query),
        }
    }

    fn same_content(&self, other: &Self) -> bool {
        match (self.payload.as_ref(), other.payload.as_ref()) {
            (Payload::Text(a), Payload::Text(b)) => a == b,
            (Payload::Files(a), Payload::Files(b)) => a == b,
            _ if self.image_hash.is_some() => self.image_hash == other.image_hash,
            _ => false,
        }
    }
}

// The query has already been lowercased. Fold ASCII clips in overlapping
// windows only on filter changes, without retaining a second copy of each clip.
fn ascii_contains(text: &str, query: &str) -> bool {
    if query.is_empty() {
        return true;
    }
    if query.len() > text.len() || !query.is_ascii() {
        return false;
    }
    let mut buf = [0u8; 8192];
    if query.len() > buf.len() / 2 {
        return text.to_ascii_lowercase().contains(query);
    }
    let finder = memchr::memmem::Finder::new(query);
    let mut remaining = text.as_bytes();
    loop {
        let len = remaining.len().min(buf.len());
        let part = &mut buf[..len];
        part.copy_from_slice(&remaining[..len]);
        part.make_ascii_lowercase();
        if finder.find(part).is_some() {
            return true;
        }
        if len == remaining.len() {
            return false;
        }
        remaining = &remaining[len - (query.len() - 1)..];
    }
}

fn text_category(text: &str) -> Category {
    let text = text.trim();
    let is_link = !text.contains(char::is_whitespace)
        && url::Url::parse(text).is_ok_and(|url| {
            matches!(url.scheme(), "http" | "https") && text.split_once("://").is_some()
        });
    if is_link {
        Category::Links
    } else {
        Category::Text
    }
}

fn missing_paths(paths: &[PathBuf]) -> usize {
    paths
        .iter()
        .filter(|path| matches!(path.try_exists(), Ok(false)))
        .count()
}

fn gif_poster(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Gif);
    reader.limits(image_limits());
    reader.decode().ok()
}

fn image_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits
}

fn decode_image(format: &native::ImageFormat) -> Option<DynamicImage> {
    let limits = image_limits();
    if format.kind == ImageKind::Png {
        let mut reader = ImageReader::with_format(Cursor::new(&format.bytes), ImageFormat::Png);
        reader.limits(limits);
        return reader.decode().ok();
    }
    let dib = &format.bytes;
    let field = |offset| {
        Some(u32::from_le_bytes(
            dib.get(offset..offset + 4)?.try_into().ok()?,
        ))
    };
    let mut decoder = if matches!(field(0), Some(108 | 124)) && field(16) == Some(3) {
        // V4/V5 keep bit masks inside the DIB header. Give the decoder an explicit pixel
        // offset because its headerless mode skips the masks again for these variants.
        let size = 14 + dib.len() as u32;
        let offset = (14 + field(0)?).checked_add(field(32)?.checked_mul(4)?)?;
        if offset >= size {
            return None;
        }
        let mut bmp = Vec::with_capacity(size as usize);
        bmp.extend(b"BM");
        for value in [size, 0, offset] {
            bmp.extend(value.to_le_bytes());
        }
        bmp.extend_from_slice(dib);
        BmpDecoder::new(Cursor::new(Cow::Owned(bmp))).ok()?
    } else {
        BmpDecoder::new_without_file_header(Cursor::new(Cow::Borrowed(dib.as_slice()))).ok()?
    };
    decoder.set_limits(limits).ok()?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) * 4 > 64 * 1024 * 1024 {
        return None;
    }
    DynamicImage::from_decoder(decoder).ok()
}

fn paste_image(payload: &Payload) -> Option<Payload> {
    let bytes = match payload {
        Payload::CachedPng(file) => storage::read_image(file).ok()?,
        Payload::Image(formats) => formats.first()?.bytes.clone(),
        _ => return None,
    };
    let png = native::ImageFormat {
        kind: ImageKind::Png,
        bytes,
    };
    let image = decode_image(&png)?.into_rgba8();
    Some(Payload::Image(vec![
        png,
        native::ImageFormat {
            kind: ImageKind::DibV5,
            bytes: dib_v5(&image),
        },
        native::ImageFormat {
            kind: ImageKind::Dib,
            bytes: classic_dib(&image)?,
        },
    ]))
}

fn dib_v5(image: &RgbaImage) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(124 + image.as_raw().len());
    for field in [
        124u32, // BITMAPV5HEADER size
        image.width(),
        (-(image.height() as i32)) as u32, // Top-down rows
        1 | (32 << 16),                    // Planes and bits per pixel
        3,                                 // BI_BITFIELDS
        image.as_raw().len() as u32,
        0,
        0,
        0,
        0,
        0x00ff0000,
        0x0000ff00,
        0x000000ff,
        0xff000000,
        0x73524742, // LCS_sRGB
    ] {
        bytes.extend(field.to_le_bytes());
    }
    bytes.resize(124, 0);
    for [r, g, b, a] in image.pixels().map(|pixel| pixel.0) {
        bytes.extend([b, g, r, a]);
    }
    bytes
}

fn classic_dib(image: &RgbaImage) -> Option<Vec<u8>> {
    // CF_DIB uses bottom-up BGR scanlines padded to a 4-byte boundary.
    // Fill the final buffer directly instead of cloning RGBA, converting to RGB,
    // encoding a BMP and then copying it again to strip the file header.
    let stride = (image.width() as usize * 3).next_multiple_of(4);
    let size = stride.checked_mul(image.height() as usize)?;
    let mut bytes = vec![0; 40 + size];
    for (chunk, field) in bytes.chunks_exact_mut(4).zip([
        40u32,
        image.width(),
        image.height(),
        1 | (24 << 16),
        0,
        u32::try_from(size).ok()?,
    ]) {
        chunk.copy_from_slice(&field.to_le_bytes());
    }
    for (row, src) in bytes[40..].chunks_exact_mut(stride).zip(image.rows().rev()) {
        for (out, pixel) in row.chunks_exact_mut(3).zip(src) {
            out.copy_from_slice(&[pixel[2], pixel[1], pixel[0]]);
        }
    }
    Some(bytes)
}

struct Entry {
    id: usize,
    pinned: bool,
    data: Prepared,
    thumbnail: Option<Arc<RenderImage>>,
}

#[derive(Default)]
struct History {
    entries: Vec<Entry>,
    next_id: usize,
    filter: RefCell<Option<Filter>>,
}

struct Filter {
    query: String,
    category: Category,
    order: Vec<usize>,
    indices: Arc<[usize]>,
}

impl History {
    // Entry contents are immutable; re-copy, deletion and trimming can change
    // the order without changing the number of entries.
    fn filtered(&self, category: Category, query: &str) -> Arc<[usize]> {
        let query = query.trim();
        let mut cached = self.filter.borrow_mut();
        if let Some(filter) = cached.as_ref()
            && filter.category == category
            && filter.query == query
            && filter
                .order
                .iter()
                .copied()
                .eq(self.entries.iter().map(|e| e.id))
        {
            return filter.indices.clone();
        }
        let lower = query.to_lowercase();
        let indices: Arc<[usize]> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| entry.data.matches(category, &lower).then_some(i))
            .collect();
        *cached = Some(Filter {
            category,
            query: query.to_owned(),
            order: self.entries.iter().map(|e| e.id).collect(),
            indices: indices.clone(),
        });
        indices
    }

    fn trim(&mut self, limit: usize) -> bool {
        let changed = self.entries.len() > limit;
        while self.entries.len() > limit {
            let oldest = self
                .entries
                .iter()
                .rposition(|entry| !entry.pinned)
                .unwrap_or(self.entries.len() - 1);
            self.entries.remove(oldest);
        }
        changed
    }

    fn load(path: &std::path::Path) -> Result<Self, Box<dyn std::error::Error>> {
        let mut history = Self::default();
        storage::load(path, |pinned, payload| {
            if let Some(prepared) = Prepared::prepare(payload, true)
                && history.insert(prepared, MAX_CLIPBOARD_ITEMS as usize, MAX_BYTES)
            {
                history.entries[0].pinned = pinned;
            }
        })?;
        Ok(history)
    }

    fn snapshot(&self) -> storage::Snapshot {
        self.entries
            .iter()
            .map(|entry| (entry.id, entry.pinned, entry.data.payload.clone()))
            .collect()
    }

    fn insert(&mut self, mut data: Prepared, max_items: usize, max_bytes: usize) -> bool {
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.data.same_content(&data))
        {
            let mut entry = self.entries.remove(index);
            entry.data.missing = data.missing;
            self.entries.insert(0, entry);
            return true;
        }

        let pinned = self.entries.iter().filter(|entry| entry.pinned);
        if pinned.clone().count() >= max_items
            || pinned.map(|entry| entry.data.bytes).sum::<usize>() + data.bytes > max_bytes
        {
            return false;
        }
        let mut bytes = self
            .entries
            .iter()
            .map(|entry| entry.data.bytes)
            .sum::<usize>()
            + data.bytes;
        while self.entries.len() >= max_items || bytes > max_bytes {
            let oldest = self
                .entries
                .iter()
                .rposition(|entry| !entry.pinned)
                .unwrap();
            bytes -= self.entries.remove(oldest).data.bytes;
        }
        let id = self.next_id;
        self.next_id += 1;
        let thumbnail = data.thumbnail.take().map(render_image);
        self.entries.insert(
            0,
            Entry {
                id,
                pinned: false,
                data,
                thumbnail,
            },
        );
        true
    }
}

pub(super) struct Clipboard {
    pub(super) watch: Option<Rc<Watch>>,
    capture_epoch: u64,
    paused: bool,
    history: History,
    options: ClipboardSettings,
    enabled: bool,
    load_task: Option<Task<()>>,
    loading: bool,
    store: Option<storage::Store>,
    storage_error: bool,
    category: Category,
    pub(super) search: Entity<TextInput>,
    scroll: UniformListScrollHandle,
    filters: super::filters::FilterRail,
    reveal: super::filters::Reveal,
    pub(super) wheel: crate::ui::scrollbar::Wheel,
    clear_until: Option<Instant>,
    status: Option<&'static str>,
    status_timer: Option<Task<()>>,
    pub(super) paste_task: Option<Task<()>>,
    pub(super) gesture: Option<(Point<Pixels>, usize)>,
    pub(super) dragging: Option<usize>,
    click: Option<usize>,
    preparing: Option<Task<()>>,
    attachments: Vec<tempfile::TempPath>,
    pub(super) dismissed: bool,
}

impl Clipboard {
    pub(super) fn gif_capture(&self) -> Option<(u64, bool)> {
        (self.enabled && !self.paused && !self.loading)
            .then_some((self.capture_epoch, self.options.persistent))
    }

    pub(super) fn record_gif(&mut self, epoch: u64, prepared: Prepared, cx: &mut Context<Notch>) {
        if self.gif_capture().map(|(current, _)| current) != Some(epoch) {
            return;
        }
        if self
            .history
            .insert(prepared, self.options.limit() as usize, MAX_BYTES)
        {
            self.save_history(cx);
        }
    }

    pub(super) fn copy_path_item(&self, path: PathBuf) -> bool {
        self.watch.as_ref().is_some_and(|watch| {
            watch
                .restore(&Payload::Files(vec![path]), native::sequence())
                .is_ok()
        })
    }

    pub(super) fn new(
        enabled: bool,
        options: ClipboardSettings,
        window: &mut Window,
        cx: &mut Context<Notch>,
    ) -> Self {
        let owner = cx.weak_entity();
        let search = cx.new(|cx| {
            TextInput::new("clipboard-search", "Find a clip", cx)
                .search_field()
                .in_notch(owner)
        });
        cx.subscribe(&search, |notch, _, _: &TextChanged, cx| {
            notch.clipboard.wheel.cancel();
            notch
                .clipboard
                .scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.), px(0.)));
            cx.notify();
        })
        .detach();
        let history_path = storage::Store::path();
        let watch = match Watch::register(window, enabled && !options.persistent) {
            Ok((watch, changes)) => {
                cx.spawn_in(window, async move |notch, cx| {
                    let executor = cx.background_executor().clone();
                    while changes.recv().await.is_ok() {
                        let Ok((epoch, persistent)) = notch.update(cx, |notch, _| {
                            (
                                notch.clipboard.capture_epoch,
                                notch.clipboard.options.persistent,
                            )
                        }) else {
                            return;
                        };
                        for attempt in 0..4 {
                            let Ok(read) = notch.update(cx, |notch, _| {
                                let clipboard = &notch.clipboard;
                                clipboard
                                    .watch
                                    .as_ref()
                                    .filter(|_| clipboard.capture_epoch == epoch)
                                    .map_or(Ok(None), |watch| watch.read())
                            }) else {
                                return;
                            };
                            match read {
                                Ok(Some(payload)) => {
                                    let prepared = executor
                                        .spawn(
                                            async move { Prepared::prepare(payload, persistent) },
                                        )
                                        .await;
                                    if let Some(prepared) = prepared {
                                        let _ = notch.update(cx, |notch, cx| {
                                            if notch.clipboard.capture_epoch == epoch {
                                                let clipboard = &mut notch.clipboard;
                                                if clipboard.history.insert(
                                                    prepared,
                                                    clipboard.options.limit() as usize,
                                                    MAX_BYTES,
                                                ) {
                                                    clipboard.save_history(cx);
                                                } else {
                                                    notch.clipboard_message(
                                                        "Clipboard history is full",
                                                        cx,
                                                    );
                                                }
                                                cx.notify();
                                            }
                                        });
                                    }
                                    break;
                                }
                                Ok(None) => break,
                                Err(_) if attempt < 3 => {
                                    executor.timer(Duration::from_millis(35)).await
                                }
                                Err(_) => break,
                            }
                        }
                    }
                })
                .detach();
                Some(watch)
            }
            Err(error) => {
                crate::diagnostic_error!("Failed to start clipboard history: {error}");
                None
            }
        };
        let mut clipboard = Self {
            watch,
            capture_epoch: 0,
            paused: false,
            history: History::default(),
            options,
            enabled,
            load_task: None,
            loading: false,
            store: None,
            storage_error: options.persistent && history_path.is_none(),
            category: Category::All,
            search,
            scroll: UniformListScrollHandle::new(),
            filters: Default::default(),
            reveal: Default::default(),
            wheel: Default::default(),
            clear_until: None,
            status: None,
            status_timer: None,
            paste_task: None,
            gesture: None,
            dragging: None,
            click: None,
            preparing: None,
            attachments: Vec::new(),
            dismissed: false,
        };
        if !options.persistent && history_path.is_some_and(|path| path.exists()) {
            clipboard.write_history(None, cx);
            if !enabled {
                clipboard.unload(cx);
            }
        }
        if enabled && options.persistent {
            clipboard.load_saved(cx);
        }
        clipboard
    }

    fn load_saved(&mut self, cx: &mut Context<Notch>) {
        if let Some(path) = storage::Store::path() {
            self.loading = true;
            self.load_task = Some(cx.spawn(async move |notch, cx| {
                let history = cx
                    .background_executor()
                    .spawn(async move { History::load(&path).map_err(|error| error.to_string()) })
                    .await;
                let _ = notch.update(cx, |notch, cx| {
                    let clipboard = &mut notch.clipboard;
                    if std::mem::take(&mut clipboard.loading) {
                        match history {
                            Ok(history) => {
                                clipboard.history = history;
                                if clipboard.history.trim(clipboard.options.limit() as usize) {
                                    clipboard.save_history(cx);
                                }
                            }
                            Err(error) => {
                                crate::diagnostic_error!(
                                    "Could not load clipboard history: {error}"
                                );
                                clipboard.storage_error = true;
                            }
                        }
                        clipboard.sync_capture(clipboard.enabled);
                        cx.notify();
                    }
                });
            }));
        } else {
            self.sync_capture(true);
        }
    }

    pub(super) fn sync_visibility(&mut self, enabled: bool, cx: &mut Context<Notch>) {
        if self.enabled == enabled {
            return;
        }
        self.enabled = enabled;
        if !enabled {
            self.sync_capture(false);
            self.load_task = None;
            self.loading = false;
            self.status_timer = None;
            self.status = None;
            self.paste_task = None;
            self.unload(cx);
        } else if self.options.persistent && self.history.entries.is_empty() {
            self.load_saved(cx);
        } else {
            self.sync_capture(true);
            self.restore_previews(cx);
        }
    }

    fn unload(&mut self, cx: &mut Context<Notch>) {
        if let Some(store) = self.store.take() {
            self.storage_error = !store.flush().recv_blocking().unwrap_or(false);
        }
        self.history.filter.get_mut().take();
        for entry in &mut self.history.entries {
            if let Some(image) = entry.thumbnail.take() {
                cx.drop_image(image, None);
            }
            entry.data.search = String::new();
        }
        // Only discard payloads when there is a durable copy.
        if self.options.persistent && !self.storage_error {
            self.history = History::default();
        }
    }

    fn restore_previews(&mut self, cx: &mut Context<Notch>) {
        let mut images = Vec::new();
        for entry in &mut self.history.entries {
            match entry.data.payload.as_ref() {
                Payload::Text(text) => {
                    if !text.is_ascii() {
                        entry.data.search = text.to_lowercase();
                    }
                }
                Payload::Files(paths) => {
                    entry.data.search = paths
                        .iter()
                        .map(|p| p.to_string_lossy().to_lowercase())
                        .collect::<Vec<_>>()
                        .join("\0")
                }
                Payload::Gif(_) => {
                    entry.data.search = entry.data.title.to_lowercase();
                    images.push((entry.id, entry.data.payload.clone()));
                }
                _ => images.push((entry.id, entry.data.payload.clone())),
            }
        }
        if images.is_empty() {
            return;
        }
        self.load_task = Some(cx.spawn(async move |notch, cx| {
            for (id, payload) in images {
                let preview = cx
                    .background_executor()
                    .spawn(async move {
                        let image = match payload.as_ref() {
                            Payload::Gif(data) => gif_poster(&storage::gif_bytes(data).ok()?)?,
                            Payload::Image(formats) => formats.iter().find_map(decode_image)?,
                            Payload::CachedPng(file) => {
                                image::load_from_memory(&storage::read_image(file).ok()?).ok()?
                            }
                            _ => return None,
                        };
                        Some(image.thumbnail(256, 96).into_rgba8())
                    })
                    .await;
                if let Some(image) = preview {
                    let _ = notch.update(cx, |notch, cx| {
                        if let Some(entry) = notch
                            .clipboard
                            .history
                            .entries
                            .iter_mut()
                            .find(|e| e.id == id)
                        {
                            entry.thumbnail = Some(render_image(image));
                            cx.notify();
                        }
                    });
                }
            }
        }));
    }

    pub(super) fn sync_options(&mut self, options: ClipboardSettings, cx: &mut Context<Notch>) {
        let changed_persistence = self.options.persistent != options.persistent;
        self.options = options;
        let trimmed = self.history.trim(options.limit() as usize);
        if changed_persistence && !options.persistent {
            self.loading = false;
            self.sync_capture(self.enabled);
            self.write_history(None, cx);
        } else if changed_persistence || trimmed {
            self.save_history(cx);
        }
        if !self.enabled && self.store.is_some() {
            self.unload(cx);
        }
    }

    fn save_history(&mut self, cx: &mut Context<Notch>) {
        if self.options.persistent
            && !self.loading
            && (self.enabled || !self.history.entries.is_empty())
        {
            self.write_history(Some(self.history.snapshot()), cx);
        }
    }

    fn write_history(&mut self, items: Option<storage::Snapshot>, cx: &mut Context<Notch>) {
        if self.store.is_none() {
            let Some((store, updates)) = storage::Store::path().and_then(|path| {
                storage::Store::start(path)
                    .inspect_err(|error| {
                        crate::diagnostic_error!("Could not start clipboard storage: {error}");
                    })
                    .ok()
            }) else {
                self.storage_error = true;
                return;
            };
            self.store = Some(store);
            cx.spawn(async move |notch, cx| {
                while let Ok(ok) = updates.recv().await {
                    if notch
                        .update(cx, |notch, cx| {
                            notch.clipboard.storage_error = !ok;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if let Some(store) = &self.store {
            store.write(items);
        }
    }

    pub(super) fn flush(&mut self) {
        self.attachments.clear();
        if let Some(store) = &self.store {
            let _ = store.flush().recv_blocking();
        }
    }

    pub(super) fn sync_capture(&mut self, visible: bool) {
        if let Some(watch) = &self.watch {
            if watch.set_enabled(visible && !self.loading && !self.paused) {
                self.capture_epoch += 1;
            }
        }
    }
}

impl Notch {
    pub(super) fn clipboard_opened(&mut self, cx: &mut Context<Self>) {
        if let Some(watch) = &self.clipboard.watch {
            watch.remember_foreground();
        }
        let paths: Vec<_> = self
            .clipboard
            .history
            .entries
            .iter()
            .filter_map(|entry| {
                if let Payload::Files(paths) = entry.data.payload.as_ref() {
                    Some((entry.id, paths.clone()))
                } else {
                    None
                }
            })
            .collect();
        if paths.is_empty() {
            return;
        }
        let check = cx.background_executor().spawn(async move {
            paths
                .into_iter()
                .map(|(id, paths)| (id, missing_paths(&paths)))
                .collect::<Vec<_>>()
        });
        cx.spawn(async move |notch, cx| {
            let counts = check.await;
            let _ = notch.update(cx, |notch, cx| {
                for (id, count) in counts {
                    if let Some(entry) = notch
                        .clipboard
                        .history
                        .entries
                        .iter_mut()
                        .find(|entry| entry.id == id)
                    {
                        entry.data.missing = count;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clipboard_message(&mut self, message: &'static str, cx: &mut Context<Self>) {
        self.clipboard.clear_until = None;
        self.clipboard.status = Some(message);
        self.clipboard.status_timer = Some(cx.spawn(async move |notch, cx| {
            cx.background_executor().timer(CLEAR_TIMEOUT).await;
            let _ = notch.update(cx, |notch, cx| {
                notch.clipboard.status = None;
                notch.clipboard.clear_until = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn clear_clipboard_history(&mut self, cx: &mut Context<Self>) {
        if self
            .clipboard
            .clear_until
            .take()
            .is_some_and(|until| Instant::now() < until)
        {
            self.clipboard.capture_epoch += 1;
            if let Some(watch) = &self.clipboard.watch {
                watch.discard_pending();
            }
            self.clipboard.wheel.cancel();
            self.clipboard.history.entries.retain(|entry| entry.pinned);
            self.clipboard.save_history(cx);
            self.clipboard
                .scroll
                .0
                .borrow()
                .base_handle
                .set_offset(point(px(0.), px(0.)));
            self.clipboard_message("Unpinned items cleared", cx);
        } else {
            self.clipboard_message("Click the trash icon again to remove unpinned items", cx);
            self.clipboard.clear_until = Some(Instant::now() + CLEAR_TIMEOUT);
        }
    }

    fn restore_clipboard(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Expanded(Some(Page::Clipboard)) || self.clipboard.paste_task.is_some()
        {
            return;
        }
        let Some(entry) = self
            .clipboard
            .history
            .entries
            .iter()
            .find(|entry| entry.id == id)
        else {
            return;
        };
        let Some(watch) = self.clipboard.watch.clone() else {
            return self.clipboard_message("Clipboard unavailable", cx);
        };
        let payload = entry.data.payload.clone();
        let image = entry.data.category == Category::Images;
        let target = watch.paste_destination();
        let whatsapp = matches!(payload.as_ref(), Payload::Gif(_))
            && target.is_some_and(native::PasteDestination::is_whatsapp);
        let sequence = native::sequence();
        self.keyboard_activation = None;
        window.blur(cx);
        self.clipboard.paste_task = Some(cx.spawn(async move |notch, cx| {
            enum Restored {
                Payload(Arc<Payload>),
                Gif(native::GifTransfer),
            }
            // Start restoring focus immediately, in parallel with any decoding.
            let prepared = if image {
                let payload = payload.clone();
                Some(cx.background_executor().spawn(async move {
                    match payload.as_ref() {
                        Payload::Gif(data) => {
                            let bytes = storage::gif_bytes(data).ok()?;
                            native::GifTransfer::for_destination(&bytes, whatsapp)
                                .ok()
                                .map(Restored::Gif)
                        }
                        _ => paste_image(&payload).map(|p| Restored::Payload(Arc::new(p))),
                    }
                }))
            } else {
                None
            };
            let destination = watch.prepare_paste(target, cx.background_executor()).await;
            let item = match prepared {
                Some(task) => task.await,
                None => Some(Restored::Payload(payload)),
            };
            let _ = notch.update(cx, |n, cx| {
                n.clipboard.paste_task.take();
                if n.mode != Mode::Expanded(Some(Page::Clipboard))
                    || n.calendar.is_some()
                    || !n.clipboard.history.entries.iter().any(|e| e.id == id)
                {
                    return;
                }
                if native::sequence() != sequence {
                    return n.clipboard_message("Clipboard changed. Select the item again.", cx);
                }
                let restored = match item {
                    Some(Restored::Payload(data)) => watch.restore(&data, sequence),
                    Some(Restored::Gif(transfer)) => watch.copy_gif(transfer, sequence),
                    None if whatsapp => return n.clipboard_message("Couldn’t encode video for WhatsApp", cx),
                    None => return n.clipboard_message("Couldn’t load image", cx),
                };
                let Ok(restored) = restored else {
                    return n.clipboard_message("Couldn’t restore the clipboard item", cx);
                };
                match destination.and_then(|dest| dest.paste(&watch, restored)) {
                    Ok(()) => {
                        n.clipboard.dismissed = true;
                        n.hovered = false;
                        n.set_mode(n.hover_mode(), cx);
                    }
                    Err(message) => n.clipboard_message(message, cx),
                }
            });
        }));
    }

    pub(super) fn clipboard_panel(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let theme = self.palette;
        let clipboard = &self.clipboard;
        let body_width = (width - 2.0 * PAGE_ARROW_WIDTH).max(1.0);
        let entries = clipboard
            .history
            .filtered(clipboard.category, clipboard.search.read(cx).value());
        let list = if entries.is_empty() {
            super::filters::empty(
                theme,
                "clipboard.svg",
                if clipboard.loading {
                    "Loading clipboard history…"
                } else if clipboard.watch.is_none() {
                    "Clipboard history unavailable"
                } else if clipboard.history.entries.is_empty() && clipboard.paused {
                    "Clipboard capture paused"
                } else if clipboard.history.entries.is_empty() {
                    "Copied items will appear here"
                } else {
                    "No matching items"
                },
            )
        } else {
            let width =
                (body_width - crate::ui::scrollbar::GUTTER - GRID_GAP * (GRID_COLUMNS - 1) as f32)
                    / GRID_COLUMNS as f32;
            let notch = cx.entity();
            let rows = uniform_list(
                "clipboard-list",
                entries.len().div_ceil(GRID_COLUMNS),
                move |range, window, cx| {
                    let view = notch.read(cx);
                    let history = &view.clipboard.history;
                    range
                        .map(|row| {
                            let tiles = entries.iter().skip(row * GRID_COLUMNS).take(GRID_COLUMNS);
                            div()
                                .w_full()
                                .h(px(CARD_HEIGHT + GRID_GAP))
                                .flex()
                                .gap(px(GRID_GAP))
                                .children(tiles.map(|&i| {
                                    view.clipboard_row(&history.entries[i], width, &notch, window)
                                }))
                        })
                        .collect()
                },
            );
            let handle = clipboard.scroll.0.borrow().base_handle.clone();
            clipboard.wheel.advance(&handle, window, cx);
            clipboard.wheel.wrap(
                crate::ui::scrollbar::with_scrollbar(
                    theme,
                    "clipboard-bar",
                    rows,
                    &clipboard.scroll,
                ),
                handle,
            )
        };
        let widths = [32., 39., 43., 53., 39.];
        let index = Category::OPTIONS
            .iter()
            .position(|(c, _)| *c == clipboard.category)
            .unwrap();
        let filters = clipboard
            .filters
            .render(theme, widths, index, window, cx)
            .children(Category::OPTIONS.into_iter().zip(widths).map(
                |((category, label), width)| {
                    super::filters::segment(theme, label, width, clipboard.category == category)
                        .on_press(cx.listener(move |notch, _, _, cx| {
                            notch.clipboard.wheel.cancel();
                            if notch.clipboard.category != category {
                                notch.clipboard.reveal.start();
                            }
                            notch.clipboard.category = category;
                            notch
                                .clipboard
                                .scroll
                                .0
                                .borrow()
                                .base_handle
                                .set_offset(point(px(0.), px(0.)));
                            cx.notify();
                        }))
                },
            ));
        let can_clear = clipboard.history.entries.iter().any(|entry| !entry.pinned);
        let clear_armed = clipboard
            .clear_until
            .is_some_and(|until| Instant::now() < until);
        div()
            .id("clipboard-panel")
            .w(px(body_width))
            .h(px(height))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(5.))
            .pb(px(3.))
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(7.))
                    .child(div().flex_1().min_w_0().child(clipboard.search.clone()))
                    .child(filters)
                    .child(
                        div()
                            .flex()
                            .gap(px(3.))
                            .child(
                                button(
                                    theme,
                                    if clipboard.paused {
                                        "play.svg"
                                    } else {
                                        "pause.svg"
                                    },
                                    if clipboard.paused {
                                        "Resume capture"
                                    } else {
                                        "Pause capture"
                                    },
                                    false,
                                    clipboard.paused,
                                )
                                .on_press(cx.listener(
                                    |notch, _, _, cx| {
                                        notch.clipboard.paused = !notch.clipboard.paused;
                                        notch.clipboard.sync_capture(
                                            notch.appearance.read(cx).page_visible(Page::Clipboard),
                                        );
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                button(
                                    theme,
                                    "trash.svg",
                                    "Clear unpinned clips",
                                    false,
                                    clear_armed,
                                )
                                .when(!can_clear, |b| b.opacity(0.36).cursor_default())
                                .when(can_clear, |b| {
                                    b.on_press(cx.listener(|notch, _, _, cx| {
                                        notch.clear_clipboard_history(cx);
                                    }))
                                }),
                            ),
                    ),
            )
            .when_some(
                clipboard.status.or(clipboard
                    .storage_error
                    .then_some("Couldn't update clipboard history on disk")),
                |panel, status| {
                    panel.child(
                        div()
                            .flex_none()
                            .text_size(px(11.))
                            .text_color(rgb(theme.warning()))
                            .child(status),
                    )
                },
            )
            .child(clipboard.reveal.apply(list, window, cx))
    }

    fn clipboard_row(
        &self,
        entry: &Entry,
        body_width: f32,
        entity: &Entity<Self>,
        window: &Window,
    ) -> Stateful<Div> {
        let theme = self.palette;
        let id = entry.id;
        let kind = entry.data.category.kind();
        let text_card = entry.data.category == Category::Text;
        let symbol = match entry.data.category {
            Category::Links => "open-external.svg",
            Category::Files => "search-folder.svg",
            Category::Images => "search-image.svg",
            _ => "search-document.svg",
        };
        let tint = crate::icons::color(symbol, theme.light());
        let title = entry.data.title.clone();
        let missing = entry.data.missing;
        div()
            .id(("clipboard-row", id))
            .when(self.clipboard.dragging == Some(id), |row| row.opacity(0.62))
            .relative()
            .w(px(body_width))
            .h(px(CARD_HEIGHT))
            .flex_none()
            .flex()
            .items_start()
            .gap(px(3.))
            .rounded(px(12.))
            .bg(rgb(theme.card))
            .text_color(rgb(theme.ink()))
            .border_1()
            .border_color(rgba(theme.overlay(0x16)))
            .when(entry.pinned, |d| {
                d.border_color(rgba(theme.accent() << 8 | 0x99))
            })
            .overflow_hidden()
            .hover(|row| row.bg(rgb(theme.hover)).border_color(rgb(theme.accent())))
            .child(
                div()
                    .id(("paste-clipboard", id))
                    .flex_1()
                    .min_w_0()
                    .relative()
                    .when(entry.thumbnail.is_none(), |d| d.px(px(9.)).pt(px(5.)))
                    .h_full()
                    .group("clipboard-content")
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        window.listener_for(entity, move |notch, event: &MouseDownEvent, _, _| {
                            if notch.clipboard.dragging.is_none() {
                                notch.clipboard.click = None;
                                notch.clipboard.gesture = Some((event.position, id));
                            }
                        }),
                    )
                    .on_press(
                        window.listener_for(entity, move |notch, event, window, cx| {
                            if matches!(event, ClickEvent::Keyboard(_))
                                || notch.clipboard.click.take() == Some(id)
                            {
                                notch.restore_clipboard(id, window, cx)
                            }
                        }),
                    )
                    .when(entry.thumbnail.is_none(), |d| {
                        d.child(
                            div()
                                .h(px(21.))
                                .flex()
                                .items_center()
                                .gap(px(5.))
                                .pr(px(40.))
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(tint))
                                .child(theme.icon(symbol, 13.).flex_none())
                                .child(div().flex_1().min_w_0().child(drag_caption(kind))),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::NORMAL)
                                .when(text_card, |text| {
                                    text.whitespace_normal().line_height(px(14.)).line_clamp(3)
                                })
                                .when(!text_card, |text| text.truncate())
                                .child(title.clone()),
                        )
                    })
                    .when_some(entry.thumbnail.clone(), |row, thumbnail| {
                        row.h(px(CARD_HEIGHT - 2.))
                            .child(
                                img(self.list_images.visible(Page::Clipboard, thumbnail))
                                    .size_full()
                                    .object_fit(ObjectFit::Cover),
                            )
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .w_full()
                                    .h(px(29.))
                                    .bg(gpui::rgba((theme.card << 8) | 0xee))
                                    .flex()
                                    .items_center()
                                    .pl(px(5.))
                                    .pr(px(52.))
                                    .text_size(px(10.))
                                    .child(drag_caption(title)),
                            )
                    })
                    .when(missing != 0, |row| {
                        row.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(theme.warning()))
                                .child(format!("{missing} unavailable")),
                        )
                    }),
            )
            .child(
                div()
                    .absolute()
                    .occlude()
                    .right(px(4.))
                    .top(px(4.))
                    .flex()
                    .gap(px(1.))
                    .child(
                        button(
                            theme,
                            "menu-pin.svg",
                            if entry.pinned { "Unpin" } else { "Pin" },
                            true,
                            entry.pinned,
                        )
                        .on_press(window.listener_for(
                            entity,
                            move |notch, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(entry) = notch
                                    .clipboard
                                    .history
                                    .entries
                                    .iter_mut()
                                    .find(|entry| entry.id == id)
                                {
                                    entry.pinned = !entry.pinned;
                                    notch.clipboard.save_history(cx);
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .child(button(theme, "x.svg", "Remove clip", true, false).on_press(
                        window.listener_for(entity, move |notch, _, _, cx| {
                            cx.stop_propagation();
                            notch
                                .clipboard
                                .history
                                .entries
                                .retain(|entry| entry.id != id);
                            notch.clipboard.save_history(cx);
                            cx.notify();
                        }),
                    )),
            )
    }
}

// Swap the label in place so hovering never shifts the preview or its controls.
fn drag_caption(label: impl Into<SharedString>) -> Div {
    div()
        .relative()
        .min_w_0()
        .w_full()
        .child(
            div()
                .truncate()
                .group_hover("clipboard-content", |s| s.opacity(0.))
                .child(label.into()),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .w_full()
                .truncate()
                .opacity(0.)
                .group_hover("clipboard-content", |s| s.opacity(1.))
                .child("Click to paste · Drag to copy"),
        )
}

fn file_title(paths: &[PathBuf]) -> String {
    let names = paths
        .iter()
        .take(3)
        .map(|path| {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
        })
        .collect::<Vec<_>>()
        .join(", ");
    if paths.len() == 1 {
        names
    } else {
        format!("{} items · {names}", paths.len())
    }
}

fn button(
    theme: crate::ui::palette::Palette,
    icon: &'static str,
    label: &'static str,
    small: bool,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(label)
        .tooltip(crate::ui::settings::tip(label))
        .flex_none()
        .size(px(if small { 21. } else { 30. }))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .rounded(px(if small { 7. } else { 10. }))
        .when(!small, |d| d.bg(rgb(theme.card)))
        .when(active, |d| d.bg(rgb(theme.selected)))
        .hover(|d| d.bg(rgb(theme.hover)))
        .child(theme.icon(icon, if small { 13. } else { 15. }))
}

#[cfg(test)]
mod tests {
    use super::{Category, History, ImageKind, PathBuf, Payload, Prepared, RgbaImage};
    use super::{decode_image, dib_v5, native, text_category};
    use image::{DynamicImage, ImageFormat, RgbImage};
    use std::io::Cursor;

    #[test]
    fn animated_gifs_survive_history_reload_without_merging_matching_posters() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite3");
        let db = rusqlite::Connection::open(&path).unwrap();
        db.execute_batch("CREATE TABLE history(id INTEGER PRIMARY KEY,position INTEGER,pinned INTEGER);
            CREATE TABLE items(id INTEGER PRIMARY KEY,text_value TEXT,paths TEXT,png BLOB,dib_v5 BLOB,dib BLOB);
            INSERT INTO history VALUES(1,0,0); INSERT INTO items VALUES(1,'existing',NULL,NULL,NULL,NULL);").unwrap();
        drop(db);
        let mut history = History::load(&path).unwrap();
        let (store, _) = super::storage::Store::start(path.clone()).unwrap();
        let animation = |last| {
            let mut bytes = Vec::new();
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for red in [12, last] {
                encoder
                    .encode_frame(image::Frame::new(RgbaImage::from_pixel(
                        4,
                        4,
                        image::Rgba([red, 0, 0, 255]),
                    )))
                    .unwrap();
            }
            drop(encoder);
            bytes
        };
        for last in [40, 80, 40] {
            let data = Prepared::gif(animation(last), true).unwrap();
            assert!(matches!(
                data.payload.as_ref(),
                Payload::Gif(native::GifData::Cached(_))
            ));
            assert!(data.matches(Category::Images, "gif"));
            assert!(data.thumbnail.is_some());
            assert!(history.insert(data, 5, super::MAX_BYTES));
        }
        store.write(Some(history.snapshot()));
        assert!(store.flush().recv_blocking().unwrap());
        let mut restored = History::load(&path).unwrap();
        assert_eq!(restored.entries.len(), 3);
        for (entry, last) in restored.entries.iter().zip([40, 80]) {
            let Payload::Gif(data) = entry.data.payload.as_ref() else {
                panic!()
            };
            assert!(matches!(data, native::GifData::Cached(_)));
            let bytes = super::storage::gif_bytes(data).unwrap();
            assert_eq!(bytes.as_ref(), animation(last));
            assert!(native::GifTransfer::prepare(&bytes).is_ok());
        }
        restored.entries.drain(0..2);
        store.write(Some(restored.snapshot()));
        assert!(store.flush().recv_blocking().unwrap());
        let db = rusqlite::Connection::open(&path).unwrap();
        assert_eq!(
            db.query_row("SELECT count(*) FROM gif_data", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            0
        );
        assert_eq!(
            History::load(&path).unwrap().entries[0].data.title.as_ref(),
            "existing"
        );
    }

    #[test]
    fn nonpersistent_gif_stays_in_memory_and_needs_no_copy_for_reading() {
        let mut bytes = Vec::new();
        DynamicImage::new_rgba8(2, 2)
            .write_to(&mut Cursor::new(&mut bytes), ImageFormat::Gif)
            .unwrap();
        let prepared = Prepared::gif(bytes.clone(), false).unwrap();
        let Payload::Gif(data) = prepared.payload.as_ref() else {
            panic!()
        };
        let original = super::storage::gif_bytes(data).unwrap();
        assert!(matches!(original, std::borrow::Cow::Borrowed(_)));
        assert_eq!(original.as_ref(), bytes);
    }

    #[test]
    fn persisted_history_restores_items_pins_and_order_then_can_be_removed() {
        use super::storage::Store;

        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard.sqlite3");
        let (store, _) = Store::start(path.clone()).unwrap();
        let mut history = History::default();
        let image = RgbaImage::from_pixel(2, 2, image::Rgba([12, 64, 128, 255]));
        let files = vec![PathBuf::from(r"C:\Demo\Report.txt")];
        for payload in [
            Payload::Image(vec![native::ImageFormat {
                kind: ImageKind::DibV5,
                bytes: dib_v5(&image),
            }]),
            Payload::Files(files.clone()),
            Payload::Text("https://example.com".into()),
        ] {
            assert!(history.insert(Prepared::new(payload).unwrap(), 5, super::MAX_BYTES));
        }
        store.write(Some(history.snapshot()));
        store.flush().recv_blocking().unwrap();

        history.entries[0].pinned = true;
        history.entries.swap(0, 1);
        store.write(Some(history.snapshot()));
        store.flush().recv_blocking().unwrap();

        let restored = History::load(&path).unwrap();
        assert_eq!(restored.entries.len(), 3);
        assert!(
            matches!(restored.entries[0].data.payload.as_ref(), Payload::Files(paths) if *paths == files)
        );
        let cached = restored.entries[2].data.payload.as_ref();
        assert!(matches!(cached, Payload::CachedPng(_)));
        let Payload::Image(formats) = super::paste_image(cached).unwrap() else {
            panic!("missing formats")
        };
        assert_eq!(formats.len(), 3);
        assert_eq!(decode_image(&formats[1]).unwrap().into_rgba8(), image);
        assert_eq!(restored.entries[1].data.category, Category::Links);
        assert!(restored.entries[1].pinned);
        assert!(
            restored.entries[2]
                .data
                .same_content(&history.entries[2].data)
        );

        assert!(history.trim(1));
        store.write(Some(history.snapshot()));
        store.flush().recv_blocking().unwrap();
        let restored = History::load(&path).unwrap();
        assert_eq!(restored.entries.len(), 1);
        assert!(restored.entries[0].pinned);

        store.write(None);
        store.flush().recv_blocking().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn filters_links_and_searches_text_and_file_paths() {
        let link = Prepared::new(Payload::Text(" HTTPS://example.com/a ".into())).unwrap();
        let sentence = Prepared::new(Payload::Text("Visit https://example.com".into())).unwrap();
        let files =
            Prepared::new(Payload::Files(vec![PathBuf::from("C:\\Demo\\Report.txt")])).unwrap();
        assert!(link.matches(Category::Links, "example"));
        assert!(!sentence.matches(Category::Links, "example"));
        assert!(sentence.matches(Category::Text, "visit"));
        assert!(files.matches(Category::Files, "report"));
        assert_eq!(text_category("https://"), Category::Text);
    }

    #[test]
    fn ascii_text_uses_the_payload_and_finds_matches_across_windows() {
        let clip = Prepared::new(Payload::Text(format!("{}FoObAr", "a".repeat(8190)))).unwrap();
        assert_eq!(clip.search.capacity(), 0);
        assert!(clip.matches(Category::All, "foobar"));
        assert!(clip.matches(Category::Text, &"a".repeat(5000)));
        assert!(!clip.matches(Category::Text, "barf"));
        assert!(!clip.matches(Category::Text, "ß"));
        let unicode = Prepared::new(Payload::Text("ÉCOLE".into())).unwrap();
        assert!(unicode.matches(Category::Text, "école"));
    }

    #[test]
    fn filters_reuse_matches_until_history_changes() {
        let mut history = History::default();
        let text = |value: &str| Prepared::new(Payload::Text(value.into())).unwrap();
        history.insert(text("first"), 3, super::MAX_BYTES);
        history.insert(text("second"), 3, super::MAX_BYTES);
        let rows = history.filtered(Category::All, "FIRST");
        assert_eq!(&*rows, &[1]);
        assert!(std::sync::Arc::ptr_eq(
            &rows,
            &history.filtered(Category::All, " FIRST ")
        ));
        history.insert(text("first"), 3, super::MAX_BYTES);
        assert_eq!(&*history.filtered(Category::All, "FIRST"), &[0]);
        assert!(history.filtered(Category::Links, "FIRST").is_empty());
    }

    #[test]
    fn deduplicates_preserves_pins_and_evicts_oldest_unpinned() {
        let mut history = History::default();
        let text = |value: &str| Prepared::new(Payload::Text(value.into())).unwrap();
        assert!(history.insert(text("aaaa"), 3, 24));
        history.entries[0].pinned = true;
        assert!(history.insert(text("bbbb"), 3, 24));
        assert!(history.insert(text("aaaa"), 3, 24));
        assert_eq!(history.entries.len(), 2);
        assert_eq!(history.entries[0].id, 0);
        assert!(history.entries[0].pinned);
        assert!(history.insert(text("cccccccc"), 3, 24));
        assert_eq!(
            history
                .entries
                .iter()
                .map(|entry| entry.id)
                .collect::<Vec<_>>(),
            [2, 0]
        );
        assert!(!history.insert(text("ddddddddd"), 3, 24));
        assert!(!history.insert(text("e"), 1, 24));
        assert_eq!(history.entries.len(), 2);
    }

    #[test]
    fn bitmap_round_trips_color_alpha_and_row_order() {
        let image = RgbaImage::from_raw(1, 2, vec![2, 4, 8, 16, 32, 64, 128, 255]).unwrap();
        let format = native::ImageFormat {
            kind: ImageKind::DibV5,
            bytes: dib_v5(&image),
        };
        assert_eq!(decode_image(&format).unwrap().into_rgba8(), image);
        let classic = native::ImageFormat {
            kind: ImageKind::Dib,
            bytes: super::classic_dib(&image).unwrap(),
        };
        assert_eq!(
            decode_image(&classic).unwrap().into_rgb8(),
            DynamicImage::ImageRgba8(image).into_rgb8()
        );
    }

    #[test]
    fn prepares_a_png_only_clipboard_with_a_windows_bitmap_fallback() {
        let image = RgbaImage::from_pixel(3, 2, image::Rgba([12, 64, 128, 255]));
        let mut png = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(image.clone())
            .write_to(&mut png, ImageFormat::Png)
            .unwrap();
        let prepared = Prepared::new(Payload::Image(vec![native::ImageFormat {
            kind: ImageKind::Png,
            bytes: png.into_inner(),
        }]))
        .unwrap();
        assert!(prepared.matches(Category::Images, ""));
        assert_eq!(prepared.image_dimensions, Some((3, 2)));
        let Payload::Image(stored) = prepared.payload.as_ref() else {
            panic!("expected PNG")
        };
        assert_eq!(stored.len(), 1);
        let Payload::Image(formats) = super::paste_image(&prepared.payload).unwrap() else {
            panic!("expected image formats");
        };
        assert_eq!(formats.len(), 3);
        assert!(formats[1].kind == ImageKind::DibV5);
        assert_eq!(decode_image(&formats[1]).unwrap().into_rgba8(), image);
        assert!(formats[2].kind == ImageKind::Dib);
    }

    #[test]
    fn reads_a_classic_clipboard_dib() {
        let image = RgbImage::from_pixel(3, 2, image::Rgb([12, 64, 128]));
        let mut bmp = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(image.clone())
            .write_to(&mut bmp, ImageFormat::Bmp)
            .unwrap();
        let format = native::ImageFormat {
            kind: ImageKind::Dib,
            bytes: bmp.into_inner().split_off(14),
        };
        assert_eq!(decode_image(&format).unwrap().into_rgb8(), image);
    }
}
