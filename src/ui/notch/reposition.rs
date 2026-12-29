//! Moving the notch along the selected edge of its display with
//! Alt + drag. Esc cancels and returns it to where it was.
use super::*;
use crate::appearance::MAX_NOTCH_POSITION;
use crate::notch_geometry::notch_position;

/// Pointer travel before a press becomes a move, in logical pixels.
const THRESHOLD: f32 = 5.0;
/// The notch settles on the screen's center within this distance, in logical pixels.
const SNAP: f32 = 10.0;

/// A press on the notch. It becomes a move once the pointer travels along the edge.
#[derive(Clone, Copy)]
pub(super) struct Reposition {
    /// The pointer's position along the edge at the press, in logical screen pixels.
    start: f32,
    /// The pointer's distance from the resting notch's center at the press.
    grab: f32,
    /// The saved position at the press, restored if the move is cancelled.
    origin: f32,
    position: f32,
    moving: bool,
    /// Esc ended the move; the press lasts until release so it clicks nothing.
    cancelled: bool,
}

/// Matches the precision of the saved setting, so the notch doesn't shift on release.
fn quantize(position: f32) -> f32 {
    (position * MAX_NOTCH_POSITION as f32).round() / MAX_NOTCH_POSITION as f32
}

impl Notch {
    pub(super) fn repositioning(&self) -> bool {
        self.reposition.is_some_and(|press| press.moving)
    }

    /// A move is under way or was just cancelled, so its release is swallowed.
    pub(super) fn holding_reposition(&self) -> bool {
        self.reposition
            .is_some_and(|press| press.moving || press.cancelled)
    }

    /// The live position while the notch is moving, otherwise the saved one.
    pub(super) fn notch_position(&self, settings: &AppearanceSettings) -> f32 {
        self.reposition
            .filter(|press| press.moving)
            .map_or_else(|| settings.position(), |press| press.position)
    }

    /// The placement display and the pointer's position along the edge in its logical coordinates.
    fn pointer_axis(&self, settings: &AppearanceSettings) -> Option<(Bounds<Pixels>, f32)> {
        let monitor = self.placement_monitor(settings)?;
        let cursor = crate::windows::window::cursor_screen_position()?;
        Some((
            self.edge.screen(monitor.work_area),
            self.edge.axes((cursor.x, cursor.y)).0 as f32 / monitor.scale,
        ))
    }

    /// Alt + press starts a move, so ordinary clicks and drags never shift
    /// the notch. The resting notch moves from anywhere on it; an open panel
    /// moves from the header or the strip along its attached edge.
    pub(super) fn press_to_reposition(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !event.modifiers.alt
            || self.flyout.is_some()
            || self.shelf.gesture.is_some()
            || self.shelf.dragging
            || self.clipboard.gesture.is_some()
            || self.clipboard.dragging.is_some()
            || matches!(self.mode, Mode::Preview(_))
        {
            return;
        }
        let body = self.visible_bounds(window.viewport_size());
        let resting = matches!(self.mode, Mode::Compact | Mode::Collapsed);
        let offset = event.position - body.origin;
        let depth = match self.edge {
            Edge::Top => offset.y,
            Edge::Bottom => body.size.height - offset.y,
            Edge::Left => offset.x,
            Edge::Right => body.size.width - offset.x,
        };
        if !resting && offset.y >= px(FOOTER_HEIGHT) && depth >= px(FOOTER_HEIGHT) {
            return;
        }
        let settings = self.appearance.read(cx);
        let Some((screen, x)) = self.pointer_axis(settings) else {
            return;
        };
        let position = settings.position();
        let center = notch_center(screen, settings.resting_span(), position);
        self.reposition = Some(Reposition {
            start: x,
            grab: x - f32::from(center),
            origin: position,
            position,
            moving: false,
            cancelled: false,
        });
        cx.notify();
    }

    /// Follows the pointer each frame while the button is held. Polling keeps
    /// the move going when the pointer leaves the narrow notch window.
    pub(super) fn update_reposition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut press) = self.reposition else {
            return;
        };
        if !file_drag::left_button_pressed() {
            self.finish_reposition(window, cx);
            return;
        }
        window.request_animation_frame();
        if press.cancelled {
            return;
        }
        if press.moving && file_drag::escape_pressed() {
            self.cancel_reposition(window, cx);
            return;
        }
        let settings = self.appearance.read(cx);
        let span = settings.resting_span();
        let Some((screen, x)) = self.pointer_axis(settings) else {
            return;
        };
        let started = !press.moving;
        if started {
            if (x - press.start).abs() < THRESHOLD {
                return;
            }
            press.moving = true;
            // Shrink to the resting notch so it can follow the pointer closely.
            self.hovered = false;
            self.hover_timer = None;
            self.keyboard_open = false;
            self.suppress_hover = true;
            self.set_mode(self.hover_mode(), cx);
        }
        let middle = screen.origin.x + screen.size.width / 2.0;
        let center = px(x - press.grab);
        let center = if (center - middle).abs() < px(SNAP) {
            middle
        } else {
            center
        };
        let position = quantize(notch_position(screen, span, center));
        let changed = started || position != press.position;
        press.position = position;
        self.reposition = Some(press);
        if changed {
            // The first move also widens the surface for the start guide.
            self.sync_placement(window, cx);
        }
    }

    fn finish_reposition(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(press) = self.reposition else {
            return;
        };
        if press.cancelled {
            self.reposition = None;
            cx.notify();
            return;
        }
        if press.moving {
            let value = (press.position * MAX_NOTCH_POSITION as f32).round() as u32;
            if let Err(error) = crate::ui::settings::update_settings(
                &self.appearance,
                |settings| settings.notch_position = value,
                cx,
            ) {
                crate::diagnostic_error!("Failed to save the notch position: {error}");
            }
            // Stay closed until the pointer leaves, like other dismissals.
            self.suppress_hover = true;
        }
        self.reposition = None;
        // Return the surface to its usual width, even when the position is unchanged.
        if press.moving {
            self.sync_placement(window, cx);
        }
        cx.notify();
    }

    /// Puts the notch back where the move began without saving. The button
    /// is still down, so the press stays until release to swallow it.
    fn cancel_reposition(&mut self, window: &Window, cx: &mut Context<Self>) {
        let Some(press) = self.reposition.as_mut() else {
            return;
        };
        press.position = press.origin;
        press.moving = false;
        press.cancelled = true;
        self.suppress_hover = true;
        self.sync_placement(window, cx);
        cx.notify();
    }

    /// Where the resting notch sat before the move began, in the coordinates
    /// of a surface this wide. Shown only while the notch moves.
    pub(super) fn start_guide(
        &self,
        surface: Size<Pixels>,
        settings: &AppearanceSettings,
    ) -> Option<Bounds<Pixels>> {
        let surface_width = self.edge.dimensions(surface).width;
        let press = self.reposition.filter(|press| press.moving)?;
        let placement = self.placement.get()?;
        let (width, height) = if self.always_minimal {
            COLLAPSED_SIZE
        } else {
            self.compact_size
        };
        let center = notch_center(placement.screen, settings.resting_span(), press.origin);
        let left = center - placement.surface_left(surface_width) - px(width / 2.0);
        (left >= px(0.0) && left + px(width) <= surface_width).then(|| {
            self.edge.on_surface(
                surface,
                Bounds::new(point(left, px(0.0)), size(px(width), px(height))),
            )
        })
    }

    /// A faint outline of the notch where the move began, beneath the moving notch.
    pub(super) fn start_outline(
        &self,
        surface: Size<Pixels>,
        settings: &AppearanceSettings,
    ) -> Option<Div> {
        let bounds = self.start_guide(surface, settings)?;
        let layout = settings.layout;
        let radius = px((layout.closed_corners as f32)
            .min(f32::from(self.edge.dimensions(bounds.size).height) / 2.0));
        let fill = self.palette.fill() & 0xffff_ff00;
        Some(
            div()
                .absolute()
                .left(bounds.origin.x)
                .top(bounds.origin.y)
                .w(bounds.size.width)
                .h(bounds.size.height)
                .bg(rgba(fill | 0x59))
                .border_1()
                .border_color(rgba((self.palette.ink() << 8) | 0x80))
                .map(|d| round_notch(d, radius, self.edge, layout.floating)),
        )
    }

    /// Ends a move on release and keeps that release from clicking whatever
    /// lies under the pointer.
    pub(super) fn reposition_release(cx: &Context<Self>) -> impl IntoElement {
        let release = cx.listener(|notch, event: &MouseUpEvent, window, cx| {
            if event.button == MouseButton::Left && notch.holding_reposition() {
                notch.finish_reposition(window, cx);
                cx.stop_propagation();
            }
        });
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        release(event, window, cx);
                    }
                });
            },
        )
        .absolute()
        .size(px(0.0))
    }
}

#[cfg(test)]
mod tests {
    use super::quantize;

    #[test]
    fn live_positions_match_the_saved_precision() {
        assert_eq!(quantize(0.0), 0.0);
        assert_eq!(quantize(1.0), 1.0);
        assert_eq!(quantize(0.12345), 0.123);
        assert_eq!(quantize(0.5004), 0.5);
    }
}
