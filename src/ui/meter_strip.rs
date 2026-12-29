use super::palette::Palette;
use crate::{
    appearance::Layout,
    notch_geometry::{Edge, MAX_OPEN_WIDTH},
    windows::meter::{LABELS, Options, format_value},
};
use gpui::{prelude::*, *};

#[derive(PartialEq)]
struct Reading {
    label: SharedString,
    value: SharedString,
    width: f32,
}

/// One row or column along the docked edge, with upright labels and values.
#[derive(PartialEq)]
pub(super) struct MeterStrip {
    readings: Vec<Reading>,
    stacked: bool,
    vertical: bool,
    pub size: (f32, f32),
    scale: f32,
}

impl MeterStrip {
    pub fn new(
        o: Options,
        values: &[Option<f64>; LABELS.len()],
        layout: Layout,
        edge: Edge,
        available: f32,
    ) -> Self {
        let mut readings: Vec<_> = o
            .selected()
            .map(|i| {
                let label = o.label(i);
                // Reserve space for digits even while waiting for the first sample.
                // A changing percentage must never restart the notch animation.
                let value_width = match i {
                    0..=2 => 32.,
                    3 => 55.,
                    4 | 5 => 36.,
                    6 | 7 => 58.,
                    _ => 43.,
                };
                let label_width = (label.chars().count() as f32 * 7.5).clamp(16., 96.);
                Reading {
                    label: label.to_owned().into(),
                    value: format_value(i, values[i]).replace(' ', "").into(),
                    width: label_width + 5. + value_width,
                }
            })
            .collect();
        let count = readings.len() as f32;
        let inline = readings.iter().map(|r| r.width).sum::<f32>() + 17. * (count - 1.) + 24.;
        let vertical = edge.vertical();
        let stacked = vertical || inline > layout.open_width.min(560) as f32;
        if stacked {
            for reading in &mut readings {
                reading.width = 60.;
            }
        }
        let (span, depth): (f32, f32) = if vertical {
            // Each cell has 29 px of text, two 4 px gaps and a divider.
            // Even 12 readings fit the normal window with both shoulders.
            ((count * 38. + 10.).max(68.), 68.)
        } else if stacked {
            (count * 65. + 11., 40.)
        } else {
            (inline.ceil(), 30.)
        };
        let span = if vertical {
            span
        } else {
            span.max(layout.closed_width as f32)
                .min(MAX_OPEN_WIDTH as f32)
        };
        let fitted = span.min(available.max(1.));
        let scale = fitted / span;
        Self {
            scale,
            readings,
            stacked,
            vertical,
            size: edge.axes((fitted, (depth * scale).max(layout.closed_height as f32))),
        }
    }

    pub fn render(&self, theme: Palette) -> Div {
        let unit = |n: f32| px(n * self.scale);
        let gap = if self.vertical {
            4.
        } else if self.stacked {
            2.
        } else {
            8.
        };
        let label_color = rgb(theme.accent()).blend(rgb(theme.ink()).opacity(0.22));
        let mut row = div()
            .flex_none()
            .flex()
            .when(self.vertical, |d| d.flex_col())
            .items_center()
            .justify_center()
            .gap(unit(gap))
            .w(px(self.size.0))
            .h(px(self.size.1))
            .font_family("Segoe UI")
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(theme.ink()));
        for (index, reading) in self.readings.iter().enumerate() {
            if index > 0 {
                row = row.child(
                    div()
                        .flex_none()
                        .w(unit(if self.vertical { 26. } else { 1. }))
                        .h(unit(if self.vertical {
                            1.
                        } else if self.stacked {
                            19.
                        } else {
                            12.
                        }))
                        .bg(rgb(theme.border)),
                );
            }
            let label = div()
                .min_w_0()
                .max_w_full()
                .truncate()
                .text_size(unit(10.5))
                .line_height(unit(13.))
                .font_weight(FontWeight::BOLD)
                .text_color(label_color)
                .child(reading.label.clone());
            row = row.child(
                div()
                    .w(unit(reading.width))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(self.stacked, |d| d.flex_col())
                    .when(!self.stacked, |d| d.gap(unit(5.)))
                    .child(label)
                    .child(
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(unit(13.))
                            .line_height(unit(16.))
                            .child(reading.value.clone()),
                    ),
            );
        }
        row
    }
}

#[cfg(test)]
mod tests {
    use super::{Edge, LABELS, Layout, MeterStrip, Options};

    #[test]
    fn strip_uses_selected_order_labels_and_units() {
        let mut options = Options {
            mask: (1 << 4) | (1 << 5) | (1 << 8),
            ..Default::default()
        };
        options.move_label(5, 0);
        options.set_label(8, "Temp").unwrap();
        let mut values = [None; LABELS.len()];
        values[4] = Some(38.2);
        values[8] = Some(57.);
        let strip = MeterStrip::new(options, &values, Layout::default(), Edge::Top, 840.);
        let text = |strip: &MeterStrip| {
            strip
                .readings
                .iter()
                .map(|r| format!("{} {}", r.label, r.value))
                .collect::<Vec<_>>()
        };
        assert_eq!(text(&strip), ["GPU —", "CPU 38%", "Temp 57°C"]);
        options.grouped = true;
        options.vertical_groups = true;
        let grouped = MeterStrip::new(options, &values, Layout::default(), Edge::Right, 840.);
        assert_eq!(text(&grouped), ["CPU 38%", "Temp 57°C", "GPU —"]);
    }

    #[test]
    fn width_is_stable_across_samples_and_all_readings_fit() {
        let options = Options {
            mask: 0xfff,
            ..Default::default()
        };
        for width in [400., 840.] {
            let strip = |value| {
                MeterStrip::new(
                    options,
                    &[value; LABELS.len()],
                    Layout::default(),
                    Edge::Top,
                    width,
                )
            };
            let initial = strip(None);
            assert_eq!(initial.readings.len(), LABELS.len());
            assert!(initial.stacked && initial.size.0 <= width);
            assert_eq!(initial.size, strip(Some(100.)).size);
            assert_eq!(initial.size, strip(Some(1.)).size);
            assert!(strip(Some(1.01)) == strip(Some(1.02)));
            assert!(strip(Some(1.01)) != strip(Some(1.2)));
        }
    }

    #[test]
    fn side_edges_stack_readings_in_the_same_order_as_horizontal_edges() {
        let options = Options {
            mask: 0xfff,
            ..Default::default()
        };
        let strip = |edge, span| {
            MeterStrip::new(
                options,
                &[Some(42.); LABELS.len()],
                Layout::default(),
                edge,
                span,
            )
        };
        let top = strip(Edge::Top, 840.);
        assert!(top.size.0 > top.size.1);
        assert!(top == strip(Edge::Bottom, 840.));
        for edge in [Edge::Left, Edge::Right] {
            let side = strip(edge, 510.);
            assert!(side.vertical && side.stacked);
            assert!(side.size.0 < side.size.1 && side.size.1 + 24. <= 510.);
            assert!(side.readings == top.readings);
            assert_eq!(strip(edge, 300.).size.1, 300.);
        }
    }
}
