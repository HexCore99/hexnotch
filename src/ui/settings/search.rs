use super::{
    AppearanceSettings, MUTED_TEXT, save_error, setting_group, setting_row, setting_switch,
    update_settings,
};
use crate::appearance::NotchPage;
use crate::ui::{button::PressFeedback, notch::Notch};
use crate::windows::search::{defaults, drives};
use gpui::{prelude::*, *};
use std::path::PathBuf;

pub(super) struct SearchPage {
    settings: Entity<AppearanceSettings>,
    notch: WeakEntity<Notch>,
    scan: Option<Task<()>>,
    status: Option<&'static str>,
    save_failed: bool,
    picker_failed: bool,
    restart_error: Option<String>,
    restarting: bool,
}

impl SearchPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>, notch: WeakEntity<Notch>) -> Self {
        Self {
            settings,
            notch,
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
        match startup::restart_async(enabled) {
            Ok(ready) => {
                self.restarting = true;
                cx.spawn(async move |this, cx| {
                    let result = ready.recv().await.unwrap_or_else(|_| {
                        Err(std::io::Error::other(
                            "The restart task stopped unexpectedly.",
                        ))
                    });
                    match result {
                        Ok(()) => cx.update(|cx| cx.quit()),
                        Err(error) => {
                            let _ = this.update(cx, |page, cx| {
                                page.restarting = false;
                                page.restart_error = Some(format!("Couldn’t restart. {error}"));
                                cx.notify();
                            });
                        }
                    }
                })
                .detach();
            }
            Err(error) => self.restart_error = Some(format!("Couldn’t restart. {error}")),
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
        let controls = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .when(self.restarting, |controls| controls.child("Restarting…"))
            .when(enabled != elevated && !self.restarting, |controls| {
                controls.child(
                    super::action("Restart now", true)
                        .on_press(cx.listener(move |page, _, _, cx| page.restart(enabled, cx))),
                )
            })
            .child(toggle);
        setting_group(
            "Permissions",
            [setting_row("Always run as administrator", controls)],
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(rgb(MUTED_TEXT))
                .child("Lets Search scan folders that require administrator access.")
                .when(enabled != elevated && !self.restarting, |d| {
                    d.child(" Restart to apply this change.")
                }),
        )
        .when_some(self.restart_error.clone(), |group, error| {
            group.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(0xff9287))
                    .child(error),
            )
        })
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

impl Render for SearchPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roots = &self.settings.read(cx).search_locations;
        let enabled = self.settings.read(cx).page_visible(NotchPage::Search);
        let rescan = if self.scan.is_some() {
            super::action("Re-scanning…", false)
        } else if roots.is_empty() || !enabled {
            super::action("Re-scan", false)
        } else {
            super::action("Re-scan", true)
                .tooltip(super::tip(
                    "Rebuild the search index for all selected locations.",
                ))
                .on_press(cx.listener(|page, _, _, cx| page.rescan(cx)))
        };
        let drives = drives();
        let locations = roots
            .iter()
            .filter(|path| !drives.contains(path))
            .cloned()
            .collect::<Vec<_>>();
        let has_folders = !locations.is_empty();
        let rows = locations.into_iter().enumerate().map(|(i, path)| {
            let label = path.display().to_string();
            div().child(
                div()
                    .id(("search-root", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_h(px(46.))
                    .px(px(12.))
                    .child(div().flex_1().min_w_0().truncate().child(label.clone()))
                    .tooltip(move |_, cx| cx.new(|_| super::Tip(label.clone().into())).into())
                    .child(
                        super::action("Remove", true)
                            .tooltip(super::tip(
                                "Stop searching this folder. Your files stay on disk.",
                            ))
                            .on_press(cx.listener(move |p, _, _, cx| {
                                p.change(|v| v.retain(|r| r != &path), cx)
                            })),
                    ),
            )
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
        let settings = self.settings.read(cx);
        let flyout = settings.flyout_search;
        let animate = settings.flyout_search_animation;
        let switch =
            setting_switch("flyout-search", flyout).on_press(cx.listener(move |page, _, _, cx| {
                page.save_failed = update_settings(
                    &page.settings,
                    |settings| settings.flyout_search = !flyout,
                    cx,
                )
                .is_err();
                cx.notify();
            }));
        let animation_switch = setting_switch("flyout-search-animation", animate).on_press(
            cx.listener(move |page, _, _, cx| {
                page.save_failed = update_settings(
                    &page.settings,
                    |settings| settings.flyout_search_animation = !animate,
                    cx,
                )
                .is_err();
                cx.notify();
            }),
        );
        super::page_stack()
            .child(setting_group(
                "Appearance",
                [
                    setting_row("Flyout Search", switch),
                    setting_row("Flyout animation", animation_switch),
                ],
            ))
            .child(setting_group("Search locations", [
                setting_row("Folders", super::action("Add folders…", true).on_press(cx.listener(|p,_,_,cx|p.pick(cx)))),
                setting_row("Search index", div().flex().gap(px(6.)).child(rescan)
                  .child(super::action("Restore defaults", true).tooltip(super::tip("Reset the list of folders and drives to the original selection.")).on_press(cx.listener(|p,_,_,cx|p.change(|v|*v=defaults(),cx))))),
            ]))
            .when_some(self.status, |d, text| d.child(div().text_size(px(12.)).child(text)))
            .when(!enabled, |d| d.child("Enable Search in Pages to re-scan locations."))
            .when(self.save_failed,|d|d.child(save_error()))
            .when(self.picker_failed,|d|d.child("Couldn’t open the picker."))
            .when(roots.is_empty(),|d|d.child("Only apps are searchable."))
            .when(has_folders,|d|d.child(setting_group("Included folders", rows)))
            .child(setting_group("Whole drives",drives))
            .child(self.administrator_setting(cx))
    }
}
