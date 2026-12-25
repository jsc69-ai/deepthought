//! Zeichnen des Hauptfensters.

use super::*;

/// Hinweise zur Modellliste; der längste Text der Fußzeile bestimmt deren Höhe.
pub(in crate::tui) const MODELS_HINTS: &str = "↑/↓/Maus: Modell   Enter/Klick: Laden/Wechseln   u: Entladen   x: Löschen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   b: Benchmark   q: Beenden";

/// Darf nicht mehr Zeilen brauchen als [`MODELS_HINTS`].
pub(in crate::tui) const LLAMA_HINTS: &str = "↑/↓: Wahl   Enter: Ändern   n: Neu   v: [*]/Modell   Entf: Entfernen   Tab: Fokus   r: Neu laden   t: Telemetrie   d: Download   b: Benchmark   q: Beenden";

pub(in crate::tui) fn draw_main_view(
    frame: &mut Frame,
    area: Rect,
    state: &mut TuiState,
    router_url: &str,
) {
    let layout = UiLayout::compute(area, state);

    let title = Line::from(vec![
        Span::styled("DeepThought", theme::accent_bold()),
        Span::styled(format!("  {router_url}"), theme::muted()),
    ]);
    let label = state.status_label();
    if title.width() + label.chars().count() < usize::from(area.width) {
        frame.render_widget(
            Paragraph::new(styled_line(label, theme::muted())).alignment(Alignment::Right),
            layout.header_area,
        );
    }
    frame.render_widget(title, layout.header_area);

    let status_line = state.status_line();
    let status_style = if state.status_error.is_some() {
        theme::error_bold()
    } else if status_line.starts_with('●') {
        theme::success_bold()
    } else {
        theme::text_bold()
    };
    frame.render_widget(
        Paragraph::new(status_line)
            .style(status_style)
            .wrap(Wrap { trim: true }),
        layout.status_area,
    );

    draw_live_strip(frame, layout.live_area, state);
    draw_models(frame, layout.models_area, state);
    draw_vram_panel(frame, layout.vram_area, state);
    draw_actions(frame, layout.actions_area, state);
    draw_selected_model_info(frame, layout.info_area, state);
    draw_llama_params(frame, layout.llama_area, state);
    draw_opencode_params(frame, layout.opencode_area, state);

    let notice_style = match state.notice.as_ref().map(|notice| notice.kind) {
        Some(NoticeKind::Error) => theme::error_bold(),
        Some(NoticeKind::Success) => theme::success(),
        Some(NoticeKind::Info) => Style::new(),
        None => theme::muted(),
    };
    frame.render_widget(
        Paragraph::new(state.notice_line())
            .style(notice_style)
            .wrap(Wrap { trim: true }),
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
    } else if let Some(edit) = &state.edit {
        if edit.choices.is_empty() {
            "Text eingeben   ←/→: Erklärung   Enter: Bestätigen   Esc: Abbrechen"
        } else {
            "↑/↓: Wert wählen oder Text eingeben   ←/→: Erklärung   Enter: Bestätigen   Esc: Abbrechen"
        }
    } else if let Some(edit) = &state.config_confirm {
        if edit.change == ConfigChange::Remove {
            "Klick auf Schaltfläche oder y: Entfernen   n/Esc: Abbrechen"
        } else {
            "Klick auf Schaltfläche oder y/Enter: Schreiben   n/Esc: Abbrechen"
        }
    } else if state.param_move.is_some() {
        "Klick auf Schaltfläche oder y: Verschieben   n/Esc: Abbrechen"
    } else if state.picker.is_some() {
        "Tippen: Suchen   ↑/↓: Auswählen   ←/→: Erklärung   Enter: Weiter   Esc: Abbrechen"
    } else {
        match state.focus {
            Focus::Models => MODELS_HINTS,
            Focus::LoadButton => {
                "Enter/Klick: Laden/Wechseln   →: Entladen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   b: Benchmark   q: Beenden"
            }
            Focus::UnloadButton => {
                "Enter/Klick: Entladen   ←: Laden/Wechseln   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   b: Benchmark   q: Beenden"
            }
            Focus::LlamaParams => LLAMA_HINTS,
            Focus::OpencodeParams => {
                "↑/↓/Maus: Parameter   Enter: Bearbeiten   n: Neu   Entf: Entfernen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   d: Download   b: Benchmark   q: Beenden"
            }
        }
    };
    let footer = hint_lines(footer, layout.footer_area.width as usize);
    draw_footer(frame, layout.footer_area, footer);

    if let Some(model_id) = &state.deleting {
        draw_deleting_popup(frame, area, model_id, state.mode);
    } else if let Some(plan) = &state.delete_confirm {
        draw_delete_popup(frame, area, plan, state.mode);
    } else if let Some(dialog) = &state.confirm {
        draw_confirm_popup(frame, area, dialog);
    } else if let Some(edit) = &mut state.edit {
        draw_config_edit_popup(frame, area, edit, state.mode);
    } else if let Some(confirm) = &state.config_confirm {
        draw_config_confirm_popup(frame, area, confirm, state);
    } else if let Some(request) = &state.param_move {
        draw_move_popup(frame, area, request, state);
    } else {
        draw_param_picker(frame, area, state);
    }
}

pub(in crate::tui) fn draw_models(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let models = state
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.models.clone())
        .unwrap_or_default();
    let focused = state.focus == Focus::Models;
    let block = panel_block()
        .title(styled_line(
            format!(" Modelle ({}) · ● geladen ", models.len()),
            theme::accent_bold(),
        ))
        .border_style(theme::border(focused));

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

    let overflow = models.len() > table_visible_rows(area);
    let columns = SizeColumns::fitting(area, overflow, &models);
    let rows: Vec<Row> = models
        .iter()
        .map(|model| {
            let state_style = model_state_style(&model.state, model.failed);
            let marker = if model.state.is_loaded() {
                Cell::from("●").style(theme::success_bold())
            } else {
                Cell::from(" ")
            };
            let size = state
                .config
                .needs
                .get(&model.id)
                .filter(|_| columns.size > 0)
                .map_or_else(String::new, |need| format_bytes(need.file_bytes));
            Row::new(vec![
                marker,
                Cell::from(sanitize_cell(&model.id)),
                Cell::from(model.state.as_str().to_owned()).style(state_style),
                Cell::from(size),
            ])
        })
        .collect();

    let header = Row::new(vec![
        Cell::from(" "),
        Cell::from("ID"),
        Cell::from("Zustand"),
        Cell::from(if columns.size > 0 { "Größe" } else { "" }),
        Cell::from(match columns.share {
            0 => "",
            PERCENT_WIDTH => "VRAM",
            _ => "VRAM-Bedarf",
        }),
    ])
    .style(theme::muted());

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
            Constraint::Length(STATE_WIDTH),
            Constraint::Length(columns.size),
            Constraint::Length(columns.share),
        ],
    )
    .header(header)
    .block(block)
    .column_spacing(1)
    .highlight_symbol("> ")
    .highlight_spacing(HighlightSpacing::Always)
    .row_highlight_style(focused_table_style(focused));

    frame.render_stateful_widget(table, area, &mut state.table_state);
    draw_vram_shares(frame, area, overflow, columns, &models, state);
    draw_table_scrollbar(frame, area, models.len(), state.table_state.offset());
}

const STATE_WIDTH: u16 = 10;
const SIZE_WIDTH: u16 = 9;
/// „≥100 %“ und davor ein Balken.
const PERCENT_WIDTH: u16 = 6;
const SHARE_WIDTH: u16 = PERCENT_WIDTH + 11;

/// Breite der Zusatzspalten; 0 blendet eine Spalte aus.
#[derive(Debug, Clone, Copy)]
struct SizeColumns {
    size: u16,
    share: u16,
}

impl SizeColumns {
    /// Zeigt nur, was neben der längsten Model-ID noch Platz hat.
    fn fitting(area: Rect, overflow: bool, models: &[ModelEntry]) -> Self {
        let id_width = models
            .iter()
            .map(|model| model.id.chars().count() as u16)
            .max()
            .unwrap_or(0);
        // Rahmen, Auswahlzeichen, Punkt, Zustand und vier Zwischenräume.
        let used = 2 + 2 + 1 + STATE_WIDTH + 4 + u16::from(overflow) + id_width;
        let free = area.width.saturating_sub(used);
        let share = [SHARE_WIDTH, PERCENT_WIDTH]
            .into_iter()
            .find(|width| *width <= free)
            .unwrap_or(0);
        let size = if share + SIZE_WIDTH <= free {
            SIZE_WIDTH
        } else {
            0
        };
        Self { size, share }
    }
}

/// Zeichnet den VRAM-Bedarf über die fertige Tabelle, damit die Auswahlfarbe
/// die Balken nicht überdeckt.
fn draw_vram_shares(
    frame: &mut Frame,
    area: Rect,
    overflow: bool,
    columns: SizeColumns,
    models: &[ModelEntry],
    state: &TuiState,
) {
    if columns.share == 0 {
        return;
    }
    let x = area.right() - 1 - u16::from(overflow) - columns.share;
    let visible = models
        .iter()
        .skip(state.table_state.offset())
        .take(table_visible_rows(area));
    for (y, model) in (area.y + 2..).zip(visible) {
        let Some(share) = state.vram_share(&model.id) else {
            continue;
        };
        let bar_width = columns.share - PERCENT_WIDTH;
        if bar_width > 0 {
            let bar = Rect::new(x, y, bar_width - 1, 1);
            let colors = (Color::Green, share.color());
            draw_meter(frame, bar, share.ratio(), colors, state.colors);
        }
        frame.render_widget(
            Paragraph::new(share.percent_label())
                .style(theme::bold().fg(share.color()))
                .alignment(Alignment::Right),
            Rect::new(x + bar_width, y, PERCENT_WIDTH, 1),
        );
    }
}

pub(in crate::tui) fn draw_actions(frame: &mut Frame, area: Rect, state: &TuiState) {
    let (load, unload) = action_button_rects(area);
    let buttons = [
        (load, Some(Focus::LoadButton), theme::chip()),
        (unload, Some(Focus::UnloadButton), theme::chip()),
        (delete_button_rect(area), None, theme::error()),
    ];
    for ((rect, focus, style), label) in buttons.into_iter().zip(ACTION_LABELS) {
        let focused = focus == Some(state.focus);
        let style = if focused { theme::button() } else { style };
        frame.render_widget(Paragraph::new(format!("[ {label} ]")).style(style), rect);
        if focused {
            let marker = Rect::new(rect.x - 1, rect.y, 1, 1);
            frame.render_widget(styled_line(">", theme::warning_bold()), marker);
        }
    }
}

pub(in crate::tui) fn draw_selected_model_info(frame: &mut Frame, area: Rect, state: &TuiState) {
    let model = state.selected_model().cloned();
    let title = match &model {
        Some(model) => format!(" Info · {} ", sanitize_cell(&model.id)),
        None => " Info ".to_owned(),
    };
    let block = panel_block()
        .title(styled_line(title, theme::bold().fg(Color::Magenta)))
        .border_style(theme::border(false));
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
    let mut condition = labeled_line("Zustand: ", model.state.as_str().to_owned(), state_style);
    if let Some(problem) = model_problem(&model) {
        condition.push_span(Span::styled(format!(" · {problem}"), theme::error()));
    }
    let need = match state.vram_share(&model.id) {
        Some(share) => labeled_line("VRAM: ", share.describe(), Style::new().fg(share.color())),
        None => labeled_line("VRAM: ", "Bedarf unbekannt", theme::muted()),
    };
    let lines = vec![condition, Line::from(format!("Aliase: {aliases}")), need];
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

fn model_problem(model: &ModelEntry) -> Option<String> {
    if model.failed {
        Some(match model.exit_code {
            Some(code) => format!("fehlgeschlagen (exit_code {code})"),
            None => "fehlgeschlagen".to_owned(),
        })
    } else if matches!(model.state, ModelState::Unknown(_)) {
        Some("unbekannter Zustand".to_owned())
    } else {
        None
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
    let block = panel_block()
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
