//! Parameter bearbeiten: Dialoge, Prüfung und Speichern.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ConfigEditDialog {
    pub(in crate::tui) kind: ConfigFileKind,
    pub(in crate::tui) entry: ConfigEntry,
    pub(in crate::tui) input: String,
    pub(in crate::tui) error: Option<String>,
}

impl TuiState {
    pub(in crate::tui) fn open_param_edit(&mut self, pane: Focus) {
        let kind = match pane {
            Focus::LlamaParams => ConfigFileKind::ModelsIni,
            Focus::OpencodeParams => ConfigFileKind::OpencodeJsonc,
            _ => return,
        };
        let (path_configured, error) = {
            let file = self.config.file(kind);
            (file.path.is_some(), file.error.clone())
        };
        if !path_configured {
            self.set_notice_error(format!(
                "{} ist in der Tool-Konfiguration nicht konfiguriert.",
                kind.label()
            ));
            return;
        }
        if let Some(error) = error {
            self.set_notice_error(format!("{}: {error}", kind.label()));
            return;
        }
        let entry = match pane {
            Focus::LlamaParams => self
                .llama_entries()
                .into_iter()
                .nth(self.llama_selected)
                .map(ConfigEntry::Models),
            Focus::OpencodeParams => self
                .opencode_entries()
                .into_iter()
                .nth(self.opencode_selected)
                .map(ConfigEntry::Opencode),
            _ => None,
        };
        let Some(entry) = entry else {
            self.notice = Some(Notice::info("Keine bearbeitbaren Einträge.".to_owned()));
            return;
        };
        if entry.sensitive() {
            self.set_notice_error(
                "Sensible Werte werden in der TUI nicht bearbeitet; bitte das CLI mit --stdin verwenden.",
            );
            return;
        }
        let input = entry.initial_input();
        self.edit = Some(ConfigEditDialog {
            kind,
            entry,
            input,
            error: None,
        });
    }

    pub(in crate::tui) fn save_config_edit(&mut self, edit: ConfigEditDialog) {
        match self.try_save_config_edit(&edit) {
            Ok((message, changed)) => {
                self.edit = None;
                self.config_confirm = None;
                self.config.reload();
                self.sync_param_selections();
                self.notice = Some(Notice::success(self.mode.file_change_notice(message)));
                if changed && edit.kind == ConfigFileKind::ModelsIni {
                    self.request_reload(None);
                }
            }
            Err(message) => {
                let mut edit = edit;
                edit.error = Some(message);
                self.edit = Some(edit);
                self.config_confirm = None;
                self.notice = Some(Notice::error(
                    "Speichern fehlgeschlagen; Details im Dialog.".to_owned(),
                ));
            }
        }
    }

    /// Hinweis, wenn der Router nach dem Speichern das aktive Modell entlädt:
    /// Er vergleicht beim Neueinlesen dessen Einträge mit den laufenden.
    pub(in crate::tui) fn unload_warning(&self, edit: &ConfigEditDialog) -> Option<String> {
        let ConfigEntry::Models(entry) = &edit.entry else {
            return None;
        };
        if self.mode != RunMode::Live || edit.entry.raw_value() == Some(edit.input.as_str()) {
            return None;
        }
        let active = self.snapshot.as_ref()?.active_models();
        if entry.section == "*" {
            let model = active.first()?;
            return Some(format!(
                "Achtung: {} ist aktiv und kann dadurch entladen werden.",
                model.id
            ));
        }
        active
            .iter()
            .find(|model| model.id == entry.section)
            .map(|model| format!("Achtung: {} ist aktiv und wird dadurch entladen.", model.id))
    }

    /// Liefert die Meldung und ob die Datei wirklich geändert wurde.
    pub(in crate::tui) fn try_save_config_edit(
        &self,
        edit: &ConfigEditDialog,
    ) -> Result<(String, bool), String> {
        let label = edit.kind.label();
        let file = self.config.file(edit.kind);
        let path = file
            .path
            .as_ref()
            .ok_or_else(|| format!("{label} ist in der Tool-Konfiguration nicht konfiguriert."))?;
        let stored = file
            .content
            .as_ref()
            .ok_or_else(|| format!("{label} ist nicht geladen; bitte mit r neu laden."))?;
        let fresh = read_text(path, label).map_err(|error| error.to_string())?;
        if &fresh != stored {
            return Err(format!(
                "{label} wurde seit dem Laden extern geändert; bitte mit r neu laden, nichts geschrieben."
            ));
        }
        if edit.entry.sensitive() {
            return Err(format!(
                "Sensible Werte für '{label}' werden in der TUI nicht bearbeitet."
            ));
        }
        let updated = match &edit.entry {
            ConfigEntry::Models(entry) => {
                models_ini::set(stored, label, &entry.section, &entry.key, &edit.input)
                    .map_err(|error| error.to_string())?
            }
            ConfigEntry::Opencode(entry) => {
                let value = opencode::parse_scalar_value(&edit.input, entry.kind)
                    .map_err(|error| error.to_string())?;
                opencode::set(stored, label, &entry.pointer, value)
                    .map_err(|error| error.to_string())?
            }
        };
        let changed = write_text_preserving_format(path, label, stored, &updated)
            .map_err(|error| error.to_string())?;
        let target = edit.entry.label();
        let outcome = if changed {
            "gespeichert"
        } else {
            "unverändert"
        };
        Ok((format!("{label}: {target} {outcome}."), changed))
    }

    pub(in crate::tui) fn handle_edit_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c || matches!(key.code, KeyCode::Esc) {
            self.edit = None;
            return UiAction::None;
        }
        let Some(edit) = &mut self.edit else {
            return UiAction::None;
        };
        match key.code {
            KeyCode::Enter => {
                if let Some(edit) = self.edit.take() {
                    self.config_confirm = Some(edit);
                }
            }
            KeyCode::Backspace => {
                edit.input.pop();
                edit.error = None;
            }
            KeyCode::Char(character)
                if !key.modifiers.contains(KeyModifiers::CONTROL)
                    && !key.modifiers.contains(KeyModifiers::ALT) =>
            {
                edit.input.push(character);
                edit.error = None;
            }
            _ => {}
        }
        UiAction::None
    }

    pub(in crate::tui) fn handle_config_confirm_key(
        &mut self,
        key: &KeyEvent,
        ctrl_c: bool,
    ) -> UiAction {
        if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
            self.config_confirm = None;
            return UiAction::None;
        }
        if matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter)
            && let Some(edit) = self.config_confirm.take()
        {
            return UiAction::SaveConfig(edit);
        }
        UiAction::None
    }

    /// Klick im Eingabedialog.
    pub(in crate::tui) fn handle_edit_click(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
    ) -> UiAction {
        let popup = edit_popup_area(area);
        let (confirm, cancel) = popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
        if rect_contains(confirm, column, row) {
            if let Some(edit) = self.edit.take() {
                self.config_confirm = Some(edit);
            }
        } else if rect_contains(cancel, column, row) {
            self.edit = None;
        }
        UiAction::None
    }

    /// Klick in der Schreibbestätigung.
    pub(in crate::tui) fn handle_config_confirm_click(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
    ) -> UiAction {
        let popup = config_confirm_popup_area(area);
        let (confirm, cancel) =
            popup_button_rects(popup, CONFIG_CONFIRM_LABEL, CONFIG_CONFIRM_CANCEL_LABEL);
        if rect_contains(confirm, column, row) {
            if let Some(edit) = self.config_confirm.take() {
                return UiAction::SaveConfig(edit);
            }
        } else if rect_contains(cancel, column, row) {
            self.config_confirm = None;
        }
        UiAction::None
    }
}
