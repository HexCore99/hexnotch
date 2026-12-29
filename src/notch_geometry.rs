use gpui::{Bounds, Pixels, Point, point, px, size};

/// The shell uses coordinates along the edge and inward from it.
/// The contents always use upright screen axes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Edge {
    Bottom,
    Left,
    Right,
    #[default]
    #[serde(other)]
    Top,
}

impl Edge {
    pub fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }

    pub fn axes<T>(self, pair: (T, T)) -> (T, T) {
        if self.vertical() {
            (pair.1, pair.0)
        } else {
            pair
        }
    }

    pub fn dimensions(self, s: gpui::Size<Pixels>) -> gpui::Size<Pixels> {
        let (w, h) = self.axes((s.width, s.height));
        size(w, h)
    }

    /// Keep positions increasing left to right or top to bottom, even on
    /// negative-origin displays.
    pub fn screen(self, area: Bounds<Pixels>) -> Bounds<Pixels> {
        let (x, y) = self.axes((area.origin.x, area.origin.y));
        Bounds::new(point(x, y), self.dimensions(area.size))
    }

    pub fn surface_point(self, surface: gpui::Size<Pixels>, local: Point<Pixels>) -> Point<Pixels> {
        match self {
            Self::Top => local,
            Self::Bottom => point(local.x, surface.height - local.y),
            Self::Left => point(local.y, local.x),
            Self::Right => point(surface.width - local.y, local.x),
        }
    }

    pub fn on_surface(self, surface: gpui::Size<Pixels>, local: Bounds<Pixels>) -> Bounds<Pixels> {
        let mut origin = local.origin;
        if matches!(self, Self::Bottom | Self::Right) {
            origin.y += local.size.height;
        }
        Bounds::new(
            self.surface_point(surface, origin),
            self.dimensions(local.size),
        )
    }

    pub fn origin(
        self,
        area: Bounds<Pixels>,
        surface: gpui::Size<Pixels>,
        depth: Pixels,
        gap: u32,
        center: Pixels,
    ) -> Point<Pixels> {
        let screen = self.screen(area);
        let axes = self.dimensions(surface);
        let local = notch_origin_for_height(screen, axes.width, depth, gap, center);
        let inward = if matches!(self, Self::Bottom | Self::Right) {
            screen.origin.y + screen.size.height - axes.height - (local.y - screen.origin.y)
        } else {
            local.y
        };
        let (x, y) = self.axes((local.x, inward));
        point(x, y)
    }
}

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
    shift: f32,
) -> Bounds<Pixels> {
    let width = resting.0.min(current.0);
    let height = resting.1.min(current.1);
    let shoulder = if floating { 0.0 } else { 12_f32.min(height) };
    let inset = anchored_left(surface_width, px(width), shift);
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

/// Placement along the selected edge, with an optional drag guide in client coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub edge: Edge,
    pub gap: u32,
    pub center: Pixels,
    pub guide: Option<Bounds<Pixels>>,
}

/// The notch and the window that holds it, in edge-aligned screen coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub screen: Bounds<Pixels>,
    /// The window is centered here where it can be: on the notch, or on the
    /// screen while Search is open.
    pub window_center: Pixels,
    pub notch_center: Pixels,
}

impl Placement {
    pub fn surface_left(&self, surface_width: Pixels) -> Pixels {
        surface_left(self.screen, surface_width, self.window_center)
    }

    /// How far the notch's center sits from the center of its surface.
    pub fn shift(&self, surface_width: Pixels) -> f32 {
        f32::from(self.notch_center - self.surface_left(surface_width) - surface_width / 2.0)
    }
}

/// The resting notch's horizontal center on `screen`. `position` runs from 0 (the
/// resting notch touches the left edge) to 1 (it touches the right edge).
pub fn notch_center(screen: Bounds<Pixels>, resting_width: f32, position: f32) -> Pixels {
    let width = f32::from(screen.size.width);
    let resting = resting_width.clamp(0.0, width);
    screen.origin.x + px(resting / 2.0 + (width - resting) * position.clamp(0.0, 1.0))
}

/// The inverse of [`notch_center`], clamped to the screen.
pub fn notch_position(screen: Bounds<Pixels>, resting_width: f32, center: Pixels) -> f32 {
    let width = f32::from(screen.size.width);
    let resting = resting_width.clamp(0.0, width);
    let travel = width - resting;
    if travel <= 0.0 {
        return 0.5;
    }
    (f32::from(center - screen.origin.x - px(resting / 2.0)) / travel).clamp(0.0, 1.0)
}

/// The surface stays on screen, centered on the notch wherever it can be.
pub fn surface_left(screen: Bounds<Pixels>, surface_width: Pixels, center: Pixels) -> Pixels {
    let right = screen.origin.x + (screen.size.width - surface_width).max(px(0.0));
    (center - surface_width / 2.0)
        .min(right)
        .max(screen.origin.x)
}

/// The left edge of a body `width` wide inside the surface, centered on the
/// anchor where possible. Wide panels move inward instead of leaving the surface.
pub fn anchored_left(surface_width: Pixels, width: Pixels, shift: f32) -> Pixels {
    ((surface_width - width) / 2.0 + px(shift)).clamp(px(0.0), (surface_width - width).max(px(0.0)))
}

#[cfg(test)]
pub fn notch_origin(
    screen: Bounds<Pixels>,
    width: Pixels,
    top_gap: u32,
    center: Pixels,
) -> Point<Pixels> {
    notch_origin_for_height(screen, width, px(EXPANDED_SIZE.1), top_gap, center)
}

pub fn notch_origin_for_height(
    screen: Bounds<Pixels>,
    width: Pixels,
    height: Pixels,
    top_gap: u32,
    center: Pixels,
) -> Point<Pixels> {
    let available = f32::from(screen.size.height - height).max(0.0) as u32;
    let gap = top_gap.min(max_top_gap(screen.size.height)).min(available);
    point(
        surface_left(screen, width, center),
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
                    let bounds = resting_hover_bounds(px(surface), resting, current, false, 0.0);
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
        let bounds = resting_hover_bounds(px(892.0), (320.0, 54.0), COLLAPSED_SIZE, true, 0.0);
        assert_eq!(bounds.size, size(px(64.0), px(8.0)));
        assert!(!bounds.contains(&point(px(413.0), px(1.0))));
        assert!(bounds.contains(&point(px(446.0), px(1.0))));
        let attached = resting_hover_bounds(px(892.0), (320.0, 54.0), COLLAPSED_SIZE, false, 0.0);
        assert_eq!(attached.size, size(px(80.0), px(8.0)));
        let moved = resting_hover_bounds(px(892.0), (160.0, 30.0), (160.0, 30.0), false, -200.0);
        assert_eq!(moved.origin.x, px(154.0));
    }

    #[test]
    fn every_edge_keeps_its_gap_during_expansion_and_clears_the_taskbar() {
        let area = Bounds::new(point(px(-1920.), px(-200.)), size(px(1920.), px(1032.)));
        let surface = size(px(952.), px(510.));
        for edge in [Edge::Top, Edge::Bottom, Edge::Left, Edge::Right] {
            let screen = edge.screen(area);
            let span = edge.dimensions(surface).width;
            for position in [0., 0.5, 1.] {
                let center = notch_center(screen, 184., position);
                let shift = Placement {
                    screen,
                    window_center: center,
                    notch_center: center,
                }
                .shift(span);
                for (length, depth) in [(64., 8.), (160., 30.), edge.axes((565., 420.))] {
                    let origin = edge.origin(area, surface, px(depth), 10, center);
                    let local = Bounds::new(
                        point(anchored_left(span, px(length), shift), px(0.)),
                        size(px(length), px(depth)),
                    );
                    let body = edge.on_surface(surface, local);
                    let start = origin + body.origin;
                    let end = start + point(body.size.width, body.size.height);
                    assert!(start.x >= px(-1920.) && end.x <= px(0.));
                    assert!(start.y >= px(-200.) && end.y <= px(832.));
                    match edge {
                        Edge::Top => assert_eq!(start.y, px(-190.)),
                        Edge::Bottom => assert_eq!(end.y, px(822.)),
                        Edge::Left => assert_eq!(start.x, px(-1910.)),
                        Edge::Right => assert_eq!(end.x, px(-10.)),
                    }
                    if length == 160. {
                        assert_eq!(edge.axes((start.x, start.y)).0 + px(80.), center);
                    }
                }
            }
        }
    }

    fn centered(screen: Bounds<Pixels>) -> Pixels {
        screen.origin.x + screen.size.width / 2.0
    }

    #[test]
    fn notch_keeps_its_center_and_top_gap_as_it_expands() {
        let screen = Bounds::new(point(px(100.0), px(50.0)), size(px(700.0), px(350.0)));
        assert_eq!(
            notch_origin(screen, px(150.0), 50, centered(screen)),
            point(px(375.0), px(100.0))
        );
        assert_eq!(
            notch_origin(screen, px(EXPANDED_SIZE.0), 50, centered(screen)),
            point(px(210.0), px(100.0))
        );
    }

    #[test]
    fn top_gap_fits_the_expanded_notch_and_allows_zero() {
        let screen = Bounds::new(point(px(0.0), px(0.0)), size(px(700.0), px(350.0)));
        let center = centered(screen);
        assert_eq!(max_top_gap(screen.size.height), 129);
        assert_eq!(max_top_gap(px(150.0)), 0);
        assert_eq!(
            notch_origin(screen, px(150.0), u32::MAX, center).y,
            px(129.0)
        );
        assert_eq!(notch_origin(screen, px(150.0), 0, center).y, px(0.0));
    }

    #[test]
    fn tall_notification_panel_shifts_up_only_when_needed() {
        let screen = Bounds::new(point(px(0.0), px(30.0)), size(px(700.0), px(600.0)));
        let center = centered(screen);
        let panel = notch_origin_for_height(screen, px(340.0), px(330.0), 400, center);
        assert_eq!(panel, point(px(180.0), px(300.0)));
        assert_eq!(notch_origin(screen, px(150.0), 400, center).y, px(409.0));
    }

    #[test]
    fn position_spans_the_top_edge_and_round_trips() {
        let screen = Bounds::new(point(px(-1920.0), px(0.0)), size(px(1920.0), px(1080.0)));
        assert_eq!(notch_center(screen, 184.0, 0.0), px(-1828.0));
        assert_eq!(notch_center(screen, 184.0, 0.5), px(-960.0));
        assert_eq!(notch_center(screen, 184.0, 1.0), px(-92.0));
        assert_eq!(notch_center(screen, 184.0, 7.0), px(-92.0));
        for position in [0.0, 0.25, 0.5, 0.9, 1.0] {
            let center = notch_center(screen, 184.0, position);
            assert!((notch_position(screen, 184.0, center) - position).abs() < 1e-4);
        }
        assert_eq!(notch_position(screen, 184.0, px(-5000.0)), 0.0);
        assert_eq!(notch_position(screen, 184.0, px(5000.0)), 1.0);
        assert_eq!(notch_position(screen, 4000.0, px(0.0)), 0.5);
    }

    #[test]
    fn surface_follows_the_notch_and_stops_at_screen_edges() {
        let screen = Bounds::new(point(px(1920.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let surface = px(892.0);
        let follow = |center| Placement {
            screen,
            window_center: center,
            notch_center: center,
        };
        // Centered and mid-screen positions move the whole surface with no inner shift.
        for position in [0.3, 0.5, 0.7] {
            let center = notch_center(screen, 184.0, position);
            assert_eq!(
                surface_left(screen, surface, center),
                center - surface / 2.0
            );
            assert_eq!(follow(center).shift(surface), 0.0);
        }
        // At the edges the surface stays on screen and the notch shifts inside it.
        let left = notch_center(screen, 184.0, 0.0);
        assert_eq!(surface_left(screen, surface, left), px(1920.0));
        assert_eq!(follow(left).shift(surface), 92.0 - 446.0);
        let right = notch_center(screen, 184.0, 1.0);
        assert_eq!(surface_left(screen, surface, right), px(3840.0 - 892.0));
        assert_eq!(follow(right).shift(surface), 446.0 - 92.0);
        // A surface as wide as the screen never moves.
        let narrow = Bounds::new(point(px(0.0), px(0.0)), size(px(800.0), px(600.0)));
        assert_eq!(surface_left(narrow, px(800.0), px(10.0)), px(0.0));
        assert_eq!(
            notch_origin(narrow, px(800.0), 0, notch_center(narrow, 184.0, 1.0)).x,
            px(0.0)
        );
    }

    #[test]
    fn search_window_stays_centered_while_the_notch_is_elsewhere() {
        let screen = Bounds::new(point(px(0.0), px(0.0)), size(px(1536.0), px(864.0)));
        let notch = notch_center(screen, 184.0, 0.2);
        let search = Placement {
            screen,
            window_center: screen.origin.x + screen.size.width / 2.0,
            notch_center: notch,
        };
        assert_eq!(search.surface_left(px(892.0)), px(322.0));
        assert_eq!(search.shift(px(892.0)), f32::from(notch) - 768.0);
    }

    #[test]
    fn a_full_width_surface_spans_the_display_anywhere() {
        let screen = Bounds::new(point(px(-1536.0), px(0.0)), size(px(1536.0), px(864.0)));
        for position in [0.0, 0.5, 1.0] {
            let center = notch_center(screen, 184.0, position);
            let moving = Placement {
                screen,
                window_center: center,
                notch_center: center,
            };
            assert_eq!(moving.surface_left(screen.size.width), screen.origin.x);
            assert_eq!(
                moving.shift(screen.size.width),
                f32::from(center - screen.origin.x) - 768.0
            );
        }
    }

    #[test]
    fn wide_bodies_open_toward_the_inside_of_the_screen() {
        let surface = px(892.0);
        let shift = 92.0 - 446.0;
        // The resting notch reaches the left edge of its surface (and screen) with its shoulders.
        assert_eq!(anchored_left(surface, px(160.0), shift), px(12.0));
        // An expanded panel cannot follow and stays inside the surface.
        assert_eq!(anchored_left(surface, px(505.0), shift), px(0.0));
        assert_eq!(anchored_left(surface, px(505.0), -shift), px(387.0));
        assert_eq!(anchored_left(surface, px(505.0), 0.0), px(193.5));
        assert_eq!(anchored_left(surface, px(1000.0), 0.0), px(0.0));
    }
}
