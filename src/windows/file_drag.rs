mod desktop;
mod legacy;
mod preview;
pub use desktop::run_desktop_worker;

use super::clipboard::{ClipboardMemory, dropfiles_bytes};
use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    os::windows::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
    rc::Rc,
};
use tempfile::TempPath;

use ::windows::{
    Win32::{
        Foundation::{
            DRAGDROP_S_CANCEL, DRAGDROP_S_DROP, DRAGDROP_S_USEDEFAULTCURSORS, POINTL, S_OK,
        },
        Globalization::{CSTR_EQUAL, CompareStringOrdinal},
        System::{
            Com::{
                DVASPECT_CONTENT, FORMATETC, IDataObject, STGMEDIUM, STGMEDIUM_0, TYMED_HGLOBAL,
            },
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{
                CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_MOVE,
                DROPEFFECT_NONE, DoDragDrop, IDropSource, IDropSource_Impl, IDropTarget,
                IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
            },
            SystemServices::{MK_LBUTTON, MODIFIERKEYS_FLAGS},
        },
        UI::{
            Input::KeyboardAndMouse::{GetAsyncKeyState, ReleaseCapture, VK_ESCAPE, VK_LBUTTON},
            Shell::{
                CFSTR_INETURLW, CFSTR_LOGICALPERFORMEDDROPEFFECT, CFSTR_PERFORMEDDROPEFFECT,
                CFSTR_PREFERREDDROPEFFECT, DragQueryFileW, HDROP, IDataObjectAsyncCapability,
                SHCreateDataObject,
            },
        },
    },
    core::{BOOL, HRESULT, Interface, PCWSTR, Ref, Result, implement},
};

#[derive(Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TransferMode {
    #[default]
    Copy,
    Move,
}

pub enum DropEvent {
    Entered,
    Left,
    Dropped(Vec<PathBuf>),
}

#[derive(Clone, Default)]
pub struct DropState(Rc<DropStateInner>);

#[derive(Default)]
struct DropStateInner {
    enabled: Cell<bool>,
    outgoing: Cell<bool>,
    legacy_window: Cell<Option<::windows::Win32::Foundation::HWND>>,
}

impl DropState {
    pub fn set_enabled(&self, enabled: bool) {
        self.0.enabled.set(enabled);
        self.sync_legacy();
    }

    fn set_outgoing(&self, outgoing: bool) {
        self.0.outgoing.set(outgoing);
        self.sync_legacy();
    }

    fn sync_legacy(&self) {
        if let Some(hwnd) = self.0.legacy_window.get() {
            unsafe { ::windows::Win32::UI::Shell::DragAcceptFiles(hwnd, self.accepts_files()) };
        }
    }

    fn accepts_files(&self) -> bool {
        self.0.enabled.get() && !self.0.outgoing.get()
    }
}

pub fn register(
    window: &gpui::Window,
    state: DropState,
) -> std::result::Result<async_channel::Receiver<DropEvent>, Box<dyn std::error::Error>> {
    let hwnd = super::window::window_hwnd(window)?;
    let (events, receiver) = async_channel::unbounded();
    // Explorer cannot call an elevated OLE target. Use the Shell's file-message
    // protocol for this window while keeping normal OLE drops for standard mode.
    if super::startup::is_administrator() {
        unsafe { RevokeDragDrop(hwnd)? };
        legacy::register(hwnd, state, events)?;
        return Ok(receiver);
    }
    let target: IDropTarget = Target {
        state,
        events,
        paths: RefCell::default(),
    }
    .into();
    // GPUI registers a target when creating the HWND and revokes the replacement on teardown.
    // Its target advertises COPY even when the page rejects the drop.
    unsafe {
        RevokeDragDrop(hwnd)?;
        RegisterDragDrop(hwnd, &target)?;
    }
    Ok(receiver)
}

#[implement(IDropTarget)]
struct Target {
    state: DropState,
    events: async_channel::Sender<DropEvent>,
    paths: RefCell<Vec<PathBuf>>,
}

impl Target_Impl {
    fn offer_copy(&self, effect: *mut DROPEFFECT) -> bool {
        // OLE supplies the allowed effects on entry and expects the selected effect back.
        let Some(effect) = (unsafe { effect.as_mut() }) else {
            return false;
        };
        let accept = self.state.accepts_files()
            && !self.paths.borrow().is_empty()
            && effect.0 & DROPEFFECT_COPY.0 != 0;
        *effect = if accept {
            DROPEFFECT_COPY
        } else {
            DROPEFFECT_NONE
        };
        accept
    }

    fn end_drag(&self) {
        if !self.paths.take().is_empty() {
            let _ = self.events.try_send(DropEvent::Left);
        }
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        self.end_drag();
        if self.state.accepts_files() {
            self.paths
                .replace(data.as_ref().map(read_paths).unwrap_or_default());
        }
        if self.offer_copy(effect) {
            let _ = self.events.try_send(DropEvent::Entered);
        } else {
            self.paths.take();
        }
        Ok(())
    }

    fn DragOver(&self, _: MODIFIERKEYS_FLAGS, _: &POINTL, effect: *mut DROPEFFECT) -> Result<()> {
        self.offer_copy(effect);
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.end_drag();
        Ok(())
    }

    fn Drop(
        &self,
        _: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> Result<()> {
        if self.offer_copy(effect) {
            let paths = self.paths.take();
            let _ = self.events.try_send(DropEvent::Dropped(paths));
        } else {
            self.end_drag();
        }
        Ok(())
    }
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

fn read_paths(data: &IDataObject) -> Vec<PathBuf> {
    let Ok(mut medium) = (unsafe { data.GetData(&format(CF_HDROP.0)) }) else {
        return Vec::new();
    };
    let paths = unsafe {
        if medium.tymed == TYMED_HGLOBAL.0 as u32 && !medium.u.hGlobal.is_invalid() {
            drop_paths(HDROP(medium.u.hGlobal.0))
        } else {
            Vec::new()
        }
    };
    unsafe { ReleaseStgMedium(&mut medium) };
    paths
}

fn drop_paths(drop: HDROP) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    unsafe {
        for index in 0..DragQueryFileW(drop, u32::MAX, None) {
            let len = DragQueryFileW(drop, index, None);
            if len > 0 {
                let mut name = vec![0; len as usize + 1];
                if DragQueryFileW(drop, index, Some(&mut name)) == len {
                    let path = PathBuf::from(OsString::from_wide(&name[..len as usize]));
                    if path.is_absolute() {
                        paths.push(path);
                    }
                }
            }
        }
    }
    paths
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let utf16 = |path: &Path| {
        path.as_os_str()
            .encode_wide()
            .map(|c| {
                if c == u16::from(b'/') {
                    u16::from(b'\\')
                } else {
                    c
                }
            })
            .collect::<Vec<_>>()
    };
    unsafe { CompareStringOrdinal(&utf16(a), &utf16(b), true) == CSTR_EQUAL }
}

pub fn left_button_pressed() -> bool {
    unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) < 0 }
}

/// Esc, read globally because the notch rarely holds keyboard focus mid-drag.
pub fn escape_pressed() -> bool {
    unsafe { GetAsyncKeyState(i32::from(VK_ESCAPE.0)) < 0 }
}

#[implement(IDropSource)]
struct Source;

#[allow(non_snake_case)]
impl IDropSource_Impl for Source_Impl {
    fn QueryContinueDrag(&self, escape: BOOL, keys: MODIFIERKEYS_FLAGS) -> HRESULT {
        if escape.as_bool() {
            DRAGDROP_S_CANCEL
        } else if keys.0 & MK_LBUTTON.0 == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    fn GiveFeedback(&self, _: DROPEFFECT) -> HRESULT {
        DRAGDROP_S_USEDEFAULTCURSORS
    }
}

fn set_data(data: &IDataObject, id: u16, bytes: &[u8]) -> Result<()> {
    set_memory(data, id, ClipboardMemory::new(bytes)?)
}

fn set_memory(data: &IDataObject, id: u16, memory: ClipboardMemory) -> Result<()> {
    let medium = STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 { hGlobal: memory.0 },
        ..Default::default()
    };
    unsafe { data.SetData(&format(id), &medium, true)? };
    // Only a successful SetData transfers ownership to the Shell.
    std::mem::forget(memory);
    Ok(())
}

fn data_object(paths: &[PathBuf], mode: TransferMode) -> Result<IDataObject> {
    file_object(ClipboardMemory::new(&dropfiles_bytes(paths))?, mode)
}

fn file_object(files: ClipboardMemory, mode: TransferMode) -> Result<IDataObject> {
    let data: IDataObject = unsafe { SHCreateDataObject(None, None, None)? };
    set_memory(&data, CF_HDROP.0, files)?;
    let preferred = match mode {
        TransferMode::Copy => DROPEFFECT_COPY,
        TransferMode::Move => {
            if let Ok(operation) = data.cast::<IDataObjectAsyncCapability>() {
                // Keep the move in the Shell's drop operation so its outcome is available on return.
                unsafe { operation.SetAsyncMode(false)? };
            }
            DROPEFFECT_MOVE
        }
    };
    let preferred_format = unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) };
    if preferred_format == 0 {
        return Err(::windows::core::Error::from_win32());
    }
    set_data(&data, preferred_format as u16, &preferred.0.to_le_bytes())?;
    Ok(data)
}

fn reported_effect(data: &IDataObject, name: PCWSTR) -> Option<DROPEFFECT> {
    let id = unsafe { RegisterClipboardFormatW(name) };
    let mut medium = unsafe { data.GetData(&format(u16::try_from(id).ok()?)) }.ok()?;
    let mut effect = None;
    unsafe {
        if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            let memory = medium.u.hGlobal;
            if !memory.is_invalid() && GlobalSize(memory) >= size_of::<u32>() {
                let ptr = GlobalLock(memory).cast::<u32>();
                if !ptr.is_null() {
                    effect = Some(DROPEFFECT(ptr.read_unaligned()));
                    let _ = GlobalUnlock(memory);
                }
            }
        }
        ReleaseStgMedium(&mut medium);
    }
    effect
}

fn shell_reported_move(data: &IDataObject, effect: DROPEFFECT) -> bool {
    if let Some(logical) = reported_effect(data, CFSTR_LOGICALPERFORMEDDROPEFFECT) {
        return logical == DROPEFFECT_MOVE;
    }
    // Explorer can write a performed effect of NONE after handling the move itself.
    effect == DROPEFFECT_MOVE
        || reported_effect(data, CFSTR_PERFORMEDDROPEFFECT)
            .is_some_and(|performed| performed == DROPEFFECT_NONE || performed == DROPEFFECT_MOVE)
}

pub async fn drag(
    paths: &[PathBuf],
    mode: TransferMode,
    state: &DropState,
    executor: &gpui::BackgroundExecutor,
) -> Result<bool> {
    if super::startup::is_administrator() {
        let label = format!(
            "{} file{}",
            paths.len(),
            if paths.len() == 1 { "" } else { "s" }
        );
        return desktop::drag(paths, &label, false, mode, state, executor).await;
    }
    run_drag(data_object(paths, mode)?, mode, state)
}

// Only owned buffers cross threads. No COM object leaves the UI apartment.
pub struct ClipboardOffer {
    files: Option<Vec<PathBuf>>,
    formats: Vec<(u16, ClipboardMemory)>,
    attachment: Option<TempPath>,
}

impl ClipboardOffer {
    pub fn text(text: &str, link: bool) -> Result<Self> {
        let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
        let bytes = bytemuck::cast_slice(&wide);
        let mut formats = vec![(CF_UNICODETEXT.0, ClipboardMemory::new(bytes)?)];
        if link {
            let id = unsafe { RegisterClipboardFormatW(CFSTR_INETURLW) };
            if id != 0 {
                formats.push((id as u16, ClipboardMemory::new(bytes)?));
            }
        }
        Ok(Self {
            files: None,
            formats,
            attachment: None,
        })
    }

    pub fn files(paths: &[PathBuf]) -> Result<Self> {
        Ok(Self {
            files: Some(paths.to_vec()),
            formats: Vec::new(),
            attachment: None,
        })
    }

    pub fn text_file(text: &str) -> Result<Self> {
        Self::attachment(text.as_bytes(), ".txt")
    }

    pub fn gif(bytes: &[u8]) -> Result<Self> {
        Self::attachment(bytes, ".gif")
    }

    pub fn image(png: &[u8]) -> Result<Self> {
        let mut offer = Self::attachment(png, ".png")?;
        if !super::startup::is_administrator() {
            offer.add_png(png)?;
        }
        Ok(offer)
    }

    fn attachment(bytes: &[u8], extension: &str) -> Result<Self> {
        use std::io::Write;
        let mut file = tempfile::Builder::new()
            .prefix("HexNotch-")
            .suffix(extension)
            .tempfile()?;
        file.write_all(bytes)?;
        let mut offer = Self::files(&[file.path().to_owned()])?;
        offer.attachment = Some(file.into_temp_path());
        Ok(offer)
    }

    fn add_png(&mut self, png: &[u8]) -> Result<()> {
        let id = unsafe { RegisterClipboardFormatW(::windows::core::w!("PNG")) };
        if id != 0 {
            self.formats.push((id as u16, ClipboardMemory::new(png)?));
        }
        Ok(())
    }

    fn attachment_is(&self, extension: &str) -> bool {
        self.attachment
            .as_ref()
            .and_then(|file| file.extension())
            .is_some_and(|ext| ext == extension)
    }

    fn into_object(mut self) -> Result<(IDataObject, Option<TempPath>)> {
        if self.attachment_is("png")
            && self.formats.is_empty()
            && let Some(file) = &self.attachment
        {
            self.add_png(&std::fs::read(file)?)?;
        }
        let data = match self.files {
            Some(files) => data_object(&files, TransferMode::Copy)?,
            None => unsafe { SHCreateDataObject(None, None, None)? },
        };
        for (id, memory) in self.formats {
            set_memory(&data, id, memory)?;
        }
        Ok((data, self.attachment))
    }

    pub async fn drag(
        mut self,
        label: &str,
        state: &DropState,
        executor: &gpui::BackgroundExecutor,
    ) -> Result<Option<TempPath>> {
        let elevated = self.files.is_some() && super::startup::is_administrator();
        if self.attachment_is("gif") {
            // The app under the pointer may differ from the last focused
            // editor. Choose the file before entering the OLE drag loop.
            let Some(pid) = desktop::destination_pid(executor).await else {
                return Ok(None);
            };
            if super::whatsapp::is_whatsapp(pid) {
                self = executor.spawn(async move { self.whatsapp_video() }).await?;
                if !left_button_pressed() || escape_pressed() {
                    return Ok(None);
                }
            }
            if elevated && desktop::elevated_process(pid).unwrap_or(false) {
                return self.drag_here(label, state);
            }
        }
        if let Some(paths) = &self.files
            && elevated
        {
            let copied = desktop::drag(
                paths,
                label,
                self.attachment_is("png"),
                TransferMode::Copy,
                state,
                executor,
            )
            .await?;
            return Ok(self.attachment.filter(|_| copied));
        }
        self.drag_here(label, state)
    }

    fn whatsapp_video(self) -> Result<Self> {
        let original = self
            .attachment
            .ok_or(::windows::Win32::Foundation::E_INVALIDARG)?;
        let video = super::whatsapp::video(&std::fs::read(original)?)?;
        let mut offer = Self::files(&[video.to_path_buf()])?;
        offer.attachment = Some(video);
        Ok(offer)
    }

    fn drag_here(self, label: &str, state: &DropState) -> Result<Option<TempPath>> {
        let (data, attachment) = self.into_object()?;
        // Drag images can be disabled by the system.
        let _ = preview::attach(&data, label);
        if run_drag(data, TransferMode::Copy, state)? {
            Ok(attachment)
        } else {
            Ok(None)
        }
    }
}

// GPUI initializes OLE on its Windows UI thread. Enter the modal loop from
// a foreground task, outside the view update, with no live GPUI borrows.
fn run_drag(data: IDataObject, mode: TransferMode, state: &DropState) -> Result<bool> {
    if !left_button_pressed() {
        return Ok(false);
    }
    start_ole(data, mode, state)
}

fn start_ole(data: IDataObject, mode: TransferMode, state: &DropState) -> Result<bool> {
    let source: IDropSource = Source.into();
    let allowed = match mode {
        TransferMode::Copy => DROPEFFECT_COPY,
        TransferMode::Move => DROPEFFECT_MOVE,
    };
    let mut effect = DROPEFFECT_NONE;
    state.set_outgoing(true);
    // GPUI captures the pointer on mouse-down. Hand that capture off to OLE.
    let _ = unsafe { ReleaseCapture() };
    let result = unsafe { DoDragDrop(&data, &source, allowed, &mut effect) };
    state.set_outgoing(false);
    result.ok()?;
    Ok(result == DRAGDROP_S_DROP
        && match mode {
            TransferMode::Copy => effect == DROPEFFECT_COPY,
            TransferMode::Move => shell_reported_move(&data, effect),
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ::windows::{
        Win32::{
            System::Ole::{OleInitialize, OleUninitialize},
            UI::Shell::{BHID_SFUIObject, IShellItem, SHCreateItemFromParsingName},
        },
        core::HSTRING,
    };
    use std::{fs, thread, time::Duration};

    struct Ole;

    impl Ole {
        fn init() -> Self {
            unsafe { OleInitialize(None).unwrap() };
            Self
        }
    }

    impl Drop for Ole {
        fn drop(&mut self) {
            unsafe { OleUninitialize() }
        }
    }

    fn assert_bytes(data: &IDataObject, id: u16, expected: &[u8]) {
        unsafe {
            let mut medium = data.GetData(&format(id)).unwrap();
            let handle = medium.u.hGlobal;
            assert!(GlobalSize(handle) >= expected.len());
            let ptr = GlobalLock(handle).cast::<u8>();
            assert!(!ptr.is_null());
            let received = std::slice::from_raw_parts(ptr, expected.len()).to_vec();
            let _ = GlobalUnlock(handle);
            ReleaseStgMedium(&mut medium);
            assert_eq!(received, expected);
        }
    }

    #[test]
    fn clipboard_offers_full_unicode_text_and_url() {
        let _ole = Ole::init();
        let long = format!("  {}\r\nবাংলা 🌙  ", "café ".repeat(5000));
        for (text, link) in [
            (long.as_str(), false),
            ("https://example.org/a?q=%20#test", true),
        ] {
            let (data, file) = ClipboardOffer::text(text, link)
                .unwrap()
                .into_object()
                .unwrap();
            assert!(file.is_none());
            let wide: Vec<_> = text.encode_utf16().chain([0]).collect();
            assert_bytes(&data, CF_UNICODETEXT.0, bytemuck::cast_slice(&wide));
            if link {
                let url = unsafe { RegisterClipboardFormatW(CFSTR_INETURLW) };
                assert_bytes(&data, url as u16, bytemuck::cast_slice(&wide));
            }
        }
    }

    #[test]
    fn text_attachment_preserves_utf8_and_whitespace() {
        let _ole = Ole::init();
        for text in ["  One\r\nবাংলা 🌙  ", "https://example.org/a?b=%20#c"] {
            let offer = ClipboardOffer::text_file(text).unwrap();
            assert!(!offer.attachment_is("png"));
            let (data, file) = offer.into_object().unwrap();
            let paths = read_paths(&data);
            assert_eq!(paths[0].extension().unwrap(), "txt");
            assert_eq!(fs::read(&paths[0]).unwrap(), text.as_bytes());
            drop(file);
            assert!(!paths[0].exists());
        }
    }

    #[test]
    fn gif_drag_offers_a_copy_of_the_original_file() {
        let _ole = Ole::init();
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for red in [1, 200] {
                let pixels = image::RgbaImage::from_pixel(3, 2, image::Rgba([red, 0, 0, 255]));
                encoder.encode_frame(image::Frame::new(pixels)).unwrap();
            }
        }
        let (data, file) = ClipboardOffer::gif(&bytes).unwrap().into_object().unwrap();
        let paths = read_paths(&data);
        assert_eq!(paths.len(), 1);
        assert_eq!(paths[0].extension().unwrap(), "gif");
        assert_eq!(fs::read(&paths[0]).unwrap(), bytes);
        assert_eq!(
            reported_effect(&data, CFSTR_PREFERREDDROPEFFECT),
            Some(DROPEFFECT_COPY)
        );
        drop(file);
        assert!(!paths[0].exists());
    }

    #[test]
    fn image_attachment_matches_png_and_is_scoped() {
        let _ole = Ole::init();
        let png = b"\x89PNG\r\n\x1a\nfixture";
        let (data, file) = ClipboardOffer::image(png).unwrap().into_object().unwrap();
        let paths = read_paths(&data);
        assert_eq!(paths.len(), 1);
        assert_eq!(fs::read(&paths[0]).unwrap(), png);
        let id = unsafe { RegisterClipboardFormatW(::windows::core::w!("PNG")) };
        assert_bytes(&data, id as u16, png);
        assert_eq!(
            reported_effect(&data, CFSTR_PREFERREDDROPEFFECT),
            Some(DROPEFFECT_COPY)
        );
        drop(file);
        assert!(!paths[0].exists());
    }

    #[test]
    fn source_cancels_on_escape_before_release() {
        let source: IDropSource = Source.into();
        unsafe {
            assert_eq!(
                source.QueryContinueDrag(true, MODIFIERKEYS_FLAGS(0)),
                DRAGDROP_S_CANCEL
            );
            assert_eq!(source.QueryContinueDrag(false, MK_LBUTTON), S_OK);
            assert_eq!(
                source.QueryContinueDrag(false, MODIFIERKEYS_FLAGS(0)),
                DRAGDROP_S_DROP
            );
        }
    }

    #[test]
    fn staging_accepts_windows_paths_without_moving_sources() {
        let _ole = Ole::init();
        let paths = vec![PathBuf::from(r"C:\試験\📂"), PathBuf::from(r"C:\file.txt")];
        let data = data_object(&paths, TransferMode::Copy).unwrap();
        let (events, receiver) = async_channel::unbounded();
        let state = DropState::default();
        state.set_enabled(true);
        let target: IDropTarget = Target {
            state: state.clone(),
            events,
            paths: RefCell::default(),
        }
        .into();
        let at = POINTL::default();
        let mut effect = DROPEFFECT_MOVE;
        unsafe {
            target
                .DragEnter(&data, MK_LBUTTON, at, &mut effect)
                .unwrap()
        };
        assert_eq!(effect, DROPEFFECT_NONE);
        assert!(receiver.is_empty());

        effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        unsafe {
            target
                .DragEnter(&data, MK_LBUTTON, at, &mut effect)
                .unwrap()
        };
        assert_eq!(effect, DROPEFFECT_COPY);
        assert!(matches!(receiver.try_recv(), Ok(DropEvent::Entered)));
        unsafe { target.DragLeave().unwrap() };
        assert!(matches!(receiver.try_recv(), Ok(DropEvent::Left)));

        effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
        unsafe {
            target
                .DragEnter(&data, MK_LBUTTON, at, &mut effect)
                .unwrap();
            effect = DROPEFFECT_COPY | DROPEFFECT_MOVE;
            target.Drop(&data, MK_LBUTTON, at, &mut effect).unwrap();
        }
        assert_eq!(effect, DROPEFFECT_COPY);
        assert!(matches!(receiver.try_recv(), Ok(DropEvent::Entered)));
        assert!(
            matches!(receiver.try_recv(), Ok(DropEvent::Dropped(received)) if received == paths)
        );

        state.set_outgoing(true);
        effect = DROPEFFECT_COPY;
        unsafe {
            target
                .DragEnter(&data, MK_LBUTTON, at, &mut effect)
                .unwrap()
        };
        assert_eq!(effect, DROPEFFECT_NONE);
        assert!(receiver.is_empty());
    }

    #[test]
    #[ignore = "uses the live Windows Shell; set WI_NOTCH_TEST_DROP_ROOT to test another drive"]
    fn explorer_copies_and_moves_files_and_folders() {
        let _ole = Ole::init();
        let source = tempfile::tempdir().unwrap();
        let destination = match std::env::var_os("WI_NOTCH_TEST_DROP_ROOT") {
            Some(root) => tempfile::tempdir_in(root).unwrap(),
            None => tempfile::tempdir().unwrap(),
        };
        unsafe {
            let folder: IShellItem =
                SHCreateItemFromParsingName(&HSTRING::from(destination.path()), None).unwrap();
            let target: IDropTarget = folder.BindToHandler(None, &BHID_SFUIObject).unwrap();
            for (mode, effect, name) in [
                (TransferMode::Copy, DROPEFFECT_COPY, "copy"),
                (TransferMode::Move, DROPEFFECT_MOVE, "move"),
            ] {
                let file = source.path().join(format!("{name}-試験.txt"));
                let folder = source.path().join(name);
                fs::write(&file, "file").unwrap();
                fs::create_dir(&folder).unwrap();
                fs::write(folder.join("nested.txt"), "nested").unwrap();
                let paths = [file.clone(), folder.clone()];
                let data = match mode {
                    TransferMode::Copy => {
                        ClipboardOffer::files(&paths)
                            .unwrap()
                            .into_object()
                            .unwrap()
                            .0
                    }
                    TransferMode::Move => data_object(&paths, mode).unwrap(),
                };
                let mut selected = effect;
                target
                    .DragEnter(&data, MK_LBUTTON, POINTL::default(), &mut selected)
                    .unwrap();
                assert_eq!(selected, effect);
                selected = effect;
                target
                    .Drop(&data, MK_LBUTTON, POINTL::default(), &mut selected)
                    .unwrap();
                assert_eq!(
                    shell_reported_move(&data, selected),
                    mode == TransferMode::Move
                );
                let received_file = destination.path().join(file.file_name().unwrap());
                let received_nested = destination.path().join(name).join("nested.txt");
                let stays = mode == TransferMode::Copy;
                for _ in 0..50 {
                    if received_file.exists()
                        && received_nested.exists()
                        && file.exists() == stays
                        && folder.exists() == stays
                    {
                        break;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                assert_eq!(fs::read_to_string(received_file).unwrap(), "file");
                assert_eq!(fs::read_to_string(received_nested).unwrap(), "nested");
                assert_eq!(file.exists(), stays);
                assert_eq!(folder.exists(), stays);
            }
        }
    }
}
