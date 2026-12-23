//! Balken und Sparklines.

use super::*;

pub(in crate::tui) fn draw_inline_sparkline(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    history: &[Option<u64>],
    color: Color,
    min_max: u64,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let label_width = label.chars().count() as u16;
    if area.width <= label_width + 1 {
        frame.render_widget(Paragraph::new(label.to_owned()).style(theme::muted()), area);
        return;
    }
    let [label_area, graph_area] =
        Layout::horizontal([Constraint::Length(label_width), Constraint::Min(1)]).areas(area);
    frame.render_widget(
        Paragraph::new(label.to_owned()).style(theme::muted()),
        label_area,
    );
    let start = history.len().saturating_sub(graph_area.width as usize);
    let visible = &history[start..];
    let max = sparkline_ceiling(visible, min_max);
    frame.render_widget(
        Sparkline::default()
            .data(visible.iter().copied())
            .max(max)
            .absent_value_symbol(" ")
            .absent_value_style(theme::faint())
            .style(Style::new().fg(color)),
        graph_area,
    );
}

pub(in crate::tui) fn draw_percent_gauge(
    frame: &mut Frame,
    area: Rect,
    label: String,
    percent: Option<f64>,
    low_color: Color,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let ratio = percent
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0) / 100.0)
        .unwrap_or(0.0);
    let gauge_color = match percent {
        None => Color::Gray,
        Some(value) if value >= 85.0 => Color::Red,
        Some(value) if value >= 60.0 => Color::Yellow,
        Some(_) => low_color,
    };
    frame.render_widget(
        LineGauge::default()
            .ratio(ratio)
            .label(styled_line(label, theme::text_bold()))
            .filled_symbol("█")
            .unfilled_symbol("░")
            .filled_style(Style::new().fg(gauge_color))
            .unfilled_style(theme::muted())
            .style(theme::text()),
        area,
    );
}

pub(in crate::tui) const PERCENT_SPARKLINE_MAX: u64 = 100;

pub(in crate::tui) fn sparkline_ceiling(history: &[Option<u64>], min_max: u64) -> u64 {
    history
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(0)
        .max(min_max)
}

pub(in crate::tui) fn draw_history_sparkline(
    frame: &mut Frame,
    area: Rect,
    history: &[Option<u64>],
    color: Color,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let start = history.len().saturating_sub(area.width as usize);
    let visible = &history[start..];
    let max = sparkline_ceiling(visible, PERCENT_SPARKLINE_MAX);
    frame.render_widget(
        Sparkline::default()
            .data(visible.iter().copied())
            .max(max)
            .absent_value_symbol(" ")
            .absent_value_style(theme::faint())
            .style(Style::new().fg(color)),
        area,
    );
}
