use super::notch::Notch;
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};

use crate::windows::audio::{OutputVolume, Volume, VolumeKeyPresses};

pub(super) const VOLUME_HUD_SIZE: (f32, f32) = (320.0, 36.0);
const DISPLAY_TIME: Duration = Duration::from_millis(1500);
const FILL_TIME: Duration = Duration::from_millis(170);
// Leave time to rebound before the next poll while audio sync is sampling peaks.
const STRETCH_RISE: Duration = Duration::from_millis(35);
const STRETCH_RELEASE: Duration = Duration::from_millis(185);
const STRETCH_WIDTH: f32 = 12.0;

#[derive(Clone, Copy)]
pub(super) struct VolumeFrame {
    volume: Volume,
    fill: f32,
    pub(super) stretch: f32,
    pub(super) animating: bool,
}

pub(super) struct FillAnimation {
    from: f32,
    to: f32,
    started: Instant,
}

impl FillAnimation {
    pub(super) fn at(level: f32, now: Instant) -> Self {
        Self {
            from: level,
            to: level,
            started: now,
        }
    }

    pub(super) fn retarget(&mut self, to: f32, now: Instant) {
        if self.to != to {
            *self = Self {
                from: self.sample(now),
                to,
                started: now,
            };
        }
    }

    pub(super) fn active(&self, now: Instant) -> bool {
        self.from != self.to && now < self.started + FILL_TIME
    }

    pub(super) fn sample(&self, now: Instant) -> f32 {
        if !self.active(now) {
            return self.to;
        }
        let progress =
            now.saturating_duration_since(self.started).as_secs_f32() / FILL_TIME.as_secs_f32();
        self.from + (self.to - self.from) * ease_out(progress)
    }
}

struct LimitStretch {
    direction: f32,
    from: f32,
    started: Instant,
}

impl LimitStretch {
    fn sample(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.started);
        if elapsed < STRETCH_RISE {
            let progress = elapsed.as_secs_f32() / STRETCH_RISE.as_secs_f32();
            self.from + (STRETCH_WIDTH - self.from) * ease_out(progress)
        } else {
            let progress = (elapsed - STRETCH_RISE).as_secs_f32() / STRETCH_RELEASE.as_secs_f32();
            STRETCH_WIDTH * (1.0 - ease_out(progress))
        }
    }
}

fn ease_out(progress: f32) -> f32 {
    1.0 - (1.0 - progress.clamp(0.0, 1.0)).powi(3)
}

pub(super) fn fill_for(volume: Volume) -> f32 {
    if volume.muted {
        0.0
    } else {
        f32::from(volume.percent) / 100.0
    }
}

#[derive(Default)]
pub(super) struct VolumeFeedback {
    last_reading: Option<OutputVolume>,
    pub(super) display_time: Option<Duration>,
    hide_at: Option<Instant>,
    fill: Option<FillAnimation>,
    stretch: Option<LimitStretch>,
    pending: Option<(u8, Instant)>,
}

impl VolumeFeedback {
    /// Hide the popup without losing the current endpoint and its level.
    pub(super) fn dismiss(&mut self) {
        self.hide_at = None;
        self.fill = None;
        self.stretch = None;
    }

    pub(super) fn hold(&mut self, now: Instant) {
        if self.hide_at.is_some() {
            self.hide_at = Some(now + self.display_time.unwrap_or(DISPLAY_TIME));
        }
    }

    pub(super) fn device_id(&self) -> Option<&str> {
        self.last_reading
            .as_ref()
            .map(|reading| reading.device_id.as_str())
    }

    pub(super) fn drag_level(&mut self, percent: u8, now: Instant) -> Option<String> {
        let reading = self.last_reading.as_mut()?;
        reading.volume.percent = percent.min(100);
        if percent > 0 {
            reading.volume.muted = false;
        }
        self.pending = Some((reading.volume.percent, now + Duration::from_millis(350)));
        self.fill = Some(FillAnimation::at(fill_for(reading.volume), now));
        self.stretch = None;
        self.hide_at = Some(now + self.display_time.unwrap_or(DISPLAY_TIME));
        Some(reading.device_id.clone())
    }

    fn visible(&self) -> Option<Volume> {
        self.hide_at?;
        self.last_reading.as_ref().map(|reading| reading.volume)
    }

    pub(super) fn frame(&self, now: Instant) -> Option<VolumeFrame> {
        let volume = self.visible()?;
        let stretch = self.stretch.as_ref();
        let fill = self.fill.as_ref();
        Some(VolumeFrame {
            volume,
            fill: fill.map_or_else(|| fill_for(volume), |fill| fill.sample(now)),
            stretch: stretch.map_or(0.0, |stretch| stretch.sample(now) * stretch.direction),
            animating: fill.is_some_and(|fill| fill.active(now))
                || stretch
                    .is_some_and(|pulse| now < pulse.started + STRETCH_RISE + STRETCH_RELEASE),
        })
    }

    pub(super) fn update(
        &mut self,
        mut reading: Option<OutputVolume>,
        now: Instant,
        presses: VolumeKeyPresses,
    ) -> bool {
        let was_visible = self.visible();
        if let Some((target, until)) = self.pending {
            match (self.last_reading.as_ref(), reading.as_mut()) {
                (Some(previous), Some(current))
                    if previous.device_id == current.device_id
                        && now < until
                        && current.volume != previous.volume
                        && current.volume.percent != target =>
                {
                    current.volume = previous.volume;
                }
                _ => self.pending = None,
            }
        }
        let mut reshaped = false;
        match (&self.last_reading, &reading) {
            (Some(previous), Some(current)) if previous.device_id == current.device_id => {
                let level_changed = previous.volume.percent != current.volume.percent;
                let direction = match current.volume.percent {
                    0 if level_changed || presses.down => -1.0,
                    100 if level_changed || presses.up => 1.0,
                    _ => 0.0,
                };
                if direction != 0.0 {
                    let from = self
                        .stretch
                        .as_ref()
                        .filter(|pulse| pulse.direction == direction)
                        .map_or(0.0, |pulse| pulse.sample(now));
                    self.stretch = Some(LimitStretch {
                        direction,
                        from,
                        started: now,
                    });
                    reshaped = true;
                }
                if previous.volume != current.volume || reshaped {
                    let from = fill_for(previous.volume);
                    let to = fill_for(current.volume);
                    if from != to {
                        self.fill
                            .get_or_insert_with(|| FillAnimation::at(from, now))
                            .retarget(to, now);
                    }
                    self.hide_at = Some(now + self.display_time.unwrap_or(DISPLAY_TIME));
                } else if self.hide_at.is_some_and(|deadline| now >= deadline) {
                    self.hide_at = None;
                }
            }
            _ => self.hide_at = None,
        }
        self.last_reading = reading;
        if self.hide_at.is_none() {
            self.fill = None;
            self.stretch = None;
        }
        reshaped || self.visible() != was_visible
    }
}

pub(super) fn volume_icon(volume: Volume) -> &'static str {
    match (volume.muted, volume.percent) {
        (true, _) | (_, 0) => "volume-mute.svg",
        (_, 1..=33) => "volume-low.svg",
        (_, 34..=66) => "volume-medium.svg",
        _ => "volume-high.svg",
    }
}

pub(super) fn volume_bar(
    theme: super::palette::Palette,
    frame: VolumeFrame,
    cx: &Context<Notch>,
) -> Stateful<Div> {
    let bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
    let painted_bounds = bounds.clone();
    let motion = cx.listener(|notch, event: &MouseMoveEvent, _, cx| {
        notch.move_volume_drag(
            event.position.x,
            event.pressed_button != Some(MouseButton::Left),
            cx,
        );
    });
    let release = cx.listener(|notch, event: &MouseUpEvent, _, cx| {
        if event.button == MouseButton::Left {
            notch.move_volume_drag(event.position.x, true, cx);
        }
    });
    div()
        .id("volume-control")
        .on_hover(cx.listener(|notch, hovered: &bool, _, cx| notch.volume_hover(*hovered, cx)))
        .flex()
        .items_center()
        .gap(px(14.0))
        .child(
            svg()
                .path(volume_icon(frame.volume))
                .size(px(18.0))
                .flex_none()
                .text_color(rgb(theme.ink())),
        )
        .child(
            div()
                .id("volume-slider")
                .relative()
                .flex_1()
                .min_w(px(0.0))
                .h(px(22.))
                .flex()
                .items_center()
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |notch, event: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        notch.start_volume_drag(bounds.get(), event.position.x, cx);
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
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{
        DISPLAY_TIME, FILL_TIME, STRETCH_RELEASE, STRETCH_RISE, VolumeFeedback, volume_icon,
    };
    use crate::windows::audio::{OutputVolume, Volume, VolumeKeyPresses};

    const NO_KEYS: VolumeKeyPresses = VolumeKeyPresses {
        up: false,
        down: false,
    };

    fn reading(device: &str, percent: u8, muted: bool) -> Option<OutputVolume> {
        Some(OutputVolume {
            device_id: device.into(),
            volume: Volume { percent, muted },
            peak: None,
        })
    }

    #[test]
    fn dismissing_popup_preserves_endpoint_and_allows_next_change() {
        let mut feedback = VolumeFeedback::default();
        let now = Instant::now();
        feedback.update(reading("speakers", 30, false), now, NO_KEYS);
        feedback.update(reading("speakers", 42, false), now, NO_KEYS);
        assert!(feedback.frame(now).is_some());
        feedback.dismiss();
        assert!(feedback.frame(now).is_none());
        assert_eq!(feedback.device_id(), Some("speakers"));
        feedback.update(reading("speakers", 42, false), now, NO_KEYS);
        assert!(feedback.frame(now).is_none());
        feedback.update(reading("speakers", 50, false), now, NO_KEYS);
        assert_eq!(feedback.frame(now).unwrap().volume.percent, 50);
    }

    #[test]
    fn dragging_updates_immediately_and_ignores_stale_polls_until_settled() {
        let mut feedback = VolumeFeedback::default();
        let now = Instant::now();
        feedback.update(reading("speakers", 30, true), now, NO_KEYS);
        assert_eq!(feedback.drag_level(42, now).as_deref(), Some("speakers"));
        let frame = feedback.frame(now).unwrap();
        assert_eq!(frame.fill, 0.42);
        assert!(!frame.volume.muted);
        feedback.update(
            reading("speakers", 30, true),
            now + Duration::from_millis(100),
            NO_KEYS,
        );
        assert_eq!(feedback.frame(now).unwrap().volume.percent, 42);
        feedback.update(
            reading("speakers", 42, false),
            now + Duration::from_millis(125),
            NO_KEYS,
        );
        assert!(feedback.pending.is_none());
        feedback.update(
            reading("headphones", 20, false),
            now + Duration::from_millis(150),
            NO_KEYS,
        );
        assert!(feedback.frame(now).is_none());
        assert_eq!(feedback.device_id(), Some("headphones"));
    }

    #[test]
    fn holding_slider_keeps_it_visible_and_failed_writes_revert_to_hardware() {
        let mut feedback = VolumeFeedback::default();
        let now = Instant::now();
        feedback.update(reading("speakers", 30, false), now, NO_KEYS);
        feedback.drag_level(40, now);
        let later = now + DISPLAY_TIME;
        feedback.hold(later);
        feedback.update(reading("speakers", 30, false), later, NO_KEYS);
        assert_eq!(feedback.frame(later).unwrap().volume.percent, 30);
        assert!(feedback.pending.is_none());
    }

    #[test]
    fn volume_uses_configured_popup_duration() {
        let mut feedback = VolumeFeedback {
            display_time: Some(Duration::from_millis(650)),
            ..Default::default()
        };
        let now = Instant::now();
        feedback.update(reading("speakers", 20, false), now, NO_KEYS);
        feedback.update(reading("speakers", 40, false), now, NO_KEYS);
        assert!(!feedback.update(
            reading("speakers", 40, false),
            now + Duration::from_millis(649),
            NO_KEYS
        ));
        assert!(feedback.update(
            reading("speakers", 40, false),
            now + Duration::from_millis(650),
            NO_KEYS
        ));
        assert!(feedback.visible().is_none());
    }

    #[test]
    fn volume_and_mute_changes_restart_the_display_timer() {
        let mut feedback = VolumeFeedback::default();
        let start = Instant::now();
        assert!(!feedback.update(reading("speakers", 30, false), start, NO_KEYS));
        assert!(feedback.update(reading("speakers", 35, false), start, NO_KEYS));
        assert_eq!(feedback.visible().unwrap().percent, 35);

        let muted_at = start + Duration::from_secs(1);
        assert!(feedback.update(reading("speakers", 35, true), muted_at, NO_KEYS));
        assert!(feedback.visible().unwrap().muted);
        assert!(!feedback.update(reading("speakers", 35, true), start + DISPLAY_TIME, NO_KEYS));
        assert!(feedback.visible().is_some());
        assert!(feedback.update(
            reading("speakers", 35, true),
            muted_at + DISPLAY_TIME,
            NO_KEYS
        ));
        assert_eq!(feedback.visible(), None);
    }

    #[test]
    fn device_switches_and_reconnections_establish_a_new_baseline() {
        let mut feedback = VolumeFeedback::default();
        let now = Instant::now();
        assert!(!feedback.update(reading("speakers", 30, false), now, NO_KEYS));
        assert!(feedback.update(reading("speakers", 35, false), now, NO_KEYS));
        assert!(feedback.update(reading("headphones", 50, true), now, NO_KEYS));
        assert_eq!(feedback.visible(), None);
        assert!(!feedback.update(None, now, NO_KEYS));
        assert!(!feedback.update(reading("headphones", 25, false), now, NO_KEYS));
        assert_eq!(feedback.visible(), None);
        assert!(feedback.update(reading("headphones", 30, false), now, NO_KEYS));
    }

    #[test]
    fn changing_direction_retargets_the_fill_from_its_current_position() {
        let mut feedback = VolumeFeedback::default();
        let start = Instant::now();
        feedback.update(reading("speakers", 20, false), start, NO_KEYS);
        feedback.update(reading("speakers", 80, false), start, NO_KEYS);
        let halfway = start + FILL_TIME / 2;
        let rising = feedback.frame(halfway).unwrap().fill;
        assert!(rising > 0.2 && rising < 0.8);

        feedback.update(reading("speakers", 10, false), halfway, NO_KEYS);
        assert_eq!(feedback.frame(halfway).unwrap().fill, rising);
        let falling = feedback.frame(halfway + FILL_TIME / 2).unwrap().fill;
        assert!(falling > 0.1 && falling < rising);
        let settled = feedback.frame(halfway + FILL_TIME).unwrap();
        assert!((settled.fill - 0.1).abs() < 0.001);
        assert!(!settled.animating);
    }

    #[test]
    fn limits_stretch_outward_and_react_to_extra_volume_key_presses() {
        let mut feedback = VolumeFeedback::default();
        let start = Instant::now();
        feedback.update(reading("speakers", 98, false), start, NO_KEYS);
        feedback.update(reading("speakers", 100, false), start, NO_KEYS);
        assert!(feedback.frame(start + STRETCH_RISE).unwrap().stretch > 0.0);

        let repeated_at = start + STRETCH_RISE + STRETCH_RELEASE;
        assert_eq!(feedback.frame(repeated_at).unwrap().stretch, 0.0);
        assert!(feedback.update(
            reading("speakers", 100, false),
            repeated_at,
            VolumeKeyPresses {
                up: true,
                down: false
            },
        ));
        assert!(feedback.frame(repeated_at + STRETCH_RISE).unwrap().stretch > 0.0);

        let minimum_at = repeated_at + STRETCH_RISE + STRETCH_RELEASE;
        feedback.update(reading("speakers", 0, false), minimum_at, NO_KEYS);
        assert!(feedback.frame(minimum_at + STRETCH_RISE).unwrap().stretch < 0.0);
        let settled_at = minimum_at + STRETCH_RISE + STRETCH_RELEASE;
        assert_eq!(feedback.frame(settled_at).unwrap().stretch, 0.0);
    }

    #[test]
    fn fast_volume_up_repeats_rebound_between_stretches() {
        let mut feedback = VolumeFeedback::default();
        let start = Instant::now();
        let repeat_interval = Duration::from_millis(65);
        feedback.update(reading("speakers", 100, false), start, NO_KEYS);

        for repeat in 0..12 {
            let now = start + repeat_interval * repeat;
            let volume_up = VolumeKeyPresses {
                up: true,
                down: false,
            };
            assert!(feedback.update(reading("speakers", 100, false), now, volume_up));
            let peak = feedback.frame(now + STRETCH_RISE).unwrap().stretch;
            let rebound = feedback.frame(now + repeat_interval).unwrap().stretch;
            assert!(peak - rebound >= 3.0);
        }

        let last_press = start + repeat_interval * 11;
        let settled = feedback
            .frame(last_press + STRETCH_RISE + STRETCH_RELEASE)
            .unwrap();
        assert_eq!(settled.stretch, 0.0);
        assert!(!settled.animating);
    }

    #[test]
    fn speaker_icons_follow_the_volume_bands_and_mute_state() {
        let icon = |percent| {
            volume_icon(Volume {
                percent,
                muted: false,
            })
        };
        assert_ne!(icon(0), icon(1));
        assert_ne!(icon(33), icon(34));
        assert_ne!(icon(66), icon(67));
        assert_eq!(
            volume_icon(Volume {
                percent: 80,
                muted: true
            }),
            icon(0)
        );
    }
}
