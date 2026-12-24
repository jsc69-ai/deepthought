//! Parameter bearbeiten: Dialoge, Prüfung und Speichern.

use super::*;
use crate::params::{ParamSpec, ValueFormat, opencode_params};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum ConfigChange {
    Edit,
    Add,
    Remove,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ConfigEditDialog {
    pub(in crate::tui) kind: ConfigFileKind,
    pub(in crate::tui) entry: ConfigEntry,
    pub(in crate::tui) change: ConfigChange,
    /// Nur für neue Einträge in `opencode.jsonc` von Belang.
    pub(in crate::tui) format: ValueFormat,
    /// Platzhalter des erwarteten Werts, etwa `N`.
    pub(in crate::tui) hint: String,
    /// Bekannte Werte, mit ↑/↓ wählbar.
    pub(in crate::tui) choices: Vec<String>,
    /// Absätze der Erklärung; leer, solange sie noch gelesen wird.
    pub(in crate::tui) help: Vec<String>,
    pub(in crate::tui) help_scroll: u16,
    pub(in crate::tui) input: String,
    pub(in crate::tui) error: Option<String>,
}

impl ConfigEditDialog {
    pub(super) fn new(kind: ConfigFileKind, entry: ConfigEntry, change: ConfigChange) -> Self {
        Self {
            kind,
            input: match change {
                ConfigChange::Remove => String::new(),
                ConfigChange::Edit | ConfigChange::Add => entry.initial_input(),
            },
            choices: entry.known_values(),
            entry,
            change,
            format: ValueFormat::Text,
            hint: String::new(),
            help: Vec::new(),
            help_scroll: 0,
            error: None,
        }
    }

    /// Übernimmt Erklärung und bekannte Werte aus der Parameterliste.
    pub(super) fn describe(&mut self, spec: Option<&ParamSpec>) {
        let Some(spec) = spec else {
            self.help = vec!["Zu diesem Parameter gibt es keine Erklärung.".to_owned()];
            return;
        };
        self.hint.clone_from(&spec.hint);
        self.help.clone_from(&spec.text);
        if !spec.choices.is_empty() {
            self.choices.clone_from(&spec.choices);
        }
    }

    /// Ergebnis des Workers für einen Eintrag aus `models.ini`.
    pub(super) fn apply_llama_options(&mut self, result: Result<Vec<ParamSpec>, String>) {
        let ConfigEntry::Models(entry) = &self.entry else {
            return;
        };
        match result {
            Ok(specs) => {
                let spec = specs.iter().find(|spec| spec.is_key(&entry.key)).cloned();
                self.describe(spec.as_ref());
            }
            Err(message) => self.help = vec![message],
        }
    }
    pub(super) fn confirm_label(&self) -> &'static str {
        match self.change {
            ConfigChange::Remove => CONFIG_REMOVE_LABEL,
            ConfigChange::Edit | ConfigChange::Add => CONFIG_CONFIRM_LABEL,
        }
    }

    /// Nächster oder voriger bekannter Wert.
    fn choose(&mut self, step: isize) {
        let count = self.choices.len();
        if count == 0 {
            return;
        }
        let current = self.choices.iter().position(|value| *value == self.input);
        let next = match current {
            Some(index) => (index + count).saturating_add_signed(step) % count,
            None if step > 0 => 0,
            None => count - 1,
        };
        self.input.clone_from(&self.choices[next]);
        self.error = None;
    }
}

/// Legt ein neues Feld samt fehlenden Zwischenobjekten an.
fn add_opencode_entry(
    content: &str,
    label: &str,
    entry: &opencode::Entry,
    edit: &ConfigEditDialog,
) -> Result<String, String> {
    if opencode::value_contains_sensitive(&edit.input) {
        return Err(
            "Der Wert enthält sensible Felder; bitte das CLI mit --stdin verwenden.".to_owned(),
        );
    }
    let value = match edit.format {
        ValueFormat::Json => {
            let is_container = serde_json::from_str::<serde_json::Value>(&edit.input)
                .is_ok_and(|value| value.is_object() || value.is_array());
            if !is_container {
                return Err(
                    "Wert muss ein JSON-Objekt {…} oder eine JSON-Liste […] sein.".to_owned(),
                );
            }
            opencode::parse_value(&edit.input, false)
        }
        ValueFormat::Any => opencode::parse_value(&edit.input, false),
        ValueFormat::Text | ValueFormat::Number | ValueFormat::Boolean => {
            opencode::parse_scalar_value(&edit.input, entry.kind)
        }
    }
    .map_err(|error| error.to_string())?;
    let parent = entry
        .pointer
        .rsplit_once('/')
        .map_or("", |(parent, _)| parent);
    opencode::ensure_object(content, label, parent)
        .and_then(|content| opencode::set(&content, label, &entry.pointer, value))
        .map_err(|error| error.to_string())
}

/// Beschreibung eines vorhandenen Felds. Für Einträge innerhalb einer Liste oder
/// eines Objekts gilt die Erklärung des Ganzen, nicht aber dessen Werte.
fn describe_opencode(pointer: &str) -> Option<ParamSpec> {
    // /<container>/<provider>/models/<ID>/<Feld>
    let mut parts = pointer.splitn(6, '/').skip(1);
    let container = parts.next()?;
    let field = parts.nth(3)?;
    let mut spec = opencode_params(container)
        .into_iter()
        .find(|spec| field == spec.name || field.starts_with(&format!("{}/", spec.name)))?;
    if field != spec.name {
        spec.choices.clear();
        spec.hint.clear();
    }
    Some(spec)
}

impl TuiState {
    /// Die Datei hinter `pane`, wenn sie konfiguriert und lesbar ist; sonst Hinweis.
    pub(super) fn editable_file(&mut self, pane: Focus) -> Option<ConfigFileKind> {
        let kind = match pane {
            Focus::LlamaParams => ConfigFileKind::ModelsIni,
            Focus::OpencodeParams => ConfigFileKind::OpencodeJsonc,
            _ => return None,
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
            return None;
        }
        if let Some(error) = error {
            self.set_notice_error(format!("{}: {error}", kind.label()));
            return None;
        }
        Some(kind)
    }

    fn selected_entry(&self, pane: Focus) -> Option<ConfigEntry> {
        match pane {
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
        }
    }

    pub(in crate::tui) fn open_param_edit(&mut self, pane: Focus) -> UiAction {
        let Some(kind) = self.editable_file(pane) else {
            return UiAction::None;
        };
        let Some(entry) = self.selected_entry(pane) else {
            self.notice = Some(Notice::info("Keine bearbeitbaren Einträge.".to_owned()));
            return UiAction::None;
        };
        if entry.sensitive() {
            self.set_notice_error(
                "Sensible Werte werden in der TUI nicht bearbeitet; bitte das CLI mit --stdin verwenden.",
            );
            return UiAction::None;
        }
        let mut dialog = ConfigEditDialog::new(kind, entry, ConfigChange::Edit);
        let action = if let ConfigEntry::Opencode(entry) = &dialog.entry {
            let spec = describe_opencode(&entry.pointer);
            dialog.describe(spec.as_ref());
            UiAction::None
        } else {
            UiAction::LoadLlamaOptions
        };
        self.edit = Some(dialog);
        action
    }

    /// Fragt nach, bevor der ausgewählte Parameter aus der Datei verschwindet.
    pub(in crate::tui) fn request_param_removal(&mut self, pane: Focus) {
        let Some(kind) = self.editable_file(pane) else {
            return;
        };
        let Some(entry) = self.selected_entry(pane) else {
            self.notice = Some(Notice::info("Kein Parameter ausgewählt.".to_owned()));
            return;
        };
        self.config_confirm = Some(ConfigEditDialog::new(kind, entry, ConfigChange::Remove));
    }

    pub(in crate::tui) fn save_config_edit(&mut self, edit: ConfigEditDialog) {
        match self.try_save_config_edit(&edit) {
            Ok((message, changed)) => {
                self.edit = None;
                self.config_confirm = None;
                self.picker = None;
                self.config.reload();
                self.sync_param_selections();
                if edit.change == ConfigChange::Add {
                    self.select_entry(&edit.entry);
                }
                self.notice = Some(Notice::success(self.mode.file_change_notice(message)));
                if changed && edit.kind == ConfigFileKind::ModelsIni {
                    self.request_reload(None);
                }
            }
            Err(message) if edit.change == ConfigChange::Remove => {
                self.config_confirm = None;
                self.set_notice_error(message);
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
        let unchanged = edit.change != ConfigChange::Remove
            && edit.entry.raw_value() == Some(edit.input.as_str());
        if unchanged {
            return None;
        }
        self.section_unload_warning(&entry.section)
    }

    pub(super) fn section_unload_warning(&self, section: &str) -> Option<String> {
        if self.mode != RunMode::Live {
            return None;
        }
        let active = self.snapshot.as_ref()?.active_models();
        if section == "*" {
            let model = active.first()?;
            return Some(format!(
                "Achtung: {} ist aktiv und kann dadurch entladen werden.",
                model.id
            ));
        }
        active
            .iter()
            .find(|model| model.id == section)
            .map(|model| format!("Achtung: {} ist aktiv und wird dadurch entladen.", model.id))
    }

    /// Pfad und geladener Inhalt, sofern die Datei seither nicht geändert wurde.
    pub(super) fn unchanged_file(&self, kind: ConfigFileKind) -> Result<(&PathBuf, &str), String> {
        let label = kind.label();
        let file = self.config.file(kind);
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
        Ok((path, stored))
    }

    /// Liefert die Meldung und ob die Datei wirklich geändert wurde.
    pub(in crate::tui) fn try_save_config_edit(
        &self,
        edit: &ConfigEditDialog,
    ) -> Result<(String, bool), String> {
        let label = edit.kind.label();
        let (path, stored) = self.unchanged_file(edit.kind)?;
        let remove = edit.change == ConfigChange::Remove;
        if edit.entry.sensitive() && !remove {
            return Err(format!(
                "Sensible Werte für '{label}' werden in der TUI nicht bearbeitet."
            ));
        }
        let updated = match &edit.entry {
            ConfigEntry::Models(entry) if remove => {
                models_ini::unset(stored, label, &entry.section, &entry.key)
                    .map_err(|error| error.to_string())?
            }
            ConfigEntry::Opencode(entry) if remove => {
                opencode::unset(stored, label, &entry.pointer).map_err(|error| error.to_string())?
            }
            ConfigEntry::Opencode(entry) if edit.change == ConfigChange::Add => {
                add_opencode_entry(stored, label, entry, edit)?
            }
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
        let outcome = if remove {
            "entfernt"
        } else if changed {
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
            KeyCode::Up => edit.choose(-1),
            KeyCode::Down => edit.choose(1),
            KeyCode::Left => edit.help_scroll = edit.help_scroll.saturating_sub(3),
            // Das Zeichnen begrenzt auf die Länge des Texts.
            KeyCode::Right => edit.help_scroll = edit.help_scroll.saturating_add(3),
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
        // Entfernen bestätigt nur `y`, nie Enter.
        let remove = self
            .config_confirm
            .as_ref()
            .is_some_and(|edit| edit.change == ConfigChange::Remove);
        if (matches!(key.code, KeyCode::Char('y' | 'Y')) || key.code == KeyCode::Enter && !remove)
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
        let Some(edit) = &self.config_confirm else {
            return UiAction::None;
        };
        let popup = config_confirm_popup_area(area);
        let (confirm, cancel) =
            popup_button_rects(popup, edit.confirm_label(), CONFIG_CONFIRM_CANCEL_LABEL);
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
