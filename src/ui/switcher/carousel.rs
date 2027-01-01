// Adapted from PixelPerch. Copyright (c) 2026 Rover1218. See docs/PixelPerch-LICENSE.
//! Where the windows of Alt+Tab are as they glide past (pure). The chosen one
//! is large in the middle; `pos` is where the row has got to, in windows.

use super::RectF;

/// With this many windows and more the row is a ring: after the last comes
/// the first, from the same side. With fewer that would show them jumping.
const RING: usize = 6;
/// How large the ones beside the chosen are, next to it.
pub const ASIDE: f32 = 0.62;
/// ...and those further away.
const FAR: f32 = 0.54;
const GAP: f32 = 30.0;
/// Further from the middle than this nothing shows.
pub const SEEN: f32 = 3.2;
/// The row's spring: how quick, and how much it swings.
const OMEGA: f32 = 17.0;
const DAMPING: f32 = 0.86;
const REST: f32 = 0.002;

/// The chosen window's card on a screen `w` by `h` (DIP).
pub fn card_size((w, h): (f32, f32)) -> (f32, f32) {
    let wide = (w * 0.40).clamp(300.0, 760.0).min(h * 0.86);
    (wide, HEAD + wide * 0.60 + PAD)
}

/// Above a card's picture is its title, and around the picture some room.
pub const HEAD: f32 = 44.0;
pub const PAD: f32 = 12.0;

/// How far window `i` of `n` is from the middle: less than 0 is to the left.
pub fn distance(i: usize, pos: f32, n: usize) -> f32 {
    let d = i as f32 - pos;
    if n < RING {
        return d;
    }
    ring_distance(i, pos, n)
}

fn ring_distance(i: usize, pos: f32, n: usize) -> f32 {
    if n == 0 {
        return 0.;
    }
    let n = n as f32;
    (i as f32 - pos + n / 2.).rem_euclid(n) - n / 2.
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// How large something `d` away is.
fn scale(d: f32) -> f32 {
    let d = d.abs();
    if d < 1.0 {
        mix(1.0, ASIDE, smooth(d))
    } else {
        mix(ASIDE, FAR, (d - 1.0).min(1.0))
    }
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// A card's place, and how much of it shows (0 to 1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub rect: RectF,
    pub scale: f32,
    pub shows: f32,
}

/// A critically damped spring for preview geometry. Retargeting preserves its
/// velocity, so repeated exchanges and reversals do not restart from rest.
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pose: Spot,
    velocity: [f32; 6],
}

impl Motion {
    pub fn new(pose: Spot) -> Self {
        Self {
            pose,
            velocity: [0.; 6],
        }
    }

    pub fn restart(&mut self, pose: Spot) {
        self.pose = pose;
    }

    pub fn pose(&self) -> Spot {
        self.pose
    }

    pub fn step(&mut self, target: Spot, dt: f32) -> bool {
        let values = |s: Spot| [s.rect.x, s.rect.y, s.rect.w, s.rect.h, s.scale, s.shows];
        let goal = values(target);
        let mut position = values(self.pose);
        let dt = dt.clamp(0., 0.1);
        let omega = 22.;
        let decay = (-omega * dt).exp();
        let mut moving = false;
        for i in 0..6 {
            let offset = position[i] - goal[i];
            let change = self.velocity[i] + omega * offset;
            position[i] = goal[i] + (offset + change * dt) * decay;
            self.velocity[i] = (self.velocity[i] - omega * change * dt) * decay;
            let tolerance = if i < 4 { 0.25 } else { 0.0005 };
            moving |= (position[i] - goal[i]).abs() > tolerance
                || self.velocity[i].abs() > tolerance * omega;
        }
        if moving {
            self.pose = Spot {
                rect: RectF {
                    x: position[0],
                    y: position[1],
                    w: position[2],
                    h: position[3],
                },
                scale: position[4],
                shows: position[5],
            };
        } else {
            self.pose = target;
            self.velocity = [0.; 6];
        }
        moving
    }
}

/// Pointer travel for one exchange while the dragged preview stays centred.
pub fn drag_step(card_width: f32) -> f32 {
    (card_width * 0.22).clamp(72., 160.)
}

pub fn hold_direction(travel: f32, threshold: f32, previous: i32) -> i32 {
    if travel < -threshold || (previous < 0 && travel < -threshold * 0.65) {
        -1
    } else if travel > threshold || (previous > 0 && travel > threshold * 0.65) {
        1
    } else {
        0
    }
}

/// Where the card `d` from the middle is, around `centre`; `open` (0 to 1) is
/// how far the row has spread out.
pub fn spot(d: f32, size: (f32, f32), centre: (f32, f32), open: f32) -> Spot {
    let s = scale(d);
    let near = size.0 * (1.0 + ASIDE) / 2.0 + GAP;
    let next = size.0 * ASIDE * 0.97 + GAP * 0.7;
    let far = d.abs();
    let x = d.signum() * (near * far.min(1.0) + next * (far - 1.0).max(0.0));
    let grown = s * mix(0.86, 1.0, open);
    let (w, h) = (size.0 * grown, size.1 * grown);
    let shows = (1.0 - (far - (SEEN - 0.8)) / 0.8).clamp(0.0, 1.0) * open.clamp(0.0, 1.0);
    Spot {
        rect: RectF {
            x: centre.0 + x * mix(0.72, 1.0, open) - w / 2.0,
            y: centre.1 - h / 2.0 + 18.0 * far.min(1.0) * open,
            w,
            h,
        },
        scale: grown,
        shows,
    }
}

/// The room for the picture in a card.
pub fn picture(card: Spot) -> RectF {
    let (r, s) = (card.rect, card.scale);
    RectF {
        x: r.x + PAD * s,
        y: r.y + HEAD * s,
        w: r.w - 2.0 * PAD * s,
        h: r.h - (HEAD + PAD) * s,
    }
}

/// The row on its way to the chosen window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Row {
    pub pos: f32,
    speed: f32,
    target: f32,
    circular: bool,
}

impl Row {
    /// Starts at window 0, on its way to `to`.
    #[cfg(test)]
    pub fn starting(to: f32) -> Row {
        Row {
            pos: 0.0,
            speed: 0.0,
            target: to,
            circular: false,
        }
    }

    /// `by` windows further (or back).
    pub fn go(&mut self, by: i32, n: usize) {
        self.target += by as f32;
        if n < RING && !self.circular {
            // A short row turns around at its ends.
            let whole = self.target.rem_euclid(n.max(1) as f32);
            self.target = whole;
        }
    }

    /// Straight to window `i`, the short way.
    pub fn go_to(&mut self, i: usize, n: usize) {
        self.target = if n < RING && !self.circular {
            i as f32
        } else {
            self.target + self.offset(i, self.target, n).round()
        };
    }

    pub fn enable_circular(&mut self) {
        self.circular = true;
    }

    pub fn clear(&mut self) {
        self.pos = 0.;
        self.speed = 0.;
        self.target = 0.;
    }

    fn offset(&self, i: usize, pos: f32, n: usize) -> f32 {
        if self.circular {
            ring_distance(i, pos, n)
        } else {
            distance(i, pos, n)
        }
    }

    pub fn distance(&self, i: usize, n: usize) -> f32 {
        self.offset(i, self.pos, n)
    }

    /// The window it goes to.
    pub fn chosen(&self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.target.round() as i64).rem_euclid(n as i64) as usize
        }
    }

    pub fn is_moving(&self) -> bool {
        (self.pos - self.target).abs() > REST || self.speed.abs() > REST
    }

    /// `dt` seconds later.
    pub fn step(&mut self, dt: f32) {
        // In small steps: a late frame must not throw it about.
        let mut left = dt.clamp(0.0, 0.1);
        while left > 0.0 {
            let t = left.min(1.0 / 240.0);
            self.speed +=
                (OMEGA * OMEGA * (self.target - self.pos) - 2.0 * DAMPING * OMEGA * self.speed) * t;
            self.pos += self.speed * t;
            left -= t;
        }
        if !self.is_moving() {
            (self.pos, self.speed) = (self.target, 0.0);
        }
    }

    /// Without animations: there at once.
    pub fn arrive(&mut self) {
        (self.pos, self.speed) = (self.target, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (f32, f32) = (600.0, 416.0);
    const MIDDLE: (f32, f32) = (850.0, 500.0);

    #[test]
    fn short_carousels_wrap_numbers_without_moving_the_selected_preview() {
        let mut row = Row::default();
        row.enable_circular();
        row.go(-1, 3);
        row.arrive();
        assert_eq!(row.chosen(3), 2);
        assert_eq!(row.distance(2, 3), 0.);
        assert_eq!(row.distance(0, 3), 1.);
        row.clear();
        row.go_to(2, 3);
        row.arrive();
        assert_eq!(row.pos, -1.);
        assert_eq!(row.distance(2, 3), 0.);
    }

    #[test]
    fn hold_dead_zone_is_stable() {
        assert_eq!(hold_direction(-161., 160., 0), -1);
        assert_eq!(hold_direction(-159., 160., -1), -1);
        assert_eq!(hold_direction(-100., 160., -1), 0);
        assert_eq!(hold_direction(161., 160., -1), 1);
        assert_eq!(hold_direction(159., 160., 1), 1);
        assert_eq!(hold_direction(0., 160., 1), 0);
    }

    #[test]
    fn preview_spring_retargets_without_resetting_its_momentum_and_stops() {
        let left = spot(-1., SIZE, MIDDLE, 1.);
        let right = spot(1., SIZE, MIDDLE, 1.);
        let mut motion = Motion::new(left);
        for _ in 0..6 {
            assert!(motion.step(right, 1. / 60.));
        }
        let before = motion.pose();
        assert!(before.rect.x > left.rect.x && before.rect.x < right.rect.x);
        motion.restart(before);
        let mut from_rest = Motion::new(before);
        motion.step(right, 1. / 60.);
        from_rest.step(right, 1. / 60.);
        assert!(
            motion.pose().rect.x > from_rest.pose().rect.x,
            "retargeting must preserve forward velocity"
        );
        let before_reverse = motion.pose();
        motion.restart(before_reverse);
        motion.step(left, 1. / 240.);
        assert!(
            (motion.pose().rect.x - before_reverse.rect.x).abs() < 30.,
            "reversing must not jump to the new target"
        );
        for _ in 0..120 {
            motion.step(left, 1. / 60.);
        }
        assert_eq!(motion.pose(), left);
        assert!(!motion.step(left, 1. / 60.));
    }

    #[test]
    fn spring_geometry_is_independent_of_refresh_rate() {
        let start = spot(-1., SIZE, MIDDLE, 1.);
        let target = spot(0., SIZE, MIDDLE, 1.);
        let mut poses = Vec::new();
        for fps in [60, 120, 240] {
            let mut motion = Motion::new(start);
            for _ in 0..fps / 5 {
                motion.step(target, 1. / fps as f32);
            }
            poses.push(motion.pose());
        }
        for pose in &poses[1..] {
            assert!((pose.rect.x - poses[0].rect.x).abs() < 0.01);
            assert!((pose.rect.w - poses[0].rect.w).abs() < 0.01);
        }
    }

    #[test]
    fn the_chosen_window_is_large_in_the_middle_and_the_others_beside_it() {
        let at = |d| spot(d, SIZE, MIDDLE, 1.0);
        let (a, b, c) = (at(0.0).rect, at(1.0).rect, at(-1.0).rect);
        assert_eq!(
            (a.w, a.x + a.w / 2.0, a.y + a.h / 2.0),
            (600.0, 850.0, 500.0)
        );
        assert!(
            b.w < a.w * 0.7 && b.x > a.x + a.w,
            "beside it, not under it: {b:?}"
        );
        assert!(
            (a.x - (c.x + c.w) - (b.x - a.x - a.w)).abs() < 0.01,
            "as far on both sides"
        );
        assert!(at(2.0).rect.x > b.x + b.w, "and the next beside that");
        assert_eq!(at(4.0).shows, 0.0);
        assert_eq!(at(1.0).shows, 1.0);
        // Its picture is inside.
        let p = picture(at(1.0));
        assert!(p.x > b.x && p.x + p.w < b.x + b.w && p.y > b.y && p.y + p.h < b.y + b.h);
    }

    #[test]
    fn many_windows_are_a_ring_and_few_are_a_row() {
        // After the last of eight comes the first, from the right.
        assert_eq!(distance(0, 7.0, 8), 1.0);
        assert_eq!(distance(7, 0.0, 8), -1.0);
        assert_eq!(distance(0, 2.0, 3), -2.0);
        let mut r = Row::starting(1.0);
        for _ in 0..7 {
            r.go(1, 8);
        }
        assert_eq!((r.chosen(8), r.target), (0, 8.0), "on and on, never back");
        let mut r = Row::starting(1.0);
        r.go(1, 3);
        r.go(1, 3);
        assert_eq!((r.chosen(3), r.target), (0, 0.0));
        r.go(-1, 3);
        assert_eq!(r.chosen(3), 2);
        assert_eq!(Row::default().chosen(0), 0);
    }

    #[test]
    fn a_click_goes_the_short_way_around() {
        let mut r = Row::starting(1.0);
        r.go_to(7, 8);
        assert_eq!((r.target, r.chosen(8)), (-1.0, 7));
        r.go_to(1, 8);
        assert_eq!(r.target, 1.0);
    }

    #[test]
    fn the_row_gets_there_soon_and_stays() {
        let mut r = Row::starting(1.0);
        let mut most: f32 = 0.0;
        for _ in 0..60 {
            r.step(1.0 / 60.0);
            most = most.max(r.pos);
        }
        assert_eq!((r.pos, r.is_moving()), (1.0, false), "within a second");
        assert!(most > 1.0 && most < 1.06, "it swings a little: {most}");
        // One very late frame doesn't throw it out.
        let mut r = Row::starting(3.0);
        r.step(5.0);
        assert!(r.pos > 0.0 && r.pos < 3.2);
    }

    #[test]
    fn the_card_fits_any_screen() {
        for (w, h) in [
            (1707.0, 1067.0),
            (1366.0, 768.0),
            (910.0, 512.0),
            (3440.0, 1440.0),
            (1080.0, 1920.0),
        ] {
            let (cw, ch) = card_size((w, h));
            assert!(cw < w * 0.5 && ch < h * 0.8, "{w}x{h}: {cw}x{ch}");
        }
    }
}
