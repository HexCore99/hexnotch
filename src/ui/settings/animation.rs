use super::slider::{Drag, SliderPage};
use gpui::{prelude::*, *};

use super::{save_error, setting_group, update_settings};
use crate::appearance::AppearanceSettings;

pub(super) struct AnimationPage {
    settings: Entity<AppearanceSettings>,
    drag: Option<Drag>,
    save_failed: bool,
}

impl AnimationPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            drag: None,
            save_failed: false,
        }
    }
}

impl SliderPage for AnimationPage {
    const ROWS: &'static [(&'static str, u32, u32)] = &[
        ("Open after hovering", 0, 1000),
        ("Close after leaving", 0, 2000),
        ("Popup time", 250, 8000),
    ];
    const STEP: u32 = 25;
    const UNIT: &'static str = "ms";
    fn drag(&mut self) -> &mut Option<Drag> {
        &mut self.drag
    }
    fn commit(&mut self, row: usize, value: u32, cx: &mut Context<Self>) {
        self.save_failed = update_settings(
            &self.settings,
            |s| match row {
                0 => s.animation.hover_ms = value,
                1 => s.animation.leave_ms = value,
                _ => s.animation.popup_ms = value,
            },
            cx,
        )
        .is_err();
        cx.notify();
    }
}

impl Render for AnimationPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let anim = settings.animation;
        let mut values = [anim.hover_ms, anim.leave_ms, anim.popup_ms];
        if let Some(d) = self.drag {
            values[d.row] = d.value;
        }
        div()
            .child(Self::track_drag(cx))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(setting_group(
                "Behaviour",
                values
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| Self::slider(i, v, true, settings.background.accent(), cx)),
            ))
            .when(self.save_failed, |page| page.child(save_error()))
    }
}
