use super::motion::PressFeedback;
use super::{
    MUTED_TEXT, save_error, setting_group, setting_row, setting_switch,
    slider::{Drag, SliderPage},
    update_settings,
};
use crate::{
    appearance::{AppearanceSettings, NotchPage as Page},
    icons::page_icon,
    notch_geometry::MAX_OPEN_HEIGHT,
};
use gpui::{prelude::*, *};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
const ROW: f32 = 46.;
const GAP: f32 = 10.;
const PAD: f32 = 12.;
const VALUE_WIDTH: f32 = 48.;
use super::ACCENT;

pub(super) fn grip() -> Div {
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(2.))
        .children((0..3).map(|_| {
            div()
                .flex()
                .gap(px(2.))
                .children((0..2).map(|_| div().size(px(2.5)).rounded_full().bg(rgb(0x909095))))
        }))
}
struct Move {
    page: Page,
    start: Pixels,
    delta: f32,
    target: usize,
}

pub(super) struct Pages {
    settings: Entity<AppearanceSettings>,
    notch: WeakEntity<crate::ui::notch::Notch>,
    save_failed: bool,
    slider: Option<Drag>,
    moving: Option<Move>,
    positions: BTreeMap<Page, f32>,
    last_frame: Instant,
    preview_close: Option<Task<()>>,
}

fn insert(settings: &mut AppearanceSettings, page: Page, to: usize) {
    // Reorder within the visible or hidden group and preserve the other group's slots.
    let visible = settings.page_visible(page);
    let mut group: Vec<_> = settings
        .page_order
        .into_iter()
        .filter(|p| settings.page_visible(*p) == visible)
        .collect();
    let Some(from) = group.iter().position(|p| *p == page) else {
        return;
    };
    if to >= group.len() || to == from {
        return;
    }
    group.remove(from);
    group.insert(to, page);
    let mut next = group.into_iter();
    settings.page_order = settings.page_order.map(|p| {
        if settings.page_visible(p) == visible {
            next.next().unwrap()
        } else {
            p
        }
    });
}

impl SliderPage for Pages {
    const TRACK: f32 = 144.;
    const ROWS: &'static [(&'static str, u32, u32)] =
        &[("Height", 211, MAX_OPEN_HEIGHT); Page::DEFAULT_ORDER.len()];
    fn range(row: usize) -> (u32, u32) {
        (Page::DEFAULT_ORDER[row].minimum_height(), MAX_OPEN_HEIGHT)
    }
    fn clamp_value(row: usize, value: u32) -> u32 {
        value.clamp(Page::DEFAULT_ORDER[row].minimum_height(), MAX_OPEN_HEIGHT)
    }
    fn preview(&mut self, row: usize, value: u32, cx: &mut Context<Self>) {
        // A new gesture must not be closed by the previous gesture's timeout.
        self.preview_close = None;
        let page = Page::DEFAULT_ORDER[row];
        if self.settings.read(cx).page_height(page) != value {
            self.settings.update(cx, |settings, cx| {
                settings.page_heights.insert(page, value);
                cx.notify();
            });
        }
        let _ = self
            .notch
            .update(cx, |notch, cx| notch.preview_page_height(page, cx));
    }
    fn drag(&mut self) -> &mut Option<Drag> {
        &mut self.slider
    }
    fn commit(&mut self, row: usize, value: u32, cx: &mut Context<Self>) {
        let page = Page::DEFAULT_ORDER[row];
        self.change(
            |s| {
                s.page_heights.insert(page, value);
            },
            cx,
        );
        let animation = self.settings.read(cx).animation;
        let delay = Duration::from_millis(
            u64::from(
                animation
                    .duration_ms(true)
                    .max(animation.duration_ms(false)),
            ) + 750,
        );
        self.preview_close = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |page, cx| page.end_preview(cx));
        }));
    }
}

impl Pages {
    pub fn new(
        settings: Entity<AppearanceSettings>,
        notch: WeakEntity<crate::ui::notch::Notch>,
        cx: &Context<Self>,
    ) -> Self {
        cx.on_release(|this, cx| {
            let _ = this
                .notch
                .update(cx, |notch, cx| notch.end_page_height_preview(cx));
        })
        .detach();
        Self {
            settings,
            notch,
            save_failed: false,
            slider: None,
            moving: None,
            positions: BTreeMap::new(),
            last_frame: Instant::now(),
            preview_close: None,
        }
    }
    pub(super) fn end_preview(&self, cx: &mut App) {
        let _ = self
            .notch
            .update(cx, |notch, cx| notch.end_page_height_preview(cx));
    }
    fn change(&mut self, change: impl FnOnce(&mut AppearanceSettings), cx: &mut Context<Self>) {
        self.save_failed = update_settings(&self.settings, change, cx).is_err();
        cx.notify();
    }
    fn track_move(cx: &Context<Self>) -> impl IntoElement {
        let motion = cx.listener(|this, event: &MouseMoveEvent, _, cx| {
            let Some(m) = this.moving.as_mut() else {
                return;
            };
            if event.pressed_button != Some(MouseButton::Left) {
                this.moving = None;
                cx.notify();
                return;
            }
            let settings = this.settings.read(cx);
            let same_group = |p: &Page| settings.page_visible(*p) == settings.page_visible(m.page);
            let group = settings.page_order.into_iter().filter(same_group);
            let Some(from) = group.clone().position(|p| p == m.page) else {
                return;
            };
            let start = from as f32 * ROW;
            let top = (start + f32::from(event.position.y - m.start))
                .clamp(0., (group.count() - 1) as f32 * ROW);
            m.delta = top - start;
            m.target = (top / ROW).round() as usize;
            cx.notify();
        });
        let release = cx.listener(|this, event: &MouseUpEvent, _, cx| {
            if event.button == MouseButton::Left
                && let Some(m) = this.moving.take()
            {
                this.change(|s| insert(s, m.page, m.target), cx);
            }
        });
        canvas(
            |_, _, _| (),
            move |_, (), window, _| {
                window.on_mouse_event(move |e: &MouseMoveEvent, p, w, c| {
                    if p == DispatchPhase::Capture {
                        motion(e, w, c)
                    }
                });
                window.on_mouse_event(move |e: &MouseUpEvent, p, w, c| {
                    if p == DispatchPhase::Capture {
                        release(e, w, c)
                    }
                });
            },
        )
        .absolute()
        .size(px(0.))
    }
    fn row(
        &self,
        page: Page,
        i: usize,
        visible: bool,
        lifted: bool,
        narrow: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let settings = self.settings.read(cx);
        let slider_index = Page::DEFAULT_ORDER.iter().position(|p| *p == page).unwrap();
        let value = self
            .slider
            .filter(|d| d.row == slider_index)
            .map_or(settings.page_height(page), |d| d.value);
        let handle = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.moving = Some(Move {
                        page,
                        start: event.position.y,
                        delta: 0.,
                        target: i,
                    });
                    cx.notify();
                }),
            )
            .child(grip())
            .when(!narrow, |d| {
                d.child(
                    div()
                        .w(px(19.))
                        .flex_none()
                        .text_center()
                        .whitespace_nowrap()
                        .text_size(px(11.))
                        .text_color(rgb(MUTED_TEXT))
                        .child(if visible {
                            (i + 1).to_string()
                        } else {
                            "–".into()
                        }),
                )
            })
            .when(!narrow, |d| {
                d.child(
                    div()
                        .w(px(33.))
                        .h(px(25.))
                        .flex_none()
                        .rounded_md()
                        .bg(rgb(0x1c1c20))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            super::settings_icon(page_icon(page), 16.)
                                .when(!visible, |i| i.opacity(0.55)),
                        ),
                )
            })
            .child(div().truncate().text_size(px(13.)).child(page.label()));
        div()
            .id(page.label())
            .absolute()
            .w_full()
            .h(px(ROW))
            .flex()
            .items_center()
            .px(px(PAD))
            .gap(px(GAP))
            .when(i > 0, |d| d.border_t_1().border_color(rgb(super::DIVIDER)))
            .bg(rgb(if lifted { 0x394962 } else { super::SURFACE }))
            .hover(|d| d.bg(rgb(0x2d3340)))
            .when(lifted, |d| d.shadow_lg())
            .child(handle)
            .child(Self::slider_track(slider_index, value, true, ACCENT, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(GAP))
                    .child(
                        div()
                            .w(px(VALUE_WIDTH))
                            .flex_none()
                            .text_center()
                            .text_size(px(12.))
                            .text_color(rgb(0xcacacf))
                            .child(format!("{value} px")),
                    )
                    .child(div().flex_1())
                    .child(
                        setting_switch("visible", visible)
                            .tooltip(super::tip(if visible {
                                "Hide this page."
                            } else {
                                "Show this page in the notch."
                            }))
                            .on_press(cx.listener(move |this, _, _, cx| {
                                this.positions.clear();
                                this.change(|s| s.toggle_page_visibility(page), cx);
                            })),
                    ),
            )
    }
    fn group(
        &mut self,
        mut pages: Vec<Page>,
        visible: bool,
        blend: f32,
        window: &mut Window,
        cx: &Context<Self>,
    ) -> Div {
        let mut floating = None;
        if let Some(m) = &self.moving
            && let Some(from) = pages.iter().position(|p| *p == m.page)
        {
            let start = from as f32 * ROW;
            floating = Some((m.page, start + m.delta));
            pages.remove(from);
            pages.insert(m.target, m.page);
        }
        let mut y = 0.;
        let mut rows = Vec::new();
        let count = pages.len();
        for (i, page) in pages.into_iter().enumerate() {
            let lifted = floating.is_some_and(|(p, _)| p == page);
            let pos = self.positions.entry(page).or_insert(y);
            if lifted {
                *pos = floating.unwrap().1;
            } else if (y - *pos).abs() > 0.4 {
                *pos += (y - *pos) * blend;
                window.request_animation_frame();
            } else {
                *pos = y;
            }
            let top = *pos;
            rows.push((
                lifted,
                self.row(
                    page,
                    i,
                    visible,
                    lifted,
                    window.viewport_size().width < px(800.),
                    cx,
                )
                .top(px(top))
                .when(i == 0, |row| row.rounded_t_xl())
                .when(i + 1 == count, |row| row.rounded_b_xl()),
            ));
            y += ROW;
        }
        rows.sort_by_key(|(lifted, _)| *lifted);
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .px(px(PAD))
                    .gap(px(GAP))
                    .h(px(21.))
                    .text_size(px(12.))
                    .text_color(rgb(MUTED_TEXT))
                    .child(
                        super::section_title(if visible { "In your notch" } else { "Hidden" })
                            .flex_1(),
                    )
                    .child(
                        div()
                            .w(px(Self::TRACK))
                            .flex_none()
                            .text_center()
                            .child("Page height"),
                    )
                    .child(div().flex_1()),
            )
            .child(
                div()
                    .relative()
                    .h(px(y))
                    .rounded_xl()
                    .overflow_hidden()
                    .children(rows.into_iter().map(|(_, row)| row)),
            )
    }
}
impl Render for Pages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let attached = settings.page_dock_at_top;
        let (label, help) = match settings.notch_edge {
            crate::notch_geometry::Edge::Top => (
                "Page dock at top",
                "Turn off to place the dock at the bottom and the date and time at the top.",
            ),
            crate::notch_geometry::Edge::Bottom => (
                "Page dock at bottom",
                "Turn off to place the dock at the top and the date and time at the bottom.",
            ),
            crate::notch_geometry::Edge::Left => (
                "Page dock on left",
                "Turn off to place the page icons on the right.",
            ),
            crate::notch_geometry::Edge::Right => (
                "Page dock on right",
                "Turn off to place the page icons on the left.",
            ),
        };
        let (shown, hidden): (Vec<_>, Vec<_>) = settings
            .page_order
            .into_iter()
            .partition(|p| settings.page_visible(*p));
        let blend = if cx.reduce_motion() {
            1.
        } else {
            1. - (-self.last_frame.elapsed().as_secs_f32() * 20.).exp()
        };
        self.last_frame = Instant::now();
        super::page_stack()
            .child(setting_group(
                "Navigation",
                [setting_row(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.))
                        .py(px(10.))
                        .child(label)
                        .child(
                            div()
                                .text_size(px(11.))
                                .text_color(rgb(MUTED_TEXT))
                                .child(help),
                        ),
                    setting_switch("page-dock-at-top", attached).on_press(cx.listener(
                        |this, _, _, cx| {
                            this.change(
                                |settings| settings.page_dock_at_top = !settings.page_dock_at_top,
                                cx,
                            );
                        },
                    )),
                )],
            ))
            .child(Self::track_drag(cx))
            .child(Self::track_move(cx))
            .when(!shown.is_empty(), |d| {
                d.child(self.group(shown, true, blend, window, cx))
            })
            .when(!hidden.is_empty(), |d| {
                d.child(self.group(hidden, false, blend, window, cx))
            })
            .child(
                div()
                    .id("reset-heights")
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(32.))
                    .px(px(6.))
                    .rounded_md()
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED_TEXT))
                    .hover(|d| d.bg(rgb(0x303034)).text_color(rgb(0xffffff)))
                    .child("Reset all heights to default")
                    .child(div().text_size(px(18.)).text_color(rgb(ACCENT)).child("↺"))
                    .on_press(
                        cx.listener(|this, _, _, cx| this.change(|s| s.page_heights.clear(), cx)),
                    ),
            )
            .when(self.save_failed, |d| d.child(save_error()))
    }
}

#[cfg(test)]
mod tests {
    use super::{AppearanceSettings, Page::*, insert};
    #[test]
    fn insertion_shifts_neighbours_and_preserves_hidden_slots() {
        let mut s = AppearanceSettings::default();
        s.page_order = [
            Music,
            PrayerTimes,
            Pomodoro,
            FileShelf,
            Clipboard,
            ScreenTime,
            TaskManager,
            Search,
            Controls,
            Tasks,
            Timer,
            Notes,
            Gifs,
        ];
        s.toggle_page_visibility(Pomodoro);
        insert(&mut s, FileShelf, 0);
        assert_eq!(
            &s.page_order[..4],
            &[FileShelf, PrayerTimes, Music, Pomodoro]
        );
        insert(&mut s, FileShelf, 2);
        assert_eq!(
            &s.page_order[..4],
            &[Music, PrayerTimes, Pomodoro, FileShelf]
        );
    }
}
