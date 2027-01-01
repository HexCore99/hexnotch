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

use super::{Mode, Notch, Page};
use crate::appearance::{ClipboardSettings, MAX_CLIPBOARD_ITEMS};
use crate::ui::{
    notifications::render_image,
    settings::text_input::{TextChanged, TextInput},
};
use crate::windows::clipboard::{self as native, GifData, ImageKind, Payload, Watch};

const MAX_BYTES: usize = 128 * 1024 * 1024;
const CLEAR_TIMEOUT: Duration = Duration::from_secs(3);
const CLIP_ROW_HEIGHT: f32 = 86.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ClipFocus {
    Search,
    #[default]
    List,
    Toolbar(usize),
    Help,
    Pin,
    Delete,
}

impl ClipFocus {
    fn tab(self, reverse: bool) -> Self {
        match self {
            Self::Pin => Self::Delete,
            Self::Delete => Self::Pin,
            Self::Toolbar(0) if reverse => Self::Search,
            Self::Toolbar(6) if !reverse => Self::Help,
            Self::Help => {
                if reverse {
                    Self::Toolbar(6)
                } else {
                    Self::Search
                }
            }
            Self::Toolbar(index) => Self::Toolbar(if reverse { index - 1 } else { index + 1 }),
            _ => {
                if reverse {
                    Self::Help
                } else {
                    Self::Toolbar(0)
                }
            }
        }
    }
}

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
    link: Option<url::Url>,
    masked_code: bool,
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
            link: None,
            masked_code: false,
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
                prepared.link = clip_link(text);
                if prepared.link.is_some() {
                    prepared.category = Category::Links;
                }
                prepared.bytes = text.capacity();
            }
            Payload::Files(paths) => {
                prepared.category = Category::Files;
                prepared.bytes = paths.iter().map(|path| path.capacity()).sum::<usize>()
                    + paths.capacity() * std::mem::size_of::<PathBuf>();
                prepared.missing = missing_paths(paths);
            }
            Payload::Gif(GifData::Memory(bytes)) => {
                let image = gif_poster(bytes)?;
                prepared.category = Category::Images;
                prepared.image_dimensions = Some((image.width(), image.height()));
                // Animations with the same first frame may differ later.
                prepared.image_hash = Some(Sha256::digest(bytes.as_slice()).into());
                let thumbnail = image.thumbnail(360, 220).into_rgba8();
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
                    .thumbnail(360, 220)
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
            Payload::Text(text) => {
                if let Some(host) = prepared.link.as_ref().and_then(url::Url::host_str) {
                    host.into()
                } else if let Some(masked) = masked_clip_code(text.trim()) {
                    prepared.masked_code = true;
                    masked
                } else {
                    text.trim()
                        .chars()
                        .take(240)
                        .map(|ch| if ch.is_control() { ' ' } else { ch })
                        .collect()
                }
            }
            Payload::Files(paths) => file_title(paths),
            Payload::Gif(_) => "GIF".into(),
            Payload::Image(_) | Payload::CachedPng(_) => "Screenshot".into(),
        };
        let title = if title.is_empty() {
            "Whitespace".into()
        } else {
            title
        };
        prepared.search = search_index(&payload, prepared.image_dimensions);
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

    fn subtitle(&self) -> SharedString {
        if self.masked_code {
            "Code, hidden".into()
        } else if let Some((width, height)) = self.image_dimensions {
            let kind = if matches!(self.payload.as_ref(), Payload::Gif(_)) {
                "GIF"
            } else {
                "Image"
            };
            format!("{kind}, {width} × {height}").into()
        } else if self.missing > 0 {
            format!("{} unavailable", self.missing).into()
        } else {
            self.category.kind().into()
        }
    }

    fn symbol(&self) -> &'static str {
        match self.category {
            Category::Links => "open-external.svg",
            Category::Files => "search-folder.svg",
            Category::Images => "search-image.svg",
            _ => "search-document.svg",
        }
    }
}

fn search_index(payload: &Payload, dimensions: Option<(u32, u32)>) -> String {
    match payload {
        Payload::Text(text) if !text.is_ascii() => text.to_lowercase(),
        Payload::Files(paths) => paths
            .iter()
            .map(|path| path.to_string_lossy().to_lowercase())
            .collect::<Vec<_>>()
            .join("\0"),
        Payload::Gif(_) => dimensions.map_or_else(|| "gif".into(), |(w, h)| format!("gif {w}×{h}")),
        _ => String::new(),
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

fn clip_link(text: &str) -> Option<url::Url> {
    let text = text.trim();
    if text.contains(char::is_whitespace) || !text.contains("://") {
        return None;
    }
    let url = url::Url::parse(text).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.has_host()).then_some(url)
}

fn masked_clip_code(text: &str) -> Option<String> {
    if text.len() > 64
        || !text.bytes().any(|byte| byte.is_ascii_digit())
        || !text.bytes().any(|byte| byte.is_ascii_uppercase())
    {
        return None;
    }
    let mut groups = text.split('-');
    let prefix = groups.next()?;
    if !(3..=6).contains(&prefix.len()) || !key_group(prefix) {
        return None;
    }
    let mut masked = prefix.to_owned();
    let mut count = 0;
    for group in groups {
        if !(3..=6).contains(&group.len()) || !key_group(group) {
            return None;
        }
        masked.push_str("-••••");
        count += 1;
    }
    (count >= 2).then_some(masked)
}

fn key_group(group: &str) -> bool {
    group
        .bytes()
        .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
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
    order: Vec<(usize, bool)>,
    indices: Arc<[usize]>,
}

impl History {
    // Re-copy, deletion, trimming and pinning can change the displayed order
    // without changing the number of entries.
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
                .eq(self.entries.iter().map(|e| (e.id, e.pinned)))
        {
            return filter.indices.clone();
        }
        let lower = query.to_lowercase();
        let mut indices: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| entry.data.matches(category, &lower).then_some(i))
            .collect();
        indices.sort_by_key(|&i| !self.entries[i].pinned);
        let indices: Arc<[usize]> = indices.into();
        *cached = Some(Filter {
            category,
            query: query.to_owned(),
            order: self.entries.iter().map(|e| (e.id, e.pinned)).collect(),
            indices: indices.clone(),
        });
        indices
    }

    fn trim(&mut self, limit: usize) -> bool {
        // A lower limit can leave more pins than slots. Keep them all and let
        // insert reject new clips until space is available again.
        let before = self.entries.len();
        while self.entries.len() > limit
            && let Some(oldest) = self.entries.iter().rposition(|entry| !entry.pinned)
        {
            self.entries.remove(oldest);
        }
        self.entries.len() != before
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
    unload_task: Option<Task<()>>,
    storage_watch: Option<Task<()>>,
    loading: bool,
    store: Option<storage::Store>,
    storage_error: bool,
    category: Category,
    selected: Option<usize>,
    focus: FocusHandle,
    keyboard: ClipFocus,
    show_tips: bool,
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
                        let Ok(request) = notch.update(cx, |notch, _| {
                            let clipboard = &notch.clipboard;
                            clipboard
                                .watch
                                .as_ref()
                                .filter(|watch| watch.take_pending())?;
                            Some((clipboard.capture_epoch, clipboard.options.persistent))
                        }) else {
                            break;
                        };
                        let Some((epoch, persistent)) = request else {
                            continue;
                        };
                        let worker = executor.clone();
                        let prepared = executor
                            .spawn(async move {
                                for attempt in 0..4 {
                                    match native::read_history() {
                                        Ok(payload) => {
                                            return payload.and_then(|data| {
                                                Prepared::prepare(data, persistent)
                                            });
                                        }
                                        Err(_) if attempt < 3 => {
                                            worker.timer(Duration::from_millis(35)).await;
                                        }
                                        Err(_) => break,
                                    }
                                }
                                None
                            })
                            .await;
                        if let Some(prepared) = prepared {
                            let _ = notch.update(cx, |notch, cx| {
                                let clipboard = &mut notch.clipboard;
                                if clipboard.capture_epoch != epoch {
                                    return;
                                }
                                if clipboard.history.insert(
                                    prepared,
                                    clipboard.options.limit() as usize,
                                    MAX_BYTES,
                                ) {
                                    clipboard.save_history(cx);
                                } else {
                                    notch.clipboard_message("Clipboard history is full", cx);
                                }
                                cx.notify();
                            });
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
            unload_task: None,
            storage_watch: None,
            loading: false,
            store: None,
            storage_error: options.persistent && history_path.is_none(),
            category: Category::All,
            selected: None,
            focus: cx.focus_handle(),
            keyboard: ClipFocus::List,
            show_tips: false,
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
            let flushed = self.store.as_ref().map(storage::Store::flush);
            self.load_task = Some(cx.spawn(async move |notch, cx| {
                let history = if let Some(flushed) = flushed
                    && !flushed.recv().await.unwrap_or(false)
                {
                    Err("Pending clipboard history could not be saved".into())
                } else {
                    cx.background_executor()
                        .spawn(
                            async move { History::load(&path).map_err(|error| error.to_string()) },
                        )
                        .await
                };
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
        self.unload_task = None;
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
        self.history.filter.get_mut().take();
        for entry in &mut self.history.entries {
            if let Some(image) = entry.thumbnail.take() {
                cx.drop_image(image, None);
            }
            entry.data.search = String::new();
        }
        // Keep this writer and the in-memory payloads until the save finishes.
        // Re-enabling the page cancels the unload and reuses the same writer.
        if let Some(store) = &self.store {
            let flushed = store.flush();
            self.unload_task = Some(cx.spawn(async move |notch, cx| {
                let saved = flushed.recv().await.unwrap_or(false);
                let _ = notch.update(cx, |notch, cx| {
                    let clipboard = &mut notch.clipboard;
                    clipboard.store = None;
                    clipboard.storage_watch = None;
                    clipboard.unload_task = None;
                    if saved && clipboard.options.persistent {
                        clipboard.history = History::default();
                    }
                    clipboard.set_storage_error(!saved, cx);
                });
            }));
        } else if self.options.persistent && !self.storage_error {
            self.history = History::default();
        }
    }

    fn restore_previews(&mut self, cx: &mut Context<Notch>) {
        let mut images = Vec::new();
        for entry in &mut self.history.entries {
            entry.data.search = search_index(&entry.data.payload, entry.data.image_dimensions);
            if entry.thumbnail.is_none() && entry.data.category == Category::Images {
                images.push((entry.id, entry.data.payload.clone()));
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
                        Some(image.thumbnail(360, 220).into_rgba8())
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
                self.set_storage_error(true, cx);
                return;
            };
            self.store = Some(store);
            self.storage_watch = Some(cx.spawn(async move |notch, cx| {
                while let Ok(ok) = updates.recv().await {
                    if notch
                        .update(cx, |notch, cx| {
                            notch.clipboard.set_storage_error(!ok, cx);
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            }));
        }
        if let Some(store) = &self.store {
            store.write(items);
        }
    }

    fn set_storage_error(&mut self, error: bool, cx: &mut Context<Notch>) {
        if std::mem::replace(&mut self.storage_error, error) != error && self.enabled {
            cx.notify();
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
    pub(super) fn close_clipboard_tips(&mut self, cx: &mut Context<Self>) -> bool {
        let was_open = std::mem::take(&mut self.clipboard.show_tips);
        if was_open {
            cx.notify();
        }
        was_open
    }

    pub(super) fn sync_clipboard_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.clipboard.focus.contains_focused(window, cx) {
            self.clipboard.focus.focus(window, cx);
        }
    }

    fn selected_clipboard_id(&self, cx: &App) -> Option<usize> {
        let clipboard = &self.clipboard;
        let indices = clipboard
            .history
            .filtered(clipboard.category, clipboard.search.read(cx).value());
        indices
            .iter()
            .map(|&i| clipboard.history.entries[i].id)
            .find(|&id| Some(id) == clipboard.selected)
            .or_else(|| indices.first().map(|&i| clipboard.history.entries[i].id))
    }

    fn clipboard_category(&mut self, category: Category, cx: &mut Context<Self>) {
        let clipboard = &mut self.clipboard;
        clipboard.wheel.cancel();
        if clipboard.category != category {
            clipboard.reveal.start();
            clipboard.selected = None;
        }
        clipboard.category = category;
        clipboard
            .scroll
            .0
            .borrow()
            .base_handle
            .set_offset(point(px(0.), px(0.)));
        cx.notify();
    }

    fn pause_clipboard(&mut self, cx: &mut Context<Self>) {
        self.clipboard.paused = !self.clipboard.paused;
        self.clipboard
            .sync_capture(self.appearance.read(cx).page_visible(Page::Clipboard));
        cx.notify();
    }

    fn pin_clipboard(&mut self, id: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self
            .clipboard
            .history
            .entries
            .iter_mut()
            .find(|entry| entry.id == id)
        {
            entry.pinned = !entry.pinned;
            self.clipboard.save_history(cx);
            cx.notify();
        }
    }

    fn delete_clipboard(&mut self, id: usize, cx: &mut Context<Self>) {
        let clipboard = &mut self.clipboard;
        let indices = clipboard
            .history
            .filtered(clipboard.category, clipboard.search.read(cx).value());
        let position = indices
            .iter()
            .position(|&i| clipboard.history.entries[i].id == id);
        let next = position
            .and_then(|pos| {
                indices
                    .get(pos + 1)
                    .or_else(|| pos.checked_sub(1).and_then(|i| indices.get(i)))
            })
            .map(|&i| clipboard.history.entries[i].id);
        clipboard.history.entries.retain(|entry| entry.id != id);
        clipboard.selected = next;
        clipboard.save_history(cx);
        if next.is_none() {
            clipboard.keyboard = ClipFocus::List;
        }
        cx.notify();
    }

    fn clipboard_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode != Mode::Expanded(Some(Page::Clipboard)) || self.calendar.is_some() {
            return;
        }
        let key = &event.keystroke;
        if key.modifiers.control || key.modifiers.alt || key.modifiers.platform {
            return;
        }
        let search = self.clipboard.search.read(cx).is_focused(window);
        let focus = if search {
            ClipFocus::Search
        } else {
            self.clipboard.keyboard
        };
        match key.key.as_str() {
            "escape" if self.close_clipboard_tips(cx) => {}
            "tab" => {
                self.clipboard.keyboard = focus.tab(key.modifiers.shift);
                if let ClipFocus::Toolbar(index @ 0..=4) = self.clipboard.keyboard {
                    self.clipboard_category(Category::OPTIONS[index].0, cx);
                }
                if self.clipboard.keyboard == ClipFocus::Search {
                    self.clipboard
                        .search
                        .update(cx, |input, cx| input.focus_field(window, cx));
                } else {
                    self.clipboard.focus.focus(window, cx);
                }
                if self.clipboard.keyboard != ClipFocus::Help {
                    self.close_clipboard_tips(cx);
                }
            }
            "up" | "down" => {
                self.close_clipboard_tips(cx);
                let clipboard = &mut self.clipboard;
                let indices = clipboard
                    .history
                    .filtered(clipboard.category, clipboard.search.read(cx).value());
                if !indices.is_empty() {
                    let current = indices
                        .iter()
                        .position(|&i| Some(clipboard.history.entries[i].id) == clipboard.selected)
                        .unwrap_or(0);
                    let next = if focus != ClipFocus::List {
                        if key.key == "up" {
                            indices.len() - 1
                        } else {
                            current
                        }
                    } else if key.key == "up" {
                        (current + indices.len() - 1) % indices.len()
                    } else {
                        (current + 1) % indices.len()
                    };
                    clipboard.selected = Some(clipboard.history.entries[indices[next]].id);
                    clipboard.wheel.cancel();
                    clipboard
                        .scroll
                        .scroll_to_item(next, ScrollStrategy::Nearest);
                }
                clipboard.keyboard = ClipFocus::List;
                clipboard.focus.focus(window, cx);
            }
            "right" if focus == ClipFocus::List && self.selected_clipboard_id(cx).is_some() => {
                self.clipboard.keyboard = ClipFocus::Pin;
                self.clipboard.focus.focus(window, cx);
            }
            "left" | "escape" if matches!(focus, ClipFocus::Pin | ClipFocus::Delete) => {
                self.clipboard.keyboard = ClipFocus::List;
            }
            "enter" | "space"
                if key.key == "enter" || focus != ClipFocus::Search && focus != ClipFocus::List =>
            {
                if !event.is_held {
                    match focus {
                        ClipFocus::Toolbar(index @ 0..=4) => {
                            self.clipboard_category(Category::OPTIONS[index].0, cx)
                        }
                        ClipFocus::Toolbar(5) => self.pause_clipboard(cx),
                        ClipFocus::Toolbar(6) => self.clear_clipboard_history(cx),
                        ClipFocus::Help => self.clipboard.show_tips = !self.clipboard.show_tips,
                        _ => {
                            if let Some(id) = self.selected_clipboard_id(cx) {
                                match focus {
                                    ClipFocus::Pin => self.pin_clipboard(id, cx),
                                    ClipFocus::Delete => self.delete_clipboard(id, cx),
                                    _ => self.restore_clipboard(id, window, cx),
                                }
                            }
                        }
                    }
                }
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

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
            self.clipboard_message("Click Clear all again to remove unpinned items", cx);
            self.clipboard.clear_until = Some(Instant::now() + CLEAR_TIMEOUT);
        }
    }

    fn restore_clipboard(&mut self, id: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.transfer_clipboard(id, true, window, cx);
    }

    fn transfer_clipboard(
        &mut self,
        id: usize,
        paste: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
        let target = paste.then(|| watch.paste_destination()).flatten();
        let whatsapp = matches!(payload.as_ref(), Payload::Gif(_))
            && target.is_some_and(native::PasteDestination::is_whatsapp);
        let sequence = native::sequence();
        if paste {
            self.keyboard_activation = None;
            window.blur(cx);
        }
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
            let destination = if paste {
                Some(watch.prepare_paste(target, cx.background_executor()).await)
            } else {
                None
            };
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
                    None if whatsapp => {
                        return n.clipboard_message("Couldn’t encode video for WhatsApp", cx);
                    }
                    None => return n.clipboard_message("Couldn’t load image", cx),
                };
                let Ok(restored) = restored else {
                    return n.clipboard_message("Couldn’t restore the clipboard item", cx);
                };
                let Some(destination) = destination else {
                    return n.clipboard_message("Copied to clipboard", cx);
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
        let keyboard = (!clipboard.search.read(cx).is_focused(window)
            && clipboard.focus.contains_focused(window, cx))
        .then_some(clipboard.keyboard);
        let body_width = (width - 20.).max(1.0);
        let entries = clipboard
            .history
            .filtered(clipboard.category, clipboard.search.read(cx).value());
        let status = clipboard.status.or(clipboard
            .storage_error
            .then_some("Couldn't update clipboard history on disk"));
        let list_width = (body_width * 0.44).round();
        let wide = body_width >= 535.;
        let selected = entries
            .iter()
            .map(|&index| &clipboard.history.entries[index])
            .find(|entry| Some(entry.id) == clipboard.selected)
            .or_else(|| {
                entries
                    .first()
                    .map(|&index| &clipboard.history.entries[index])
            });
        // Rows and the detail pane share thumbnails. Retire deleted or filtered
        // images immediately, and let begin_frame retire offscreen rows.
        self.list_images.retain_clipboard(window, |id| {
            entries.iter().any(|&i| {
                clipboard.history.entries[i]
                    .thumbnail
                    .as_ref()
                    .is_some_and(|image| image.id.0 == id)
            })
        });
        let list = selected.map(|selected| {
            let selected_id = selected.id;
            let notch = cx.entity();
            let rows = uniform_list("clipboard-list", entries.len(), move |range, window, cx| {
                let view = notch.read(cx);
                let history = &view.clipboard.history;
                range
                    .filter_map(|row| history.entries.get(entries[row]))
                    .map(|entry| view.clipboard_row(entry, entry.id == selected_id, &notch, window))
                    .collect()
            });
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
        });
        let widths = if body_width >= 600. {
            [36., 48., 52., 62., 48.]
        } else {
            [30., 36., 38., 47., 35.]
        };
        let index = Category::OPTIONS
            .iter()
            .position(|(c, _)| *c == clipboard.category)
            .unwrap();
        let filters = clipboard
            .filters
            .render(theme, widths, index, window, cx)
            .children(Category::OPTIONS.into_iter().zip(widths).map(
                |((category, label), width)| {
                    let index = Category::OPTIONS
                        .iter()
                        .position(|(c, _)| *c == category)
                        .unwrap();
                    super::filters::segment(theme, label, width, clipboard.category == category)
                        .when(keyboard == Some(ClipFocus::Toolbar(index)), |d| {
                            d.border_1().border_color(rgb(theme.accent()))
                        })
                        .on_press(cx.listener(move |notch, _, window, cx| {
                            notch.clipboard.keyboard = ClipFocus::Toolbar(index);
                            notch.clipboard.focus.focus(window, cx);
                            notch.clipboard_category(category, cx);
                        }))
                },
            ));
        let can_clear = clipboard.history.entries.iter().any(|entry| !entry.pinned);
        let clear_armed = clipboard
            .clear_until
            .is_some_and(|until| Instant::now() < until);
        let toolbar_top = if wide { 12. } else { 5. };
        div()
            .id("clipboard-panel")
            .track_focus(&clipboard.focus)
            .capture_key_down(cx.listener(Self::clipboard_key))
            .w(px(body_width))
            .h(px(height))
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(if wide { 11. } else { 8. }))
            .pt(px(toolbar_top))
            .pb(px(3.))
            .relative()
            .overflow_hidden()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .min_w_0()
                            .when(wide, |d| d.w(px(list_width)))
                            .when(!wide, |d| d.flex_1())
                            .child(clipboard.search.clone()),
                    )
                    .child(filters)
                    .when(wide, |bar| bar.child(div().flex_1()))
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(1.))
                            .child(
                                toolbar_button(
                                    theme,
                                    wide.then_some(if clipboard.paused {
                                        "Resume"
                                    } else {
                                        "Pause"
                                    }),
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
                                    clipboard.paused,
                                )
                                .when(keyboard == Some(ClipFocus::Toolbar(5)), |d| {
                                    d.border_1().border_color(rgb(theme.accent()))
                                })
                                .on_press(cx.listener(
                                    |notch, _, window, cx| {
                                        notch.clipboard.keyboard = ClipFocus::Toolbar(5);
                                        notch.clipboard.focus.focus(window, cx);
                                        notch.pause_clipboard(cx);
                                    },
                                )),
                            )
                            .child(
                                toolbar_button(
                                    theme,
                                    wide.then_some("Clear all"),
                                    "trash.svg",
                                    "Clear unpinned clips",
                                    clear_armed,
                                )
                                .when(keyboard == Some(ClipFocus::Toolbar(6)), |d| {
                                    d.border_1().border_color(rgb(theme.accent()))
                                })
                                .when(!can_clear, |b| b.opacity(0.36).cursor_default())
                                .when(can_clear, |b| {
                                    b.on_press(cx.listener(|notch, _, _, cx| {
                                        notch.clear_clipboard_history(cx);
                                    }))
                                }),
                            )
                            .child(
                                super::tips::button(
                                    theme,
                                    "Clipboard shortcuts",
                                    30.,
                                    clipboard.show_tips,
                                )
                                .when(keyboard == Some(ClipFocus::Help), |button| {
                                    button.border_1().border_color(rgb(theme.accent()))
                                })
                                .on_press(cx.listener(
                                    |notch, _, window, cx| {
                                        notch.clipboard.keyboard = ClipFocus::Help;
                                        notch.clipboard.focus.focus(window, cx);
                                        notch.clipboard.show_tips = !notch.clipboard.show_tips;
                                        cx.notify();
                                    },
                                )),
                            ),
                    ),
            )
            .when_some(status, |panel, status| {
                panel.child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(rgb(theme.warning()))
                        .child(status),
                )
            })
            .child(if let (Some(entry), Some(list)) = (selected, list) {
                let body = div()
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .gap(px(5.))
                    .child(
                        div()
                            .w(px(list_width))
                            .flex_none()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(list),
                    )
                    .child(self.clipboard_detail(entry, height >= 260., wide, keyboard, cx));
                clipboard.reveal.apply(body, window, cx)
            } else {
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
            })
            .when(clipboard.show_tips, |panel| {
                panel.child(self.clipboard_tips(toolbar_top, height, cx))
            })
    }

    fn clipboard_tips(&self, top: f32, height: f32, cx: &Context<Self>) -> Div {
        super::tips::popover(
            self.palette,
            "Clipboard shortcuts",
            &[
                ("Left-click", "Copy and try to paste"),
                ("Right-click", "Show details on the right"),
                ("Enter", "Paste a clip or activate a control"),
                ("↑ / ↓", "Select a clip"),
                ("→", "Focus Pin and Delete"),
                ("Tab", "Cycle filters or item actions"),
                ("←", "Return to the list"),
            ],
            top,
            30.,
            height,
            cx.listener(|notch, _, _, cx| {
                notch.close_clipboard_tips(cx);
            }),
        )
    }

    fn clipboard_row(
        &self,
        entry: &Entry,
        selected: bool,
        entity: &Entity<Self>,
        window: &Window,
    ) -> Stateful<Div> {
        let theme = self.palette;
        let id = entry.id;
        let data = &entry.data;
        let card = if let Some(image) = &entry.thumbnail {
            div().size_full().overflow_hidden().child(
                img(self.list_images.visible(Page::Clipboard, image.clone()))
                    .size_full()
                    .rounded(px(7.))
                    .object_fit(ObjectFit::Cover),
            )
        } else {
            let text = div()
                .w_full()
                .text_size(px(13.))
                .line_height(px(16.))
                .text_color(rgb(theme.ink()));
            let content = div()
                .w_full()
                .min_w_0()
                .px(px(8.))
                .when(entry.pinned, |d| d.pr(px(24.)));
            if let Some(link) = &data.link {
                let path = &link[url::Position::BeforePath..];
                content
                    .child(
                        text.truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(data.title.clone()),
                    )
                    .when(path != "/", |d| {
                        d.child(
                            div()
                                .mt(px(3.))
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .text_color(rgb(theme.muted()))
                                .line_clamp(3)
                                .text_ellipsis()
                                .child(path.chars().take(240).collect::<String>()),
                        )
                    })
            } else {
                content
                    .child(
                        text.line_clamp(if data.missing > 0 { 3 } else { 4 })
                            .text_ellipsis()
                            .child(data.title.clone()),
                    )
                    .when(data.missing > 0, |d| {
                        d.child(
                            div()
                                .text_size(px(11.))
                                .line_height(px(14.))
                                .text_color(rgb(theme.warning()))
                                .child(data.subtitle()),
                        )
                    })
            }
        };
        div()
            .id(("clipboard-row", id))
            .w_full()
            .h(px(CLIP_ROW_HEIGHT))
            .pb(px(6.))
            .child(
                div()
                    .id(("select-clipboard", id))
                    .w_full()
                    .h_full()
                    .flex()
                    .items_center()
                    .relative()
                    .overflow_hidden()
                    .p(px(3.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(rgb(if selected { theme.accent() } else { theme.card }))
                    .bg(rgb(if selected { theme.selected } else { theme.card }))
                    .cursor_pointer()
                    .tooltip(crate::ui::settings::tip(
                        "Left-click to paste · Right-click for details · Drag to copy",
                    ))
                    .when(!selected, |row| row.hover(|row| row.bg(rgb(theme.hover))))
                    .on_mouse_down(
                        MouseButton::Left,
                        window.listener_for(entity, move |notch, event: &MouseDownEvent, _, _| {
                            if notch.clipboard.dragging.is_none() {
                                notch.clipboard.click = None;
                                notch.clipboard.gesture = Some((event.position, id));
                            }
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Right,
                        window.listener_for(entity, move |notch, _, window, cx| {
                            if notch.mode != Mode::Expanded(Some(Page::Clipboard))
                                || notch.calendar.is_some()
                            {
                                return;
                            }
                            notch.clipboard.selected = Some(id);
                            notch.clipboard.keyboard = ClipFocus::List;
                            notch.clipboard.focus.focus(window, cx);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_press(
                        window.listener_for(entity, move |notch, event, window, cx| {
                            if matches!(event, ClickEvent::Keyboard(_))
                                || notch.clipboard.click.take() == Some(id)
                            {
                                notch.clipboard.selected = Some(id);
                                notch.clipboard.keyboard = ClipFocus::List;
                                notch.restore_clipboard(id, window, cx);
                                cx.notify();
                            }
                        }),
                    )
                    .child(card)
                    .when(entry.pinned, |row| {
                        row.child(
                            div()
                                .absolute()
                                .top(px(6.))
                                .right(px(6.))
                                .rounded_full()
                                .p(px(4.))
                                .bg(rgb(theme.card))
                                .child(theme.icon("menu-pin.svg", 12.)),
                        )
                    }),
            )
    }

    fn clipboard_detail(
        &self,
        entry: &Entry,
        tall: bool,
        wide: bool,
        keyboard: Option<ClipFocus>,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.palette;
        let id = entry.id;
        let data = &entry.data;
        let image = data.category == Category::Images;
        let body = div()
            .id(("clipboard-preview", id))
            .min_h_0()
            .min_w_0()
            .flex_1();
        let body = if let Some(thumbnail) = &entry.thumbnail {
            body.flex()
                .items_center()
                .justify_center()
                .overflow_hidden()
                .rounded(px(7.))
                .bg(rgb(theme.color()))
                .child(
                    img(self.list_images.visible(Page::Clipboard, thumbnail.clone()))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
        } else {
            let preview = match (data.link.as_ref(), data.payload.as_ref()) {
                (Some(link), _) => link[url::Position::BeforePath..]
                    .chars()
                    .take(360)
                    .collect(),
                _ if data.masked_code => "Code is hidden. Copy or paste to use it.".into(),
                _ if image => data.subtitle().to_string(),
                (_, Payload::Text(text)) => text.chars().take(4096).collect(),
                (_, Payload::Files(paths)) => paths
                    .iter()
                    .take(32)
                    .map(|path| path.to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("\n"),
                _ => String::new(),
            };
            body.overflow_y_scroll().child(
                div()
                    .text_size(px(12.))
                    .line_height(px(17.))
                    .text_color(rgb(theme.muted()))
                    .when(data.link.is_some(), |text| text.truncate())
                    .when(data.link.is_none(), |text| text.whitespace_normal())
                    .child(preview),
            )
        };
        let action = |icon, label, focus| {
            toolbar_button(theme, None, icon, label, false)
                .bg(rgb(theme.control))
                .when(keyboard == Some(focus), |d| {
                    d.border_1().border_color(rgb(theme.accent()))
                })
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .h_full()
            .gap(px(if image { 6. } else { 8. }))
            .p(px(if wide { 16. } else { 11. }))
            .rounded(px(12.))
            .bg(rgb(theme.card))
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(theme.icon(data.symbol(), if tall { 21. } else { 16. }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(if tall { 19. } else { 15. }))
                            .line_height(px(if tall { 23. } else { 19. }))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.ink()))
                            .child(data.title.clone()),
                    )
                    .child(
                        action(
                            "menu-pin.svg",
                            if entry.pinned { "Unpin" } else { "Pin" },
                            ClipFocus::Pin,
                        )
                        .when(entry.pinned, |d| d.bg(rgb(theme.selected)))
                        .on_press(cx.listener(
                            move |notch, _, window, cx| {
                                notch.clipboard.keyboard = ClipFocus::Pin;
                                notch.clipboard.focus.focus(window, cx);
                                notch.pin_clipboard(id, cx);
                            },
                        )),
                    )
                    .child(
                        action("trash.svg", "Delete", ClipFocus::Delete).on_press(cx.listener(
                            move |notch, _, window, cx| {
                                notch.clipboard.keyboard = ClipFocus::Delete;
                                notch.clipboard.focus.focus(window, cx);
                                notch.delete_clipboard(id, cx);
                            },
                        )),
                    ),
            )
            .child(body)
            .when_some(data.link.as_ref(), |panel, link| {
                let link = link.as_str().to_owned();
                panel.child(
                    toolbar_button(
                        theme,
                        Some("Open link"),
                        "open-external.svg",
                        "Open link",
                        false,
                    )
                    .on_press(move |_, _, cx| cx.open_url(&link)),
                )
            })
    }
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

fn toolbar_button(
    theme: crate::ui::palette::Palette,
    text: Option<&'static str>,
    icon: &'static str,
    label: &'static str,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(label)
        .tooltip(crate::ui::settings::tip(label))
        .flex_none()
        .h(px(30.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .rounded(px(8.))
        .text_size(px(11.))
        .text_color(rgb(theme.muted()))
        .when(active, |d| d.bg(rgb(theme.selected)))
        .hover(|d| d.bg(rgb(theme.control)))
        .when_some(text, |d, text| d.px(px(9.)).child(text))
        .when(text.is_none(), |d| {
            d.w(px(30.)).child(theme.icon(icon, 15.))
        })
}

#[cfg(test)]
mod tests {
    use super::{Category, ClipFocus, History, ImageKind, PathBuf, Payload, Prepared, RgbaImage};

    #[test]
    fn keyboard_tabs_visit_filters_capture_controls_and_return_to_search() {
        let mut focus = ClipFocus::Search;
        for expected in [
            ClipFocus::Toolbar(0),
            ClipFocus::Toolbar(1),
            ClipFocus::Toolbar(2),
            ClipFocus::Toolbar(3),
            ClipFocus::Toolbar(4),
            ClipFocus::Toolbar(5),
            ClipFocus::Toolbar(6),
            ClipFocus::Help,
            ClipFocus::Search,
        ] {
            focus = focus.tab(false);
            assert_eq!(focus, expected);
        }
        assert_eq!(ClipFocus::List.tab(false), ClipFocus::Toolbar(0));
        for expected in [ClipFocus::Help]
            .into_iter()
            .chain((0..7).rev().map(ClipFocus::Toolbar))
            .chain([ClipFocus::Search])
        {
            focus = focus.tab(true);
            assert_eq!(focus, expected);
        }
    }

    #[test]
    fn keyboard_item_actions_keep_tab_inside_pin_and_delete() {
        for reverse in [false, true] {
            assert_eq!(ClipFocus::Pin.tab(reverse), ClipFocus::Delete);
            assert_eq!(ClipFocus::Delete.tab(reverse), ClipFocus::Pin);
        }
    }
    use super::{clip_link, decode_image, dib_v5, native};
    use image::{DynamicImage, ImageFormat, RgbImage};
    use std::io::Cursor;

    #[test]
    fn clipboard_titles_hide_code_suffix_and_keep_original_payload() {
        let code = "A03-3KBRP-XM6IH-6N11";
        let item = Prepared::new(Payload::Text(code.into())).unwrap();
        assert_eq!(item.title.as_ref(), "A03-••••-••••-••••");
        assert_eq!(item.subtitle().as_ref(), "Code, hidden");
        assert!(matches!(item.payload.as_ref(), Payload::Text(text) if text == code));
        let sentence = Prepared::new(Payload::Text("Draft for Q1-Q2".into())).unwrap();
        assert_eq!(sentence.title.as_ref(), "Draft for Q1-Q2");
    }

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
            assert!(data.matches(Category::Images, "4×4"));
            assert_eq!(
                data.search,
                super::search_index(&data.payload, data.image_dimensions)
            );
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
    fn lowering_history_limit_preserves_excess_pins_across_reload() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("clipboard.sqlite3");
        let (store, _) = super::storage::Store::start(path.clone()).unwrap();
        let mut history = History::default();
        let clip = |n| Prepared::new(Payload::Text(format!("example {n}"))).unwrap();
        for n in 0..10 {
            assert!(history.insert(clip(n), 10, super::MAX_BYTES));
            history.entries[0].pinned = n % 5 != 0;
        }
        let limit = crate::appearance::MIN_CLIPBOARD_ITEMS as usize;
        assert!(history.trim(limit));
        assert!(!history.trim(limit));
        store.write(Some(history.snapshot()));
        assert!(store.flush().recv_blocking().unwrap());

        let mut restored = History::load(&path).unwrap();
        assert_eq!(restored.entries.len(), 8);
        assert!(restored.entries.iter().all(|entry| entry.pinned));
        assert!(!restored.trim(limit));
        assert!(!restored.insert(clip(10), limit, super::MAX_BYTES));
        assert!(restored.insert(clip(9), limit, super::MAX_BYTES));
        assert_eq!(restored.entries.len(), 8);
        assert!(restored.insert(clip(10), 10, super::MAX_BYTES));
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
        assert!(clip_link("https://").is_none());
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
    fn pinned_clips_stay_above_recents_across_filtering_and_recopies() {
        let mut history = History::default();
        let text = |value: &str| Prepared::new(Payload::Text(value.into())).unwrap();
        for value in ["clip first", "clip second", "https://example.com/clip"] {
            history.insert(text(value), 10, super::MAX_BYTES);
        }
        assert_eq!(&*history.filtered(Category::All, ""), &[0, 1, 2]);
        // Warm the cache before pinning so pin changes must invalidate it.
        history.entries[2].pinned = true;
        assert_eq!(&*history.filtered(Category::All, ""), &[2, 0, 1]);
        history.entries[1].pinned = true;
        assert_eq!(&*history.filtered(Category::All, ""), &[1, 2, 0]);
        assert_eq!(&*history.filtered(Category::Text, "clip"), &[1, 2]);
        assert_eq!(&*history.filtered(Category::Links, "clip"), &[0]);
        assert_eq!(&*history.filtered(Category::All, "first"), &[2]);

        history.insert(text("clip newest"), 10, super::MAX_BYTES);
        assert_eq!(&*history.filtered(Category::All, ""), &[2, 3, 0, 1]);
        history.insert(text("https://example.com/clip"), 10, super::MAX_BYTES);
        assert_eq!(&*history.filtered(Category::All, ""), &[2, 3, 0, 1]);
        history.entries[2].pinned = false;
        assert_eq!(&*history.filtered(Category::All, ""), &[3, 0, 1, 2]);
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
