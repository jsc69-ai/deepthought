//! Darstellung des Hauptfensters und der allgemeinen Dialoge.

use super::*;

pub(super) fn draw_popup_buttons(
    frame: &mut Frame,
    popup: Rect,
    confirm_label: &str,
    cancel_label: &str,
) {
    let (confirm_rect, cancel_rect) = popup_button_rects(popup, confirm_label, cancel_label);
    let style = Style::new()
        .fg(Color::Black)
        .bg(Color::Yellow)
        .add_modifier(Modifier::BOLD);
    frame.render_widget(
        Paragraph::new(format!("[ {confirm_label} ]")).style(style),
        confirm_rect,
    );
    frame.render_widget(
        Paragraph::new(format!("[ {cancel_label} ]")).style(style),
        cancel_rect,
    );
}

pub(super) fn draw_dialog_popup<'a>(
    frame: &mut Frame,
    popup: Rect,
    title: &str,
    content: Vec<Line<'a>>,
    confirm_label: &str,
    cancel_label: &str,
) {
    frame.render_widget(Clear, popup);
    let block = Block::bordered()
        .title(format!(" {title} "))
        .border_style(Style::new().fg(Color::Yellow));
    frame.render_widget(block, popup);
    let inner = popup_inner(popup);
    let content_area = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(1),
    );
    frame.render_widget(
        Paragraph::new(content).wrap(Wrap { trim: true }),
        content_area,
    );
    draw_popup_buttons(frame, popup, confirm_label, cancel_label);
}

pub(super) fn draw(frame: &mut Frame, state: &mut TuiState, router_url: &str) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let mut text = format!(
            "Terminal zu klein (benötigt mindestens {MIN_WIDTH}x{MIN_HEIGHT}, aktuell {}x{}).",
            area.width, area.height
        );
        if state.active_operation.is_some() {
            text.push_str(" Vorgang läuft; Terminal nicht schließen.");
        } else {
            text.push_str(" Bitte Fenster vergrößern; q beendet.");
        }
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: true })
                .alignment(Alignment::Center)
                .style(Style::new().add_modifier(Modifier::BOLD)),
            area,
        );
        return;
    }

    state.last_area = area;
    state.active_screen().draw(frame, area, state, router_url);
}

pub(super) fn draw_main_view(
    frame: &mut Frame,
    area: Rect,
    state: &mut TuiState,
    router_url: &str,
) {
    let layout = UiLayout::compute(area, state);
    let notice_text = state
        .notice
        .as_ref()
        .map(|notice| notice.text.clone())
        .unwrap_or_else(|| "Bereit.".to_owned());

    let mut header_spans = vec![Span::styled(
        " DeepThought ",
        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
    )];
    if !router_url.is_empty() {
        header_spans.push(Span::raw(format!("· {router_url}")));
    }
    frame.render_widget(Paragraph::new(Line::from(header_spans)), layout.header_area);

    let status_is_error = state.status_error.is_some();
    let status_style = if status_is_error {
        Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)
    } else {
        Style::new()
    };
    let status_border = if status_is_error {
        Style::new().fg(Color::Red)
    } else {
        Style::new().fg(Color::Gray)
    };
    let status_summary = state.status_text();
    let status_label = state.status_label();
    let status_block = Block::bordered()
        .title(format!(" {status_label} "))
        .border_style(status_border);
    frame.render_widget(
        Paragraph::new(status_summary)
            .style(status_style)
            .wrap(Wrap { trim: true })
            .block(status_block),
        layout.status_area,
    );

    draw_models(frame, layout.models_area, state);
    draw_actions(frame, layout.actions_area, state);
    draw_selected_model_info(frame, layout.info_area, state);
    draw_llama_params(frame, layout.llama_area, state);
    draw_opencode_params(frame, layout.opencode_area, state);

    let notice_kind = state.notice.as_ref().map(|notice| notice.kind);
    let (notice_border, notice_style) = match notice_kind {
        Some(NoticeKind::Error) => (
            Style::new().fg(Color::Red),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        Some(NoticeKind::Success) => (Style::new().fg(Color::Green), Style::new().fg(Color::Green)),
        Some(NoticeKind::Info) => (Style::new().fg(Color::Gray), Style::new()),
        None => (Style::new().fg(Color::Gray), Style::new().fg(Color::Gray)),
    };
    let notice_block = Block::bordered()
        .title(" Meldung ")
        .border_style(notice_border);
    frame.render_widget(
        Paragraph::new(notice_text)
            .style(notice_style)
            .wrap(Wrap { trim: true })
            .block(notice_block),
        layout.notice_area,
    );

    let footer = if let Some(active) = &state.active_operation {
        match active.kind {
            OperationKind::Switch => "Wechsel läuft – bitte warten; Terminal nicht schließen.",
            OperationKind::Unload => "Entladen läuft – bitte warten; Terminal nicht schließen.",
        }
    } else if state.delete_confirm.is_some() {
        "Klick auf Schaltfläche oder y/Enter: Endgültig löschen   n/Esc: Abbrechen"
    } else if state.confirm.is_some() {
        "Klick auf Schaltfläche oder y/Enter: Bestätigen   n/Esc: Abbrechen"
    } else if state.edit.is_some() {
        "Text eingeben   Klick auf Schaltfläche oder Enter: Bestätigen   Esc: Abbrechen"
    } else if state.config_confirm.is_some() {
        "Klick auf Schaltfläche oder y/Enter: Schreiben   n/Esc: Abbrechen"
    } else {
        match state.focus {
            Focus::Models => {
                "↑/↓/Maus: Modell   Enter/Klick: Laden/Wechseln   u: Entladen   x: Löschen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   q: Beenden"
            }
            Focus::LoadButton => {
                "Enter/Klick: Laden/Wechseln   ↓: Entladen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   q: Beenden"
            }
            Focus::UnloadButton => {
                "Enter/Klick: Entladen   ↑: Laden/Wechseln   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   q: Beenden"
            }
            Focus::LlamaParams | Focus::OpencodeParams => {
                "↑/↓/Maus: Parameter   Enter/Klick: Bearbeiten   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   q: Beenden"
            }
        }
    };
    frame.render_widget(
        Paragraph::new(footer).style(Style::new().fg(Color::White)),
        layout.footer_area,
    );

    if let Some(active) = &state.active_operation {
        draw_operation_popup(frame, area, active);
    } else if let Some(plan) = &state.delete_confirm {
        draw_delete_popup(frame, area, plan);
    } else if let Some(dialog) = &state.confirm {
        draw_confirm_popup(frame, area, dialog);
    } else if let Some(edit) = &state.edit {
        draw_config_edit_popup(frame, area, edit);
    } else if let Some(confirm) = &state.config_confirm {
        draw_config_confirm_popup(frame, area, confirm);
    }
}

pub(super) fn sanitize_cell(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => output.push('?'),
            character => output.push(character),
        }
    }
    output
}

pub(super) fn model_state_style(state: &ModelState, failed: bool) -> Style {
    match state {
        ModelState::Loaded => Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
        ModelState::Loading | ModelState::Sleeping => Style::new().fg(Color::Yellow),
        ModelState::Unknown(_) => Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        _ if failed => Style::new().fg(Color::Red),
        _ => Style::new().fg(Color::Gray),
    }
}

pub(super) fn model_hint(model: &ModelEntry) -> String {
    if model.failed {
        match model.exit_code {
            Some(code) => format!("fehlgeschlagen (exit_code {code})"),
            None => "fehlgeschlagen".to_owned(),
        }
    } else if matches!(model.state, ModelState::Unknown(_)) {
        "unbekannter Zustand".to_owned()
    } else if model.state.is_active() {
        if model.state.is_loaded() {
            "geladen".to_owned()
        } else {
            "aktiv".to_owned()
        }
    } else {
        "–".to_owned()
    }
}

pub(super) fn focused_table_style(focused: bool) -> Style {
    if focused {
        Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        Style::new()
    }
}

pub(super) fn table_visible_rows(area: Rect) -> usize {
    usize::from(area.height.saturating_sub(3))
}

pub(super) fn scrollbar_area_for_list(area: Rect, total: usize) -> Option<Rect> {
    let viewport = table_visible_rows(area);
    if viewport == 0 || total <= viewport || area.width < 3 {
        return None;
    }
    Some(Rect::new(
        area.x + area.width - 2,
        area.y + 2,
        1,
        area.height.saturating_sub(3),
    ))
}

pub(super) fn scrollbar_thumb_bounds(
    track_len: usize,
    viewport: usize,
    total: usize,
    offset: usize,
) -> (usize, usize) {
    if track_len == 0 {
        return (0, 0);
    }
    let max_position = total.saturating_sub(1);
    let start_position = offset.min(max_position);
    let max_viewport_position = max_position.saturating_add(viewport);
    if max_viewport_position == 0 {
        return (0, track_len);
    }
    let thumb_len = ((viewport.saturating_mul(track_len) + max_viewport_position / 2)
        / max_viewport_position)
        .clamp(1, track_len);
    let thumb_start = ((start_position.saturating_mul(track_len) + max_viewport_position / 2)
        / max_viewport_position)
        .min(track_len - thumb_len);
    (thumb_start, thumb_len)
}

pub(super) fn scrollbar_offset_for_thumb_start(
    track_len: usize,
    thumb_len: usize,
    max_offset: usize,
    thumb_start: usize,
) -> usize {
    let max_thumb_start = track_len.saturating_sub(thumb_len);
    if max_thumb_start == 0 {
        return 0;
    }
    let thumb_start = thumb_start.min(max_thumb_start);
    (thumb_start
        .saturating_mul(max_offset)
        .saturating_add(max_thumb_start / 2)
        / max_thumb_start)
        .min(max_offset)
}

pub(super) fn draw_table_scrollbar(frame: &mut Frame, area: Rect, total: usize, offset: usize) {
    let Some(scrollbar_area) = scrollbar_area_for_list(area, total) else {
        return;
    };
    let viewport = table_visible_rows(area);
    let mut scrollbar_state = ScrollbarState::new(total)
        .position(offset)
        .viewport_content_length(viewport);
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .thumb_symbol("█")
        .track_symbol(Some("│"))
        .thumb_style(Style::new().fg(Color::White).add_modifier(Modifier::BOLD))
        .track_style(Style::new().fg(Color::Gray));
    frame.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
}

pub(super) fn draw_models(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let models = state
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.models.clone())
        .unwrap_or_default();
    let focused = state.focus == Focus::Models;
    let border = if focused {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new().fg(Color::Gray)
    };
    let block = Block::bordered()
        .title(format!(" Modelle ({}) · ● geladen ", models.len()))
        .border_style(border);

    if models.is_empty() {
        let message = match &state.status_error {
            Some(_) => "Kein Bestand verfügbar; Status unbekannt.",
            None if state.snapshot.is_none() => "Bestand wird geladen ...",
            None => "Keine Modelle im Bestand.",
        };
        frame.render_widget(
            Paragraph::new(message)
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let rows: Vec<Row> = models
        .iter()
        .map(|model| {
            let state_style = model_state_style(&model.state, model.failed);
            let marker = if model.state.is_loaded() {
                Cell::from("●").style(Style::new().fg(Color::Green).add_modifier(Modifier::BOLD))
            } else {
                Cell::from(" ")
            };
            Row::new(vec![
                marker,
                Cell::from(sanitize_cell(&model.id)),
                Cell::from(model.state.as_str().to_owned()).style(state_style),
            ])
        })
        .collect();

    let header = Row::new(vec![
        Cell::from(" "),
        Cell::from("ID"),
        Cell::from("Zustand"),
    ])
    .style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD));

    let overflow = models.len() > table_visible_rows(area);
    let block = if overflow {
        block.padding(Padding::right(1))
    } else {
        block
    };
    let table = Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Fill(3),
            Constraint::Length(10),
        ],
    )
    .header(header)
    .block(block)
    .column_spacing(1)
    .highlight_symbol("> ")
    .highlight_spacing(HighlightSpacing::Always)
    .row_highlight_style(focused_table_style(focused));

    frame.render_stateful_widget(table, area, &mut state.table_state);
    draw_table_scrollbar(frame, area, models.len(), state.table_state.offset());
}

pub(super) fn draw_actions(frame: &mut Frame, area: Rect, state: &TuiState) {
    let focused = matches!(state.focus, Focus::LoadButton | Focus::UnloadButton);
    let border = if focused {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new().fg(Color::Gray)
    };
    let block = Block::bordered().title(" Aktionen ").border_style(border);
    let load_focused = state.focus == Focus::LoadButton;
    let unload_focused = state.focus == Focus::UnloadButton;
    let button_style = |focused: bool| {
        if focused {
            Style::new()
                .fg(Color::Yellow)
                .add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::new()
        }
    };
    let marker_style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
    let load_line = Line::from(vec![
        Span::styled(if load_focused { "> " } else { "  " }, marker_style),
        Span::styled("[ Laden/Wechseln ]", button_style(load_focused)),
    ]);
    let unload_line = Line::from(vec![
        Span::styled(if unload_focused { "> " } else { "  " }, marker_style),
        Span::styled("[ Entladen ]", button_style(unload_focused)),
    ]);
    let delete_line = Line::from(vec![
        Span::raw("  "),
        Span::styled("[ Löschen (x) ]", Style::new().fg(Color::Red)),
    ]);
    frame.render_widget(
        Paragraph::new(vec![load_line, unload_line, delete_line]).block(block),
        area,
    );
}

pub(super) fn draw_selected_model_info(frame: &mut Frame, area: Rect, state: &TuiState) {
    let model = state.selected_model().cloned();
    let title = match &model {
        Some(model) => format!(" Info · {} ", sanitize_cell(&model.id)),
        None => " Info ".to_owned(),
    };
    let block = Block::bordered()
        .title(title)
        .border_style(Style::new().fg(Color::Gray));
    let Some(model) = model else {
        frame.render_widget(
            Paragraph::new("Kein Modell ausgewählt.")
                .style(Style::new().fg(Color::Gray))
                .block(block),
            area,
        );
        return;
    };
    let state_style = model_state_style(&model.state, model.failed);
    let aliases = if model.aliases.is_empty() {
        "–".to_owned()
    } else {
        sanitize_cell(&model.aliases.join(", "))
    };
    let lines = vec![
        Line::from(vec![
            Span::raw("Zustand: "),
            Span::styled(model.state.as_str().to_owned(), state_style),
        ]),
        Line::from(format!("Aliase: {aliases}")),
        Line::from(format!("Hinweis: {}", model_hint(&model))),
    ];
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        area,
    );
}

pub(super) fn draw_confirm_popup(frame: &mut Frame, area: Rect, dialog: &ConfirmDialog) {
    let popup = confirm_popup_area(area);
    let content = vec![
        Line::from(vec![
            Span::raw("Ziel: "),
            Span::styled(
                dialog.target.clone(),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(format!("Zustand: {}", dialog.target_state.as_str())),
        Line::from(""),
        Line::from(dialog.action_text()),
        Line::from(""),
        Line::from("Erfolg wird nur bei bestätigtem Endzustand gemeldet."),
    ];
    draw_dialog_popup(
        frame,
        popup,
        "Bestätigung",
        content,
        dialog.action.confirm_button_label(),
        CONFIRM_CANCEL_LABEL,
    );
}

pub(super) fn draw_operation_popup(frame: &mut Frame, area: Rect, active: &ActiveOperation) {
    let popup = popup_area(area, 10);
    let elapsed = active.started.elapsed();
    let spinner = ["|", "/", "-", "\\"][(elapsed.as_millis() / 150 % 4) as usize];
    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{spinner} "),
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{} läuft: {}", active.kind.noun(), active.target),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(format!("Phase: {}", active.phase.label())),
        Line::from(format!("Laufzeit: {} s", elapsed.as_secs())),
        Line::from(""),
        Line::from("Erfolg wird nur bei bestätigtem Endzustand gemeldet."),
        Line::from("Bitte warten; Terminal nicht schließen."),
    ];
    let block = Block::bordered()
        .title(match active.kind {
            OperationKind::Switch => " Modellwechsel ",
            OperationKind::Unload => " Entladen ",
        })
        .border_style(Style::new().fg(Color::Cyan));
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        popup,
    );
}

pub(super) fn popup_area(area: Rect, desired_height: u16) -> Rect {
    let width = area.width.saturating_sub(6).clamp(30, 78).min(area.width);
    let height = desired_height.min(area.height);
    area.centered(Constraint::Length(width), Constraint::Length(height))
}

pub(super) fn estimate_wrapped_lines(text: &str, width: usize) -> usize {
    let width = width.max(1);
    text.lines()
        .map(|line| {
            let chars = line.chars().count();
            if chars == 0 { 1 } else { chars.div_ceil(width) }
        })
        .sum::<usize>()
        .max(1)
}
