//! WhatsApp Desktop flattens GIF files, including when dropped. Encode one
//! silent H.264 track for this destination only. Keep the original in history.
use image::{AnimationDecoder, ImageDecoder, codecs::gif::GifDecoder};
use std::{io::Cursor, path::Path, ptr};
use windows::{
    Win32::{
        Foundation::{E_FAIL, E_INVALIDARG, HMODULE},
        Media::MediaFoundation::*,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
        },
    },
    core::{HRESULT, HSTRING, Owned, PCWSTR, Result, s, w},
};

pub(super) fn is_whatsapp(pid: u32) -> bool {
    super::screen_time::process_path(pid)
        .as_deref()
        .is_some_and(whatsapp_path)
}

fn whatsapp_path(path: &Path) -> bool {
    path.file_name().is_some_and(|name| {
        name.eq_ignore_ascii_case("WhatsApp.Root.exe") || name.eq_ignore_ascii_case("WhatsApp.exe")
    })
}

// Load the optional media components on demand so Windows N installations
// without the Media Feature Pack can still start and use HexNotch.
type Create<T> = unsafe extern "system" fn(*mut Option<T>) -> HRESULT;
type CreateBuffer = unsafe extern "system" fn(u32, *mut Option<IMFMediaBuffer>) -> HRESULT;
type CreateWriter = unsafe extern "system" fn(
    PCWSTR,
    *mut std::ffi::c_void,
    *mut std::ffi::c_void,
    *mut Option<IMFSinkWriter>,
) -> HRESULT;
type Startup = unsafe extern "system" fn(u32, u32) -> HRESULT;
type Shutdown = unsafe extern "system" fn() -> HRESULT;

struct Encoder {
    media_type: Create<IMFMediaType>,
    sample: Create<IMFSample>,
    buffer: CreateBuffer,
    writer: CreateWriter,
    shutdown: Shutdown,
    _writer_library: Owned<HMODULE>,
    _platform: Owned<HMODULE>,
}

impl Encoder {
    fn start() -> Result<Self> {
        unsafe {
            let platform = Owned::new(LoadLibraryExW(
                w!("mfplat.dll"),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?);
            let writer_library = Owned::new(LoadLibraryExW(
                w!("mfreadwrite.dll"),
                None,
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )?);
            // Signatures match the Windows SDK. Output interfaces use the
            // nullable, pointer-sized COM representation from windows-rs.
            macro_rules! function {
                ($lib:expr, $name:literal, $ty:ty) => {
                    std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(
                        GetProcAddress(*$lib, s!($name)).ok_or(E_FAIL)?,
                    )
                };
            }
            let startup = function!(platform, "MFStartup", Startup);
            let shutdown = function!(platform, "MFShutdown", Shutdown);
            let media_type = function!(platform, "MFCreateMediaType", Create<IMFMediaType>);
            let sample = function!(platform, "MFCreateSample", Create<IMFSample>);
            let buffer = function!(platform, "MFCreateMemoryBuffer", CreateBuffer);
            let writer = function!(writer_library, "MFCreateSinkWriterFromURL", CreateWriter);
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(error) = startup(MF_VERSION, MFSTARTUP_LITE).ok() {
                CoUninitialize();
                return Err(error);
            }
            Ok(Self {
                media_type,
                sample,
                buffer,
                writer,
                shutdown,
                _writer_library: writer_library,
                _platform: platform,
            })
        }
    }

    fn format(&self, width: u32, height: u32, output: bool) -> Result<IMFMediaType> {
        let pair = |a: u32, b: u32| (u64::from(a) << 32) | u64::from(b);
        unsafe {
            let mut value = None;
            (self.media_type)(&mut value).ok()?;
            let ty = value.ok_or(E_FAIL)?;
            ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            ty.SetUINT64(&MF_MT_FRAME_SIZE, pair(width, height))?;
            ty.SetUINT64(&MF_MT_FRAME_RATE, pair(25, 1))?;
            ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pair(1, 1))?;
            ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            if output {
                ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
                ty.SetUINT32(
                    &MF_MT_AVG_BITRATE,
                    (width * height * 8).clamp(400_000, 3_000_000),
                )?;
            } else {
                ty.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
                ty.SetUINT32(&MF_MT_DEFAULT_STRIDE, width * 4)?;
            }
            Ok(ty)
        }
    }

    fn frame(&self, pixels: &[u8], time: i64, duration: i64) -> Result<IMFSample> {
        unsafe {
            let mut buffer = None;
            (self.buffer)(pixels.len() as u32, &mut buffer).ok()?;
            let buffer = buffer.ok_or(E_FAIL)?;
            let mut data = ptr::null_mut();
            buffer.Lock(&mut data, None, None)?;
            ptr::copy_nonoverlapping(pixels.as_ptr(), data, pixels.len());
            buffer.Unlock()?;
            buffer.SetCurrentLength(pixels.len() as u32)?;
            let mut sample = None;
            (self.sample)(&mut sample).ok()?;
            let sample = sample.ok_or(E_FAIL)?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(time)?;
            sample.SetSampleDuration(duration)?;
            Ok(sample)
        }
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.shutdown)();
            CoUninitialize();
        }
    }
}

fn video_size(w: u32, h: u32) -> (u32, u32) {
    // H.264 needs even dimensions. Keep common picker sizes at native scale.
    let span = w.max(h).max(720);
    let edge = |n: u32| (n * 720 / span).max(64) & !1;
    (edge(w), edge(h))
}

/// Synchronous and thread-local. Always called from a background task.
pub(super) fn video(bytes: &[u8]) -> Result<tempfile::TempPath> {
    let decoder = GifDecoder::new(Cursor::new(bytes)).map_err(|_| E_INVALIDARG)?;
    let (w, h) = decoder.dimensions();
    let area = u64::from(w) * u64::from(h);
    if area == 0 || area > 16_000_000 {
        return Err(E_INVALIDARG.into());
    }
    let (width, height) = video_size(w, h);
    let path = tempfile::Builder::new()
        .prefix("HexNotch-")
        .suffix(".mp4")
        .tempfile()
        .map_err(windows::core::Error::from)?
        .into_temp_path();
    let encoder = Encoder::start()?;
    let url = HSTRING::from(path.as_os_str());
    let mut writer = None;
    let (writer, stream) = unsafe {
        (encoder.writer)(
            PCWSTR(url.as_ptr()),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut writer,
        )
        .ok()?;
        let writer = writer.ok_or(E_FAIL)?;
        let stream = writer.AddStream(&encoder.format(width, height, true)?)?;
        writer.SetInputMediaType(stream, &encoder.format(width, height, false)?, None)?;
        writer.BeginWriting()?;
        (writer, stream)
    };
    let mut time = 0;
    for (index, frame) in decoder.into_frames().enumerate() {
        // Bound work even on very highly compressed or malformed animations.
        if index >= 900 || (index as u64 + 1) * area > 240_000_000 {
            return Err(E_INVALIDARG.into());
        }
        let frame = frame.map_err(|_| E_INVALIDARG)?;
        let (numerator, denominator) = frame.delay().numer_denom_ms();
        let ms = numerator / denominator;
        let duration = i64::from(if ms < 20 { 100 } else { ms }) * 10_000;
        // The sink resamples at 25 fps, so a single extreme GIF delay can
        // otherwise generate thousands of duplicate video frames.
        if time + duration > 60 * 10_000_000 {
            return Err(E_INVALIDARG.into());
        }
        let mut pixels = frame.into_buffer();
        if (w, h) != (width, height) {
            pixels = image::imageops::resize(
                &pixels,
                width,
                height,
                image::imageops::FilterType::Triangle,
            );
        }
        for pixel in pixels.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        let sample = encoder.frame(&pixels, time, duration)?;
        unsafe { writer.WriteSample(stream, &sample)? };
        time += duration;
    }
    if time == 0 {
        return Err(E_INVALIDARG.into());
    }
    unsafe { writer.Finalize()? };
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_whatsapp_desktop_processes_use_video() {
        for name in [
            r"C:\Program Files\WindowsApps\5319275A.WhatsAppDesktop\WhatsApp.Root.exe",
            "whatsapp.EXE",
        ] {
            assert!(whatsapp_path(Path::new(name)));
        }
        for name in [
            "Discord.exe",
            "brave.exe",
            "msedgewebview2.exe",
            "NotWhatsApp.exe",
        ] {
            assert!(!whatsapp_path(Path::new(name)));
        }
    }

    #[test]
    #[ignore = "requires Windows Media Foundation H.264 encoder"]
    fn live_whatsapp_animation() {
        let mut bytes = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut bytes);
            for (r, delay) in [(245, 100), (15, 300), (110, 200)] {
                let image = image::RgbaImage::from_fn(161, 101, |_, y| {
                    image::Rgba([r, if y < 50 { 220 } else { 20 }, 10, 255])
                });
                enc.encode_frame(image::Frame::from_parts(
                    image,
                    0,
                    0,
                    image::Delay::from_numer_denom_ms(delay, 1),
                ))
                .unwrap();
            }
        }
        let path = video(&bytes).unwrap();
        let mp4 = std::fs::read(&path).unwrap();
        assert_eq!(&mp4[4..8], b"ftyp");
        assert!(mp4.windows(4).any(|x| x == b"avc1"));
        let name = path.to_path_buf();
        drop(path);
        assert!(!name.exists());
    }
}
