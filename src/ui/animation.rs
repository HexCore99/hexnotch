use std::time::{Duration, Instant};

use crate::appearance::NotchPage as Page;
pub(super) const PAGE_SWITCH_DURATION: Duration = Duration::from_millis(200);

#[derive(Clone, Copy)]
pub(super) enum PageDirection {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Layer {
    pub page: Page,
    pub opacity: f32,
    pub x: f32,
}

pub(super) struct PageSwitch {
    start: Instant,
    layers: Vec<Layer>,
    direction: f32,
    pub target: Page,
}

impl PageSwitch {
    pub fn redirect(
        old: Option<Self>,
        previous: Page,
        target: Page,
        direction: PageDirection,
        now: Instant,
    ) -> Self {
        let direction = match direction {
            PageDirection::Right => 1.,
            PageDirection::Left => -1.,
        };
        // Preserve the exact blend on interruption, including when reversing.
        let mut layers = old
            .filter(|s| s.target == previous)
            .and_then(|s| s.sample(now))
            .unwrap_or_else(|| {
                vec![Layer {
                    page: previous,
                    opacity: 1.,
                    x: 0.,
                }]
            });
        layers.retain(|l| l.opacity > 0.001 || l.page == target);
        if !layers.iter().any(|l| l.page == target) {
            layers.push(Layer {
                page: target,
                opacity: 0.,
                x: direction * 12.,
            });
        }
        Self {
            start: now,
            layers,
            direction,
            target,
        }
    }
    pub fn valid(&self, visible: impl Fn(Page) -> bool) -> bool {
        self.layers.iter().all(|l| visible(l.page))
    }
    pub fn sample(&self, now: Instant) -> Option<Vec<Layer>> {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= PAGE_SWITCH_DURATION {
            return None;
        }
        let t = smoothstep(elapsed.as_secs_f32() / PAGE_SWITCH_DURATION.as_secs_f32());
        Some(
            self.layers
                .iter()
                .map(|l| {
                    let (opacity, x) = if l.page == self.target {
                        (1., 0.)
                    } else {
                        (0., -12. * self.direction)
                    };
                    Layer {
                        page: l.page,
                        opacity: l.opacity + (opacity - l.opacity) * t,
                        x: l.x + (x - l.x) * t,
                    }
                })
                .collect(),
        )
    }
}

pub(super) struct SizeAnimation {
    from: (f32, f32),
    to: (f32, f32),
    start_time: Instant,
    duration: Duration,
    bounce: bool,
    spring: bool,
}

impl SizeAnimation {
    pub(super) fn new(
        from: (f32, f32),
        to: (f32, f32),
        start_time: Instant,
        duration: Duration,
    ) -> Self {
        Self {
            from,
            to,
            start_time,
            duration,
            bounce: true,
            spring: false,
        }
    }

    pub(super) fn smooth(
        from: (f32, f32),
        to: (f32, f32),
        start_time: Instant,
        duration: Duration,
    ) -> Self {
        Self {
            bounce: false,
            ..Self::new(from, to, start_time, duration)
        }
    }

    pub(super) fn spring(
        from: (f32, f32),
        to: (f32, f32),
        start_time: Instant,
        duration: Duration,
    ) -> Self {
        Self {
            spring: true,
            ..Self::new(from, to, start_time, duration)
        }
    }

    pub(super) fn progress(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start_time);
        if elapsed >= self.duration {
            return 1.0;
        }
        smoothstep(elapsed.as_secs_f32() / self.duration.as_secs_f32())
    }

    pub(super) fn sample(&self, now: Instant) -> (f32, f32, bool) {
        let progress = self.progress(now);
        if progress >= 1.0 {
            return (self.to.0, self.to.1, true);
        }
        // Page switches only change height. Keep those transitions monotonic.
        let bounce = self.bounce && self.from.0 != self.to.0;
        let phase = now.saturating_duration_since(self.start_time).as_secs_f32()
            / self.duration.as_secs_f32();
        let axis = |from: f32, to: f32, limit: f32| {
            let delta = to - from;
            if self.spring && bounce {
                // A single small overshoot on opening. Close monotonically into the strip.
                let u = 1. - phase;
                let value = if self.to.0 > self.from.0 {
                    1. + u * u * (0.65 - 1.65 * u)
                } else {
                    1. - u * u * u * (1. + 3. * phase)
                };
                return from + delta * value;
            }
            if !bounce {
                return from + delta * progress;
            }
            // Bound the rebound even for a tall panel closing into the 8px strip.
            let peak = to + (delta * 0.05).clamp(-limit, limit).max(-to * 0.25);
            const PEAK_TIME: f32 = 0.68;
            if phase < PEAK_TIME {
                from + (peak - from) * smoothstep(phase / PEAK_TIME)
            } else {
                peak + (to - peak) * smoothstep((phase - PEAK_TIME) / (1.0 - PEAK_TIME))
            }
        };
        let width = axis(self.from.0, self.to.0, 18.0);
        let height = axis(self.from.1, self.to.1, 10.0);
        (width, height, false)
    }
}

pub(super) fn smoothstep(progress: f32) -> f32 {
    progress * progress * (3.0 - 2.0 * progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_popup_resize_never_overshoots_or_reverses() {
        let start = Instant::now();
        for (from, to) in [
            ((160., 30.), (320., 36.)),
            ((320., 36.), (160., 30.)),
            ((64., 8.), (320., 36.)),
            ((160., 30.), (480., 64.)),
            ((64., 8.), (840., 64.)),
        ] {
            let animation = SizeAnimation::smooth(from, to, start, Duration::from_millis(800));
            let mut previous = from;
            for ms in 0..=800 {
                let (width, height, _) = animation.sample(start + Duration::from_millis(ms));
                assert!((from.0.min(to.0)..=from.0.max(to.0)).contains(&width));
                assert!((from.1.min(to.1)..=from.1.max(to.1)).contains(&height));
                assert!((width - previous.0) * (to.0 - from.0) >= 0.);
                assert!((height - previous.1) * (to.1 - from.1) >= 0.);
                previous = (width, height);
            }
            assert_eq!(previous, to);
        }
    }

    #[test]
    fn opening_and_closing_bounce_then_settle_at_the_configured_duration() {
        let started = Instant::now();
        for resting in [(150.0, 35.0), (64.0, 8.0)] {
            for expanded in [(480.0, 162.0), (480.0, 395.0)] {
                for (from, to, ms) in [(resting, expanded, 200), (expanded, resting, 850)] {
                    let duration = Duration::from_millis(ms);
                    let animation = SizeAnimation::new(from, to, started, duration);
                    assert_eq!(animation.sample(started), (from.0, from.1, false));
                    let (w, h, done) = animation.sample(started + duration.mul_f32(0.68));
                    assert!(!done);
                    assert!((w - to.0) * (to.0 - from.0) > 0.0);
                    assert!((h - to.1) * (to.1 - from.1) > 0.0);
                    assert!(w > 0.0 && h > 0.0 && w <= 500.0 && h <= to.1 + 10.0);
                    assert_eq!(animation.sample(started + duration), (to.0, to.1, true));
                }
            }
        }
    }

    #[test]
    fn switching_to_a_shorter_panel_never_shrinks_past_its_height() {
        let started = Instant::now();
        let duration = Duration::from_millis(675);
        let resize = SizeAnimation::new((480.0, 412.0), (480.0, 162.0), started, duration);
        let mut previous = 412.0;
        for ms in 0..=675 {
            let (width, height, _) = resize.sample(started + Duration::from_millis(ms));
            assert_eq!(width, 480.0);
            assert!(height <= previous && height >= 162.0);
            previous = height;
        }
        assert_eq!(previous, 162.0);
    }

    #[test]
    fn interrupted_switch_keeps_the_blend_and_redirects() {
        let start = Instant::now();
        let mid = start + Duration::from_millis(100);
        let first = PageSwitch::redirect(
            None,
            Page::Music,
            Page::Clipboard,
            PageDirection::Right,
            start,
        );
        let layers = first.sample(mid).unwrap();
        assert_eq!(layers[0].opacity, 0.5);
        assert_eq!(layers[1].x, 6.);
        let next = PageSwitch::redirect(
            Some(first),
            Page::Clipboard,
            Page::Tasks,
            PageDirection::Right,
            mid,
        );
        let back = PageSwitch::redirect(
            Some(next),
            Page::Tasks,
            Page::Clipboard,
            PageDirection::Left,
            mid,
        );
        let frame = back.sample(mid).unwrap();
        assert_eq!(frame.len(), 2);
        assert_eq!(frame[0].x, layers[0].x);
        assert_eq!(frame[1].opacity, layers[1].opacity);
        assert!(back.sample(mid + PAGE_SWITCH_DURATION).is_none());
    }

    #[test]
    fn soft_spring_has_one_small_overshoot_and_closes_without_bounce() {
        let start = Instant::now();
        let a = (160., 30.);
        let b = (505., 264.);
        let open = SizeAnimation::spring(a, b, start, Duration::from_millis(350));
        let close = SizeAnimation::spring(b, a, start, Duration::from_millis(260));
        let mut peak = 0f32;
        let mut last = b.0;
        for ms in 0..=350 {
            let now = start + Duration::from_millis(ms);
            peak = peak.max(open.sample(now).0);
            let w = close.sample(now).0;
            assert!(w <= last && w >= a.0);
            last = w;
        }
        assert!(peak > b.0 && peak < b.0 + 7.);
        assert_eq!(last, a.0);
    }
}
