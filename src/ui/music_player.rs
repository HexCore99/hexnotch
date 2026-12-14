use super::volume::{FillAnimation, fill_for, volume_icon};
use crate::appearance::Background;
use crate::ui::button::PressFeedback;
use crate::windows::audio::{OutputChange, Volume, change_output};
use std::time::{Duration, Instant};
use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui::{prelude::*, *};

use crate::windows::media::{MediaAction, NowPlaying, SessionManager};

const BUTTON_ANIMATION: Duration = Duration::from_millis(580);

fn wave_y(x: f32, length: f32, offset: f32) -> f32 {
    let taper = ((length - x) / 12.).clamp(0., 1.);
    12. + 3. * taper * ((x - offset) * std::f32::consts::TAU / 17.).sin()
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
            for i in 0..=length.ceil() as usize {
                let x = (i as f32).min(length);
                let y = wave_y(x, length, offset);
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
                eprintln!("Could not adjust audio output: {error}");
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
    theme: Background,
    width: f32,
    height: f32,
    volume: Option<Volume>,
    volume_fill: Option<FillAnimation>,
    pending_volume: Option<(f32, Instant)>,
    drag: Option<(Slider, f32)>,
    track: Option<NowPlaying>,
    recovery: TimelineRecovery,
    refresh_task: Option<Task<()>>,
    artwork: Option<Arc<RenderImage>>,
    artwork_task: Option<Task<()>>,
}

impl MusicPlayer {
    pub fn new((theme, width, height): (Background, f32, f32)) -> Self {
        Self {
            theme,
            width,
            height,
            ..Self::default()
        }
    }
    pub fn set_style(
        &mut self,
        (theme, width, height): (Background, f32, f32),
        cx: &mut Context<Self>,
    ) {
        self.theme = theme;
        self.width = width;
        self.height = height;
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
            // Cancel the old load before a different track can replace the cover.
            self.artwork_task = None;
            if let Some(artwork) = self.artwork.take() {
                cx.drop_image(artwork, None);
            }
            if let Some(track) = self.track.clone() {
                let svg_renderer = cx.svg_renderer();
                self.artwork_task = Some(cx.spawn(async move |this, cx| {
                    let Some((content_type, bytes)) = track.read_artwork().await else {
                        return;
                    };
                    let artwork = cx
                        .background_executor()
                        .spawn(async move {
                            let format = artwork_format(&content_type, &bytes)?;
                            if matches!(format, ImageFormat::Png | ImageFormat::Jpeg) {
                                return cover_thumbnail(&bytes);
                            }
                            Image::from_bytes(format, bytes)
                                .to_image_data(svg_renderer)
                                .ok()
                        })
                        .await;
                    let _ = this.update(cx, |player, cx| {
                        player.artwork = artwork;
                        cx.notify();
                    });
                }));
            }
        }

        cx.notify();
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
            .child(match self.wave_started.filter(|_| seek) {
                Some(start) => played_wave(
                    if waiting { width } else { x - gap },
                    self.theme.accent(),
                    ((start.elapsed().as_secs_f64() * 12.) % 17.) as f32,
                )
                .into_any_element(),
                None => bar(0., x - gap, self.theme.accent()).into_any_element(),
            })
            .child(bar(
                x + gap,
                if waiting && self.wave_started.is_some() {
                    0.
                } else {
                    width - x - gap
                },
                if self.theme == Background::Light {
                    0xa6a6ba
                } else if seek {
                    0x303030
                } else {
                    0x233749
                },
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
                        .bg(rgb(0xffffff)),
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
        let size = if id == "play-pause" { 28. } else { 21. };
        div()
            .id(id)
            .w(px(42.0))
            .h(px(29.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_md()
            .child(
                svg()
                    .path(icon)
                    .text_color(rgb(if enabled { self.theme.ink() } else { 0x626262 }))
                    .relative()
                    .left(px(shift * pulse))
                    .size(px(size * (1. - 0.32 * pulse))),
            )
            .when(enabled, |button| {
                button
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x222222)))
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
        if let Some((_, started)) = self.pressed {
            if started.elapsed() < BUTTON_ANIMATION && !cx.reduce_motion() {
                window.request_animation_frame();
            } else {
                self.pressed = None;
            }
        }
        let accent = if self.theme == Background::Black {
            0x8980ff
        } else {
            self.theme.accent()
        };
        let track = self.track.as_ref();
        let title = match track {
            Some(track) if !track.title.is_empty() => track.title.as_str(),
            Some(_) => "Unknown track",
            None => "Not Playing",
        };
        let artist = track.map_or("", |track| track.artist.as_str());
        let (elapsed, duration) = track.map_or((0., 0), |track| {
            if track.playing {
                window.request_animation_frame();
            }
            (track.position(Instant::now()), track.timeline.duration)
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
        let now = Instant::now();
        let fill = self
            .volume_fill
            .get_or_insert_with(|| FillAnimation::at(target, now));
        if cx.reduce_motion() || self.volume.is_none() {
            *fill = FillAnimation::at(target, now);
        }
        fill.retarget(target, now);
        if fill.active(now) {
            window.request_animation_frame();
        }
        let level = fill.sample(now);
        let playing = track.is_some_and(|track| track.playing);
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

        let cover = div()
            .relative()
            .size(px(82.))
            .flex_none()
            .rounded_xl()
            .bg(rgb(0x182535))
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
                tile.child(
                    svg()
                        .path("music.svg")
                        .size(px(34.))
                        .text_color(rgb(accent)),
                )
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
                        .border_color(rgb(0x080808))
                        .bg(rgb(accent))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            svg()
                                .path("music.svg")
                                .size(px(14.))
                                .text_color(rgb(0x102032)),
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
        let controls = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(9.))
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
                                svg()
                                    .path(self.volume.map_or("volume-mute.svg", volume_icon))
                                    .size(px(15.))
                                    .text_color(rgb(self.theme.muted())),
                            )
                            .when(self.volume.is_some(), |d| {
                                d.cursor_pointer()
                                    .hover(|s| s.bg(rgb(0x222222)))
                                    .on_press(|_, _, cx| set_output(OutputChange::ToggleMute, cx))
                            }),
                    )
                    .child(self.slider(Slider::Volume, level, self.volume.is_some(), cx)),
            );
        let extra = (self.height - crate::notch_geometry::PANEL_HEIGHT).max(0.);
        let track_gap = 8. + (extra * 0.5).min(60.);
        div()
            .w(px(self.width))
            .h(px(self.height))
            .flex()
            .flex_col()
            .justify_center()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .mb(px(track_gap))
                    .child(cover)
                    .child(details)
                    .child(controls),
            )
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
    }
}

// Keep a three-times DPI cover for the 82px tile instead of retaining the
// original album image. Crop to match the tile's ObjectFit::Cover.
fn cover_thumbnail(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let cover = image::load_from_memory(bytes).ok()?;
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
    Some(super::notifications::render_image(pixels.into_rgba8()))
}

fn artwork_format(content_type: &str, bytes: &[u8]) -> Option<ImageFormat> {
    // Some media apps provide a generic content type for their artwork.
    match bytes {
        [0x89, b'P', b'N', b'G', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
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
    fn static_cover_is_cropped_and_bounded() {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(640, 480)
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let cover = super::cover_thumbnail(bytes.get_ref()).unwrap();
        assert_eq!(cover.as_bytes(0).unwrap().len(), 246 * 246 * 4);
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
        assert_eq!(super::wave_y(24., 80., 0.), super::wave_y(36., 80., 12.));
        assert_eq!(super::wave_y(80., 80., 6.), 12.);
    }

    #[test]
    fn playback_labels_use_minutes_and_padded_seconds() {
        assert_eq!(format_time(0), "0:00");
        assert_eq!(format_time(188), "3:08");
    }
}
