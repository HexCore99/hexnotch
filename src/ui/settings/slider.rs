use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc};

#[derive(Clone, Copy)]
pub(super) struct Drag {
    pub row: usize,
    left: Pixels,
    width: Pixels,
    pub value: u32,
}

impl Drag {
    fn at<S: SliderPage>(&self, x: Pixels) -> u32 {
        let (min, max) = S::range(self.row);
        let raw = min
            + ((max - min) as f32
                * (f32::from(x - self.left) / f32::from(self.width).max(1.)).clamp(0., 1.))
            .round() as u32;
        S::clamp_value(
            self.row,
            ((raw + S::STEP / 2) / S::STEP * S::STEP).clamp(min, max),
        )
    }
}

pub(super) trait SliderPage: Sized + 'static {
    const ROWS: &'static [(&'static str, u32, u32)];
    const TRACK: f32 = 194.;
    const STEP: u32 = 1;
    const UNIT: &'static str = "px";
    fn unit(_row: usize) -> &'static str {
        Self::UNIT
    }
    fn drag(&mut self) -> &mut Option<Drag>;
    fn commit(&mut self, row: usize, value: u32, cx: &mut Context<Self>);
    fn range(row: usize) -> (u32, u32) {
        let (_, min, max) = Self::ROWS[row];
        (min, max)
    }
    fn clamp_value(_row: usize, value: u32) -> u32 {
        value
    }
    fn preview(&mut self, _row: usize, _value: u32, _cx: &mut Context<Self>) {}
    fn track_drag(cx: &Context<Self>) -> impl IntoElement {
        let motion = cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            let mut changed = None;
            if let Some(drag) = this.drag().as_mut() {
                if event.pressed_button == Some(MouseButton::Left) {
                    let value = drag.at::<Self>(event.position.x);
                    if value != drag.value {
                        drag.value = value;
                        changed = Some((drag.row, value));
                    }
                } else {
                    *this.drag() = None;
                }
                cx.notify();
            }
            if let Some((row, value)) = changed {
                this.preview(row, value, cx);
            }
        });
        let release = cx.listener(|this, event: &MouseUpEvent, _, cx| {
            if event.button == MouseButton::Left
                && let Some(drag) = this.drag().take()
            {
                this.commit(drag.row, drag.at::<Self>(event.position.x), cx);
            }
        });
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, p, w, c| {
                    if p == DispatchPhase::Capture {
                        motion(e, w, c)
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, p, w, c| {
                    if p == DispatchPhase::Capture {
                        release(e, w, c)
                    }
                });
            },
        )
        .absolute()
        .size(px(0.))
    }

    fn slider(row: usize, value: u32, enabled: bool, accent: u32, cx: &Context<Self>) -> Div {
        let (name, _, _) = Self::ROWS[row];
        row_box()
            .h(px(46.))
            .opacity(if enabled { 1. } else { 0.48 })
            .child(div().flex_1().child(name))
            .child(div().text_color(rgb(0xc6c6cd)).mr(px(16.)).child(
                if Self::unit(row).is_empty() {
                    value.to_string()
                } else {
                    format!("{value} {}", Self::unit(row))
                },
            ))
            .child(Self::slider_track(row, value, enabled, accent, cx).mr(px(5.)))
    }

    fn slider_track(row: usize, value: u32, enabled: bool, accent: u32, cx: &Context<Self>) -> Div {
        let (min, max) = Self::range(row);
        let fraction = (value.clamp(min, max) - min) as f32 / (max - min) as f32;
        let start = Rc::new(Cell::new((px(0.), px(Self::TRACK))));
        let left = start.clone();
        div()
            .relative()
            .h(px(28.))
            .w(px(Self::TRACK))
            .flex_none()
            .child(
                div()
                    .absolute()
                    .top(px(12.))
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(0x505056))
                    .child(
                        div()
                            .w(relative(fraction))
                            .h_full()
                            .rounded_full()
                            .bg(rgb(accent)),
                    ),
            )
            .child(
                canvas(
                    move |bounds, w, cx| {
                        start.set((bounds.origin.x, bounds.size.width));
                        let state = w.use_keyed_state(("slider-thumb", row), cx, |_, _| {
                            Cell::new((fraction, None::<std::time::Instant>))
                        });
                        let cell = state.read(cx);
                        let (previous, mut changed) = cell.get();
                        if fraction != previous {
                            changed = (!cx.reduce_motion()).then(std::time::Instant::now);
                            cell.set((fraction, changed));
                        }
                        let mut radius = 6.;
                        if let Some(start) = changed
                            && !cx.reduce_motion()
                        {
                            let t = start.elapsed().as_secs_f32() / 0.24;
                            if t < 1. {
                                radius += 2. * (1. - t).powi(2);
                                w.request_animation_frame();
                            }
                        }
                        let center = bounds.origin
                            + point(bounds.size.width * fraction, bounds.size.height / 2.);
                        let r = px(radius);
                        Bounds::new(center - point(r, r), size(r * 2., r * 2.))
                    },
                    |_, thumb, w, _| {
                        w.paint_quad(fill(thumb, rgb(0xffffff)).corner_radii(px(8.)));
                    },
                )
                .absolute()
                .inset_0(),
            )
            .when(enabled, |track| {
                track.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        let mut drag = Drag {
                            row,
                            left: left.get().0,
                            width: left.get().1,
                            value,
                        };
                        drag.value = drag.at::<Self>(event.position.x);
                        *this.drag() = Some(drag);
                        this.preview(row, drag.value, cx);
                        cx.notify();
                    }),
                )
            })
    }
}

pub(super) fn row_box() -> Div {
    div().flex_none().flex().items_center().px(px(12.))
}

#[cfg(test)]
mod tests {
    use super::{Drag, SliderPage};
    use gpui::px;
    #[test]
    fn meter_typography_sliders_use_pixels_and_snap_to_font_weights() {
        use crate::ui::settings::meter::MeterPage;
        let weight = Drag {
            row: 3,
            left: px(0.),
            width: px(MeterPage::TRACK),
            value: 600,
        };
        assert_eq!(weight.at::<MeterPage>(px(-20.)), 100);
        assert_eq!(weight.at::<MeterPage>(px(MeterPage::TRACK / 2.)), 500);
        assert_eq!(weight.at::<MeterPage>(px(MeterPage::TRACK + 20.)), 900);
        let size = Drag { row: 2, ..weight };
        assert_eq!(size.at::<MeterPage>(px(0.)), 10);
        assert_eq!(size.at::<MeterPage>(px(MeterPage::TRACK)), 32);
        assert_eq!(MeterPage::unit(0), "%");
        assert_eq!(MeterPage::unit(2), "px");
        assert_eq!(MeterPage::unit(3), "");
    }

    #[test]
    fn page_height_tracks_use_the_full_width_and_keep_safe_minimums() {
        use crate::{appearance::NotchPage, ui::settings::pages::Pages};
        for (row, page) in NotchPage::DEFAULT_ORDER.into_iter().enumerate() {
            let min = page.minimum_height();
            let (_, _, max) = Pages::ROWS[row];
            let drag = Drag {
                row,
                left: px(0.),
                width: px(Pages::TRACK),
                value: min,
            };
            assert_eq!(Pages::range(row), (min, max));
            assert_eq!(drag.at::<Pages>(px(0.)), min, "{page:?}");
            assert_eq!(
                drag.at::<Pages>(px(Pages::TRACK / 2.)),
                min + (max - min).div_ceil(2)
            );
            assert_eq!(drag.at::<Pages>(px(-20.)), min);
            assert_eq!(drag.at::<Pages>(px(Pages::TRACK + 20.)), max);
        }
    }
}
