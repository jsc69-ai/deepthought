//! Balken und Sparklines.

use super::*;

pub(in crate::tui) fn draw_inline_sparkline(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    history: &[Option<u64>],
    color: Color,
    min_max: u64,
    depth: theme::ColorDepth,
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
    draw_area_chart(frame, graph_area, history, min_max, color, depth);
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

/// Balken in Achtelschritten auf dunkler Spur, mit Verlauf von `from` nach `to`.
pub(in crate::tui) fn draw_meter(
    frame: &mut Frame,
    area: Rect,
    ratio: f64,
    (from, to): (Color, Color),
    depth: theme::ColorDepth,
) {
    const PARTS: [&str; 8] = [" ", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let area = area.intersection(frame.area());
    let eighths = (ratio.clamp(0.0, 1.0) * f64::from(area.width) * 8.0).round() as usize;
    for y in area.top()..area.bottom() {
        for (index, x) in (area.left()..area.right()).enumerate() {
            let symbol = match eighths.saturating_sub(index * 8) {
                rest @ 0..8 => PARTS[rest],
                _ => "█",
            };
            let share = index as f64 / f64::from(area.width.max(2) - 1);
            let color = theme::gradient(from, to, share, depth);
            frame.buffer_mut()[(x, y)]
                .set_symbol(symbol)
                .set_style(Style::new().fg(color).bg(Color::DarkGray));
        }
    }
}

/// Flächendiagramm des Verlaufs, neuester Wert rechts, nach unten dunkler.
pub(in crate::tui) fn draw_area_chart(
    frame: &mut Frame,
    area: Rect,
    history: &[Option<u64>],
    min_max: u64,
    color: Color,
    depth: theme::ColorDepth,
) {
    const PARTS: [&str; 9] = [" ", "▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
    let area = area.intersection(frame.area());
    let visible = &history[history.len().saturating_sub(usize::from(area.width))..];
    let max = sparkline_ceiling(visible, min_max).max(1);
    let left = area.right() - visible.len() as u16;
    for (x, value) in (left..).zip(visible) {
        let Some(value) = value else { continue };
        let eighths = (value * u64::from(area.height) * 8).div_ceil(max) as usize;
        for row in 0..area.height {
            let part = eighths.saturating_sub(usize::from(row) * 8).min(8);
            let strength = 0.45 + 0.55 * f64::from(row + 1) / f64::from(area.height);
            frame.buffer_mut()[(x, area.bottom() - 1 - row)]
                .set_symbol(PARTS[part])
                .set_style(Style::new().fg(theme::shade(color, strength, depth)));
        }
    }
}
