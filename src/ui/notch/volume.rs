use super::*;

impl Notch {
    pub(in crate::ui) fn volume_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.volume_hovered = hovered;
        cx.notify();
    }

    pub(in crate::ui) fn start_volume_drag(
        &mut self,
        bounds: Bounds<Pixels>,
        x: Pixels,
        cx: &mut Context<Self>,
    ) {
        let Some(device) = self.volume_feedback.device_id().map(str::to_owned) else {
            return;
        };
        self.volume_drag = Some((device, bounds));
        self.move_volume_drag(x, false, cx);
    }

    pub(in crate::ui) fn move_volume_drag(
        &mut self,
        x: Pixels,
        released: bool,
        cx: &mut Context<Self>,
    ) {
        let Some((device, bounds)) = self.volume_drag.as_ref() else {
            return;
        };
        if self.volume_feedback.device_id() != Some(device.as_str()) {
            self.volume_drag = None;
            return;
        }
        let percent = super::brightness::percentage(x, *bounds);
        if let Some(device) = self.volume_feedback.drag_level(percent, Instant::now()) {
            // The audio loop takes only the latest request on its next sample.
            self.volume_request = Some((device, percent));
        }
        if released {
            self.volume_drag = None;
        }
        cx.notify();
    }
}
