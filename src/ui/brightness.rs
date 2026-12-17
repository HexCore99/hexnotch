use super::notch::Notch;
use super::{palette::Palette, volume::FillAnimation};
use gpui::{prelude::*, *};
use std::{cell::Cell, rc::Rc, time::Instant};

pub(super) struct BrightnessFrame {
    display: String,
    percent: u8,
    fill: f32,
    pub(super) animating: bool,
}
#[derive(Default)]
pub(super) struct BrightnessFeedback {
    source: Option<String>,
    fill: Option<FillAnimation>,
}
impl BrightnessFeedback {
    pub(super) fn visible(&self) -> bool {
        self.source.is_some()
    }
    pub(super) fn frame(
        &mut self,
        reading: Option<(&str, u8)>,
        now: Instant,
    ) -> Option<BrightnessFrame> {
        let Some((display, percent)) = reading else {
            self.source = None;
            self.fill = None;
            return None;
        };
        let level = f32::from(percent.min(100)) / 100.;
        if self.source.as_deref() != Some(display) {
            // Each monitor starts at its own level, never the previous monitor's.
            self.source = Some(display.to_owned());
            self.fill = Some(FillAnimation::at(level, now));
        }
        let fill = self
            .fill
            .get_or_insert_with(|| FillAnimation::at(level, now));
        fill.retarget(level, now);
        Some(BrightnessFrame {
            display: display.to_owned(),
            percent,
            fill: fill.sample(now),
            animating: fill.active(now),
        })
    }
}
pub(super) fn brightness_bar(
    theme: Palette,
    frame: &BrightnessFrame,
    cx: &Context<Notch>,
) -> Stateful<Div> {
    let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
    let painted_bounds = bounds.clone();
    let display = frame.display.clone();
    let motion = cx.listener(|notch, event: &MouseMoveEvent, _, cx| {
        notch.move_brightness_drag(
            event.position.x,
            event.pressed_button != Some(MouseButton::Left),
            cx,
        );
    });
    let release = cx.listener(|notch, event: &MouseUpEvent, _, cx| {
        if event.button == MouseButton::Left {
            notch.move_brightness_drag(event.position.x, true, cx);
        }
    });
    div()
        .id("brightness-control")
        .on_hover(cx.listener(|notch, hovered: &bool, _, cx| notch.brightness_hover(*hovered, cx)))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            svg()
                .path("brightness.svg")
                .size(px(18.))
                .flex_none()
                .text_color(rgb(theme.ink())),
        )
        .when(frame.display != "Brightness", |row| {
            row.child(
                div()
                    .w(px(52.))
                    .flex_none()
                    .text_size(px(10.))
                    .text_color(rgb(theme.muted()))
                    .truncate()
                    .child(frame.display.clone()),
            )
        })
        .child(
            div()
                .id("brightness-slider")
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(22.))
                .flex()
                .items_center()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |notch, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        notch.start_brightness_drag(
                            display.clone(),
                            bounds.get(),
                            event.position.x,
                            cx,
                        );
                    }),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(rgb(theme.border))
                        .child(
                            div()
                                .w(relative(frame.fill))
                                .h_full()
                                .rounded_full()
                                .bg(rgb(theme.ink())),
                        ),
                )
                .child(
                    div()
                        .absolute()
                        .left(relative(frame.fill))
                        .ml(px(-5.))
                        .size(px(10.))
                        .rounded_full()
                        .bg(rgb(theme.ink())),
                )
                .child(
                    canvas(
                        move |bounds, _, _| painted_bounds.set(bounds),
                        move |_, (), window, _| {
                            window.on_mouse_event(
                                move |event: &MouseMoveEvent, phase, window, cx| {
                                    if phase == DispatchPhase::Capture {
                                        motion(event, window, cx);
                                    }
                                },
                            );
                            window.on_mouse_event(
                                move |event: &MouseUpEvent, phase, window, cx| {
                                    if phase == DispatchPhase::Capture {
                                        release(event, window, cx);
                                    }
                                },
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                ),
        )
        .child(
            div()
                .w(px(36.))
                .flex_none()
                .text_right()
                .text_size(px(12.))
                .child(format!("{}%", frame.percent)),
        )
}

#[cfg(test)]
mod tests {
    use super::BrightnessFeedback;
    use std::time::{Duration, Instant};
    #[test]
    fn rapid_level_updates_retarget_from_the_visible_fill_without_jumping() {
        let now = Instant::now();
        let mut feedback = BrightnessFeedback::default();
        assert_eq!(
            feedback.frame(Some(("Display 1", 20)), now).unwrap().fill,
            0.2
        );
        feedback.frame(Some(("Display 1", 80)), now);
        let midway = feedback
            .frame(Some(("Display 1", 80)), now + Duration::from_millis(70))
            .unwrap();
        assert!(midway.fill > 0.2 && midway.fill < 0.8);
        let reversed = feedback
            .frame(Some(("Display 1", 30)), now + Duration::from_millis(70))
            .unwrap();
        assert_eq!(reversed.fill, midway.fill);
        let settled = feedback
            .frame(Some(("Display 1", 30)), now + Duration::from_millis(300))
            .unwrap();
        assert_eq!(settled.fill, 0.3);
        assert!(!settled.animating);
        assert_eq!(
            feedback.frame(Some(("Display 2", 65)), now).unwrap().fill,
            0.65
        );
        assert!(feedback.frame(None, now).is_none());
        assert!(!feedback.visible());
    }
}
