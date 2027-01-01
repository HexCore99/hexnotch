use crate::ui::palette::Palette;
use gpui::{prelude::*, *};

pub(super) fn button(theme: Palette, title: &'static str, size: f32, open: bool) -> Stateful<Div> {
    div()
        .id(title)
        .aria_label(title)
        .tooltip(crate::ui::settings::tip(title))
        .flex_none()
        .size(px(size))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .rounded(px(8.))
        .bg(rgb(if open { theme.selected } else { theme.control }))
        .hover(|button| button.bg(rgb(theme.hover)))
        .child(theme.icon("lightbulb.svg", 15.))
}

pub(super) fn popover(
    theme: Palette,
    title: &'static str,
    rows: &'static [(&'static str, &'static str)],
    top: f32,
    trigger_height: f32,
    height: f32,
    close: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
) -> Div {
    let offset = trigger_height + 6.;
    div()
        .absolute()
        .top(px(top))
        .right_0()
        .w(px(284.))
        // Include the trigger in the outside-click boundary so it can toggle the tips.
        .pt(px(offset))
        .on_mouse_down_out(close)
        .child(
            div()
                .id("tips-popover")
                .occlude()
                .max_h(px((height - top - offset - 3.).max(1.)))
                .overflow_y_scroll()
                .px(px(10.))
                .py(px(8.))
                .rounded(px(10.))
                .shadow_md()
                .border_1()
                .border_color(rgb(theme.border))
                .bg(rgb(theme.card))
                .text_color(rgb(theme.ink()))
                .text_size(px(12.))
                .line_height(px(15.))
                .child(
                    div()
                        .pb(px(5.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .children(rows.iter().map(|&(key, action)| {
                    div()
                        .flex()
                        .gap(px(8.))
                        .py(px(1.))
                        .child(
                            div()
                                .w(px(67.))
                                .flex_none()
                                .text_color(rgb(theme.muted()))
                                .child(key),
                        )
                        .child(div().flex_1().min_w_0().child(action))
                })),
        )
}
