//! Löschen eines Modells (Einträge in `models.ini`/`opencode.jsonc` und Dateien).

use super::*;
use crate::remove::{self, RemovalPlan};

pub(super) const DELETE_CONFIRM_LABEL: &str = "y/Enter: Löschen";
pub(super) const DELETE_CANCEL_LABEL: &str = "n/Esc: Abbrechen";

impl TuiState {
    /// Baut den Löschplan für das ausgewählte Modell und öffnet den Dialog.
    pub(super) fn request_delete(&mut self) {
        let Some(model) = self.selected_model().cloned() else {
            self.set_notice_error("Kein Modell ausgewählt.".to_owned());
            return;
        };
        let active = matches!(
            model.state,
            ModelState::Loaded | ModelState::Loading | ModelState::Sleeping
        );
        let (Some(models_dir), Some(models_ini), Some(opencode)) = (
            self.models_dir.clone(),
            self.config.models.path.clone(),
            self.config.opencode.path.clone(),
        ) else {
            self.set_notice_error(
                "Löschen braucht models_dir und opencode_jsonc in der Tool-Konfiguration."
                    .to_owned(),
            );
            return;
        };
        match remove::plan_removal(&model.id, active, &models_dir, &models_ini, &opencode) {
            Ok(plan) => self.delete_confirm = Some(plan),
            Err(message) => self.set_notice_error(message),
        }
    }

    pub(super) fn handle_delete_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
            self.delete_confirm = None;
            return UiAction::None;
        }
        if matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter) {
            self.confirm_delete();
        }
        UiAction::None
    }

    pub(super) fn confirm_delete(&mut self) {
        let Some(plan) = self.delete_confirm.take() else {
            return;
        };
        match remove::execute_removal(&plan) {
            Ok(outcome) => {
                self.config.reload();
                self.sync_param_selections();
                let mut parts = vec![format!("Modell '{}' entfernt", plan.model_id)];
                if outcome.removed_ini_section {
                    parts.push("models.ini-Eintrag".to_owned());
                }
                if outcome.removed_pointers > 0 {
                    parts.push(format!(
                        "{} opencode.jsonc-Eintrag/Einträge",
                        outcome.removed_pointers
                    ));
                }
                if outcome.removed_files > 0 {
                    parts.push(format!(
                        "{} Datei(en), {} frei",
                        outcome.removed_files,
                        format_download_bytes(outcome.freed_bytes)
                    ));
                }
                let mut text = format!(
                    "{}. Der Router kennt das Modell bis zum nächsten Neustart weiterhin.",
                    parts.join(" · ")
                );
                for warning in &outcome.warnings {
                    text.push_str(&format!(" Warnung: {warning}"));
                }
                self.notice = Some(if outcome.warnings.is_empty() {
                    Notice::success(text)
                } else {
                    Notice::error(text)
                });
            }
            Err(failure) => {
                self.config.reload();
                self.sync_param_selections();
                self.set_notice_error(format!("Löschen fehlgeschlagen ({failure})"));
            }
        }
    }

    /// Klick auf Dialogschaltflächen; liefert `true`, wenn der Dialog offen war.
    pub(super) fn handle_delete_click(&mut self, column: u16, row: u16, area: Rect) -> bool {
        let Some(plan) = &self.delete_confirm else {
            return false;
        };
        let popup = delete_popup_area(area, plan);
        let (confirm, cancel) =
            popup_button_rects(popup, DELETE_CONFIRM_LABEL, DELETE_CANCEL_LABEL);
        if rect_contains(confirm, column, row) {
            self.confirm_delete();
        } else if rect_contains(cancel, column, row) {
            self.delete_confirm = None;
        }
        true
    }
}

const MAX_LISTED_FILES: usize = 6;

pub(super) fn delete_popup_lines(plan: &RemovalPlan) -> Vec<Line<'static>> {
    let mut lines = vec![
        Line::from(vec![
            Span::raw("Modell löschen: "),
            Span::styled(
                sanitize_cell(&plan.model_id),
                Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
    ];
    if plan.remove_ini_section {
        lines.push(Line::from(format!(
            "• models.ini: Sektion [{}]",
            sanitize_cell(&plan.model_id)
        )));
    }
    for pointer in &plan.opencode_pointers {
        lines.push(Line::from(format!(
            "• opencode.jsonc: {}",
            sanitize_cell(pointer)
        )));
    }
    if let Some(dir) = &plan.model_dir {
        lines.push(Line::from(format!(
            "• Ordner {} ({} Datei(en), {})",
            sanitize_cell(&dir.display().to_string()),
            plan.files.len(),
            format_download_bytes(plan.total_bytes())
        )));
        for file in plan.files.iter().take(MAX_LISTED_FILES) {
            let name = file
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            lines.push(Line::from(format!(
                "    {} · {}",
                sanitize_cell(&name),
                format_download_bytes(file.size)
            )));
        }
        if plan.files.len() > MAX_LISTED_FILES {
            lines.push(Line::from(format!(
                "    … und {} weitere",
                plan.files.len() - MAX_LISTED_FILES
            )));
        }
    }
    for note in &plan.notes {
        lines.push(Line::from(Span::styled(
            sanitize_cell(note),
            Style::new().fg(Color::Yellow),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Das kann nicht rückgängig gemacht werden.",
        Style::new().add_modifier(Modifier::BOLD),
    )));
    lines
}

pub(super) fn delete_popup_area(area: Rect, plan: &RemovalPlan) -> Rect {
    // Zeilen schätzen (Umbruch bei langen Pfaden): Inhalt + Rahmen + Schaltflächenzeile.
    let width = area.width.saturating_sub(6).clamp(30, 78) as usize;
    let content: usize = delete_popup_lines(plan)
        .iter()
        .map(|line| {
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            estimate_wrapped_lines(&text, width.saturating_sub(2)).max(1)
        })
        .sum();
    popup_area(area, (content + 3) as u16)
}

pub(super) fn draw_delete_popup(frame: &mut Frame, area: Rect, plan: &RemovalPlan) {
    let popup = delete_popup_area(area, plan);
    draw_dialog_popup(
        frame,
        popup,
        "Löschen bestätigen",
        delete_popup_lines(plan),
        DELETE_CONFIRM_LABEL,
        DELETE_CANCEL_LABEL,
    );
}
