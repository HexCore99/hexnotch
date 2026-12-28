use crate::appearance::Background;
use std::time::{Duration, Instant};

const FADE: Duration = Duration::from_millis(220);

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        (x + (y - x) * t).round() as u32
    };
    channel(16) << 16 | channel(8) << 8 | channel(0)
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct Palette {
    base: u32,
    accent: u32,
    alpha: u32,
    pub card: u32,
    pub control: u32,
    pub hover: u32,
    pub border: u32,
    pub selected: u32,
}

impl Default for Palette {
    fn default() -> Self {
        Background::Black.into()
    }
}

impl From<Background> for Palette {
    fn from(theme: Background) -> Self {
        let (base, accent) = match theme {
            Background::Wallpaper => crate::windows::wallpaper::palette(),
            _ => (theme.color(), theme.accent()),
        };
        let ink = theme.ink();
        let light = theme.is_light();
        Self {
            base,
            accent,
            alpha: if theme == Background::Glass { 210 } else { 255 },
            card: if theme == Background::Cream {
                mix(base, 0x977548, 0.10)
            } else {
                mix(base, 0xffffff, if light { 0.68 } else { 0.075 })
            },
            control: mix(base, ink, if light { 0.085 } else { 0.135 }),
            hover: mix(base, ink, if light { 0.14 } else { 0.17 }),
            border: mix(base, ink, 0.23),
            selected: mix(base, accent, if light { 0.25 } else { 0.32 }),
        }
    }
}

fn brightness(rgb: u32) -> u32 {
    (54 * (rgb >> 16) + 183 * ((rgb >> 8) & 255) + 19 * (rgb & 255)) >> 8
}
impl Palette {
    pub fn color(self) -> u32 {
        self.base
    }
    pub fn fill(self) -> u32 {
        self.base << 8 | self.alpha
    }
    pub(super) fn with_surface_color(mut self, color: u32, amount: f32) -> Self {
        self.base = mix(self.base, color & 0xffffff, amount);
        self.alpha = (self.alpha as f32 + (255. - self.alpha as f32) * amount).round() as u32;
        self
    }

    pub(super) fn with_minimal_color(
        mut self,
        color: Option<u32>,
        opacity: u32,
        amount: f32,
    ) -> Self {
        if opacity == 100 {
            return color.map_or(self, |color| self.with_surface_color(color, amount));
        }
        let target_alpha = if color.is_some() { 255 } else { self.alpha };
        let target_alpha = (target_alpha * opacity.min(100) + 50) / 100;
        self.base = mix(self.base, color.unwrap_or(self.base) & 0xffffff, amount);
        self.alpha =
            (self.alpha as f32 + (target_alpha as f32 - self.alpha as f32) * amount).round() as u32;
        self
    }

    // Switch foreground polarity together instead of interpolating text through gray.
    pub fn light(self) -> bool {
        brightness(self.base) >= 112
    }
    pub fn icon(self, path: &'static str, size: f32) -> gpui::Svg {
        crate::icons::colored(path, size, self.light())
    }
    pub fn ink(self) -> u32 {
        if self.light() { 0x181922 } else { 0xffffff }
    }
    pub fn muted(self) -> u32 {
        match brightness(self.base) {
            0..=65 => 0xced0d8,
            185.. => 0x505260,
            _ => self.ink(),
        }
    }
    pub fn on_accent(self) -> u32 {
        if brightness(self.accent) < 110 {
            0xffffff
        } else {
            0x101018
        }
    }
    pub fn accent_hover(self) -> u32 {
        mix(
            self.accent,
            if self.on_accent() == 0xffffff {
                0
            } else {
                0xffffff
            },
            0.14,
        )
    }
    pub fn accent(self) -> u32 {
        self.accent
    }
    pub fn warning(self) -> u32 {
        if self.light() { 0x982531 } else { 0xffb2aa }
    }
    pub fn overlay(self, alpha: u32) -> u32 {
        self.ink() << 8 | alpha
    }
    fn blend(self, to: Self, t: f32) -> Self {
        Self {
            base: mix(self.base, to.base, t),
            accent: mix(self.accent, to.accent, t),
            alpha: mix(self.alpha, to.alpha, t),
            card: mix(self.card, to.card, t),
            control: mix(self.control, to.control, t),
            hover: mix(self.hover, to.hover, t),
            border: mix(self.border, to.border, t),
            selected: mix(self.selected, to.selected, t),
        }
    }
}

pub(super) struct ThemeTransition {
    from: Palette,
    target: Palette,
    start: Instant,
}

impl ThemeTransition {
    pub fn new(theme: Palette) -> Self {
        Self {
            from: theme,
            target: theme,
            start: Instant::now(),
        }
    }
    pub fn sample(
        &mut self,
        current: Palette,
        target: Palette,
        now: Instant,
        reduced: bool,
    ) -> (Palette, bool) {
        if target != self.target {
            self.from = current;
            self.target = target;
            self.start = now;
        }
        let elapsed = now.saturating_duration_since(self.start);
        if reduced || self.from == target || elapsed >= FADE {
            self.from = target;
            return (target, false);
        }
        let t = super::animation::smoothstep(elapsed.as_secs_f32() / FADE.as_secs_f32());
        (self.from.blend(target, t), true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: u32, b: u32) -> f32 {
        fn luminance(color: u32) -> f32 {
            let channel = |shift: u32| {
                let x = ((color >> shift) & 255) as f32 / 255.;
                if x <= 0.04045 {
                    x / 12.92
                } else {
                    ((x + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
        }
        let (a, b) = (luminance(a), luminance(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn minimal_opacity_blends_body_and_shoulders_without_changing_expanded_colors() {
        let palette = Palette::from(Background::Glass);
        assert_eq!(palette.with_minimal_color(Some(0x287cf6), 0, 0.), palette);
        assert_eq!(
            palette.with_minimal_color(Some(0x287cf6), 0, 1.).fill(),
            0x287cf600
        );
        assert_eq!(
            palette.with_minimal_color(Some(0x287cf6), 50, 1.).fill(),
            0x287cf680
        );
        assert_eq!(
            palette.with_minimal_color(Some(0x287cf6), 100, 1.).fill(),
            0x287cf6ff
        );
        assert_eq!(palette.with_minimal_color(None, 100, 1.), palette);
        assert_eq!(palette.with_minimal_color(None, 50, 1.).fill() & 255, 105);
        assert_eq!(
            palette.with_minimal_color(Some(0), 0, 0.5).fill() & 255,
            105
        );
    }

    #[test]
    fn minimal_surface_color_does_not_change_the_main_palette() {
        let palette = Palette::from(Background::Glass);
        assert_eq!(palette.with_surface_color(0xff7a55, 0.), palette);
        let strip = palette.with_surface_color(0xff7a55, 1.);
        assert_eq!(strip.fill(), 0xff7a55ff);
        assert_eq!(strip.accent(), palette.accent());
        assert_eq!(strip.card, palette.card);
        assert_eq!(palette, Palette::from(Background::Glass));
    }

    #[test]
    fn navigation_icons_stay_readable_across_themes() {
        use crate::{appearance::NotchPage, icons};

        for (theme, label) in Background::THEMES {
            let p = Palette::from(theme);
            let icons = NotchPage::DEFAULT_ORDER
                .into_iter()
                .map(icons::page_icon)
                .chain([
                    "calendar.svg",
                    "bell.svg",
                    "tiles.svg",
                    "settings.svg",
                    "arrow-left.svg",
                    "arrow-right.svg",
                ]);
            for path in icons {
                let tint = icons::color(path, p.light());
                for bg in [p.base, p.card, p.control, p.hover, p.selected] {
                    assert!(contrast(tint, bg) >= 3., "{label} {path} on {bg:06x}");
                }
            }
        }
    }

    #[test]
    fn cards_and_controls_keep_readable_text() {
        for (theme, label) in Background::THEMES {
            let p = Palette::from(theme);
            for bg in [p.base, p.card, p.hover, p.control, p.selected] {
                assert!(contrast(p.ink(), bg) >= 4.5, "{label} primary {bg:06x}");
            }
            for bg in [p.base, p.card, p.hover] {
                assert!(contrast(p.muted(), bg) >= 4.5, "{label} secondary {bg:06x}");
            }
            assert_ne!(p.card, p.base);
            assert_ne!(p.control, p.selected);
        }
    }

    #[test]
    fn surfaces_animate_together_and_reverse_without_a_jump() {
        let dark = Palette::from(Background::Ocean);
        let light = Palette::from(Background::Light);
        let mut fade = ThemeTransition::new(dark);
        let start = Instant::now();
        assert_eq!(fade.sample(dark, dark, start, false), (dark, false));
        assert_eq!(fade.sample(dark, light, start, false), (dark, true));
        let mid = start + FADE / 2;
        let (frame, running) = fade.sample(dark, light, mid, false);
        assert!(running);
        assert_eq!(frame.card, mix(dark.card, light.card, 0.5));
        assert_eq!(frame.control, mix(dark.control, light.control, 0.5));
        assert_eq!(frame.base, mix(dark.base, light.base, 0.5));
        assert_eq!(fade.sample(frame, dark, mid, false), (frame, true));
        assert_eq!(fade.sample(frame, dark, mid + FADE, false), (dark, false));
        assert_eq!(fade.sample(dark, light, mid + FADE, true), (light, false));
    }
}
