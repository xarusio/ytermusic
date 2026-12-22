use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Style,
    widgets::{Block, Widget},
};

use crate::utils::invert;

pub struct VerticalGauge<'a> {
    block: Option<Block<'a>>,
    ratio: f64,
    style: Style,
    gauge_style: Style,
    label: Option<String>,
}

impl<'a> Widget for VerticalGauge<'a> {
    fn render(mut self, area: Rect, buf: &mut Buffer) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        buf.set_style(area, self.style);
        let gauge_area = match self.block.take() {
            Some(b) => {
                let inner_area = b.inner(area);
                b.render(area, buf);
                inner_area
            }
            None => area,
        };
        if gauge_area.height == 0 || gauge_area.width == 0 {
            return;
        }

        let unfilled_style = self.gauge_style;
        let filled_style = invert(self.gauge_style);

        let ratio = if self.ratio.is_nan() {
            0.0
        } else {
            self.ratio.clamp(0.0, 1.0)
        };

        // Compute label value and centered position safely for arbitrary UTF-8 and tiny sizes.
        let label = self
            .label
            .unwrap_or_else(|| format!("{}%", (ratio * 100.0).round() as u16));
        let label_chars: Vec<char> = label.chars().collect();
        let clamped_len = (gauge_area.width as usize).min(label_chars.len());
        let label_col = gauge_area.left() + (gauge_area.width - clamped_len as u16) / 2;
        let label_row = gauge_area.top() + gauge_area.height / 2;

        // Fill from bottom up proportionally to `ratio`.
        let filled_rows =
            ((f64::from(gauge_area.height) * ratio).round() as u16).min(gauge_area.height);
        let end = gauge_area
            .bottom()
            .saturating_sub(filled_rows)
            .max(gauge_area.top());

        for y in gauge_area.top()..end {
            for x in gauge_area.left()..gauge_area.right() {
                let cell = buf.get_mut(x, y);
                cell.reset();
                cell.set_symbol(" ").set_style(unfilled_style);
            }
        }
        for y in end..gauge_area.bottom() {
            for x in gauge_area.left()..gauge_area.right() {
                let cell = buf.get_mut(x, y);
                cell.reset();
                cell.set_symbol(" ").set_style(filled_style);
            }
        }

        let label_style = if label_row >= end {
            filled_style
        } else {
            unfilled_style
        };
        for (i, ch) in label_chars.iter().take(clamped_len).enumerate() {
            let x = label_col + i as u16;
            let cell = buf.get_mut(x, label_row);
            cell.set_char(*ch).set_style(label_style);
        }
    }
}

impl<'a> Default for VerticalGauge<'a> {
    fn default() -> VerticalGauge<'a> {
        VerticalGauge {
            block: None,
            ratio: 0.0,
            style: Style::default(),
            gauge_style: Style::default(),
            label: None,
        }
    }
}

impl<'a> VerticalGauge<'a> {
    pub fn block(mut self, block: Block<'a>) -> VerticalGauge<'a> {
        self.block = Some(block);
        self
    }

    /// Sets ratio (`[0.0, 1.0]`), clamping out-of-range or NaN values safely.
    pub fn ratio(mut self, ratio: f64) -> VerticalGauge<'a> {
        self.ratio = if ratio.is_nan() {
            0.0
        } else {
            ratio.clamp(0.0, 1.0)
        };
        self
    }

    pub fn gauge_style(mut self, style: Style) -> VerticalGauge<'a> {
        self.gauge_style = style;
        self
    }

    /// Overrides the centered label (e.g. `"MUTE"` when muted).
    pub fn label(mut self, label: impl Into<String>) -> VerticalGauge<'a> {
        self.label = Some(label.into());
        self
    }
}

#[cfg(test)]
mod tests {
    use ratatui::{
        buffer::Buffer,
        layout::Rect,
        style::{Color, Modifier, Style},
        widgets::{Block, Borders, Widget},
    };

    use super::VerticalGauge;
    use crate::utils::test_support::with_no_color_env;

    #[test]
    fn vertical_gauge_handles_tiny_dimensions_without_panicking() {
        for (w, h) in [(0, 0), (1, 1), (2, 2), (3, 3), (4, 2), (2, 4), (10, 1)] {
            let area = Rect::new(0, 0, w, h);
            let mut buf = Buffer::empty(area);
            VerticalGauge::default()
                .block(Block::default().title(" Volume ").borders(Borders::ALL))
                .ratio(0.5)
                .render(area, &mut buf);
        }
    }

    #[test]
    fn vertical_gauge_renders_custom_mute_label() {
        let area = Rect::new(0, 0, 10, 8);
        let mut buf = Buffer::empty(area);
        VerticalGauge::default()
            .block(Block::default().title(" Volume ").borders(Borders::ALL))
            .ratio(0.0)
            .label("MUTE")
            .render(area, &mut buf);

        let mid_row = 1 + (8 - 2) / 2;
        let line: String = (1..9).map(|x| buf.get(x, mid_row).symbol()).collect();
        assert!(line.contains("MUTE"), "expected MUTE in row, got: {line:?}");
    }

    #[test]
    fn vertical_gauge_uses_reversed_modifier_for_mono_and_no_color() {
        with_no_color_env(Some("1"), || {
            let area = Rect::new(0, 0, 10, 8);
            let mut buf = Buffer::empty(area);
            VerticalGauge::default()
                .block(Block::default().borders(Borders::ALL))
                .gauge_style(Style::default().fg(Color::Green))
                .ratio(0.5)
                .render(area, &mut buf);

            // Top inner row (unfilled) should NOT be reversed; bottom inner row (filled) SHOULD be reversed.
            assert!(!buf.get(2, 1).modifier.contains(Modifier::REVERSED));
            assert!(buf.get(2, 6).modifier.contains(Modifier::REVERSED));
        });
    }
}
