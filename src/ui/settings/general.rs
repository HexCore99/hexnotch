use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};
use windows::ApplicationModel::StartupTaskState;

use super::{
    MUTED_TEXT, save_error, setting_group, setting_row, setting_switch, step_button,
    update_settings,
};
use crate::appearance::{
    AppearanceSettings, MAX_IDLE_COLLAPSE_DELAY_SECS, MIN_IDLE_COLLAPSE_DELAY_SECS,
};
use crate::windows::startup;

pub(super) struct GeneralPage {
    settings: Entity<AppearanceSettings>,
    save_failed: bool,
    packaged: bool,
    startup_state: Option<StartupTaskState>,
    startup_pending: bool,
    startup_error: Option<&'static str>,
}

impl GeneralPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            settings,
            save_failed: false,
            packaged: startup::is_packaged(),
            startup_state: None,
            startup_pending: false,
            startup_error: None,
        };
        if page.packaged {
            page.update_packaged_startup(None, cx);
        }
        page
    }

    fn update_packaged_startup(&mut self, enabled: Option<bool>, cx: &mut Context<Self>) {
        self.startup_pending = true;
        self.startup_error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = match enabled {
                Some(enabled) => startup::set_packaged_enabled(enabled).await,
                None => startup::packaged_state().await,
            };
            let _ = this.update(cx, |page, cx| {
                page.startup_pending = false;
                match result {
                    Ok(state) => page.startup_state = Some(state),
                    Err(error) => {
                        eprintln!("Couldn’t configure startup: {error}");
                        page.startup_error = Some("Couldn’t access the Windows startup setting.");
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn set_portable_startup(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.startup_error = self
            .settings
            .update(cx, |settings, cx| {
                let mut next = settings.clone();
                next.open_on_startup = enabled;
                startup::set_portable_enabled(enabled)?;
                if let Err(error) = next.save() {
                    if let Err(rollback) = startup::set_portable_enabled(settings.open_on_startup) {
                        eprintln!("Couldn’t restore the startup registration: {rollback}");
                    }
                    return Err(error);
                }
                *settings = next;
                cx.notify();
                Ok::<_, std::io::Error>(())
            })
            .err()
            .map(|error| {
                eprintln!("Couldn’t change startup: {error}");
                "Couldn’t change the Windows startup setting."
            });
        cx.notify();
    }

    fn startup_group(&self, cx: &Context<Self>) -> Div {
        let enabled = if self.packaged {
            matches!(
                self.startup_state,
                Some(StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy)
            )
        } else {
            self.settings.read(cx).open_on_startup
        };
        let status = match self.startup_state {
            Some(StartupTaskState::DisabledByUser) => {
                Some("Re-enable wi-notch in Windows Settings → Apps → Startup.")
            }
            Some(StartupTaskState::DisabledByPolicy | StartupTaskState::EnabledByPolicy) => {
                Some("Managed by Windows policy.")
            }
            _ => None,
        };
        let toggle = setting_switch("open-on-startup", enabled)
            .when(self.startup_pending || status.is_some(), |toggle| {
                toggle.opacity(0.5).cursor_default()
            })
            .when(!self.startup_pending && status.is_none(), |toggle| {
                toggle.on_press(cx.listener(move |page, _, _, cx| {
                    if page.packaged {
                        page.update_packaged_startup(page.startup_state.map(|_| !enabled), cx);
                    } else {
                        page.set_portable_startup(!enabled, cx);
                    }
                }))
            });
        setting_group("Startup", [setting_row("Open on startup", toggle)]).when_some(
            self.startup_error.or(status),
            |group, message| {
                group.child(
                    div()
                        .px(px(6.0))
                        .text_size(px(11.0))
                        .text_color(rgb(MUTED_TEXT))
                        .child(message),
                )
            },
        )
    }

    fn update_settings(
        &mut self,
        change: impl FnOnce(&mut AppearanceSettings),
        cx: &mut Context<Self>,
    ) {
        self.save_failed = update_settings(&self.settings, change, cx).is_err();
        cx.notify();
    }

    fn delay_button(increase: bool, enabled: bool, cx: &Context<Self>) -> Stateful<Div> {
        step_button(
            increase,
            enabled,
            cx.listener(move |page, _, _, cx| {
                page.update_settings(
                    |settings| {
                        let seconds = settings.idle_collapse_seconds();
                        let next = if increase { seconds + 5 } else { seconds - 5 };
                        settings.idle_collapse_delay_secs =
                            next.clamp(MIN_IDLE_COLLAPSE_DELAY_SECS, MAX_IDLE_COLLAPSE_DELAY_SECS);
                    },
                    cx,
                );
            }),
        )
    }
}

impl Render for GeneralPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let auto = settings.auto_minimal;
        let always = settings.always_minimal;
        let sync_visualizer = settings.sync_visualizer;
        let seconds = settings.idle_collapse_seconds();
        let auto_switch = setting_switch("auto-minimal", auto)
            .tooltip(super::tip(
                "Shrink the notch to a thin strip after the idle delay.",
            ))
            .on_press(cx.listener(|page, _, _, cx| {
                page.update_settings(
                    |settings| settings.auto_minimal = !settings.auto_minimal,
                    cx,
                );
            }));
        let always_switch = setting_switch("always-minimal", always)
            .tooltip(super::tip(
                "Keep the notch as a strip until you hover over it.",
            ))
            .on_press(cx.listener(|page, _, _, cx| {
                page.update_settings(
                    |settings| settings.always_minimal = !settings.always_minimal,
                    cx,
                );
            }));
        let sync_switch = setting_switch("sync-visualizer", sync_visualizer)
            .tooltip(super::tip(
                "Match the music visualizer to the audio playing on this PC.",
            ))
            .on_press(cx.listener(|page, _, _, cx| {
                page.update_settings(
                    |settings| settings.sync_visualizer = !settings.sync_visualizer,
                    cx,
                );
            }));
        let delay = div()
            .flex()
            .items_center()
            .child(Self::delay_button(
                false,
                auto && seconds > MIN_IDLE_COLLAPSE_DELAY_SECS,
                cx,
            ))
            .child(
                div()
                    .w(px(70.0))
                    .text_center()
                    .child(format!("{seconds} s")),
            )
            .child(Self::delay_button(
                true,
                auto && seconds < MAX_IDLE_COLLAPSE_DELAY_SECS,
                cx,
            ));

        let always_label = div()
            .flex()
            .flex_col()
            .child("Always minimal")
            .when(always, |label| {
                label.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(MUTED_TEXT))
                        .child("Hover over the strip to expand the notch."),
                )
            });

        super::page_stack()
            .child(self.startup_group(cx))
            .child(setting_group(
                "Notch",
                [
                    setting_row("Minimize when idle", auto_switch),
                    setting_row("Idle delay", delay),
                    setting_row(always_label, always_switch),
                ],
            ))
            .child(setting_group(
                "Playback",
                [setting_row("Sync visualizer", sync_switch)],
            ))
            .when(self.save_failed, |page| page.child(save_error()))
    }
}
