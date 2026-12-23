//! CPU-Threads als Balkenraster.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) struct ThreadGridLayout {
    pub(in crate::tui) columns: usize,
    pub(in crate::tui) rows: usize,
    pub(in crate::tui) bar_width: usize,
    pub(in crate::tui) gap: usize,
}

pub(in crate::tui) fn cpu_thread_grid_layout(
    inner_width: u16,
    inner_height: u16,
    count: usize,
) -> ThreadGridLayout {
    let width = inner_width as usize;
    let height = (inner_height as usize).max(1);
    let mut fallback = ThreadGridLayout {
        columns: 1,
        rows: count.max(1),
        bar_width: 1,
        gap: 1,
    };
    for bar_width in (1..=20).rev() {
        // "T00 " + Balken + " " + "100%"
        let cell_width = 4 + bar_width + 1 + 4;
        let gap = if cell_width >= 13 { 2 } else { 1 };
        let columns = ((width + gap) / (cell_width + gap)).max(1);
        let rows = count.max(1).div_ceil(columns);
        let layout = ThreadGridLayout {
            columns,
            rows,
            bar_width,
            gap,
        };
        if rows <= height {
            return layout;
        }
        fallback = layout;
    }
    fallback
}

pub(in crate::tui) fn draw_cpu_threads_panel(
    frame: &mut Frame,
    area: Rect,
    threads: &[Option<f64>],
) {
    let block = telemetry_panel(format!(" CPU-Threads · {} ", threads.len()), Color::Blue);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    if threads.is_empty() {
        frame.render_widget(
            Paragraph::new("CPU-Threads nicht verfügbar").style(theme::muted()),
            inner,
        );
        return;
    }
    let layout = cpu_thread_grid_layout(inner.width, inner.height, threads.len());
    let bar_width = layout.bar_width;
    let lines: Vec<Line<'static>> = threads
        .chunks(layout.columns)
        .enumerate()
        .take(inner.height as usize)
        .map(|(row, chunk)| {
            let mut spans = Vec::new();
            for (offset, percent) in chunk.iter().enumerate() {
                if offset > 0 {
                    spans.push(Span::raw(" ".repeat(layout.gap)));
                }
                let index = row * layout.columns + offset;
                spans.push(Span::styled(format!("T{index:02} "), theme::muted()));
                let value = percent
                    .filter(|value| value.is_finite())
                    .map(|value| value.clamp(0.0, 100.0));
                let filled = value
                    .map(|value| (value / 100.0 * bar_width as f64).round() as usize)
                    .unwrap_or(0)
                    .min(bar_width);
                let color = match value {
                    None => Color::Gray,
                    Some(value) if value >= 85.0 => Color::Red,
                    Some(value) if value >= 60.0 => Color::Yellow,
                    Some(_) => Color::Green,
                };
                spans.push(Span::styled(
                    "█".repeat(filled),
                    Style::new().fg(color).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled("░".repeat(bar_width - filled), theme::faint()));
                let text = match value {
                    Some(value) => format!("{value:>3.0}%"),
                    None => format!("{:>4}", "–"),
                };
                spans.push(Span::raw(" "));
                spans.push(Span::styled(text, Style::new().fg(color)));
            }
            Line::from(spans)
        })
        .collect();
    let lines_height = lines.len() as u16;
    let top_padding = inner.height.saturating_sub(lines_height) / 2;
    frame.render_widget(
        Paragraph::new(lines),
        Rect {
            y: inner.y + top_padding,
            height: inner.height.saturating_sub(top_padding),
            ..inner
        },
    );
}

pub(in crate::tui) fn min_thread_panel_height(inner_width: u16, count: usize) -> u16 {
    let width = inner_width as usize;
    let count = count.max(1);
    let gap = 1;
    // Schmalster Balken (1 Zeichen): "T00 " + Balken + " " + "100%".
    let cell_width = 4 + 1 + 1 + 4;
    let columns = ((width + gap) / (cell_width + gap)).max(1);
    let rows = count.div_ceil(columns);
    rows as u16 + 2
}

pub(in crate::tui) fn threads_panel_height_for_bar_width(
    inner_width: u16,
    count: usize,
    bar_width: u16,
) -> u16 {
    let width = inner_width as usize;
    let count = count.max(1);
    let cell_width = 4 + bar_width as usize + 1 + 4;
    let gap = if cell_width >= 13 { 2 } else { 1 };
    let columns = ((width + gap) / (cell_width + gap)).max(1);
    let rows = count.div_ceil(columns);
    rows as u16 + 2
}

pub(in crate::tui) fn wide_threads_panel_height(
    inner_width: u16,
    count: usize,
    main_height: u16,
    host_min_height: u16,
) -> u16 {
    let min_height = min_thread_panel_height(inner_width, count);
    let desired = threads_panel_height_for_bar_width(inner_width, count, 8).max(min_height);
    let max_allowed = main_height.saturating_sub(host_min_height).max(min_height);
    desired.min(max_allowed)
}
