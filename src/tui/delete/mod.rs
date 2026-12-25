//! Löschen eines Modells (Einträge in `models.ini`/`opencode.jsonc` und Dateien).

use super::*;
use crate::remove::{self, RemovalError, RemovalOutcome, RemovalPlan};

pub(super) const DELETE_CONFIRM_LABEL: &str = "y: Löschen";
pub(super) const DELETE_CANCEL_LABEL: &str = "n/Esc: Abbrechen";

/// Löscht im Hintergrund. Die Wechselsperre gilt bis zum Ende, damit zwischen
/// Zustandsprüfung und Löschen kein eigener Wechsel das Modell lädt.
pub(super) fn spawn_delete<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    plan: RemovalPlan,
    lock: Option<SwitchLock>,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    spawn_worker("delete", "Löschen", move || {
        let result = remove::execute_removal_if_inactive(&*backend, &plan);
        // Vor der Meldung freigeben: Das folgende Neueinlesen braucht die Sperre.
        drop(lock);
        let _ = sender.send(WorkerEvent::DeleteFinished {
            model_id: plan.model_id,
            result,
        });
    })
}

impl TuiState {
    /// Baut den Löschplan für das ausgewählte Modell und öffnet den Dialog.
    pub(super) fn request_delete(&mut self) {
        if self.blocked_by_bench() {
            return;
        }
        if self.status_error.is_some() {
            self.set_notice_error("Status ist unbekannt; bitte zuerst aktualisieren (r).");
            return;
        }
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
        // Bewusst nicht Enter: Löschen darf nicht die Standardtaste sein.
        if matches!(key.code, KeyCode::Char('y' | 'Y')) {
            return self.confirm_delete();
        }
        UiAction::None
    }

    fn confirm_delete(&mut self) -> UiAction {
        self.delete_confirm
            .take()
            .map_or(UiAction::None, UiAction::StartDelete)
    }

    pub(super) fn begin_delete(&mut self, model_id: String) {
        self.notice = None;
        self.deleting = Some(model_id);
    }

    pub(super) fn finish_delete(
        &mut self,
        model_id: &str,
        result: Result<RemovalOutcome, RemovalError>,
    ) {
        self.deleting = None;
        match result {
            Ok(outcome) => {
                self.config.reload();
                self.sync_param_selections();
                let mut parts = vec![format!("Modell '{model_id}' entfernt")];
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
                        format_bytes(outcome.freed_bytes)
                    ));
                }
                let mut text = format!("{}.", parts.join(" · "));
                for warning in &outcome.warnings {
                    text.push_str(&format!(" Warnung: {warning}"));
                }
                let text = self.mode.file_change_notice(text);
                self.notice = Some(if outcome.warnings.is_empty() {
                    Notice::success(text)
                } else {
                    Notice::error(text)
                });
                if outcome.removed_ini_section {
                    self.request_reload(Some(ReloadExpectation::Removed(model_id.to_owned())));
                }
            }
            Err(failure) => {
                self.config.reload();
                self.sync_param_selections();
                self.set_notice_error(format!("Löschen fehlgeschlagen ({failure})"));
            }
        }
    }

    /// Klick auf Dialogschaltflächen; `None`, wenn der Dialog nicht offen ist.
    pub(super) fn handle_delete_click(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
    ) -> Option<UiAction> {
        let plan = self.delete_confirm.as_ref()?;
        let popup = delete_popup_area(area, plan);
        let (confirm, cancel) =
            popup_button_rects(popup, DELETE_CONFIRM_LABEL, DELETE_CANCEL_LABEL);
        if rect_contains(confirm, column, row) {
            return Some(self.confirm_delete());
        }
        if rect_contains(cancel, column, row) {
            self.delete_confirm = None;
        }
        Some(UiAction::None)
    }
}

const MAX_LISTED_FILES: usize = 6;

pub(super) fn delete_popup_lines(plan: &RemovalPlan) -> Vec<Line<'static>> {
    let mut lines = vec![
        labeled_line(
            "Modell löschen: ",
            sanitize_cell(&plan.model_id),
            theme::error_bold(),
        ),
        // Oben, damit die Warnung auch bei wenig Höhe sichtbar bleibt.
        styled_line("Das kann nicht rückgängig gemacht werden.", theme::bold()),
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
            format_bytes(plan.total_bytes())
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
                format_bytes(file.size)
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
        lines.push(styled_line(sanitize_cell(note), theme::warning()));
    }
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

pub(super) fn draw_delete_popup(frame: &mut Frame, area: Rect, plan: &RemovalPlan, mode: RunMode) {
    let popup = delete_popup_area(area, plan);
    draw_dialog_popup(
        frame,
        popup,
        &mode.title("Löschen bestätigen"),
        delete_popup_lines(plan),
        DELETE_CONFIRM_LABEL,
        DELETE_CANCEL_LABEL,
    );
}

pub(super) fn draw_deleting_popup(frame: &mut Frame, area: Rect, model_id: &str, mode: RunMode) {
    let popup = popup_area(area, 5);
    let lines = vec![
        labeled_line("Löschen läuft: ", sanitize_cell(model_id), theme::bold()),
        Line::from("Zustand wird geprüft, danach wird gelöscht."),
        Line::from("Bitte warten; Terminal nicht schließen."),
    ];
    let block = panel_block()
        .title(format!(" {} ", mode.title("Löschen")))
        .border_style(theme::accent());
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        popup,
    );
}

#[cfg(test)]
mod tests;
