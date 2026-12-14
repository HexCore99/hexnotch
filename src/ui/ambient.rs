use crate::appearance::{AmbientStyle, Background};
use gpui::{prelude::*, *};
use std::{
    f32::consts::{FRAC_PI_2, TAU},
    time::{Duration, Instant},
};

// GPUI retains this state only while the canvas is drawn. Dropping the task
// cancels its timer, including when playback takes over frame scheduling.
struct FrameClock {
    task: Option<Task<()>>,
    _visibility: Subscription,
}

impl FrameClock {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            task: window.is_visible().then(|| Self::run(cx)),
            _visibility: cx.observe_window_visibility(window, |clock, visibility, _, cx| {
                clock.task = visibility.is_visible().then(|| Self::run(cx));
            }),
        }
    }

    fn run(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |clock, cx| {
            const INTERVAL: Duration = Duration::from_nanos(1_000_000_000 / 30);
            let mut next = Instant::now();
            loop {
                next += INTERVAL;
                let now = Instant::now();
                if next <= now {
                    next = now + INTERVAL;
                }
                cx.background_executor().timer(next - now).await;
                if clock.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
    }
}

fn phase(style: AmbientStyle, elapsed: Duration) -> f32 {
    let period = match style {
        AmbientStyle::Ribbon => 4.8,
        AmbientStyle::Glint => 5.6,
        AmbientStyle::Fan => 4.2,
        AmbientStyle::None => return 0.,
    };
    (elapsed.as_secs_f64() / period).fract() as f32
}

pub(super) fn mark(
    style: AmbientStyle,
    theme: Background,
    size: f32,
    started: Option<Instant>,
    already_animating: bool,
) -> impl IntoElement {
    canvas(
        move |_, window, cx| {
            if !cx.reduce_motion()
                && style != AmbientStyle::None
                && let Some(start) = started
            {
                if !already_animating {
                    window.use_state(cx, FrameClock::new);
                }
                phase(style, start.elapsed())
            } else {
                0.
            }
        },
        move |bounds, progress, window, _| {
            let center = bounds.center();
            let unit = size / 20.;
            let at = |x: f32, y: f32| point(center.x + px(x * unit), center.y + px(y * unit));
            let accent = rgb(theme.accent());
            let ink = rgb(theme.ink());
            let mut draw = |mut path: PathBuilder, color: Rgba| {
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            };
            match style {
                AmbientStyle::Ribbon => {
                    // Two tapered folds trade places as the crest rolls across the clock.
                    let (s, c) = (TAU * progress).sin_cos();
                    for (side, color) in [(-1., accent), (1., accent.blend(ink.opacity(0.52)))] {
                        let a = 10. * c * side;
                        let b = 3. * s * side;
                        let left = at(-9., b - 1.);
                        let right = at(9., b - 1.);
                        let mut p = PathBuilder::fill();
                        p.move_to(left);
                        p.cubic_bezier_to(right, at(-3., a - b - 1.), at(3., -a - b - 1.));
                        p.cubic_bezier_to(left, at(3., -a - b + 2.5), at(-3., a - b + 2.5));
                        draw(p, color);
                    }
                }
                AmbientStyle::Glint => {
                    for (x, y, r, delay, color) in
                        [(-2.5, 1., 6.8, 0., accent), (5., -4., 3.4, 0.22, ink)]
                    {
                        let t = (progress - delay).rem_euclid(1.);
                        let angle = FRAC_PI_2 * t * t * (3. - 2. * t);
                        let ray = |i: f32, scale: f32| {
                            let (dy, dx) = (angle + i * FRAC_PI_2).sin_cos();
                            at(x + r * scale * dx, y + r * scale * dy)
                        };
                        let mut p = PathBuilder::fill();
                        p.move_to(ray(0., 1.));
                        for i in 1..=4 {
                            p.curve_to(ray(i as f32, 1.), ray(i as f32 - 0.5, 0.24));
                        }
                        draw(p, color);
                    }
                }
                AmbientStyle::Fan => {
                    for i in 0..3 {
                        let t = progress - (i as f32 - 1.) * 0.045;
                        let angle = (i as f32 - 1.) * (0.86 - 0.34 * (0.5 * TAU * t).sin().powi(2));
                        let (s, c) = angle.sin_cos();
                        let leaf = |x: f32, y: f32| at(c * x + s * y, 5.5 + s * x - c * y);
                        let mut p = PathBuilder::fill();
                        p.move_to(leaf(0., 0.));
                        p.curve_to(leaf(0., 11.5), leaf(-4.4, 7.));
                        p.curve_to(leaf(0., 0.), leaf(4.4, 7.));
                        draw(p, accent.blend(ink.opacity(i as f32 * 0.28)));
                    }
                }
                AmbientStyle::None => {}
            }
        },
    )
    .size(px(size))
    .flex_none()
}

pub(super) fn visibility(width: f32, expansion: f32) -> f32 {
    ((width - 124.) / 8.).clamp(0., 1.) * (1. - expansion * 5.).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::{Instant, visibility};
    use crate::ui::animation::SizeAnimation;
    use std::time::Duration;

    #[test]
    fn cycles_repeat_without_stopping_or_resetting_at_the_minute() {
        use crate::appearance::AmbientStyle::*;
        for (style, ms) in [(Ribbon, 4800), (Glint, 5600), (Fan, 4200)] {
            let sample = |n| super::phase(style, Duration::from_millis(n));
            assert_eq!(sample(0), 0.);
            assert_eq!(sample(ms / 2), 0.5);
            assert!((sample(60_000) - sample(60_000 + ms)).abs() < 0.0001);
            assert!(sample(ms - 1) > 0.999);
            assert!(sample(ms + 1) < 0.001);
        }
    }

    #[test]
    fn closing_rebound_never_hides_the_mark_again() {
        let start = Instant::now();
        let animation =
            SizeAnimation::new((600., 300.), (150., 30.), start, Duration::from_millis(750));
        let mut last = 0.;
        for ms in 0..=750 {
            let (width, _, _) = animation.sample(start + Duration::from_millis(ms));
            let opacity = visibility(width, ((width - 150.) / 450.).max(0.));
            assert!(opacity >= last);
            last = opacity;
        }
        assert_eq!(last, 1.);
        assert_eq!(visibility(64., 0.), 0.);
    }
}
