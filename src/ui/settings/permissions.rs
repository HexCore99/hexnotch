use super::{motion::PressFeedback, *};

pub(super) struct Administrator {
    settings: Entity<AppearanceSettings>,
    elevated: bool,
    restarting: bool,
    restart_error: Option<String>,
    save_failed: bool,
}

impl Administrator {
    pub fn new(settings: Entity<AppearanceSettings>, cx: &mut Context<Self>) -> Self {
        cx.observe(&settings, |_, _, cx| cx.notify()).detach();
        Self {
            settings,
            elevated: crate::windows::startup::is_administrator(),
            restarting: false,
            restart_error: None,
            save_failed: false,
        }
    }

    pub fn status(&self) -> &'static str {
        if self.elevated {
            "HexNotch is running as administrator."
        } else {
            "HexNotch is running with standard permissions."
        }
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.restarting {
            return;
        }
        self.restart_error = None;
        self.save_failed = self
            .settings
            .update(cx, |settings, cx| {
                let mut next = settings.clone();
                next.run_as_administrator = !settings.run_as_administrator;
                next.save()?;
                *settings = next;
                cx.notify();
                Ok::<_, std::io::Error>(())
            })
            .is_err();
        if !self.save_failed
            && !self.settings.read(cx).run_as_administrator
            && let Err(error) = crate::windows::startup::administrator::remove()
        {
            self.restart_error = Some(format!(
                "Couldn’t remove the saved administrator permission. {error}"
            ));
        }
        cx.notify();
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
}

impl Render for Administrator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.settings.read(cx).run_as_administrator;
        let pending = enabled != self.elevated;
        let controls = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .when(self.restarting, |d| d.child("Restarting…"))
            .when(pending && !self.restarting, |d| {
                d.child(
                    action("Restart now", true)
                        .on_press(cx.listener(move |page, _, _, cx| page.restart(enabled, cx))),
                )
            })
            .child(
                setting_switch("run-as-administrator", enabled)
                    .when(self.restarting, |d| d.opacity(0.5).cursor_default())
                    .on_press_if(
                        !self.restarting,
                        cx.listener(|page, _, _, cx| page.toggle(cx)),
                    ),
            );
        setting_group(
            "Permissions",
            [setting_row("Always run as administrator", controls)],
        )
        .child(div().text_size(px(12.)).text_color(rgb(MUTED_TEXT)).child(
            "After approval, Windows Task Scheduler remembers this choice for future launches.",
        ))
        .when(pending && !self.restarting, |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED_TEXT))
                    .child("Restart to apply this change."),
            )
        })
        .when_some(
            self.restart_error.clone().or_else(|| {
                enabled
                    .then(crate::windows::startup::administrator::startup_error)
                    .flatten()
                    .map(String::from)
            }),
            |d, error| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(rgb(0xff9287))
                        .child(error),
                )
            },
        )
        .when(self.save_failed, |d| d.child(save_error()))
    }
}
