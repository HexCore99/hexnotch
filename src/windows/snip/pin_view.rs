use std::ffi::c_void;
use windows::Win32::{
    Foundation::{HWND, POINT, RECT, SIZE},
    Graphics::Gdi::{BeginPaint, EndPaint, HDC, PAINTSTRUCT},
    UI::Controls::{BPBF_COMPATIBLEBITMAP, BeginBufferedPaint, EndBufferedPaint},
};

// Shared by the native pinned window and its Rust viewport.
#[repr(C)]
pub(super) struct PinView {
    zoom: f32,
    center_x: f32,
    center_y: f32,
}

impl PinView {
    fn dimensions(&self, client: RECT, source: SIZE) -> (f32, f32) {
        let fit = ((client.right - client.left) as f32 / source.cx as f32)
            .min((client.bottom - client.top) as f32 / source.cy as f32);
        let scale = fit * self.zoom;
        (source.cx as f32 * scale, source.cy as f32 * scale)
    }

    fn placement(&self, client: RECT, source: SIZE) -> (f32, f32, f32, f32) {
        let (width, height) = self.dimensions(client, source);
        let offset = |start: i32, end: i32, extent: f32, center: f32| {
            let available = (end - start) as f32;
            let centered = (available - extent) * 0.5;
            start as f32
                + if extent > available {
                    (available * 0.5 - center * extent).clamp(available - extent, 0.)
                } else {
                    centered
                }
        };
        (
            offset(client.left, client.right, width, self.center_x),
            offset(client.top, client.bottom, height, self.center_y),
            width,
            height,
        )
    }

    fn zoom_at(&mut self, client: RECT, source: SIZE, focus: POINT, steps: f32) -> bool {
        let zoom = (self.zoom * 1.15_f32.powf(steps)).clamp(0.08, 6.);
        if self.zoom == zoom || client.right <= client.left || client.bottom <= client.top {
            return false;
        }
        let (x, y, width, height) = self.placement(client, source);
        self.zoom = zoom;
        let (next_width, next_height) = self.dimensions(client, source);
        let center = |start: i32, end: i32, at: i32, origin: f32, size: f32, next: f32| {
            let available = (end - start) as f32;
            if next <= available {
                return 0.5;
            }
            let at = at.clamp(start, end) as f32;
            let image_point = ((at - origin) / size).clamp(0., 1.);
            let half = available * 0.5 / next;
            (image_point + (start as f32 + available * 0.5 - at) / next).clamp(half, 1. - half)
        };
        self.center_x = center(client.left, client.right, focus.x, x, width, next_width);
        self.center_y = center(client.top, client.bottom, focus.y, y, height, next_height);
        true
    }
}

// The window owns this value and uses it only on the capture thread.
#[unsafe(no_mangle)]
extern "C" fn hexnotch_pin_zoom(
    view: &mut PinView,
    client: RECT,
    source: SIZE,
    focus: POINT,
    steps: f32,
) -> bool {
    view.zoom_at(client, source, focus, steps)
}

#[unsafe(no_mangle)]
extern "C" fn hexnotch_pin_image_rect(view: &PinView, client: RECT, source: SIZE) -> RECT {
    let (x, y, width, height) = view.placement(client, source);
    let left = x.round() as i32;
    let top = y.round() as i32;
    RECT {
        left,
        top,
        right: ((x + width).round() as i32).max(left + 1),
        bottom: ((y + height).round() as i32).max(top + 1),
    }
}

// The callback draws the whole scene into the current paint surface. Its C++
// entry point catches exceptions so they cannot unwind through this function.
#[unsafe(no_mangle)]
unsafe extern "C" fn hexnotch_pin_paint(
    window: HWND,
    context: *const c_void,
    draw: unsafe extern "C" fn(*const c_void, HDC) -> bool,
) {
    unsafe {
        let mut paint = PAINTSTRUCT::default();
        let dc = BeginPaint(window, &mut paint);
        let dirty = paint.rcPaint;
        if !dc.is_invalid() && dirty.right > dirty.left && dirty.bottom > dirty.top {
            let mut frame = HDC::default();
            let buffer = BeginBufferedPaint(dc, &dirty, BPBF_COMPATIBLEBITMAP, None, &mut frame);
            if buffer == 0 {
                draw(context, dc);
            } else {
                let complete = draw(context, frame);
                let _ = EndBufferedPaint(buffer, complete);
            }
        }
        let _ = EndPaint(window, &paint);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wheel_zoom_keeps_the_image_point_under_the_cursor() {
        let mut view = PinView {
            zoom: 1.,
            center_x: 0.5,
            center_y: 0.5,
        };
        let client = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        let source = SIZE { cx: 800, cy: 600 };
        let focus = POINT { x: 200, y: 420 };
        assert!(view.zoom_at(client, source, focus, 4.));
        let (x, y, width, height) = view.placement(client, source);
        assert!((x + width * 0.25 - 200.).abs() < 0.01);
        assert!((y + height * 0.7 - 420.).abs() < 0.01);
        assert!(view.zoom_at(client, source, focus, -6.));
        let destination = hexnotch_pin_image_rect(&view, client, source);
        assert!(destination.left > client.left && destination.top > client.top);
        assert_eq!(destination.left, client.right - destination.right);
        assert_eq!(destination.top, client.bottom - destination.bottom);
    }
}
