use gpui::{prelude::*, *};
use std::{cell::Cell, time::Instant};

type Hover = Box<dyn Fn(&bool, &mut Window, &mut App)>;
type Click = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub(super) struct Button {
    element: Stateful<Div>,
    click: Option<Click>,
    hover: Option<Hover>,
}

pub(super) trait PressFeedback: Sized {
    fn on_press(self, action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Button {
        self.on_press_if(true, action)
    }
    fn on_press_if(
        self,
        enabled: bool,
        action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Button;
}
impl PressFeedback for Stateful<Div> {
    fn on_press_if(
        self,
        enabled: bool,
        action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Button {
        Button {
            element: self,
            hover: None,
            click: enabled.then(|| Box::new(action) as Click),
        }
    }
}

impl Button {
    pub fn with_hover(mut self, f: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.hover = Some(Box::new(f));
        self
    }
}
struct Feedback {
    focus: FocusHandle,
    focus_amount: Cell<Transition>,
    background: Cell<ColorTransition>,
    border: Cell<ColorTransition>,
    pulse: Cell<Option<(Instant, f32)>>,
}
// Retarget from the currently displayed value so quick selection changes
// (including keyboard navigation) never snap back to an earlier state.
#[derive(Clone, Copy)]
struct Transition {
    from: f32,
    to: f32,
    start: Instant,
}

impl Transition {
    fn new(value: f32) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
        }
    }

    fn sample(self, now: Instant) -> f32 {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / 0.18).min(1.);
        self.to + (self.from - self.to) * (1. - t).powi(3)
    }

    fn update(cell: &Cell<Self>, target: f32, window: &mut Window, reduced: bool) -> f32 {
        let now = Instant::now();
        let mut state = cell.get();
        if reduced {
            state = Self::new(target);
        } else if state.to != target {
            state = Self {
                from: state.sample(now),
                to: target,
                start: now,
            };
        }
        cell.set(state);
        let value = state.sample(now);
        if (value - target).abs() > 0.001 {
            window.request_animation_frame();
        }
        value
    }
}

#[derive(Clone, Copy)]
struct ColorTransition {
    from: Rgba,
    to: Rgba,
    start: Instant,
}

impl ColorTransition {
    fn new(value: Rgba) -> Self {
        Self {
            from: value,
            to: value,
            start: Instant::now(),
        }
    }

    fn sample(self, now: Instant) -> Rgba {
        let t = (now.saturating_duration_since(self.start).as_secs_f32() / 0.18).min(1.);
        let mix = |a: f32, b: f32| b + (a - b) * (1. - t).powi(3);
        Rgba {
            r: mix(self.from.r, self.to.r),
            g: mix(self.from.g, self.to.g),
            b: mix(self.from.b, self.to.b),
            a: mix(self.from.a, self.to.a),
        }
    }

    fn update(cell: &Cell<Self>, target: Rgba, window: &mut Window, reduced: bool) -> Rgba {
        let now = Instant::now();
        let mut state = cell.get();
        if reduced {
            state = Self::new(target);
        } else if state.to != target {
            state = Self {
                from: state.sample(now),
                to: target,
                start: now,
            };
        }
        cell.set(state);
        let value = state.sample(now);
        if value != target {
            window.request_animation_frame();
        }
        value
    }
}

fn pulse(t: f32) -> f32 {
    (t * std::f32::consts::PI * 3.).sin() * (1. - t).powi(2)
}

impl RenderOnce for Button {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let mut element = self.element;
        let Some(click) = self.click else {
            return element;
        };

        let key = Element::id(&element).expect("stateful button");
        let background = element.style().background.as_ref().and_then(Fill::color);
        let solid = background.and_then(|color| color.as_solid());
        let background_color = solid.map(Rgba::from).unwrap_or(rgba(0));
        let border_color = element
            .style()
            .border_color
            .map(Rgba::from)
            .unwrap_or(rgba(0));
        let state = window.use_keyed_state(key, cx, |_, cx| Feedback {
            focus: cx.focus_handle().tab_stop(true).tab_index(0),
            focus_amount: Cell::new(Transition::new(0.)),
            background: Cell::new(ColorTransition::new(background_color)),
            border: Cell::new(ColorTransition::new(border_color)),
            pulse: Cell::new(None),
        });
        let feedback = state.read(cx);
        let reduced = cx.reduce_motion();
        let bg = ColorTransition::update(&feedback.background, background_color, window, reduced);
        let border = ColorTransition::update(&feedback.border, border_color, window, reduced);
        // Keep gradient fills intact. Solid selection colors fade in and out.
        if background.is_none() || solid.is_some() {
            element = element.bg(bg);
        }
        element = element.border_color(border);
        let focused = feedback.focus.is_focused(window);
        let amount = Transition::update(
            &feedback.focus_amount,
            u8::from(focused) as f32,
            window,
            reduced,
        );
        element = element
            .track_focus(&feedback.focus)
            .when(amount > 0., |element| {
                element.child(
                    canvas(
                        |_, _, _| (),
                        move |bounds, (), window, _| {
                            let alpha = (amount * 155.) as u32;
                            window.paint_quad(
                                fill(bounds, rgba(0))
                                    .corner_radii(px(5.))
                                    .border_widths(px(1.))
                                    .border_color(rgba(0x8acbe800 | alpha)),
                            );
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
            });
        if !cx.reduce_motion()
            && let Some((start, strength)) = feedback.pulse.get()
        {
            let t = start.elapsed().as_secs_f32() / 0.32;
            if t < 1. {
                let amplitude = pulse(t) * strength;
                // Compensate for height changes so adjacent rows stay put.
                if let Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(h)))) =
                    element.style().size.height
                {
                    let delta = px(amplitude);
                    element = element.h(h - delta * 2.).my(delta);
                }
                element = element.top(px(amplitude * 0.8));
                window.request_animation_frame();
            }
        }
        if let Some(listener) = self.hover {
            element = element.on_hover(listener);
        }
        element
            .active(|s| s.opacity(0.74))
            .on_click(move |event, window, cx| {
                if !cx.reduce_motion() {
                    state.update(cx, |s, cx| {
                        s.pulse.set(Some((Instant::now(), 2.8)));
                        cx.notify();
                    });
                }
                click(event, window, cx)
            })
    }
}

pub(super) fn check(ink: u32, cx: &App) -> AnyElement {
    let mark = div()
        .text_color(rgb(ink))
        .text_size(px(18.))
        .line_height(px(24.))
        .child("✓");
    if cx.reduce_motion() {
        return mark.into_any_element();
    }
    mark.with_animation(
        "selected-check",
        Animation::new(std::time::Duration::from_millis(240)),
        |d, t| d.opacity((t * 4.).min(1.)).top(px(5. * (1. - t).powi(3))),
    )
    .into_any_element()
}

pub(super) fn switch_track(on: bool) -> impl IntoElement {
    canvas(
        move |_, w, cx| {
            let state = w.use_state(cx, |_, _| {
                std::cell::Cell::new((on, Instant::now(), u8::from(on) as f32))
            });
            let cell = state.read(cx);
            let (old, start, from) = cell.get();
            let t = (start.elapsed().as_secs_f32() / 0.22).min(1.);
            let target = u8::from(old) as f32;
            let value = if cx.reduce_motion() {
                u8::from(on) as f32
            } else {
                target + (from - target) * (1. - t).powi(3)
            };
            if old != on {
                cell.set((on, Instant::now(), value));
            }
            if (value - u8::from(on) as f32).abs() > 0.001 {
                w.request_animation_frame();
            }
            value
        },
        |bounds, t, w, _| {
            let color = |a: f32, b: f32| (a + (b - a) * t).round() as u32;
            let track = (color(71., 48.) << 16) | (color(71., 199.) << 8) | color(74., 89.);
            w.paint_quad(fill(bounds, rgb(track)).corner_radii(px(10.)));
            let stretch = 4. * t * (1. - t) * 3.;
            let origin = bounds.origin
                + point(
                    px(3. + 14. * t - stretch * 0.5),
                    (bounds.size.height - px(14.)) / 2.,
                );
            w.paint_quad(
                fill(
                    Bounds::new(origin, size(px(14. + stretch), px(14.))),
                    rgb(0xffffff),
                )
                .corner_radii(px(7.)),
            );
        },
    )
    .size_full()
}

#[cfg(test)]
mod tests {
    #[test]
    fn feedback_settles_after_rebound() {
        assert_eq!(super::pulse(0.), 0.);
        assert!(super::pulse(0.15) > 0.);
        assert!(super::pulse(0.5) < 0.);
        assert_eq!(super::pulse(1.), 0.);
    }
}
