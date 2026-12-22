use super::motion::PressFeedback;
use gpui::{prelude::*, *};

use super::{MUTED_TEXT, setting_group, setting_row};
use crate::{
    ui::updates::{Status, Updates},
    update::{CURRENT_VERSION, RELEASES_URL},
};

pub(super) struct UpdatePage {
    updates: Entity<Updates>,
    changelog: Entity<super::changelog::ChangeLog>,
}

impl UpdatePage {
    pub fn new(updates: Entity<Updates>, cx: &mut Context<Self>) -> Self {
        cx.observe(&updates, |_, _, cx| cx.notify()).detach();
        Self {
            updates,
            changelog: cx.new(|_| super::changelog::ChangeLog::new()),
        }
    }
}

impl Render for UpdatePage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updates = self.updates.read(cx);
        let busy = updates.busy();
        let status = match updates.status {
            Status::Checking => "Checking for updates…".to_owned(),
            Status::CheckFailed => updates.available_version.as_ref().map_or_else(
                || "Update check unavailable".to_owned(),
                |version| format!("Version {version} is available"),
            ),
            Status::UpToDate => "You’re up to date.".to_owned(),
            Status::Downloading { percent: 100 } => "Preparing the update…".to_owned(),
            Status::Downloading { percent } => format!("Downloading… {percent}%"),
            Status::Restarting => "Restarting HexNotch…".to_owned(),
            Status::Idle => updates.available_version.as_ref().map_or_else(
                || "Ready to check".to_owned(),
                |version| format!("Version {version} is available"),
            ),
        };
        let action = if updates.release.is_some() && updates.install.is_ok() {
            Some(action_button(
                "Download and update",
                !busy,
                cx.listener(|page, _, _, cx| {
                    page.updates.update(cx, Updates::download);
                }),
            ))
        } else if updates.available_version.is_some() {
            Some(action_button("Open release page", !busy, |_, _, cx| {
                cx.open_url(RELEASES_URL);
            }))
        } else {
            None
        };
        super::page_stack()
            .child(setting_group(
                "Software update",
                [
                    setting_row("Installed version", CURRENT_VERSION),
                    setting_row(
                        status,
                        action_button(
                            "Check for updates",
                            !busy,
                            cx.listener(|page, _, _, cx| page.updates.update(cx, Updates::check)),
                        ),
                    ),
                ],
            ))
            .children(action.map(|action| div().flex().justify_end().child(action)))
            .children(
                updates
                    .release
                    .as_ref()
                    .and(updates.install.err())
                    .map(|message| div().text_color(rgb(MUTED_TEXT)).child(message)),
            )
            .children(
                updates
                    .error
                    .clone()
                    .map(|message| div().text_color(rgb(0xffa59c)).child(message)),
            )
            .child(self.changelog.clone())
    }
}

fn action_button(
    label: &'static str,
    enabled: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> super::Button {
    super::action(label, enabled).on_press_if(enabled, on_click)
}
