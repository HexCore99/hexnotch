use super::*;
use std::f32::consts::{FRAC_PI_2, TAU};

pub(super) const SURFACE_HEIGHT: f32 = 1024.;
const MAX_HEIGHT: f32 = 790.;
const TURN_END: f32 = 0.71;

fn ease(t: f32, start: f32, end: f32) -> f32 {
    let x = ((t - start) / (end - start)).clamp(0., 1.);
    x * x * (3. - 2. * x)
}

fn mix(a: f32, b: f32, x: f32) -> f32 {
    a + (b - a) * x
}

#[derive(Clone, Copy)]
pub(super) struct Flight {
    progress: f32,
    destination_shift: f32,
    last: Instant,
    opening: bool,
    source: (f32, f32),
    panel: (f32, f32, f32),
    resize: (f32, f32, Instant),
}

impl Flight {
    // Retarget from the last displayed height. Pending queries keep their previous
    // target so clearing stale hits between keystrokes never collapses the list.
    fn resize_panel(&mut self, now: Instant, target: Option<f32>, reduced: bool) -> bool {
        if let Some(to) = target
            && to != self.resize.1
        {
            self.resize = (self.panel.1, to, now);
        }
        let (from, to, start) = self.resize;
        if reduced {
            self.panel.1 = to;
            self.resize = (to, to, now);
            return false;
        }
        let phase = ease(now.saturating_duration_since(start).as_secs_f32(), 0., 0.22);
        self.panel.1 = mix(from, to, phase);
        phase < 1. && from != to
    }

    /// The flight's center relative to the surface, which is centered on the
    /// screen. Search leaves from the notch, as far as the surface reaches it,
    /// and always opens in the middle of the screen.
    fn center_shift(&self, surface: Pixels, notch: f32) -> f32 {
        let room = ((f32::from(surface) - self.source.0 - 24.) / 2.).max(0.);
        mix(
            notch.clamp(-room, room),
            self.destination_shift,
            ease(self.progress, 0., TURN_END),
        )
    }

    pub(super) fn bounds(&self, surface: Pixels, shift: f32) -> Bounds<Pixels> {
        let (width, height, top) = self.panel;
        // Keep the native clip stable during the turn, then release the empty space above Search.
        let (w, y) = if self.progress == 1. && self.opening {
            (width, top)
        } else {
            ((self.source.0 + 24.).max(width), 0.)
        };
        let w = px(w).min(surface);
        Bounds::new(
            point(
                anchored_left(surface, w, self.center_shift(surface, shift)),
                px(y),
            ),
            size(w, px(top + height - y)),
        )
    }

    // Reach from a side edge to centered Search only while the flyout is active.
    pub(super) fn surface(
        self,
        edge: Edge,
        mut surface: Size<Pixels>,
        screen: Size<Pixels>,
    ) -> Size<Pixels> {
        if edge.vertical() {
            surface.width = (screen.width + px(self.panel.0)) / 2.;
        }
        surface
    }

    // Describe the ribbon along the selected edge. Search itself stays upright.
    fn local(mut self, edge: Edge, surface: Size<Pixels>) -> Self {
        let (width, height, top) = self.panel;
        self.source = edge.axes(self.source);
        self.panel = match edge {
            Edge::Top => self.panel,
            Edge::Bottom => (
                width,
                height,
                (f32::from(surface.height) - top - height).max(0.),
            ),
            Edge::Left | Edge::Right => {
                // Keep the input still as results change height.
                self.destination_shift = top + (height - f32::from(surface.height)) / 2.;
                (height, width, f32::from(surface.width) - width)
            }
        };
        self
    }

    pub(super) fn client_bounds(
        self,
        edge: Edge,
        surface: Size<Pixels>,
        shift: f32,
    ) -> Bounds<Pixels> {
        let local = self.local(edge, surface);
        let span = edge.dimensions(surface).width;
        edge.on_surface(surface, local.bounds(span, shift))
    }

    fn advance(&mut self, now: Instant, open: bool, duration: u32, reduced: bool) {
        if self.opening != open {
            self.last = now;
            self.opening = open;
        }
        let step = now.saturating_duration_since(self.last).as_secs_f32() * 1000. / duration as f32;
        self.last = now;
        self.progress = if reduced {
            if open { 1. } else { 0. }
        } else if open {
            (self.progress + step).min(1.)
        } else {
            (self.progress - step).max(0.)
        };
    }
}

impl Notch {
    pub(super) fn render_flyout(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let settings = self.appearance.read(cx);
        let open = settings.flyout_search
            && self.height_preview.is_none()
            && self.mode == Mode::Expanded(Some(Page::Search))
            && self.calendar.is_none()
            && settings.page_visible(Page::Search);
        if !open && self.flyout.is_none() {
            return None;
        }

        let now = Instant::now();
        let layout = settings.layout;
        let duration = settings.animation.duration_ms(open);
        let reduced = !settings.flyout_search_animation || cx.reduce_motion();
        let screen = self
            .placement_monitor(settings)
            .map_or(window.viewport_size(), |m| m.work_area.size);
        let surface = Self::surface_size(self.compact_size.1, screen, true, self.edge);
        let width = (layout.open_width as f32)
            .max(680.)
            .min(f32::from(surface.width));
        // A large floating-notch gap is clamped by native placement. Reserve
        // enough room for Search even when the configured gap is near the bottom.
        let available = (f32::from(screen.height) - settings.gap() as f32)
            .max(520.)
            .min(f32::from(surface.height));
        let top = (available * 0.16).min(180.);
        let limit = (available - top - 24.).clamp(1., MAX_HEIGHT);
        let target = self.search.flyout_height().map(|h| h.min(limit));
        let initial = target.unwrap_or(360_f32.min(limit));
        let edge = self.edge;
        let span = edge.dimensions(surface).width;
        let shift = self.shift(span);
        let previous = self
            .flyout
            .map(|f| f.client_bounds(edge, f.surface(edge, surface, screen), shift));
        let mut flight = self.flyout.unwrap_or(Flight {
            progress: 0.,
            destination_shift: 0.,
            opening: true,
            last: now,
            source: (self.width, self.height),
            panel: (width, initial, top),
            resize: (initial, initial, now),
        });
        let activate = self.flyout.is_none() && (!self.keyboard_open || !window.is_window_active());
        if self.flyout.is_none() {
            self.keyboard_open = true;
            self.hover_timer = None;
            self.animation = None;
            self.page_switch = None;
            self.closing_panel = None;
            self.volume_stretch = 0.;
        }
        // Closing Search restores the previous page for the next hover.
        if !open
            && matches!(self.mode, Mode::Compact | Mode::Collapsed)
            && self.selection.page == Some(Page::Search)
            && let Some(page) = self
                .selection
                .before_search
                .filter(|p| settings.page_visible(*p))
                .or_else(|| settings.visible_pages().find(|p| *p != Page::Search))
        {
            self.selection.select_page(page);
        }
        if activate {
            self.request_keyboard_activation(window, cx);
        }
        flight.panel.0 = width;
        flight.panel.2 = top;
        let resizing = open && flight.resize_panel(now, target, reduced);
        let height = flight.panel.1;
        flight.advance(now, open, duration, reduced);
        let t = flight.progress;
        if !open && t == 0. {
            self.flyout = None;
            (self.width, self.height) = flight.source;
            self.target_size = flight.source;
            self.closing_panel = None;
            self.sync_placement(window, cx);
            return None;
        }
        // Once the source has disappeared, return directly to the resting notch
        // even if the user entered Search from a full-height page.
        if open && t == 1. {
            flight.source = self.edge.axes(self.resting_size(self.always_minimal));
        }
        self.flyout = Some(flight);
        let surface = flight.surface(edge, surface, screen);
        if previous != Some(flight.client_bounds(edge, surface, shift)) {
            self.sync_placement(window, cx);
        }
        if !open || t < 1. || resizing {
            window.request_animation_frame();
        }
        self.hotkeys.set_escape_enabled(open);
        self.sync_task_manager(window, cx);
        self.sync_search(cx);
        self.list_images
            .begin_frame(window, |page| page == Page::Search);
        let theme = self.palette;
        let local = flight.local(edge, surface);
        let center = local.center_shift(span, shift);
        let mut root = div().relative().size_full();
        let mut clip = local.panel.0;
        if t < 1. {
            let mut ribbon = Ribbon::new(local, layout);
            ribbon.center = center;
            // Reveal a fixed-size layout inside the narrowest part of the expanding ribbon.
            // Keep the input mounted so typing works from the first frame.
            clip = if t <= 0.85 {
                0.
            } else {
                ribbon.half * 2. * (1. - 0.64 * ribbon.taper)
            };
            root = root.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        ribbon.paint(bounds, edge, theme.fill(), window);
                    },
                )
                .absolute()
                .size_full(),
            );
        }
        if open {
            self.search
                .input
                .update(cx, |input, cx| input.focus_field(window, cx));
        }
        if t < 0.10 && !edge.vertical() && flight.source == self.resting_size(false) {
            root = root.child(
                div()
                    .absolute()
                    .left(px(center))
                    .when(edge == Edge::Bottom, |d| d.bottom_0())
                    .w_full()
                    .h(px(flight.source.1))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font_weight(FontWeight(600.))
                    .text_color(rgb(theme.ink()))
                    .opacity(1. - ease(t, 0., 0.10))
                    .child(if let Some(strip) = &self.meter_strip {
                        strip.render(theme).into_any_element()
                    } else {
                        self.clock.clone().into_any_element()
                    }),
            );
        }
        let opacity = ease(t, 0.85, 1.);
        let frame = edge.on_surface(
            surface,
            Bounds::new(
                point(anchored_left(span, px(clip), center), px(local.panel.2)),
                size(px(clip), px(local.panel.1)),
            ),
        );
        let panel = div()
            .absolute()
            .top(frame.origin.y)
            .left(frame.origin.x)
            .w(frame.size.width)
            .h(frame.size.height)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .rounded(px(layout.open_corners as f32))
            .when(t == 1., |d| d.bg(rgba(theme.fill())))
            .text_color(rgb(theme.ink()))
            .font_weight(FontWeight(600.))
            .child(
                div()
                    .relative()
                    .w(px(width))
                    .h(px(HEADER_HEIGHT))
                    .flex_none()
                    .opacity(opacity)
                    .child(self.page_arrow(PageDirection::Left, 1., cx))
                    .child(self.page_arrow(PageDirection::Right, 1., cx)),
            )
            .child(
                self.search_panel(width, height - 12. - HEADER_HEIGHT, window, cx)
                    .opacity(opacity),
            );
        Some(root.child(panel))
    }
}

// A horizontal section of the ribbon turns around its vertical axis. The leading
// edge starts first. Both ends advance through TAU, even after their first crossing.
struct Ribbon {
    /// Horizontal offset from the surface center.
    center: f32,
    top: f32,
    height: f32,
    half: f32,
    taper: f32,
    turn: [f32; 2],
    shoulder: f32,
    radii: [f32; 2],
}

impl Ribbon {
    fn new(f: Flight, layout: crate::appearance::Layout) -> Self {
        let t = f.progress;
        let (width, height, y) = f.panel;
        let spread = ease(t, TURN_END, 0.965);
        let pull = ease(t, 0., 0.37);
        let gather = ease(t, 0., 0.24);
        let detach = ease(t, 0.29, TURN_END);
        let top = y * detach;
        let bottom = mix(f.source.1, y + height, ease(t, 0.015, 0.64));
        let strip = mix(
            f.source.0,
            (layout.closed_width as f32).clamp(110., 176.),
            gather,
        );
        let closed = (layout.closed_corners as f32).min(f.source.1 / 2.);
        let radius = layout.open_corners as f32;
        Self {
            center: 0.,
            top,
            height: bottom - top,
            half: mix(strip, width, spread) * 0.5,
            taper: pull * (1. - spread),
            turn: [TAU * ease(t, 0.265, TURN_END), TAU * ease(t, 0.015, 0.535)],
            shoulder: if layout.floating {
                0.
            } else {
                12_f32.min(f.source.1) * (1. - ease(t, 0., 0.2))
            },
            radii: [
                mix(if layout.floating { closed } else { 0. }, radius, detach),
                mix(closed, radius, spread),
            ],
        }
    }

    fn edge(&self, v: f32, side: f32, inset: f32) -> Point<Pixels> {
        let (sin, cos) = mix(self.turn[0], self.turn[1], v).sin_cos();
        let waist = v * (1.55 - 0.95 * v);
        let w = self.half * (1. - self.taper * waist) - inset;
        let shoulder = if self.shoulder > 0. {
            let a = (1. - v * self.height / self.shoulder).max(0.);
            self.shoulder * (1. - (1. - a * a).sqrt())
        } else {
            0.
        };
        point(
            px(side * (w * cos + shoulder)),
            px(self.top + v * self.height + side * sin * 10. * self.taper),
        )
    }

    fn paint(&self, bounds: Bounds<Pixels>, edge: Edge, color: u32, window: &mut Window) {
        let center = point(
            edge.dimensions(bounds.size).width / 2. + px(self.center),
            px(0.),
        );
        let project = |p| bounds.origin + edge.surface_point(bounds.size, center + p);
        let mut path = PathBuilder::fill();
        let [a, b] = self.radii;
        path.move_to(project(self.edge(0., -1., a)));
        for side in [1., -1.] {
            let rev = side < 0.;
            let (r, s) = if rev { (b, a) } else { (a, b) };
            let mut vertex = |y: f32, inset: f32| {
                let v = y / self.height;
                path.line_to(project(self.edge(
                    if rev { 1. - v } else { v },
                    side,
                    inset,
                )));
            };
            for i in 0..=8 {
                let (sin, cos) = (FRAC_PI_2 * i as f32 / 8.).sin_cos();
                vertex(r * (1. - cos), r * (1. - sin));
            }
            for i in 1..48 {
                vertex(mix(r, self.height - s, i as f32 / 48.), 0.);
            }
            for i in 0..=8 {
                let (sin, cos) = (FRAC_PI_2 * i as f32 / 8.).sin_cos();
                vertex(self.height - s * (1. - sin), s * (1. - cos));
            }
        }
        path.close();
        if let Ok(path) = path.build() {
            window.paint_path(path, rgba(color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Duration, Flight, Instant, Ribbon, TAU, TURN_END, px};
    use crate::appearance::Layout;

    fn flight(progress: f32) -> Flight {
        Flight {
            progress,
            destination_shift: 0.,
            last: Instant::now(),
            opening: true,
            source: (160., 30.),
            panel: (505., 211., 259.),
            resize: (211., 211., Instant::now()),
        }
    }

    #[test]
    fn search_input_stays_at_the_same_height_on_every_edge() {
        use super::{Edge, size};
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let mut f = flight(1.);
            let surface = size(px(1024.), px(950.));
            for height in [211., 480., 602.] {
                f.panel.1 = height;
                let bounds = f.client_bounds(edge, surface, 200.);
                assert_eq!(bounds.origin.y, px(259.));
                assert_eq!(bounds.size, size(px(505.), px(height)));
            }
        }
    }

    #[test]
    fn resizing_retargets_without_moving_the_input_or_collapsing_while_waiting() {
        let mut f = flight(1.);
        let start = f.last;
        assert!(f.resize_panel(start, Some(777.), false));
        assert!(f.resize_panel(start + Duration::from_millis(110), None, false));
        let halfway = f.panel.1;
        assert!((halfway - 494.).abs() < 0.1);
        let now = start + Duration::from_millis(110);
        assert!(f.resize_panel(now, Some(389.), false));
        assert_eq!(f.panel.1, halfway);
        assert!(!f.resize_panel(now + Duration::from_millis(220), None, false));
        assert_eq!(f.panel, (505., 389., 259.));
        assert!(!f.resize_panel(now, Some(777.), true));
        assert_eq!(f.panel.1, 777.);
        assert!(!f.resize_panel(now, None, false));
        assert_eq!(f.panel.1, 777.);
    }

    #[test]
    fn lower_edge_leads_one_full_turn_before_spreading() {
        let mut last = [0., 0.];
        let mut crossings = 0;
        for i in 0..=100 {
            let t = i as f32 / 100.;
            let r = Ribbon::new(flight(t), Layout::default());
            let [top, bottom] = r.turn;
            assert!(top >= last[0] && bottom >= last[1] && bottom >= top);
            if bottom.cos().is_sign_negative() != last[1].cos().is_sign_negative() {
                crossings += 1;
            }
            if t <= TURN_END {
                assert_eq!(r.half, 80.);
            } else {
                assert_eq!(r.turn, [TAU; 2]);
            }
            last = r.turn;
        }
        assert_eq!(crossings, 2);
        let r = Ribbon::new(flight(1.), Layout::default());
        assert_eq!((r.half * 2., r.height, r.top), (505., 211., 259.));
        assert_eq!(r.shoulder, 0.);
    }

    #[test]
    fn reversal_preserves_position_and_ignores_open_idle_time() {
        let mut f = flight(0.5);
        let start = f.last;
        f.advance(start, false, 800, false);
        assert_eq!(f.progress, 0.5);
        f.advance(start + Duration::from_millis(200), false, 800, false);
        assert_eq!(f.progress, 0.25);
        f.advance(f.last, true, 800, true);
        assert_eq!(f.progress, 1.);
        assert_eq!(f.bounds(px(892.), 0.).origin.y, px(259.));
        f.advance(start + Duration::from_secs(30), false, 800, false);
        assert_eq!(f.progress, 1.);
        f.advance(f.last + Duration::from_millis(200), false, 800, false);
        assert_eq!(f.progress, 0.75);
        assert_eq!(f.bounds(px(892.), 0.).origin.y, px(0.));
        f.advance(f.last, false, 800, true);
        assert_eq!(f.progress, 0.);
    }
}
