use super::super::Page;
use super::{Notch, NotePanel, action, quiet_button};
use crate::ui::{button::PressFeedback, palette::Palette, settings::tip};
use gpui::{prelude::*, *};

const HEADER_HEIGHT: f32 = 46.;
const INSET: f32 = 12.;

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
        self.notes.panel = NotePanel::Editor;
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
                        appears_transparent: true,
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
                                        n.notes.panel = NotePanel::Editor;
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
            .child(theme.icon("open-external.svg", 22.))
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

// GPUI maps these hitboxes to native Windows caption commands, including
// maximize/restore. An additional click handler would run the command twice.
fn caption_button(
    theme: Palette,
    area: WindowControlArea,
    label: &'static str,
    glyph: &'static str,
) -> Stateful<Div> {
    let close = area == WindowControlArea::Close;
    div()
        .id(label)
        .window_control_area(area)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(38.))
        .h(px(28.))
        .rounded(px(7.))
        .font_family("Segoe MDL2 Assets")
        .text_size(px(11.))
        .text_color(rgb(if close {
            crate::icons::red(theme.light())
        } else {
            theme.ink()
        }))
        .hover(move |d| {
            if close {
                d.bg(rgb(0xc42b34)).text_color(rgb(0xffffff))
            } else {
                d.bg(rgb(theme.hover))
            }
        })
        .active(|d| d.opacity(0.65))
        .tooltip(tip(label))
        .child(glyph)
}

impl EditorWindow {
    fn header(&self, theme: Palette, maximized: bool, cx: &Context<Self>) -> Div {
        let pinned = self.pinned;
        let (zoom_label, zoom_glyph) = if maximized {
            ("Restore", "\u{e923}")
        } else {
            ("Maximize", "\u{e922}")
        };
        div()
            .flex()
            .flex_none()
            .h(px(HEADER_HEIGHT))
            .pr(px(6.))
            .items_center()
            .child(
                div()
                    .window_control_area(WindowControlArea::Drag)
                    .h_full()
                    .flex_1()
                    .flex()
                    .items_center()
                    .pl(px(INSET))
                    .gap(px(8.))
                    .child(theme.icon("notes.svg", 18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Notes"),
            )
            .when(self.pin_failed, |d| {
                d.child(
                    div()
                        .mr(px(4.))
                        .text_color(rgb(theme.warning()))
                        .child("Pin failed"),
                )
            })
            .child(
                quiet_button(theme, "pin-notes")
                    .px(px(8.))
                    .gap(px(5.))
                    .text_size(px(12.))
                    .when(pinned, |d| d.bg(rgb(theme.selected)))
                    .tooltip(tip(if pinned {
                        "Stop keeping Notes on top"
                    } else {
                        "Keep Notes above other apps"
                    }))
                    .child(theme.icon("menu-pin.svg", 15.))
                    .child(if pinned { "Unpin" } else { "Pin" })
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
                quiet_button(theme, "dock-notes")
                    .px(px(8.))
                    .gap(px(5.))
                    .text_size(px(12.))
                    .child(theme.icon("chevrons-up.svg", 15.))
                    .child("Dock in notch")
                    .on_press(cx.listener(|view, _, window, cx| {
                        let _ = view.owner.update(cx, |n, cx| {
                            if n.appearance.read(cx).page_visible(Page::Notes) {
                                n.select_notch_page(Page::Notes, cx);
                            }
                        });
                        window.remove_window();
                    })),
            )
            .child(div().mx(px(6.)).w(px(1.)).h(px(16.)).bg(rgb(theme.border)))
            .child(caption_button(
                theme,
                WindowControlArea::Min,
                "Minimize",
                "\u{e921}",
            ))
            .child(caption_button(
                theme,
                WindowControlArea::Max,
                zoom_label,
                zoom_glyph,
            ))
            .child(caption_button(
                theme,
                WindowControlArea::Close,
                "Close",
                "\u{e8bb}",
            ))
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
                f32::from(size.width) - 2. * INSET,
                f32::from(size.height) - HEADER_HEIGHT - INSET,
                true,
                window,
                cx,
            )
        });
        div()
            .size_full()
            .overflow_hidden()
            .bg(rgb(theme.color()))
            .text_color(rgb(theme.ink()))
            .text_size(px(13.))
            .flex()
            .flex_col()
            .child(self.header(theme, window.is_maximized(), cx))
            .child(div().px(px(INSET)).child(editor))
    }
}
