use gpui::{Bounds, Pixels, Point, point, px, size};

pub const HEADER_HEIGHT: f32 = 35.;
pub const FOOTER_HEIGHT: f32 = 30.;
pub const CHROME_HEIGHT: f32 = HEADER_HEIGHT + FOOTER_HEIGHT;
pub const STANDARD_HEIGHT: u32 = 264;
pub const MAX_OPEN_WIDTH: u32 = 840;
pub const MAX_OPEN_HEIGHT: u32 = 420;
pub const PANEL_HEIGHT: f32 = 146.0;
pub const EXPANDED_SIZE: (f32, f32) = (480.0, CHROME_HEIGHT + PANEL_HEIGHT);
pub const COLLAPSED_SIZE: (f32, f32) = (64.0, 8.0);

/// The resting body and its attached shoulders, capped to the current animation size.
/// The native window region excludes the transparent parts of the shoulder corners.
pub fn resting_hover_bounds(
    surface_width: Pixels,
    resting: (f32, f32),
    current: (f32, f32),
    floating: bool,
) -> Bounds<Pixels> {
    let width = resting.0.min(current.0);
    let height = resting.1.min(current.1);
    let shoulder = if floating { 0.0 } else { 12_f32.min(height) };
    let inset = (surface_width - px(width)) / 2.0;
    Bounds::new(
        point(inset - px(shoulder), px(0.0)),
        size(px(width + 2.0 * shoulder), px(height)),
    )
}

pub fn max_top_gap(screen_height: Pixels) -> u32 {
    // Leave room for the size animation to overshoot the expanded height.
    let clearance = EXPANDED_SIZE.1 + 10.0;
    (f32::from(screen_height) - clearance).max(0.0) as u32
}

pub fn notch_origin(screen: Bounds<Pixels>, width: Pixels, top_gap: u32) -> Point<Pixels> {
    notch_origin_for_height(screen, width, px(EXPANDED_SIZE.1), top_gap)
}

pub fn notch_origin_for_height(
    screen: Bounds<Pixels>,
    width: Pixels,
    height: Pixels,
    top_gap: u32,
) -> Point<Pixels> {
    let available = f32::from(screen.size.height - height).max(0.0) as u32;
    let gap = top_gap.min(max_top_gap(screen.size.height)).min(available);
    point(
        screen.origin.x + (screen.size.width - width) / 2.0,
        screen.origin.y + px(gap as f32),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    #[test]
    fn resting_hover_includes_both_shoulders_at_every_layout_size() {
        for resting in [COLLAPSED_SIZE, (150.0, 30.0), (160.0, 30.0), (320.0, 54.0)] {
            for surface in [892.0, 1920.0] {
                for current in [resting, (480.0, 211.0), (840.0, 420.0)] {
                    let bounds = resting_hover_bounds(px(surface), resting, current, false);
                    let left = (surface - resting.0) / 2.0;
                    let right = left + resting.0;
                    // These shoulder positions were excluded by the body-only check.
                    assert!(bounds.contains(&point(px(left - 2.0), px(1.0))));
                    assert!(bounds.contains(&point(px(right + 2.0), px(1.0))));
                    assert!(!bounds.contains(&point(px(left - 13.0), px(1.0))));
                    assert!(!bounds.contains(&point(px(surface / 2.0), px(resting.1 + 1.0))));
                }
            }
        }
    }

    #[test]
    fn floating_and_unfinished_expansion_keep_their_hover_limits() {
        let bounds = resting_hover_bounds(px(892.0), (320.0, 54.0), COLLAPSED_SIZE, true);
        assert_eq!(bounds.size, size(px(64.0), px(8.0)));
        assert!(!bounds.contains(&point(px(413.0), px(1.0))));
        assert!(bounds.contains(&point(px(446.0), px(1.0))));
        let attached = resting_hover_bounds(px(892.0), (320.0, 54.0), COLLAPSED_SIZE, false);
        assert_eq!(attached.size, size(px(80.0), px(8.0)));
    }

    #[test]
    fn notch_keeps_its_center_and_top_gap_as_it_expands() {
        let screen = Bounds::new(point(px(100.0), px(50.0)), size(px(700.0), px(350.0)));
        assert_eq!(
            notch_origin(screen, px(150.0), 50),
            point(px(375.0), px(100.0))
        );
        assert_eq!(
            notch_origin(screen, px(EXPANDED_SIZE.0), 50),
            point(px(210.0), px(100.0))
        );
    }

    #[test]
    fn top_gap_fits_the_expanded_notch_and_allows_zero() {
        let screen = Bounds::new(point(px(0.0), px(0.0)), size(px(700.0), px(350.0)));
        assert_eq!(max_top_gap(screen.size.height), 129);
        assert_eq!(max_top_gap(px(150.0)), 0);
        assert_eq!(notch_origin(screen, px(150.0), u32::MAX).y, px(129.0));
        assert_eq!(notch_origin(screen, px(150.0), 0).y, px(0.0));
    }

    #[test]
    fn tall_notification_panel_shifts_up_only_when_needed() {
        let screen = Bounds::new(point(px(0.0), px(30.0)), size(px(700.0), px(600.0)));
        let panel = notch_origin_for_height(screen, px(340.0), px(330.0), 400);
        assert_eq!(panel, point(px(180.0), px(300.0)));
        assert_eq!(notch_origin(screen, px(150.0), 400).y, px(409.0));
    }
}
