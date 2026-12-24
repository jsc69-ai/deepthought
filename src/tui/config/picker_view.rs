//! Auswahl neuer Parameter zeichnen.

use super::*;

pub(super) const PICKER_CONFIRM_LABEL: &str = "Enter: Auswählen";
pub(super) const PICKER_CANCEL_LABEL: &str = "Esc: Abbrechen";

/// Flächen des Auswahlfensters, auch für Klicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) struct PickerLayout {
    pub(in crate::tui) popup: Rect,
    search: Rect,
    pub(in crate::tui) target: Rect,
    pub(in crate::tui) list: Rect,
    pub(in crate::tui) text: Rect,
}

impl PickerLayout {
    pub(in crate::tui) fn compute(area: Rect) -> Self {
        let above = area_above_footer(area);
        let popup = above.centered(
            Constraint::Length(area.width.saturating_sub(4).min(120)),
            Constraint::Length(above.height.min(40)),
        );
        let [search, target, body, _buttons] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(popup_inner(popup));
        let [list, text] = if body.width >= 80 {
            Layout::horizontal([Constraint::Percentage(48), Constraint::Fill(1)]).areas(body)
        } else {
            Layout::vertical([Constraint::Fill(1), Constraint::Fill(1)]).areas(body)
        };
        Self {
            popup,
            search,
            target,
            list,
            text,
        }
    }
}

/// Fläche über den Tastenhinweisen, damit diese sichtbar bleiben.
pub(super) fn area_above_footer(area: Rect) -> Rect {
    let footer = hint_lines(MODELS_HINTS, usize::from(area.width)).len() as u16;
    Rect {
        height: area.height.saturating_sub(footer),
        ..area
    }
}

/// Zeilen, die Bild auf/ab überspringt.
pub(super) fn picker_page(area: Rect, picker: Option<&ParamPicker>) -> u16 {
    if picker.is_none() {
        return 1;
    }
    (table_visible_rows(PickerLayout::compute(area).list) as u16).max(2) - 1
}

pub(in crate::tui) fn draw_param_picker(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    // Kurz herausnehmen: Der Zeichenzustand ändert sich, der Rest wird gelesen.
    let Some(mut picker) = state.picker.take() else {
        return;
    };
    let layout = PickerLayout::compute(area);
    let name = match picker.kind {
        ConfigFileKind::ModelsIni => "llama",
        ConfigFileKind::OpencodeJsonc => "OpenCode",
    };
    frame.render_widget(Clear, layout.popup);
    let title = state.mode.title(&format!("Neuer Parameter · {name}"));
    let block = panel_block()
        .title(styled_line(format!(" {title} "), theme::accent_bold()))
        .border_style(theme::accent());
    frame.render_widget(block, layout.popup);

    let rows = picker.rows();
    draw_picker_head(frame, layout, &picker, &rows);
    draw_picker_list(frame, layout.list, state, &mut picker, &rows);
    draw_picker_text(frame, layout.text, state, &mut picker);
    draw_popup_buttons(
        frame,
        layout.popup,
        PICKER_CONFIRM_LABEL,
        PICKER_CANCEL_LABEL,
    );
    state.picker = Some(picker);
}

fn draw_picker_head(
    frame: &mut Frame,
    layout: PickerLayout,
    picker: &ParamPicker,
    rows: &[PickerRow],
) {
    let query = format!("{}▏", sanitize_cell(&picker.query));
    frame.render_widget(
        labeled_line("Suche: ", query, theme::accent_bold()),
        layout.search,
    );
    let hits = rows
        .iter()
        .filter(|row| matches!(row, PickerRow::Param(_)))
        .count();
    if layout.search.width >= 50 {
        frame.render_widget(
            Paragraph::new(styled_line(
                format!("{hits} von {}", picker.specs.len()),
                theme::muted(),
            ))
            .alignment(Alignment::Right),
            layout.search,
        );
    }
    let model = sanitize_cell(&picker.model_id);
    let target = match (picker.kind, picker.global) {
        (ConfigFileKind::ModelsIni, true) => {
            labeled_line("Gilt für: ", "alle Modelle [*]", theme::warning_bold())
        }
        _ => labeled_line("Gilt für: ", model, theme::bold()),
    };
    let mut target = target;
    if picker.kind == ConfigFileKind::ModelsIni {
        let other = if picker.global {
            "   (Tab: nur dieses Modell)"
        } else {
            "   (Tab: alle Modelle)"
        };
        target.push_span(Span::styled(other, theme::muted()));
    }
    frame.render_widget(target, layout.target);
}

fn draw_picker_list(
    frame: &mut Frame,
    area: Rect,
    state: &TuiState,
    picker: &mut ParamPicker,
    rows: &[PickerRow],
) {
    let total = rows.len();
    let mut block = panel_block().border_style(theme::border(false));
    if total == 0 {
        let text = if picker.loading {
            "Liste wird gelesen …"
        } else if picker.specs.is_empty() {
            "Keine Liste. Namen eintippen."
        } else {
            "Kein Treffer."
        };
        frame.render_widget(
            Paragraph::new(text).style(theme::muted()).block(block),
            area,
        );
        return;
    }
    if total > table_visible_rows(area) {
        block = block.padding(Padding::right(1));
    }
    let table_rows: Vec<Row> = rows
        .iter()
        .map(|row| match row {
            PickerRow::Group(name) => {
                Row::new([Cell::from(sanitize_cell(name)).style(theme::bold().fg(Color::Magenta))])
            }
            PickerRow::Param(index) => {
                let spec = &picker.specs[*index];
                let status = match state.param_status(picker, spec) {
                    ParamStatus::Unset => Cell::default(),
                    ParamStatus::Set(entry) => {
                        Cell::from(format!("✓ {}", entry.display_value())).style(theme::success())
                    }
                    ParamStatus::Inherited(entry) => {
                        Cell::from(format!("[*] {}", entry.display_value())).style(theme::muted())
                    }
                    ParamStatus::Container => Cell::from("✓").style(theme::success()),
                };
                Row::new([
                    Cell::from(format!(" {}", sanitize_cell(&spec.name))),
                    status,
                ])
            }
            PickerRow::Custom(name) => {
                Row::new([
                    Cell::from(format!(" + „{}“ trotzdem eintragen", sanitize_cell(name)))
                        .style(theme::warning()),
                ])
            }
        })
        .collect();
    let header = Row::new(["Parameter", "Gesetzt"]).style(theme::muted());
    let table = Table::new(table_rows, [Constraint::Fill(3), Constraint::Fill(1)])
        .header(header)
        .block(block)
        .highlight_symbol(">")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(theme::highlight());
    frame.render_stateful_widget(table, area, &mut picker.table_state);
    draw_table_scrollbar(frame, area, total, picker.table_state.offset());
}

fn draw_picker_text(frame: &mut Frame, area: Rect, state: &TuiState, picker: &mut ParamPicker) {
    let mut lines: Vec<Line> = Vec::new();
    if let Some(error) = &picker.error {
        lines.push(styled_line(sanitize_cell(error), theme::error_bold()));
        lines.push(Line::default());
    }
    if let Some(spec) = picker.selected_spec() {
        let mut head = styled_line(sanitize_cell(&spec.name), theme::accent_bold());
        head.push_span(Span::styled(
            format!("  {}", sanitize_cell(&spec.hint)),
            theme::muted(),
        ));
        lines.push(head);
        lines.push(Line::default());
        lines.extend(spec.text.iter().map(|text| Line::from(sanitize_cell(text))));
        lines.push(Line::default());
        if !spec.choices.is_empty() {
            let choices = sanitize_cell(&spec.choices.join(", "));
            lines.push(labeled_line("Werte: ", choices, theme::success()));
        }
        lines.push(match state.param_status(picker, spec) {
            ParamStatus::Unset => labeled_line("Aktuell: ", "nicht gesetzt", theme::muted()),
            ParamStatus::Set(entry) => {
                labeled_line("Aktuell: ", entry.display_value(), theme::bold())
            }
            ParamStatus::Inherited(entry) => labeled_line(
                "Aktuell: ",
                format!("{} (aus [*])", entry.display_value()),
                theme::bold(),
            ),
            ParamStatus::Container => labeled_line(
                "Aktuell: ",
                "gesetzt, Werte in der Parameterliste",
                theme::bold(),
            ),
        });
    } else if let Some(PickerRow::Custom(name)) = picker.rows().get(picker.selected) {
        lines.push(styled_line(sanitize_cell(name), theme::accent_bold()));
        lines.push(Line::default());
        let text = match picker.kind {
            ConfigFileKind::ModelsIni => {
                "Dieser Name steht nicht in der Liste. Kennt llama.cpp ihn nicht, startet das Modell damit möglicherweise nicht."
            }
            ConfigFileKind::OpencodeJsonc => {
                "Dieser Name steht nicht in der Liste. OpenCode kann unbekannte Felder ablehnen. Unterfelder mit / trennen; der Wert ist JSON oder Text."
            }
        };
        lines.push(styled_line(text, theme::warning()));
    }
    draw_help_box(frame, area, lines, &mut picker.text_scroll);
}

/// Kasten „Erklärung“; begrenzt `scroll` auf die Länge des Texts.
pub(super) fn draw_help_box(frame: &mut Frame, area: Rect, lines: Vec<Line>, scroll: &mut u16) {
    let width = usize::from(area.width.saturating_sub(2));
    let wrapped: usize = lines
        .iter()
        .map(|line| estimate_wrapped_lines(&line.to_string(), width))
        .sum();
    let visible = usize::from(area.height.saturating_sub(2));
    let max_scroll = wrapped.saturating_sub(visible) as u16;
    *scroll = (*scroll).min(max_scroll);
    let title = if max_scroll > 0 {
        " Erklärung · ←/→ blättern "
    } else {
        " Erklärung "
    };
    let block = panel_block()
        .title(styled_line(title, theme::bold().fg(Color::Magenta)))
        .border_style(theme::border(false));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .scroll((*scroll, 0))
            .block(block),
        area,
    );
}
