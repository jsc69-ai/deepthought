//! Geladene Konfigurationsdateien und Auswahl in den Parameterlisten.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum ConfigFileKind {
    ModelsIni,
    OpencodeJsonc,
}

impl ConfigFileKind {
    pub(in crate::tui) fn label(self) -> &'static str {
        match self {
            ConfigFileKind::ModelsIni => "models.ini",
            ConfigFileKind::OpencodeJsonc => "opencode.jsonc",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) enum ConfigEntry {
    Models(models_ini::Entry),
    Opencode(opencode::Entry),
}

impl ConfigEntry {
    pub(in crate::tui) fn label(&self) -> String {
        match self {
            ConfigEntry::Models(entry) => format!("[{}] {}", entry.section, entry.key),
            ConfigEntry::Opencode(entry) => entry.pointer.clone(),
        }
    }

    pub(in crate::tui) fn sensitive(&self) -> bool {
        match self {
            ConfigEntry::Models(entry) => entry.sensitive,
            ConfigEntry::Opencode(entry) => entry.sensitive,
        }
    }

    pub(in crate::tui) fn raw_value(&self) -> Option<&str> {
        match self {
            ConfigEntry::Models(entry) => entry.value.as_deref(),
            ConfigEntry::Opencode(entry) => entry.value.as_deref(),
        }
    }

    pub(in crate::tui) fn display_value(&self) -> String {
        match self.raw_value() {
            Some(value) => sanitize_cell(value),
            None => "<redacted>".to_owned(),
        }
    }

    /// Mögliche Werte, soweit sie sich aus dem Typ ergeben.
    pub(super) fn known_values(&self) -> Vec<String> {
        match self {
            ConfigEntry::Opencode(entry) if entry.kind == opencode::ScalarKind::Boolean => {
                vec!["true".to_owned(), "false".to_owned()]
            }
            _ => Vec::new(),
        }
    }

    pub(in crate::tui) fn initial_input(&self) -> String {
        self.raw_value().unwrap_or_default().to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ConfigFileState {
    pub(in crate::tui) kind: ConfigFileKind,
    pub(in crate::tui) path: Option<PathBuf>,
    pub(in crate::tui) content: Option<String>,
    pub(in crate::tui) entries: Vec<ConfigEntry>,
    pub(in crate::tui) error: Option<String>,
}

impl ConfigFileState {
    pub(in crate::tui) fn new(kind: ConfigFileKind, path: Option<PathBuf>) -> Self {
        Self {
            kind,
            path,
            content: None,
            entries: Vec::new(),
            error: None,
        }
    }

    pub(in crate::tui) fn load(&mut self) {
        let Some(path) = &self.path else {
            self.content = None;
            self.entries.clear();
            self.error = None;
            return;
        };
        let label = self.kind.label();
        match read_text(path, label) {
            Ok(content) => {
                let entries = match self.kind {
                    ConfigFileKind::ModelsIni => models_ini::list_entries(&content, label)
                        .map(|items| items.into_iter().map(ConfigEntry::Models).collect()),
                    ConfigFileKind::OpencodeJsonc => opencode::list_entries(&content, label)
                        .map(|items| items.into_iter().map(ConfigEntry::Opencode).collect()),
                };
                match entries {
                    Ok(entries) => {
                        self.content = Some(content);
                        self.entries = entries;
                        self.error = None;
                    }
                    Err(error) => {
                        self.content = None;
                        self.entries.clear();
                        self.error = Some(error.to_string());
                    }
                }
            }
            Err(error) => {
                self.content = None;
                self.entries.clear();
                self.error = Some(error.to_string());
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ConfigState {
    pub(in crate::tui) models: ConfigFileState,
    pub(in crate::tui) opencode: ConfigFileState,
    /// VRAM-Bedarf je Model-ID, sobald der Worker ihn geschätzt hat.
    pub(in crate::tui) needs: ModelNeeds,
    /// Dateien wurden neu gelesen; die Schätzung steht noch aus.
    pub(super) needs_due: bool,
    pub(super) needs_seq: u64,
}

impl ConfigState {
    pub(in crate::tui) fn new() -> Self {
        Self {
            models: ConfigFileState::new(ConfigFileKind::ModelsIni, None),
            opencode: ConfigFileState::new(ConfigFileKind::OpencodeJsonc, None),
            needs: ModelNeeds::new(),
            needs_due: false,
            needs_seq: 0,
        }
    }

    pub(in crate::tui) fn file(&self, kind: ConfigFileKind) -> &ConfigFileState {
        match kind {
            ConfigFileKind::ModelsIni => &self.models,
            ConfigFileKind::OpencodeJsonc => &self.opencode,
        }
    }

    pub(in crate::tui) fn reload(&mut self) {
        self.models.load();
        self.opencode.load();
        self.needs_due = true;
    }
}

pub(in crate::tui) fn decode_pointer_segments(pointer: &str) -> Vec<String> {
    pointer
        .split('/')
        .skip(1)
        .map(|segment| segment.replace("~1", "/").replace("~0", "~"))
        .collect()
}

pub(in crate::tui) fn pointer_targets_model(pointer: &str, model_id: &str) -> bool {
    let segments = decode_pointer_segments(pointer);
    segments
        .windows(2)
        .any(|pair| pair[0] == "models" && pair[1] == model_id)
}

pub(in crate::tui) fn opencode_param_label(pointer: &str, model_id: &str) -> String {
    let segments = decode_pointer_segments(pointer);
    if let Some(position) = segments
        .windows(2)
        .position(|pair| pair[0] == "models" && pair[1] == model_id)
    {
        let rest = &segments[position + 2..];
        if rest.is_empty() {
            model_id.to_owned()
        } else {
            rest.join("/")
        }
    } else {
        pointer.to_owned()
    }
}

impl TuiState {
    pub(in crate::tui) fn configure_files(
        &mut self,
        models_ini: Option<PathBuf>,
        opencode_jsonc: Option<PathBuf>,
    ) {
        self.config.models.path = models_ini;
        self.config.opencode.path = opencode_jsonc;
        self.config.reload();
        self.sync_param_selections();
    }

    pub(in crate::tui) fn reload_config(&mut self) {
        self.config.reload();
        self.sync_param_selections();
        let error = self
            .config
            .models
            .error
            .clone()
            .or_else(|| self.config.opencode.error.clone());
        match error {
            Some(message) => self.notice = Some(Notice::error(message)),
            None => {
                self.notice = Some(Notice::info("Konfiguration neu geladen.".to_owned()));
            }
        }
    }

    pub(in crate::tui) fn llama_entries(&self) -> Vec<models_ini::Entry> {
        let Some(model_id) = self.selected_model_id() else {
            return Vec::new();
        };
        self.config
            .models
            .entries
            .iter()
            .filter_map(|entry| match entry {
                ConfigEntry::Models(model_entry)
                    if model_entry.section == model_id || model_entry.section == "*" =>
                {
                    Some(model_entry.clone())
                }
                _ => None,
            })
            .collect()
    }

    pub(in crate::tui) fn opencode_entries(&self) -> Vec<opencode::Entry> {
        let Some(model_id) = self.selected_model_id() else {
            return Vec::new();
        };
        self.config
            .opencode
            .entries
            .iter()
            .filter_map(|entry| match entry {
                ConfigEntry::Opencode(opencode_entry)
                    if pointer_targets_model(&opencode_entry.pointer, model_id) =>
                {
                    Some(opencode_entry.clone())
                }
                _ => None,
            })
            .collect()
    }

    pub(in crate::tui) fn sync_param_selections(&mut self) {
        let llama_len = self.llama_entries().len();
        if llama_len == 0 {
            self.llama_selected = 0;
            self.llama_table_state.select(None);
        } else {
            self.llama_selected = self.llama_selected.min(llama_len - 1);
            self.llama_table_state.select(Some(self.llama_selected));
        }
        let opencode_len = self.opencode_entries().len();
        if opencode_len == 0 {
            self.opencode_selected = 0;
            self.opencode_table_state.select(None);
        } else {
            self.opencode_selected = self.opencode_selected.min(opencode_len - 1);
            self.opencode_table_state
                .select(Some(self.opencode_selected));
        }
    }

    /// Wählt den Eintrag in seiner Liste aus, sofern er dort steht.
    pub(super) fn select_entry(&mut self, entry: &ConfigEntry) {
        let (index, llama) = match entry {
            ConfigEntry::Models(entry) => {
                let same = |other: &models_ini::Entry| {
                    other.section == entry.section && other.key == entry.key
                };
                (self.llama_entries().iter().position(same), true)
            }
            ConfigEntry::Opencode(entry) => {
                let same = |other: &opencode::Entry| {
                    other.pointer == entry.pointer
                        || other.pointer.starts_with(&format!("{}/", entry.pointer))
                };
                (self.opencode_entries().iter().position(same), false)
            }
        };
        if let Some(index) = index {
            self.select_param_index(index, llama);
        }
    }

    pub(in crate::tui) fn reset_param_selections(&mut self) {
        self.llama_selected = 0;
        self.opencode_selected = 0;
        self.sync_param_selections();
    }

    pub(in crate::tui) fn handle_param_key(&mut self, key: KeyEvent, llama: bool) -> UiAction {
        let pane = if llama {
            Focus::LlamaParams
        } else {
            Focus::OpencodeParams
        };
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.select_param_relative(-1, llama),
            KeyCode::Down | KeyCode::Char('j') => self.select_param_relative(1, llama),
            KeyCode::PageUp => self.select_param_relative(-10, llama),
            KeyCode::PageDown => self.select_param_relative(10, llama),
            KeyCode::Home => self.select_param_index(0, llama),
            KeyCode::End => {
                let len = if llama {
                    self.llama_entries().len()
                } else {
                    self.opencode_entries().len()
                };
                self.select_param_index(len.saturating_sub(1), llama);
            }
            KeyCode::Enter | KeyCode::Char('e' | 'E') => return self.open_param_edit(pane),
            KeyCode::Char('n' | 'N') => return self.open_param_picker(pane),
            KeyCode::Char('v' | 'V') if llama => return self.request_param_move(),
            KeyCode::Delete => self.request_param_removal(pane),
            _ => {}
        }
        UiAction::None
    }

    pub(in crate::tui) fn select_param_relative(&mut self, delta: isize, llama: bool) {
        let len = if llama {
            self.llama_entries().len()
        } else {
            self.opencode_entries().len()
        };
        if len == 0 {
            return;
        }
        let selected = if llama {
            self.llama_selected
        } else {
            self.opencode_selected
        };
        let next = selected.saturating_add_signed(delta).min(len - 1);
        self.select_param_index(next, llama);
    }

    pub(in crate::tui) fn select_param_index(&mut self, index: usize, llama: bool) {
        let len = if llama {
            self.llama_entries().len()
        } else {
            self.opencode_entries().len()
        };
        if len == 0 {
            if llama {
                self.llama_selected = 0;
                self.llama_table_state.select(None);
            } else {
                self.opencode_selected = 0;
                self.opencode_table_state.select(None);
            }
            return;
        }
        let clamped = index.min(len - 1);
        if llama {
            self.llama_selected = clamped;
            self.llama_table_state.select(Some(clamped));
        } else {
            self.opencode_selected = clamped;
            self.opencode_table_state.select(Some(clamped));
        }
    }

    /// Klick in eine Parameterliste: wählt aus; ein zweiter Klick bearbeitet.
    pub(in crate::tui) fn handle_param_click(
        &mut self,
        pane: Focus,
        pane_area: Rect,
        column: u16,
        row: u16,
    ) -> UiAction {
        let llama = pane == Focus::LlamaParams;
        let (len, offset, selected) = if llama {
            (
                self.llama_entries().len(),
                self.llama_table_state.offset(),
                self.llama_selected,
            )
        } else {
            (
                self.opencode_entries().len(),
                self.opencode_table_state.offset(),
                self.opencode_selected,
            )
        };
        let add = add_button_rect(pane_area, &param_panel_title(pane, len));
        if add.is_some_and(|rect| rect_contains(rect, column, row)) {
            return self.open_param_picker(pane);
        }
        let clicked = table_row_at(pane_area, offset, column, row).filter(|index| *index < len);
        match clicked {
            Some(index) if self.focus == pane && selected == index => {
                return self.open_param_edit(pane);
            }
            Some(index) => {
                self.focus = pane;
                self.select_param_index(index, llama);
            }
            None => self.focus = pane,
        }
        UiAction::None
    }
}
