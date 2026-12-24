//! Neuen Parameter auswählen: Liste, Suche und Übergabe an die Werteingabe.

use super::*;
use crate::edit::is_sensitive_key;
use crate::params::{ParamSpec, ValueFormat, opencode_params, read_llama_options};
use crate::remove::model_pointers;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ParamPicker {
    pub(super) kind: ConfigFileKind,
    pub(super) model_id: String,
    /// Eintrag für alle Modelle (`[*]`) statt nur für dieses; nur `models.ini`.
    pub(super) global: bool,
    /// Pfad des Modells in `opencode.jsonc`.
    pointer: String,
    pub(super) specs: Vec<ParamSpec>,
    pub(in crate::tui) loading: bool,
    pub(super) query: String,
    /// Zeile in [`ParamPicker::rows`].
    pub(super) selected: usize,
    pub(super) table_state: TableState,
    pub(super) text_scroll: u16,
    /// Der Scrollbalken wird gerade gezogen.
    dragging: bool,
    pub(super) error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PickerRow {
    Group(String),
    Param(usize),
    /// Eingetippter Name, den die Liste nicht kennt.
    Custom(String),
}

/// Ob und wo ein Parameter schon gesetzt ist.
pub(super) enum ParamStatus {
    Unset,
    Set(ConfigEntry),
    /// Gilt über `[*]`, ist beim Modell selbst aber nicht gesetzt.
    Inherited(ConfigEntry),
    /// Objekt oder Liste mit eigenen Einträgen.
    Container,
}

/// Liest die Optionen von `llama-server` im Hintergrund.
pub(in crate::tui) fn spawn_llama_options(
    sender: Sender<WorkerEvent>,
    program: Option<PathBuf>,
    mode: RunMode,
) -> Result<(), String> {
    spawn_worker("llama-options", "Parameterliste", move || {
        let result = mode.sample_llama_options().map_or_else(
            || read_llama_options(program.as_deref().unwrap_or("llama-server".as_ref())),
            Ok,
        );
        let _ = sender.send(WorkerEvent::LlamaOptions(result));
    })
}

impl ParamPicker {
    pub(super) fn rows(&self) -> Vec<PickerRow> {
        let query = self.query.trim().trim_start_matches('-');
        let mut rows = Vec::new();
        if query.is_empty() {
            let mut group = None;
            for (index, spec) in self.specs.iter().enumerate() {
                if group != Some(&spec.group) {
                    group = Some(&spec.group);
                    rows.push(PickerRow::Group(spec.group.clone()));
                }
                rows.push(PickerRow::Param(index));
            }
            return rows;
        }
        let mut hits: Vec<(u8, usize)> = self
            .specs
            .iter()
            .enumerate()
            .filter_map(|(index, spec)| Some((spec.search_rank(query)?, index)))
            .collect();
        hits.sort();
        rows.extend(hits.iter().map(|(_, index)| PickerRow::Param(*index)));
        let known = self.specs.iter().any(|spec| spec.is_key(query));
        if !known && !query.contains(char::is_whitespace) {
            rows.push(PickerRow::Custom(query.to_owned()));
        }
        rows
    }

    pub(super) fn selected_spec(&self) -> Option<&ParamSpec> {
        match self.rows().get(self.selected)? {
            PickerRow::Param(index) => self.specs.get(*index),
            _ => None,
        }
    }

    /// Wählt die nächste Zeile ab `index` in Laufrichtung; Gruppentitel zählen nicht.
    fn select(&mut self, index: usize, forward: bool) {
        let rows = self.rows();
        let selectable = |index: &usize| !matches!(rows[*index], PickerRow::Group(_));
        let index = index.min(rows.len().saturating_sub(1));
        let after = (index..rows.len()).find(selectable);
        let before = (0..index).rev().find(selectable);
        let found = if forward {
            after.or(before)
        } else {
            Some(index)
                .filter(|index| *index < rows.len() && selectable(index))
                .or(before)
                .or(after)
        };
        self.selected = found.unwrap_or(0);
        // Beim ersten Eintrag auch den Gruppentitel darüber zeigen.
        if self.selected <= 1 {
            *self.table_state.offset_mut() = 0;
        }
        self.table_state.select(found);
        self.text_scroll = 0;
        self.error = None;
    }

    /// Springt an die Stelle des Scrollbalkens in Zeile `row`.
    fn scroll_to(&mut self, list: Rect, row: u16) {
        let total = self.rows().len();
        let visible = table_visible_rows(list);
        let Some(track) = scrollbar_area_for_list(list, total) else {
            return;
        };
        let last = usize::from(track.height.saturating_sub(1)).max(1);
        let position = usize::from(row.saturating_sub(track.y)).min(last);
        let offset = (total.saturating_sub(visible) * position + last / 2) / last;
        self.select(offset, true);
        *self.table_state.offset_mut() = offset;
    }

    fn set_specs(&mut self, specs: Vec<ParamSpec>) {
        self.specs = specs;
        self.loading = false;
        self.select(0, true);
    }

    fn section(&self) -> &str {
        if self.global { "*" } else { &self.model_id }
    }

    fn param_pointer(&self, name: &str) -> String {
        format!("{}/{}", self.pointer, name.replace('~', "~0"))
    }
}

impl TuiState {
    /// Öffnet die Auswahl für die Parameterliste `pane`.
    pub(in crate::tui) fn open_param_picker(&mut self, pane: Focus) -> UiAction {
        let Some(kind) = self.editable_file(pane) else {
            return UiAction::None;
        };
        self.focus = pane;
        let Some(model_id) = self.selected_model_id().map(str::to_owned) else {
            self.set_notice_error("Kein Modell ausgewählt.");
            return UiAction::None;
        };
        let mut picker = ParamPicker {
            kind,
            model_id,
            global: false,
            pointer: String::new(),
            specs: Vec::new(),
            loading: true,
            query: String::new(),
            selected: 0,
            table_state: TableState::default(),
            text_scroll: 0,
            dragging: false,
            error: None,
        };
        if kind == ConfigFileKind::ModelsIni {
            self.picker = Some(picker);
            return UiAction::LoadLlamaOptions;
        }
        let content = self.config.opencode.content.as_deref().unwrap_or_default();
        let pointers = model_pointers(content, &picker.model_id).unwrap_or_default();
        let provider = format!("/{}/", self.opencode_provider);
        let Some(pointer) = pointers
            .iter()
            .find(|pointer| pointer.contains(&provider))
            .or(pointers.first())
        else {
            self.set_notice_error(format!(
                "{} steht nicht in opencode.jsonc; dort zuerst das Modell anlegen.",
                picker.model_id
            ));
            return UiAction::None;
        };
        picker.pointer.clone_from(pointer);
        let container = pointer.split('/').nth(1).unwrap_or_default();
        picker.set_specs(opencode_params(container));
        self.picker = Some(picker);
        UiAction::None
    }

    pub(in crate::tui) fn apply_llama_options(&mut self, result: Result<Vec<ParamSpec>, String>) {
        let Some(picker) = &mut self.picker else {
            if let Some(edit) = &mut self.edit {
                edit.apply_llama_options(result);
            } else {
                self.apply_move_options(result);
            }
            return;
        };
        if picker.kind != ConfigFileKind::ModelsIni || !picker.loading {
            return;
        }
        match result {
            Ok(specs) => picker.set_specs(specs),
            Err(message) => {
                picker.loading = false;
                picker.error = Some(format!(
                    "{message} Ohne Liste lässt sich ein Name direkt eintippen."
                ));
            }
        }
    }

    pub(super) fn param_status(&self, picker: &ParamPicker, spec: &ParamSpec) -> ParamStatus {
        match picker.kind {
            ConfigFileKind::ModelsIni => {
                let find = |section: &str| {
                    self.config.models.entries.iter().find(|entry| {
                        matches!(entry, ConfigEntry::Models(entry)
                            if entry.section == section && spec.is_key(&entry.key))
                    })
                };
                match (find(picker.section()), find("*")) {
                    (Some(entry), _) => ParamStatus::Set(entry.clone()),
                    (None, Some(entry)) => ParamStatus::Inherited(entry.clone()),
                    (None, None) => ParamStatus::Unset,
                }
            }
            ConfigFileKind::OpencodeJsonc => {
                let pointer = picker.param_pointer(&spec.name);
                let below = format!("{pointer}/");
                self.config
                    .opencode
                    .entries
                    .iter()
                    .find_map(|entry| match entry {
                        ConfigEntry::Opencode(value) if value.pointer == pointer => {
                            Some(ParamStatus::Set(entry.clone()))
                        }
                        ConfigEntry::Opencode(value) if value.pointer.starts_with(&below) => {
                            Some(ParamStatus::Container)
                        }
                        _ => None,
                    })
                    .unwrap_or(ParamStatus::Unset)
            }
        }
    }

    /// Geht mit dem ausgewählten Parameter zur Werteingabe.
    fn pick_param(&mut self) {
        let Some(picker) = &self.picker else { return };
        let spec = match picker.rows().get(picker.selected) {
            Some(PickerRow::Param(index)) => picker.specs[*index].clone(),
            Some(PickerRow::Custom(name)) => ParamSpec {
                name: name.clone(),
                aliases: Vec::new(),
                group: String::new(),
                hint: String::new(),
                choices: Vec::new(),
                format: match picker.kind {
                    ConfigFileKind::ModelsIni => ValueFormat::Text,
                    ConfigFileKind::OpencodeJsonc => ValueFormat::Any,
                },
                text: Vec::new(),
            },
            _ => return,
        };
        match self.param_dialog(picker, spec) {
            Ok(dialog) => self.edit = Some(dialog),
            Err(message) => {
                if let Some(picker) = &mut self.picker {
                    picker.error = Some(message);
                }
            }
        }
    }

    fn param_dialog(
        &self,
        picker: &ParamPicker,
        spec: ParamSpec,
    ) -> Result<ConfigEditDialog, String> {
        if spec.name.split('/').any(is_sensitive_key) {
            return Err(
                "Sensible Werte werden in der TUI nicht bearbeitet; bitte das CLI mit --stdin verwenden."
                    .to_owned(),
            );
        }
        if spec.name.split('/').any(str::is_empty) {
            return Err("Der Name enthält einen leeren Teil vor oder nach /.".to_owned());
        }
        let (change, entry) = match self.param_status(picker, &spec) {
            ParamStatus::Set(entry) => (ConfigChange::Edit, entry),
            ParamStatus::Container => {
                return Err(format!(
                    "{} ist schon gesetzt; die einzelnen Werte stehen in der Parameterliste.",
                    spec.name
                ));
            }
            ParamStatus::Unset | ParamStatus::Inherited(_) => {
                let entry = match picker.kind {
                    ConfigFileKind::ModelsIni => ConfigEntry::Models(models_ini::Entry {
                        section: picker.section().to_owned(),
                        key: spec.name.clone(),
                        value: None,
                        sensitive: false,
                    }),
                    ConfigFileKind::OpencodeJsonc => {
                        let pointer = picker.param_pointer(&spec.name);
                        let content = self.config.opencode.content.as_deref();
                        let label = picker.kind.label();
                        // Leere Objekte und Listen fehlen in der Parameterliste.
                        if opencode::exists(content.unwrap_or_default(), label, &pointer)
                            .map_err(|error| error.to_string())?
                        {
                            return Err(format!("{} ist schon vorhanden.", spec.name));
                        }
                        ConfigEntry::Opencode(opencode::Entry {
                            pointer,
                            kind: match spec.format {
                                ValueFormat::Number => opencode::ScalarKind::Number,
                                ValueFormat::Boolean => opencode::ScalarKind::Boolean,
                                _ => opencode::ScalarKind::String,
                            },
                            value: None,
                            sensitive: false,
                        })
                    }
                };
                (ConfigChange::Add, entry)
            }
        };
        let mut dialog = ConfigEditDialog::new(picker.kind, entry, change);
        dialog.format = spec.format;
        // Eingetippte Namen haben keinen Text.
        dialog.describe(Some(&spec).filter(|spec| !spec.text.is_empty()));
        Ok(dialog)
    }

    pub(in crate::tui) fn handle_picker_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c || key.code == KeyCode::Esc {
            self.picker = None;
            return UiAction::None;
        }
        let page = usize::from(picker_page(self.last_area, self.picker.as_ref()));
        let Some(picker) = &mut self.picker else {
            return UiAction::None;
        };
        let selected = picker.selected;
        match key.code {
            KeyCode::Enter => self.pick_param(),
            KeyCode::Tab | KeyCode::BackTab => self.toggle_picker_section(),
            KeyCode::Up => picker.select(selected.saturating_sub(1), false),
            KeyCode::Down => picker.select(selected + 1, true),
            KeyCode::PageUp => picker.select(selected.saturating_sub(page), false),
            KeyCode::PageDown => picker.select(selected + page, true),
            KeyCode::Home => picker.select(0, true),
            KeyCode::End => picker.select(usize::MAX, false),
            KeyCode::Left => picker.text_scroll = picker.text_scroll.saturating_sub(3),
            // Das Zeichnen begrenzt auf die Länge des Texts.
            KeyCode::Right => picker.text_scroll = picker.text_scroll.saturating_add(3),
            KeyCode::Backspace => {
                picker.query.pop();
                picker.select(0, true);
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                picker.query.push(character);
                picker.select(0, true);
            }
            _ => {}
        }
        UiAction::None
    }

    fn toggle_picker_section(&mut self) {
        if let Some(picker) = &mut self.picker
            && picker.kind == ConfigFileKind::ModelsIni
        {
            picker.global = !picker.global;
            picker.error = None;
        }
    }

    pub(in crate::tui) fn handle_picker_click(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
    ) -> UiAction {
        let Some(picker) = &mut self.picker else {
            return UiAction::None;
        };
        let layout = PickerLayout::compute(area);
        let track = scrollbar_area_for_list(layout.list, picker.rows().len());
        picker.dragging = track.is_some_and(|track| rect_contains(track, column, row));
        if picker.dragging {
            picker.scroll_to(layout.list, row);
            return UiAction::None;
        }
        let (confirm, cancel) =
            popup_button_rects(layout.popup, PICKER_CONFIRM_LABEL, PICKER_CANCEL_LABEL);
        if rect_contains(confirm, column, row) {
            self.pick_param();
        } else if rect_contains(cancel, column, row) {
            self.picker = None;
        } else if rect_contains(layout.target, column, row) {
            self.toggle_picker_section();
        } else if let Some(index) =
            table_row_at(layout.list, picker.table_state.offset(), column, row)
            && matches!(
                picker.rows().get(index),
                Some(PickerRow::Param(_) | PickerRow::Custom(_))
            )
        {
            if index == picker.selected {
                self.pick_param();
            } else {
                picker.select(index, true);
            }
        }
        UiAction::None
    }

    pub(in crate::tui) fn handle_picker_drag(&mut self, row: u16, area: Rect) {
        if let Some(picker) = self.picker.as_mut().filter(|picker| picker.dragging) {
            picker.scroll_to(PickerLayout::compute(area).list, row);
        }
    }

    pub(in crate::tui) fn handle_picker_scroll(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
        delta: isize,
    ) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let layout = PickerLayout::compute(area);
        if rect_contains(layout.list, column, row) {
            let index = picker.selected.saturating_add_signed(delta * 3);
            picker.select(index, delta > 0);
        } else if rect_contains(layout.text, column, row) {
            picker.text_scroll = picker.text_scroll.saturating_add_signed(delta as i16 * 3);
        }
    }
}
