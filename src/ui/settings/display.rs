use super::motion::PressFeedback;
use gpui::{prelude::*, *};

use super::{
    CONTROL_BACKGROUND, CONTROL_HOVER, save_error, setting_group, setting_row, update_settings,
};
use crate::appearance::AppearanceSettings;
use crate::windows::display::{FOLLOW_MOUSE, Monitor, monitors, selected_monitor};

pub(super) struct DisplayPage {
    appearance: Entity<AppearanceSettings>,
    save_failed: bool,
    monitor_list_open: bool,
}

impl DisplayPage {
    pub(super) fn new(appearance: Entity<AppearanceSettings>) -> Self {
        Self {
            appearance,
            save_failed: false,
            monitor_list_open: false,
        }
    }

    fn monitor_picker(
        &self,
        monitor: Option<&Monitor>,
        selection: Option<&str>,
        cx: &Context<Self>,
    ) -> Div {
        let label = match (monitor, selection) {
            (None, _) => "No display available".into(),
            (Some(_), None) => "Primary display".into(),
            (Some(_), Some(FOLLOW_MOUSE)) => "Follow pointer".into(),
            (Some(monitor), _) => monitor.label(),
        };
        setting_row(
            "Monitor",
            div()
                .id("monitor-picker")
                .tooltip(super::tip("Choose where the notch appears."))
                .flex()
                .items_center()
                .gap(px(10.0))
                .px(px(9.0))
                .h(px(28.))
                .text_size(px(12.))
                .rounded_md()
                .bg(rgb(CONTROL_BACKGROUND))
                .child(label)
                .when(monitor.is_some(), |button| {
                    button
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(CONTROL_HOVER)))
                        .child(
                            div()
                                .text_color(rgb(super::ACCENT))
                                .child(if self.monitor_list_open { "▴" } else { "▾" }),
                        )
                })
                .on_press_if(
                    monitor.is_some(),
                    cx.listener(|this, _, _, cx| {
                        this.monitor_list_open = !this.monitor_list_open;
                        cx.notify();
                    }),
                ),
        )
    }

    fn monitor_option(
        label: impl Into<SharedString>,
        device: Option<&str>,
        selected: bool,
        cx: &Context<Self>,
    ) -> super::Button {
        let id = SharedString::from(device.unwrap_or("primary").to_owned());
        let device = device.map(str::to_owned);
        div()
            .id(id)
            .px(px(10.0))
            .py(px(6.0))
            .rounded_md()
            .cursor_pointer()
            .when(selected, |item| item.bg(rgb(CONTROL_BACKGROUND)))
            .when(!selected, |item| {
                item.hover(|style| style.bg(rgb(CONTROL_HOVER)))
            })
            .child(label.into())
            .on_press(cx.listener(move |this, _, _, cx| {
                this.monitor_list_open = false;
                this.update_settings(|settings| settings.monitor = device.clone(), cx);
            }))
    }

    fn update_settings(
        &mut self,
        change: impl FnOnce(&mut AppearanceSettings),
        cx: &mut Context<Self>,
    ) {
        self.save_failed = update_settings(&self.appearance, change, cx).is_err();
        cx.notify();
    }
}

impl Render for DisplayPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.appearance.read(cx);
        let selection = settings.monitor.as_deref();
        let follows_mouse = settings.follows_mouse();
        let monitors = monitors();
        let monitor = selected_monitor(&monitors, selection);
        let monitor_picker = self.monitor_picker(monitor, selection, cx);
        let monitor_options = (self.monitor_list_open && !monitors.is_empty()).then(|| {
            div().p(px(5.0)).child(
                div()
                    .id("monitor-options")
                    .max_h(px(165.0))
                    .overflow_y_scroll()
                    .child(Self::monitor_option(
                        "Primary display",
                        None,
                        selection.is_none(),
                        cx,
                    ))
                    .child(Self::monitor_option(
                        "Follow pointer",
                        Some(FOLLOW_MOUSE),
                        follows_mouse,
                        cx,
                    ))
                    .children(monitors.iter().map(|item| {
                        Self::monitor_option(
                            item.label(),
                            Some(item.identity()),
                            selection.is_some() && !follows_mouse && monitor == Some(item),
                            cx,
                        )
                    })),
            )
        });

        super::page_stack()
            .child(setting_group(
                "Placement",
                std::iter::once(monitor_picker).chain(monitor_options),
            ))
            .when(self.save_failed, |page| page.child(save_error()))
    }
}
