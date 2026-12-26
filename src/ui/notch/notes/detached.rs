use super::super::Page;
use super::{Notch, action};
use crate::ui::button::PressFeedback;
use gpui::{prelude::*, *};

// A second host for the same editor entities, not a copy of the note book.
pub(super) struct EditorWindow {
    owner: WeakEntity<Notch>,
    pinned: bool,
    pin_failed: bool,
}

impl Notch {
    pub(super) fn detach_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notes.detached.is_some() {
            return;
        }
        let owner = cx.weak_entity();
        window.blur(cx);
        self.notes.confirm = false;
        self.notes.choosing_format = false;
        // Native creation may render immediately, so release the notch borrow first.
        App::defer(cx, move |cx| {
            let Some(notch) = owner.upgrade() else {
                return;
            };
            if notch.read(cx).notes.detached.is_some() {
                return;
            }
            let mut dimensions = size(px(760.), px(520.));
            let minimum = size(px(492.), px(340.));
            if let Some(display) = cx.primary_display() {
                let available = display.bounds().size;
                dimensions.width = dimensions
                    .width
                    .min(available.width - px(48.))
                    .max(minimum.width);
                dimensions.height = dimensions
                    .height
                    .min(available.height - px(80.))
                    .max(minimum.height);
            }
            let result = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::centered(None, dimensions, cx)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("HexNotch Notes".into()),
                        ..Default::default()
                    }),
                    is_resizable: true,
                    is_movable: true,
                    window_min_size: Some(minimum),
                    ..Default::default()
                },
                |window, cx| {
                    let id = window.window_handle().window_id();
                    if notch.read(cx).notes.preview.is_none() {
                        notch
                            .read(cx)
                            .notes
                            .body
                            .clone()
                            .update(cx, |field, cx| field.focus_field(window, cx));
                    }
                    cx.new(|cx| {
                        cx.observe(&notch, |_, _, cx| cx.notify()).detach();
                        cx.on_release(move |view: &mut EditorWindow, cx| {
                            let owner = view.owner.clone();
                            cx.defer(move |cx| {
                                let _ = owner.update(cx, |n, cx| {
                                    if n.notes.detached.is_some_and(|w| w.window_id() == id) {
                                        n.notes.detached = None;
                                        n.notes.confirm = false;
                                        n.notes.choosing_format = false;
                                        cx.notify();
                                    }
                                });
                            });
                        })
                        .detach();
                        EditorWindow {
                            owner,
                            pinned: false,
                            pin_failed: false,
                        }
                    })
                },
            );
            notch.update(cx, |n, cx| {
                match result {
                    Ok(handle) => n.notes.detached = Some(handle),
                    Err(error) => {
                        crate::diagnostic_error!("Could not detach notes: {error}");
                        n.notes.export_status =
                            Some((false, "Could not open the notes window.".into()));
                    }
                }
                cx.notify();
            });
        });
    }
    pub(super) fn detached_placeholder(
        &self,
        handle: WindowHandle<EditorWindow>,
        width: f32,
        height: f32,
        cx: &Context<Self>,
    ) -> Div {
        let theme = self.palette;
        div()
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .text_color(rgb(theme.ink()))
            .text_size(px(13.))
            .child(
                svg()
                    .path("open-external.svg")
                    .size(px(22.))
                    .text_color(rgb(theme.accent())),
            )
            .child("Notes is open in a separate window")
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        action(theme, "Show window")
                            .bg(rgb(theme.selected))
                            .on_press(cx.listener(move |_, _, _, cx| {
                                App::defer(cx, move |cx| {
                                    let _ = handle.update(cx, |_, w, _| w.activate_window());
                                });
                            })),
                    )
                    .child(
                        action(theme, "Dock here").on_press(cx.listener(move |_, _, _, cx| {
                            App::defer(cx, move |cx| {
                                let _ = handle.update(cx, |_, w, _| w.remove_window());
                            });
                        })),
                    ),
            )
    }
}

impl Render for EditorWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            window.remove_window();
            return div();
        };
        let theme = owner.read(cx).palette;
        let size = window.viewport_size();
        let editor = owner.update(cx, |n, cx| {
            n.editor_panel(
                f32::from(size.width) - 24.,
                f32::from(size.height) - 58.,
                true,
                window,
                cx,
            )
        });
        let pinned = self.pinned;
        let header = div()
            .flex()
            .flex_none()
            .h(px(34.))
            .items_center()
            .gap(px(8.))
            .child(
                svg()
                    .path("notes.svg")
                    .size(px(18.))
                    .text_color(rgb(theme.accent())),
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Notes"),
            )
            .when(self.pin_failed, |d| {
                d.child(div().text_color(rgb(theme.warning())).child("Pin failed"))
            })
            .child(
                action(theme, if pinned { "Unpin" } else { "Pin" })
                    .gap(px(6.))
                    .when(pinned, |d| d.bg(rgb(theme.selected)))
                    .tooltip(crate::ui::settings::tip(if pinned {
                        "Stop keeping Notes on top"
                    } else {
                        "Keep Notes above other apps"
                    }))
                    .child(
                        svg()
                            .path("menu-pin.svg")
                            .size(px(15.))
                            .text_color(rgb(if pinned { theme.accent() } else { theme.ink() })),
                    )
                    .on_press(cx.listener(|view, _, window, cx| {
                        match crate::windows::window::pin_notes_window(window, !view.pinned) {
                            Ok(()) => {
                                view.pinned = !view.pinned;
                                view.pin_failed = false;
                            }
                            Err(error) => {
                                crate::diagnostic_error!("Could not pin Notes: {error}");
                                view.pin_failed = true;
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(
                action(theme, "Dock in notch").on_press(cx.listener(|view, _, window, cx| {
                    let _ = view.owner.update(cx, |n, cx| {
                        if n.appearance.read(cx).page_visible(Page::Notes) {
                            n.select_notch_page(Page::Notes, cx);
                        }
                    });
                    window.remove_window();
                })),
            );
        div()
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme.color()))
            .text_color(rgb(theme.ink()))
            .text_size(px(13.))
            .p(px(12.))
            .flex()
            .flex_col()
            .child(header)
            .child(editor)
    }
}
