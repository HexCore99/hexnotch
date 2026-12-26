use super::*;
use crate::appearance::MusicLayout;

pub(super) struct MusicPage {
    settings: Entity<AppearanceSettings>,
    save_failed: bool,
}

impl MusicPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            save_failed: false,
        }
    }
}

// These miniature players are decorative. Opening Settings never starts
// another media session or reads artwork from the user's current track.
fn preview(layout: MusicLayout) -> Div {
    let classic = layout == MusicLayout::Classic;
    let sky = || {
        linear_gradient(
            165.,
            linear_color_stop(rgb(0x504185), 0.),
            linear_color_stop(rgb(0xff9874), 1.),
        )
    };
    let sun = |diameter| {
        div()
            .absolute()
            .rounded_full()
            .size(px(diameter))
            .bg(rgb(0xffdfab))
    };
    let icon =
        |path: &'static str, size, color| svg().path(path).size(px(size)).text_color(rgb(color));
    let details = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(
            div()
                .truncate()
                .font_weight(FontWeight::BOLD)
                .text_size(px(if classic { 12. } else { 17. }))
                .child("Dusk"),
        )
        .child(
            div()
                .text_size(px(10.))
                .text_color(rgb(if classic { 0xb5adff } else { 0xeee4ff }))
                .child("Luna"),
        );
    let buttons = div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(icon("previous.svg", 10., 0xffffff))
        .child(
            div()
                .size(px(19.))
                .flex()
                .items_center()
                .justify_center()
                .when(!classic, |d| d.bg(rgb(0xffffff)).rounded_full())
                .child(icon(
                    "play.svg",
                    12.,
                    if classic { 0xffffff } else { 0x211934 },
                )),
        )
        .child(icon("next.svg", 10., 0xffffff));
    let bar = |width| {
        div()
            .h(px(3.))
            .rounded_full()
            .bg(rgba(0xffffff55))
            .child(div().h_full().w(px(width)).rounded_full().bg(rgb(0xd8ccff)))
    };
    let panel = div()
        .relative()
        .h(px(105.))
        .w_full()
        .rounded(px(12.))
        .overflow_hidden()
        .bg(rgb(0x101118))
        .p(px(12.))
        .flex()
        .flex_col()
        .justify_center()
        .gap(px(9.));
    if classic {
        panel
            .child(
                div()
                    .flex()
                    .gap(px(7.))
                    .items_center()
                    .child(
                        div()
                            .relative()
                            .size(px(39.))
                            .rounded(px(7.))
                            .bg(sky())
                            .child(sun(12.).right(px(6.)).top(px(7.))),
                    )
                    .child(details)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(buttons)
                            .child(bar(34.)),
                    ),
            )
            .child(bar(62.))
    } else {
        panel
            .bg(sky())
            .child(sun(32.).right(px(24.)).top(px(12.)))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(12.))
                    .bg(linear_gradient(
                        115.,
                        linear_color_stop(rgba(0x161127f0), 0.),
                        linear_color_stop(rgba(0x17132a33), 1.),
                    )),
            )
            .child(details)
            .child(bar(62.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(buttons)
                    .child(
                        div()
                            .flex()
                            .gap(px(5.))
                            .items_center()
                            .child(icon("volume-high.svg", 12., 0xffffff))
                            .child(bar(28.).w(px(48.))),
                    ),
            )
    }
}

impl Render for MusicPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.settings.read(cx).music_layout;
        let cards = [
            (
                MusicLayout::Classic,
                "Classic",
                "Square cover beside the track and controls.",
            ),
            (
                MusicLayout::Panorama,
                "Panorama",
                "Full-width artwork with a softly blurred background.",
            ),
        ];
        page_stack()
            .child(section_title("Player layout"))
            .child(
                div()
                    .flex()
                    .gap(px(12.))
                    .children(cards.map(|(layout, label, description)| {
                        let selected = layout == active;
                        div()
                            .id(label)
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .p(px(12.))
                            .gap(px(10.))
                            .rounded_xl()
                            .cursor_pointer()
                            .border_1()
                            .border_color(rgb(if selected { ACCENT } else { DIVIDER }))
                            .bg(rgb(if selected { 0x243549 } else { SURFACE }))
                            .when(!selected, |d| d.hover(|h| h.bg(rgb(CONTROL_BACKGROUND))))
                            .child(preview(layout))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                                    .when(selected, |d| d.child(motion::check(ACCENT, cx))),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED_TEXT))
                                    .child(description),
                            )
                            .on_press(cx.listener(move |this, _, _, cx| {
                                if !selected || this.save_failed {
                                    this.save_failed = update_settings(
                                        &this.settings,
                                        |s| s.music_layout = layout,
                                        cx,
                                    )
                                    .is_err();
                                    cx.notify();
                                }
                            }))
                    })),
            )
            .when(self.save_failed, |d| d.child(save_error()))
    }
}
