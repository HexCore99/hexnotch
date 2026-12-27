use super::{Palette, TextInput};
use crate::ui::scrollbar::{GUTTER, thumb};
use gpui::{
    App, Bounds, DispatchPhase, Entity, MouseButton, MouseMoveEvent, MouseUpEvent, Pixels, Point,
    Window, fill, point, px, rgba, size,
};

#[derive(Clone, Copy)]
pub(super) struct Bar {
    pub track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    max: f32,
}

impl Bar {
    pub fn new(viewport: Bounds<Pixels>, content_height: Pixels, offset: Pixels) -> Option<Self> {
        let height = f32::from(viewport.size.height);
        let max = f32::from(content_height - viewport.size.height);
        if max <= 0. || height <= 0. {
            return None;
        }
        let (length, y) = thumb(height, max, -f32::from(offset));
        let track = Bounds::new(
            point(viewport.right() - px(GUTTER), viewport.top()),
            size(px(GUTTER), viewport.size.height),
        );
        Some(Self {
            track,
            thumb: Bounds::new(
                track.origin + point(px(0.), px(y)),
                size(px(GUTTER), px(length)),
            ),
            max,
        })
    }

    pub fn grab(self, position: Point<Pixels>) -> Option<f32> {
        self.track.contains(&position).then(|| {
            if self.thumb.contains(&position) {
                f32::from(position.y - self.thumb.top())
            } else {
                f32::from(self.thumb.size.height) / 2.
            }
        })
    }

    pub fn seek(self, y: Pixels, grab: f32) -> Pixels {
        let travel = f32::from(self.track.size.height - self.thumb.size.height);
        px(self.max * ((f32::from(y - self.track.top()) - grab) / travel.max(1.)).clamp(0., 1.))
    }

    pub fn paint(
        self,
        input: Entity<TextInput>,
        palette: Option<Palette>,
        window: &mut Window,
        cx: &mut App,
    ) {
        let over = self.track.contains(&window.mouse_position());
        let active = over || input.read(cx).scroll_drag.is_some();
        let width = if active { 5. } else { 3. };
        let rect = Bounds::new(
            self.thumb.origin + point(px((GUTTER - width) / 2.), px(0.)),
            size(px(width), self.thumb.size.height),
        );
        let color = palette.map_or(0xffffff65, |p| p.overlay(if active { 0xad } else { 0x65 }));
        window.paint_quad(fill(rect, rgba(color)).corner_radii(px(3.)));

        let moving = input.clone();
        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            if let Some(grab) = moving.read(cx).scroll_drag {
                moving.update(cx, |input, cx| {
                    if event.pressed_button == Some(MouseButton::Left) {
                        if let Some(bar) = input.scrollbar {
                            input.scroll_y = bar.seek(event.position.y, grab);
                        }
                        input.follow_caret = false;
                    } else {
                        input.scroll_drag = None;
                    }
                    cx.notify();
                });
                cx.stop_propagation();
            } else if over != self.track.contains(&event.position) {
                window.refresh();
            }
        });
        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture
                && event.button == MouseButton::Left
                && input.read(cx).scroll_drag.is_some()
            {
                input.update(cx, |input, cx| {
                    input.scroll_drag = None;
                    cx.notify();
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn overflow_thumb_tracks_the_document_and_clamps_drags() {
        let viewport = Bounds::new(point(px(10.), px(20.)), size(px(200.), px(100.)));
        assert!(Bar::new(viewport, px(100.), px(0.)).is_none());
        let top = Bar::new(viewport, px(1000.), px(0.)).unwrap();
        assert_eq!(top.thumb.top(), viewport.top());
        assert_eq!(top.seek(px(-100.), 0.), px(0.));
        assert_eq!(top.seek(px(1000.), 0.), px(900.));
        let bottom = Bar::new(viewport, px(1000.), px(900.)).unwrap();
        assert_eq!(bottom.thumb.bottom(), viewport.bottom());
        assert!(top.grab(point(px(30.), px(30.))).is_none());
        assert_eq!(top.grab(top.thumb.origin), Some(0.));
    }
}
