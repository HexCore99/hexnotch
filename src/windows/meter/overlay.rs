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
    fonts: Option<NativeFonts>,
}
fn premultiply(rgb: u32, alpha: u32) -> u32 {
    let c = |shift: u32| ((rgb >> shift) & 255) * alpha / 255;
    alpha << 24 | c(16) << 16 | c(8) << 8 | c(0)
}
// Composite label coverage and its shadow with the selected opacity. Numeric
// readings use 100% so lowering label opacity never hides the measurements.
fn label_pixel(color: u32, coverage: u32, above: u32, opacity: u32) -> u32 {
    let opacity = opacity.min(100);
    let alpha = (coverage * opacity + 50) / 100;
    let shadow = ((above * opacity + 50) / 100) * (255 - alpha) / 320;
    premultiply(color, alpha) + (shadow << 24)
}

struct NativeFonts {
    key: (super::fonts::FontFamily, u32, u32, u32, u32),
    dc: HDC,
    label: HFONT,
    number: HFONT,
    raster: Option<super::text::TextRaster>,
    label_height: i32,
    number_height: i32,
}
#[derive(Clone, Copy)]
struct TextLayout {
    cell: i32,
    row: i32,
    offset: i32,
}
impl NativeFonts {
    fn new(o: Options, scale: f32) -> Option<Self> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            if dc.is_invalid() {
                return None;
            }
            let font = |height: f32| {
                CreateFontW(
                    -(height * scale).round() as i32,
                    0,
                    0,
                    0,
                    o.text_weight() as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    ANTIALIASED_QUALITY,
                    0,
                    o.font_family.wide(),
                )
            };
            let label = font(o.text_size() as f32 * 0.75);
            let number = font(o.text_size() as f32);
            if label.is_invalid() || number.is_invalid() {
                let _ = DeleteObject(label.into());
                let _ = DeleteObject(number.into());
                let _ = DeleteDC(dc);
                return None;
            }
            let height = |font: HFONT| {
                let old = SelectObject(dc, font.into());
                let mut metric = TEXTMETRICW::default();
                let _ = GetTextMetricsW(dc, &mut metric);
                SelectObject(dc, old);
                metric.tmHeight + metric.tmExternalLeading
            };
            let raster = super::text::TextRaster::new(
                dc,
                number,
                o.text_size() as f32 * scale,
                o.text_weight(),
            )
            .inspect_err(|error| {
                crate::diagnostic_error!("Couldn’t initialize smooth FPS text: {error}")
            })
            .ok();
            let label_height = raster
                .as_ref()
                .and_then(|raster| raster.metrics(true, "Mg").ok())
                .map_or_else(|| height(label), |(_, h)| h);
            let number_height = raster
                .as_ref()
                .and_then(|raster| raster.metrics(false, "Mg").ok())
                .map_or_else(|| height(number), |(_, h)| h);
            Some(Self {
                key: (
                    o.font_family,
                    o.text_size(),
                    o.text_weight(),
                    scale.to_bits(),
                    o.font_revision,
                ),
                dc,
                label,
                number,
                raster,
                label_height,
                number_height,
            })
        }
    }
    fn width(&self, font: HFONT, text: &str) -> i32 {
        if let Some(width) = self
            .raster
            .as_ref()
            .and_then(|raster| raster.metrics(font == self.label, text).ok())
            .map(|(w, _)| w)
        {
            return width;
        }
        unsafe {
            let old = SelectObject(self.dc, font.into());
            let mut size = SIZE::default();
            let _ =
                GetTextExtentPoint32W(self.dc, &text.encode_utf16().collect::<Vec<_>>(), &mut size);
            SelectObject(self.dc, old);
            size.cx
        }
    }
    fn layout(&self, o: Options, strings: &[String], scale: f32) -> TextLayout {
        let px = |value: f32| (value * scale).round() as i32;
        let reserve = [
            "9999",
            "9999",
            "9999",
            "999.9ms",
            "100%",
            "100%",
            "999.9 GiB",
            "999.9 GiB",
            "199 °C",
            "199 °C",
            "999 W",
            "999 W",
        ];
        let mut label = 0;
        let mut number = 0;
        for (index, value) in o.selected().zip(strings) {
            label = label.max(self.width(self.label, o.label(index)));
            number = number
                .max(self.width(self.number, value))
                .max(self.width(self.number, reserve[index]));
        }
        let factor = o.text_size() as f32 / 16.;
        let vertical = o.grouped && o.vertical_groups;
        let offset = (label + px(12.)).max(px(if vertical { 50. } else { 70. } * factor));
        TextLayout {
            offset,
            cell: (offset + number + px(12.)).max(px(if vertical { 114. } else { 134. } * factor)),
            row: (self.label_height.max(self.number_height) + px(10.)).max(px(if vertical {
                23.
            } else {
                29.
            } * factor)),
        }
    }
}
impl Drop for NativeFonts {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.dc);
            let _ = DeleteObject(self.label.into());
            let _ = DeleteObject(self.number.into());
        }
    }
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
            fonts: None,
            positioning: Positioning::install(hwnd),
            last: None,
        })
    }
    pub fn take_position(&mut self) -> Option<[u32; 2]> {
        self.positioning.as_ref()?.take_position()
    }
    // A game can promote its window after our first draw, including while
    // the readings are unchanged. Restore only the order relative to the game.
    pub(super) fn keep_above_game(&self, game: HWND) {
        unsafe {
            if GetWindowLongW(game, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 == 0
                || !super::positioning::is_above(game, self.hwnd)
            {
                return;
            }
            let after = GetWindow(game, GW_HWNDPREV).unwrap_or(HWND_TOPMOST);
            let _ = SetWindowPos(
                self.hwnd,
                Some(after),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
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
        let key = (
            o.font_family,
            o.text_size(),
            o.text_weight(),
            m.scale.to_bits(),
            o.font_revision,
        );
        if self.fonts.as_ref().is_none_or(|fonts| fonts.key != key) {
            self.fonts.take();
            self.fonts = NativeFonts::new(o, m.scale);
        }
        let Some(fonts) = &self.fonts else {
            return;
        };
        let TextLayout {
            cell: cell_width,
            row: row_height,
            offset: value_offset,
        } = fonts.layout(o, &strings, m.scale);
        let padding = px(6.);
        let grid = o.layout(((px(width) - 2 * padding).max(1) / cell_width.max(1)).max(1) as usize);
        let columns = grid.iter().map(Vec::len).max().unwrap_or(1);
        let size = SIZE {
            cx: 2 * padding + columns as i32 * cell_width,
            cy: 2 * padding + grid.len() as i32 * row_height,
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
            let label = fonts.label;
            let number = fonts.number;
            let old_font = SelectObject(dc, label.into());
            let mut data = [""; LABELS.len()];
            for (i, value) in o.selected().zip(&strings) {
                data[i] = value;
            }
            let labels: [&str; LABELS.len()] = std::array::from_fn(|index| o.label(index));
            let runs: Vec<_> = grid
                .iter()
                .enumerate()
                .flat_map(|(row, indices)| {
                    indices
                        .iter()
                        .enumerate()
                        .filter_map(|(col, metric)| metric.map(|i| (col, i)))
                        .flat_map(move |(col, i)| {
                            let y = padding + row as i32 * row_height;
                            let x = padding + col as i32 * cell_width;
                            [
                                (
                                    true,
                                    labels[i],
                                    x + padding,
                                    y + (row_height - fonts.label_height) / 2,
                                ),
                                (
                                    false,
                                    data[i],
                                    x + value_offset,
                                    y + (row_height - fonts.number_height) / 2,
                                ),
                            ]
                        })
                })
                .collect();
            let smoothed = fonts
                .raster
                .as_ref()
                .is_some_and(|raster| raster.paint(dc, size, &runs).is_ok());
            if !smoothed {
                for (row, indices) in grid.iter().enumerate() {
                    let y = padding + row as i32 * row_height;
                    for (col, &metric) in indices.iter().enumerate() {
                        let Some(i) = metric else { continue };
                        let x = padding + col as i32 * cell_width;
                        SelectObject(dc, label.into());
                        let _ = TextOutW(
                            dc,
                            x + padding,
                            y + (row_height - fonts.label_height) / 2,
                            &o.label(i).encode_utf16().collect::<Vec<_>>(),
                        );
                        SelectObject(dc, number.into());
                        let _ = TextOutW(
                            dc,
                            x + value_offset,
                            y + (row_height - fonts.number_height) / 2,
                            &data[i].encode_utf16().collect::<Vec<_>>(),
                        );
                    }
                }
            }
            let _ = GdiFlush();
            let pixels =
                std::slice::from_raw_parts_mut(bits.cast::<u32>(), (size.cx * size.cy) as usize);
            let width = size.cx as usize;
            let label_color = o.label_color();
            let mut tones = vec![0xffffff; width];
            let mut opacities = vec![100; width];
            for col in 0..columns {
                let x = padding + col as i32 * cell_width;
                let range = x as usize..(x + value_offset - px(4.)) as usize;
                tones[range.clone()].fill(label_color);
                opacities[range].fill(o.label_opacity.min(100));
            }
            // Walk backwards so the previous scanline still holds the
            // original coverage for a one-pixel drop shadow.
            for i in (0..pixels.len()).rev() {
                let above = if i >= width {
                    pixels[i - width] & 255
                } else {
                    0
                };
                pixels[i] = label_pixel(
                    tones[i % width],
                    pixels[i] & 255,
                    above,
                    opacities[i % width],
                );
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

    #[test]
    #[ignore = "requires an interactive Windows desktop"]
    fn game_promoted_after_draw_does_not_cover_meter_or_steal_focus() {
        use super::super::positioning::is_above;
        let monitor = crate::windows::display::monitors()
            .into_iter()
            .find(|m| m.primary)
            .unwrap();
        let foreground = unsafe { GetForegroundWindow() };
        let mut view = Overlay::new().unwrap();
        view.draw(&monitor, Options::default(), &[None; 12]);
        // Simulate a borderless game switching into the topmost band.
        let game = unsafe {
            CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("STATIC"),
                w!("Game window test"),
                WS_POPUP,
                -30000,
                -30000,
                64,
                64,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        unsafe {
            SetWindowPos(
                game,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
            )
            .unwrap();
        }
        assert!(is_above(game, view.hwnd));
        view.keep_above_game(game);
        assert!(is_above(view.hwnd, game));
        unsafe { DestroyWindow(game).unwrap() };
        assert_eq!(unsafe { GetForegroundWindow() }, foreground);
    }

    #[test]
    fn native_layout_measures_custom_names_and_full_memory_units() {
        let mut options = Options {
            font_size: 32,
            mask: 0xfff,
            ..Default::default()
        };
        options.set_label(8, "CPU temperature (socket)").unwrap();
        let values: Vec<_> = options
            .selected()
            .map(|index| format_value(index, Some(64.)))
            .collect();
        let fonts = NativeFonts::new(options, 1.5).unwrap();
        let layout = fonts.layout(options, &values, 1.5);
        assert!(layout.offset >= fonts.width(fonts.label, options.label(8)) + 9);
        assert!(layout.cell >= layout.offset + fonts.width(fonts.number, "64.0 GiB"));
    }

    #[test]
    fn native_font_layout_reserves_glyph_widths_at_each_size_weight_and_scale() {
        let samples: Vec<_> = [
            "144", "137", "98", "6.9ms", "100%", "100%", "17.1 GiB", "2.0 GiB", "90 °C", "70 °C",
            "100 W", "100 W",
        ]
        .map(str::to_owned)
        .into();
        for name in ["Segoe UI", "Consolas", "Arial"] {
            for scale in [1., 1.5, 2.] {
                for size in [10, 16, 32] {
                    for weight in [100, 400, 900] {
                        let options = Options {
                            font_family: super::super::fonts::FontFamily::new(name).unwrap(),
                            font_size: size,
                            font_weight: weight,
                            mask: 0xfff,
                            grouped: true,
                            vertical_groups: true,
                            ..Default::default()
                        };
                        let fonts = NativeFonts::new(options, scale).unwrap();
                        let layout = fonts.layout(options, &samples, scale);
                        assert!(layout.row >= fonts.number_height);
                        for (index, value) in options.selected().zip(&samples) {
                            assert!(
                                layout.offset
                                    >= fonts.width(fonts.label, LABELS[index])
                                        + (6. * scale) as i32
                            );
                            assert!(
                                layout.cell >= layout.offset + fonts.width(fonts.number, value)
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn label_opacity_scales_text_and_shadow_with_premultiplied_alpha() {
        for coverage in [0, 60, 128, 255] {
            for above in [0, 100, 255] {
                let original =
                    premultiply(0x69efca, coverage) + ((above * (255 - coverage) / 320) << 24);
                assert_eq!(label_pixel(0x69efca, coverage, above, 100), original);
                assert_eq!(label_pixel(0x69efca, coverage, above, 0), 0);
            }
        }
        assert_eq!(
            label_pixel(0xffffff, 255, 0, 50),
            premultiply(0xffffff, 128)
        );
    }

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
