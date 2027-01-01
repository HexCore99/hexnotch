use super::*;
use crate::appearance::SwitcherLayout;

pub(super) struct AltTabPage {
    settings: Entity<AppearanceSettings>,
    save_failed: bool,
}

impl AltTabPage {
    pub fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            save_failed: false,
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut AppearanceSettings), cx: &mut Context<Self>) {
        self.save_failed = update_settings(&self.settings, change, cx).is_err();
        cx.notify();
    }
}

fn option(icon: &'static str, label: impl IntoElement) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .child(settings_icon(icon, 17.))
        .child(label)
}

fn preview(layout: SwitcherLayout) -> Div {
    let grid = layout == SwitcherLayout::AllWindows;
    let card = |i: usize| {
        let selected = i == 1;
        div()
            .relative()
            .rounded(px(5.))
            .bg(rgb(0x363d4d))
            .border_1()
            .border_color(rgb(if selected { ACCENT } else { 0x535d70 }))
            .w(px(if grid {
                39.
            } else if selected {
                65.
            } else {
                42.
            }))
            .h(px(if grid {
                29.
            } else if selected {
                57.
            } else {
                38.
            }))
            .when(selected && !grid, |d| d.mt(px(-9.)))
            .child(
                div()
                    .absolute()
                    .left(px(5.))
                    .top(px(5.))
                    .w(px(14.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(rgb(0x94ccff)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(5.))
                    .right(px(6.))
                    .bottom(px(6.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(rgb(0x68758e)),
            )
    };
    div()
        .w_full()
        .h(px(112.))
        .rounded(px(10.))
        .bg(rgb(0x11131b))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(13.))
        .child(div().w(px(94.)).h(px(12.)).rounded_full().bg(rgb(0x545d72)))
        .child(if grid {
            div()
                .flex()
                .flex_col()
                .gap(px(5.))
                .children((0..2).map(|row| {
                    div()
                        .flex()
                        .gap(px(5.))
                        .children((0..4).map(move |i| card(row * 4 + i)))
                }))
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .children((0..3).map(card))
        })
}

impl Render for AltTabPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let active = settings.switcher.layout;
        page_stack()
            .child(setting_group("Window switching", [setting_row(
                option("keyboard.svg", "Use HexNotch for Alt+Tab"),
                setting_switch("alt-tab", settings.alt_tab).on_press(cx.listener(|this, _, _, cx| {
                    this.change(|s| s.alt_tab = !s.alt_tab, cx);
                })),
            )]).when(settings.alt_tab && !crate::ui::switcher::available(cx), |group| {
                group.child(div().text_size(px(11.)).text_color(rgb(MUTED_TEXT)).child("Couldn’t start Alt+Tab. Turn it off and on to retry."))
            }))
            .child(section_title("Layout"))
            .child(div().flex().gap(px(12.)).children([
                (SwitcherLayout::Carousel, "Carousel", "Large live previews, a few at a time."),
                (SwitcherLayout::AllWindows, "All windows", "An overview with room to arrange your windows."),
            ].map(|(layout, label, description)| {
                let selected = active == layout;
                div().id(label).flex_1().min_w_0().flex().flex_col().p(px(12.)).gap(px(10.)).rounded_xl().cursor_pointer()
                    .border_1().border_color(rgb(if selected { ACCENT } else { DIVIDER }))
                    .bg(rgb(if selected { 0x243549 } else { SURFACE }))
                    .when(!selected, |d| d.hover(|h| h.bg(rgb(CONTROL_BACKGROUND))))
                    .child(preview(layout))
                    .child(div().flex().items_center().justify_between().child(div().font_weight(FontWeight::SEMIBOLD).child(label))
                        .when(selected, |d| d.child(motion::check(ACCENT, cx))))
                    .child(div().text_size(px(12.)).text_color(rgb(MUTED_TEXT)).child(description))
                    .on_press(cx.listener(move |this, _, _, cx| this.change(|s| s.switcher.layout = layout, cx)))
            })))
            .child(setting_group("Search and arrangement", [
                setting_row(option("list-bullets.svg", div().child("Remember my order").child(div().text_size(px(11.)).text_color(rgb(MUTED_TEXT)).child("Keep your arrangement while these windows are open."))),
                    setting_switch("alt-tab-order", settings.switcher.remember_order).on_press(cx.listener(|this, _, _, cx| this.change(|s| s.switcher.remember_order = !s.switcher.remember_order, cx)))),
                setting_row(option("search.svg", div().child("Focus a single match automatically").child(div().text_size(px(11.)).text_color(rgb(MUTED_TEXT)).child("Switch after a short pause when one search result remains."))),
                    setting_switch("alt-tab-single", settings.switcher.focus_single_match).on_press(cx.listener(|this, _, _, cx| this.change(|s| s.switcher.focus_single_match = !s.switcher.focus_single_match, cx)))),
            ]))
            .child(div().rounded_xl().bg(rgb(SURFACE)).p(px(16.)).flex().flex_col().gap(px(8.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Make it yours"))
                .child(div().text_size(px(12.)).text_color(rgb(MUTED_TEXT)).child("Hold Alt and tap Tab to browse. Release Alt to focus the selected window."))
                .child(div().text_size(px(12.)).text_color(rgb(MUTED_TEXT)).child("Start typing or Alt-drag a card to keep the switcher open. Press Enter to focus, 1–9 to jump, or Esc to cancel. Middle-click a card to close its window.")))
            .when(self.save_failed, |d| d.child(save_error()))
    }
}
