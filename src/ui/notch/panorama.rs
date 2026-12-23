use super::*;
const FADE: Duration = Duration::from_millis(240);

#[derive(Default)]
pub(super) struct Panorama {
    current: Option<Arc<RenderImage>>,
    previous: Option<Arc<RenderImage>>,
    started: Option<Instant>,
}

impl Panorama {
    pub(super) fn replace(
        &mut self,
        image: Option<Arc<RenderImage>>,
        visible: bool,
        cx: &mut Context<Notch>,
    ) {
        if let Some(old) = self.previous.take() {
            cx.drop_image(old, None);
        }
        self.previous = std::mem::replace(&mut self.current, image);
        self.started =
            (visible && !cx.reduce_motion() && (self.current.is_some() || self.previous.is_some()))
                .then(Instant::now);
        if self.started.is_none()
            && let Some(old) = self.previous.take()
        {
            cx.drop_image(old, None);
        }
    }

    pub(super) fn render(
        &mut self,
        opacity: f32,
        radius: Pixels,
        floating: bool,
        light: bool,
        window: &mut Window,
        cx: &mut Context<Notch>,
    ) -> Option<Div> {
        let mut progress = 1.;
        if let Some(start) = self.started {
            let elapsed = start.elapsed();
            if opacity > 0. && elapsed < FADE && !cx.reduce_motion() {
                progress =
                    crate::ui::animation::smoothstep(elapsed.as_secs_f32() / FADE.as_secs_f32());
                window.request_animation_frame();
            } else {
                self.started = None;
                if let Some(old) = self.previous.take() {
                    cx.drop_image(old, None);
                }
            }
        }
        if opacity <= 0. || (self.current.is_none() && self.previous.is_none()) {
            return None;
        }
        let backdrop = if light { 0xfffaf6 } else { 0x0b0b11 };
        let strength = if self.current.is_none() {
            1. - progress
        } else if self.previous.is_none() {
            progress
        } else {
            1.
        };
        let layer = |image: Arc<RenderImage>, alpha: f32| {
            img(image)
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded_b(radius)
                .when(floating, |d| d.rounded_t(radius))
                .opacity(alpha)
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .rounded_b(radius)
                .when(floating, |d| d.rounded_t(radius))
                .bg(rgb(backdrop))
                .opacity(opacity * strength)
                .when_some(self.previous.clone(), |d, old| {
                    d.child(layer(
                        old,
                        if self.current.is_none() {
                            1.
                        } else {
                            1. - progress
                        },
                    ))
                })
                .when_some(self.current.clone(), |d, new| {
                    d.child(layer(
                        new,
                        if self.previous.is_none() {
                            1.
                        } else {
                            progress
                        },
                    ))
                }),
        )
    }
}
