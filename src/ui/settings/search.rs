use super::{
    AppearanceSettings, CONTROL_BACKGROUND, CONTROL_HOVER, MUTED_TEXT, save_error, setting_group,
    setting_row, setting_switch, update_settings,
};
use crate::ui::button::PressFeedback;
use crate::windows::search::{defaults, drives};
use gpui::{prelude::*, *};
use std::path::PathBuf;

pub(super) struct SearchPage {
    settings: Entity<AppearanceSettings>,
    save_failed: bool,
    picker_failed: bool,
}

impl SearchPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            save_failed: false,
            picker_failed: false,
        }
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<PathBuf>), cx: &mut Context<Self>) {
        self.save_failed =
            update_settings(&self.settings, |s| change(&mut s.search_locations), cx).is_err();
        self.picker_failed = false;
        cx.notify();
    }

    fn pick(&mut self, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            directories: true,
            files: false,
            multiple: true,
            prompt: Some("Include in search".into()),
        });
        cx.spawn(async move |this, cx| {
            let result = selection.await;
            let _ = this.update(cx, |page, cx| match result {
                Ok(Ok(Some(paths))) => page.change(
                    |roots| {
                        for path in paths {
                            if path.is_dir() && !roots.contains(&path) {
                                roots.push(path)
                            }
                        }
                    },
                    cx,
                ),
                Ok(Ok(None)) => {}
                _ => {
                    page.picker_failed = true;
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

fn button(label: &'static str) -> Stateful<Div> {
    div()
        .id(label)
        .px(px(10.))
        .py(px(5.))
        .rounded_md()
        .cursor_pointer()
        .text_size(px(12.))
        .bg(rgb(CONTROL_BACKGROUND))
        .hover(|d| d.bg(rgb(CONTROL_HOVER)))
        .child(label)
}

impl Render for SearchPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roots = &self.settings.read(cx).search_locations;
        let drives = drives();
        let locations = roots
            .iter()
            .filter(|path| !drives.contains(path))
            .cloned()
            .collect::<Vec<_>>();
        let rows = locations.into_iter().enumerate().map(|(i, path)| {
            let label = path.display().to_string();
            div()
                .id(("search-root", i))
                .flex()
                .items_center()
                .gap(px(8.))
                .p(px(10.))
                .rounded_md()
                .bg(rgb(0x28282a))
                .child(div().flex_1().min_w(px(0.)).text_size(px(12.)).child(label))
                .child(button("Remove").on_press(
                    cx.listener(move |p, _, _, cx| p.change(|v| v.retain(|r| r != &path), cx)),
                ))
        });
        let drives = drives.into_iter().enumerate().map(|(i, drive)| {
            let checked = roots.contains(&drive);
            setting_row(
                format!("Drive {}", drive.display()),
                setting_switch(SharedString::from(format!("drive-{i}")), checked).on_press(
                    cx.listener(move |p, _, _, cx| {
                        p.change(
                            |v| {
                                if checked {
                                    v.retain(|path| path != &drive)
                                } else {
                                    v.push(drive.clone())
                                }
                            },
                            cx,
                        )
                    }),
                ),
            )
        });
        div().id("search-settings").flex_1().min_h_0().overflow_y_scroll().child(
            div().pb(px(16.)).flex().flex_col().gap(px(12.))
                .child(div().text_color(rgb(MUTED_TEXT)).text_size(px(12.)).child("Choose folders or entire drives. Search includes files and subfolders inside them. Installed apps are always searchable."))
                .child(div().flex().gap(px(6.)).items_center()
                    .child(button("Add folders").on_press(cx.listener(|p,_,_,cx|p.pick(cx))))
                    .child(div().flex_1())
                    .child(button("Restore defaults").on_press(cx.listener(|p,_,_,cx|p.change(|v|*v=defaults(),cx)))))
                .when(self.save_failed,|d|d.child(save_error()))
                .when(self.picker_failed,|d|d.child("Couldn’t open the picker."))
                .when(roots.is_empty(),|d|d.child("Only apps are searchable."))
                .child(setting_group("Whole drives",drives))
                .child(div().text_color(rgb(MUTED_TEXT)).text_size(px(11.)).child("Folders"))
                .children(rows))
    }
}
