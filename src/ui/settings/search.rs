use super::{
    AppearanceSettings, CONTROL_BACKGROUND, CONTROL_HOVER, MUTED_TEXT, save_error, setting_group,
    setting_row, setting_switch, update_settings,
};
use crate::appearance::NotchPage;
use crate::ui::{button::PressFeedback, notch::Notch};
use crate::windows::search::{ScanIssues, defaults, drives};
use gpui::{prelude::*, *};
use std::path::PathBuf;

pub(super) struct SearchPage {
    settings: Entity<AppearanceSettings>,
    notch: WeakEntity<Notch>,
    issues: Entity<ScanIssues>,
    issue_page: usize,
    issues_expanded: bool,
    scan: Option<Task<()>>,
    status: Option<&'static str>,
    save_failed: bool,
    picker_failed: bool,
    restart_error: Option<String>,
    restarting: bool,
}

impl SearchPage {
    pub(super) fn new(
        settings: Entity<AppearanceSettings>,
        notch: WeakEntity<Notch>,
        issues: Entity<ScanIssues>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&issues, |page, issues, cx| {
            if issues.read(cx).is_empty() {
                page.issue_page = 0;
                page.issues_expanded = false;
            }
            cx.notify();
        })
        .detach();
        Self {
            settings,
            notch,
            issues,
            issue_page: 0,
            issues_expanded: false,
            scan: None,
            status: None,
            save_failed: false,
            picker_failed: false,
            restart_error: None,
            restarting: false,
        }
    }

    fn restart(&mut self, enabled: bool, cx: &mut Context<Self>) {
        use crate::windows::startup;
        if self.restarting {
            return;
        }
        self.restart_error = None;
        if enabled {
            match startup::request_administrator() {
                Ok(()) => cx.quit(),
                Err(error) => self.restart_error = Some(format!("Couldn’t restart. {error}")),
            }
        } else {
            match startup::restart_standard() {
                Ok(restart) => {
                    self.restarting = true;
                    let ready = cx
                        .background_executor()
                        .spawn(async move { restart.wait() });
                    cx.spawn(async move |this, cx| match ready.await {
                        Ok(()) => cx.update(|cx| cx.quit()),
                        Err(error) => {
                            let _ = this.update(cx, |page, cx| {
                                page.restarting = false;
                                page.restart_error = Some(format!("Couldn’t restart. {error}"));
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                }
                Err(error) => self.restart_error = Some(format!("Couldn’t restart. {error}")),
            }
        }
        cx.notify();
    }

    fn administrator_setting(&self, cx: &Context<Self>) -> Div {
        let enabled = self.settings.read(cx).run_as_administrator;
        let toggle = setting_switch("run-as-administrator", enabled).on_press(cx.listener(
            move |page, _, _, cx| {
                if page.restarting {
                    return;
                }
                page.restart_error = None;
                page.save_failed = page
                    .settings
                    .update(cx, |settings, cx| {
                        let mut next = settings.clone();
                        next.run_as_administrator = !enabled;
                        next.save()?;
                        *settings = next;
                        cx.notify();
                        Ok::<_, std::io::Error>(())
                    })
                    .is_err();
                cx.notify();
            },
        ));
        let elevated = crate::windows::startup::is_administrator();
        let status = if elevated {
            "Currently running as administrator."
        } else {
            "Currently running with standard permissions."
        };
        let controls = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .when(self.restarting, |controls| controls.child("Restarting…"))
            .when(enabled != elevated && !self.restarting, |controls| {
                controls.child(
                    button("Restart now")
                        .on_press(cx.listener(move |page, _, _, cx| page.restart(enabled, cx))),
                )
            })
            .child(toggle);
        setting_group("Permissions", [setting_row("Always run as administrator", controls)])
            .child(div().text_size(px(12.)).text_color(rgb(MUTED_TEXT))
                .child(format!("{status} Changes apply on next launch. Windows may ask for approval for the entire app. Some folders may still deny access.")))
            .when_some(self.restart_error.clone(), |group, error| group.child(
                div().text_size(px(12.)).text_color(rgb(0xff9287)).child(error)
            ))
    }

    fn issue_list(&self, cx: &Context<Self>) -> Div {
        const PER_PAGE: usize = 6;
        let issues = self.issues.read(cx);
        let pages = issues.len().div_ceil(PER_PAGE);
        let page = self.issue_page.min(pages.saturating_sub(1));
        let header = div()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .id("toggle-scan-issues")
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .text_color(rgb(0xffc478))
                    .hover(|d| d.text_color(rgb(0xffdfaf)))
                    .child(if self.issues_expanded { "▾" } else { "▸" })
                    .child(format!("Skipped items · Access denied ({})", issues.len()))
                    .on_press(cx.listener(|p, _, _, cx| {
                        p.issues_expanded = !p.issues_expanded;
                        cx.notify();
                    })),
            )
            .when(self.issues_expanded && pages > 1, |d| {
                d.when(page > 0, |d| {
                    d.child(button("Previous").on_press(cx.listener(move |p, _, _, cx| {
                        p.issue_page = page - 1;
                        cx.notify();
                    })))
                })
                .child(format!("{} / {pages}", page + 1))
                .when(page + 1 < pages, |d| {
                    d.child(button("Next").on_press(cx.listener(move |p, _, _, cx| {
                        p.issue_page = page + 1;
                        cx.notify();
                    })))
                })
            });
        let section = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .p(px(10.))
            .rounded_md()
            .bg(rgb(0x28282a))
            .text_size(px(12.))
            .child(header);
        if !self.issues_expanded {
            return section;
        }
        section.children(issues.iter().skip(page * PER_PAGE).take(PER_PAGE).map(
            |(path, reason)| {
                let label = if path.as_os_str().is_empty() {
                    "Search index".to_owned()
                } else {
                    path.display().to_string()
                };
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .child(div().child(label))
                    .child(div().text_color(rgb(MUTED_TEXT)).child(reason.clone()))
            },
        ))
    }

    fn rescan(&mut self, cx: &mut Context<Self>) {
        if self.scan.is_some() {
            return;
        }
        let (done, result) = async_channel::bounded(1);
        let _ = self
            .notch
            .update(cx, |notch, cx| notch.rescan_search(done, cx));
        self.status = None;
        self.scan = Some(cx.spawn(async move |this, cx| {
            let message = match result.recv().await {
                Ok(_) => "Re-scan complete.",
                Err(_) => "Re-scan stopped. Please try again.",
            };
            let _ = this.update(cx, |page, cx| {
                page.scan = None;
                page.status = Some(message);
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn change(&mut self, change: impl FnOnce(&mut Vec<PathBuf>), cx: &mut Context<Self>) {
        self.status = None;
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
        let enabled = self.settings.read(cx).page_visible(NotchPage::Search);
        let rescan = if self.scan.is_some() {
            button("Re-scanning…").cursor_default()
        } else if roots.is_empty() || !enabled {
            button("Re-scan").cursor_default().opacity(0.45)
        } else {
            button("Re-scan").on_press(cx.listener(|page, _, _, cx| page.rescan(cx)))
        };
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
                    .child(rescan)
                    .child(div().flex_1())
                    .child(button("Restore defaults").on_press(cx.listener(|p,_,_,cx|p.change(|v|*v=defaults(),cx)))))
                .when_some(self.status, |d, text| d.child(div().text_size(px(12.)).child(text)))
                .when(!enabled, |d| d.child("Enable the Search page to re-scan locations."))
                .child(self.administrator_setting(cx))
                .when(!self.issues.read(cx).is_empty(), |d| d.child(self.issue_list(cx)))
                .when(self.save_failed,|d|d.child(save_error()))
                .when(self.picker_failed,|d|d.child("Couldn’t open the picker."))
                .when(roots.is_empty(),|d|d.child("Only apps are searchable."))
                .child(setting_group("Whole drives",drives))
                .child(div().text_color(rgb(MUTED_TEXT)).text_size(px(11.)).child("Folders"))
                .children(rows))
    }
}
