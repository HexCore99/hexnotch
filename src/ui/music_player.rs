use super::palette::Palette;
use super::volume::{FillAnimation, fill_for, volume_icon};
use crate::appearance::MusicLayout;
use crate::ui::button::PressFeedback;
use crate::windows::audio::{OutputChange, Volume, change_output};
use std::time::{Duration, Instant};
use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{prelude::*, *};

use crate::windows::media::{MediaAction, NowPlaying, SessionManager};

const BUTTON_ANIMATION: Duration = Duration::from_millis(580);

const WAVELENGTH: usize = 17;

fn wave_points(length: f32, offset: f32) -> impl Iterator<Item = (f32, f32)> {
    // Integer sample positions repeat every wavelength. Only the taper near
    // the thumb depends on the full length, including its fractional last pixel.
    let cycle: [f32; WAVELENGTH] = std::array::from_fn(|i| {
        3. * ((i as f32 - offset) * std::f32::consts::TAU / WAVELENGTH as f32).sin()
    });
    (0..=length.ceil() as usize).map(move |i| {
        let x = (i as f32).min(length);
        let taper = ((length - x) / 12.).clamp(0., 1.);
        (x, 12. + taper * cycle[i % WAVELENGTH])
    })
}

fn played_wave(length: f32, color: u32, offset: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            if length < 2. {
                return;
            }
            let mut wave = PathBuilder::stroke(px(3.));
            // Sample the same wavelength at every position so seeking only moves the end.
            for (i, (x, y)) in wave_points(length, offset).enumerate() {
                let p = bounds.origin + point(px(x), px(y));
                if i == 0 {
                    wave.move_to(p)
                } else {
                    wave.line_to(p)
                }
            }
            if let Ok(path) = wave.build() {
                window.paint_path(path, rgb(color));
            }
        },
    )
    .absolute()
    .inset_0()
}

#[derive(Clone, Copy, PartialEq)]
enum Slider {
    Seek,
    Volume,
}

fn fraction(x: Pixels, left: Pixels, width: f32) -> f32 {
    (f32::from(x - left) / width).clamp(0., 1.)
}

fn save_snapshot(track: &NowPlaying, cx: &App) {
    if let Some(snapshot) = track.snapshot() {
        cx.background_executor()
            .spawn(async move { snapshot.save() })
            .detach();
    }
}

fn set_output(change: OutputChange, cx: &App) {
    cx.background_executor()
        .spawn(async move {
            if let Err(error) = change_output(change) {
                crate::diagnostic_error!("Could not adjust audio output: {error}");
            }
        })
        .detach();
}

#[derive(Default)]
struct TimelineRecovery {
    key: Option<u64>,
    missing: u8,
    attempted: bool,
    cancel: Rc<Cell<bool>>,
}

impl TimelineRecovery {
    fn observe(&mut self, key: Option<u64>, eligible: bool) -> bool {
        if self.key != key {
            self.cancel.set(true);
            *self = Self {
                key,
                ..Self::default()
            };
        }
        if !eligible || key.is_none() || self.attempted {
            self.missing = 0;
            return false;
        }
        self.missing += 1;
        // Give normal metadata updates three 200 ms polling intervals.
        if self.missing < 4 {
            return false;
        }
        self.attempted = true;
        self.cancel = Rc::default();
        true
    }
}

#[derive(Default)]
pub struct MusicPlayer {
    wave_started: Option<Instant>,
    pressed: Option<(&'static str, Instant)>,
    pub(super) theme: Palette,
    width: f32,
    height: f32,
    volume: Option<Volume>,
    volume_fill: Option<FillAnimation>,
    pending_volume: Option<(f32, Instant)>,
    drag: Option<(Slider, f32)>,
    track: Option<NowPlaying>,
    recovery: TimelineRecovery,
    refresh_task: Option<Task<()>>,
    layout: MusicLayout,
    artwork: Option<Arc<RenderImage>>,
    artwork_task: Option<Task<()>>,
}

pub(super) struct ArtworkChanged(pub Option<Arc<RenderImage>>);
impl EventEmitter<ArtworkChanged> for MusicPlayer {}

impl MusicPlayer {
    pub fn new((theme, width, height, layout): (Palette, f32, f32, MusicLayout)) -> Self {
        Self {
            theme,
            width,
            height,
            layout,
            ..Self::default()
        }
    }
    pub fn set_style(
        &mut self,
        (theme, width, height, layout): (Palette, f32, f32, MusicLayout),
        cx: &mut Context<Self>,
    ) {
        self.theme = theme;
        self.width = width;
        self.height = height;
        if self.layout != layout {
            self.layout = layout;
            if layout == MusicLayout::Classic {
                cx.emit(ArtworkChanged(None));
            }
            self.load_artwork(cx);
        }
        cx.notify();
    }

    pub fn unload(&mut self, cx: &mut Context<Self>) {
        self.set_visible(false, cx);
        self.update_track(None, cx);
        self.volume = None;
        self.pressed = None;
    }

    pub fn set_visible(&mut self, visible: bool, cx: &mut Context<Self>) {
        if !visible {
            self.drag = None;
            self.recovery.missing = 0;
            self.volume_fill = None;
            self.pending_volume = None;
            // Dropping the task stops the refresh loop while the notch is closed.
            self.refresh_task = None;
            // Keep the last sample and let an in-flight cover finish. Only
            // unloading the page or changing songs should discard them.
            return;
        }

        self.start_refresh(Duration::ZERO, cx);
    }

    fn start_refresh(&mut self, mut delay: Duration, cx: &mut Context<Self>) {
        // Replacing this task also cancels a read started before a control click.
        self.refresh_task = Some(cx.spawn(async move |this, cx| {
            let mut misses = 0;
            let mut incomplete = 0;
            loop {
                let executor = cx.background_executor().clone();
                if !delay.is_zero() {
                    executor.timer(delay).await;
                }
                // A media provider can stall or keep returning a cached session
                // after Windows starts. Reacquire it without closing the player.
                let mut track = futures_lite::future::or(
                    async {
                        let manager = SessionManager::connect().await?;
                        NowPlaying::read(&manager).await
                    },
                    async {
                        executor.timer(Duration::from_secs(3)).await;
                        None
                    },
                )
                .await;
                if let Some(next) = track.as_mut() {
                    incomplete = if next.timeline.duration == 0 {
                        (incomplete + 1).min(6)
                    } else {
                        0
                    };
                    if incomplete == 1
                        && this
                            .update(cx, |player, _| player.track.is_none())
                            .unwrap_or(false)
                        && let Some(key) = next.cache_key()
                        && let Some(saved) = executor
                            .spawn(
                                async move { crate::windows::media::PlaybackSnapshot::load(key) },
                            )
                            .await
                    {
                        next.restore(saved);
                    }
                }
                misses = if track.is_some() {
                    0
                } else {
                    (misses + 1).min(3)
                };
                delay = if misses == 0 && (1..=5).contains(&incomplete) {
                    Duration::from_millis(200)
                } else if matches!(misses, 1 | 2) {
                    Duration::from_millis(300)
                } else {
                    Duration::from_secs(1)
                };
                let Ok(recovering) = this.update(cx, |player, cx| {
                    if track.is_some() || (misses == 3 && player.track.is_some()) {
                        player.update_track(track, cx);
                    } else {
                        player.recovery.missing = 0;
                        return false;
                    }
                    let Some(track) = &player.track else {
                        return false;
                    };
                    if !player
                        .recovery
                        .observe(track.cache_key(), track.needs_zen_refresh())
                    {
                        return false;
                    }
                    let track = track.clone();
                    let cancel = player.recovery.cancel.clone();
                    // Closing the panel cancels polling, never the matching resume.
                    cx.spawn(async move |_, cx| {
                        track
                            .refresh_zen_timeline(cx.background_executor(), &cancel)
                            .await;
                    })
                    .detach();
                    true
                }) else {
                    break;
                };
                if recovering {
                    delay = Duration::from_millis(400);
                }
            }
        }));
    }

    fn refresh_after_action(
        &mut self,
        previous: &NowPlaying,
        accepted: Option<MediaAction>,
        cx: &mut Context<Self>,
    ) {
        if self.refresh_task.is_none() {
            return;
        }
        let Some(track) = self
            .track
            .as_mut()
            .filter(|track| track.same_track(previous))
        else {
            return;
        };
        if let Some(action) = accepted {
            track.action_accepted(action);
            if matches!(action, MediaAction::Play | MediaAction::Pause) {
                save_snapshot(track, cx);
            }
            if track.playing {
                self.wave_started.get_or_insert_with(Instant::now);
            } else {
                self.wave_started = None;
            }
            cx.notify();
        }
        self.start_refresh(Duration::from_millis(150), cx);
    }

    fn update_track(&mut self, mut track: Option<NowPlaying>, cx: &mut Context<Self>) {
        if let (Some(previous), Some(next)) = (&self.track, &mut track) {
            next.continue_timeline(previous);
        }
        let same_artwork = match (&self.track, &track) {
            (Some(previous), Some(next)) => previous.has_same_artwork(next),
            (None, None) => true,
            _ => false,
        };
        if track.as_ref().is_some_and(|t| t.playing) {
            self.wave_started.get_or_insert_with(Instant::now);
        } else {
            self.wave_started = None;
        }
        if let Some(next) = &track
            && next.should_save(self.track.as_ref())
        {
            save_snapshot(next, cx);
        }
        self.track = track;

        if !same_artwork {
            if matches!(self.drag, Some((Slider::Seek, _))) {
                self.drag = None;
            }
            self.load_artwork(cx);
        }

        cx.notify();
    }

    fn load_artwork(&mut self, cx: &mut Context<Self>) {
        // Cancel the old load before a different track can replace the cover.
        self.artwork_task = None;
        if let Some(old) = self.artwork.take() {
            cx.drop_image(old, None);
        }
        let layout = self.layout;
        if let Some(track) = self.track.clone() {
            let svg_renderer = cx.svg_renderer();
            self.artwork_task = Some(cx.spawn(async move |this, cx| {
                let artwork = if let Some((content_type, bytes)) = track.read_artwork().await {
                    cx.background_executor()
                        .spawn(async move {
                            let format = artwork_format(&content_type, &bytes)?;
                            let cover = decode_cover(format, &bytes, svg_renderer)?;
                            Some(match layout {
                                MusicLayout::Classic => cover_thumbnail(cover),
                                MusicLayout::Panorama => panorama(cover),
                            })
                        })
                        .await
                } else {
                    None
                };
                let _ = this.update(cx, |player, cx| {
                    if player.layout != layout {
                        return;
                    }
                    match layout {
                        MusicLayout::Classic => {
                            player.artwork = artwork;
                            cx.notify();
                        }
                        MusicLayout::Panorama => cx.emit(ArtworkChanged(artwork)),
                    }
                });
            }));
        } else if layout == MusicLayout::Panorama {
            cx.emit(ArtworkChanged(None));
        }
    }

    pub fn set_volume(&mut self, volume: Option<Volume>, cx: &mut Context<Self>) {
        let settled = self.pending_volume.is_some_and(|(target, deadline)| {
            Instant::now() >= deadline
                || volume.is_some_and(|v| (f32::from(v.percent) / 100. - target).abs() < 0.01)
        });
        if settled {
            self.pending_volume = None;
        }
        if settled || self.volume != volume {
            self.volume = volume;
            cx.notify();
        }
    }

    fn slider(
        &self,
        kind: Slider,
        value: f32,
        enabled: bool,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let seek = kind == Slider::Seek;
        let width = if seek { self.width } else { 96. };
        let left = Rc::new(Cell::new(px(0.)));
        let origin = left.clone();
        let motion = cx.listener(move |player, event: &MouseMoveEvent, _, cx| {
            if matches!(player.drag, Some((active, _)) if active == kind) {
                player.drag = (event.pressed_button == Some(MouseButton::Left))
                    .then(|| (kind, fraction(event.position.x, origin.get(), width)));
                cx.notify();
            }
        });
        let origin = left.clone();
        let release = cx.listener(move |player, event: &MouseUpEvent, _, cx| {
            if event.button != MouseButton::Left
                || !matches!(player.drag, Some((active, _)) if active == kind)
            {
                return;
            }
            player.drag = None;
            let pos = fraction(event.position.x, origin.get(), width);
            if enabled {
                if seek {
                    if let Some(track) = player.track.as_mut().filter(|t| t.timeline.can_seek) {
                        track.timeline.elapsed = pos as f64 * track.timeline.duration as f64;
                        track.sampled_at = Instant::now();
                        let track = track.clone();
                        cx.spawn(async move |this, cx| {
                            let applied = track.seek(pos).await.unwrap_or(false);
                            let _ = this.update(cx, |player, cx| {
                                if applied {
                                    save_snapshot(&track, cx);
                                } else if let Some(current) =
                                    player.track.as_mut().filter(|t| t.same_track(&track))
                                {
                                    current.reset_seek();
                                }
                                player.refresh_after_action(&track, None, cx)
                            });
                        })
                        .detach();
                    }
                } else {
                    // Keep the released value through stale system volume polls.
                    player.pending_volume =
                        Some((pos, Instant::now() + Duration::from_millis(350)));
                    set_output(OutputChange::Level(pos), cx);
                }
            }
            cx.notify();
        });
        let origin = left.clone();
        let thumb = if seek { 4. } else { 10. };
        let x = (value * width).clamp(thumb / 2., width - thumb / 2.);
        // An indeterminate wave has no thumb or implied seek position.
        let waiting = seek
            && self
                .track
                .as_ref()
                .is_some_and(|t| t.timeline.duration == 0);
        let gap = if seek { 6. } else { 0. };
        let bar = |offset: f32, w: f32, color: u32| {
            div()
                .absolute()
                .left(px(offset))
                .top(px(10.))
                .h(px(4.))
                .w(px(w.max(0.)))
                .rounded_full()
                .bg(rgb(color))
        };
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(24.))
            .child(
                match self.wave_started.filter(|_| seek && !cx.reduce_motion()) {
                    Some(start) => played_wave(
                        if waiting { width } else { x - gap },
                        self.theme.accent(),
                        ((start.elapsed().as_secs_f64() * 12.) % WAVELENGTH as f64) as f32,
                    )
                    .into_any_element(),
                    None => bar(0., x - gap, self.theme.accent()).into_any_element(),
                },
            )
            .child(bar(
                x + gap,
                if waiting && self.wave_started.is_some() && !cx.reduce_motion() {
                    0.
                } else {
                    width - x - gap
                },
                self.theme.border,
            ))
            .when(enabled || (seek && value > 0.), |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(x - thumb / 2.))
                        .top(px(if seek { 3. } else { 7. }))
                        .w(px(thumb))
                        .h(px(if seek { 18. } else { 10. }))
                        .rounded_full()
                        .bg(rgb(self.theme.ink())),
                )
            })
            .when(enabled, |d| {
                d.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |player, event: &MouseDownEvent, _, cx| {
                        player.drag = Some((kind, fraction(event.position.x, left.get(), width)));
                        cx.notify();
                    }),
                )
            })
            .child(
                canvas(
                    move |bounds, _, _| origin.set(bounds.origin.x),
                    move |_, (), window, _| {
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                motion(event, window, cx)
                            }
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Capture {
                                release(event, window, cx)
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    fn button(
        &self,
        id: &'static str,
        icon: &'static str,
        action: MediaAction,
        enabled: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let pulse = self
            .pressed
            .filter(|(key, _)| *key == id)
            .map_or(0., |(_, start)| {
                let t = (start.elapsed().as_secs_f32() / BUTTON_ANIMATION.as_secs_f32()).min(1.);
                (t * 3. * std::f32::consts::PI).sin() * (1. - t).powi(2)
            });
        let shift = match id {
            "previous" => -6.,
            "next" => 6.,
            _ => 0.,
        };
        let classic = self.layout == MusicLayout::Classic;
        let primary = !classic && id == "play-pause" && enabled;
        let size = match (classic, id == "play-pause") {
            (true, true) => 28.,
            (true, false) => 21.,
            (false, true) => 22.,
            (false, false) => 18.,
        };
        div()
            .id(id)
            .w(px(42.0))
            .h(px(if classic { 29. } else { 42. }))
            .flex()
            .items_center()
            .justify_center()
            .when(classic, |b| b.rounded_md())
            .when(!classic, |b| b.rounded_full())
            .when(primary, |b| b.bg(rgb(self.theme.ink())))
            .child(
                crate::icons::colored(
                    icon,
                    size * (1. - 0.32 * pulse),
                    self.theme.light() != primary,
                )
                .when(!enabled, |i| i.text_color(rgb(self.theme.muted())))
                .relative()
                .left(px(shift * pulse)),
            )
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| {
                        style.bg(rgb(if primary {
                            self.theme.muted()
                        } else {
                            self.theme.hover
                        }))
                    })
                    .on_press(cx.listener(move |player, _, _, cx| {
                        if !cx.reduce_motion() {
                            player.pressed = Some((id, Instant::now()));
                            cx.notify();
                        }
                        if let Some(track) = player.track.clone() {
                            player.recovery.cancel.set(true);
                            player.recovery.missing = 0;
                            cx.spawn(async move |this, cx| {
                                let accepted = track.send_action(action).await.unwrap_or(false);
                                let _ = this.update(cx, |player, cx| {
                                    player.refresh_after_action(
                                        &track,
                                        accepted.then_some(action),
                                        cx,
                                    )
                                });
                            })
                            .detach();
                        }
                    }))
            })
    }
}

impl Render for MusicPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let reduced = cx.reduce_motion();
        self.pressed = self.pressed.filter(|(_, started)| {
            !reduced && now.saturating_duration_since(*started) < BUTTON_ANIMATION
        });
        let track = self.track.as_ref();
        let title = match track {
            Some(track) if !track.title.is_empty() => track.title.as_str(),
            Some(_) => "Unknown track",
            None => "Not Playing",
        };
        let artist = track.map_or("", |track| track.artist.as_str());
        let (elapsed, duration) = track.map_or((0., 0), |track| {
            (track.position(now), track.timeline.duration)
        });
        let unknown = track.is_some() && duration == 0;
        let progress = match self.drag {
            Some((Slider::Seek, p)) => p,
            _ => elapsed as f32 / duration.max(1) as f32,
        };
        let elapsed = (progress * duration as f32).floor() as u64;
        let target = match self.drag {
            Some((Slider::Volume, p)) => p,
            _ => self
                .pending_volume
                .map_or_else(|| self.volume.map_or(0., fill_for), |(p, _)| p),
        };
        let fill = self
            .volume_fill
            .get_or_insert_with(|| FillAnimation::at(target, now));
        if reduced || self.volume.is_none() {
            *fill = FillAnimation::at(target, now);
        }
        fill.retarget(target, now);
        let playing = track.is_some_and(|track| track.playing);
        if !reduced && (playing || self.pressed.is_some() || fill.active(now)) {
            window.request_animation_frame();
        }
        let level = fill.sample(now);
        let (play_icon, play_action, can_play_pause) = if playing {
            (
                "pause.svg",
                MediaAction::Pause,
                track.is_some_and(|track| track.can_pause),
            )
        } else {
            (
                "play.svg",
                MediaAction::Play,
                track.is_some_and(|track| track.can_play),
            )
        };

        let classic = self.layout == MusicLayout::Classic;
        let compact = self.height < 165.;
        let controls = div()
            .flex_none()
            .flex()
            .when(classic, |d| d.flex_col().gap(px(9.)))
            .when(!classic, |d| d.items_center().justify_between())
            .child(
                div()
                    .flex()
                    .items_center()
                    .child(self.button(
                        "previous",
                        "previous.svg",
                        MediaAction::Previous,
                        track.is_some_and(|t| t.can_previous),
                        cx,
                    ))
                    .child(self.button("play-pause", play_icon, play_action, can_play_pause, cx))
                    .child(self.button(
                        "next",
                        "next.svg",
                        MediaAction::Next,
                        track.is_some_and(|t| t.can_next),
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .id("mute-output")
                            .size(px(24.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .child(
                                self.theme
                                    .icon(self.volume.map_or("volume-mute.svg", volume_icon), 15.),
                            )
                            .when(self.volume.is_some(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgb(self.theme.hover)))
                                    .on_press(|_, _, cx| set_output(OutputChange::ToggleMute, cx))
                            }),
                    )
                    .child(self.slider(Slider::Volume, level, self.volume.is_some(), cx)),
            );
        let column = div()
            .w(px(self.width))
            .h(px(self.height))
            .flex()
            .flex_col()
            .justify_center();
        let (column, footer) = if classic {
            let accent = if self.theme.color() == 0 {
                0x8980ff
            } else {
                self.theme.accent()
            };
            let cover = div()
                .relative()
                .size(px(82.))
                .flex_none()
                .rounded_xl()
                .bg(rgb(self.theme.card))
                .flex()
                .items_center()
                .justify_center()
                .when_some(self.artwork.clone(), |tile, art| {
                    tile.child(
                        img(art)
                            .size_full()
                            .rounded_xl()
                            .object_fit(ObjectFit::Cover),
                    )
                })
                .when(self.artwork.is_none(), |tile| {
                    tile.child(self.theme.icon("music.svg", 34.))
                })
                .when(self.artwork.is_some(), |tile| {
                    tile.child(
                        div()
                            .absolute()
                            .bottom(px(-3.))
                            .right(px(-3.))
                            .size(px(26.))
                            .rounded_lg()
                            .border_2()
                            .border_color(rgb(self.theme.color()))
                            .bg(rgb(accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                svg()
                                    .path("music.svg")
                                    .size(px(14.))
                                    .text_color(rgb(self.theme.on_accent())),
                            ),
                    )
                });
            let details = div()
                .flex_1()
                .min_w(px(0.))
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(px(18.))
                        .font_weight(FontWeight::BOLD)
                        .child(title.to_owned()),
                )
                .when(!artist.is_empty(), |d| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .text_color(rgb(accent))
                            .child(artist.to_owned()),
                    )
                })
                .when_some(track, |d, t| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(rgb(self.theme.muted()))
                            .child(t.source_name().to_owned()),
                    )
                });

            let extra = (self.height - crate::notch_geometry::PANEL_HEIGHT).max(0.);
            let row = div()
                .flex()
                .items_center()
                .gap(px(14.))
                .mb(px(8. + (extra * 0.5).min(60.)))
                .child(cover)
                .child(details)
                .child(controls);
            (column.child(row), None)
        } else {
            let subtitle = match (artist, track) {
                ("", Some(t)) => t.source_name().to_owned(),
                (_, Some(t)) => format!("{} {} {}", artist, '\u{b7}', t.source_name()),
                _ => String::new(),
            };
            let details = div()
                .flex_none()
                .w(px(self.width * 0.63))
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(px(if compact { 22. } else { 28. }))
                        .line_height(px(if compact { 26. } else { 34. }))
                        .font_weight(FontWeight::BOLD)
                        .child(title.to_owned()),
                )
                .when(!subtitle.is_empty(), |d| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .text_color(rgb(self.theme.muted()))
                            .child(subtitle),
                    )
                });

            (
                column.child(details.mb(px(if compact { 2. } else { 12. }))),
                Some(controls.mt(px(if compact { 2. } else { 10. }))),
            )
        };
        column
            .child(self.slider(
                Slider::Seek,
                progress,
                track.is_some_and(|t| t.timeline.can_seek),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(11.))
                    .text_color(rgb(self.theme.muted()))
                    .child(if unknown {
                        "--:--".to_owned()
                    } else {
                        format_time(elapsed)
                    })
                    .child(if unknown {
                        "Duration unavailable".to_owned()
                    } else {
                        format!("-{}", format_time(duration.saturating_sub(elapsed)))
                    }),
            )
            .children(footer)
    }
}

// Keep a three-times DPI cover for the 82px tile instead of retaining the
// original album image. Crop to match the tile's ObjectFit::Cover.
fn cover_thumbnail(cover: image::DynamicImage) -> Arc<RenderImage> {
    let side = cover.width().min(cover.height());
    let square = cover.crop_imm(
        (cover.width() - side) / 2,
        (cover.height() - side) / 2,
        side,
        side,
    );
    let pixels = if side > 246 {
        square.thumbnail(246, 246)
    } else {
        square
    };
    super::notifications::render_image(pixels.into_rgba8())
}

// Build the detail mask once on the background executor. Alpha lets the
// selected theme show through under the labels, navigation and sliders.
fn panorama(cover: image::DynamicImage) -> Arc<RenderImage> {
    use image::imageops::FilterType::{CatmullRom, Triangle};
    let width = cover.width().clamp(2, 960);
    let height = (width * 264 / 505).max(1);
    // Crop before scaling so unusually tall or wide media cannot inflate the intermediate bitmap.
    let crop_w = cover
        .width()
        .min((cover.height().saturating_mul(505) / 264).max(1));
    let crop_h = cover
        .height()
        .min((cover.width().saturating_mul(264) / 505).max(1));
    let mut sharp = cover
        .crop_imm(
            (cover.width() - crop_w) / 2,
            (cover.height() - crop_h) / 2,
            crop_w,
            crop_h,
        )
        .resize_exact(width, height, Triangle)
        .into_rgba8();
    let small = image::imageops::resize(&sharp, 64, 34, Triangle);
    let blurred = image::imageops::blur(&small, 2.);
    let soft = image::imageops::resize(&blurred, width, height, CatmullRom);
    for (x, y, pixel) in sharp.enumerate_pixels_mut() {
        let (u, v) = (x as f32 / width as f32, y as f32 / height as f32);
        let ramp = |t: f32| super::animation::smoothstep(t.clamp(0., 1.));
        let detail = ramp((u - 0.53) / 0.26) * ramp((v - 0.14) / 0.14) * ramp((0.46 - v) / 0.13);
        let blurred = soft.get_pixel(x, y);
        for channel in 0..4 {
            let a = blurred[channel] as f32;
            pixel[channel] = (a + (pixel[channel] as f32 - a) * detail).round() as u8;
        }
        pixel[3] = (pixel[3] as f32 * (0.21 + 0.69 * detail)) as u8;
    }
    super::notifications::render_image(sharp)
}

fn decode_cover(
    format: ImageFormat,
    bytes: &[u8],
    svg_renderer: SvgRenderer,
) -> Option<image::DynamicImage> {
    // Covers are static. GPUI's animation loader would retain every GIF or
    // WebP frame while we copy the first one into the thumbnail.
    let raster = match format {
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Webp => image::ImageFormat::WebP,
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        ImageFormat::Tiff => image::ImageFormat::Tiff,
        ImageFormat::Ico => image::ImageFormat::Ico,
        ImageFormat::Pnm => image::ImageFormat::Pnm,
        ImageFormat::Svg => {
            let frame = svg_renderer.render_single_frame(bytes, 1.).ok()?;
            let size = frame.size(0);
            let mut pixels = image::RgbaImage::from_raw(
                size.width.0 as u32,
                size.height.0 as u32,
                frame.as_bytes(0)?.to_vec(),
            )?;
            for pixel in pixels.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            return Some(image::DynamicImage::ImageRgba8(pixels));
        }
    };
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), raster);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

fn artwork_format(content_type: &str, bytes: &[u8]) -> Option<ImageFormat> {
    // Some media apps provide a generic content type for their artwork.
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(ImageFormat::Gif),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some(ImageFormat::Webp),
        _ => ImageFormat::from_mime_type(content_type),
    }
}

fn format_time(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

#[cfg(test)]
mod tests {
    use super::{format_time, fraction};
    use crate::ui::notch::PAGE_BODY_WIDTH;
    use gpui::px;

    #[test]
    fn recovery_requires_consecutive_missing_samples_and_runs_once_per_track() {
        let mut recovery = super::TimelineRecovery::default();
        for _ in 0..6 {
            assert!(!recovery.observe(None, true));
        }
        for key in [1, 2, 1] {
            for _ in 0..3 {
                assert!(!recovery.observe(Some(key), true));
            }
            assert!(!recovery.observe(Some(key), false));
            for _ in 0..3 {
                assert!(!recovery.observe(Some(key), true));
            }
            assert!(recovery.observe(Some(key), true));
            assert!(!recovery.observe(Some(key), false));
            for _ in 0..10 {
                assert!(!recovery.observe(Some(key), true));
            }
        }
        let previous = recovery.cancel.clone();
        assert!(!recovery.observe(Some(3), true));
        assert!(previous.get());
    }

    #[test]
    fn volume_redraws_do_not_restart_or_jump_the_animation() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let mut fill = super::FillAnimation::at(0.2, start);
        fill.retarget(0.9, start);
        let mid = start + Duration::from_millis(55);
        let level = fill.sample(mid);
        assert!(level > 0.2 && level < 0.9);
        fill.retarget(0.1, mid);
        assert_eq!(fill.sample(mid), level);
        for frame in 1..=15 {
            let now = mid + Duration::from_millis(frame * 16);
            fill.retarget(0.1, now);
            assert!(fill.sample(now) <= level);
        }
        let end = mid + Duration::from_millis(240);
        assert_eq!(fill.sample(end), 0.1);
        assert!(!fill.active(end));
    }

    #[test]
    fn animated_cover_uses_only_the_first_frame_with_generic_content_type() {
        let mut bytes = Vec::new();
        let red = image::Rgba([255, 0, 0, 255]);
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for color in [red, image::Rgba([0, 0, 255, 255])] {
                let pixels = image::RgbaImage::from_pixel(8, 6, color);
                encoder.encode_frame(image::Frame::new(pixels)).unwrap();
            }
        }
        let format = super::artwork_format("application/octet-stream", &bytes).unwrap();
        let cover = super::decode_cover(
            format,
            &bytes,
            gpui::SvgRenderer::new(std::sync::Arc::new(())),
        )
        .unwrap()
        .into_rgba8();
        assert_eq!(cover.dimensions(), (8, 6));
        assert!(cover.pixels().all(|pixel| *pixel == red));
    }

    #[test]
    fn classic_cover_is_square_and_bounded() {
        let tile = super::cover_thumbnail(image::DynamicImage::new_rgba8(640, 480));
        assert_eq!(tile.as_bytes(0).unwrap().len(), 246 * 246 * 4);
    }

    #[test]
    fn panorama_keeps_detail_away_from_chrome_and_bounds_memory() {
        let cover = super::panorama(image::DynamicImage::ImageRgba8(
            image::RgbaImage::from_pixel(1250, 1000, image::Rgba([255, 100, 20, 255])),
        ));
        let pixels = cover.as_bytes(0).unwrap();
        assert_eq!(pixels.len(), 960 * 501 * 4);
        let alpha = |x: usize, y: usize| pixels[4 * (y * 960 + x) + 3];
        assert!(alpha(810, 160) > 210);
        assert!(
            alpha(810, 240) < 70
                && alpha(100, 160) < 70
                && alpha(810, 460) < 70
                && alpha(810, 20) < 70
        );
    }

    #[test]
    fn slider_accounts_for_window_offset_and_clamps_drag() {
        for width in [PAGE_BODY_WIDTH, 96.] {
            let left = px(73.);
            assert_eq!(fraction(px(50.), left, width), 0.);
            assert_eq!(fraction(left + px(width / 2.), left, width), 0.5);
            assert_eq!(fraction(left + px(width + 30.), left, width), 1.);
        }
    }

    #[test]
    fn wave_travels_right_and_meets_the_marker_at_the_center() {
        let y = |x, offset| super::wave_points(80., offset).nth(x).unwrap().1;
        assert!((y(24, 0.) - y(36, 12.)).abs() < 0.0001);
        for length in [2., 16.5, 80., 457.25, 792.] {
            for offset in [0., 6.25, 16.9] {
                for (x, y) in super::wave_points(length, offset) {
                    let taper = ((length - x) / 12.).clamp(0., 1.);
                    let expected =
                        12. + 3. * taper * ((x - offset) * std::f32::consts::TAU / 17.).sin();
                    assert!((y - expected).abs() < 0.0002);
                }
                assert_eq!(
                    super::wave_points(length, offset).last(),
                    Some((length, 12.))
                );
            }
        }
    }

    #[test]
    fn playback_labels_use_minutes_and_padded_seconds() {
        assert_eq!(format_time(0), "0:00");
        assert_eq!(format_time(188), "3:08");
    }
}
