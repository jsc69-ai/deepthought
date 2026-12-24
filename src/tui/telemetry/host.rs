//! Bereiche CPU/Host und GPU.

use super::*;

pub(in crate::tui) const GPU_COMPACT_HEIGHT: u16 = 6;

pub(in crate::tui) const GPU_FULL_HEIGHT: u16 = 14;

pub(in crate::tui) fn host_content_lines(snapshot: &TelemetrySnapshot, sparklines: bool) -> usize {
    let notes = if snapshot.host.notes.is_empty() { 0 } else { 1 };
    // Name, CPU-Balken, RAM, Swap, Load Average (+ Sparkline, Hinweis).
    let base = if sparklines { 6 } else { 5 };
    base + notes
}

pub(in crate::tui) fn host_full_height(snapshot: &TelemetrySnapshot) -> u16 {
    (host_content_lines(snapshot, true) + 2) as u16
}

pub(in crate::tui) fn draw_host_panel(
    frame: &mut Frame,
    area: Rect,
    snapshot: &TelemetrySnapshot,
    state: &TuiState,
) {
    let host = &snapshot.host;
    let block = telemetry_panel(" CPU ".to_owned(), theme::CPU);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let cpu_spark_height = host_sparkline_height(inner.height, !host.notes.is_empty());
    let mut rows = RowStack::new(inner);

    if let Some(row) = rows.take(1) {
        frame.render_widget(
            Paragraph::new(styled_line(
                host.cpu_name.as_deref().unwrap_or("–").to_owned(),
                Style::new().fg(theme::CPU).add_modifier(Modifier::BOLD),
            )),
            row,
        );
    }
    if let Some(row) = rows.take(1) {
        draw_percent_gauge(
            frame,
            row,
            format!("CPU  {}", format_opt_f64(host.cpu_percent, 1, "%")),
            host.cpu_percent,
            Color::Cyan,
        );
    }
    if let Some(row) = rows.take(cpu_spark_height) {
        draw_area_chart(
            frame,
            row,
            &state.telemetry_cpu_history,
            PERCENT_SPARKLINE_MAX,
            theme::CPU,
            state.colors,
        );
    }
    if let Some(row) = rows.take(1) {
        draw_percent_gauge(
            frame,
            row,
            format!("RAM  {}", format_memory(host.memory.as_ref())),
            host.memory.as_ref().and_then(MemoryTelemetry::percent),
            Color::Cyan,
        );
    }
    if let Some(row) = rows.take(1) {
        draw_percent_gauge(
            frame,
            row,
            format!("Swap {}", format_memory(host.swap.as_ref())),
            host.swap.as_ref().and_then(MemoryTelemetry::percent),
            Color::Cyan,
        );
    }
    if let Some(row) = rows.rest() {
        let notes = if host.notes.is_empty() {
            String::new()
        } else {
            format!("  ·  {}", host.notes.join("  ·  "))
        };
        let load = match &host.load {
            Some(load) => format!("{:.2} / {:.2} / {:.2}", load.one, load.five, load.fifteen),
            None => "–".to_owned(),
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("Load Average  ", theme::muted()),
                Span::styled(load, theme::text()),
                Span::styled(notes, theme::muted()),
            ]))
            .wrap(Wrap { trim: false }),
            row,
        );
    }
}

pub(in crate::tui) fn draw_gpu_panel(
    frame: &mut Frame,
    area: Rect,
    snapshot: &TelemetrySnapshot,
    state: &TuiState,
) {
    let block = telemetry_panel(" GPU ".to_owned(), Color::Magenta);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let Some(gpu) = &snapshot.host.gpu else {
        frame.render_widget(
            Paragraph::new("nicht verfügbar").style(theme::muted()),
            inner,
        );
        return;
    };

    let gpu_spark_height = gpu_sparkline_height(inner.height);

    let mut rows = RowStack::new(inner);

    if let Some(row) = rows.take(1) {
        frame.render_widget(
            Paragraph::new(styled_line(
                gpu.name.clone(),
                Style::new().fg(Color::Magenta).add_modifier(Modifier::BOLD),
            )),
            row,
        );
    }
    if let Some(row) = rows.take(1) {
        draw_percent_gauge(
            frame,
            row,
            format!("GPU  {}", format_opt_f64(gpu.utilization_percent, 1, "%")),
            gpu.utilization_percent,
            Color::Magenta,
        );
    }
    if let Some(row) = rows.take(gpu_spark_height) {
        draw_area_chart(
            frame,
            row,
            &state.telemetry_gpu_history,
            PERCENT_SPARKLINE_MAX,
            Color::Magenta,
            state.colors,
        );
    }
    if let Some(row) = rows.take(1) {
        let vram_percent = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            (Some(used), Some(total)) if total > 0 => Some(100.0 * used as f64 / total as f64),
            (Some(_), Some(_)) => Some(0.0),
            _ => None,
        };
        let vram = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            (Some(used), Some(total)) => format_memory(Some(&MemoryTelemetry {
                used_bytes: used,
                total_bytes: total,
            })),
            _ => "–".to_owned(),
        };
        draw_percent_gauge(
            frame,
            row,
            format!("VRAM {vram}"),
            vram_percent,
            Color::Magenta,
        );
    }
    if let Some(row) = rows.take(1) {
        let temp_color = match gpu.temperature_c {
            Some(value) if value >= 80.0 => Color::Red,
            Some(value) if value >= 65.0 => Color::Yellow,
            Some(_) => Color::Green,
            None => Color::Gray,
        };
        let temp_text = format_opt_f64(gpu.temperature_c, 1, "°C");
        let power_text = format_power(gpu.power_draw_w, gpu.power_limit_w);
        let clock_text = format_opt_f64(gpu.graphics_clock_mhz, 0, "MHz");
        let full_width = "Temperatur ".len()
            + temp_text.chars().count()
            + " · Leistung ".len()
            + power_text.chars().count()
            + " · Takt ".len()
            + clock_text.chars().count();
        let (temp_label, power_label) = if full_width <= inner.width as usize {
            ("Temperatur", "Leistung")
        } else {
            ("Temp.", "Leist.")
        };
        let line = Line::from(vec![
            Span::styled(format!("{temp_label} "), theme::muted()),
            Span::styled(temp_text, Style::new().fg(temp_color)),
            Span::styled(" · ", theme::muted()),
            Span::styled(format!("{power_label} "), theme::muted()),
            Span::styled(power_text, theme::text()),
            Span::styled(" · ", theme::muted()),
            Span::styled("Takt ", theme::muted()),
            Span::styled(clock_text, theme::text()),
        ]);
        frame.render_widget(Paragraph::new(line), row);
    }
}

pub(in crate::tui) fn gpu_sparkline_height(inner_height: u16) -> u16 {
    // Feste Textzeilen: Name, GPU-Balken, VRAM-Balken, Temp./Leistung/Takt.
    const FIXED_LINES: u16 = 4;
    inner_height.saturating_sub(FIXED_LINES)
}

pub(in crate::tui) fn host_sparkline_height(inner_height: u16, has_notes: bool) -> u16 {
    // Feste Textzeilen: Name, CPU-Balken, RAM-Balken, Swap, Load Average (+ Hinweis).
    let fixed_lines = 5 + u16::from(has_notes);
    inner_height.saturating_sub(fixed_lines)
}
