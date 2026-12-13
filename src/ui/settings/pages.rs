use super::{
    MUTED_TEXT, save_error, setting_switch,
    slider::{Drag, SliderPage},
    update_settings,
};
use crate::ui::button::PressFeedback;
use crate::{
    appearance::{AppearanceSettings, NotchPage as Page},
    icons::page_icon,
    notch_geometry::MAX_OPEN_HEIGHT,
};
use gpui::{prelude::*, *};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

const ROW: f32 = 42.;
const SLIDER: f32 = 34.;
struct Move {
    page: Page,
    start: Pixels,
    delta: f32,
    target: usize,
}

pub(super) struct Pages {
    settings: Entity<AppearanceSettings>,
    save_failed: bool,
    expanded: BTreeSet<Page>,
    slider: Option<Drag>,
    moving: Option<Move>,
    positions: BTreeMap<Page, f32>,
    last_frame: Instant,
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
    const ROWS: &'static [(&'static str, u32, u32)] = &{
        let mut rows = [("Height", 0, MAX_OPEN_HEIGHT); Page::DEFAULT_ORDER.len()];
        let mut i = 0;
        while i < rows.len() {
            rows[i].1 = Page::DEFAULT_ORDER[i].minimum_height();
            i += 1;
        }
        rows
    };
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
    }
}

impl Pages {
    pub fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            save_failed: false,
            expanded: BTreeSet::new(),
            slider: None,
            moving: None,
            positions: BTreeMap::new(),
            last_frame: Instant::now(),
        }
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
            let mut y = 0.;
            let mut slots = vec![];
            for page in settings.page_order.into_iter().filter(same_group) {
                slots.push((page, y));
                y += ROW
                    + if this.expanded.contains(&page) {
                        SLIDER
                    } else {
                        0.
                    };
            }
            let start = slots.iter().find(|(p, _)| *p == m.page).unwrap().1;
            let top = (start + f32::from(event.position.y - m.start)).clamp(0., y - ROW);
            m.delta = top - start;
            m.target = slots
                .iter()
                .rposition(|(_, y)| *y <= top + ROW / 2.)
                .unwrap_or(0);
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
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let expanded = self.expanded.contains(&page);
        let settings = self.settings.read(cx);
        let slider_index = Page::DEFAULT_ORDER.iter().position(|p| *p == page).unwrap();
        let value = self
            .slider
            .filter(|d| d.row == slider_index)
            .map_or(settings.page_height(page), |d| d.value);
        div()
            .id(page.label())
            .absolute()
            .w_full()
            .flex()
            .flex_col()
            .cursor_pointer()
            .bg(rgb(if lifted { 0x494452 } else { 0x28282a }))
            .hover(|d| d.bg(rgb(0x36363a)))
            .when(lifted, |d| {
                d.rounded_lg()
                    .shadow_lg()
                    .border_1()
                    .border_color(rgb(0x9985e6))
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(ROW))
                    .px(px(10.))
                    .gap(px(9.))
                    .child(
                        div()
                            .id("height")
                            .size(px(23.))
                            .rounded_md()
                            .bg(rgb(0x414147))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|d| d.bg(rgb(0x565661)))
                            .child(if expanded { "−" } else { "+" })
                            .on_press(cx.listener(move |this, _, _, cx| {
                                if !this.expanded.remove(&page) {
                                    this.expanded.insert(page);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .gap(px(9.))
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
                            .child(
                                div()
                                    .w(px(15.))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child(if visible {
                                        (i + 1).to_string()
                                    } else {
                                        "–".into()
                                    }),
                            )
                            .child(
                                div()
                                    .w(px(38.))
                                    .h(px(25.))
                                    .rounded_md()
                                    .bg(rgb(0x16161a))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(svg().path(page_icon(page)).size(px(16.)).text_color(
                                        rgb(if visible { 0xb9aaff } else { MUTED_TEXT }),
                                    )),
                            )
                            .child(page.label())
                            .child(
                                div()
                                    .ml_auto()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child(format!("{value} px")),
                            ),
                    )
                    .child(setting_switch("visible", visible).on_press(cx.listener(
                        move |this, _, _, cx| {
                            this.positions.clear();
                            this.change(|s| s.toggle_page_visibility(page), cx);
                        },
                    ))),
            )
            .when(expanded, |d| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(SLIDER))
                        .px(px(7.))
                        .gap(px(6.))
                        .child(
                            Self::slider(
                                slider_index,
                                value,
                                true,
                                settings.background.accent(),
                                cx,
                            )
                            .flex_1(),
                        )
                        .child(
                            div()
                                .id("default")
                                .text_size(px(11.))
                                .text_color(rgb(0xc4b3ff))
                                .child("Default")
                                .on_press(cx.listener(move |this, _, _, cx| {
                                    this.change(
                                        |s| {
                                            s.page_heights.remove(&page);
                                        },
                                        cx,
                                    )
                                })),
                        ),
                )
            })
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
            let start = pages[..from]
                .iter()
                .map(|p| {
                    ROW + if self.expanded.contains(p) {
                        SLIDER
                    } else {
                        0.
                    }
                })
                .sum::<f32>();
            floating = Some((m.page, start + m.delta));
            pages.remove(from);
            pages.insert(m.target, m.page);
        }
        let mut y = 0.;
        let mut rows = Vec::new();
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
            rows.push((lifted, self.row(page, i, visible, lifted, cx).top(px(top))));
            y += ROW
                + if self.expanded.contains(&page) {
                    SLIDER
                } else {
                    0.
                };
        }
        rows.sort_by_key(|(lifted, _)| *lifted);
        div()
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(rgb(MUTED_TEXT))
                    .child(if visible { "In your notch" } else { "Hidden" }),
            )
            .child(
                div()
                    .relative()
                    .h(px(y))
                    .rounded_lg()
                    .overflow_hidden()
                    .bg(rgb(0x19191c))
                    .children(rows.into_iter().map(|(_, row)| row)),
            )
    }
}
impl Render for Pages {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let (shown, hidden): (Vec<_>, Vec<_>) = settings
            .page_order
            .into_iter()
            .partition(|p| settings.page_visible(*p));
        let blend = 1. - (-self.last_frame.elapsed().as_secs_f32() * 20.).exp();
        self.last_frame = Instant::now();
        div()
            .id("pages-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(Self::track_drag(cx))
            .child(Self::track_move(cx))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .pb(px(12.))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(rgb(MUTED_TEXT))
                            .child("Drag to reorder. Use + to adjust a page’s height."),
                    )
                    .when(!shown.is_empty(), |d| {
                        d.child(self.group(shown, true, blend, window, cx))
                    })
                    .when(!hidden.is_empty(), |d| {
                        d.child(self.group(hidden, false, blend, window, cx))
                    })
                    .when(self.save_failed, |d| d.child(save_error())),
            )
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
