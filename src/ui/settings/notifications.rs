use crate::ui::button::PressFeedback;
use std::{fs::File, io::Read, path::Path};

use gpui::{prelude::*, *};

use super::{MUTED_TEXT, save_error, setting_group, setting_row, setting_switch, update_settings};
use crate::{
    appearance::{AlertSound, AppearanceSettings, SoundSetting},
    windows::audio::preview_alert_sound,
};

pub(super) struct NotificationsPage {
    settings: Entity<AppearanceSettings>,
    save_failed: bool,
    error: Option<&'static str>,
}

impl NotificationsPage {
    pub(super) fn new(settings: Entity<AppearanceSettings>) -> Self {
        Self {
            settings,
            save_failed: false,
            error: None,
        }
    }

    fn update_sound(
        &mut self,
        sound: AlertSound,
        change: impl FnOnce(&mut SoundSetting),
        cx: &mut Context<Self>,
    ) {
        self.save_failed = update_settings(
            &self.settings,
            |settings| change(settings.notification_sounds.get_mut(sound)),
            cx,
        )
        .is_err();
        self.error = None;
        cx.notify();
    }

    fn choose_sound(&mut self, sound: AlertSound, cx: &mut Context<Self>) {
        let selection = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a WAV sound".into()),
        });
        cx.spawn(async move |this, cx| {
            let selection = selection.await;
            let _ = this.update(cx, |page, cx| match selection {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        if is_wav_file(&path) {
                            page.update_sound(
                                sound,
                                |setting| setting.custom_file = Some(path),
                                cx,
                            );
                        } else {
                            page.error = Some("Choose a readable .wav audio file.");
                            cx.notify();
                        }
                    }
                }
                Ok(Ok(None)) => {}
                _ => {
                    page.error = Some("Couldn’t open the sound picker.");
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn sound_group(
        &self,
        sound: AlertSound,
        label: &'static str,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let settings = self.settings.read(cx);
        let setting = settings.notification_sounds.get(sound);
        let filename = setting
            .custom_file
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned());

        div().id(label).child(setting_group(
            label,
            [
                setting_row(
                    "Play sound",
                    setting_switch("play-sound", setting.enabled).on_press(cx.listener(
                        move |page, _, _, cx| {
                            page.update_sound(sound, |setting| setting.enabled = !setting.enabled, cx);
                        },
                    )),
                ),
                setting_row(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .pr(px(8.0))
                        .truncate()
                        .text_color(rgb(MUTED_TEXT))
                        .child(filename.unwrap_or_else(|| "Built-in sound".into())),
                    div()
                        .flex_none()
                        .flex()
                        .gap(px(6.0))
                        .child(sound_button("Preview").on_press(cx.listener(move |page, _, _, cx| {
                            let settings = &page.settings.read(cx).notification_sounds;
                            page.error = (!preview_alert_sound(sound, settings))
                                .then_some("Couldn’t play this sound. Check the file or choose another WAV.");
                            cx.notify();
                        })))
                        .child(sound_button("Choose WAV…").on_press(cx.listener(move |page, _, _, cx| {
                            page.choose_sound(sound, cx);
                        })))
                        .when(setting.custom_file.is_some(), |row| {
                            row.child(sound_button("Use default").on_press(cx.listener(move |page, _, _, cx| {
                                page.update_sound(sound, |setting| setting.custom_file = None, cx);
                            })))
                        }),
                ),
            ]
            .into_iter()
            .chain((sound == AlertSound::Timer).then(|| {
                setting_row(
                    "Repeat until dismissed",
                    setting_switch("timer-repeat-sound", settings.timer_repeat_sound)
                        .on_press(cx.listener(|page, _, _, cx| {
                            page.save_failed = update_settings(
                                &page.settings,
                                |settings| settings.timer_repeat_sound = !settings.timer_repeat_sound,
                                cx,
                            ).is_err();
                            cx.notify();
                        })),
                )
            })),
        ))
    }
}

impl Render for NotificationsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        super::page_stack()
            .child(self.sound_group(AlertSound::Notification, "Windows notifications", cx))
            .child(self.sound_group(AlertSound::Prayer, "Prayer reminders", cx))
            .child(self.sound_group(AlertSound::Pomodoro, "Pomodoro", cx))
            .child(self.sound_group(AlertSound::Timer, "Timer", cx))
            .children(self.error.map(|message| {
                div()
                    .text_size(px(12.0))
                    .text_color(rgb(0xffa59c))
                    .child(message)
            }))
            .when(self.save_failed, |page| page.child(save_error()))
    }
}

fn sound_button(label: &'static str) -> Stateful<Div> {
    super::action(label, true)
}

fn is_wav_file(path: &Path) -> bool {
    let mut header = [0; 12];
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
        && File::open(path)
            .and_then(|mut file| file.read_exact(&mut header))
            .is_ok()
        && &header[..4] == b"RIFF"
        && &header[8..] == b"WAVE"
}
