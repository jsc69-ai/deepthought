//! Grafische Telemetrie-Ansicht.

use super::*;

pub(super) fn normalized_percent(value: Option<f64>) -> Option<u64> {
    value
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0).round() as u64)
}

pub(super) fn push_telemetry_history(history: &mut Vec<Option<u64>>, value: Option<u64>) {
    if history.len() >= TELEMETRY_HISTORY_LEN {
        history.remove(0);
    }
    history.push(value);
}

pub(super) fn telemetry_panel(title: String, color: Color) -> Block<'static> {
    Block::bordered()
        .title(Line::from(Span::styled(
            title,
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        )))
        .border_style(Style::new().fg(color))
}

pub(super) fn draw_telemetry_view(
    frame: &mut Frame,
    area: Rect,
    state: &TuiState,
    router_url: &str,
) {
    if area.width < MIN_WIDTH || area.height < TELEMETRY_MIN_HEIGHT {
        let text = format!(
            "Terminal zu klein für Telemetrie (benötigt mindestens {MIN_WIDTH}x{TELEMETRY_MIN_HEIGHT}, aktuell {}x{}). Bitte Fenster vergrößern; Esc/t zurück, q beendet.",
            area.width, area.height
        );
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: true })
                .alignment(Alignment::Center)
                .style(Style::new().add_modifier(Modifier::BOLD)),
            area,
        );
        return;
    }

    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);

    let mut header_spans = vec![
        Span::styled(
            " DeepThought ",
            Style::new()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            " Telemetrie ",
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        ),
    ];
    if !router_url.is_empty() && area.width >= 80 {
        header_spans.push(Span::styled(
            format!("· {router_url} "),
            Style::new().fg(Color::Gray),
        ));
    }
    let (status_text, status_color) = if state.telemetry_error.is_some() {
        ("● FEHLER", Color::Red)
    } else if state.telemetry.is_some() {
        ("● LIVE", Color::Green)
    } else {
        ("… LÄDT", Color::Yellow)
    };
    header_spans.push(Span::styled(
        status_text,
        Style::new().fg(status_color).add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(Paragraph::new(Line::from(header_spans)), header_area);

    let footer_text = if area.width >= 72 {
        "  r/F5: aktualisieren  ·  Esc/t: zurück  ·  q: beenden"
    } else {
        "  r/F5  ·  Esc/t  ·  q"
    };
    let footer = Line::from(vec![
        Span::styled(
            " 1-s-Aktualisierung ",
            Style::new().fg(Color::Black).bg(Color::Green),
        ),
        Span::raw(footer_text),
    ]);
    frame.render_widget(
        Paragraph::new(footer).style(Style::new().fg(Color::White)),
        footer_area,
    );

    let (error_area, dashboard_area) = if state.telemetry_error.is_some() {
        let [error_area, dashboard_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(body_area);
        (Some(error_area), dashboard_area)
    } else {
        (None, body_area)
    };
    if let (Some(error_area), Some(error)) = (error_area, state.telemetry_error.as_ref()) {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    " Aktualisierung fehlgeschlagen: ",
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                ),
                Span::styled(error.clone(), Style::new().fg(Color::Red)),
                Span::styled(
                    "  ·  letzter Stand bleibt sichtbar",
                    Style::new().fg(Color::Gray),
                ),
            ])),
            error_area,
        );
    }

    let Some(snapshot) = state.telemetry.as_ref() else {
        let block = telemetry_panel(" Telemetrie ".to_owned(), Color::Cyan);
        let message = if let Some(error) = &state.telemetry_error {
            format!("Keine Telemetrie verfügbar: {error}")
        } else {
            "Telemetrie wird geladen ...".to_owned()
        };
        frame.render_widget(
            Paragraph::new(message)
                .centered()
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            dashboard_area,
        );
        return;
    };

    let slot_lines = telemetry_slot_line_count(snapshot);
    let slots_height = (slot_lines as u16 + 2)
        .clamp(3, 8)
        .min(dashboard_area.height.saturating_sub(8).max(3));

    if dashboard_area.width >= 100 && dashboard_area.height >= 30 {
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(dashboard_area);
        let router_height = router_full_height(snapshot);
        let [router_area, gpu_area, slots_area] = Layout::vertical([
            Constraint::Length(router_height),
            Constraint::Min(5),
            Constraint::Length(slots_height),
        ])
        .areas(left_area);
        let host_min_height = host_full_height(snapshot);
        let threads_height = wide_threads_panel_height(
            right_area.width.saturating_sub(2),
            snapshot.host.cpu_threads.len(),
            dashboard_area.height,
            host_min_height,
        );
        let [host_area, threads_area] = Layout::vertical([
            Constraint::Min(host_min_height),
            Constraint::Length(threads_height),
        ])
        .areas(right_area);
        draw_router_panel(frame, router_area, snapshot, state);
        draw_gpu_panel(frame, gpu_area, snapshot, state);
        draw_slots_panel(frame, slots_area, snapshot);
        draw_host_panel(frame, host_area, snapshot, state);
        draw_cpu_threads_panel(frame, threads_area, &snapshot.host.cpu_threads);
    } else {
        let compact_slots_height = slots_height.min(5);
        let threads_min = min_thread_panel_height(
            dashboard_area.width.saturating_sub(2),
            snapshot.host.cpu_threads.len(),
        );
        let available_panels = dashboard_area
            .height
            .saturating_sub(compact_slots_height + threads_min);
        let (router_height, gpu_height, host_height) =
            narrow_panel_heights(available_panels, snapshot);
        let threads_height = dashboard_area
            .height
            .saturating_sub(router_height + gpu_height + host_height + compact_slots_height)
            .max(threads_min);
        let [router_area, gpu_area, host_area, threads_area, slots_area] = Layout::vertical([
            Constraint::Length(router_height),
            Constraint::Length(gpu_height),
            Constraint::Length(host_height),
            Constraint::Length(threads_height),
            Constraint::Length(compact_slots_height),
        ])
        .areas(dashboard_area);
        draw_router_panel(frame, router_area, snapshot, state);
        draw_gpu_panel(frame, gpu_area, snapshot, state);
        draw_host_panel(frame, host_area, snapshot, state);
        draw_cpu_threads_panel(frame, threads_area, &snapshot.host.cpu_threads);
        draw_slots_panel(frame, slots_area, snapshot);
    }
}

pub(super) const GPU_COMPACT_HEIGHT: u16 = 6;
pub(super) const GPU_FULL_HEIGHT: u16 = 14;

pub(super) fn router_text_lines(snapshot: &TelemetrySnapshot) -> usize {
    match &snapshot.model {
        ModelTelemetry::NoModel => 1,
        ModelTelemetry::MultipleModels(_) => 2,
        ModelTelemetry::Model { metrics, .. } => match metrics {
            Ok(_) => 5,
            Err(_) => 2,
        },
    }
}

pub(super) fn router_full_height(snapshot: &TelemetrySnapshot) -> u16 {
    let sparklines = match &snapshot.model {
        ModelTelemetry::Model { metrics: Ok(_), .. } => 2,
        _ => 0,
    };
    (router_text_lines(snapshot) + sparklines + 2) as u16
}

pub(super) fn host_content_lines(snapshot: &TelemetrySnapshot, sparklines: bool) -> usize {
    let notes = if snapshot.host.notes.is_empty() { 0 } else { 1 };
    // Name, CPU-Balken, RAM, Swap, Load Average (+ Sparkline, Hinweis).
    let base = if sparklines { 6 } else { 5 };
    base + notes
}

pub(super) fn host_full_height(snapshot: &TelemetrySnapshot) -> u16 {
    (host_content_lines(snapshot, true) + 2) as u16
}

pub(super) fn min_thread_panel_height(inner_width: u16, count: usize) -> u16 {
    let width = inner_width as usize;
    let count = count.max(1);
    let gap = 1;
    // Schmalster Balken (1 Zeichen): "T00 " + Balken + " " + "100%".
    let cell_width = 4 + 1 + 1 + 4;
    let columns = ((width + gap) / (cell_width + gap)).max(1);
    let rows = count.div_ceil(columns);
    rows as u16 + 2
}

pub(super) fn threads_panel_height_for_bar_width(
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

pub(super) fn wide_threads_panel_height(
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

pub(super) fn narrow_panel_heights(
    available: u16,
    snapshot: &TelemetrySnapshot,
) -> (u16, u16, u16) {
    let full_router = router_full_height(snapshot);
    let full_host = host_full_height(snapshot);
    let full_total = full_router + full_host + GPU_FULL_HEIGHT;
    let compact_router = (router_text_lines(snapshot) as u16 + 2).max(5);
    let compact_host = ((host_content_lines(snapshot, false) + 2) as u16).max(6);
    let compact_total = compact_router + compact_host + GPU_COMPACT_HEIGHT;
    if available >= full_total {
        return (full_router, GPU_FULL_HEIGHT, full_host);
    }
    if available >= compact_total {
        return (compact_router, GPU_COMPACT_HEIGHT, compact_host);
    }

    let mut deficit = compact_total - available;
    let mut router_height = compact_router;
    let shrink = deficit.min(router_height.saturating_sub(5));
    router_height -= shrink;
    deficit -= shrink;
    let mut host_height = compact_host;
    let shrink = deficit.min(host_height.saturating_sub(6));
    host_height -= shrink;
    deficit -= shrink;
    let mut gpu_height = GPU_COMPACT_HEIGHT;
    let shrink = deficit.min(gpu_height.saturating_sub(5));
    gpu_height -= shrink;
    deficit -= shrink;
    if deficit > 0 {
        let shrink = deficit.min(router_height.saturating_sub(3));
        router_height -= shrink;
        deficit -= shrink;
    }
    if deficit > 0 {
        let shrink = deficit.min(host_height.saturating_sub(3));
        host_height -= shrink;
        deficit -= shrink;
    }
    if deficit > 0 {
        gpu_height = gpu_height.saturating_sub(deficit.min(gpu_height.saturating_sub(3)));
    }
    (router_height, gpu_height, host_height)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ThreadGridLayout {
    pub(super) columns: usize,
    pub(super) rows: usize,
    pub(super) bar_width: usize,
    pub(super) gap: usize,
}

pub(super) fn cpu_thread_grid_layout(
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

pub(super) fn draw_cpu_threads_panel(frame: &mut Frame, area: Rect, threads: &[Option<f64>]) {
    let block = telemetry_panel(format!(" CPU-Threads · {} ", threads.len()), Color::Blue);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    if threads.is_empty() {
        frame.render_widget(
            Paragraph::new("CPU-Threads nicht verfügbar").style(Style::new().fg(Color::Gray)),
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
                spans.push(Span::styled(
                    format!("T{index:02} "),
                    Style::new().fg(Color::Gray),
                ));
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
                spans.push(Span::styled(
                    "░".repeat(bar_width - filled),
                    Style::new().fg(Color::DarkGray),
                ));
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

pub(super) fn telemetry_slot_line_count(snapshot: &TelemetrySnapshot) -> usize {
    match &snapshot.model {
        ModelTelemetry::Model {
            slots: Ok(slots), ..
        } => slots.len().max(1),
        _ => 1,
    }
}

pub(super) fn draw_router_panel(
    frame: &mut Frame,
    area: Rect,
    snapshot: &TelemetrySnapshot,
    state: &TuiState,
) {
    let block = telemetry_panel(" Modell / Router ".to_owned(), Color::Cyan);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    match &snapshot.model {
        ModelTelemetry::NoModel => {
            lines.push(Line::from(Span::styled(
                "Kein Modell geladen.",
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            )));
        }
        ModelTelemetry::MultipleModels(ids) => {
            lines.push(Line::from(vec![
                Span::styled(
                    "Mehrere Modelle aktiv: ",
                    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                ),
                Span::styled(ids.join(", "), Style::new().fg(Color::Yellow)),
            ]));
            lines.push(Line::from(Span::styled(
                "Router-Metriken werden nicht abgefragt.",
                Style::new().fg(Color::Gray),
            )));
        }
        ModelTelemetry::Model {
            id,
            state,
            runtime_seconds,
            metrics,
            slots: _,
        } => {
            let state_color = match state {
                ModelState::Loaded => Color::Green,
                ModelState::Loading => Color::Yellow,
                ModelState::Sleeping => Color::Blue,
                _ => Color::Gray,
            };
            let runtime = runtime_seconds
                .map(format_duration)
                .unwrap_or_else(|| "unbekannt".to_owned());
            lines.push(Line::from(vec![
                Span::styled(
                    id.clone(),
                    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    format!("[{}]", state.as_str()),
                    Style::new().fg(state_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  ·  Laufzeit: {runtime}"),
                    Style::new().fg(Color::Gray),
                ),
            ]));

            match metrics {
                Ok(metrics) => {
                    lines.push(Line::from(vec![
                        Span::styled("Anfragen  ", Style::new().fg(Color::Gray)),
                        Span::styled(
                            format!("{} aktiv", format_opt_u64(metrics.requests_processing)),
                            Style::new().fg(Color::Yellow),
                        ),
                        Span::raw(" · "),
                        Span::styled(
                            format!("{} wartend", format_opt_u64(metrics.requests_deferred)),
                            Style::new().fg(Color::Yellow),
                        ),
                        Span::raw(" · Busy/Decode "),
                        Span::styled(
                            format_opt_f64(metrics.busy_slots_per_decode, 2, ""),
                            Style::new().fg(Color::Cyan),
                        ),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("Ø-Durchsatz ", Style::new().fg(Color::Gray)),
                        Span::raw("Prompt "),
                        Span::styled(
                            format_opt_f64(
                                metrics.cumulative_prompt_tokens_per_second(),
                                1,
                                "tok/s",
                            ),
                            Style::new().fg(Color::Cyan),
                        ),
                        Span::raw(" · Generierung "),
                        Span::styled(
                            format_opt_f64(
                                metrics.cumulative_predicted_tokens_per_second(),
                                1,
                                "tok/s",
                            ),
                            Style::new().fg(Color::Green),
                        ),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("Tokens    ", Style::new().fg(Color::Gray)),
                        Span::raw(format!(
                            "Prompt {} · Cache {} · Generiert {}",
                            format_opt_u64(metrics.prompt_tokens_total),
                            format_opt_u64(metrics.prompt_tokens_cached_total),
                            format_opt_u64(metrics.predicted_tokens_total),
                        )),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("          ", Style::new().fg(Color::Gray)),
                        Span::raw(format!(
                            "Decode {} · Max. Sequenz {}",
                            format_opt_u64(metrics.decode_total),
                            format_opt_u64(metrics.max_sequence_tokens),
                        )),
                    ]));
                }
                Err(error) => {
                    lines.push(
                        Line::from(format!("Router-Metriken: nicht verfügbar: {error}"))
                            .style(Style::new().fg(Color::Red)),
                    );
                }
            }
        }
    }

    let line_count = lines.len() as u16;
    let text_height = line_count.min(inner.height);
    let graph_height = inner.height.saturating_sub(text_height);
    let text_area = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: text_height,
    };
    frame.render_widget(Paragraph::new(lines), text_area);

    let mut y = inner.y + text_height;
    if graph_height >= 2 {
        draw_inline_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            "Prompt tok/s ",
            &state.telemetry_prompt_history,
            Color::Cyan,
            10,
        );
        y += 1;
        draw_inline_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            "Generierung tok/s ",
            &state.telemetry_gen_history,
            Color::Green,
            10,
        );
    } else if graph_height == 1 {
        draw_inline_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            "Generierung tok/s ",
            &state.telemetry_gen_history,
            Color::Green,
            10,
        );
    }
}

pub(super) fn draw_inline_sparkline(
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
        frame.render_widget(
            Paragraph::new(label.to_owned()).style(Style::new().fg(Color::Gray)),
            area,
        );
        return;
    }
    let [label_area, graph_area] =
        Layout::horizontal([Constraint::Length(label_width), Constraint::Min(1)]).areas(area);
    frame.render_widget(
        Paragraph::new(label.to_owned()).style(Style::new().fg(Color::Gray)),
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
            .absent_value_style(Style::new().fg(Color::DarkGray))
            .style(Style::new().fg(color)),
        graph_area,
    );
}

pub(super) fn draw_percent_gauge(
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
            .label(Line::from(Span::styled(
                label,
                Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
            )))
            .filled_symbol("█")
            .unfilled_symbol("░")
            .filled_style(Style::new().fg(gauge_color))
            .unfilled_style(Style::new().fg(Color::Gray))
            .style(Style::new().fg(Color::White)),
        area,
    );
}

pub(super) fn draw_host_panel(
    frame: &mut Frame,
    area: Rect,
    snapshot: &TelemetrySnapshot,
    state: &TuiState,
) {
    let host = &snapshot.host;
    let block = telemetry_panel(" CPU ".to_owned(), Color::Blue);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let cpu_spark_height = host_sparkline_height(inner.height, !host.notes.is_empty());
    let mut y = inner.y;
    let mut remaining = inner.height;

    if remaining > 0 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                host.cpu_name.as_deref().unwrap_or("–").to_owned(),
                Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD),
            ))),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("CPU  {}", format_opt_f64(host.cpu_percent, 1, "%")),
            host.cpu_percent,
            Color::Cyan,
        );
        y += 1;
        remaining -= 1;
    }
    if cpu_spark_height > 0 && remaining >= cpu_spark_height {
        draw_history_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: cpu_spark_height,
            },
            &state.telemetry_cpu_history,
            Color::Cyan,
        );
        y += cpu_spark_height;
        remaining -= cpu_spark_height;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("RAM  {}", format_memory(host.memory.as_ref())),
            host.memory.as_ref().and_then(MemoryTelemetry::percent),
            Color::Cyan,
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("Swap {}", format_memory(host.swap.as_ref())),
            host.swap.as_ref().and_then(MemoryTelemetry::percent),
            Color::Cyan,
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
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
                Span::styled("Load Average  ", Style::new().fg(Color::Gray)),
                Span::styled(load, Style::new().fg(Color::White)),
                Span::styled(notes, Style::new().fg(Color::Gray)),
            ]))
            .wrap(Wrap { trim: false }),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: remaining,
            },
        );
    }
}

pub(super) const PERCENT_SPARKLINE_MAX: u64 = 100;

pub(super) fn sparkline_ceiling(history: &[Option<u64>], min_max: u64) -> u64 {
    history
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(0)
        .max(min_max)
}

pub(super) fn draw_history_sparkline(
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
            .absent_value_style(Style::new().fg(Color::DarkGray))
            .style(Style::new().fg(color)),
        area,
    );
}

pub(super) fn gpu_sparkline_height(inner_height: u16) -> u16 {
    // Feste Textzeilen: Name, GPU-Balken, VRAM-Balken, Temp./Leistung/Takt.
    const FIXED_LINES: u16 = 4;
    inner_height.saturating_sub(FIXED_LINES)
}

pub(super) fn host_sparkline_height(inner_height: u16, has_notes: bool) -> u16 {
    // Feste Textzeilen: Name, CPU-Balken, RAM-Balken, Swap, Load Average (+ Hinweis).
    let fixed_lines = 5 + u16::from(has_notes);
    inner_height.saturating_sub(fixed_lines)
}

pub(super) fn draw_gpu_panel(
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
            Paragraph::new("nicht verfügbar").style(Style::new().fg(Color::Gray)),
            inner,
        );
        return;
    };

    let gpu_spark_height = gpu_sparkline_height(inner.height);

    let mut y = inner.y;
    let mut remaining = inner.height;

    if remaining > 0 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                gpu.name.clone(),
                Style::new().fg(Color::Magenta).add_modifier(Modifier::BOLD),
            ))),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("GPU  {}", format_opt_f64(gpu.utilization_percent, 1, "%")),
            gpu.utilization_percent,
            Color::Magenta,
        );
        y += 1;
        remaining -= 1;
    }
    if gpu_spark_height > 0 && remaining >= gpu_spark_height {
        draw_history_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: gpu_spark_height,
            },
            &state.telemetry_gpu_history,
            Color::Magenta,
        );
        y += gpu_spark_height;
        remaining -= gpu_spark_height;
    }
    if remaining > 0 {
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
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("VRAM {vram}"),
            vram_percent,
            Color::Magenta,
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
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
            Span::styled(format!("{temp_label} "), Style::new().fg(Color::Gray)),
            Span::styled(temp_text, Style::new().fg(temp_color)),
            Span::styled(" · ", Style::new().fg(Color::Gray)),
            Span::styled(format!("{power_label} "), Style::new().fg(Color::Gray)),
            Span::styled(power_text, Style::new().fg(Color::White)),
            Span::styled(" · ", Style::new().fg(Color::Gray)),
            Span::styled("Takt ", Style::new().fg(Color::Gray)),
            Span::styled(clock_text, Style::new().fg(Color::White)),
        ]);
        frame.render_widget(
            Paragraph::new(line),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
        );
    }
}

pub(super) fn draw_slots_panel(frame: &mut Frame, area: Rect, snapshot: &TelemetrySnapshot) {
    let title = match &snapshot.model {
        ModelTelemetry::Model {
            slots: Ok(slots), ..
        } => {
            let active = slots.iter().filter(|slot| slot.is_processing).count();
            format!(" Slots · {active}/{} aktiv ", slots.len())
        }
        _ => " Slots ".to_owned(),
    };
    let block = telemetry_panel(title, Color::Green);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    match &snapshot.model {
        ModelTelemetry::NoModel => {
            lines.push(Line::from(Span::styled(
                "Kein Modell geladen.",
                Style::new().fg(Color::Gray),
            )));
        }
        ModelTelemetry::MultipleModels(_) => {
            lines.push(Line::from(Span::styled(
                "Mehrere Modelle aktiv; Slots werden nicht abgefragt.",
                Style::new().fg(Color::Yellow),
            )));
        }
        ModelTelemetry::Model { slots, .. } => match slots {
            Ok(slots) => {
                if slots.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "Keine Slots gemeldet.",
                        Style::new().fg(Color::Gray),
                    )));
                }
                let compact = inner.width < 72;
                let decoded_label = if compact { "Gen." } else { "Generiert" };
                let max_bar_width: usize = if compact { 6 } else { 12 };
                for slot in slots {
                    let status_color = if slot.is_processing {
                        Color::Green
                    } else {
                        Color::Gray
                    };
                    let status_text = if slot.is_processing { "aktiv" } else { "frei" };
                    let dot = if slot.is_processing { "●" } else { "○" };
                    let context = match (slot.n_prompt_tokens, slot.n_ctx) {
                        (Some(used), Some(total)) => format!("{used}/{total}"),
                        _ => format!(
                            "{}/{}",
                            format_opt_u64(slot.n_prompt_tokens),
                            format_opt_u64(slot.n_ctx)
                        ),
                    };
                    let decoded = format_opt_u64(slot.n_decoded);
                    let slot_label = format!("Slot {} ", slot.id);
                    let fixed_width = 2
                        + slot_label.chars().count()
                        + 5
                        + " Kontext ".chars().count()
                        + 2
                        + 1
                        + context.chars().count()
                        + 1
                        + decoded_label.chars().count()
                        + 1
                        + decoded.chars().count();
                    let available_bar_width =
                        (inner.width as usize).saturating_sub(fixed_width) / 2;
                    let bar_width = max_bar_width.min(available_bar_width);
                    let filled = match (slot.n_prompt_tokens, slot.n_ctx) {
                        (Some(used), Some(total)) if total > 0 => {
                            let ratio = used.min(total) as f64 / total as f64;
                            (ratio * bar_width as f64).round() as usize
                        }
                        _ => 0,
                    }
                    .min(bar_width);
                    let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled));
                    lines.push(Line::from(vec![
                        Span::styled(dot, Style::new().fg(status_color)),
                        Span::raw(" "),
                        Span::styled(
                            slot_label,
                            Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!("{status_text:<5}"), Style::new().fg(status_color)),
                        Span::raw(" Kontext "),
                        Span::styled(bar, Style::new().fg(status_color)),
                        Span::raw(format!(" {context} {decoded_label} {decoded}")),
                    ]));
                }
            }
            Err(error) => {
                lines.push(
                    Line::from(format!("Slots: nicht verfügbar: {error}"))
                        .style(Style::new().fg(Color::Red)),
                );
            }
        },
    }

    frame.render_widget(Paragraph::new(lines), inner);
}
