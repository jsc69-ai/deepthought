//! Aufteilung der Telemetrie-Ansicht.

use super::*;

pub(in crate::tui) fn draw_telemetry_view(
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
        draw_too_small(frame, area, text);
        return;
    }

    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);

    let (status_text, status_color) = if state.telemetry_error.is_some() {
        ("● FEHLER", Color::Red)
    } else if state.telemetry.is_some() {
        ("● LIVE", Color::Green)
    } else {
        ("… LÄDT", Color::Yellow)
    };
    draw_view_header(
        frame,
        header_area,
        " Telemetrie ",
        router_url,
        status_text,
        status_color,
    );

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
    draw_footer(frame, footer_area, footer);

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
                Span::styled(" Aktualisierung fehlgeschlagen: ", theme::error_bold()),
                Span::styled(error.clone(), theme::error()),
                Span::styled("  ·  letzter Stand bleibt sichtbar", theme::muted()),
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
                .style(theme::muted())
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

pub(in crate::tui) fn telemetry_panel(title: String, color: Color) -> Block<'static> {
    Block::bordered()
        .title(styled_line(
            title,
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().fg(color))
}

pub(in crate::tui) fn narrow_panel_heights(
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
