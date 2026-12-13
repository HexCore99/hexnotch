use std::{
    cell::{Cell, OnceCell},
    rc::Rc,
    time::{Duration, Instant},
};

use gpui::{prelude::*, *};

const RELEASE_TIME: Duration = Duration::from_millis(135);

pub(super) trait PressFeedback {
    fn on_press(self, action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self;
}

impl PressFeedback for Stateful<Div> {
    fn on_press(self, action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        let click_state = Rc::new(OnceCell::new());
        let paint_state = click_state.clone();
        let highlight = canvas(
            move |_, window, cx| {
                let state = window.use_state(cx, |_, _| Cell::<Option<Instant>>::new(None));
                let _ = paint_state.set(state.clone());
                state
            },
            |bounds, state, window, cx| {
                if let Some(start) = state.read(cx).get()
                    && !cx.reduce_motion()
                {
                    let progress = start.elapsed().as_secs_f32() / RELEASE_TIME.as_secs_f32();
                    if progress < 1.0 {
                        let alpha = (56.0 * (1.0 - progress).powi(2)).round() as u32;
                        window.paint_quad(
                            fill(bounds, rgba(0x90909000 | alpha)).corner_radii(px(5.0)),
                        );
                        window.request_animation_frame();
                    }
                }
            },
        )
        .absolute()
        .inset_0();
        self.active(|style| style.opacity(0.68))
            .child(highlight)
            .on_click(move |event, window, cx| {
                if !cx.reduce_motion()
                    && let Some(state) = click_state.get()
                {
                    state.read(cx).set(Some(Instant::now()));
                    window.refresh();
                }
                action(event, window, cx);
            })
    }
}
