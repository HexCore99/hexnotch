use super::{
    LABELS, Monitor, Options, format_value,
    positioning::{Geometry, POSITION_RANGE, Positioning, move_window},
};
use windows::{
    Win32::{
        Foundation::{COLORREF, HWND, POINT, RECT, SIZE},
        Graphics::Gdi::*,
        UI::WindowsAndMessaging::*,
    },
    core::w,
};

pub(super) struct Overlay {
    hwnd: HWND,
    positioning: Option<Positioning>,
    last: Option<(Options, Monitor, Vec<String>)>,
}
fn premultiply(rgb: u32, alpha: u32) -> u32 {
    let c = |shift: u32| ((rgb >> shift) & 255) * alpha / 255;
    alpha << 24 | c(16) << 16 | c(8) << 8 | c(0)
}
impl Overlay {
    pub fn new() -> Option<Self> {
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST,
                w!("STATIC"),
                w!("HexNotch FPS meter"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }
        .ok()?;
        Some(Self {
            hwnd,
            positioning: Positioning::install(hwnd),
            last: None,
        })
    }
    pub fn take_position(&mut self) -> Option<[u32; 2]> {
        self.positioning.as_ref()?.take_position()
    }
    #[cfg(test)]
    pub(super) fn verify_position(&self, x: i32, y: i32) {
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(self.hwnd, &mut rect).unwrap();
            assert_eq!((rect.left, rect.top), (x, y));
            assert!(IsWindowVisible(self.hwnd).as_bool());
            assert_ne!(GetForegroundWindow(), self.hwnd);
            assert_ne!(
                WindowFromPoint(POINT {
                    x: x + 16,
                    y: y + 16
                }),
                self.hwnd
            );
        }
    }
    pub fn draw(&mut self, m: &Monitor, o: Options, values: &[Option<f64>; 12]) {
        if self.positioning.as_ref().is_some_and(Positioning::moving) {
            return;
        }
        let strings: Vec<_> = o.selected().map(|i| format_value(i, values[i])).collect();
        if self
            .last
            .as_ref()
            .is_some_and(|(prev, display, text)| *prev == o && display == m && strings == *text)
        {
            return;
        }
        let px = |v: f32| (v * m.scale).round() as i32;
        let width = f32::from(m.bounds.size.width);
        let (cell_width, row_height, value_offset) = if o.grouped && o.vertical_groups {
            (114., 23., 50.)
        } else {
            (134., 29., 70.)
        };
        let grid = o.layout(((width - 12.) / cell_width) as usize);
        let columns = grid.iter().map(Vec::len).max().unwrap_or(1);
        let size = SIZE {
            cx: px(12. + columns as f32 * cell_width),
            cy: px(12. + grid.len() as f32 * row_height),
        };
        let origin = POINT {
            x: px(m.bounds.origin.x.into()),
            y: px(m.bounds.origin.y.into()),
        };
        let travel = POINT {
            x: (px(width) - size.cx).max(0),
            y: (px(m.bounds.size.height.into()) - size.cy).max(0),
        };
        let position = o.position();
        let offset = |travel: i32, relative: u32| {
            let range = i64::from(POSITION_RANGE);
            ((i64::from(travel) * i64::from(relative) + range / 2) / range) as i32
        };
        let pos = POINT {
            x: origin.x + offset(travel.x, position[0]),
            y: origin.y + offset(travel.y, position[1]),
        };
        let geometry = Geometry {
            rect: RECT {
                left: pos.x,
                top: pos.y,
                right: pos.x + size.cx,
                bottom: pos.y + size.cy,
            },
            origin,
            travel,
            position,
        };
        if let Some((prev, display, text)) = &self.last
            && *display == *m
            && *text == strings
            && (Options {
                x: o.x,
                y: o.y,
                precise_position: o.precise_position,
                ..*prev
            }) == o
        {
            if move_window(self.hwnd, pos) {
                if let Some(input) = &self.positioning {
                    input.update_geometry(geometry);
                }
                self.last = Some((o, m.clone(), strings));
            }
            return;
        }
        // Draw glyphs in grayscale to produce an alpha mask without color fringes.
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        unsafe {
            let mut bits = std::ptr::null_mut();
            let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                return;
            };
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                let _ = DeleteObject(bitmap.into());
                return;
            }
            let old = SelectObject(dc, bitmap.into());
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: size.cx,
                    bottom: size.cy,
                },
                HBRUSH(GetStockObject(BLACK_BRUSH).0),
            );
            SetBkMode(dc, TRANSPARENT);
            SetTextColor(dc, COLORREF(0xffffff));
            let font = |height| {
                CreateFontW(
                    -px(height),
                    0,
                    0,
                    0,
                    600,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    0,
                    w!("Segoe UI"),
                )
            };
            let label = font(12.);
            let number = font(16.);
            let old_font = SelectObject(dc, label.into());
            let mut data = [""; LABELS.len()];
            for (i, value) in o.selected().zip(&strings) {
                data[i] = value;
            }
            for (row, indices) in grid.iter().enumerate() {
                let y = 6. + row as f32 * row_height;
                for (col, &metric) in indices.iter().enumerate() {
                    let Some(i) = metric else { continue };
                    let x = 6. + col as f32 * cell_width;
                    SelectObject(dc, label.into());
                    let _ = TextOutW(
                        dc,
                        px(x + 6.),
                        px(y + 6.),
                        &LABELS[i].encode_utf16().collect::<Vec<_>>(),
                    );
                    SelectObject(dc, number.into());
                    let _ = TextOutW(
                        dc,
                        px(x + value_offset),
                        px(y + 4.),
                        &data[i].encode_utf16().collect::<Vec<_>>(),
                    );
                }
            }
            let _ = GdiFlush();
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size.cx * size.cy) as usize);
            let width = size.cx as usize;
            let label_color = o.label_color();
            let mut tones = vec![0xffffff; width];
            for col in 0..columns {
                let x = 6. + col as f32 * cell_width;
                tones[px(x) as usize..px(x + value_offset - 4.) as usize].fill(label_color);
            }
            // Walk backwards so the previous scanline still holds the
            // original coverage for a one-pixel drop shadow.
            for i in (0..pixels.len()).rev() {
                let a = pixels[i] & 255;
                let shadow = if i >= width {
                    (pixels[i - width] & 255) * (255 - a) / 320
                } else {
                    0
                };
                pixels[i] = premultiply(tones[i % width], a) + (shadow << 24);
            }
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let result = UpdateLayeredWindow(
                self.hwnd,
                None,
                Some(&pos),
                Some(&size),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
            SelectObject(dc, old_font);
            SelectObject(dc, old);
            let _ = DeleteObject(label.into());
            let _ = DeleteObject(number.into());
            let _ = DeleteObject(bitmap.into());
            let _ = DeleteDC(dc);
            if result.is_ok() {
                // Updating values must not reorder this window over the notch.
                if !IsWindowVisible(self.hwnd).as_bool() {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
                    );
                }
                if let Some(input) = &self.positioning {
                    input.update_geometry(geometry);
                }
                self.last = Some((o, m.clone(), strings));
            }
        }
    }
}
impl Drop for Overlay {
    fn drop(&mut self) {
        drop(self.positioning.take());
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    use windows::Win32::UI::Input::KeyboardAndMouse::*;

    fn pump_input() {
        let until = Instant::now() + Duration::from_millis(120);
        while Instant::now() < until {
            let mut msg = MSG::default();
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    #[ignore = "interactive: uses the mouse and Ctrl on the Windows desktop"]
    fn live_vertical_overlay_drag() {
        let monitor = crate::windows::display::monitors()
            .into_iter()
            .find(|m| m.primary)
            .unwrap();
        let mut view = Overlay::new().unwrap();
        let mut options = Options {
            x: 20,
            y: 30,
            mask: 0xfff,
            grouped: true,
            vertical_groups: true,
            ..Options::default()
        };
        let values = [
            144., 137., 98., 6.9, 34., 92., 12.8, 6.4, 62., 54., 58., 31.,
        ]
        .map(Some);
        view.draw(&monitor, options, &values);
        pump_input();
        let mut rect = RECT::default();
        let mut cursor = POINT::default();
        unsafe {
            GetWindowRect(view.hwnd, &mut rect).unwrap();
            GetCursorPos(&mut cursor).unwrap();
        }
        view.verify_position(rect.left, rect.top);
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_LCONTROL,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let mouse = |flags, dx, dy| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let send = |input| unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
        let x = rect.left + 20;
        let y = rect.top + 20;
        let foreground = unsafe { GetForegroundWindow() };
        unsafe { SetCursorPos(x, y).unwrap() };
        let ctrl_down = send(key(KEYBD_EVENT_FLAGS(0)));
        pump_input();
        let left_down = send(mouse(MOUSEEVENTF_LEFTDOWN, 0, 0));
        pump_input();
        let steps = std::array::from_fn::<_, 3, _>(|_| {
            let sent = send(mouse(MOUSEEVENTF_MOVE, 10, 7));
            pump_input();
            let mut pointer = POINT::default();
            let mut bounds = RECT::default();
            let observed = unsafe {
                GetCursorPos(&mut pointer).and_then(|_| GetWindowRect(view.hwnd, &mut bounds))
            };
            (sent, observed, pointer, bounds)
        });
        let left_up = send(mouse(MOUSEEVENTF_LEFTUP, 0, 0));
        let ctrl_up = send(key(KEYEVENTF_KEYUP));
        pump_input();
        unsafe { SetCursorPos(cursor.x, cursor.y).unwrap() };
        assert_eq!([ctrl_down, left_down, left_up, ctrl_up], [1; 4]);
        let mut previous = POINT { x, y };
        for (sent, observed, pointer, bounds) in steps {
            assert_eq!(sent, 1);
            observed.unwrap();
            assert!(
                pointer.x > previous.x && pointer.y > previous.y,
                "relative mouse input did not advance the cursor: {previous:?} → {pointer:?}"
            );
            assert_eq!((bounds.left, bounds.top), (pointer.x - 20, pointer.y - 20));
            previous = pointer;
        }
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
        let (left, top) = (previous.x - 20, previous.y - 20);
        view.verify_position(left, top);
        options.set_position(view.take_position().unwrap());
        view.draw(&monitor, options, &values);
        view.verify_position(left, top);
    }
}
