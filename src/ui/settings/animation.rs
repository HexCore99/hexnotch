use super::slider::{Drag, SliderPage};
use crate::appearance::AnimationSettings;
use crate::ui::animation::SizeAnimation;
use gpui::{prelude::*, *};
use std::time::{Duration, Instant};

use super::PressFeedback;
use super::{save_error, setting_group, update_settings};
use crate::appearance::{AppearanceSettings, MotionStyle};

pub(super) struct AnimationPage {
    settings: Entity<AppearanceSettings>,
    drag: Option<Drag>,
    preview: Option<Instant>,
    save_failed: bool,
}

impl AnimationPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            drag: None,
            preview: None,
            save_failed: false,
        }
    }
}

impl SliderPage for AnimationPage {
    const ROWS: &'static [(&'static str, u32, u32)] = &[
        ("Open after hovering", 0, 1000),
        ("Close after leaving", 0, 2000),
        ("Popup duration", 250, 8000),
    ];
    const STEP: u32 = 25;
    const UNIT: &'static str = "ms";
    fn drag(&mut self) -> &mut Option<Drag> {
        &mut self.drag
    }
    fn commit(&mut self, row: usize, value: u32, cx: &mut Context<Self>) {
        self.save_failed = update_settings(
            &self.settings,
            |s| match row {
                0 => s.animation.hover_ms = value,
                1 => s.animation.leave_ms = value,
                _ => s.animation.popup_ms = value,
            },
            cx,
        )
        .is_err();
        cx.notify();
    }
}

// Match the live easing and custom Classic timings without opening the real notch.
fn preview_size(anim: AnimationSettings, elapsed: Duration, now: Instant) -> Option<(f32, f32)> {
    let open = Duration::from_millis(anim.notch_duration_ms(true).into());
    let close = Duration::from_millis(anim.notch_duration_ms(false).into());
    let hold = open + Duration::from_millis(420);
    if elapsed >= hold + close {
        return None;
    }
    let small = (86., 21.);
    let large = (184., 68.);
    let (from, to, phase, duration) = if elapsed < hold {
        (small, large, elapsed, open)
    } else {
        (large, small, elapsed - hold, close)
    };
    let animation = match anim.style {
        MotionStyle::Classic => SizeAnimation::new(from, to, now - phase, duration),
        MotionStyle::SoftSpring => SizeAnimation::spring(from, to, now - phase, duration),
    };
    let (w, h, _) = animation.sample(now);
    Some((w, h))
}

impl AnimationPage {
    fn style_option(
        &self,
        style: MotionStyle,
        label: &'static str,
        selected: bool,
        cx: &Context<Self>,
    ) -> super::Button {
        div()
            .id(label)
            .flex()
            .items_center()
            .justify_center()
            .w(px(108.))
            .h(px(32.))
            .rounded(px(8.))
            .gap(px(5.))
            .text_size(px(13.))
            .cursor_pointer()
            .when(selected, |d| {
                d.bg(rgb(0x2c4664))
                    .text_color(rgb(0xd2ebff))
                    .child(super::motion::check(super::ACCENT, cx))
            })
            .when(!selected, |d| {
                d.text_color(rgb(super::MUTED_TEXT))
                    .hover(|h| h.bg(rgb(super::CONTROL_HOVER)))
            })
            .child(label)
            .on_press(cx.listener(move |this, _, _, cx| {
                if !selected {
                    this.save_failed =
                        update_settings(&this.settings, |s| s.animation.style = style, cx).is_err();
                }
                this.preview = (!cx.reduce_motion()).then(Instant::now);
                cx.notify();
            }))
    }
}

impl Render for AnimationPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let anim = self.settings.read(cx).animation;
        let mut values = [anim.hover_ms, anim.leave_ms, anim.popup_ms];
        if let Some(d) = self.drag {
            values[d.row] = d.value;
        }
        let now = Instant::now();
        let preview = self
            .preview
            .filter(|_| !cx.reduce_motion())
            .and_then(|start| preview_size(anim, now.saturating_duration_since(start), now));
        if preview.is_some() {
            window.request_animation_frame();
        } else {
            self.preview = None;
        }
        let (w, h) = preview.unwrap_or((86., 21.));
        let expanded = ((h - 23.) / 40.).clamp(0., 1.);
        let picture = div()
            .relative()
            .h(px(122.))
            .flex_none()
            .rounded_xl()
            .overflow_hidden()
            .flex()
            .justify_center()
            .bg(linear_gradient(
                122.,
                linear_color_stop(rgb(0x434877), 0.),
                linear_color_stop(rgb(0x215565), 1.),
            ))
            .child(
                div()
                    .w(px(w))
                    .h(px(h))
                    .bg(rgb(0x090b10))
                    .rounded_b(px(10. + 6. * expanded))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .h(px(21.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("10:24"),
                    )
                    .child(
                        div()
                            .opacity(expanded)
                            .flex()
                            .items_center()
                            .gap(px(15.))
                            .mt(px(8.))
                            .children(["previous.svg", "play.svg", "next.svg"].map(|icon| {
                                svg().path(icon).size(px(16.)).text_color(rgb(0xe3efff))
                            })),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(12.))
                    .left(px(16.))
                    .text_size(px(12.))
                    .text_color(rgb(0xe0e8f7))
                    .child(format!(
                        "Open {} ms    /    Close {} ms",
                        anim.notch_duration_ms(true),
                        anim.notch_duration_ms(false)
                    )),
            )
            .when(!cx.reduce_motion(), |d| {
                d.child(
                    div().absolute().bottom(px(9.)).right(px(14.)).child(
                        div()
                            .id("play-preview")
                            .h(px(28.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded_lg()
                            .cursor_pointer()
                            .bg(rgba(0xffffff20))
                            .hover(|h| h.bg(rgba(0xffffff35)))
                            .child(
                                svg()
                                    .path("play.svg")
                                    .size(px(12.))
                                    .text_color(rgb(0xffffff)),
                            )
                            .child("Preview")
                            .on_press(cx.listener(|this, _, _, cx| {
                                this.preview = Some(Instant::now());
                                cx.notify();
                            })),
                    ),
                )
            });
        super::page_stack()
            .child(Self::track_drag(cx))
            .child(picture)
            .child(setting_group(
                "Notch motion",
                [super::setting_row(
                    "Open and close",
                    div()
                        .flex()
                        .p(px(3.))
                        .bg(rgb(0x171a22))
                        .rounded_lg()
                        .child(self.style_option(
                            MotionStyle::Classic,
                            "Classic",
                            anim.style == MotionStyle::Classic,
                            cx,
                        ))
                        .child(self.style_option(
                            MotionStyle::SoftSpring,
                            "Soft Spring",
                            anim.style == MotionStyle::SoftSpring,
                            cx,
                        )),
                )],
            ))
            .child(setting_group(
                "Delays and duration",
                values
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| Self::slider(i, v, true, super::ACCENT, cx)),
            ))
            .when(self.save_failed, |page| page.child(save_error()))
    }
}

#[cfg(test)]
mod tests {
    use super::{AnimationSettings, Duration, Instant, MotionStyle, preview_size};

    #[test]
    fn preview_stops_after_the_selected_motion() {
        let start = Instant::now();
        for style in [MotionStyle::Classic, MotionStyle::SoftSpring] {
            let mut settings = AnimationSettings::default();
            settings.style = style;
            let sample = |ms: u32| {
                let elapsed = Duration::from_millis(ms.into());
                preview_size(settings, elapsed, start + elapsed)
            };
            let open = settings.notch_duration_ms(true);
            let close = settings.notch_duration_ms(false);
            assert_eq!(sample(0), Some((86., 21.)));
            assert_eq!(sample(open + 100), Some((184., 68.)));
            assert!(sample(open + 420 + close - 1).is_some());
            assert_eq!(sample(open + 420 + close), None);
        }
    }
}
