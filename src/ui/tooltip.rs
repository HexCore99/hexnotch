use gpui::{prelude::*, *};

// The notch's native window includes transparent margins. GPUI's normal
// tooltip fitting uses that whole window, so constrain to its visible surface.
pub(super) fn bounded(child: Div, window: &Window, cx: &App) -> AnyElement {
    let Some(notch) = window.root::<super::notch::Notch>().flatten() else {
        return child.into_any_element();
    };
    let limit = notch
        .read(cx)
        .visible_bounds(window.viewport_size())
        .inset(px(8.));
    Bounded {
        child: child
            .max_w(limit.size.width.min(px(260.)))
            .max_h(limit.size.height)
            .overflow_hidden()
            .into_any_element(),
        limit,
    }
    .into_any_element()
}

fn fit(bounds: Bounds<Pixels>, limit: Bounds<Pixels>) -> Point<Pixels> {
    point(
        bounds.left().clamp(
            limit.left(),
            (limit.right() - bounds.size.width).max(limit.left()),
        ),
        bounds.top().clamp(
            limit.top(),
            (limit.bottom() - bounds.size.height).max(limit.top()),
        ),
    )
}

struct Bounded {
    child: AnyElement,
    limit: Bounds<Pixels>,
}

impl Element for Bounded {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let offset = fit(bounds, self.limit) - bounds.origin;
        window.with_element_offset(offset, |window| self.child.prepaint(window, cx));
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::fit;
    use gpui::{Bounds, point, px, size};
    #[test]
    fn fits_tips_to_the_visible_notch_including_offset_and_vertical_surfaces() {
        for limit in [
            Bounds::new(point(px(600.), px(8.)), size(px(500.), px(380.))),
            Bounds::new(point(px(8.), px(300.)), size(px(350.), px(600.))),
        ] {
            for origin in [
                point(px(0.), px(0.)),
                point(px(1100.), px(1000.)),
                limit.center(),
            ] {
                let bounds = Bounds::new(origin, size(px(160.), px(45.)));
                let fitted = Bounds::new(fit(bounds, limit), bounds.size);
                assert!(fitted.left() >= limit.left() && fitted.right() <= limit.right());
                assert!(fitted.top() >= limit.top() && fitted.bottom() <= limit.bottom());
            }
        }
    }
}
