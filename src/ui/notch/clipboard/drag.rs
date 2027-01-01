use super::super::crossed_drag_threshold;
use super::*;
use crate::windows::file_drag::{self, ClipboardOffer};

fn prepare(payload: &Payload, link: bool, as_file: bool) -> Result<ClipboardOffer, &'static str> {
    match payload {
        Payload::Text(text) if as_file => ClipboardOffer::text_file(text),
        Payload::Text(text) => ClipboardOffer::text(text, link),
        Payload::Files(paths) => {
            if paths.is_empty() || paths.iter().any(|p| !p.is_absolute() || !p.exists()) {
                return Err("One or more files are unavailable");
            }
            ClipboardOffer::files(paths)
        }
        Payload::Gif(data) => {
            let bytes = storage::gif_bytes(data).map_err(|_| "Couldn’t load GIF")?;
            ClipboardOffer::gif(&bytes)
        }
        Payload::CachedPng(file) => {
            let png = storage::read_image(file).map_err(|_| "Couldn’t load image")?;
            ClipboardOffer::image(&png)
        }
        Payload::Image(formats) => {
            let png = formats
                .iter()
                .find(|f| f.kind == ImageKind::Png)
                .ok_or("Couldn’t load image")?;
            ClipboardOffer::image(&png.bytes)
        }
    }
    .map_err(|_| "Couldn’t prepare the clipboard item")
}

impl Notch {
    pub(in crate::ui::notch) fn clipboard_release(
        &mut self,
        event: &MouseUpEvent,
        cx: &mut Context<Self>,
    ) {
        // If the mouse was released during a slow read, never start the old
        // drag on a subsequent press. OLE consumes its own mouse-up.
        if self.clipboard.preparing.take().is_some() {
            self.clipboard.dragging = None;
            cx.notify();
        }
        if let Some((start, id)) = self.clipboard.gesture.take() {
            self.clipboard.click = (!crossed_drag_threshold(start, event.position)).then_some(id);
            cx.notify();
        }
    }

    pub(in crate::ui::notch) fn clipboard_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some((start, id)) = self.clipboard.gesture else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.clipboard.gesture = None;
            cx.notify();
            return;
        }
        if !crossed_drag_threshold(start, event.position) {
            return;
        }
        self.clipboard.gesture = None;
        let Some(entry) = self.clipboard.history.entries.iter().find(|e| e.id == id) else {
            return;
        };
        let payload = entry.data.payload.clone();
        let link = entry.data.category == Category::Links;
        let as_file = event.modifiers.control;
        let label = match payload.as_ref() {
            Payload::Text(_) if as_file => format!("{}  ·  UTF-8 .txt", entry.data.category.kind()),
            Payload::Text(_) if entry.data.masked_code => entry.data.title.to_string(),
            Payload::Text(text) => format!(
                "{}  ·  {}",
                entry.data.category.kind(),
                text.trim_start().chars().take(64).collect::<String>()
            ),
            Payload::Files(paths) => file_title(paths),
            Payload::Gif(_) => entry.data.subtitle().to_string(),
            _ => entry
                .data
                .image_dimensions
                .map_or_else(|| "Image".into(), |(w, h)| format!("PNG  ·  {w} × {h}")),
        };
        let state = self.shelf.native.clone().unwrap_or_default();
        self.clipboard.dragging = Some(id);
        cx.notify();
        self.clipboard.preparing = Some(cx.spawn(async move |this, cx| {
            let transfer = cx
                .background_executor()
                .spawn(async move { prepare(&payload, link, as_file) })
                .await;
            if this
                .update(cx, |notch, _| {
                    if let Some(task) = notch.clipboard.preparing.take() {
                        task.detach();
                    }
                    notch.mode == Mode::Expanded(Some(Page::Clipboard))
                })
                .unwrap_or(false)
                && file_drag::left_button_pressed()
            {
                let result = match transfer {
                    Ok(offer) => offer
                        .drag(&label, &state, cx.background_executor())
                        .await
                        .map_err(|_| "Windows couldn’t start the transfer"),
                    Err(message) => Err(message),
                };
                let _ = this.update(cx, |notch, cx| match result {
                    Ok(Some(path)) => notch.retain_attachment(path, cx),
                    Err(message) => notch.clipboard_message(message, cx),
                    Ok(None) => {}
                });
            }
            let _ = this.update(cx, |notch, cx| {
                notch.clipboard.dragging = None;
                cx.notify();
            });
        }));
    }

    pub(in crate::ui::notch) fn retain_attachment(
        &mut self,
        path: tempfile::TempPath,
        cx: &mut Context<Self>,
    ) {
        // Some targets read the attachment asynchronously after Drop returns.
        // Keep only the file, never the decoded image or the OLE object.
        let name = path.to_path_buf();
        self.clipboard.attachments.push(path);
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_secs(300))
                .await;
            let _ = this.update(cx, |notch, _| {
                notch.clipboard.attachments.retain(|path| **path != name);
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Payload, crossed_drag_threshold, point, prepare, px};

    #[test]
    fn cached_gif_can_be_prepared_for_repeated_drags() {
        let bytes = b"GIF89a";
        let file = super::storage::cache_image(bytes).unwrap();
        let item = Payload::Gif(super::native::GifData::Cached(file));
        for _ in 0..2 {
            assert!(prepare(&item, false, false).is_ok());
        }
    }

    #[test]
    fn unavailable_file_cancels_entire_group() {
        let dir = tempfile::tempdir().unwrap();
        let files = Payload::Files(vec![dir.path().to_owned(), dir.path().join("missing")]);
        assert!(prepare(&files, false, false).is_err());
    }

    #[test]
    fn small_motion_is_a_click_and_fast_exits_are_drags() {
        let start = point(px(20.), px(20.));
        assert!(!crossed_drag_threshold(start, point(px(24.), px(16.))));
        assert!(crossed_drag_threshold(start, point(px(15.), px(20.))));
        assert!(crossed_drag_threshold(start, point(px(20.), px(500.))));
    }
}
