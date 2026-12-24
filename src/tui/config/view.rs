//! Parameterlisten und Bearbeitungsdialoge zeichnen.

use super::*;

/// Eine Zeile der Parameterliste; `value` ist `None`, wenn er verdeckt bleibt.
struct ParamRow {
    label: String,
    value: Option<String>,
}

impl ParamRow {
    fn new(label: String, value: Option<&str>, sensitive: bool) -> Self {
        Self {
            label,
            value: value.filter(|_| !sensitive).map(sanitize_cell),
        }
    }
}

pub(in crate::tui) fn draw_llama_params(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let rows = state
        .llama_entries()
        .iter()
        .map(|entry| {
            let label = if entry.section == "*" {
                format!("[*] {}", entry.key)
            } else {
                entry.key.clone()
            };
            ParamRow::new(label, entry.value.as_deref(), entry.sensitive)
        })
        .collect();
    draw_param_panel(frame, area, state, Focus::LlamaParams, rows);
}

pub(in crate::tui) fn draw_opencode_params(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let model_id = state.selected_model_id().unwrap_or_default().to_owned();
    let rows = state
        .opencode_entries()
        .iter()
        .map(|entry| {
            let label = opencode_param_label(&entry.pointer, &model_id);
            ParamRow::new(label, entry.value.as_deref(), entry.sensitive)
        })
        .collect();
    draw_param_panel(frame, area, state, Focus::OpencodeParams, rows);
}

/// Gemeinsamer Rahmen beider Parameterlisten: Hinweise oder Tabelle mit Scrollbalken.
fn draw_param_panel(
    frame: &mut Frame,
    area: Rect,
    state: &mut TuiState,
    pane: Focus,
    rows: Vec<ParamRow>,
) {
    let llama = pane == Focus::LlamaParams;
    let (name, file_label, file) = if llama {
        ("llama", "models.ini", &state.config.models)
    } else {
        ("OpenCode", "opencode.jsonc", &state.config.opencode)
    };
    let focused = state.focus == pane;
    let border = if focused {
        theme::accent()
    } else if file.path.is_none() || file.error.is_some() {
        theme::warning()
    } else {
        theme::border(false)
    };
    let total = rows.len();
    let block = panel_block()
        .title(styled_line(
            format!(" {name} · {file_label} ({total}) "),
            theme::accent_bold(),
        ))
        .border_style(border);

    // OpenCode-Einträge gehören immer zu einem Modell; llama kennt auch `[*]`.
    let message = if file.path.is_none() {
        Some((
            format!("{file_label} ist in der Tool-Konfiguration nicht konfiguriert."),
            theme::muted(),
        ))
    } else if let Some(error) = &file.error {
        Some((sanitize_cell(error), theme::error_bold()))
    } else if !llama && state.selected_model_id().is_none() {
        Some(("Kein Modell ausgewählt.".to_owned(), theme::muted()))
    } else if rows.is_empty() {
        Some((
            "Keine Parameter für dieses Modell.".to_owned(),
            theme::muted(),
        ))
    } else {
        None
    };
    if let Some((text, style)) = message {
        frame.render_widget(
            Paragraph::new(text)
                .style(style)
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let longest = rows
        .iter()
        .map(|row| row.label.chars().count() as u16)
        .max();
    // Zwei Spalten Abstand zum Wert; lange Namen bekommen höchstens die Hälfte.
    let label_width = (longest.unwrap_or(0).max(9) + 2).min(area.width / 2);
    let rows: Vec<Row> = rows
        .into_iter()
        .map(|row| {
            let value = match row.value {
                Some(value) => Cell::from(value),
                None => Cell::from("<redacted>").style(theme::warning()),
            };
            Row::new(vec![Cell::from(sanitize_cell(&row.label)), value])
        })
        .collect();
    let block = if total > table_visible_rows(area) {
        block.padding(Padding::right(1))
    } else {
        block
    };
    let header = Row::new(vec![Cell::from("Parameter"), Cell::from("Wert")]).style(theme::muted());
    let table = Table::new(rows, [Constraint::Length(label_width), Constraint::Fill(1)])
        .header(header)
        .block(block)
        .column_spacing(1)
        .highlight_symbol("> ")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(focused_table_style(focused));
    let table_state = if llama {
        &mut state.llama_table_state
    } else {
        &mut state.opencode_table_state
    };
    frame.render_stateful_widget(table, area, table_state);
    let offset = table_state.offset();
    draw_table_scrollbar(frame, area, total, offset);
}

pub(in crate::tui) fn draw_config_edit_popup(
    frame: &mut Frame,
    area: Rect,
    dialog: &ConfigEditDialog,
    mode: RunMode,
) {
    let popup = edit_popup_area(area);
    let mut content = vec![
        labeled_line("Datei: ", dialog.kind.label().to_owned(), theme::bold()),
        labeled_line(
            "Eintrag: ",
            sanitize_cell(&dialog.entry.label()),
            theme::bold(),
        ),
        Line::from(""),
        Line::from(vec![
            Span::raw("> "),
            Span::styled(
                format!("{}▏", sanitize_cell(&dialog.input)),
                theme::accent_bold(),
            ),
        ]),
        Line::from(""),
    ];
    if let Some(error) = &dialog.error {
        content.push(styled_line(sanitize_cell(error), theme::error_bold()));
    } else {
        content.push(Line::from(""));
    }
    draw_dialog_popup(
        frame,
        popup,
        &mode.title("Eintrag bearbeiten"),
        content,
        EDIT_CONFIRM_LABEL,
        EDIT_CANCEL_LABEL,
    );
}

pub(in crate::tui) fn draw_config_confirm_popup(
    frame: &mut Frame,
    area: Rect,
    dialog: &ConfigEditDialog,
    state: &TuiState,
) {
    let popup = config_confirm_popup_area(area);
    let new_value = if dialog.input.is_empty() {
        "(leer)".to_owned()
    } else {
        sanitize_cell(&dialog.input)
    };
    let mut content = vec![
        labeled_line("Datei: ", dialog.kind.label().to_owned(), theme::bold()),
        labeled_line(
            "Eintrag: ",
            sanitize_cell(&dialog.entry.label()),
            theme::bold(),
        ),
        Line::from(format!("Bisher: {}", dialog.entry.display_value())),
        labeled_line("Neu: ", new_value, theme::accent_bold()),
        Line::from(""),
        Line::from(
            "Schreiben? Die Datei wird atomar ersetzt; Kommentare und Rechte bleiben erhalten.",
        ),
    ];
    if let Some(warning) = state.unload_warning(dialog) {
        content.push(styled_line(sanitize_cell(&warning), theme::warning()));
    }
    draw_dialog_popup(
        frame,
        popup,
        &state.mode.title("Bestätigung"),
        content,
        CONFIG_CONFIRM_LABEL,
        CONFIG_CONFIRM_CANCEL_LABEL,
    );
}

pub(in crate::tui) fn edit_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

pub(in crate::tui) fn config_confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, 12)
}
