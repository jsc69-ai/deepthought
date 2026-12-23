//! Zeichnen des Hauptfensters.

use super::*;

/// Hinweise zur Modellliste; der längste Text der Fußzeile bestimmt deren Höhe.
pub(in crate::tui) const MODELS_HINTS: &str = "↑/↓/Maus: Modell   Enter/Klick: Laden/Wechseln   u: Entladen   x: Löschen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   q: Beenden";

pub(in crate::tui) fn draw_main_view(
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

    let mut header_spans = vec![Span::styled(" DeepThought ", theme::accent_bold())];
    if !router_url.is_empty() {
        header_spans.push(Span::raw(format!("· {router_url}")));
    }
    frame.render_widget(Paragraph::new(Line::from(header_spans)), layout.header_area);

    let status_is_error = state.status_error.is_some();
    let status_style = if status_is_error {
        theme::error_bold()
    } else {
        Style::new()
    };
    let status_border = if status_is_error {
        theme::error()
    } else {
        theme::muted()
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
        Some(NoticeKind::Error) => (theme::error(), theme::error_bold()),
        Some(NoticeKind::Success) => (theme::success(), theme::success()),
        Some(NoticeKind::Info) => (theme::muted(), Style::new()),
        None => (theme::muted(), theme::muted()),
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
            OperationKind::Reload => {
                "Modellliste wird neu eingelesen – bitte warten; Terminal nicht schließen."
            }
        }
    } else if state.deleting.is_some() {
        "Löschen läuft – bitte warten; Terminal nicht schließen."
    } else if state.delete_confirm.is_some() {
        "Klick auf Schaltfläche oder y: Endgültig löschen   n/Esc: Abbrechen"
    } else if state.confirm.is_some() {
        "Klick auf Schaltfläche oder y/Enter: Bestätigen   n/Esc: Abbrechen"
    } else if state.edit.is_some() {
        "Text eingeben   Klick auf Schaltfläche oder Enter: Bestätigen   Esc: Abbrechen"
    } else if state.config_confirm.is_some() {
        "Klick auf Schaltfläche oder y/Enter: Schreiben   n/Esc: Abbrechen"
    } else {
        match state.focus {
            Focus::Models => MODELS_HINTS,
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
    let footer = wrap_hints(footer, layout.footer_area.width as usize).join("\n");
    draw_footer(frame, layout.footer_area, footer);

    if let Some(model_id) = &state.deleting {
        draw_deleting_popup(frame, area, model_id, state.mode);
    } else if let Some(plan) = &state.delete_confirm {
        draw_delete_popup(frame, area, plan, state.mode);
    } else if let Some(dialog) = &state.confirm {
        draw_confirm_popup(frame, area, dialog);
    } else if let Some(edit) = &state.edit {
        draw_config_edit_popup(frame, area, edit, state.mode);
    } else if let Some(confirm) = &state.config_confirm {
        draw_config_confirm_popup(frame, area, confirm, state);
    }
}

pub(in crate::tui) fn draw_models(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let models = state
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.models.clone())
        .unwrap_or_default();
    let focused = state.focus == Focus::Models;
    let border = if focused {
        theme::accent()
    } else {
        theme::muted()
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
                .style(theme::muted())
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
                Cell::from("●").style(theme::success_bold())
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
    .style(theme::accent_bold());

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

pub(in crate::tui) fn draw_actions(frame: &mut Frame, area: Rect, state: &TuiState) {
    let focused = matches!(state.focus, Focus::LoadButton | Focus::UnloadButton);
    let border = if focused {
        theme::accent()
    } else {
        theme::muted()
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
    let marker_style = theme::warning_bold();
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
        Span::styled("[ Löschen (x) ]", theme::error()),
    ]);
    frame.render_widget(
        Paragraph::new(vec![load_line, unload_line, delete_line]).block(block),
        area,
    );
}

pub(in crate::tui) fn draw_selected_model_info(frame: &mut Frame, area: Rect, state: &TuiState) {
    let model = state.selected_model().cloned();
    let title = match &model {
        Some(model) => format!(" Info · {} ", sanitize_cell(&model.id)),
        None => " Info ".to_owned(),
    };
    let block = Block::bordered().title(title).border_style(theme::muted());
    let Some(model) = model else {
        frame.render_widget(
            Paragraph::new("Kein Modell ausgewählt.")
                .style(theme::muted())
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
        labeled_line("Zustand: ", model.state.as_str().to_owned(), state_style),
        Line::from(format!("Aliase: {aliases}")),
        Line::from(format!("Hinweis: {}", model_hint(&model))),
    ];
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        area,
    );
}

pub(in crate::tui) fn model_state_style(state: &ModelState, failed: bool) -> Style {
    match state {
        ModelState::Loaded => theme::success_bold(),
        ModelState::Loading | ModelState::Sleeping => theme::warning(),
        ModelState::Unknown(_) => theme::error_bold(),
        _ if failed => theme::error(),
        _ => theme::muted(),
    }
}

pub(in crate::tui) fn model_hint(model: &ModelEntry) -> String {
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

pub(in crate::tui) fn draw_confirm_popup(frame: &mut Frame, area: Rect, dialog: &ConfirmDialog) {
    let popup = confirm_popup_area(area);
    let content = vec![
        labeled_line("Ziel: ", dialog.target.clone(), theme::bold()),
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

pub(in crate::tui) fn draw_operation_popup(
    frame: &mut Frame,
    area: Rect,
    active: &ActiveOperation,
) {
    let popup = popup_area(area, 10);
    let elapsed = active.started.elapsed();
    let spinner = ["|", "/", "-", "\\"][(elapsed.as_millis() / 150 % 4) as usize];
    let lines = vec![
        Line::from(vec![
            Span::styled(format!("{spinner} "), theme::accent_bold()),
            Span::styled(
                format!("{} läuft: {}", active.kind.noun(), active.target),
                theme::bold(),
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
            OperationKind::Reload => " Modellliste ",
        })
        .border_style(theme::accent());
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        popup,
    );
}
