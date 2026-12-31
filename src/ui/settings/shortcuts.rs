use super::motion::PressFeedback;
use super::{
    AppearanceSettings, CONTROL_BACKGROUND, CONTROL_HOVER, MUTED_TEXT, Page, SettingsView,
    setting_group, setting_row, update_settings,
};
use crate::windows::hotkeys::{ACTIONS, Action as Command, Chord, Hotkeys};
use gpui::{prelude::*, *};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Target {
    Global(Command),
    Snip(usize),
}

pub(super) struct Shortcuts {
    settings: Entity<AppearanceSettings>,
    manager: Rc<Hotkeys>,
    pub(super) focus: FocusHandle,
    pub recording: Option<Target>,
    error: Option<&'static str>,
}

impl Shortcuts {
    pub fn new(
        settings: Entity<AppearanceSettings>,
        manager: Rc<Hotkeys>,
        cx: &mut Context<SettingsView>,
    ) -> Self {
        Self {
            settings,
            manager,
            focus: cx.focus_handle(),
            recording: None,
            error: None,
        }
    }

    pub(super) fn sync_visibility(&mut self, games: bool) {
        if !games
            && matches!(self.recording, Some(Target::Global(command)) if game_rule_shortcut(command))
        {
            self.recording = None;
            self.error = None;
        }
    }
}

fn game_rule_shortcut(action: Command) -> bool {
    matches!(action, Command::MeterInclude | Command::MeterExclude)
}

fn title(action: Command) -> &'static str {
    match action {
        Command::Expand => "Expand notch",
        Command::Shrink => "Shrink notch",
        Command::Next => "Next page",
        Command::Previous => "Previous page",
        Command::Search => "Open file search",
        Command::Snip => "Capture screen region",
        Command::SnipFullscreen => "Capture full screen",
        Command::Gifs => "Open GIFs",
        Command::Clipboard => "Open Clipboard",
        Command::Calendar => "Open Calendar",
        Command::Music => "Open Music",
        Command::Meter => "Toggle FPS meter",
        Command::MeterInclude => "Mark current app as a game",
        Command::MeterExclude => "Never show for current app",
        Command::Minimal => "Toggle minimal mode",
    }
}

fn snip_binding_in_use(chord: Chord) -> bool {
    crate::windows::snip::Preferences::load()
        .keys
        .contains(&chord.packed())
}

impl SettingsView {
    fn set_binding(&mut self, action: Command, chord: Option<Chord>, cx: &mut Context<Self>) {
        if let Some(key) = chord
            && snip_binding_in_use(key)
        {
            self.shortcuts.recording = None;
            self.shortcuts.error =
                Some("Used by a snipping action. Change it in Snipping → Shortcuts first.");
            cx.notify();
            return;
        }
        let s = &mut self.shortcuts;
        s.recording = None;
        let old = s.settings.read(cx).shortcuts;
        let i = action as usize;
        s.error = if chord.is_some() && old.iter().enumerate().any(|(j, c)| j != i && *c == chord) {
            Some("Already assigned to another action.")
        } else if !s.manager.change(action, chord) && s.manager.active(action).is_some() {
            Some("That shortcut is in use. Your previous shortcut is still active.")
        } else if update_settings(&s.settings, |v| v.shortcuts[i] = chord, cx).is_err() {
            Some("Couldn’t save shortcuts. Changes apply until exit.")
        } else {
            None
        };
        cx.notify();
    }

    pub(in crate::ui) fn capture_registered(
        &mut self,
        action: Command,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if matches!(self.page, Page::Shortcuts | Page::Meter | Page::Snip)
            && self.shortcuts.focus.is_focused(window)
            && window.is_window_active()
            && let Some(target) = self.shortcuts.recording
        {
            match target {
                Target::Global(command) => {
                    self.set_binding(command, self.shortcuts.manager.active(action), cx)
                }
                Target::Snip(index) => self.edit_snip_key(index, None, cx),
            }
            return true;
        }
        false
    }

    fn capture_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(action) = self.shortcuts.recording else {
            return;
        };
        cx.stop_propagation();
        if let Target::Snip(index) = action {
            if !event.is_held {
                let key = Chord::capture_code(&event.keystroke);
                self.edit_snip_key(index, key, cx);
            }
            return;
        }
        let Target::Global(action) = action else {
            return;
        };
        if event.keystroke.key == "escape" {
            self.shortcuts.recording = None;
            self.shortcuts.error = None;
        } else if let Some(chord) = Chord::parse(&event.keystroke) {
            self.set_binding(action, Some(chord), cx);
        } else {
            self.shortcuts.error =
                Some("Use Ctrl, Alt or Win with a letter, number, arrow, Space or Enter.");
        }
        cx.notify();
    }

    pub(super) fn global_bindings(&self, cx: &App) -> crate::windows::hotkeys::Bindings {
        self.shortcuts.settings.read(cx).shortcuts
    }

    pub(super) fn shortcuts_panel(&self, cx: &Context<Self>) -> Stateful<Div> {
        let s = &self.shortcuts;
        let settings = s.settings.read(cx);
        let bindings = settings.shortcuts;
        let games = settings.meter.games;
        let meter_page = self.page == Page::Meter;
        let visible = ACTIONS.into_iter().filter(|&action| {
            if self.page == Page::Snip {
                matches!(action, Command::Snip | Command::SnipFullscreen)
            } else if game_rule_shortcut(action) {
                games
            } else {
                !meter_page || action == Command::Meter
            }
        });
        let pending = visible.clone().any(|action| {
            bindings[action as usize].is_some() && s.manager.active(action).is_none()
        });
        let rows = visible.map(|action| {
            let binding = bindings[action as usize];
            let recording = s.recording == Some(Target::Global(action));
            let conflict = binding != s.manager.active(action);
            let label = if recording {
                "Press keys…".to_owned()
            } else {
                binding
                    .and_then(Chord::label)
                    .unwrap_or_else(|| "Set shortcut".to_owned())
            };
            setting_row(
                title(action),
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .when(conflict, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .text_color(rgb(0xffafa6))
                                .child("Waiting"),
                        )
                    })
                    .child(
                        div()
                            .id(("bind", action as usize))
                            .cursor_pointer()
                            .rounded_md()
                            .px(px(10.))
                            .py(px(5.))
                            .text_size(px(12.))
                            .bg(rgb(if recording {
                                0x505691
                            } else {
                                CONTROL_BACKGROUND
                            }))
                            .hover(|d| d.bg(rgb(CONTROL_HOVER)))
                            .child(label)
                            .on_press(cx.listener(move |v, _, window, cx| {
                                v.shortcuts.focus.focus(window, cx);
                                v.shortcuts.recording = Some(Target::Global(action));
                                v.shortcuts.error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id(("clear-binding", action as usize))
                            .size(px(23.))
                            .text_center()
                            .rounded_md()
                            .text_size(px(16.))
                            .when(binding.is_some(), |d| {
                                d.tooltip(super::tip("Clear this shortcut."))
                                    .text_color(rgb(crate::icons::red(false)))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(rgb(CONTROL_HOVER)))
                                    .child("×")
                            })
                            .on_press_if(
                                binding.is_some(),
                                cx.listener(move |v, _, _, cx| v.set_binding(action, None, cx)),
                            ),
                    ),
            )
        });
        div().id("shortcuts").track_focus(&s.focus).on_key_down(cx.listener(Self::capture_key))
            .flex().flex_col().gap(px(16.))
            .child(setting_group(if meter_page { "Shortcuts" } else { "System-wide shortcuts" }, rows))
            .when(pending, |d| d.child(div().text_color(rgb(MUTED_TEXT)).text_size(px(12.)).child("Windows couldn’t assign a shortcut. Release it in the other app and HexNotch will retry automatically.")))
            .when_some(s.error,|d,msg|d.child(div().text_color(rgb(0xffafa6)).text_size(px(12.)).child(msg)))
    }
}
