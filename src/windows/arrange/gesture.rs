//! Track the HWND under the original press. A held pointer entering the notch
//! is not by itself evidence that a window is moving (e.g. Explorer file drags).
use super::*;

#[derive(Clone, Copy)]
struct Press {
    key: Key,
    bounds: Rect,
    at: (i32, i32),
    maximized: bool,
    last_check: u32,
    moving: bool,
}
thread_local! {
    static PRESS: Cell<Option<Press>> = const { Cell::new(None) };
    static RELEASE: Cell<Option<(Key,(i32,i32))>> = const { Cell::new(None) };
}

pub(super) fn reset() {
    PRESS.set(None);
    RELEASE.set(None);
}

pub(super) fn in_progress() -> bool {
    PRESS.get().is_some_and(|p| p.moving)
}

pub fn drag_origin(k: Key) -> Option<(Rect, bool)> {
    PRESS
        .get()
        .filter(|p| p.key == k)
        .map(|p| (p.bounds, p.maximized))
}

pub fn release_point(k: Key) -> Option<(i32, i32)> {
    RELEASE.get().filter(|(key, _)| *key == k).map(|(_, pt)| pt)
}

pub(super) fn begin(k: Key) {
    if let Some(mut press) = PRESS.get().filter(|p| p.key == k) {
        if press.moving {
            return;
        }
        press.moving = true;
        PRESS.set(Some(press));
    }
    send(Event::Begin(k));
}

impl Press {
    fn follows_cursor(self, now: Rect, pt: (i32, i32)) -> bool {
        let (dx, dy) = (now.x - self.bounds.x, now.y - self.bounds.y);
        let (mx, my) = (pt.0 - self.at.0, pt.1 - self.at.1);
        // Pulling a maximized title bar down restores a smaller window.
        if self.maximized
            && my >= 4
            && now.width() < self.bounds.width()
            && now.contains(pt.0, pt.1)
            && pt.1 - now.y <= 96
        {
            return true;
        }
        // Some custom borders update the HWND without a native move/size
        // loop. Require the press and the changed edge to agree.
        let matches_edge = |start: i32, edge: i32, press: i32, motion: i32| {
            (start - press).abs() <= 12
                && (edge - start).abs() >= 4
                && (edge - start - motion).abs() <= 32
                && (edge - start).signum() == motion.signum()
        };
        if now.width() != self.bounds.width() || now.height() != self.bounds.height() {
            return matches_edge(self.bounds.x, now.x, self.at.0, mx)
                || matches_edge(self.bounds.r, now.r, self.at.0, mx)
                || matches_edge(self.bounds.y, now.y, self.at.1, my)
                || matches_edge(self.bounds.b, now.b, self.at.1, my);
        }
        // Allow for the previous mouse sample still being processed by the
        // source. Resizing from a top/left border also moves the origin.
        (dx.abs() >= 4 || dy.abs() >= 4)
            && (dx - mx).abs() <= 48
            && (dy - my).abs() <= 48
            && (i64::from(dx) * i64::from(mx) + i64::from(dy) * i64::from(my)) > 0
    }
}

pub(super) fn pointer(message: u32, event: &MSLLHOOKSTRUCT) {
    let at = (event.pt.x, event.pt.y);
    match message {
        WM_LBUTTONDOWN => {
            reset();
            let h = unsafe { GetAncestor(WindowFromPoint(event.pt), GA_ROOT) };
            if h.is_invalid() {
                return;
            }
            let k = key(h);
            if k.pid == std::process::id() || k.pid == 0 {
                return;
            }
            if let Some(bounds) = bounds(k) {
                PRESS.set(Some(Press {
                    key: k,
                    bounds,
                    at,
                    maximized: maximized(k),
                    last_check: event.time,
                    moving: false,
                }));
            }
        }
        WM_LBUTTONUP => {
            if let Some(press) = PRESS.take().filter(|p| p.moving) {
                RELEASE.set(Some((press.key, at)));
            }
        }
        WM_MOUSEMOVE => {
            let Some(mut press) = PRESS.get() else { return };
            if press.moving || event.time.wrapping_sub(press.last_check) < 12 {
                return;
            }
            press.last_check = event.time;
            PRESS.set(Some(press));
            if !held() {
                reset();
                return;
            }
            if let Some(now) = bounds(press.key)
                && press.follows_cursor(now, at)
            {
                begin(press.key);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn press() -> Press {
        Press {
            key: Key { id: 2, pid: 5 },
            bounds: Rect {
                x: 100,
                y: 500,
                r: 1000,
                b: 1100,
            },
            at: (250, 516),
            maximized: false,
            last_check: 0,
            moving: false,
        }
    }
    #[test]
    fn a_title_bar_follows_the_mouse_but_a_file_drag_or_resize_does_not() {
        let p = press();
        let at = (450, 16);
        assert!(p.follows_cursor(
            Rect {
                x: 300,
                y: 0,
                r: 1200,
                b: 600
            },
            at
        ));
        assert!(!p.follows_cursor(p.bounds, at));
        assert!(!p.follows_cursor(
            Rect {
                x: 300,
                y: 0,
                ..p.bounds
            },
            at
        ));
        assert!(!p.follows_cursor(
            Rect {
                x: 120,
                y: 500,
                r: 1020,
                b: 1100
            },
            at
        ));
    }
    #[test]
    fn restored_title_bars_and_dragged_borders_accept_size_changes() {
        let mut p = press();
        p.maximized = true;
        let restored = Rect {
            x: 200,
            y: 640,
            r: 940,
            b: 1040,
        };
        assert!(p.follows_cursor(restored, (320, 658)));
        p.maximized = false;
        assert!(!p.follows_cursor(restored, (320, 658)));
        p.at = (998, 760);
        assert!(p.follows_cursor(Rect { r: 870, ..p.bounds }, (868, 760)));
    }
    #[test]
    fn duplicate_move_starts_and_late_cursor_motion_do_not_change_the_drop() {
        let p = press();
        PRESS.set(Some(p));
        let (tx, rx) = async_channel::unbounded();
        SENDER.with_borrow_mut(|s| *s = Some(tx));
        begin(p.key);
        begin(p.key);
        assert!(in_progress());
        assert_eq!(rx.len(), 1);
        let mut ev = MSLLHOOKSTRUCT::default();
        ev.pt.x = 185;
        ev.pt.y = 49;
        pointer(WM_LBUTTONUP, &ev);
        assert!(!in_progress());
        ev.pt.x = 200;
        pointer(WM_MOUSEMOVE, &ev);
        assert_eq!(release_point(p.key), Some((185, 49)));
        reset();
        SENDER.with_borrow_mut(|s| *s = None);
    }
}
