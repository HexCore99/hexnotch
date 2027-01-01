use super::{
    carousel::{self, Spot, card_size, picture, spot},
    *,
};
use crate::{
    appearance::{SwitcherLayout, SwitcherSettings},
    ui::{notifications::render_image, palette::Palette},
    windows::{display::Monitor, switcher::Thumbnail, window::CaptureVisibility},
};
use std::sync::Arc;

const OPEN: f32 = 0.30;
const FLIGHT: f32 = 0.12;
const HOLD_REPEAT: Duration = Duration::from_millis(360);

struct Hold {
    direction: i32,
    next_at: Instant,
}

struct Flight {
    start: Instant,
    from: Bounds<Pixels>,
    to: Bounds<Pixels>,
}

struct Card {
    title: SharedString,
    requested_icon: bool,
    requested_thumbnail: bool,
    icon: Option<Arc<RenderImage>>,
    accent: Option<u32>,
    thumbnail: Option<(Thumbnail, f32)>,
    preview: Option<Bounds<Pixels>>,
    bounds: Option<Bounds<Pixels>>,
    pose: Option<Spot>,
    motion: Option<carousel::Motion>,
}

struct Drag {
    index: usize,
    start: Point<Pixels>,
    pointer: Point<Pixels>,
    moved: bool,
    hold: Option<Hold>,
    grab: (f32, f32),
}

pub(super) struct Overlay {
    selection: Selection,
    cards: Vec<Card>,
    palette: Palette,
    monitor: Monitor,
    options: SwitcherSettings,
    session: Session,
    anchor: RectF,
    _notch_hidden: Option<CaptureVisibility>,
    search_bounds: Option<Bounds<Pixels>>,
    reset_bounds: Option<Bounds<Pixels>>,
    drag: Option<Drag>,
    last_pointer: Point<Pixels>,
    search_revision: u64,
    opened: Instant,
    last_frame: Instant,
    flight: Option<Flight>,
    columns: usize,
}

fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

impl Overlay {
    pub(super) fn open(
        selection: Selection,
        settings: AppearanceSettings,
        session: Session,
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
        // Borrow the actual notch's painted bounds, then hide it for the morph.
        // The guard restores it on every exit, including failed overlay creation.
        let notch = cx.default_global::<Service>().notch;
        let source = notch.and_then(|handle| {
            handle
                .update(cx, |view, w, _| {
                    (
                        view.switcher_bounds(w),
                        CaptureVisibility::hide(w).ok().flatten(),
                    )
                })
                .ok()
        });
        let mut anchor = RectF {
            x: f32::from(monitor.bounds.size.width) / 2. - 80.,
            y: 0.,
            w: 160.,
            h: 30.,
        };
        let mut hidden = None;
        if let Some((bounds, guard)) = source {
            if monitor.bounds.intersects(&bounds) {
                let origin = bounds.origin - monitor.bounds.origin;
                anchor = RectF {
                    x: f32::from(origin.x),
                    y: f32::from(origin.y),
                    w: f32::from(bounds.size.width),
                    h: f32::from(bounds.size.height),
                };
            }
            hidden = guard;
        }
        let session = session.for_overlay();
        cx.open_window(options, |window, cx| {
            window.set_window_title("HexNotch Alt+Tab");
            if let Err(error) = switcher::configure(window, &monitor) {
                crate::diagnostic_error!("Unable to position Alt+Tab: {error}");
            }
            cx.new(|_| {
                let cards = selection
                    .titles
                    .iter()
                    .map(|title| Card {
                        title: title.clone().into(),
                        requested_icon: false,
                        requested_thumbnail: false,
                        icon: None,
                        accent: None,
                        thumbnail: None,
                        preview: None,
                        bounds: None,
                        pose: None,
                        motion: None,
                    })
                    .collect();
                let now = Instant::now();
                Self {
                    selection,
                    cards,
                    palette: settings.background.into(),
                    monitor,
                    options: settings.switcher,
                    session,
                    anchor,
                    _notch_hidden: hidden,
                    search_bounds: None,
                    reset_bounds: None,
                    drag: None,
                    last_pointer: window.mouse_position(),
                    search_revision: 0,
                    opened: now,
                    last_frame: now,
                    flight: None,
                    columns: 1,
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

    fn remember(&self, cx: &mut App) {
        if self.options.remember_order {
            cx.default_global::<Service>().order = self
                .selection
                .order
                .iter()
                .map(|&i| self.selection.targets[i])
                .collect();
        }
    }

    pub(super) fn dismiss(&mut self, window: &mut Window) {
        self.session.end();
        self._notch_hidden = None;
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
        if self.flight.is_some() {
            return;
        }
        if matches!(
            command,
            Command::Step(_)
                | Command::Vertical(_)
                | Command::Number(_)
                | Command::Accept
                | Command::Close
        ) {
            self.finish_drag(cx);
        }
        match command {
            Command::Start(_) => (),
            Command::Cancel => self.dismiss(window),
            Command::Text(c) => self.search(Some(c), window, cx),
            Command::Backspace => self.search(None, window, cx),
            Command::Number(number) => {
                if number < self.selection.visible.len() {
                    self.selection
                        .row
                        .go_to(number, self.selection.visible.len());
                    self.accept(window, cx);
                }
            }
            Command::Vertical(by) => {
                let stride = if self.options.layout == SwitcherLayout::AllWindows {
                    self.columns as i32
                } else {
                    1
                };
                self.command(Command::Step(by * stride), window, cx);
            }
            Command::Step(by) => {
                if !self.selection.row.is_moving() {
                    self.last_frame = Instant::now();
                }
                self.selection.step(by);
                cx.notify();
            }
            Command::Close => {
                if let Some(chosen) = self.selection.index() {
                    self.close(chosen, window, cx);
                }
            }
            Command::Accept => self.accept(window, cx),
        }
    }

    fn search(&mut self, text: Option<char>, window: &mut Window, cx: &mut Context<Self>) {
        self.session.pin();
        self.drag = None;
        if self.selection.query.len() < 256 || text.is_none() {
            self.selection.search(text);
        }
        self.last_frame = Instant::now();
        self.search_revision += 1;
        // A short pause avoids committing an intermediate prefix while typing.
        if self.options.focus_single_match
            && !self.selection.query.trim().is_empty()
            && self.selection.visible.len() == 1
        {
            let revision = self.search_revision;
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(650))
                    .await;
                let _ = this.update_in(cx, |view, w, cx| {
                    if revision == view.search_revision
                        && view.session.active()
                        && view.drag.is_none()
                    {
                        view.accept(w, cx);
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn accept(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chosen) = self.selection.index() else {
            self.dismiss(window);
            return;
        };
        let target = self.selection.targets[chosen];
        if !target.valid() {
            self.close(chosen, window, cx);
            return;
        }
        self.session.end();
        self.remember(cx);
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

    fn close(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.selection.targets[index];
        if target.valid() && !target.close() {
            return;
        }
        self.cards.remove(index).release(window);
        self.selection.remove(index);
        self.search_revision += 1;
        self.drag = None;
        if self.cards.is_empty() {
            self.dismiss(window);
        } else {
            cx.notify();
        }
    }

    fn hit(&self, position: Point<Pixels>) -> Option<usize> {
        self.hit_except(position, None)
    }

    fn hit_except(&self, position: Point<Pixels>, except: Option<usize>) -> Option<usize> {
        self.selection
            .index()
            .filter(|i| Some(*i) != except)
            .filter(|&i| self.cards[i].bounds.is_some_and(|b| b.contains(&position)))
            .or_else(|| {
                self.cards
                    .iter()
                    .enumerate()
                    .find(|(i, c)| {
                        Some(*i) != except && c.bounds.is_some_and(|b| b.contains(&position))
                    })
                    .map(|(i, _)| i)
            })
    }

    fn mouse_down(&mut self, event: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.last_pointer = event.position;
        if self.flight.is_some() {
            return;
        }
        if self
            .search_bounds
            .is_some_and(|b| b.contains(&event.position))
        {
            self.session.pin();
            cx.notify();
            return;
        }
        if !event.modifiers.alt {
            return;
        }
        if let Some(index) = self.hit(event.position) {
            let bounds = self.cards[index].bounds.unwrap();
            self.drag = Some(Drag {
                index,
                start: event.position,
                pointer: event.position,
                moved: false,
                hold: None,
                grab: (
                    f32::from(event.position.x - bounds.left()) / f32::from(bounds.size.width),
                    f32::from(event.position.y - bounds.top()) / f32::from(bounds.size.height),
                ),
            });
        }
    }

    fn mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let moved = event.position != self.last_pointer;
        self.last_pointer = event.position;
        if self.flight.is_some() {
            return;
        }
        if self.drag.is_none() {
            if moved
                && event.pressed_button.is_none()
                && self.options.layout == SwitcherLayout::AllWindows
            {
                self.hover_window(event.position, cx);
            }
            return;
        }
        let Some(drag) = self.drag.as_mut() else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.finish_drag(cx);
            cx.notify();
            return;
        }
        let delta = event.position - drag.start;
        if !drag.moved && delta.x.abs().max(delta.y.abs()) < px(6.) {
            return;
        }
        let first = !drag.moved;
        self.session.pin();
        drag.moved = true;
        drag.pointer = event.position;
        if first {
            self.begin_drag();
        }
        if self.options.layout == SwitcherLayout::Carousel {
            self.update_carousel_hold(Instant::now());
        } else {
            self.move_grid_drag();
        }
        cx.notify();
    }

    fn hover_window(&mut self, pointer: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(index) = self.hit(pointer) else {
            return;
        };
        if self.selection.index() == Some(index) {
            return;
        }
        let pos = self.selection.number(index).unwrap() - 1;
        if !self.selection.row.is_moving() {
            self.last_frame = Instant::now();
        }
        self.selection.row.go_to(pos, self.selection.visible.len());
        self.search_revision += 1;
        cx.notify();
    }

    fn animate_card(&mut self, index: usize) {
        let card = &mut self.cards[index];
        if let Some(pose) = card.pose {
            if let Some(motion) = &mut card.motion {
                motion.restart(pose);
            } else {
                card.motion = Some(carousel::Motion::new(pose));
            }
        }
    }

    fn animate_cards(&mut self) {
        for index in self.selection.visible.clone() {
            self.animate_card(index);
        }
    }

    fn begin_drag(&mut self) {
        let index = self.drag.as_ref().unwrap().index;
        let pos = self
            .selection
            .visible
            .iter()
            .position(|&i| i == index)
            .unwrap();
        self.animate_cards();
        if self.options.layout == SwitcherLayout::Carousel {
            self.selection.row.enable_circular();
        }
        self.selection.row.go_to(pos, self.selection.visible.len());
        self.selection.row.arrive();
        self.search_revision += 1;
        // Re-register this preview last so its compositor surface stays above
        // the cards passing behind it, including when dragging a side card.
        self.cards[index].thumbnail = None;
        self.cards[index].preview = None;
        self.cards[index].requested_thumbnail = false;
    }

    fn finish_drag(&mut self, cx: &mut App) {
        if let Some(drag) = self.drag.take()
            && drag.moved
        {
            // A free grid card followed the pointer directly; do not reuse the
            // layout spring's velocity when it is released into its slot.
            if self.options.layout == SwitcherLayout::AllWindows {
                self.cards[drag.index].motion = None;
            }
            self.animate_card(drag.index);
            self.remember(cx);
        }
    }

    fn update_carousel_hold(&mut self, now: Instant) {
        let Some(drag) = &self.drag else {
            return;
        };
        let screen = self.monitor.bounds.size;
        let step =
            carousel::drag_step(card_size((f32::from(screen.width), f32::from(screen.height))).0);
        let travel = f32::from(drag.pointer.x - drag.start.x);
        let direction =
            carousel::hold_direction(travel, step, drag.hold.as_ref().map_or(0, |h| h.direction));
        if direction == 0 {
            self.drag.as_mut().unwrap().hold = None;
            return;
        }
        if drag.hold.as_ref().is_some_and(|h| h.direction == direction) {
            return;
        }
        if self.exchange_carousel(direction) {
            self.drag.as_mut().unwrap().hold = (self.selection.visible.len() > 1).then_some(Hold {
                direction,
                next_at: now + HOLD_REPEAT,
            });
        }
    }

    fn exchange_carousel(&mut self, direction: i32) -> bool {
        let Some(drag) = &self.drag else {
            return false;
        };
        let index = drag.index;
        let n = self.selection.visible.len();
        if n < 2 {
            return false;
        }
        self.animate_cards();
        self.selection.cycle_around(index, direction)
    }

    fn tick_carousel_hold(&mut self, now: Instant) {
        let Some(hold) = self.drag.as_ref().and_then(|d| d.hold.as_ref()) else {
            return;
        };
        if now >= hold.next_at {
            let direction = hold.direction;
            if self.exchange_carousel(direction) {
                // One exchange after a delayed frame; never burst through a
                // backlog of missed repeats after a desktop pause.
                self.drag.as_mut().unwrap().hold = Some(Hold {
                    direction,
                    next_at: now + HOLD_REPEAT,
                });
            } else {
                self.drag.as_mut().unwrap().hold = None;
            }
        }
    }

    fn move_grid_drag(&mut self) {
        let Some(drag) = &self.drag else {
            return;
        };
        let n = self.selection.visible.len();
        let screen = self.grid_screen();
        let (_, capacity, _) = grid_geometry(screen, n);
        let from = self
            .selection
            .visible
            .iter()
            .position(|&i| i == drag.index)
            .unwrap();
        let page = from / capacity;
        let Some(to) = grid_slot_at(screen, n, page, drag.pointer) else {
            return;
        };
        if from != to {
            self.animate_cards();
            self.selection.reorder(from, to);
        }
    }

    fn click(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.flight.is_some() {
            return;
        }
        if event.button == MouseButton::Left && self.drag.as_ref().is_some_and(|d| d.moved) {
            self.finish_drag(cx);
            cx.notify();
            return;
        }
        if event.button == MouseButton::Left {
            self.drag = None;
            if self
                .search_bounds
                .is_some_and(|b| b.contains(&event.position))
            {
                return;
            }
            if self
                .reset_bounds
                .is_some_and(|b| b.contains(&event.position))
            {
                self.session.pin();
                cx.default_global::<Service>().order.clear();
                let (tasks, _) = switcher::tasks();
                self.selection.restore_order(&tasks);
                cx.notify();
                return;
            }
        }
        match (event.button, self.hit(event.position)) {
            (MouseButton::Middle, Some(index)) => self.close(index, window, cx),
            (MouseButton::Left, Some(index)) => {
                let pos = self
                    .selection
                    .visible
                    .iter()
                    .position(|&i| i == index)
                    .unwrap();
                self.selection.row.go_to(pos, self.selection.visible.len());
                self.accept(window, cx);
            }
            (MouseButton::Left, None) => self.dismiss(window),
            _ => {}
        }
    }

    fn wheel(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.drag.is_some() {
            return;
        }
        let y = event.delta.pixel_delta(window.line_height()).y;
        if y != px(0.) {
            self.command(Command::Step(if y > px(0.) { -1 } else { 1 }), window, cx);
        }
    }

    fn header(&mut self, screen: (f32, f32), open: f32, fade: f32) -> Div {
        let p = self.palette;
        let w = 440_f32.min(screen.0 - 48.);
        let destination = RectF {
            x: (screen.0 - w) / 2.,
            y: 38.,
            w,
            h: 54.,
        };
        let from = self.anchor;
        let mix = |a: f32, b: f32| a + (b - a) * open;
        let r = RectF {
            x: mix(from.x, destination.x),
            y: mix(from.y, destination.y),
            w: mix(from.w, w),
            h: mix(from.h, 54.),
        };
        self.search_bounds = Some(r.bounds());
        let query = if self.selection.query.is_empty() {
            "Type to filter windows".to_owned()
        } else {
            format!("{}▏", self.selection.query)
        };
        div()
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .rounded(px(mix(12., 20.)))
            .bg(rgba(p.fill()))
            .border_1()
            .border_color(rgb(p.border))
            .shadow(vec![BoxShadow {
                color: rgba(0x00000040).into(),
                blur_radius: px(28.),
                spread_radius: px(0.),
                offset: point(px(0.), px(8.)),
                inset: false,
            }])
            .opacity(fade)
            .overflow_hidden()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(18.))
            .child(p.icon("search.svg", 17.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(14.))
                    .text_color(rgb(if self.selection.query.is_empty() {
                        p.muted()
                    } else {
                        p.ink()
                    }))
                    .child(query),
            )
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(p.muted()))
                    .whitespace_nowrap()
                    .child(if self.selection.visible.is_empty() {
                        "0 matches".to_owned()
                    } else {
                        format!(
                            "{} of {}",
                            self.selection
                                .index()
                                .and_then(|i| self.selection.number(i))
                                .unwrap_or(0),
                            self.selection.visible.len()
                        )
                    }),
            )
    }
}

impl Overlay {
    fn bottom_inset(&self) -> Pixels {
        (self.monitor.bounds.bottom() - self.monitor.work_area.bottom()).max(px(0.))
    }

    fn grid_screen(&self) -> (f32, f32) {
        (
            f32::from(self.monitor.bounds.size.width),
            f32::from(self.monitor.bounds.size.height - self.bottom_inset()),
        )
    }
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32();
        self.last_frame = now;
        if self.options.layout == SwitcherLayout::Carousel && self.flight.is_none() {
            self.tick_carousel_hold(now);
        }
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
            self.selection.row.arrive();
            open = 1.;
        } else {
            self.selection.row.step(dt);
        }
        let holding = self.drag.as_ref().is_some_and(|d| d.hold.is_some());
        if fade > 0. && (open < 1. || self.selection.row.is_moving() || flying.is_some() || holding)
        {
            window.request_animation_frame();
        }
        let mut root = div()
            .relative()
            .size_full()
            .bg(rgba((165. * open * fade) as u32))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_down))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::click))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::click))
            .on_scroll(cx.listener(Self::wheel));
        let screen = self.monitor.bounds.size;
        let screen = (f32::from(screen.width), f32::from(screen.height));
        let n = self.selection.visible.len();
        let chosen = self.selection.index();
        let grid = self.options.layout == SwitcherLayout::AllWindows;
        let (cols, capacity, grid_size) = grid_geometry(self.grid_screen(), n);
        self.columns = cols;
        let page = self.selection.row.chosen(n) / capacity;
        let size = card_size(screen);
        if grid
            && let Some(drag) = &self.drag
            && drag.moved
        {
            let pos = self
                .selection
                .visible
                .iter()
                .position(|&i| i == drag.index)
                .unwrap();
            let at = grid_spot(pos % capacity, cols, grid_size, screen, 0., open).rect;
            root = root.child(
                div()
                    .absolute()
                    .left(px(at.x))
                    .top(px(at.y))
                    .w(px(at.w))
                    .h(px(at.h))
                    .rounded(px(14.))
                    .border_1()
                    .border_color(rgb(self.palette.accent()))
                    .bg(rgba((self.palette.selected << 8) | 70))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(rgb(self.palette.ink()))
                    .child("Drop here"),
            );
        }
        let mut paint_order: Vec<_> = self.selection.visible.iter().copied().enumerate().collect();
        // Lift the selected and dragged surfaces above their neighbours.
        paint_order.sort_by_key(|&(_, i)| {
            (
                Some(i) == chosen,
                self.drag.as_ref().is_some_and(|d| d.moved && d.index == i),
            )
        });
        for card in &mut self.cards {
            card.bounds = None;
        }
        for (pos, index) in paint_order {
            let d = self.selection.row.distance(pos, n);
            let emphasis = grid_focus(&self.selection.row, pos, n);
            let focus_opacity = if grid { 0.66 + 0.34 * emphasis } else { 1. };
            let mut at = if grid {
                if pos / capacity != page {
                    continue;
                }
                grid_spot(pos % capacity, cols, grid_size, screen, emphasis, open)
            } else {
                spot(d, size, (screen.0 / 2., screen.1 * 0.53), open)
            };
            let is_dragged = self
                .drag
                .as_ref()
                .is_some_and(|drag| drag.moved && drag.index == index);
            {
                let card = &mut self.cards[index];
                if let Some(motion) = &mut card.motion {
                    if !cx.reduce_motion() {
                        let moving = motion.step(at, dt);
                        at = motion.pose();
                        if moving {
                            window.request_animation_frame();
                        } else {
                            card.motion = None;
                        }
                    } else {
                        card.motion = None;
                    }
                }
            }
            if let Some(drag) = &self.drag
                && is_dragged
                && grid
            {
                at.rect.x = f32::from(drag.pointer.x) - drag.grab.0 * at.rect.w;
                at.rect.y = f32::from(drag.pointer.y) - drag.grab.1 * at.rect.h;
            }
            let visible = at.shows > 0.001 && at.rect.x < screen.0 && at.rect.x + at.rect.w > 0.;
            if !visible {
                continue;
            }
            let card = &mut self.cards[index];
            let target = self.selection.targets[index];
            if !card.requested_thumbnail && flying.is_none() {
                card.thumbnail = Thumbnail::register(window, target);
                card.requested_thumbnail = true;
            }
            if !card.requested_icon && flying.is_none() {
                card.requested_icon = true;
                Self::load_icon(target, cx);
            }
            card.bounds = Some(at.rect.bounds());
            card.pose = Some(at);
            if let Some((thumb, ratio)) = &mut card.thumbnail {
                let bounds = flying
                    .filter(|_| Some(index) == chosen)
                    .unwrap_or_else(|| picture(at).fit(*ratio));
                card.preview = thumb
                    .place(
                        bounds,
                        self.monitor.scale,
                        if flying.is_some() {
                            1.
                        } else {
                            at.shows * focus_opacity
                        },
                    )
                    .then_some(bounds);
            }
            if fade > 0. {
                let selected = if grid {
                    chosen == Some(index)
                } else {
                    d.abs() < 0.5
                };
                root = root.child(card.draw(at, selected, fade, self.palette, pos + 1, is_dragged));
            }
        }
        // Offscreen and filtered windows own no live compositor resources.
        for card in &mut self.cards {
            if card.bounds.is_none() {
                card.preview = None;
                card.thumbnail = None;
                card.requested_thumbnail = false;
                card.pose = None;
                card.motion = None;
            }
        }
        if fade > 0. {
            root = root.child(self.header(screen, open, fade));
            if n == 0 {
                root = root.child(
                    div()
                        .absolute()
                        .top(px(screen.1 * 0.45))
                        .w_full()
                        .text_center()
                        .text_size(px(18.))
                        .text_color(rgb(0xffffff))
                        .child("No matching windows")
                        .child(
                            div()
                                .mt(px(8.))
                                .text_size(px(13.))
                                .text_color(rgb(0xd0d0d8))
                                .child("Backspace to edit your search · Esc to cancel"),
                        ),
                );
            }
            let reset = RectF {
                x: screen.0 - 146.,
                y: if screen.0 < 900. { 99. } else { 44. },
                w: 112.,
                h: 34.,
            };
            self.reset_bounds = Some(reset.bounds());
            root = root.child(
                div()
                    .absolute()
                    .left(px(reset.x))
                    .top(px(reset.y))
                    .w(px(reset.w))
                    .h(px(reset.h))
                    .rounded(px(11.))
                    .bg(rgb(self.palette.control))
                    .text_color(rgb(self.palette.ink()))
                    .text_size(px(11.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .opacity(open * fade)
                    .child("Reset order"),
            );
            root = root.child(
                div()
                    .absolute()
                    .bottom(px(20.) + self.bottom_inset())
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(24.))
                    .opacity(open * fade)
                    .when(grid && n > capacity, |footer| {
                        footer.child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgba(0xffffffb0))
                                .child(format!("Page {} / {}", page + 1, n.div_ceil(capacity))),
                        )
                    })
                    .children(
                        [
                            ("Tab", "Next"),
                            ("Enter", "Open"),
                            ("Esc", "Cancel"),
                            ("Alt + Left drag", "Reorder"),
                        ]
                        .map(|(key, label)| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(7.))
                                .child(
                                    div()
                                        .h(px(22.))
                                        .px(px(7.))
                                        .rounded(px(4.))
                                        .border_1()
                                        .border_color(rgba(0xffffff2c))
                                        .bg(rgba(0x15161be8))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(11.))
                                        .text_color(rgb(0xf3f3f5))
                                        .child(key),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(rgba(0xffffffd0))
                                        .child(label),
                                )
                        }),
                    ),
            );
        }
        root
    }
}

// The row can accumulate several turns. Grid emphasis must follow the
// wrapped distance, just like carousel geometry and the selected index.
fn grid_focus(row: &Row, pos: usize, n: usize) -> f32 {
    (1. - row.distance(pos, n).abs()).clamp(0., 1.)
}

// Bound the grid to useful preview sizes. Very large sessions page with selection.
fn grid_geometry(screen: (f32, f32), n: usize) -> (usize, usize, (f32, f32)) {
    let cols = ((screen.0 - 72.) / 240.).floor().clamp(2., 6.) as usize;
    let cols = cols.min(n.max(1));
    let rows = ((screen.1 - 210.) / 170.).floor().max(1.) as usize;
    let rows = rows.min(n.max(1).div_ceil(cols));
    let w = ((screen.0 - 96. - (cols - 1) as f32 * 24.) / cols as f32).min(330.);
    let h =
        ((screen.1 - 220. - (rows - 1) as f32 * 24.) / rows as f32).min(w * 0.62 + carousel::HEAD);
    (cols, cols * rows, (w, h))
}

fn grid_spot(
    pos: usize,
    cols: usize,
    (w, h): (f32, f32),
    screen: (f32, f32),
    selected: f32,
    open: f32,
) -> Spot {
    let scale = 0.92 + 0.16 * selected;
    let x = (screen.0 - (w * cols as f32 + (cols - 1) as f32 * 24.)) / 2.
        + (pos % cols) as f32 * (w + 24.);
    let y = 148. + (pos / cols) as f32 * (h + 24.) - 16. * selected;
    Spot {
        rect: RectF {
            x: x + (w - w * scale) / 2.,
            y: y + (1. - open) * 28.,
            w: w * scale,
            h: h * scale,
        },
        scale: (w * scale / 600.).max(0.60),
        shows: open,
    }
}

// Use logical cells rather than animated preview bounds. After insertion the
// same pointer still addresses the reserved slot, so neighbours cannot bounce
// the order back and forth while they slide out from underneath it.
fn grid_slot_at(
    screen: (f32, f32),
    n: usize,
    page: usize,
    pointer: Point<Pixels>,
) -> Option<usize> {
    let (cols, capacity, size) = grid_geometry(screen, n);
    let start = page * capacity;
    (start..(start + capacity).min(n)).find(|&pos| {
        let mut at = grid_spot(pos % capacity, cols, size, screen, 0., 1.).rect;
        at.x += 8.;
        at.y += 8.;
        at.w -= 16.;
        at.h -= 16.;
        at.bounds().contains(&pointer)
    })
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
    fn draw(
        &self,
        at: Spot,
        selected: bool,
        fade: f32,
        p: Palette,
        number: usize,
        dragged: bool,
    ) -> Div {
        let r = at.rect;
        let k = at.scale;
        let accent = p.accent();
        let title = div()
            .flex()
            .items_center()
            .gap(px(8. * k))
            .h(px(carousel::HEAD * k))
            .px(px(12. * k))
            .text_size(px((14. * k).max(11.)))
            .text_color(rgb(p.ink()))
            .when(selected, |el| el.font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .flex_none()
                    .min_w(px(21.))
                    .h(px(21.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.))
                    .bg(rgb(if selected { accent } else { p.control }))
                    .text_color(rgb(if selected { p.on_accent() } else { p.ink() }))
                    .font_weight(FontWeight::BOLD)
                    .child(number.to_string()),
            )
            .child(self.icon((22. * k).max(14.), p))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.title.clone()),
            )
            .when(selected, |title| {
                title.child(
                    div()
                        .flex_none()
                        .rounded_full()
                        .px(px(7.))
                        .py(px(2.))
                        .text_size(px(10.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .bg(rgb(accent))
                        .text_color(rgb(p.on_accent()))
                        .child("Selected"),
                )
            });
        div()
            .absolute()
            .left(px(r.x))
            .top(px(r.y))
            .w(px(r.w))
            .h(px(r.h))
            .cursor_pointer()
            .rounded(px((18. * k).max(12.)))
            .opacity(at.shows * fade)
            .bg(rgba(
                p.with_surface_color(p.card, 0.95)
                    .with_surface_color(
                        self.accent.unwrap_or(accent),
                        if selected { 0.12 } else { 0. },
                    )
                    .fill(),
            ))
            .border(px(if selected || dragged { 3. } else { 1. }))
            .border_color(rgb(if selected || dragged {
                accent
            } else {
                p.border
            }))
            .shadow(vec![BoxShadow {
                color: rgba(if selected {
                    (accent << 8) | 105
                } else {
                    0x00000030
                })
                .into(),
                blur_radius: px(if selected { 38. } else { 18. }),
                spread_radius: px(0.),
                offset: point(px(0.), px(8.)),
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
                        .child(self.icon(64. * k, p)),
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
    use crate::appearance::Background;
    use std::prelude::v1::test;

    struct Fixture(u32);

    fn fixture_input() {
        // Direct view commands are scripted rather than physical input. Give
        // the fixture the same last-input foreground eligibility as the hook's
        // menu mask, without typing into the user's foreground application.
        assert!(switcher::send_test_keys(&[(0xe8, false), (0xe8, true)]));
    }

    fn snapshot(name: &str) {
        let Some(directory) = std::env::var_os("HEXNOTCH_SWITCHER_QA_DIR") else {
            return;
        };
        use std::os::windows::process::CommandExt;
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory).unwrap();
        let result = std::process::Command::new("powershell.exe")
            .creation_flags(0x08000000)
            .args([
                "-NoProfile",
                "-Command",
                r#"
Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
$rect = [System.Windows.Forms.SystemInformation]::VirtualScreen
$bitmap = [System.Drawing.Bitmap]::new($rect.Width, $rect.Height)
$graphics = [System.Drawing.Graphics]::FromImage($bitmap)
$graphics.CopyFromScreen($rect.Left, $rect.Top, 0, 0, $bitmap.Size)
$bitmap.Save($env:HEXNOTCH_QA_SHOT)
$graphics.Dispose()
$bitmap.Dispose()
"#,
            ])
            .env("HEXNOTCH_QA_SHOT", directory.join(format!("{name}.png")))
            .status()
            .unwrap();
        assert!(result.success());
    }

    fn options(background: Background, layout: SwitcherLayout) -> AppearanceSettings {
        let mut settings = AppearanceSettings::default();
        settings.background = background;
        settings.switcher.layout = layout;
        settings
    }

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

    #[test]
    fn grid_pages_fit_with_a_raised_selected_card() {
        for screen in [(910., 512.), (1366., 768.), (1707., 1067.), (3440., 1440.)] {
            for n in [1, 3, 12, 80] {
                let (cols, capacity, size) = grid_geometry(screen, n);
                for pos in 0..capacity.min(n) {
                    let normal = grid_spot(pos, cols, size, screen, 0., 1.).rect;
                    let raised = grid_spot(pos, cols, size, screen, 1., 1.).rect;
                    assert!(raised.w > normal.w && raised.y < normal.y);
                    assert!(raised.x > 0. && raised.x + raised.w < screen.0);
                    assert!(
                        raised.y > 110. && raised.y + raised.h < screen.1 - 65.,
                        "{screen:?}: {raised:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn grid_drop_targets_stay_in_their_logical_cells_across_pages() {
        let screen = (1366., 768.);
        let n = 40;
        let (cols, capacity, size) = grid_geometry(screen, n);
        for pos in 0..n {
            let centre = grid_spot(pos % capacity, cols, size, screen, 0., 1.)
                .rect
                .bounds()
                .center();
            assert_eq!(grid_slot_at(screen, n, pos / capacity, centre), Some(pos));
        }
        assert_eq!(grid_slot_at(screen, n, 0, point(px(100.), px(60.))), None);
    }

    #[test]
    fn grid_focus_stays_zoomed_after_multiple_forward_and_reverse_cycles() {
        for n in [3, 6, 12, 40] {
            let mut row = Row::default();
            for direction in [1, -1] {
                for _ in 0..n * 3 {
                    row.go(direction, n);
                    row.arrive();
                    let chosen = row.chosen(n);
                    assert_eq!(grid_focus(&row, chosen, n), 1.);
                    for pos in 0..n {
                        if pos != chosen {
                            assert_eq!(grid_focus(&row, pos, n), 0.);
                        }
                    }
                    let selected = grid_spot(
                        0,
                        1,
                        (250., 170.),
                        (1366., 768.),
                        grid_focus(&row, chosen, n),
                        1.,
                    )
                    .rect;
                    let normal = grid_spot(0, 1, (250., 170.), (1366., 768.), 0., 1.).rect;
                    assert!(selected.w > normal.w && selected.y < normal.y);
                }
            }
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
    #[ignore = "injects keyboard input on the interactive desktop"]
    fn live_keyboard() {
        use ::windows::Win32::UI::Input::KeyboardAndMouse::{
            VK_A, VK_ESCAPE, VK_MENU, VK_SHIFT, VK_TAB,
        };
        struct ReleaseKeys;
        impl Drop for ReleaseKeys {
            fn drop(&mut self) {
                let _ = switcher::send_test_keys(&[
                    (VK_ESCAPE.0, false),
                    (VK_ESCAPE.0, true),
                    (VK_TAB.0, true),
                    (VK_SHIFT.0, true),
                    (VK_MENU.0, true),
                ]);
            }
        }
        let _release = ReleaseKeys;
        gpui_platform::application().with_assets(crate::icons::Icons).run(|cx| {
            let mut targets = Vec::new();
            for title in ["Keyboard notes", "Keyboard browser", "Keyboard terminal", "Keyboard files", "Keyboard mail", "Keyboard calendar", "Keyboard editor", "Keyboard settings"] {
                let window = cx.open_window(WindowOptions { focus: false, ..Default::default() }, |w, cx| {
                    w.set_window_title(title);
                    cx.new(|_| Fixture(0x26796c))
                }).unwrap();
                targets.push(window.update(cx, |_, w, _| Target::fixture(w)).unwrap());
            }
            let settings = cx.new(|_| AppearanceSettings::default());
            observe(&settings, cx);
            cx.spawn(async move |cx| {
                for layout in [SwitcherLayout::AllWindows, SwitcherLayout::Carousel] {
                    settings.update(cx, |s, cx| { s.alt_tab = true; s.switcher.layout = layout; cx.notify(); });
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    targets[0].activate();
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    assert!(switcher::send_test_keys(&[(VK_MENU.0, false), (VK_TAB.0, false), (VK_TAB.0, true)]));
                    cx.background_executor().timer(Duration::from_millis(350)).await;
                    let popup = cx.update(|cx| {
                        let windows: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Overlay>()).collect();
                        assert_eq!(windows.len(), 1, "injected Alt+Tab must open exactly one HexNotch switcher");
                        windows[0]
                    });
                    assert!(!switcher::native_switcher_active());
                    if layout == SwitcherLayout::AllWindows {
                        let n = popup.update(cx, |view, _, _| view.selection.visible.len()).unwrap();
                        assert!(n >= 6);
                        for reverse in [false, true] {
                            let mut keys = Vec::new();
                            if reverse { keys.push((VK_SHIFT.0, false)); }
                            for _ in 0..n * 2 { keys.extend([(VK_TAB.0, false), (VK_TAB.0, true)]); }
                            if reverse { keys.push((VK_SHIFT.0, true)); }
                            assert!(switcher::send_test_keys(&keys));
                            cx.background_executor().timer(Duration::from_millis(1500)).await;
                            popup.update(cx, |view, _, _| {
                                assert!(!view.selection.row.is_moving());
                                let pos = view.selection.row.chosen(n);
                                let selected = view.selection.index().unwrap();
                                let screen = view.monitor.bounds.size;
                                let screen = (f32::from(screen.width), f32::from(screen.height));
                                let (cols, capacity, size) = grid_geometry(view.grid_screen(), n);
                                let expected = grid_spot(pos % capacity, cols, size, screen, 1., 1.).rect.bounds();
                                let actual = view.cards[selected].bounds.unwrap();
                                assert!((actual.size.width - expected.size.width).abs() < px(1.), "selected preview must stay zoomed after complete Tab cycles");
                                assert!((actual.top() - expected.top()).abs() < px(1.), "selected preview must stay raised after wrapping");
                                snapshot(if reverse { "grid-cycle-reverse" } else { "grid-cycle-forward" });
                            }).unwrap();
                            assert!(!switcher::native_switcher_active());
                        }
                    }
                    let expected = popup.update(cx, |view, _, _| {
                        assert_eq!(view.options.layout, layout);
                        let number = view.selection.visible.iter().position(|&i| targets.contains(&view.selection.targets[i])).unwrap();
                        assert!(number < 9);
                        (number, view.selection.targets[view.selection.visible[number]])
                    }).unwrap();
                    assert!(switcher::send_test_keys(&[(0x31 + expected.0 as u16, false), (0x31 + expected.0 as u16, true), (VK_MENU.0, true)]));
                    cx.background_executor().timer(Duration::from_millis(350)).await;
                    assert!(popup.update(cx, |_, _, _| ()).is_err());
                    assert_eq!(switcher::tasks().0.first(), Some(&expected.1));
                    // Two very quick sessions queue their open/close messages
                    // before the UI can finish the first one.
                    for _ in 0..4 {
                        assert!(switcher::send_test_keys(&[(VK_MENU.0, false), (VK_TAB.0, false), (VK_TAB.0, true), (VK_MENU.0, true)]));
                    }
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    assert!(!switcher::native_switcher_active());
                    assert!(switcher::send_test_keys(&[(VK_MENU.0, false), (VK_TAB.0, false), (VK_TAB.0, true)]));
                    cx.background_executor().timer(Duration::from_millis(350)).await;
                    let popup = cx.update(|cx| {
                        let windows: Vec<_> = cx.windows().into_iter().filter_map(|w| w.downcast::<Overlay>()).collect();
                        assert_eq!(windows.len(), 1, "rapid reopen must retain keyboard ownership");
                        windows[0]
                    });
                    for _ in 0..5 { assert!(switcher::send_test_keys(&[(VK_TAB.0, false), (VK_TAB.0, true)])); }
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                    assert!(!switcher::native_switcher_active());
                    assert!(switcher::send_test_keys(&[(VK_A.0, false), (VK_A.0, true), (VK_MENU.0, true)]));
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                    popup.update(cx, |view, _, _| {
                        assert!(view.session.active() && view.session.pinned());
                        assert_eq!(view.selection.query.to_lowercase(), "a");
                    }).unwrap();
                    assert!(switcher::send_test_keys(&[(VK_TAB.0, false), (VK_TAB.0, true)]));
                    cx.background_executor().timer(Duration::from_millis(80)).await;
                    assert!(!switcher::native_switcher_active());
                    assert!(switcher::send_test_keys(&[(VK_ESCAPE.0, false), (VK_ESCAPE.0, true)]));
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                    assert!(popup.update(cx, |_, _, _| ()).is_err());
                    println!("Native keyboard path passed for {layout:?}: numbered focus, rapid reopen, repeated Tab, pinned search, cancel");
                }
                settings.update(cx, |s, cx| { s.alt_tab = false; cx.notify(); });
                cx.update(|cx| { for handle in cx.windows() { let _ = handle.update(cx, |_, w, _| w.remove_window()); } });
                cx.background_executor().timer(Duration::from_millis(300)).await;
                cx.update(|cx| cx.quit());
            }).detach();
        });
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
                        .update(|cx| {
                            Overlay::open(
                                selection.clone(),
                                options(Background::Black, SwitcherLayout::Carousel),
                                Session::default(),
                                cx,
                            )
                        })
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
                                if index == 1 && by == 1 {
                                    snapshot("carousel");
                                }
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
                    let swap = cx
                        .update(|cx| {
                            Overlay::open(
                                selection.clone(),
                                options(Background::Black, SwitcherLayout::Carousel),
                                Session::default(),
                                cx,
                            )
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let (centre, left_x, side_width, step) = swap
                        .update(cx, |view, w, cx| {
                            let centre = view.cards[1].bounds.unwrap().center();
                            let left = view.cards[0].bounds.unwrap();
                            let step = carousel::drag_step(
                                card_size((
                                    f32::from(monitor.bounds.size.width),
                                    f32::from(monitor.bounds.size.height),
                                ))
                                .0,
                            );
                            let pointer = centre - point(px(step + 4.), px(0.));
                            view.mouse_down(
                                &MouseDownEvent {
                                    button: MouseButton::Left,
                                    modifiers: Modifiers {
                                        alt: true,
                                        ..Default::default()
                                    },
                                    position: centre,
                                    ..Default::default()
                                },
                                w,
                                cx,
                            );
                            view.mouse_move(
                                &MouseMoveEvent {
                                    pressed_button: Some(MouseButton::Left),
                                    position: pointer,
                                    ..Default::default()
                                },
                                w,
                                cx,
                            );
                            assert_eq!(view.selection.order, [1, 0, 2]);
                            assert_eq!(view.selection.number(1), Some(1));
                            assert_eq!(view.selection.index(), Some(1));
                            view.mouse_move(
                                &MouseMoveEvent {
                                    pressed_button: Some(MouseButton::Left),
                                    position: centre - point(px(step - 1.), px(0.)),
                                    ..Default::default()
                                },
                                w,
                                cx,
                            );
                            assert_eq!(
                                view.selection.order,
                                [1, 0, 2],
                                "threshold jitter must not repeat immediately"
                            );
                            assert_eq!(
                                view.drag.as_ref().unwrap().hold.as_ref().unwrap().direction,
                                -1
                            );
                            (centre, left.left(), left.size.width, step)
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;
                    swap.update(cx, |view, w, cx| {
                        let neighbour = view.cards[0].bounds.unwrap();
                        assert!(neighbour.left() > left_x);
                        assert!((neighbour.size.width - side_width).abs() < px(1.));
                        assert!(
                            (view.cards[1].bounds.unwrap().center().x - centre.x).abs() < px(1.)
                        );
                        view.mouse_move(
                            &MouseMoveEvent {
                                pressed_button: Some(MouseButton::Left),
                                position: centre,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert!(
                            view.drag.as_ref().unwrap().hold.is_none(),
                            "returning to centre must stop repetition"
                        );
                        snapshot("carousel-hold-left-moving");
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let first_repeat = swap
                        .update(cx, |view, w, cx| {
                            assert!(view.cards[0].bounds.unwrap().center().x > centre.x);
                            assert_eq!(view.selection.order, [1, 0, 2]);
                            assert!(view.cards.iter().all(|c| c.motion.is_none()));
                            snapshot("carousel-hold-left-settled");
                            view.mouse_move(
                                &MouseMoveEvent {
                                    pressed_button: Some(MouseButton::Left),
                                    position: centre + point(px(step + 4.), px(0.)),
                                    ..Default::default()
                                },
                                w,
                                cx,
                            );
                            assert_eq!(view.selection.order, [0, 1, 2]);
                            assert_eq!(view.selection.index(), Some(1));
                            view.drag.as_ref().unwrap().hold.as_ref().unwrap().next_at
                        })
                        .unwrap();
                    // No more mouse movements: frame-driven holding must keep
                    // exchanging neighbours even with just three windows.
                    cx.background_executor()
                        .timer(Duration::from_millis(1100))
                        .await;
                    swap.update(cx, |view, w, cx| {
                        let hold = view.drag.as_ref().unwrap().hold.as_ref().unwrap();
                        assert!(
                            hold.next_at >= first_repeat + HOLD_REPEAT * 2,
                            "stationary hold must advance multiple repeat deadlines"
                        );
                        assert_eq!(view.selection.index(), Some(1));
                        assert!(
                            (view.cards[1].bounds.unwrap().center().x - centre.x).abs() < px(1.)
                        );
                        view.mouse_move(
                            &MouseMoveEvent {
                                pressed_button: Some(MouseButton::Left),
                                position: centre,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert!(view.drag.as_ref().unwrap().hold.is_none());
                        snapshot("carousel-hold-right-moving");
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let (last_frame, order) = swap
                        .update(cx, |view, _, _| {
                            assert!(view.cards.iter().all(|c| c.motion.is_none()));
                            snapshot("carousel-hold-stopped");
                            (view.last_frame, view.selection.order.clone())
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    swap.update(cx, |view, w, cx| {
                        assert_eq!(
                            view.last_frame, last_frame,
                            "centred hold must stop scheduling frames after settling"
                        );
                        assert_eq!(view.selection.order, order);
                        view.mouse_move(
                            &MouseMoveEvent {
                                pressed_button: Some(MouseButton::Left),
                                position: centre - point(px(step + 4.), px(0.)),
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert!(view.drag.as_ref().unwrap().hold.is_some());
                        let pointer = view.drag.as_ref().unwrap().pointer;
                        view.click(
                            &MouseUpEvent {
                                button: MouseButton::Left,
                                position: pointer,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert!(
                            view.drag.is_none(),
                            "releasing off centre must cancel the repeat"
                        );
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let (last_frame, order) = swap
                        .update(cx, |view, _, _| {
                            (view.last_frame, view.selection.order.clone())
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    swap.update(cx, |view, w, _| {
                        assert_eq!(view.last_frame, last_frame, "released drag must stay idle");
                        assert_eq!(view.selection.order, order);
                        view.dismiss(w);
                    })
                    .unwrap();
                    let light = cx
                        .update(|cx| {
                            Overlay::open(
                                selection,
                                options(Background::Light, SwitcherLayout::Carousel),
                                Session::default(),
                                cx,
                            )
                        })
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
                            let target = view.selection.chosen().unwrap();
                            fixture_input();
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
                    // A larger session exercises paging, filtering and drag identity.
                    let targets = cx.update(|cx| {
                        (0..12)
                            .map(|i| {
                                let handle = cx
                                    .open_window(
                                        WindowOptions {
                                            focus: false,
                                            window_bounds: Some(WindowBounds::Windowed(
                                                Bounds::centered_at(
                                                    monitor.bounds.center(),
                                                    size(px(800.), px(500.)),
                                                ),
                                            )),
                                            ..Default::default()
                                        },
                                        |w, cx| {
                                            w.set_window_title(&format!(
                                                "Workspace {} — {}",
                                                i + 1,
                                                if i == 4 { "Research notes" } else { "Project" }
                                            ));
                                            cx.new(|_| {
                                                Fixture([0x4156a6, 0x26796c, 0xac4677][i % 3])
                                            })
                                        },
                                    )
                                    .unwrap();
                                handle.update(cx, |_, w, _| Target::fixture(w)).unwrap()
                            })
                            .collect::<Vec<_>>()
                    });
                    let session = Session::default();
                    let grid = cx
                        .update(|cx| {
                            Overlay::open(
                                Selection::new(targets.clone(), true, 1).unwrap(),
                                options(Background::Cream, SwitcherLayout::AllWindows),
                                session.clone(),
                                cx,
                            )
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(1200))
                        .await;
                    let hover = grid
                        .update(cx, |view, w, cx| {
                            let pointer = view.cards[3].bounds.unwrap().center();
                            view.mouse_move(
                                &MouseMoveEvent {
                                    position: pointer,
                                    ..Default::default()
                                },
                                w,
                                cx,
                            );
                            assert_eq!(
                                view.selection.index(),
                                Some(3),
                                "hover must select the pointed window"
                            );
                            assert!(
                                !session.pinned(),
                                "hover alone must preserve Alt-release switching"
                            );
                            pointer
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    grid.update(cx, |view, w, cx| {
                        assert!(
                            view.cards[3].bounds.unwrap().size.width
                                > view.cards[2].bounds.unwrap().size.width,
                            "hover must zoom the selected preview"
                        );
                        snapshot("grid-hover");
                        view.command(Command::Step(1), w, cx);
                        assert_eq!(view.selection.index(), Some(4));
                        view.mouse_move(
                            &MouseMoveEvent {
                                position: hover,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert_eq!(
                            view.selection.index(),
                            Some(4),
                            "stationary pointer must not override Tab"
                        );
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    grid.update(cx, |view, w, cx| {
                        assert_eq!(view.selection.index(), Some(4));
                        view.mouse_move(
                            &MouseMoveEvent {
                                position: hover + point(px(1.), px(0.)),
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert_eq!(
                            view.selection.index(),
                            Some(3),
                            "moving the pointer must resume hover selection"
                        );
                        let before = view.selection.order.clone();
                        let start = view.cards[0].bounds.unwrap().center();
                        let end = view.cards[2].bounds.unwrap().center();
                        view.mouse_down(
                            &MouseDownEvent {
                                button: MouseButton::Left,
                                position: start,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        view.mouse_move(
                            &MouseMoveEvent {
                                pressed_button: Some(MouseButton::Left),
                                position: end,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert!(
                            view.drag.is_none(),
                            "plain left-drag must not begin rearranging"
                        );
                        assert_eq!(view.selection.order, before);
                        assert_eq!(
                            view.selection.index(),
                            Some(3),
                            "hover must stay inactive while a mouse button is held"
                        );
                        assert!(!session.pinned());
                        view.mouse_move(
                            &MouseMoveEvent {
                                position: point(px(0.), px(0.)),
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(900))
                        .await;
                    let last_frame = grid
                        .update(cx, |view, _, _| {
                            assert!(view.cards[1].preview.is_some());
                            snapshot("grid");
                            view.last_frame
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(800))
                        .await;
                    let (destination, neighbour_start) = grid
                        .update(cx, |view, w, cx| {
                            assert_eq!(
                                view.last_frame, last_frame,
                                "settled grid must stop requesting frames"
                            );
                            let start = view.cards[0].bounds.unwrap().center();
                            let end = view.cards[2].bounds.unwrap().center();
                            let neighbour_start = view.cards[2].bounds.unwrap().left();
                            view.mouse_down(
                                &MouseDownEvent {
                                    button: MouseButton::Left,
                                    modifiers: Modifiers {
                                        alt: true,
                                        ..Default::default()
                                    },
                                    position: start,
                                    ..Default::default()
                                },
                                w,
                                cx,
                            );
                            view.mouse_move(
                                &MouseMoveEvent {
                                    pressed_button: Some(MouseButton::Left),
                                    position: end,
                                    ..Default::default()
                                },
                                w,
                                cx,
                            );
                            assert_eq!(
                                &view.selection.order[..3],
                                &[1, 2, 0],
                                "grid must insert before releasing the pointer"
                            );
                            assert_eq!(view.selection.index(), Some(0));
                            (end, neighbour_start)
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;
                    grid.update(cx, |view, w, cx| {
                        assert!(
                            view.cards[2].bounds.unwrap().left() < neighbour_start,
                            "other windows must move during the drag"
                        );
                        assert!(view.cards[2].motion.is_some());
                        assert!(
                            (view.cards[0].bounds.unwrap().center().x - destination.x).abs()
                                < px(1.),
                            "dragged grid card must follow the pointer without jumping"
                        );
                        snapshot("grid-reorder-moving");
                        // A neighbour may still occupy the old cell visually; the
                        // logical reserved slot must prevent a second insertion.
                        view.mouse_move(
                            &MouseMoveEvent {
                                pressed_button: Some(MouseButton::Left),
                                position: destination + point(px(1.), px(0.)),
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert_eq!(&view.selection.order[..3], &[1, 2, 0]);
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(650))
                        .await;
                    grid.update(cx, |view, w, cx| {
                        assert_eq!(&view.selection.order[..3], &[1, 2, 0]);
                        assert!(view.cards[2].motion.is_none());
                        snapshot("grid-reorder-drag");
                        let pointer = destination + point(px(35.), px(0.));
                        view.mouse_move(
                            &MouseMoveEvent {
                                pressed_button: Some(MouseButton::Left),
                                position: pointer,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    grid.update(cx, |view, w, cx| {
                        let pointer = view.drag.as_ref().unwrap().pointer;
                        view.click(
                            &MouseUpEvent {
                                button: MouseButton::Left,
                                position: pointer,
                                ..Default::default()
                            },
                            w,
                            cx,
                        );
                        assert!(
                            view.cards[0].motion.is_some(),
                            "released card must animate into the reserved slot"
                        );
                        assert!(session.pinned());
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                    let last_frame = grid
                        .update(cx, |view, _, _| {
                            assert!(view.cards.iter().all(|c| c.motion.is_none()));
                            snapshot("grid-reorder-settled");
                            view.last_frame
                        })
                        .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(350))
                        .await;
                    grid.update(cx, |view, w, cx| {
                        assert_eq!(
                            view.last_frame, last_frame,
                            "grid must stop requesting frames after the drop settles"
                        );
                        for c in "research".chars() {
                            view.command(Command::Text(c), w, cx);
                        }
                        assert_eq!(view.selection.visible, [4]);
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(700))
                        .await;
                    grid.update(cx, |view, w, cx| {
                        assert!(view.cards[4].preview.is_some());
                        assert!(
                            view.cards
                                .iter()
                                .enumerate()
                                .all(|(i, c)| i == 4 || c.thumbnail.is_none())
                        );
                        snapshot("search");
                        view.command(Command::Text('z'), w, cx);
                        assert!(view.selection.visible.is_empty());
                        view.command(Command::Backspace, w, cx);
                        assert_eq!(view.selection.visible, [4]);
                        fixture_input();
                        view.command(Command::Number(0), w, cx);
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    assert!(!session.active());
                    assert!(grid.update(cx, |_, _, _| ()).is_err());
                    assert_eq!(
                        switcher::tasks().0.first(),
                        Some(&targets[4]),
                        "number shortcut should focus the filtered target"
                    );
                    let auto = cx
                        .update(|cx| {
                            let mut options = options(Background::Black, SwitcherLayout::Carousel);
                            options.switcher.focus_single_match = true;
                            Overlay::open(
                                Selection::new(targets.clone(), true, 1).unwrap(),
                                options,
                                Session::default(),
                                cx,
                            )
                        })
                        .unwrap();
                    auto.update(cx, |view, w, cx| {
                        for c in "research".chars() {
                            view.command(Command::Text(c), w, cx);
                        }
                        view.command(Command::Text('x'), w, cx);
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(800))
                        .await;
                    auto.update(cx, |view, w, cx| {
                        assert!(
                            view.selection.visible.is_empty(),
                            "stale single-match task must not accept a changed query"
                        );
                        view.command(Command::Backspace, w, cx);
                    })
                    .unwrap();
                    cx.background_executor()
                        .timer(Duration::from_millis(1000))
                        .await;
                    assert!(
                        auto.update(cx, |_, _, _| ()).is_err(),
                        "single match should focus after the pause"
                    );
                    if std::env::var_os("HEXNOTCH_SWITCHER_QA_DIR").is_some() {
                        let settings = cx.update(|cx| {
                            let host = cx
                                .open_window(
                                    WindowOptions {
                                        focus: false,
                                        ..Default::default()
                                    },
                                    |_, cx| cx.new(|_| Fixture(0x11131b)),
                                )
                                .unwrap();
                            let hotkeys = host
                                .update(cx, |_, w, _| Hotkeys::install(w, Default::default()).0)
                                .unwrap();
                            let appearance = cx.new(|_| AppearanceSettings::default());
                            let updates = cx.new(crate::ui::updates::Updates::new);
                            let fps = cx.new(|_| false);
                            let settings = crate::ui::settings::SettingsView::open(
                                WeakEntity::new_invalid(),
                                appearance,
                                updates,
                                hotkeys,
                                fps,
                                crate::ui::settings::Page::AltTab,
                                cx,
                            )
                            .unwrap();
                            (settings, host)
                        });
                        cx.background_executor()
                            .timer(Duration::from_millis(800))
                            .await;
                        snapshot("settings");
                        if let Ok(ms) = std::env::var("HEXNOTCH_QA_SETTINGS_HOLD_MS") {
                            cx.background_executor()
                                .timer(Duration::from_millis(ms.parse().unwrap_or(0)))
                                .await;
                        }
                        settings.0.update(cx, |_, w, _| w.remove_window()).unwrap();
                        settings.1.update(cx, |_, w, _| w.remove_window()).unwrap();
                        cx.background_executor()
                            .timer(Duration::from_millis(300))
                            .await;
                    }
                    // Destroy native fixtures while GPUI's accessibility thread
                    // locals are still alive, before COM tears the test thread down.
                    cx.update(|cx| {
                        for handle in cx.windows() {
                            let _ = handle.update(cx, |_, w, _| w.remove_window());
                        }
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(300))
                        .await;
                    cx.update(|cx| cx.quit());
                })
                .detach();
            });
    }
}
