//! Interaktive Terminal-Oberfläche (SSH-TUI) auf Basis von `ratatui`.
//!
//! Die TUI verwendet dieselbe [`Manager`](crate::app::Manager)-Logik und
//! dieselbe Wechselsperre wie das CLI. Netzwerkzugriffe laufen in einfachen
//! Hintergrundthreads; der Hauptthread zeichnet und verarbeitet Tastatureingaben.
//! Ein Modellwechsel wird erst nach ausdrücklicher Bestätigung gestartet und
//! kann während seines Laufs nicht durch Beenden abgebrochen werden.

use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Cell, Clear, HighlightSpacing, Paragraph, Row, Table, TableState, Wrap,
};
use ratatui::{DefaultTerminal, Frame};

use crate::app::{
    BackendError, Manager, ModelState, Phase, RouterBackend, Snapshot, SwitchFailure,
    SwitchOptions, SwitchOutcome, SystemClock,
};
use crate::cli::{describe_unknown, summarize_snapshot};
use crate::edit::{read_text, write_text_preserving_format};
use crate::lock::{LockError, SwitchLock};
use crate::{models_ini, opencode};

pub const NOT_INTERACTIVE_MESSAGE: &str =
    "TUI benötigt ein interaktives Terminal (stdin und stdout müssen ein Terminal sein).";

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 14;
const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(100);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Einstellungen der TUI.
#[derive(Debug, Clone)]
pub struct TuiOptions {
    /// Anzeige der Router-URL im Kopfbereich (validiert, ohne Zugangsdaten).
    pub router_url: String,
    /// Timeouts und Poll-Abstand für bestätigte Modellwechsel.
    pub switch: SwitchOptions,
    /// Abstand automatischer Statusaktualisierungen, solange kein Dialog offen ist.
    pub refresh_interval: Duration,
    /// Konfigurierter Pfad zur `models.ini` für die Anzeige/Bearbeitung in der TUI.
    pub models_ini: Option<PathBuf>,
    /// Konfigurierter Pfad zur `opencode.jsonc` für die Anzeige/Bearbeitung in der TUI.
    pub opencode_jsonc: Option<PathBuf>,
}

impl Default for TuiOptions {
    fn default() -> Self {
        Self {
            router_url: String::new(),
            switch: SwitchOptions::default(),
            refresh_interval: Duration::from_secs(5),
            models_ini: None,
            opencode_jsonc: None,
        }
    }
}

/// Prüft, ob stdin und stdout an einem Terminal hängen.
pub fn terminal_is_interactive() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Startet die TUI und kehrt nach normaler Beendigung mit restauriertem Terminal zurück.
pub fn run<B>(backend: Arc<B>, options: TuiOptions) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    if !terminal_is_interactive() {
        return Err(NOT_INTERACTIVE_MESSAGE.to_owned());
    }

    let mut terminal = ratatui::try_init().map_err(|error| {
        ratatui::restore();
        format!("Terminal konnte nicht initialisiert werden: {error}")
    })?;
    let result = run_loop(&mut terminal, backend, options);
    ratatui::restore();
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Notice {
    kind: NoticeKind,
    text: String,
}

impl Notice {
    fn info(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Info,
            text: text.into(),
        }
    }

    fn success(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Success,
            text: text.into(),
        }
    }

    fn error(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Error,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainView {
    Inventory,
    Config,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConfigFileKind {
    ModelsIni,
    OpencodeJsonc,
}

impl ConfigFileKind {
    fn label(self) -> &'static str {
        match self {
            ConfigFileKind::ModelsIni => "models.ini",
            ConfigFileKind::OpencodeJsonc => "opencode.jsonc",
        }
    }

    fn next(self) -> Self {
        match self {
            ConfigFileKind::ModelsIni => ConfigFileKind::OpencodeJsonc,
            ConfigFileKind::OpencodeJsonc => ConfigFileKind::ModelsIni,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ConfigEntry {
    Models(models_ini::Entry),
    Opencode(opencode::Entry),
}

impl ConfigEntry {
    fn label(&self) -> String {
        match self {
            ConfigEntry::Models(entry) => format!("[{}] {}", entry.section, entry.key),
            ConfigEntry::Opencode(entry) => entry.pointer.clone(),
        }
    }

    fn sensitive(&self) -> bool {
        match self {
            ConfigEntry::Models(entry) => entry.sensitive,
            ConfigEntry::Opencode(entry) => entry.sensitive,
        }
    }

    fn raw_value(&self) -> Option<&str> {
        match self {
            ConfigEntry::Models(entry) => entry.value.as_deref(),
            ConfigEntry::Opencode(entry) => entry.value.as_deref(),
        }
    }

    fn display_value(&self) -> String {
        match self.raw_value() {
            Some(value) => sanitize_cell(value),
            None => "<redacted>".to_owned(),
        }
    }

    fn initial_input(&self) -> String {
        self.raw_value().unwrap_or_default().to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigFileState {
    kind: ConfigFileKind,
    path: Option<PathBuf>,
    content: Option<String>,
    entries: Vec<ConfigEntry>,
    error: Option<String>,
}

impl ConfigFileState {
    fn new(kind: ConfigFileKind, path: Option<PathBuf>) -> Self {
        Self {
            kind,
            path,
            content: None,
            entries: Vec::new(),
            error: None,
        }
    }

    fn load(&mut self) {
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
struct ConfigState {
    models: ConfigFileState,
    opencode: ConfigFileState,
    active: ConfigFileKind,
    selected: usize,
    table_state: TableState,
}

impl ConfigState {
    fn new() -> Self {
        Self {
            models: ConfigFileState::new(ConfigFileKind::ModelsIni, None),
            opencode: ConfigFileState::new(ConfigFileKind::OpencodeJsonc, None),
            active: ConfigFileKind::ModelsIni,
            selected: 0,
            table_state: TableState::new(),
        }
    }

    fn file(&self, kind: ConfigFileKind) -> &ConfigFileState {
        match kind {
            ConfigFileKind::ModelsIni => &self.models,
            ConfigFileKind::OpencodeJsonc => &self.opencode,
        }
    }

    fn active_file(&self) -> &ConfigFileState {
        self.file(self.active)
    }

    fn reload(&mut self) {
        self.models.load();
        self.opencode.load();
        self.sync_selection();
    }

    fn sync_selection(&mut self) {
        let len = self.active_file().entries.len();
        if len == 0 {
            self.selected = 0;
            self.table_state.select(None);
        } else {
            self.selected = self.selected.min(len - 1);
            self.table_state.select(Some(self.selected));
        }
    }

    fn switch_file(&mut self, kind: ConfigFileKind) {
        if self.active == kind {
            return;
        }
        self.active = kind;
        self.selected = 0;
        self.table_state.select(None);
        self.sync_selection();
    }

    fn next_file(&mut self) {
        self.switch_file(self.active.next());
    }

    fn set_selection(&mut self, index: usize) {
        let len = self.active_file().entries.len();
        if len == 0 {
            self.selected = 0;
            self.table_state.select(None);
            return;
        }
        self.selected = index.min(len - 1);
        self.table_state.select(Some(self.selected));
    }

    fn select_relative(&mut self, delta: isize) {
        let next = self.selected.saturating_add_signed(delta);
        self.set_selection(next);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfigEditDialog {
    kind: ConfigFileKind,
    entry: ConfigEntry,
    input: String,
    error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ConfirmDialog {
    target: String,
    target_state: ModelState,
    active_ids: Vec<String>,
}

impl ConfirmDialog {
    fn action_text(&self) -> String {
        let active_other: Vec<&str> = self
            .active_ids
            .iter()
            .map(String::as_str)
            .filter(|id| *id != self.target)
            .collect();
        let target_is_sole_active = self.active_ids.len() == 1 && active_other.is_empty();

        if self.target_state.is_loaded() {
            if target_is_sole_active {
                "Ziel ist bereits geladen; es wird nichts geändert.".to_owned()
            } else {
                "Ziel ist bereits geladen, aber weitere Modelle sind aktiv; die Vorprüfung lehnt den Wechsel ab."
                    .to_owned()
            }
        } else if self.target_state != ModelState::Unloaded {
            format!(
                "Zielzustand '{}' ist nicht ladbar; die Vorprüfung lehnt den Wechsel ab.",
                self.target_state.as_str()
            )
        } else if active_other.is_empty() {
            "Kein anderes Modell ist aktiv; das Ziel wird direkt geladen.".to_owned()
        } else {
            format!("Vor dem Laden wird entladen: {}.", active_other.join(", "))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveSwitch {
    target: String,
    phase: Phase,
    started: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UiAction {
    None,
    Quit,
    Refresh,
    StartSwitch(String),
    ReloadConfig,
    SaveConfig(ConfigEditDialog),
}

enum WorkerEvent {
    Refresh {
        seq: u64,
        result: Result<Snapshot, BackendError>,
    },
    SwitchPhase {
        target: String,
        phase: Phase,
    },
    SwitchFinished {
        target: String,
        result: Result<SwitchOutcome, SwitchFailure>,
    },
}

struct TuiState {
    snapshot: Option<Snapshot>,
    status_error: Option<String>,
    refreshing: bool,
    refresh_seq: u64,
    selected: usize,
    table_state: TableState,
    confirm: Option<ConfirmDialog>,
    active_switch: Option<ActiveSwitch>,
    notice: Option<Notice>,
    last_updated: Option<Instant>,
    view: MainView,
    config: ConfigState,
    edit: Option<ConfigEditDialog>,
    config_confirm: Option<ConfigEditDialog>,
}

impl TuiState {
    fn new() -> Self {
        Self {
            snapshot: None,
            status_error: None,
            refreshing: false,
            refresh_seq: 0,
            selected: 0,
            table_state: TableState::new(),
            confirm: None,
            active_switch: None,
            notice: None,
            last_updated: None,
            view: MainView::Inventory,
            config: ConfigState::new(),
            edit: None,
            config_confirm: None,
        }
    }

    fn configure_files(&mut self, models_ini: Option<PathBuf>, opencode_jsonc: Option<PathBuf>) {
        self.config.models.path = models_ini;
        self.config.opencode.path = opencode_jsonc;
        self.config.reload();
    }

    fn reload_config(&mut self) {
        self.config.reload();
        if let Some(error) = self.config.active_file().error.clone() {
            self.notice = Some(Notice::error(error));
        } else if self.view == MainView::Config {
            self.notice = Some(Notice::info(format!(
                "{} neu geladen.",
                self.config.active.label()
            )));
        }
    }

    fn open_config_edit(&mut self) {
        let file = self.config.active_file().clone();
        if file.path.is_none() {
            self.set_notice_error(format!(
                "{} ist in der Tool-Konfiguration nicht konfiguriert.",
                file.kind.label()
            ));
            return;
        }
        if let Some(error) = &file.error {
            self.set_notice_error(format!("{}: {error}", file.kind.label()));
            return;
        }
        let Some(entry) = file.entries.get(self.config.selected).cloned() else {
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
            kind: file.kind,
            entry,
            input,
            error: None,
        });
    }

    fn save_config_edit(&mut self, edit: ConfigEditDialog) {
        match self.try_save_config_edit(&edit) {
            Ok(message) => {
                self.edit = None;
                self.config_confirm = None;
                self.config.reload();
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

    fn try_save_config_edit(&self, edit: &ConfigEditDialog) -> Result<String, String> {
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

    fn selected_model(&self) -> Option<&crate::app::ModelEntry> {
        self.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.models.get(self.selected))
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        let preferred_id = self
            .selected_model()
            .map(|model| model.id.clone())
            .or_else(|| {
                snapshot
                    .active_models()
                    .first()
                    .map(|model| model.id.clone())
            });

        let index = preferred_id
            .and_then(|id| snapshot.models.iter().position(|model| model.id == id))
            .unwrap_or_else(|| self.selected.min(snapshot.models.len().saturating_sub(1)));

        self.snapshot = Some(snapshot);
        if self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| snapshot.models.is_empty())
        {
            self.selected = 0;
            self.table_state.select(None);
        } else {
            self.selected = index;
            self.table_state.select(Some(index));
        }
    }

    fn set_selection(&mut self, index: usize) {
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        if snapshot.models.is_empty() {
            self.selected = 0;
            self.table_state.select(None);
            return;
        }
        self.selected = index.min(snapshot.models.len() - 1);
        self.table_state.select(Some(self.selected));
    }

    fn select_relative(&mut self, delta: isize) {
        let next = self.selected.saturating_add_signed(delta);
        self.set_selection(next);
    }

    fn select_id(&mut self, id: &str) {
        if let Some(index) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.models.iter().position(|model| model.id == id))
        {
            self.set_selection(index);
        }
    }

    fn begin_refresh(&mut self) -> Option<u64> {
        if self.refreshing || self.active_switch.is_some() {
            return None;
        }
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        self.refreshing = true;
        Some(self.refresh_seq)
    }

    fn fail_refresh_start(&mut self, message: String) {
        self.refreshing = false;
        self.status_error = Some(message);
    }

    fn auto_refresh_allowed(&self) -> bool {
        !self.refreshing
            && self.active_switch.is_none()
            && self.confirm.is_none()
            && self.edit.is_none()
            && self.config_confirm.is_none()
    }

    fn begin_switch(&mut self, target: String) {
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        self.refreshing = false;
        self.confirm = None;
        self.notice = None;
        self.active_switch = Some(ActiveSwitch {
            target,
            phase: Phase::Preflight,
            started: Instant::now(),
        });
    }

    fn set_notice_error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::error(text));
    }

    fn handle_key(&mut self, key: KeyEvent) -> UiAction {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return UiAction::None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let ctrl_c = ctrl && matches!(key.code, KeyCode::Char('c' | 'C'));

        if self.active_switch.is_some() {
            // Während eines laufenden Wechsels nicht beenden und keine Eingaben annehmen.
            return UiAction::None;
        }

        if self.edit.is_some() {
            return self.handle_edit_key(&key, ctrl_c);
        }
        if self.config_confirm.is_some() {
            return self.handle_config_confirm_key(&key, ctrl_c);
        }

        if self.confirm.is_some() {
            if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
                self.confirm = None;
                return UiAction::None;
            }
            if matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter)
                && let Some(dialog) = self.confirm.take()
            {
                return UiAction::StartSwitch(dialog.target);
            }
            return UiAction::None;
        }

        if ctrl_c {
            return UiAction::Quit;
        }
        if self.view == MainView::Config {
            return self.handle_config_key(key);
        }
        if matches!(key.code, KeyCode::Char('q' | 'Q') | KeyCode::Esc) {
            return UiAction::Quit;
        }

        match key.code {
            KeyCode::Char('c' | 'C') => {
                self.view = MainView::Config;
                UiAction::ReloadConfig
            }
            KeyCode::Char('r' | 'R') | KeyCode::F(5) => UiAction::Refresh,
            KeyCode::Up | KeyCode::Char('k') => {
                self.select_relative(-1);
                UiAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.select_relative(1);
                UiAction::None
            }
            KeyCode::PageUp => {
                self.select_relative(-10);
                UiAction::None
            }
            KeyCode::PageDown => {
                self.select_relative(10);
                UiAction::None
            }
            KeyCode::Home => {
                self.set_selection(0);
                UiAction::None
            }
            KeyCode::End => {
                if let Some(snapshot) = &self.snapshot {
                    self.set_selection(snapshot.models.len().saturating_sub(1));
                }
                UiAction::None
            }
            KeyCode::Enter => {
                if self.refreshing {
                    self.notice = Some(Notice::info(
                        "Aktualisierung läuft noch; bitte warten.".to_owned(),
                    ));
                    return UiAction::None;
                }
                if self.status_error.is_some() {
                    self.set_notice_error("Status ist unbekannt; bitte zuerst aktualisieren (r).");
                    return UiAction::None;
                }
                let Some(snapshot) = &self.snapshot else {
                    self.notice = Some(Notice::info("Status wird noch geladen.".to_owned()));
                    return UiAction::None;
                };
                let Some(model) = snapshot.models.get(self.selected) else {
                    self.notice = Some(Notice::info("Keine Modelle im Bestand.".to_owned()));
                    return UiAction::None;
                };
                let active_ids = snapshot
                    .active_models()
                    .iter()
                    .map(|active| active.id.clone())
                    .collect();
                self.confirm = Some(ConfirmDialog {
                    target: model.id.clone(),
                    target_state: model.state.clone(),
                    active_ids,
                });
                UiAction::None
            }
            _ => UiAction::None,
        }
    }

    fn handle_config_key(&mut self, key: KeyEvent) -> UiAction {
        match key.code {
            KeyCode::Char('q' | 'Q') => UiAction::Quit,
            KeyCode::Esc | KeyCode::Char('c' | 'C') => {
                self.view = MainView::Inventory;
                UiAction::None
            }
            KeyCode::Char('r' | 'R') | KeyCode::F(5) => UiAction::ReloadConfig,
            KeyCode::Tab => {
                self.config.next_file();
                UiAction::None
            }
            KeyCode::Char('1') => {
                self.config.switch_file(ConfigFileKind::ModelsIni);
                UiAction::None
            }
            KeyCode::Char('2') => {
                self.config.switch_file(ConfigFileKind::OpencodeJsonc);
                UiAction::None
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.config.select_relative(-1);
                UiAction::None
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.config.select_relative(1);
                UiAction::None
            }
            KeyCode::PageUp => {
                self.config.select_relative(-10);
                UiAction::None
            }
            KeyCode::PageDown => {
                self.config.select_relative(10);
                UiAction::None
            }
            KeyCode::Home => {
                self.config.set_selection(0);
                UiAction::None
            }
            KeyCode::End => {
                let last = self.config.active_file().entries.len().saturating_sub(1);
                self.config.set_selection(last);
                UiAction::None
            }
            KeyCode::Enter | KeyCode::Char('e' | 'E') => {
                self.open_config_edit();
                UiAction::None
            }
            _ => UiAction::None,
        }
    }

    fn handle_edit_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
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

    fn handle_config_confirm_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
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

    fn handle_worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::Refresh { seq, result } => self.apply_refresh_result(seq, result),
            WorkerEvent::SwitchPhase { target, phase } => {
                if let Some(active) = &mut self.active_switch
                    && active.target == target
                {
                    active.phase = phase;
                }
            }
            WorkerEvent::SwitchFinished { target, result } => {
                if self
                    .active_switch
                    .as_ref()
                    .is_some_and(|active| active.target == target)
                {
                    self.active_switch = None;
                    self.apply_switch_result(result);
                }
            }
        }
    }

    fn apply_refresh_result(&mut self, seq: u64, result: Result<Snapshot, BackendError>) {
        if self.active_switch.is_some() || !self.refreshing || seq != self.refresh_seq {
            return;
        }
        self.refreshing = false;
        match result {
            Ok(snapshot) if snapshot.has_unknown_states() => {
                let unknown = describe_unknown(&snapshot);
                self.apply_snapshot(snapshot);
                self.status_error = Some(format!(
                    "Router meldet unbekannte Modellzustände: {unknown}"
                ));
            }
            Ok(snapshot) => {
                self.apply_snapshot(snapshot);
                self.status_error = None;
                self.last_updated = Some(Instant::now());
            }
            Err(error) => {
                self.status_error = Some(error.to_string());
            }
        }
    }

    fn apply_switch_result(&mut self, result: Result<SwitchOutcome, SwitchFailure>) {
        match result {
            Ok(SwitchOutcome::Switched {
                previous,
                target,
                snapshot,
            }) => {
                self.apply_snapshot(snapshot);
                self.select_id(&target);
                self.status_error = None;
                self.last_updated = Some(Instant::now());
                let previous = previous
                    .as_deref()
                    .unwrap_or("kein Modell geladen")
                    .to_owned();
                self.notice = Some(Notice::success(format!(
                    "Modellwechsel bestätigt: {target} ist geladen (vorher: {previous})."
                )));
            }
            Ok(SwitchOutcome::AlreadyLoaded { target, snapshot }) => {
                self.apply_snapshot(snapshot);
                self.select_id(&target);
                self.status_error = None;
                self.last_updated = Some(Instant::now());
                self.notice = Some(Notice::success(format!(
                    "{target} ist bereits geladen; nichts geändert."
                )));
            }
            Err(SwitchFailure {
                phase,
                detail,
                last_confirmed,
                ..
            }) => {
                let last_text = match &last_confirmed {
                    Some(snapshot) => summarize_snapshot(snapshot),
                    None => "Status unbekannt (keine erfolgreiche Statusabfrage)".to_owned(),
                };
                if let Some(snapshot) = last_confirmed {
                    self.apply_snapshot(snapshot);
                    self.status_error = None;
                    self.last_updated = Some(Instant::now());
                } else {
                    self.status_error = Some(
                        "letzte Statusabfrage fehlgeschlagen (Details siehe Meldung)".to_owned(),
                    );
                }
                self.notice = Some(Notice::error(format!(
                    "Fehler in Phase {}: {} — Zuletzt bestätigter Zustand: {last_text}",
                    phase.label(),
                    detail
                )));
            }
        }
    }

    fn status_text(&self) -> String {
        if let Some(error) = &self.status_error {
            match &self.snapshot {
                Some(snapshot) => format!(
                    "Status unbekannt: {error} — letzter bekannter Stand: {}",
                    summarize_snapshot(snapshot)
                ),
                None => format!("Status unbekannt: {error}"),
            }
        } else if let Some(snapshot) = &self.snapshot {
            summarize_snapshot(snapshot)
        } else if self.refreshing {
            "Status wird geladen ...".to_owned()
        } else {
            "Status unbekannt: noch keine erfolgreiche Statusabfrage".to_owned()
        }
    }

    fn status_label(&self) -> String {
        if self.refreshing {
            "Status · aktualisiere ...".to_owned()
        } else if let Some(updated) = self.last_updated {
            format!("Status · Stand vor {} s", updated.elapsed().as_secs())
        } else {
            "Status".to_owned()
        }
    }
}

fn spawn_refresh<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    switch_options: SwitchOptions,
    seq: u64,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    thread::Builder::new()
        .name("deepthought-refresh".to_owned())
        .spawn(move || {
            let clock = SystemClock::new();
            let manager = Manager::new(&*backend, &clock, switch_options);
            let result = manager.status();
            let _ = sender.send(WorkerEvent::Refresh { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Aktualisierung konnte nicht gestartet werden: {error}"))
}

fn spawn_switch<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    switch_options: SwitchOptions,
    target: String,
    lock: SwitchLock,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    thread::Builder::new()
        .name("deepthought-switch".to_owned())
        .spawn(move || {
            let _lock = lock;
            let clock = SystemClock::new();
            let manager = Manager::new(&*backend, &clock, switch_options);
            let phase_target = target.clone();
            let result = manager.switch_observed(&target, |phase| {
                let _ = sender.send(WorkerEvent::SwitchPhase {
                    target: phase_target.clone(),
                    phase,
                });
            });
            let _ = sender.send(WorkerEvent::SwitchFinished { target, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Modellwechsel konnte nicht gestartet werden: {error}"))
}

fn run_loop<B>(
    terminal: &mut DefaultTerminal,
    backend: Arc<B>,
    options: TuiOptions,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    let (sender, receiver) = mpsc::channel();
    let mut state = TuiState::new();
    state.configure_files(options.models_ini.clone(), options.opencode_jsonc.clone());
    let refresh_interval = options.refresh_interval.max(Duration::from_secs(1));
    let mut next_auto_refresh = Instant::now() + refresh_interval;

    if let Some(seq) = state.begin_refresh()
        && let Err(message) =
            spawn_refresh(Arc::clone(&backend), sender.clone(), options.switch, seq)
    {
        state.fail_refresh_start(message);
    }

    loop {
        while let Ok(event) = receiver.try_recv() {
            let refresh_done = matches!(event, WorkerEvent::Refresh { .. });
            state.handle_worker_event(event);
            if refresh_done {
                next_auto_refresh = Instant::now() + refresh_interval;
            }
        }

        let now = Instant::now();
        if state.auto_refresh_allowed() && now >= next_auto_refresh {
            next_auto_refresh = now + refresh_interval;
            if let Some(seq) = state.begin_refresh()
                && let Err(message) =
                    spawn_refresh(Arc::clone(&backend), sender.clone(), options.switch, seq)
            {
                state.fail_refresh_start(message);
                next_auto_refresh = Instant::now() + refresh_interval;
            }
        }

        terminal
            .draw(|frame| draw(frame, &mut state, &options.router_url))
            .map_err(|error| format!("Zeichnen fehlgeschlagen: {error}"))?;

        let timeout = if state.active_switch.is_some() || state.refreshing {
            WORKER_POLL_INTERVAL
        } else if state.confirm.is_some() || state.edit.is_some() || state.config_confirm.is_some()
        {
            IDLE_POLL_INTERVAL
        } else {
            next_auto_refresh
                .saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL)
        };

        let has_event = event::poll(timeout)
            .map_err(|error| format!("Terminalereignis fehlgeschlagen: {error}"))?;
        if !has_event {
            continue;
        }
        let terminal_event =
            event::read().map_err(|error| format!("Terminalereignis fehlgeschlagen: {error}"))?;
        let Event::Key(key) = terminal_event else {
            continue;
        };

        match state.handle_key(key) {
            UiAction::None => {}
            UiAction::Quit => break,
            UiAction::Refresh => {
                if let Some(seq) = state.begin_refresh() {
                    next_auto_refresh = Instant::now() + refresh_interval;
                    if let Err(message) =
                        spawn_refresh(Arc::clone(&backend), sender.clone(), options.switch, seq)
                    {
                        state.fail_refresh_start(message);
                    }
                }
            }
            UiAction::StartSwitch(target) => match SwitchLock::acquire() {
                Err(LockError::Busy) => {
                    state.set_notice_error(
                        "Ein eigener Modellwechsel läuft bereits; nichts geändert.",
                    );
                }
                Err(LockError::Io(message)) => {
                    state.set_notice_error(format!(
                        "Wechselsperre konnte nicht angelegt werden: {message}"
                    ));
                }
                Ok(lock) => {
                    match spawn_switch(
                        Arc::clone(&backend),
                        sender.clone(),
                        options.switch,
                        target.clone(),
                        lock,
                    ) {
                        Ok(()) => state.begin_switch(target),
                        Err(message) => state.set_notice_error(message),
                    }
                }
            },
            UiAction::ReloadConfig => state.reload_config(),
            UiAction::SaveConfig(edit) => state.save_config_edit(edit),
        }
    }

    Ok(())
}

fn draw(frame: &mut Frame, state: &mut TuiState, router_url: &str) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let mut text = format!(
            "Terminal zu klein (benötigt mindestens {MIN_WIDTH}x{MIN_HEIGHT}, aktuell {}x{}).",
            area.width, area.height
        );
        if state.active_switch.is_some() {
            text.push_str(" Modellwechsel läuft; Terminal nicht schließen.");
        } else {
            text.push_str(" Bitte Fenster vergrößern; q beendet.");
        }
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: true })
                .alignment(Alignment::Center)
                .style(Style::new().add_modifier(Modifier::BOLD)),
            area,
        );
        return;
    }

    let notice_text = state
        .notice
        .as_ref()
        .map(|notice| notice.text.clone())
        .unwrap_or_else(|| "Bereit.".to_owned());
    let inner_width = area.width.saturating_sub(2).max(1) as usize;
    let estimated_lines = estimate_wrapped_lines(&notice_text, inner_width) + 1;
    let max_notice_height = area.height.saturating_sub(1 + 4 + 5 + 1).clamp(3, 10);
    let notice_height = (estimated_lines as u16 + 2).clamp(3, max_notice_height);

    let [
        header_area,
        status_area,
        table_area,
        notice_area,
        footer_area,
    ] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(4),
        Constraint::Min(5),
        Constraint::Length(notice_height),
        Constraint::Length(1),
    ])
    .areas(area);

    let mut header_spans = vec![Span::styled(
        " DeepThought ",
        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
    )];
    if !router_url.is_empty() {
        header_spans.push(Span::raw(format!("· {router_url}")));
    }
    if state.view == MainView::Config {
        header_spans.push(Span::styled(
            "  · Konfiguration",
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(header_spans)), header_area);

    if state.view == MainView::Config {
        draw_config_status(frame, status_area, state);
        draw_config_entries(frame, table_area, state);
    } else {
        let status_is_error = state.status_error.is_some();
        let status_style = if status_is_error {
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        let status_border = if status_is_error {
            Style::new().fg(Color::Red)
        } else {
            Style::new().fg(Color::DarkGray)
        };
        let status_summary = state.status_text();
        let status_label = state.status_label();
        let status_block = Block::bordered()
            .title(format!(" {status_label} "))
            .border_style(status_border);
        frame.render_widget(
            Paragraph::new(status_summary)
                .style(status_style)
                .wrap(Wrap { trim: true })
                .block(status_block),
            status_area,
        );
        draw_inventory(frame, table_area, state);
    }

    let notice_kind = state.notice.as_ref().map(|notice| notice.kind);
    let (notice_border, notice_style) = match notice_kind {
        Some(NoticeKind::Error) => (
            Style::new().fg(Color::Red),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        Some(NoticeKind::Success) => (Style::new().fg(Color::Green), Style::new().fg(Color::Green)),
        Some(NoticeKind::Info) => (Style::new().fg(Color::DarkGray), Style::new()),
        None => (
            Style::new().fg(Color::DarkGray),
            Style::new().fg(Color::DarkGray),
        ),
    };
    let notice_block = Block::bordered()
        .title(" Meldung ")
        .border_style(notice_border);
    frame.render_widget(
        Paragraph::new(notice_text)
            .style(notice_style)
            .wrap(Wrap { trim: true })
            .block(notice_block),
        notice_area,
    );

    let footer = if state.active_switch.is_some() {
        "Wechsel läuft – bitte warten; Terminal nicht schließen."
    } else if state.confirm.is_some() {
        "y/Enter: Wechsel starten   n/Esc: Abbrechen"
    } else if state.edit.is_some() {
        "Text eingeben   Enter: Bestätigen   Esc: Abbrechen"
    } else if state.config_confirm.is_some() {
        "y/Enter: Schreiben   n/Esc: Abbrechen"
    } else if state.view == MainView::Config {
        "↑/↓: Auswählen   Enter/e: Bearbeiten   1/2/Tab: Datei   r: Neu laden   Esc: Zurück   q: Beenden"
    } else {
        "↑/↓ oder j/k: Auswählen   Enter: Wechsel   r: Aktualisieren   c: Konfiguration   q: Beenden"
    };
    frame.render_widget(
        Paragraph::new(footer).style(Style::new().fg(Color::DarkGray)),
        footer_area,
    );

    if let Some(active) = &state.active_switch {
        draw_switch_popup(frame, area, active);
    } else if let Some(dialog) = &state.confirm {
        draw_confirm_popup(frame, area, dialog);
    } else if let Some(edit) = &state.edit {
        draw_config_edit_popup(frame, area, edit);
    } else if let Some(confirm) = &state.config_confirm {
        draw_config_confirm_popup(frame, area, confirm);
    }
}

fn sanitize_cell(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => output.push('?'),
            character => output.push(character),
        }
    }
    output
}

fn draw_config_status(frame: &mut Frame, area: Rect, state: &TuiState) {
    let file = state.config.active_file();
    let border = if file.error.is_some() || file.path.is_none() {
        Style::new().fg(Color::Yellow)
    } else {
        Style::new().fg(Color::DarkGray)
    };
    let block = Block::bordered()
        .title(format!(" Konfiguration · {} ", file.kind.label()))
        .border_style(border);
    let path_line = match &file.path {
        Some(path) => format!("{}: {}", file.kind.label(), path.display()),
        None => format!("{}: nicht konfiguriert", file.kind.label()),
    };
    let second_line = if let Some(error) = &file.error {
        Line::from(Span::styled(
            sanitize_cell(error),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ))
    } else {
        Line::from(Span::styled(
            format!(
                "1 models.ini · 2 opencode.jsonc · Tab: wechseln · {} Einträge",
                file.entries.len()
            ),
            Style::new().fg(Color::DarkGray),
        ))
    };
    frame.render_widget(
        Paragraph::new(vec![Line::from(sanitize_cell(&path_line)), second_line])
            .wrap(Wrap { trim: true })
            .block(block),
        area,
    );
}

fn draw_config_entries(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let (kind, path, error, entries) = {
        let file = state.config.active_file();
        (
            file.kind,
            file.path.clone(),
            file.error.clone(),
            file.entries.clone(),
        )
    };
    let border = if error.is_some() || path.is_none() {
        Style::new().fg(Color::Yellow)
    } else {
        Style::new().fg(Color::DarkGray)
    };
    let block = Block::bordered()
        .title(format!(" {} · Einträge ({}) ", kind.label(), entries.len()))
        .border_style(border);

    if path.is_none() {
        frame.render_widget(
            Paragraph::new(format!(
                "{} ist in der Tool-Konfiguration nicht konfiguriert.",
                kind.label()
            ))
            .style(Style::new().fg(Color::DarkGray))
            .wrap(Wrap { trim: true })
            .block(block),
            area,
        );
        return;
    }
    if let Some(error) = &error {
        frame.render_widget(
            Paragraph::new(sanitize_cell(error))
                .style(Style::new().fg(Color::Red).add_modifier(Modifier::BOLD))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new("Keine bearbeitbaren Einträge vorhanden.")
                .style(Style::new().fg(Color::DarkGray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let rows: Vec<Row> = entries
        .iter()
        .map(|entry| {
            let value_style = if entry.sensitive() {
                Style::new().fg(Color::Yellow)
            } else {
                Style::new()
            };
            Row::new(vec![
                Cell::from(sanitize_cell(&entry.label())),
                Cell::from(entry.display_value()).style(value_style),
            ])
        })
        .collect();
    let header = Row::new(vec![Cell::from("Eintrag"), Cell::from("Wert")])
        .style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD));
    let table = Table::new(rows, [Constraint::Fill(2), Constraint::Fill(3)])
        .header(header)
        .block(block)
        .column_spacing(1)
        .highlight_symbol("> ")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD));
    frame.render_stateful_widget(table, area, &mut state.config.table_state);
}

fn draw_config_edit_popup(frame: &mut Frame, area: Rect, dialog: &ConfigEditDialog) {
    let popup = popup_area(area, 11);
    let mut lines = vec![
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
        lines.push(Line::from(Span::styled(
            sanitize_cell(error),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        )));
    } else {
        lines.push(Line::from(""));
    }
    lines.push(Line::from(Span::styled(
        "Enter: Bestätigen   Esc: Abbrechen",
        Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
    )));
    let block = Block::bordered()
        .title(" Eintrag bearbeiten ")
        .border_style(Style::new().fg(Color::Yellow));
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        popup,
    );
}

fn draw_config_confirm_popup(frame: &mut Frame, area: Rect, dialog: &ConfigEditDialog) {
    let popup = popup_area(area, 12);
    let new_value = if dialog.input.is_empty() {
        "(leer)".to_owned()
    } else {
        sanitize_cell(&dialog.input)
    };
    let lines = vec![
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
        Line::from(""),
        Line::from(Span::styled(
            "y/Enter: Schreiben   n/Esc: Abbrechen",
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        )),
    ];
    let block = Block::bordered()
        .title(" Bestätigung ")
        .border_style(Style::new().fg(Color::Yellow));
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        popup,
    );
}

fn draw_inventory(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let models = state
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.models.clone())
        .unwrap_or_default();
    let block = Block::bordered()
        .title(format!(" Modelle ({}) ", models.len()))
        .border_style(Style::new().fg(Color::DarkGray));

    if models.is_empty() {
        let message = match &state.status_error {
            Some(_) => "Kein Bestand verfügbar; Status unbekannt.",
            None if state.snapshot.is_none() => "Bestand wird geladen ...",
            None => "Keine Modelle im Bestand.",
        };
        frame.render_widget(
            Paragraph::new(message)
                .style(Style::new().fg(Color::DarkGray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let rows: Vec<Row> = models
        .iter()
        .map(|model| {
            let state_style = match &model.state {
                ModelState::Loaded => Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
                ModelState::Loading | ModelState::Sleeping => Style::new().fg(Color::Yellow),
                ModelState::Unknown(_) => Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                _ if model.failed => Style::new().fg(Color::Red),
                _ => Style::new().fg(Color::Gray),
            };
            let aliases = if model.aliases.is_empty() {
                "–".to_owned()
            } else {
                model.aliases.join(", ")
            };
            let hint = if model.failed {
                match model.exit_code {
                    Some(code) => format!("fehlgeschlagen (exit {code})"),
                    None => "fehlgeschlagen".to_owned(),
                }
            } else if matches!(model.state, ModelState::Unknown(_)) {
                "unbekannter Zustand".to_owned()
            } else if model.state.is_active() {
                if model.state.is_loaded() {
                    "geladen".to_owned()
                } else {
                    "aktiv".to_owned()
                }
            } else {
                String::new()
            };

            Row::new(vec![
                Cell::from(model.id.clone()),
                Cell::from(model.state.as_str().to_owned()).style(state_style),
                Cell::from(aliases),
                Cell::from(hint),
            ])
        })
        .collect();

    let header = Row::new(vec![
        Cell::from("ID"),
        Cell::from("Zustand"),
        Cell::from("Aliase"),
        Cell::from("Hinweis"),
    ])
    .style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD));

    let table = Table::new(
        rows,
        [
            Constraint::Fill(3),
            Constraint::Length(12),
            Constraint::Fill(2),
            Constraint::Length(22),
        ],
    )
    .header(header)
    .block(block)
    .column_spacing(1)
    .highlight_symbol("> ")
    .highlight_spacing(HighlightSpacing::Always)
    .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD));

    frame.render_stateful_widget(table, area, &mut state.table_state);
}

fn draw_confirm_popup(frame: &mut Frame, area: Rect, dialog: &ConfirmDialog) {
    let popup = popup_area(area, 11);
    let lines = vec![
        Line::from(vec![
            Span::raw("Ziel: "),
            Span::styled(
                dialog.target.clone(),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(format!("Zustand: {}", dialog.target_state.as_str())),
        Line::from(""),
        Line::from(dialog.action_text()),
        Line::from(""),
        Line::from("Erfolg wird nur bei bestätigtem Endzustand gemeldet."),
        Line::from(""),
        Line::from(Span::styled(
            "y/Enter: Wechsel starten   n/Esc: Abbrechen",
            Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
        )),
    ];
    let block = Block::bordered()
        .title(" Bestätigung ")
        .border_style(Style::new().fg(Color::Yellow));
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        popup,
    );
}

fn draw_switch_popup(frame: &mut Frame, area: Rect, active: &ActiveSwitch) {
    let popup = popup_area(area, 10);
    let elapsed = active.started.elapsed();
    let spinner = ["|", "/", "-", "\\"][(elapsed.as_millis() / 150 % 4) as usize];
    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!("{spinner} "),
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("Modellwechsel läuft: {}", active.target),
                Style::new().add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(format!("Phase: {}", active.phase.label())),
        Line::from(format!("Laufzeit: {} s", elapsed.as_secs())),
        Line::from(""),
        Line::from("Erfolg wird nur bei bestätigtem Endzustand gemeldet."),
        Line::from("Bitte warten; Terminal nicht schließen."),
    ];
    let block = Block::bordered()
        .title(" Modellwechsel ")
        .border_style(Style::new().fg(Color::Cyan));
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        popup,
    );
}

fn popup_area(area: Rect, desired_height: u16) -> Rect {
    let width = area.width.saturating_sub(6).clamp(30, 78).min(area.width);
    let height = desired_height.min(area.height);
    area.centered(Constraint::Length(width), Constraint::Length(height))
}

fn estimate_wrapped_lines(text: &str, width: usize) -> usize {
    let width = width.max(1);
    text.lines()
        .map(|line| {
            let chars = line.chars().count();
            if chars == 0 { 1 } else { chars.div_ceil(width) }
        })
        .sum::<usize>()
        .max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{FailureKind, ModelEntry};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::fs;
    use std::sync::mpsc;
    use tempfile::TempDir;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn entry(id: &str, state: ModelState) -> ModelEntry {
        ModelEntry {
            id: id.to_owned(),
            aliases: Vec::new(),
            state,
            failed: false,
            exit_code: None,
        }
    }

    fn snapshot_ab() -> Snapshot {
        Snapshot::new(vec![
            ModelEntry {
                aliases: vec!["alpha-alias".to_owned()],
                ..entry("alpha", ModelState::Loaded)
            },
            entry("beta", ModelState::Unloaded),
        ])
    }

    fn state_with(snapshot: Snapshot) -> TuiState {
        let mut state = TuiState::new();
        let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
        state.handle_worker_event(WorkerEvent::Refresh {
            seq,
            result: Ok(snapshot),
        });
        state
    }

    fn render(state: &mut TuiState, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("TestBackend-Terminal");
        let completed = terminal
            .draw(|frame| draw(frame, state, "http://127.0.0.1:8080"))
            .expect("Zeichnen sollte klappen");
        let buffer = completed.buffer;
        let mut text = String::new();
        for row in 0..buffer.area.height {
            for column in 0..buffer.area.width {
                let cell = buffer
                    .cell((column, row))
                    .expect("Zelle sollte im Puffer liegen");
                text.push_str(cell.symbol());
            }
            text.push('\n');
        }
        text
    }

    #[test]
    fn initial_status_is_loaded_and_rendered() {
        let mut state = TuiState::new();
        let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
        let text = render(&mut state, 100, 24);
        assert!(text.contains("DeepThought"));
        assert!(text.contains("Status wird geladen"));
        assert!(text.contains("Bestand wird geladen"));

        state.handle_worker_event(WorkerEvent::Refresh {
            seq,
            result: Ok(snapshot_ab()),
        });
        let text = render(&mut state, 100, 24);
        assert!(text.contains("Geladen: alpha"));
        assert!(text.contains("alpha"));
        assert!(text.contains("alpha-alias"));
        assert!(text.contains("beta"));
        assert!(text.contains("loaded"));
        assert!(text.contains("unloaded"));
        assert!(!text.contains("Status unbekannt"));
    }

    #[test]
    fn navigation_changes_selection_and_enter_opens_confirmation_for_canonical_id() {
        let mut state = state_with(snapshot_ab());
        assert_eq!(state.selected, 0);
        assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
        assert_eq!(state.selected, 1);
        assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
        assert_eq!(state.selected, 1);
        assert_eq!(state.handle_key(key(KeyCode::Up)), UiAction::None);
        assert_eq!(state.selected, 0);
        assert_eq!(state.handle_key(key(KeyCode::End)), UiAction::None);
        assert_eq!(state.selected, 1);
        assert_eq!(state.handle_key(key(KeyCode::Home)), UiAction::None);
        assert_eq!(state.selected, 0);

        assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let dialog = state.confirm.as_ref().expect("Bestätigungsdialog erwartet");
        assert_eq!(dialog.target, "beta");
        assert_eq!(dialog.active_ids, vec!["alpha"]);

        assert_eq!(
            state.handle_key(key(KeyCode::Char('y'))),
            UiAction::StartSwitch("beta".to_owned())
        );
        assert!(state.confirm.is_none());
    }

    #[test]
    fn confirmation_can_be_cancelled_with_n_or_escape() {
        let mut state = state_with(snapshot_ab());
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.confirm.is_some());
        assert_eq!(state.handle_key(key(KeyCode::Char('n'))), UiAction::None);
        assert!(state.confirm.is_none());

        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.confirm.is_some());
        assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
        assert!(state.confirm.is_none());
    }

    #[test]
    fn refresh_and_quit_keys_return_actions() {
        let mut state = state_with(snapshot_ab());
        assert_eq!(state.handle_key(key(KeyCode::Char('r'))), UiAction::Refresh);
        assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::Quit);
        assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::Quit);
        assert_eq!(
            state.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            UiAction::Quit
        );
    }

    #[test]
    fn unknown_state_marks_status_unknown_and_blocks_switch_confirmation() {
        let mut unknown = entry("zukunft", ModelState::Unknown("neu".to_owned()));
        unknown.aliases = Vec::new();
        let snapshot = Snapshot::new(vec![entry("alpha", ModelState::Loaded), unknown]);
        let mut state = state_with(snapshot);
        assert!(
            state
                .status_error
                .as_deref()
                .is_some_and(|error| error.contains("unbekannte Modellzustände"))
        );
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.confirm.is_none());
        let text = render(&mut state, 120, 24);
        assert!(text.contains("Status unbekannt"));
        assert!(text.contains("zukunft"));
        assert!(text.contains("neu"));
        assert!(text.contains("bitte zuerst aktualisieren"));
    }

    #[test]
    fn failed_refresh_keeps_last_inventory_but_blocks_switch_confirmation() {
        let mut state = state_with(snapshot_ab());
        let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
        state.handle_worker_event(WorkerEvent::Refresh {
            seq,
            result: Err(BackendError::Transport(
                "Router nicht erreichbar".to_owned(),
            )),
        });
        let text = render(&mut state, 120, 24);
        assert!(text.contains("Status unbekannt: Verbindungsfehler: Router nicht erreichbar"));
        assert!(text.contains("Geladen: alpha"));
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.confirm.is_none());
        let text = render(&mut state, 120, 24);
        assert!(text.contains("bitte zuerst aktualisieren"));
    }

    #[test]
    fn stale_refresh_result_is_ignored_during_switch() {
        let mut state = state_with(snapshot_ab());
        let stale_seq = state.begin_refresh().expect("Refresh sollte startbar sein");
        state.begin_switch("beta".to_owned());
        assert!(!state.refreshing);
        assert!(state.active_switch.is_some());

        state.handle_worker_event(WorkerEvent::Refresh {
            seq: stale_seq,
            result: Ok(Snapshot::new(vec![entry("nur-alt", ModelState::Unloaded)])),
        });
        assert_eq!(state.snapshot.as_ref().unwrap().models[0].id, "alpha");
        assert!(state.active_switch.is_some());
    }

    #[test]
    fn switch_phase_events_update_progress_and_block_quit_keys() {
        let mut state = state_with(snapshot_ab());
        state.begin_switch("beta".to_owned());
        state.handle_worker_event(WorkerEvent::SwitchPhase {
            target: "beta".to_owned(),
            phase: Phase::UnloadConfirm,
        });
        assert_eq!(
            state.active_switch.as_ref().unwrap().phase,
            Phase::UnloadConfirm
        );
        assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::None);
        assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
        assert_eq!(
            state.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            UiAction::None
        );
        let text = render(&mut state, 100, 24);
        assert!(text.contains("Modellwechsel läuft: beta"));
        assert!(text.contains("Phase: Entladen bestätigen"));
        assert!(text.contains("Terminal nicht schließen"));
        assert!(!text.contains("Bestätigung"));
    }

    #[test]
    fn successful_switch_updates_inventory_selects_target_and_reports_result() {
        let mut state = state_with(snapshot_ab());
        state.begin_switch("beta".to_owned());
        let final_snapshot = Snapshot::new(vec![
            entry("alpha", ModelState::Unloaded),
            entry("beta", ModelState::Loaded),
        ]);
        state.handle_worker_event(WorkerEvent::SwitchFinished {
            target: "beta".to_owned(),
            result: Ok(SwitchOutcome::Switched {
                previous: Some("alpha".to_owned()),
                target: "beta".to_owned(),
                snapshot: final_snapshot,
            }),
        });
        assert!(state.active_switch.is_none());
        assert_eq!(state.selected_model().unwrap().id, "beta");
        assert!(state.status_error.is_none());
        let notice = &state.notice.as_ref().unwrap().text;
        assert!(notice.contains("Modellwechsel bestätigt: beta ist geladen (vorher: alpha)"));
        let text = render(&mut state, 120, 24);
        assert!(text.contains("Geladen: beta"));
        assert!(text.contains("Modellwechsel bestätigt"));
    }

    #[test]
    fn already_loaded_result_is_reported_without_change_claim() {
        let mut state = state_with(snapshot_ab());
        state.begin_switch("alpha".to_owned());
        state.handle_worker_event(WorkerEvent::SwitchFinished {
            target: "alpha".to_owned(),
            result: Ok(SwitchOutcome::AlreadyLoaded {
                target: "alpha".to_owned(),
                snapshot: snapshot_ab(),
            }),
        });
        let notice = &state.notice.as_ref().unwrap().text;
        assert!(notice.contains("alpha ist bereits geladen; nichts geändert."));
    }

    #[test]
    fn unconfirmed_switch_failure_reports_phase_and_last_confirmed_state() {
        let mut state = state_with(snapshot_ab());
        state.begin_switch("beta".to_owned());
        state.handle_worker_event(WorkerEvent::SwitchPhase {
            target: "beta".to_owned(),
            phase: Phase::UnloadConfirm,
        });
        state.handle_worker_event(WorkerEvent::SwitchFinished {
            target: "beta".to_owned(),
            result: Err(SwitchFailure {
                phase: Phase::UnloadConfirm,
                kind: FailureKind::Unconfirmed,
                detail: "Zustand 'kein Modell aktiv' wurde nicht bestätigt".to_owned(),
                last_confirmed: Some(snapshot_ab()),
            }),
        });
        assert!(state.active_switch.is_none());
        let notice = state.notice.as_ref().unwrap();
        assert_eq!(notice.kind, NoticeKind::Error);
        assert!(notice.text.contains("Fehler in Phase Entladen bestätigen"));
        assert!(notice.text.contains("nicht bestätigt"));
        assert!(
            notice
                .text
                .contains("Zuletzt bestätigter Zustand: Geladen: alpha")
        );
        assert!(state.status_error.is_none());
        assert_eq!(state.snapshot, Some(snapshot_ab()));

        let text = render(&mut state, 160, 30);
        assert!(text.contains("Fehler in Phase Entladen bestätigen"));
        assert!(text.contains("nicht bestätigt"));
        assert!(text.contains("Geladen: alpha"));
    }

    #[test]
    fn switch_failure_without_confirmed_snapshot_marks_status_unknown() {
        let mut state = state_with(snapshot_ab());
        state.begin_switch("beta".to_owned());
        state.handle_worker_event(WorkerEvent::SwitchFinished {
            target: "beta".to_owned(),
            result: Err(SwitchFailure {
                phase: Phase::Preflight,
                kind: FailureKind::StatusUnavailable,
                detail: "Statusabfrage fehlgeschlagen: Verbindungsfehler".to_owned(),
                last_confirmed: None,
            }),
        });
        assert!(state.status_error.is_some());
        let text = render(&mut state, 120, 24);
        assert!(text.contains("Status unbekannt"));
        assert!(text.contains("Fehler in Phase Vorprüfung"));
        assert!(text.contains("keine erfolgreiche Statusabfrage"));
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.confirm.is_none());
    }

    #[test]
    fn confirm_popup_contains_target_action_and_keys() {
        let mut state = state_with(snapshot_ab());
        assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let text = render(&mut state, 100, 24);
        assert!(text.contains("Bestätigung"));
        assert!(text.contains("Ziel: beta"));
        assert!(text.contains("Zustand: unloaded"));
        assert!(text.contains("Vor dem Laden wird entladen: alpha."));
        assert!(text.contains("y/Enter: Wechsel starten"));
        assert!(text.contains("n/Esc: Abbrechen"));
        assert!(text.contains("Erfolg wird nur bei bestätigtem Endzustand gemeldet."));
    }

    #[test]
    fn confirm_popup_marks_already_loaded_target_as_noop() {
        let mut state = state_with(snapshot_ab());
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let text = render(&mut state, 100, 24);
        assert!(text.contains("Ziel: alpha"));
        assert!(text.contains("Ziel ist bereits geladen; es wird nichts geändert."));
    }

    #[test]
    fn confirm_popup_warns_about_non_loadable_target_state() {
        let snapshot = Snapshot::new(vec![
            entry("geladen", ModelState::Loaded),
            entry("schlaf", ModelState::Sleeping),
        ]);
        let mut state = state_with(snapshot);
        assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let text = render(&mut state, 120, 24);
        assert!(text.contains("Ziel: schlaf"));
        assert!(text.contains("Zielzustand 'sleeping' ist nicht ladbar"));
    }

    #[test]
    fn render_too_small_terminal_shows_hint_instead_of_panicking() {
        let mut state = state_with(snapshot_ab());
        let text = render(&mut state, 40, 8);
        assert!(text.contains("Terminal zu klein"));
        assert!(text.contains("60x14"));
        assert!(text.contains("aktuell 40x8"));
    }

    #[test]
    fn auto_refresh_allowed_only_when_idle_without_dialog_or_switch() {
        let mut state = state_with(snapshot_ab());
        assert!(state.auto_refresh_allowed());
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(!state.auto_refresh_allowed());
        state.confirm = None;
        state.begin_switch("beta".to_owned());
        assert!(!state.auto_refresh_allowed());
        state.active_switch = None;
        let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
        assert!(!state.auto_refresh_allowed());
        state.handle_worker_event(WorkerEvent::Refresh {
            seq,
            result: Ok(snapshot_ab()),
        });
        assert!(state.auto_refresh_allowed());
    }

    #[test]
    fn config_view_shows_masked_entries_and_opens_edit_only_for_plain_values() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(
            &models_path,
            "[*]\nc = 4096\napi-key = synthetisches-ini-geheimnis\n",
        )
        .expect("models.ini schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path), None);

        assert_eq!(
            state.handle_key(key(KeyCode::Char('c'))),
            UiAction::ReloadConfig
        );
        state.reload_config();
        let text = render(&mut state, 120, 30);
        assert!(text.contains("[*] c"));
        assert!(text.contains("4096"));
        assert!(text.contains("<redacted>"));
        assert!(!text.contains("synthetisches-ini-geheimnis"));

        state.handle_key(key(KeyCode::Down));
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.edit.is_none());
        assert!(
            state
                .notice
                .as_ref()
                .is_some_and(|notice| notice.text.contains("nicht bearbeitet"))
        );
    }

    #[test]
    fn config_edit_requires_confirmation_and_writes_only_after_it() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(&models_path, "[*]\nc = 4096\n").expect("models.ini schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path.clone()), None);
        state.view = MainView::Config;
        state.reload_config();

        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.edit.is_some());
        for _ in 0..4 {
            state.handle_key(key(KeyCode::Backspace));
        }
        for character in "8192".chars() {
            state.handle_key(key(KeyCode::Char(character)));
        }
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(state.config_confirm.is_some());
        assert_eq!(
            fs::read_to_string(&models_path).unwrap(),
            "[*]\nc = 4096\n",
            "vor der Bestätigung darf nichts geschrieben werden"
        );

        let action = state.handle_key(key(KeyCode::Char('y')));
        let UiAction::SaveConfig(edit) = action else {
            panic!("Speichern erwartet, erhalten: {action:?}");
        };
        state.save_config_edit(edit);
        assert_eq!(fs::read_to_string(&models_path).unwrap(), "[*]\nc = 8192\n");
        assert!(state.edit.is_none());
        assert!(
            state
                .notice
                .as_ref()
                .is_some_and(|notice| notice.kind == NoticeKind::Success)
        );
    }

    #[test]
    fn config_edit_refuses_when_file_changed_externally() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(&models_path, "[*]\nc = 4096\n").expect("models.ini schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path.clone()), None);
        state.view = MainView::Config;
        state.reload_config();
        state.handle_key(key(KeyCode::Enter));
        state.handle_key(key(KeyCode::Char('9')));
        state.handle_key(key(KeyCode::Enter));
        let UiAction::SaveConfig(edit) = state.handle_key(key(KeyCode::Char('y'))) else {
            panic!("Speichern erwartet");
        };

        fs::write(&models_path, "[*]\nc = 1\n").expect("Externe Änderung");
        state.save_config_edit(edit);
        assert_eq!(fs::read_to_string(&models_path).unwrap(), "[*]\nc = 1\n");
        assert!(state.edit.is_some());
        let error = state
            .edit
            .as_ref()
            .unwrap()
            .error
            .clone()
            .unwrap_or_default();
        assert!(error.contains("extern geändert"));
    }

    #[test]
    fn duplicate_or_outdated_refresh_sequence_is_ignored() {
        let mut state = TuiState::new();
        let first = state.begin_refresh().expect("erster Refresh");
        let second_attempt = state.begin_refresh();
        assert!(second_attempt.is_none());
        state.handle_worker_event(WorkerEvent::Refresh {
            seq: first,
            result: Ok(snapshot_ab()),
        });
        assert!(!state.refreshing);
        assert!(state.snapshot.is_some());
        state.handle_worker_event(WorkerEvent::Refresh {
            seq: first,
            result: Err(BackendError::Transport("verspätet".to_owned())),
        });
        assert!(state.status_error.is_none());
        assert_eq!(state.snapshot, Some(snapshot_ab()));
    }

    struct ScriptedBackend {
        snapshots: std::sync::Mutex<std::collections::VecDeque<Snapshot>>,
        last: std::sync::Mutex<Snapshot>,
    }

    impl ScriptedBackend {
        fn new(snapshots: Vec<Snapshot>) -> Self {
            let last = snapshots.last().cloned().expect("mindestens ein Snapshot");
            Self {
                snapshots: std::sync::Mutex::new(snapshots.into()),
                last: std::sync::Mutex::new(last),
            }
        }
    }

    impl RouterBackend for ScriptedBackend {
        fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
            let mut snapshots = self.snapshots.lock().expect("Snapshots");
            if let Some(next) = snapshots.pop_front() {
                *self.last.lock().expect("letzter Snapshot") = next.clone();
                Ok(next)
            } else {
                Ok(self.last.lock().expect("letzter Snapshot").clone())
            }
        }

        fn load_model(&self, _model_id: &str) -> Result<(), BackendError> {
            Ok(())
        }

        fn unload_model(&self, _model_id: &str) -> Result<(), BackendError> {
            Ok(())
        }
    }

    #[test]
    fn refresh_worker_sends_snapshot_with_request_sequence() {
        let backend = Arc::new(ScriptedBackend::new(vec![snapshot_ab()]));
        let (sender, receiver) = mpsc::channel();
        spawn_refresh(backend, sender, SwitchOptions::default(), 7).expect("Refresh-Worker");

        let event = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("Refresh-Ereignis");
        match event {
            WorkerEvent::Refresh { seq, result } => {
                assert_eq!(seq, 7);
                assert_eq!(result.expect("Status"), snapshot_ab());
            }
            _ => panic!("unerwartetes Ereignis"),
        }
    }

    #[test]
    fn switch_worker_uses_manager_phases_and_releases_lock_afterwards() {
        let backend = Arc::new(ScriptedBackend::new(vec![
            snapshot_ab(),
            Snapshot::new(vec![
                entry("alpha", ModelState::Unloaded),
                entry("beta", ModelState::Unloaded),
            ]),
            Snapshot::new(vec![
                entry("alpha", ModelState::Unloaded),
                entry("beta", ModelState::Loaded),
            ]),
        ]));
        let directory = TempDir::new().expect("Tempdir");
        let lock = SwitchLock::acquire_in(directory.path()).expect("Sperre");
        let (sender, receiver) = mpsc::channel();
        let options = SwitchOptions {
            wait_timeout: Duration::from_secs(5),
            poll_interval: Duration::from_millis(10),
        };
        spawn_switch(backend, sender, options, "beta".to_owned(), lock).expect("Switch-Worker");

        let mut phases = Vec::new();
        let finished = loop {
            match receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("Switch-Ereignis")
            {
                WorkerEvent::SwitchPhase { target, phase } => {
                    assert_eq!(target, "beta");
                    phases.push(phase);
                }
                WorkerEvent::SwitchFinished { target, result } => {
                    assert_eq!(target, "beta");
                    break result;
                }
                WorkerEvent::Refresh { .. } => panic!("unerwartetes Refresh-Ereignis"),
            }
        };

        assert_eq!(
            phases,
            vec![
                Phase::Preflight,
                Phase::UnloadRequest,
                Phase::UnloadConfirm,
                Phase::LoadRequest,
                Phase::LoadConfirm,
            ]
        );
        match finished.expect("Wechsel sollte bestätigt sein") {
            SwitchOutcome::Switched { target, .. } => assert_eq!(target, "beta"),
            other => panic!("unerwartetes Ergebnis: {other:?}"),
        }
        assert!(
            SwitchLock::acquire_in(directory.path()).is_ok(),
            "Sperre muss nach dem Worker freigegeben sein"
        );
    }
}
