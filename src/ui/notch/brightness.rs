use super::*;

pub(in crate::ui) fn percentage(x: Pixels, bounds: Bounds<Pixels>) -> u8 {
    let width = f32::from(bounds.size.width);
    if width <= 0. {
        return 0;
    }
    ((f32::from(x - bounds.origin.x) / width).clamp(0., 1.) * 100.).round() as u8
}

impl Notch {
    pub(in crate::ui) fn brightness_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.brightness_hovered = hovered;
        cx.notify();
    }
    pub(in crate::ui) fn start_brightness_drag(
        &mut self,
        display: String,
        bounds: Bounds<Pixels>,
        x: Pixels,
        cx: &mut Context<Self>,
    ) {
        self.brightness_drag = Some((display, bounds));
        self.move_brightness_drag(x, false, cx);
    }
    pub(in crate::ui) fn move_brightness_drag(
        &mut self,
        x: Pixels,
        released: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((display, bounds)) = self.brightness_drag.clone() else {
            return;
        };
        let level = percentage(x, bounds);
        self.brightness_control.set(&display, level);
        let event = if display == "Brightness" {
            Status::Brightness(level)
        } else {
            Status::MonitorBrightness(display, level)
        };
        let now = Instant::now();
        self.status = Some((event, now + self.appearance.read(cx).animation.popup_time()));
        // Hide intermediate driver echoes until the final request has settled.
        self.brightness_pending = Some(now + Duration::from_millis(600));
        if released {
            self.brightness_drag = None;
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::percentage;
    use gpui::{Bounds, point, px, size};
    #[test]
    fn slider_uses_actual_bounds_and_clamps_outside_drag() {
        let bounds = Bounds::new(point(px(390.), px(7.)), size(px(154.), px(22.)));
        assert_eq!(percentage(px(390.), bounds), 0);
        assert_eq!(percentage(px(467.), bounds), 50);
        assert_eq!(percentage(px(544.), bounds), 100);
        assert_eq!(percentage(px(-100.), bounds), 0);
        assert_eq!(percentage(px(900.), bounds), 100);
    }
}
