use std::time::{Duration, Instant};

const PAGE_SWITCH_DURATION: Duration = Duration::from_millis(480);
const PAGE_SLIDE_DISTANCE: f32 = 6.0;

#[derive(Clone, Copy)]
pub(super) enum PageDirection {
    Left,
    Right,
}

pub(super) struct PageTransitionFrame {
    pub incoming: bool,
    pub opacity: f32,
    pub offset_x: f32,
}

pub(super) fn page_transition_frame(
    elapsed: Duration,
    direction: PageDirection,
) -> Option<PageTransitionFrame> {
    if elapsed >= PAGE_SWITCH_DURATION {
        return None;
    }

    let progress = elapsed.as_secs_f32() / PAGE_SWITCH_DURATION.as_secs_f32();
    let incoming = progress >= 0.5;
    let phase = if incoming {
        2.0 * progress - 1.0
    } else {
        1.0 - 2.0 * progress
    };
    let opacity = smoothstep(phase);
    let incoming_side = match direction {
        PageDirection::Left => -1.0,
        PageDirection::Right => 1.0,
    };
    let side = if incoming {
        incoming_side
    } else {
        -incoming_side
    };
    Some(PageTransitionFrame {
        incoming,
        opacity,
        offset_x: side * PAGE_SLIDE_DISTANCE * (1.0 - opacity),
    })
}

pub(super) struct SizeAnimation {
    from: (f32, f32),
    to: (f32, f32),
    start_time: Instant,
    duration: Duration,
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
        let bounce = self.from.0 != self.to.0;
        let phase = now.saturating_duration_since(self.start_time).as_secs_f32()
            / self.duration.as_secs_f32();
        let axis = |from: f32, to: f32, limit: f32| {
            let delta = to - from;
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

fn smoothstep(progress: f32) -> f32 {
    progress * progress * (3.0 - 2.0 * progress)
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn page_switch_fades_and_slides_in_the_chevron_direction() {
        for (direction, sign) in [(PageDirection::Right, 1.0), (PageDirection::Left, -1.0)] {
            for (ms, incoming, opacity, right_offset) in [
                (0, false, 1.0, 0.0),
                (120, false, 0.5, -3.0),
                (240, true, 0.0, 6.0),
                (360, true, 0.5, 3.0),
            ] {
                let frame = page_transition_frame(Duration::from_millis(ms), direction).unwrap();
                assert_eq!(frame.incoming, incoming);
                assert!((frame.opacity - opacity).abs() < 0.001);
                assert!((frame.offset_x - right_offset * sign).abs() < 0.001);
            }
            let last_frame = page_transition_frame(Duration::from_millis(479), direction).unwrap();
            assert!(last_frame.opacity > 0.999);
            assert!(last_frame.offset_x.abs() < 0.001);
            assert!(page_transition_frame(Duration::from_millis(480), direction).is_none());
        }
    }
}
