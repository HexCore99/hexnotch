use super::{
    carousel::{self, Spot, card_size, distance, picture, spot},
    *,
};
use crate::{
    appearance::Background,
    ui::{notifications::render_image, palette::Palette},
    windows::{display::Monitor, switcher::Thumbnail},
};
use std::sync::Arc;

const OPEN: f32 = 0.22;
const FLIGHT: f32 = 0.12;

struct Flight {
    start: Instant,
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
}

struct Card {
    title: SharedString,
    requested_icon: bool,
    icon: Option<Arc<RenderImage>>,
    accent: Option<u32>,
    thumbnail: Option<(Thumbnail, f32)>,
    preview: Option<Bounds<Pixels>>,
    bounds: Option<Bounds<Pixels>>,
}

pub(super) struct Overlay {
    selection: Selection,
    cards: Vec<Card>,
    palette: Palette,
    monitor: Monitor,
    opened: Instant,
    last_frame: Instant,
    flight: Option<Flight>,
}

fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

impl Overlay {
    pub(super) fn open(
        selection: Selection,
        theme: Background,
        cx: &mut App,
    ) -> Option<WindowHandle<Self>> {
        let monitor = switcher::monitor()?;
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(monitor.bounds)),
            display_id: Some(monitor.display_id),
            titlebar: None,
            kind: WindowKind::PopUp,
            focus: false,
            is_movable: false,
            is_resizable: false,
            is_minimizable: false,
            inactive_frame_interval: None,
            window_background: WindowBackgroundAppearance::Transparent,
            ..Default::default()
        };
        cx.open_window(options, |window, cx| {
            window.set_window_title("HexNotch Alt+Tab");
            if let Err(error) = switcher::configure(window, &monitor) {
                crate::diagnostic_error!("Unable to position Alt+Tab: {error}");
            }
            cx.new(|_| {
                let cards = selection
                    .targets
                    .iter()
                    .map(|_| Card {
                        title: SharedString::default(),
                        requested_icon: false,
                        icon: None,
                        accent: None,
                        thumbnail: None,
                        preview: None,
                        bounds: None,
                    })
                    .collect();
                let now = Instant::now();
                Self {
                    selection,
                    cards,
                    palette: theme.into(),
                    monitor,
                    opened: now,
                    last_frame: now,
                    flight: None,
                }
            })
        })
        .inspect_err(|error| crate::diagnostic_error!("Unable to show Alt+Tab: {error}"))
        .ok()
    }

    fn load_icon(target: Target, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let Some(pixels) = cx
                .background_executor()
                .spawn(async move { target.icon() })
                .await
            else {
                return;
            };
            let _ = this.update(cx, |view, cx| {
                if let Some(index) = view.selection.targets.iter().position(|&t| t == target)
                    && let Some(card) = view.cards.get_mut(index)
                {
                    card.accent = icon_color(&pixels);
                    card.icon = Some(render_image(pixels));
                    if card.bounds.is_some() {
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(super) fn dismiss(&mut self, window: &mut Window) {
        for card in self.cards.drain(..) {
            card.release(window);
        }
        window.remove_window();
    }

    pub(super) fn command(
        &mut self,
        command: Command,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.flight.is_some() || self.cards.is_empty() {
            return;
        }
        let chosen = self.selection.row.chosen(self.cards.len());
        match command {
            Command::Start(_) => (),
            Command::Cancel => self.dismiss(window),
            Command::Step(by) => {
                if !self.selection.row.is_moving() {
                    self.last_frame = Instant::now();
                }
                self.selection.step(by);
                cx.notify();
            }
            Command::Close => self.close(chosen, window, cx),
            Command::Accept => {
                let target = self.selection.chosen();
                if !cx.reduce_motion()
                    && let Some(from) = self.cards[chosen].preview
                    && let Some(to) = target.destination(&self.monitor)
                {
                    switcher::click_through(window);
                    self.flight = Some(Flight {
                        from,
                        to,
                        start: Instant::now(),
                    });
                    for (i, card) in self.cards.iter_mut().enumerate() {
                        if i != chosen {
                            card.thumbnail = None;
                        }
                    }
                    // Also dismiss if the newly active app stops our frame callbacks.
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor()
                            .timer(Duration::from_millis(160))
                            .await;
                        let _ = this.update_in(cx, |view, window, _| view.dismiss(window));
                    })
                    .detach();
                    cx.notify();
                } else {
                    self.dismiss(window);
                }
                target.activate();
            }
        }
    }

    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.selection.targets[index];
        if target.valid() && !target.close() {
            return;
        }
        self.cards.remove(index).release(window);
        self.selection.remove(index);
        if self.cards.is_empty() {
            self.dismiss(window);
        } else {
            cx.notify();
        }
    }

    fn click(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.flight.is_some() {
            return;
        }
        let hit = self
            .cards
            .iter()
            .position(|card| card.bounds.is_some_and(|b| b.contains(&event.position)));
        match (event.button, hit) {
            (MouseButton::Middle, Some(index)) => self.close(index, window, cx),
            (MouseButton::Left, Some(index)) => {
                self.selection.row.go_to(index, self.cards.len());
                self.command(Command::Accept, window, cx);
            }
            (MouseButton::Left, None) => self.dismiss(window),
            _ => {}
        }
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let y = event.delta.pixel_delta(window.line_height()).y;
        if y != px(0.) {
            self.command(Command::Step(if y > px(0.) { -1 } else { 1 }), window, cx);
        }
    }
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        let row = &mut self.selection.row;
        let mut open = ease(now.duration_since(self.opened).as_secs_f32() / OPEN);
        let mut fade = 1.;
        let mut flying = None;
        if let Some(flight) = &self.flight {
            let t = ease(now.duration_since(flight.start).as_secs_f32() / FLIGHT);
            fade = 1. - t;
            let (a, b) = (flight.from, flight.to);
            flying = Some(Bounds::new(
                a.origin + (b.origin - a.origin) * t,
                size(
                    a.size.width + (b.size.width - a.size.width) * t,
                    a.size.height + (b.size.height - a.size.height) * t,
                ),
            ));
        } else if cx.reduce_motion() {
            row.arrive();
            open = 1.;
        } else {
            row.step(dt);
        }
        if fade > 0. && (open < 1. || row.is_moving() || flying.is_some()) {
            window.request_animation_frame();
        }
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgba((120. * open * fade) as u32))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::click))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::click))
            .on_scroll(cx.listener(Self::wheel));
        let screen = self.monitor.bounds.size;
        let screen = (f32::from(screen.width), f32::from(screen.height));
        let size = card_size(screen);
        let n = self.cards.len();
        let chosen = row.chosen(n);
        for (index, card) in self.cards.iter_mut().enumerate() {
            let d = distance(index, row.pos, n);
            let at = spot(d, size, (screen.0 / 2., screen.1 / 2.), open);
            let visible = at.shows > 0.001 && at.rect.x < screen.0 && at.rect.x + at.rect.w > 0.;
            if !visible {
                card.bounds = None;
                card.preview = None;
                card.thumbnail = None;
                continue;
            }
            // Only visible cards need live DWM resources. Read the icon once
            // per task, even if it leaves the screen and scrolls back in.
            if card.bounds.is_none() && flying.is_none() {
                let target = self.selection.targets[index];
                card.title = target.title().into();
                card.thumbnail = Thumbnail::register(window, target);
                if !card.requested_icon {
                    card.requested_icon = true;
                    Self::load_icon(target, cx);
                }
            }
            card.bounds = Some(at.rect.bounds());
            if let Some((thumb, ratio)) = &mut card.thumbnail {
                let bounds = flying
                    .filter(|_| index == chosen)
                    .unwrap_or_else(|| picture(at).fit(*ratio));
                card.preview = thumb
                    .place(
                        bounds,
                        self.monitor.scale,
                        if flying.is_some() { 1. } else { at.shows },
                    )
                    .then_some(bounds);
            }
            if fade > 0. {
                root = root.child(card.draw(at, d, fade, self.palette));
            }
        }
        root
    }
}

impl Card {
    fn release(self, window: &mut Window) {
        if let Some(icon) = self.icon {
            let _ = window.drop_image(icon);
        }
    }

    fn icon(&self, width: f32, p: Palette) -> AnyElement {
        match &self.icon {
            Some(image) => img(image.clone())
                .size(px(width))
                .flex_none()
                .into_any_element(),
            None => p.icon("task-all.svg", width).flex_none().into_any_element(),
        }
    }

    fn draw(&self, at: Spot, d: f32, fade: f32, p: Palette) -> Div {
        let r = at.rect;
        let k = at.scale;
        let light = (1. - d.abs()).clamp(0., 1.);
        let accent = self.accent.unwrap_or(p.accent());
        let text = (14.5 * k).max(11.5);
        let title = div()
            .flex()
            .items_center()
            .gap(px(9. * k))
            .h(px(carousel::HEAD * k))
            .px(px(15. * k))
            .text_size(px(text))
            .text_color(rgb(p.ink()))
            .when(light > 0.5, |el| el.font_weight(FontWeight::SEMIBOLD))
            .child(self.icon(24. * k, p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.title.clone()),
            );
        div()
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .cursor_pointer()
            .rounded(px(22. * k))
            .opacity(at.shows * fade)
            .bg(rgba(
                p.with_surface_color(p.card, 0.85)
                    .with_surface_color(accent, 0.14 * light)
                    .fill(),
            ))
            .border(px(1. + light))
            .border_color(if light > 0.5 {
                rgb(accent)
            } else {
                rgb(p.border)
            })
            .shadow(vec![BoxShadow {
                color: rgba((accent << 8) | (100. * light) as u32).into(),
                blur_radius: px(38. * k),
                spread_radius: px(2. * k),
                offset: Default::default(),
                inset: false,
            }])
            .child(title)
            .when(self.preview.is_none(), |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .h(px(picture(at).h))
                        .child(self.icon(84. * k, p)),
                )
            })
    }
}

// Weight saturated, opaque pixels so white padding doesn't wash out the highlight.
fn icon_color(pixels: &image::RgbaImage) -> Option<u32> {
    let mut total = 0u64;
    let mut sum = [0u64; 3];
    for pixel in pixels.pixels() {
        let [r, g, b, a] = pixel.0;
        let chroma = r.max(g).max(b) - r.min(g).min(b);
        if chroma < 40 {
            continue;
        }
        let weight = u64::from(chroma) * u64::from(a);
        total += weight;
        for (s, v) in sum.iter_mut().zip([r, g, b]) {
            *s += u64::from(v) * weight;
        }
    }
    (total > 0).then(|| {
        sum.into_iter()
            .fold(0, |rgb, v| rgb << 8 | (v / total) as u32)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    struct Fixture(u32);

    #[test]
    fn portrait_and_wide_previews_stay_centered() {
        let room = RectF {
            x: 20.,
            y: 30.,
            w: 600.,
            h: 400.,
        };
        for ratio in [0.5, 1.0, 2.0] {
            let fit = room.fit(ratio);
            assert_eq!(fit.center(), room.bounds().center());
            assert!(fit.size.width <= px(room.w) && fit.size.height <= px(room.h));
            assert_eq!(fit.size.width, fit.size.height * ratio);
        }
    }

    impl Render for Fixture {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .bg(rgb(self.0))
                .flex()
                .items_center()
                .justify_center()
                .child(div().size(px(120.)).rounded_full().bg(rgba(0xffffff90)))
        }
    }

    #[test]
    #[ignore = "shows test windows on the interactive desktop"]
    fn live_carousel() {
        gpui_platform::application()
            .with_assets(crate::icons::Icons)
            .run(|cx| {
                let monitor = switcher::monitor().unwrap();
                let mut targets = Vec::new();
                for (title, color) in [
                    ("Holiday photos", 0xac4677),
                    ("Weekend trip", 0x26796c),
                    ("Evening lights", 0x4156a6),
                ] {
                    let handle = cx
                        .open_window(
                            WindowOptions {
                                focus: false,
                                window_bounds: Some(WindowBounds::Windowed(Bounds::centered_at(
                                    monitor.bounds.center(),
                                    size(px(800.), px(500.)),
                                ))),
                                ..Default::default()
                            },
                            |window, cx| {
                                window.set_window_title(title);
                                cx.new(|_| Fixture(color))
                            },
                        )
                        .unwrap();
                    targets.push(handle.update(cx, |_, w, _| Target::fixture(w)).unwrap());
                }
                let settings = cx.new(|_| AppearanceSettings::default());
                observe(&settings, cx);
                assert!(!available(cx));
                cx.spawn(async move |cx| {
                    for enabled in [true, false] {
                        settings.update(cx, |s, cx| {
                            s.alt_tab = enabled;
                            cx.notify();
                        });
                        assert_eq!(cx.update(|cx| available(cx)), enabled);
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let (live, _) = switcher::tasks();
                    assert!(targets.iter().all(|t| live.contains(t)));
                    let selection = Selection::new(targets, true, 1).unwrap();
                    let handle = cx
                        .update(|cx| Overlay::open(selection.clone(), Background::Black, cx))
                        .unwrap();
                    for (index, by) in [(1, 1), (2, -1), (1, 0)] {
                        cx.background_executor()
                            .timer(Duration::from_millis(1050))
                            .await;
                        handle
                            .update(cx, |view, w, cx| {
                                assert_eq!(view.selection.row.chosen(3), index);
                                assert!(!view.selection.row.is_moving());
                                assert!(view.cards[index].preview.is_some());
                                assert_eq!(w.viewport_size(), view.monitor.bounds.size);
                                println!(
                                    "Selected {index}, settled after {:?} at {:?}",
                                    view.last_frame - view.opened,
                                    w.viewport_size()
                                );
                                if by == 0 {
                                    switcher::click_backdrop(w);
                                } else {
                                    view.command(Command::Step(by), w, cx);
                                }
                            })
                            .unwrap();
                    }
                    cx.background_executor()
                        .timer(Duration::from_millis(150))
                        .await;
                    assert!(
                        handle.update(cx, |_, _, _| ()).is_err(),
                        "click should cancel"
                    );
                    let light = cx
                        .update(|cx| Overlay::open(selection, Background::Light, cx))
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    light
                        .update(cx, |view, w, cx| {
                            view.command(Command::Close, w, cx);
                            assert_eq!(view.cards.len(), 2);
                            assert_eq!(view.selection.row.chosen(2), 1);
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    let chosen = light
                        .update(cx, |view, w, cx| {
                            let target = view.selection.chosen();
                            view.command(Command::Accept, w, cx);
                            target
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    assert!(light.update(cx, |_, _, _| ()).is_err());
                    let (tasks, active) = switcher::tasks();
                    assert!(
                        active && tasks.first() == Some(&chosen),
                        "selected fixture should have focus"
                    );
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
    }
}
