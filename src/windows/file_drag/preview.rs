use ::windows::{
    Win32::{
        Foundation::{COLORREF, POINT, RECT, SIZE},
        Graphics::Gdi::*,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IDataObject},
        UI::Shell::{CLSID_DragDropHelper, IDragSourceHelper, SHDRAGIMAGE},
    },
    core::Result,
};

pub(super) fn attach(data: &IDataObject, label: &str) -> Result<()> {
    const W: i32 = 188;
    const H: i32 = 34;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: W,
            biHeight: -H,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut text: Vec<_> = label
        .chars()
        .take(80)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .encode_utf16()
        .collect();
    unsafe {
        let helper: IDragSourceHelper =
            CoCreateInstance(&CLSID_DragDropHelper, None, CLSCTX_INPROC_SERVER)?;
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            let _ = DeleteObject(bitmap.into());
            return Err(::windows::core::Error::from_win32());
        }
        let previous = SelectObject(dc, bitmap.into());
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), (W * H) as usize);
        pixels.fill(0x242429);
        SelectObject(dc, GetStockObject(DEFAULT_GUI_FONT));
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0xffffff));
        let mut rect = RECT {
            left: 11,
            top: 0,
            right: W - 10,
            bottom: H,
        };
        DrawTextW(
            dc,
            &mut text,
            &mut rect,
            DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
        );
        let _ = GdiFlush();
        SelectObject(dc, previous);
        let _ = DeleteDC(dc);
        // GDI clears alpha on text. Restore it and round the silhouette.
        for (i, pixel) in pixels.iter_mut().enumerate() {
            let x = i as i32 % W;
            let y = i as i32 / W;
            let dx = (8 - x.min(W - 1 - x)).max(0);
            let dy = (8 - y.min(H - 1 - y)).max(0);
            *pixel = if dx * dx + dy * dy > 64 {
                0
            } else {
                *pixel | 0xff000000
            };
        }
        let image = SHDRAGIMAGE {
            sizeDragImage: SIZE { cx: W, cy: H },
            ptOffset: POINT { x: -12, y: -15 },
            hbmpDragImage: bitmap,
            crColorKey: COLORREF(u32::MAX),
        };
        // On success the helper owns the bitmap.
        let result = helper.InitializeFromBitmap(&image, data);
        if result.is_err() {
            let _ = DeleteObject(bitmap.into());
        }
        result
    }
}
