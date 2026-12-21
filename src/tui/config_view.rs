//! Parameterbereiche für `models.ini`/`opencode.jsonc`: Zustand, Eingabe und Darstellung.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ConfigFileKind {
    ModelsIni,
    OpencodeJsonc,
}

impl ConfigFileKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            ConfigFileKind::ModelsIni => "models.ini",
            ConfigFileKind::OpencodeJsonc => "opencode.jsonc",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ConfigEntry {
    Models(models_ini::Entry),
    Opencode(opencode::Entry),
}

impl ConfigEntry {
    pub(super) fn label(&self) -> String {
        match self {
            ConfigEntry::Models(entry) => format!("[{}] {}", entry.section, entry.key),
            ConfigEntry::Opencode(entry) => entry.pointer.clone(),
        }
    }

    pub(super) fn sensitive(&self) -> bool {
        match self {
            ConfigEntry::Models(entry) => entry.sensitive,
            ConfigEntry::Opencode(entry) => entry.sensitive,
        }
    }

    pub(super) fn raw_value(&self) -> Option<&str> {
        match self {
            ConfigEntry::Models(entry) => entry.value.as_deref(),
            ConfigEntry::Opencode(entry) => entry.value.as_deref(),
        }
    }

    pub(super) fn display_value(&self) -> String {
        match self.raw_value() {
            Some(value) => sanitize_cell(value),
            None => "<redacted>".to_owned(),
        }
    }

    pub(super) fn initial_input(&self) -> String {
        self.raw_value().unwrap_or_default().to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConfigFileState {
    pub(super) kind: ConfigFileKind,
    pub(super) path: Option<PathBuf>,
    pub(super) content: Option<String>,
    pub(super) entries: Vec<ConfigEntry>,
    pub(super) error: Option<String>,
}

impl ConfigFileState {
    pub(super) fn new(kind: ConfigFileKind, path: Option<PathBuf>) -> Self {
        Self {
            kind,
            path,
            content: None,
            entries: Vec::new(),
            error: None,
        }
    }

    pub(super) fn load(&mut self) {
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
pub(super) struct ConfigState {
    pub(super) models: ConfigFileState,
    pub(super) opencode: ConfigFileState,
}

impl ConfigState {
    pub(super) fn new() -> Self {
        Self {
            models: ConfigFileState::new(ConfigFileKind::ModelsIni, None),
            opencode: ConfigFileState::new(ConfigFileKind::OpencodeJsonc, None),
        }
    }

    pub(super) fn file(&self, kind: ConfigFileKind) -> &ConfigFileState {
        match kind {
            ConfigFileKind::ModelsIni => &self.models,
            ConfigFileKind::OpencodeJsonc => &self.opencode,
        }
    }

    pub(super) fn reload(&mut self) {
        self.models.load();
        self.opencode.load();
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConfigEditDialog {
    pub(super) kind: ConfigFileKind,
    pub(super) entry: ConfigEntry,
    pub(super) input: String,
    pub(super) error: Option<String>,
}

impl TuiState {
    pub(super) fn configure_files(
        &mut self,
        models_ini: Option<PathBuf>,
        opencode_jsonc: Option<PathBuf>,
    ) {
        self.config.models.path = models_ini;
        self.config.opencode.path = opencode_jsonc;
        self.config.reload();
        self.sync_param_selections();
    }

    pub(super) fn reload_config(&mut self) {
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

    pub(super) fn open_param_edit(&mut self, pane: Focus) {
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

    pub(super) fn save_config_edit(&mut self, edit: ConfigEditDialog) {
        match self.try_save_config_edit(&edit) {
            Ok(message) => {
                self.edit = None;
                self.config_confirm = None;
                self.config.reload();
                self.sync_param_selections();
                self.notice = Some(Notice::success(message));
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

    pub(super) fn try_save_config_edit(&self, edit: &ConfigEditDialog) -> Result<String, String> {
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
        if changed {
            Ok(format!("{label}: {target} gespeichert."))
        } else {
            Ok(format!("{label}: {target} unverändert."))
        }
    }
}

impl TuiState {
    pub(super) fn llama_entries(&self) -> Vec<models_ini::Entry> {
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

    pub(super) fn opencode_entries(&self) -> Vec<opencode::Entry> {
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

    pub(super) fn sync_param_selections(&mut self) {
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

    pub(super) fn reset_param_selections(&mut self) {
        self.llama_selected = 0;
        self.opencode_selected = 0;
        self.sync_param_selections();
    }
}

impl TuiState {
    pub(super) fn handle_param_key(&mut self, key: KeyEvent, llama: bool) -> UiAction {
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
            KeyCode::Enter | KeyCode::Char('e' | 'E') => {
                self.open_param_edit(if llama {
                    Focus::LlamaParams
                } else {
                    Focus::OpencodeParams
                });
            }
            _ => {}
        }
        UiAction::None
    }

    pub(super) fn select_param_relative(&mut self, delta: isize, llama: bool) {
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

    pub(super) fn select_param_index(&mut self, index: usize, llama: bool) {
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

    pub(super) fn handle_edit_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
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

    pub(super) fn handle_config_confirm_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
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
}

pub(super) fn decode_pointer_segments(pointer: &str) -> Vec<String> {
    pointer
        .split('/')
        .skip(1)
        .map(|segment| segment.replace("~1", "/").replace("~0", "~"))
        .collect()
}

pub(super) fn pointer_targets_model(pointer: &str, model_id: &str) -> bool {
    let segments = decode_pointer_segments(pointer);
    segments
        .windows(2)
        .any(|pair| pair[0] == "models" && pair[1] == model_id)
}

pub(super) fn opencode_param_label(pointer: &str, model_id: &str) -> String {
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

pub(super) fn build_param_table<'a>(
    block: Block<'a>,
    rows: Vec<Row<'a>>,
    focused: bool,
) -> Table<'a> {
    let header = Row::new(vec![Cell::from("Parameter"), Cell::from("Wert")])
        .style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD));
    Table::new(rows, [Constraint::Fill(2), Constraint::Fill(3)])
        .header(header)
        .block(block)
        .column_spacing(1)
        .highlight_symbol("> ")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(focused_table_style(focused))
}

pub(super) fn draw_llama_params(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let entries = state.llama_entries();
    let (path_configured, error) = {
        let file = &state.config.models;
        (file.path.is_some(), file.error.clone())
    };
    let focused = state.focus == Focus::LlamaParams;
    let border = if focused {
        Style::new().fg(Color::Cyan)
    } else if !path_configured || error.is_some() {
        Style::new().fg(Color::Yellow)
    } else {
        Style::new().fg(Color::Gray)
    };
    let block = Block::bordered()
        .title(format!(" llama · models.ini ({}) ", entries.len()))
        .border_style(border);
    if !path_configured {
        frame.render_widget(
            Paragraph::new("models.ini ist in der Tool-Konfiguration nicht konfiguriert.")
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }
    if let Some(error) = error {
        frame.render_widget(
            Paragraph::new(sanitize_cell(&error))
                .style(Style::new().fg(Color::Red).add_modifier(Modifier::BOLD))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new("Keine Parameter für dieses Modell.")
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let rows: Vec<Row> = entries
        .iter()
        .map(|entry| {
            let label = if entry.section == "*" {
                format!("[*] {}", entry.key)
            } else {
                entry.key.clone()
            };
            let redacted = entry.sensitive || entry.value.is_none();
            let value_style = if redacted {
                Style::new().fg(Color::Yellow)
            } else {
                Style::new()
            };
            let value = match (&entry.value, entry.sensitive) {
                (Some(value), false) => sanitize_cell(value),
                _ => "<redacted>".to_owned(),
            };
            Row::new(vec![
                Cell::from(sanitize_cell(&label)),
                Cell::from(value).style(value_style),
            ])
        })
        .collect();
    let overflow = entries.len() > table_visible_rows(area);
    let block = if overflow {
        block.padding(Padding::right(1))
    } else {
        block
    };
    let total = entries.len();
    let table = build_param_table(block, rows, focused);
    frame.render_stateful_widget(table, area, &mut state.llama_table_state);
    draw_table_scrollbar(frame, area, total, state.llama_table_state.offset());
}

pub(super) fn draw_opencode_params(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let entries = state.opencode_entries();
    let model_id = state.selected_model_id().map(str::to_owned);
    let (path_configured, error) = {
        let file = &state.config.opencode;
        (file.path.is_some(), file.error.clone())
    };
    let focused = state.focus == Focus::OpencodeParams;
    let border = if focused {
        Style::new().fg(Color::Cyan)
    } else if !path_configured || error.is_some() {
        Style::new().fg(Color::Yellow)
    } else {
        Style::new().fg(Color::Gray)
    };
    let block = Block::bordered()
        .title(format!(" OpenCode · opencode.jsonc ({}) ", entries.len()))
        .border_style(border);
    if !path_configured {
        frame.render_widget(
            Paragraph::new("opencode.jsonc ist in der Tool-Konfiguration nicht konfiguriert.")
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }
    if let Some(error) = error {
        frame.render_widget(
            Paragraph::new(sanitize_cell(&error))
                .style(Style::new().fg(Color::Red).add_modifier(Modifier::BOLD))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }
    let Some(model_id) = model_id else {
        frame.render_widget(
            Paragraph::new("Kein Modell ausgewählt.")
                .style(Style::new().fg(Color::Gray))
                .block(block),
            area,
        );
        return;
    };
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new("Keine Parameter für dieses Modell.")
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let rows: Vec<Row> = entries
        .iter()
        .map(|entry| {
            let label = opencode_param_label(&entry.pointer, &model_id);
            let redacted = entry.sensitive || entry.value.is_none();
            let value_style = if redacted {
                Style::new().fg(Color::Yellow)
            } else {
                Style::new()
            };
            let value = match (&entry.value, entry.sensitive) {
                (Some(value), false) => sanitize_cell(value),
                _ => "<redacted>".to_owned(),
            };
            Row::new(vec![
                Cell::from(sanitize_cell(&label)),
                Cell::from(value).style(value_style),
            ])
        })
        .collect();
    let overflow = entries.len() > table_visible_rows(area);
    let block = if overflow {
        block.padding(Padding::right(1))
    } else {
        block
    };
    let total = entries.len();
    let table = build_param_table(block, rows, focused);
    frame.render_stateful_widget(table, area, &mut state.opencode_table_state);
    draw_table_scrollbar(frame, area, total, state.opencode_table_state.offset());
}

pub(super) fn draw_config_edit_popup(frame: &mut Frame, area: Rect, dialog: &ConfigEditDialog) {
    let popup = edit_popup_area(area);
    let mut content = vec![
        Line::from(vec![
            Span::raw("Datei: "),
            Span::styled(
                dialog.kind.label().to_owned(),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("Eintrag: "),
            Span::styled(
                sanitize_cell(&dialog.entry.label()),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::raw("> "),
            Span::styled(
                format!("{}▏", sanitize_cell(&dialog.input)),
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
    ];
    if let Some(error) = &dialog.error {
        content.push(Line::from(Span::styled(
            sanitize_cell(error),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        )));
    } else {
        content.push(Line::from(""));
    }
    draw_dialog_popup(
        frame,
        popup,
        "Eintrag bearbeiten",
        content,
        EDIT_CONFIRM_LABEL,
        EDIT_CANCEL_LABEL,
    );
}

pub(super) fn draw_config_confirm_popup(frame: &mut Frame, area: Rect, dialog: &ConfigEditDialog) {
    let popup = config_confirm_popup_area(area);
    let new_value = if dialog.input.is_empty() {
        "(leer)".to_owned()
    } else {
        sanitize_cell(&dialog.input)
    };
    let content = vec![
        Line::from(vec![
            Span::raw("Datei: "),
            Span::styled(
                dialog.kind.label().to_owned(),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::raw("Eintrag: "),
            Span::styled(
                sanitize_cell(&dialog.entry.label()),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(format!("Bisher: {}", dialog.entry.display_value())),
        Line::from(vec![
            Span::raw("Neu: "),
            Span::styled(
                new_value,
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(
            "Schreiben? Die Datei wird atomar ersetzt; Kommentare und Rechte bleiben erhalten.",
        ),
    ];
    draw_dialog_popup(
        frame,
        popup,
        "Bestätigung",
        content,
        CONFIG_CONFIRM_LABEL,
        CONFIG_CONFIRM_CANCEL_LABEL,
    );
}
