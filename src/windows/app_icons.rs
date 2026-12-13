use ::image::RgbaImage;
use ::windows::{
    Win32::{
        Foundation::SIZE,
        Graphics::Gdi::{
            BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS,
            DeleteDC, DeleteObject, GetDIBits, GetObjectW, HBITMAP,
        },
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
            Registry::{HKEY_CLASSES_ROOT, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ, RegGetValueW},
        },
        UI::{
            Shell::{
                IShellItemImageFactory, SHCreateItemFromParsingName, SHDefExtractIconW,
                SIIGBF_ICONONLY,
            },
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    },
    core::{HSTRING, w},
};

use super::{notifications::browser_start_app_id, streams::read_local_image};

pub fn read_registered_icon(app_id: &str) -> Option<Vec<u8>> {
    if !valid_app_id(app_id) {
        return None;
    }

    // Desktop apps can register a logo for a notification identity of their own.
    let key = HSTRING::from(format!("AppUserModelId\\{app_id}"));
    let mut value = [0u16; 4096];
    let mut size = std::mem::size_of_val(&value) as u32;
    unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            &key,
            w!("IconUri"),
            RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ,
            None,
            Some(value.as_mut_ptr().cast()),
            Some(&mut size),
        )
        .ok()
        .ok()?;
    }
    let end = value.iter().position(|unit| *unit == 0)?;
    let path = String::from_utf16(&value[..end]).ok()?;
    read_local_image(&path, 1024 * 1024)
}

pub fn read_shell_icon(app_id: &str) -> Option<RgbaImage> {
    if !valid_app_id(app_id) {
        return None;
    }
    let app_id = browser_start_app_id(app_id).unwrap_or(app_id);
    read_shell_path_icon(&HSTRING::from(format!("shell:AppsFolder\\{app_id}")))
}

pub fn read_file_icon(path: &Path) -> Option<RgbaImage> {
    read_shell_path_icon(&HSTRING::from(path))
}

pub(super) fn read_icon_resource(path: &Path, index: i32) -> Option<RgbaImage> {
    let mut icon = HICON::default();
    unsafe {
        let result = SHDefExtractIconW(&HSTRING::from(path), index, 0, Some(&mut icon), None, 64);
        if result.is_err() || icon.is_invalid() {
            return None;
        }
        let mut info = ICONINFO::default();
        let result = GetIconInfo(icon, &mut info);
        let _ = DestroyIcon(icon);
        result.ok()?;
        let pixels = bitmap_pixels(info.hbmColor);
        let _ = DeleteObject(info.hbmColor.into());
        let _ = DeleteObject(info.hbmMask.into());
        pixels
    }
}

fn read_shell_path_icon(path: &HSTRING) -> Option<RgbaImage> {
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()? };
    let icon = shell_bitmap(path).and_then(|bitmap| {
        let pixels = bitmap_pixels(bitmap);
        unsafe {
            let _ = DeleteObject(bitmap.into());
        }
        pixels
    });
    unsafe { CoUninitialize() };
    icon
}

fn valid_app_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['\\', '/', ':', '\0'])
}

fn shell_bitmap(path: &HSTRING) -> Option<HBITMAP> {
    let item: IShellItemImageFactory = unsafe { SHCreateItemFromParsingName(path, None) }.ok()?;
    unsafe { item.GetImage(SIZE { cx: 64, cy: 64 }, SIIGBF_ICONONLY) }.ok()
}

fn bitmap_pixels(bitmap: HBITMAP) -> Option<RgbaImage> {
    let mut info = BITMAP::default();
    let size = std::mem::size_of::<BITMAP>() as i32;
    let read = unsafe { GetObjectW(bitmap.into(), size, Some((&mut info as *mut BITMAP).cast())) };
    let (width, height) = (info.bmWidth, info.bmHeight);
    if read != size || !(1..=256).contains(&width) || !(1..=256).contains(&height) {
        return None;
    }

    let mut format = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; (width * height * 4) as usize];
    let dc = unsafe { CreateCompatibleDC(None) };
    if dc.is_invalid() {
        return None;
    }
    let rows = unsafe {
        let rows = GetDIBits(
            dc,
            bitmap,
            0,
            height as u32,
            Some(pixels.as_mut_ptr().cast()),
            &mut format,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        rows
    };
    if rows != height {
        return None;
    }

    let has_alpha = pixels.chunks_exact(4).any(|pixel| pixel[3] != 0);
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        if !has_alpha {
            pixel[3] = 255;
        }
    }
    RgbaImage::from_raw(width as u32, height as u32, pixels)
}

#[cfg(test)]
mod tests {
    use super::read_file_icon;

    #[test]
    fn windows_provides_distinct_icons_for_a_file_and_folder() -> std::io::Result<()> {
        let directory = tempfile::tempdir()?;
        let file = directory.path().join("shelf-icon.rar");
        std::fs::write(&file, "icon fixture")?;

        let file_icon = read_file_icon(&file).expect("archive icon");
        let folder_icon = read_file_icon(directory.path()).expect("folder icon");
        assert!(file_icon.pixels().any(|pixel| pixel[3] > 0));
        assert!(folder_icon.pixels().any(|pixel| pixel[3] > 0));
        assert_ne!(file_icon, folder_icon);
        Ok(())
    }
}
use std::path::Path;
