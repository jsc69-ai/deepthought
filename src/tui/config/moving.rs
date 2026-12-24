//! llama-Parameter zwischen `[*]` und dem Modell verschieben.

use super::*;
use crate::params::ParamSpec;

/// Zeigen auf Dateien genau eines Modells und haben in `[*]` nichts zu suchen.
const MODEL_FILES: [&str; 13] = [
    "model",
    "m",
    "model-url",
    "mu",
    "hf-repo",
    "hf",
    "hf-file",
    "hff",
    "mmproj",
    "mm",
    "model-draft",
    "md",
    "spec-draft-model",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ParamMove {
    entry: models_ini::Entry,
    value: String,
    to: String,
    /// Einträge am Ziel für denselben Parameter, auch in anderer Schreibweise.
    replaces: Vec<models_ini::Entry>,
    /// Die Schreibweisen werden noch gelesen; bis dahin keine Bestätigung.
    pub(in crate::tui) loading: bool,
    note: Option<String>,
}

impl ParamMove {
    fn moved_entry(&self) -> models_ini::Entry {
        models_ini::Entry {
            section: self.to.clone(),
            ..self.entry.clone()
        }
    }
}

fn section_text(section: &str) -> String {
    if section == "*" {
        "[*] alle Modelle".to_owned()
    } else {
        format!("[{}] nur dieses Modell", sanitize_cell(section))
    }
}

fn popup_rect(area: Rect) -> Rect {
    popup_area(area_above_footer(area), 16)
}

impl TuiState {
    /// Fragt nach, bevor der ausgewählte llama-Parameter die Sektion wechselt.
    pub(super) fn request_param_move(&mut self) -> UiAction {
        if self.editable_file(Focus::LlamaParams).is_none() {
            return UiAction::None;
        }
        let entry = self.llama_entries().into_iter().nth(self.llama_selected);
        let (Some(entry), Some(model_id)) = (entry, self.selected_model_id()) else {
            self.notice = Some(Notice::info("Kein Parameter ausgewählt.".to_owned()));
            return UiAction::None;
        };
        let to = if entry.section == "*" { model_id } else { "*" }.to_owned();
        let Some(value) = entry.value.clone().filter(|_| !entry.sensitive) else {
            self.set_notice_error("Sensible Werte werden in der TUI nicht verschoben.");
            return UiAction::None;
        };
        if to == "*" && MODEL_FILES.contains(&entry.key.as_str()) {
            self.set_notice_error(format!(
                "{} gehört zu genau einem Modell und kann nicht für alle gelten.",
                entry.key
            ));
            return UiAction::None;
        }
        let mut request = ParamMove {
            entry,
            value,
            to,
            replaces: Vec::new(),
            loading: true,
            note: None,
        };
        request.replaces = self.entries_at_target(&request, None);
        self.param_move = Some(request);
        UiAction::LoadLlamaOptions
    }

    fn entries_at_target(
        &self,
        request: &ParamMove,
        spec: Option<&ParamSpec>,
    ) -> Vec<models_ini::Entry> {
        let key = &request.entry.key;
        self.llama_entries()
            .into_iter()
            .filter(|entry| entry.section == request.to)
            .filter(|entry| entry.key == *key || spec.is_some_and(|spec| spec.is_key(&entry.key)))
            .collect()
    }

    /// Übernimmt die Schreibweisen, damit derselbe Parameter nicht doppelt steht.
    pub(super) fn apply_move_options(&mut self, result: Result<Vec<ParamSpec>, String>) {
        let Some(mut request) = self.param_move.take() else {
            return;
        };
        match result {
            Ok(specs) => {
                let spec = specs.iter().find(|spec| spec.is_key(&request.entry.key));
                request.replaces = self.entries_at_target(&request, spec);
            }
            Err(_) => {
                request.note = Some(
                    "Parameterliste nicht lesbar: Andere Schreibweisen am Ziel sind nicht geprüft."
                        .to_owned(),
                );
            }
        }
        request.loading = false;
        self.param_move = Some(request);
    }

    pub(in crate::tui) fn save_param_move(&mut self, request: &ParamMove) {
        self.param_move = None;
        match self.try_save_param_move(request) {
            Ok(message) => {
                self.config.reload();
                self.sync_param_selections();
                self.select_entry(&ConfigEntry::Models(request.moved_entry()));
                self.notice = Some(Notice::success(self.mode.file_change_notice(message)));
                self.request_reload(None);
            }
            Err(message) => self.set_notice_error(message),
        }
    }

    fn try_save_param_move(&self, request: &ParamMove) -> Result<String, String> {
        let (path, stored) = self.unchanged_file(ConfigFileKind::ModelsIni)?;
        let label = ConfigFileKind::ModelsIni.label();
        let ParamMove { entry, to, .. } = request;
        let text = |error: crate::edit::FileEditError| error.to_string();
        let mut updated =
            models_ini::unset(stored, label, &entry.section, &entry.key).map_err(text)?;
        for old in request.replaces.iter().filter(|old| old.key != entry.key) {
            updated = models_ini::unset(&updated, label, to, &old.key).map_err(text)?;
        }
        updated = models_ini::set(&updated, label, to, &entry.key, &request.value).map_err(text)?;
        write_text_preserving_format(path, label, stored, &updated).map_err(text)?;
        Ok(format!(
            "{label}: {} von [{}] nach [{to}] verschoben.",
            entry.key, entry.section
        ))
    }

    fn confirm_param_move(&mut self) -> UiAction {
        match self.param_move.take() {
            Some(request) if !request.loading => UiAction::MoveParam(request),
            request => {
                self.param_move = request;
                UiAction::None
            }
        }
    }

    pub(in crate::tui) fn handle_move_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
            self.param_move = None;
        } else if matches!(key.code, KeyCode::Char('y' | 'Y')) {
            // Nicht mit Enter: Andere Modelle können dabei Werte verlieren.
            return self.confirm_param_move();
        }
        UiAction::None
    }

    pub(in crate::tui) fn handle_move_click(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
    ) -> UiAction {
        let (confirm, cancel) = move_button_rects(area);
        if rect_contains(confirm, column, row) {
            return self.confirm_param_move();
        }
        if rect_contains(cancel, column, row) {
            self.param_move = None;
        }
        UiAction::None
    }
}

pub(super) fn move_button_rects(area: Rect) -> (Rect, Rect) {
    popup_button_rects(
        popup_rect(area),
        PARAM_MOVE_LABEL,
        CONFIG_CONFIRM_CANCEL_LABEL,
    )
}

pub(in crate::tui) fn draw_move_popup(
    frame: &mut Frame,
    area: Rect,
    request: &ParamMove,
    state: &TuiState,
) {
    let entry = &request.entry;
    let parameter = sanitize_cell(&format!("{} = {}", entry.key, request.value));
    let mut content = vec![
        labeled_line("Parameter: ", parameter, theme::bold()),
        labeled_line("Von:  ", section_text(&entry.section), Style::new()),
        labeled_line("Nach: ", section_text(&request.to), theme::accent_bold()),
        Line::default(),
        Line::from(if request.to == "*" {
            "Gilt dann auch für alle anderen Modelle, die keinen eigenen Wert haben."
        } else {
            "Andere Modelle, die keinen eigenen Wert haben, verlieren ihn."
        }),
    ];
    for old in &request.replaces {
        let value = old.value.as_deref().unwrap_or("<redacted>");
        content.push(styled_line(
            sanitize_cell(&format!("Ersetzt am Ziel: {} = {value}", old.key)),
            theme::warning_bold(),
        ));
    }
    if let Some(note) = &request.note {
        content.push(styled_line(note.clone(), theme::warning()));
    }
    // Beim Verschieben ist immer `[*]` beteiligt.
    if let Some(warning) = state.section_unload_warning("*") {
        content.push(styled_line(sanitize_cell(&warning), theme::warning()));
    }
    draw_dialog_popup(
        frame,
        popup_rect(area),
        &state.mode.title("Parameter verschieben"),
        content,
        PARAM_MOVE_LABEL,
        CONFIG_CONFIRM_CANCEL_LABEL,
    );
}
