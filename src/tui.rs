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

use ratatui::crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, Cell, Clear, HighlightSpacing, LineGauge, Padding, Paragraph, Row, Scrollbar,
    ScrollbarOrientation, ScrollbarState, Sparkline, Table, TableState, Wrap,
};
use ratatui::{DefaultTerminal, Frame};

use crate::app::{
    BackendError, Manager, ModelEntry, ModelState, Phase, RouterBackend, Snapshot, SwitchFailure,
    SwitchOptions, SwitchOutcome, SystemClock, UnloadOutcome,
};
use crate::cli::{describe_unknown, summarize_snapshot};
use crate::edit::{read_text, write_text_preserving_format};
use crate::lock::{LockError, SwitchLock};
use crate::telemetry::{
    HostProbe, MemoryTelemetry, ModelTelemetry, RouterMetrics, SystemHostProbe, TelemetryBackend,
    TelemetryCollector, TelemetrySnapshot, format_duration, format_memory, format_opt_f64,
    format_opt_u64, format_power,
};
use crate::{models_ini, opencode};

pub const NOT_INTERACTIVE_MESSAGE: &str =
    "TUI benötigt ein interaktives Terminal (stdin und stdout müssen ein Terminal sein).";

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 22;
const TELEMETRY_MIN_HEIGHT: u16 = 34;
const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(100);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(250);
const TELEMETRY_HISTORY_LEN: usize = 60;

const CONFIRM_CANCEL_LABEL: &str = "n/Esc: Abbrechen";
const EDIT_CONFIRM_LABEL: &str = "Enter: Bestätigen";
const EDIT_CANCEL_LABEL: &str = "Esc: Abbrechen";
const CONFIG_CONFIRM_LABEL: &str = "y/Enter: Schreiben";
const CONFIG_CONFIRM_CANCEL_LABEL: &str = "n/Esc: Abbrechen";

/// Einstellungen der TUI.
#[derive(Debug, Clone)]
pub struct TuiOptions {
    /// Anzeige der Router-URL im Kopfbereich (validiert, ohne Zugangsdaten).
    pub router_url: String,
    /// Timeouts und Poll-Abstand für bestätigte Modellwechsel.
    pub switch: SwitchOptions,
    /// Abstand automatischer Statusaktualisierungen, solange kein Dialog offen ist.
    pub refresh_interval: Duration,
    /// Abstand der Telemetrie-Aktualisierungen, solange die Telemetrie-Ansicht offen ist.
    pub telemetry_interval: Duration,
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
            telemetry_interval: Duration::from_secs(1),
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
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    if !terminal_is_interactive() {
        return Err(NOT_INTERACTIVE_MESSAGE.to_owned());
    }

    let mut terminal = ratatui::try_init().map_err(|error| {
        ratatui::restore();
        format!("Terminal konnte nicht initialisiert werden: {error}")
    })?;
    if let Err(error) = ratatui::crossterm::execute!(io::stdout(), EnableMouseCapture) {
        ratatui::restore();
        return Err(format!(
            "Maussteuerung konnte nicht aktiviert werden: {error}"
        ));
    }
    let result = run_loop(&mut terminal, backend, options);
    let _ = ratatui::crossterm::execute!(io::stdout(), DisableMouseCapture);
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
enum OperationKind {
    Switch,
    Unload,
}

impl OperationKind {
    fn noun(self) -> &'static str {
        match self {
            Self::Switch => "Modellwechsel",
            Self::Unload => "Entladen",
        }
    }

    fn confirm_button_label(self) -> &'static str {
        match self {
            Self::Switch => "y/Enter: Wechsel starten",
            Self::Unload => "y/Enter: Entladen starten",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Models,
    LoadButton,
    UnloadButton,
    LlamaParams,
    OpencodeParams,
}

impl Focus {
    fn next(self) -> Self {
        match self {
            Self::Models => Self::LoadButton,
            Self::LoadButton => Self::UnloadButton,
            Self::UnloadButton => Self::LlamaParams,
            Self::LlamaParams => Self::OpencodeParams,
            Self::OpencodeParams => Self::Models,
        }
    }

    fn previous(self) -> Self {
        match self {
            Self::Models => Self::OpencodeParams,
            Self::LoadButton => Self::Models,
            Self::UnloadButton => Self::LoadButton,
            Self::LlamaParams => Self::UnloadButton,
            Self::OpencodeParams => Self::LlamaParams,
        }
    }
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
}

impl ConfigState {
    fn new() -> Self {
        Self {
            models: ConfigFileState::new(ConfigFileKind::ModelsIni, None),
            opencode: ConfigFileState::new(ConfigFileKind::OpencodeJsonc, None),
        }
    }

    fn file(&self, kind: ConfigFileKind) -> &ConfigFileState {
        match kind {
            ConfigFileKind::ModelsIni => &self.models,
            ConfigFileKind::OpencodeJsonc => &self.opencode,
        }
    }

    fn reload(&mut self) {
        self.models.load();
        self.opencode.load();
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
    action: OperationKind,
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

        match self.action {
            OperationKind::Switch => {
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
            OperationKind::Unload => {
                if !self.target_state.is_active() {
                    format!(
                        "Modell ist nicht geladen (Zustand '{}'); es wird nichts geändert.",
                        self.target_state.as_str()
                    )
                } else if !active_other.is_empty() {
                    format!(
                        "Weitere Modelle sind aktiv ({}); die Vorprüfung lehnt das Entladen ab.",
                        active_other.join(", ")
                    )
                } else {
                    "Das geladene Modell wird entladen und der Endzustand bestätigt.".to_owned()
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveOperation {
    kind: OperationKind,
    target: String,
    phase: Phase,
    started: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum UiAction {
    None,
    Quit,
    Refresh,
    TelemetryRefresh,
    StartOperation(OperationKind, String),
    SaveConfig(ConfigEditDialog),
}

enum OperationResult {
    Switch(Result<SwitchOutcome, SwitchFailure>),
    Unload(Result<UnloadOutcome, SwitchFailure>),
}

enum WorkerEvent {
    Refresh {
        seq: u64,
        result: Result<Snapshot, BackendError>,
    },
    Telemetry {
        seq: u64,
        result: Result<Box<TelemetrySnapshot>, BackendError>,
    },
    OperationPhase {
        kind: OperationKind,
        target: String,
        phase: Phase,
    },
    OperationFinished {
        kind: OperationKind,
        target: String,
        result: OperationResult,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScrollbarDrag {
    pane: Focus,
    grab_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ThroughputCounters {
    prompt_tokens: Option<u64>,
    prompt_seconds: Option<f64>,
    predicted_tokens: Option<u64>,
    predicted_seconds: Option<f64>,
}

impl ThroughputCounters {
    fn from_metrics(metrics: &RouterMetrics) -> Self {
        Self {
            prompt_tokens: metrics.prompt_tokens_total,
            prompt_seconds: metrics.prompt_seconds_total,
            predicted_tokens: metrics.predicted_tokens_total,
            predicted_seconds: metrics.predicted_seconds_total,
        }
    }
}

fn interval_tokens_per_second(
    previous_tokens: Option<u64>,
    previous_seconds: Option<f64>,
    tokens: Option<u64>,
    seconds: Option<f64>,
) -> Option<f64> {
    let (Some(previous_tokens), Some(previous_seconds), Some(tokens), Some(seconds)) =
        (previous_tokens, previous_seconds, tokens, seconds)
    else {
        return None;
    };
    if tokens < previous_tokens || seconds < previous_seconds {
        return None;
    }
    let seconds_delta = seconds - previous_seconds;
    if !seconds_delta.is_finite() || seconds_delta <= 0.0 {
        return None;
    }
    let tokens_delta = tokens - previous_tokens;
    Some(tokens_delta as f64 / seconds_delta).filter(|value| value.is_finite())
}

struct TuiState {
    snapshot: Option<Snapshot>,
    status_error: Option<String>,
    refreshing: bool,
    refresh_seq: u64,
    selected: usize,
    table_state: TableState,
    focus: Focus,
    confirm: Option<ConfirmDialog>,
    active_operation: Option<ActiveOperation>,
    notice: Option<Notice>,
    last_updated: Option<Instant>,
    config: ConfigState,
    llama_selected: usize,
    llama_table_state: TableState,
    opencode_selected: usize,
    opencode_table_state: TableState,
    edit: Option<ConfigEditDialog>,
    config_confirm: Option<ConfigEditDialog>,
    telemetry_open: bool,
    telemetry: Option<TelemetrySnapshot>,
    telemetry_error: Option<String>,
    telemetry_refreshing: bool,
    telemetry_seq: u64,
    telemetry_cpu_history: Vec<Option<u64>>,
    telemetry_gpu_history: Vec<Option<u64>>,
    telemetry_prompt_history: Vec<Option<u64>>,
    telemetry_gen_history: Vec<Option<u64>>,
    telemetry_prev_throughput: Option<ThroughputCounters>,
    last_area: Rect,
    scrollbar_drag: Option<ScrollbarDrag>,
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
            focus: Focus::Models,
            confirm: None,
            active_operation: None,
            notice: None,
            last_updated: None,
            config: ConfigState::new(),
            llama_selected: 0,
            llama_table_state: TableState::new(),
            opencode_selected: 0,
            opencode_table_state: TableState::new(),
            edit: None,
            config_confirm: None,
            telemetry_open: false,
            telemetry: None,
            telemetry_error: None,
            telemetry_refreshing: false,
            telemetry_seq: 0,
            telemetry_cpu_history: Vec::new(),
            telemetry_gpu_history: Vec::new(),
            telemetry_prompt_history: Vec::new(),
            telemetry_gen_history: Vec::new(),
            telemetry_prev_throughput: None,
            last_area: Rect::default(),
            scrollbar_drag: None,
        }
    }

    fn configure_files(&mut self, models_ini: Option<PathBuf>, opencode_jsonc: Option<PathBuf>) {
        self.config.models.path = models_ini;
        self.config.opencode.path = opencode_jsonc;
        self.config.reload();
        self.sync_param_selections();
    }

    fn reload_config(&mut self) {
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

    fn open_param_edit(&mut self, pane: Focus) {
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

    fn save_config_edit(&mut self, edit: ConfigEditDialog) {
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

    fn selected_model_id(&self) -> Option<&str> {
        self.selected_model().map(|model| model.id.as_str())
    }

    fn llama_entries(&self) -> Vec<models_ini::Entry> {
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

    fn opencode_entries(&self) -> Vec<opencode::Entry> {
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

    fn sync_param_selections(&mut self) {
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

    fn reset_param_selections(&mut self) {
        self.llama_selected = 0;
        self.opencode_selected = 0;
        self.sync_param_selections();
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        let previous_id = self.selected_model_id().map(str::to_owned);
        let preferred_id = previous_id.clone().or_else(|| {
            snapshot
                .active_models()
                .first()
                .map(|model| model.id.clone())
        });

        let index = preferred_id
            .and_then(|id| snapshot.models.iter().position(|model| model.id == id))
            .unwrap_or_else(|| self.selected.min(snapshot.models.len().saturating_sub(1)));
        let empty = snapshot.models.is_empty();

        self.snapshot = Some(snapshot);
        if empty {
            self.selected = 0;
            self.table_state.select(None);
        } else {
            self.selected = index;
            self.table_state.select(Some(index));
        }
        if self.selected_model_id().map(str::to_owned) != previous_id {
            self.reset_param_selections();
        } else {
            self.sync_param_selections();
        }
    }

    fn set_selected_index(&mut self, index: usize) {
        let previous_id = self.selected_model_id().map(str::to_owned);
        let len = self
            .snapshot
            .as_ref()
            .map(|snapshot| snapshot.models.len())
            .unwrap_or(0);
        if len == 0 {
            self.selected = 0;
            self.table_state.select(None);
        } else {
            self.selected = index.min(len - 1);
            self.table_state.select(Some(self.selected));
        }
        if self.selected_model_id().map(str::to_owned) != previous_id {
            self.reset_param_selections();
        }
    }

    fn set_selection(&mut self, index: usize) {
        self.set_selected_index(index);
    }

    fn select_relative(&mut self, delta: isize) {
        let next = self.selected.saturating_add_signed(delta);
        self.set_selected_index(next);
    }

    fn select_id(&mut self, id: &str) {
        if let Some(index) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.models.iter().position(|model| model.id == id))
        {
            self.set_selected_index(index);
        }
    }

    fn begin_refresh(&mut self) -> Option<u64> {
        if self.refreshing || self.active_operation.is_some() {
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
            && !self.telemetry_open
            && self.active_operation.is_none()
            && self.confirm.is_none()
            && self.edit.is_none()
            && self.config_confirm.is_none()
    }

    fn open_telemetry(&mut self) {
        self.telemetry_open = true;
        self.telemetry = None;
        self.telemetry_error = None;
        self.telemetry_cpu_history.clear();
        self.telemetry_gpu_history.clear();
        self.telemetry_prompt_history.clear();
        self.telemetry_gen_history.clear();
        self.telemetry_prev_throughput = None;
    }

    fn close_telemetry(&mut self) {
        self.telemetry_open = false;
        self.telemetry_refreshing = false;
        self.telemetry_seq = self.telemetry_seq.wrapping_add(1);
        self.telemetry_prev_throughput = None;
    }

    fn begin_telemetry_refresh(&mut self) -> Option<u64> {
        if !self.telemetry_open || self.telemetry_refreshing || self.active_operation.is_some() {
            return None;
        }
        self.telemetry_seq = self.telemetry_seq.wrapping_add(1);
        self.telemetry_refreshing = true;
        Some(self.telemetry_seq)
    }

    fn fail_telemetry_start(&mut self, message: String) {
        self.telemetry_refreshing = false;
        self.telemetry_error = Some(message);
    }

    fn apply_telemetry_result(
        &mut self,
        seq: u64,
        result: Result<TelemetrySnapshot, BackendError>,
    ) {
        if !self.telemetry_refreshing || seq != self.telemetry_seq {
            return;
        }
        self.telemetry_refreshing = false;
        match result {
            Ok(snapshot) => {
                self.record_telemetry_history(&snapshot);
                self.telemetry = Some(snapshot);
                self.telemetry_error = None;
            }
            Err(error) => {
                self.telemetry_error = Some(error.to_string());
                self.telemetry_prev_throughput = None;
            }
        }
    }

    fn record_telemetry_history(&mut self, snapshot: &TelemetrySnapshot) {
        let cpu = normalized_percent(snapshot.host.cpu_percent);
        let gpu = normalized_percent(
            snapshot
                .host
                .gpu
                .as_ref()
                .and_then(|gpu| gpu.utilization_percent),
        );
        let (prompt, generation) = match &snapshot.model {
            ModelTelemetry::Model {
                metrics: Ok(metrics),
                ..
            } => {
                let current = ThroughputCounters::from_metrics(metrics);
                let previous = self.telemetry_prev_throughput;
                let prompt = previous
                    .and_then(|previous| {
                        interval_tokens_per_second(
                            previous.prompt_tokens,
                            previous.prompt_seconds,
                            current.prompt_tokens,
                            current.prompt_seconds,
                        )
                    })
                    .filter(|value| value.is_finite())
                    .map(|value| value.max(0.0).round() as u64);
                let generation = previous
                    .and_then(|previous| {
                        interval_tokens_per_second(
                            previous.predicted_tokens,
                            previous.predicted_seconds,
                            current.predicted_tokens,
                            current.predicted_seconds,
                        )
                    })
                    .filter(|value| value.is_finite())
                    .map(|value| value.max(0.0).round() as u64);
                self.telemetry_prev_throughput = Some(current);
                (prompt, generation)
            }
            _ => {
                self.telemetry_prev_throughput = None;
                (None, None)
            }
        };
        push_telemetry_history(&mut self.telemetry_cpu_history, cpu);
        push_telemetry_history(&mut self.telemetry_gpu_history, gpu);
        push_telemetry_history(&mut self.telemetry_prompt_history, prompt);
        push_telemetry_history(&mut self.telemetry_gen_history, generation);
    }

    fn begin_operation(&mut self, kind: OperationKind, target: String) {
        self.scrollbar_drag = None;
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        self.refreshing = false;
        self.telemetry_open = false;
        self.telemetry_refreshing = false;
        self.telemetry_seq = self.telemetry_seq.wrapping_add(1);
        self.confirm = None;
        self.notice = None;
        self.active_operation = Some(ActiveOperation {
            kind,
            target,
            phase: Phase::Preflight,
            started: Instant::now(),
        });
    }

    fn request_operation(&mut self, action: OperationKind) -> UiAction {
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
        let Some(snapshot) = self.snapshot.clone() else {
            self.notice = Some(Notice::info("Status wird noch geladen.".to_owned()));
            return UiAction::None;
        };
        let Some(model) = snapshot.models.get(self.selected).cloned() else {
            self.notice = Some(Notice::info("Keine Modelle im Bestand.".to_owned()));
            return UiAction::None;
        };
        let active_ids = snapshot
            .active_models()
            .iter()
            .map(|active| active.id.clone())
            .collect();
        self.confirm = Some(ConfirmDialog {
            action,
            target: model.id,
            target_state: model.state,
            active_ids,
        });
        UiAction::None
    }

    fn set_notice_error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::error(text));
    }

    fn handle_mouse(&mut self, mouse: MouseEvent) -> UiAction {
        if matches!(mouse.kind, MouseEventKind::Up(MouseButton::Left)) {
            self.scrollbar_drag = None;
            return UiAction::None;
        }
        if self.active_operation.is_some() {
            return UiAction::None;
        }
        if self.telemetry_open {
            return UiAction::None;
        }
        let area = self.last_area;
        if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
            return UiAction::None;
        }
        match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                self.handle_mouse_click(mouse.column, mouse.row, area)
            }
            MouseEventKind::Drag(MouseButton::Left) => self.handle_scrollbar_drag(mouse.row, area),
            MouseEventKind::ScrollUp => self.handle_mouse_scroll(mouse.column, mouse.row, area, -1),
            MouseEventKind::ScrollDown => {
                self.handle_mouse_scroll(mouse.column, mouse.row, area, 1)
            }
            _ => UiAction::None,
        }
    }

    fn scrollbar_tracks(&self, layout: &UiLayout) -> [(Focus, Rect, usize); 3] {
        [
            (
                Focus::Models,
                layout.models_area,
                self.snapshot
                    .as_ref()
                    .map(|snapshot| snapshot.models.len())
                    .unwrap_or(0),
            ),
            (
                Focus::LlamaParams,
                layout.llama_area,
                self.llama_entries().len(),
            ),
            (
                Focus::OpencodeParams,
                layout.opencode_area,
                self.opencode_entries().len(),
            ),
        ]
    }

    fn pane_offset(&self, pane: Focus) -> usize {
        match pane {
            Focus::Models => self.table_state.offset(),
            Focus::LlamaParams => self.llama_table_state.offset(),
            Focus::OpencodeParams => self.opencode_table_state.offset(),
            _ => 0,
        }
    }

    fn apply_scrollbar_offset(
        &mut self,
        pane: Focus,
        offset: usize,
        total: usize,
        viewport: usize,
    ) {
        if viewport == 0 || total == 0 {
            return;
        }
        let max_offset = total.saturating_sub(viewport);
        let offset = offset.min(max_offset);
        let end = offset.saturating_add(viewport).min(total);

        match pane {
            Focus::Models => {
                *self.table_state.offset_mut() = offset;
                let selected = self.selected.min(total - 1);
                if selected < offset || selected >= end {
                    let next = if selected < offset {
                        offset
                    } else {
                        end.saturating_sub(1)
                    };
                    self.set_selected_index(next);
                } else {
                    self.table_state.select(Some(selected));
                }
            }
            Focus::LlamaParams => {
                *self.llama_table_state.offset_mut() = offset;
                let selected = self.llama_selected.min(total - 1);
                if selected < offset || selected >= end {
                    self.llama_selected = if selected < offset {
                        offset
                    } else {
                        end.saturating_sub(1)
                    };
                }
                self.llama_table_state.select(Some(self.llama_selected));
            }
            Focus::OpencodeParams => {
                *self.opencode_table_state.offset_mut() = offset;
                let selected = self.opencode_selected.min(total - 1);
                if selected < offset || selected >= end {
                    self.opencode_selected = if selected < offset {
                        offset
                    } else {
                        end.saturating_sub(1)
                    };
                }
                self.opencode_table_state
                    .select(Some(self.opencode_selected));
            }
            _ => {}
        }
    }

    fn begin_scrollbar_drag(
        &mut self,
        pane: Focus,
        track_len: usize,
        viewport: usize,
        total: usize,
        click_index: usize,
        current_offset: usize,
    ) {
        let max_offset = total.saturating_sub(viewport);
        let (thumb_start, thumb_len) =
            scrollbar_thumb_bounds(track_len, viewport, total, current_offset);
        let grab_offset = if click_index >= thumb_start && click_index < thumb_start + thumb_len {
            click_index - thumb_start
        } else {
            let center = thumb_len / 2;
            let max_thumb_start = track_len.saturating_sub(thumb_len);
            let desired_start = click_index.saturating_sub(center).min(max_thumb_start);
            let offset =
                scrollbar_offset_for_thumb_start(track_len, thumb_len, max_offset, desired_start);
            self.apply_scrollbar_offset(pane, offset, total, viewport);
            click_index
                .saturating_sub(desired_start)
                .min(thumb_len.saturating_sub(1))
        };
        self.scrollbar_drag = Some(ScrollbarDrag { pane, grab_offset });
    }

    fn handle_scrollbar_drag(&mut self, row: u16, area: Rect) -> UiAction {
        if self.edit.is_some() || self.config_confirm.is_some() || self.confirm.is_some() {
            self.scrollbar_drag = None;
            return UiAction::None;
        }
        let Some(drag) = self.scrollbar_drag else {
            return UiAction::None;
        };
        let layout = UiLayout::compute(area, self);
        let tracks = self.scrollbar_tracks(&layout);
        let Some((_, pane_area, total)) = tracks
            .iter()
            .find(|(pane, _, _)| *pane == drag.pane)
            .copied()
        else {
            self.scrollbar_drag = None;
            return UiAction::None;
        };
        let Some(scrollbar_area) = scrollbar_area_for_list(pane_area, total) else {
            self.scrollbar_drag = None;
            return UiAction::None;
        };
        let viewport = table_visible_rows(pane_area);
        let track_len = scrollbar_area.height as usize;
        let relative_row = if row < scrollbar_area.y {
            0
        } else {
            (row - scrollbar_area.y) as usize
        }
        .min(track_len.saturating_sub(1));
        let current_offset = self.pane_offset(drag.pane);
        let (_, thumb_len) = scrollbar_thumb_bounds(track_len, viewport, total, current_offset);
        let max_thumb_start = track_len.saturating_sub(thumb_len);
        let desired_start = relative_row
            .saturating_sub(drag.grab_offset)
            .min(max_thumb_start);
        let max_offset = total.saturating_sub(viewport);
        let offset =
            scrollbar_offset_for_thumb_start(track_len, thumb_len, max_offset, desired_start);
        self.apply_scrollbar_offset(drag.pane, offset, total, viewport);
        UiAction::None
    }

    fn handle_mouse_click(&mut self, column: u16, row: u16, area: Rect) -> UiAction {
        self.scrollbar_drag = None;
        if self.edit.is_some() {
            let popup = edit_popup_area(area);
            let (confirm, cancel) =
                popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
            if rect_contains(confirm, column, row) {
                if let Some(edit) = self.edit.take() {
                    self.config_confirm = Some(edit);
                }
            } else if rect_contains(cancel, column, row) {
                self.edit = None;
            }
            return UiAction::None;
        }
        if self.config_confirm.is_some() {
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
            return UiAction::None;
        }
        if let Some(dialog) = &self.confirm {
            let popup = confirm_popup_area(area);
            let (confirm, cancel) = popup_button_rects(
                popup,
                dialog.action.confirm_button_label(),
                CONFIRM_CANCEL_LABEL,
            );
            if rect_contains(confirm, column, row) {
                if let Some(dialog) = self.confirm.take() {
                    return UiAction::StartOperation(dialog.action, dialog.target);
                }
            } else if rect_contains(cancel, column, row) {
                self.confirm = None;
            }
            return UiAction::None;
        }

        let layout = UiLayout::compute(area, self);
        let (load_button, unload_button) = action_button_rects(layout.actions_area);
        if rect_contains(load_button, column, row) {
            self.focus = Focus::LoadButton;
            return self.request_operation(OperationKind::Switch);
        }
        if rect_contains(unload_button, column, row) {
            self.focus = Focus::UnloadButton;
            return self.request_operation(OperationKind::Unload);
        }

        let tracks = self.scrollbar_tracks(&layout);
        for (pane, pane_area, total) in tracks {
            let Some(scrollbar_area) = scrollbar_area_for_list(pane_area, total) else {
                continue;
            };
            if rect_contains(scrollbar_area, column, row) {
                self.focus = pane;
                let viewport = table_visible_rows(pane_area);
                let click_index = (row - scrollbar_area.y) as usize;
                let current_offset = self.pane_offset(pane);
                self.begin_scrollbar_drag(
                    pane,
                    scrollbar_area.height as usize,
                    viewport,
                    total,
                    click_index,
                    current_offset,
                );
                return UiAction::None;
            }
        }

        if rect_contains(layout.models_area, column, row) {
            self.focus = Focus::Models;
            let model_count = self
                .snapshot
                .as_ref()
                .map(|snapshot| snapshot.models.len())
                .unwrap_or(0);
            if let Some(index) =
                table_row_at(layout.models_area, self.table_state.offset(), column, row)
                && index < model_count
            {
                self.set_selected_index(index);
            }
            return UiAction::None;
        }

        if rect_contains(layout.llama_area, column, row) {
            let len = self.llama_entries().len();
            if let Some(index) = table_row_at(
                layout.llama_area,
                self.llama_table_state.offset(),
                column,
                row,
            ) && index < len
            {
                if self.focus == Focus::LlamaParams && self.llama_selected == index {
                    self.open_param_edit(Focus::LlamaParams);
                } else {
                    self.focus = Focus::LlamaParams;
                    self.select_param_index(index, true);
                }
            } else {
                self.focus = Focus::LlamaParams;
            }
            return UiAction::None;
        }

        if rect_contains(layout.opencode_area, column, row) {
            let len = self.opencode_entries().len();
            if let Some(index) = table_row_at(
                layout.opencode_area,
                self.opencode_table_state.offset(),
                column,
                row,
            ) && index < len
            {
                if self.focus == Focus::OpencodeParams && self.opencode_selected == index {
                    self.open_param_edit(Focus::OpencodeParams);
                } else {
                    self.focus = Focus::OpencodeParams;
                    self.select_param_index(index, false);
                }
            } else {
                self.focus = Focus::OpencodeParams;
            }
            return UiAction::None;
        }

        UiAction::None
    }

    fn handle_mouse_scroll(&mut self, column: u16, row: u16, area: Rect, delta: isize) -> UiAction {
        if self.telemetry_open
            || self.edit.is_some()
            || self.config_confirm.is_some()
            || self.confirm.is_some()
        {
            return UiAction::None;
        }
        let layout = UiLayout::compute(area, self);
        if rect_contains(layout.models_area, column, row) {
            self.focus = Focus::Models;
            self.select_relative(delta);
        } else if rect_contains(layout.llama_area, column, row) {
            self.focus = Focus::LlamaParams;
            self.select_param_relative(delta, true);
        } else if rect_contains(layout.opencode_area, column, row) {
            self.focus = Focus::OpencodeParams;
            self.select_param_relative(delta, false);
        }
        UiAction::None
    }

    fn handle_key(&mut self, key: KeyEvent) -> UiAction {
        if !matches!(key.kind, KeyEventKind::Press | KeyEventKind::Repeat) {
            return UiAction::None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let ctrl_c = ctrl && matches!(key.code, KeyCode::Char('c' | 'C'));

        if self.active_operation.is_some() {
            // Während eines laufenden Vorgangs nicht beenden und keine Eingaben annehmen.
            return UiAction::None;
        }

        if self.telemetry_open {
            if ctrl_c {
                return UiAction::Quit;
            }
            return match key.code {
                KeyCode::Esc | KeyCode::Char('t' | 'T') => {
                    self.close_telemetry();
                    UiAction::None
                }
                KeyCode::Char('q' | 'Q') => UiAction::Quit,
                KeyCode::Char('r' | 'R') | KeyCode::F(5) => UiAction::TelemetryRefresh,
                _ => UiAction::None,
            };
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
                return UiAction::StartOperation(dialog.action, dialog.target);
            }
            return UiAction::None;
        }

        if ctrl_c {
            return UiAction::Quit;
        }
        match key.code {
            KeyCode::Char('q' | 'Q') | KeyCode::Esc => UiAction::Quit,
            KeyCode::Char('r' | 'R') | KeyCode::F(5) => UiAction::Refresh,
            KeyCode::Char('t' | 'T') => {
                self.open_telemetry();
                UiAction::TelemetryRefresh
            }
            KeyCode::Tab => {
                self.focus = self.focus.next();
                UiAction::None
            }
            KeyCode::BackTab => {
                self.focus = self.focus.previous();
                UiAction::None
            }
            _ => self.handle_focus_key(key),
        }
    }

    fn handle_focus_key(&mut self, key: KeyEvent) -> UiAction {
        match self.focus {
            Focus::Models => match key.code {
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
                    let len = self
                        .snapshot
                        .as_ref()
                        .map(|snapshot| snapshot.models.len())
                        .unwrap_or(0);
                    self.set_selection(len.saturating_sub(1));
                    UiAction::None
                }
                KeyCode::Enter => self.request_operation(OperationKind::Switch),
                KeyCode::Char('u' | 'U') => self.request_operation(OperationKind::Unload),
                _ => UiAction::None,
            },
            Focus::LoadButton => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.request_operation(OperationKind::Switch)
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    self.focus = Focus::UnloadButton;
                    UiAction::None
                }
                _ => UiAction::None,
            },
            Focus::UnloadButton => match key.code {
                KeyCode::Enter | KeyCode::Char(' ') => {
                    self.request_operation(OperationKind::Unload)
                }
                KeyCode::Up | KeyCode::Char('k') => {
                    self.focus = Focus::LoadButton;
                    UiAction::None
                }
                _ => UiAction::None,
            },
            Focus::LlamaParams => self.handle_param_key(key, true),
            Focus::OpencodeParams => self.handle_param_key(key, false),
        }
    }

    fn handle_param_key(&mut self, key: KeyEvent, llama: bool) -> UiAction {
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

    fn select_param_relative(&mut self, delta: isize, llama: bool) {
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

    fn select_param_index(&mut self, index: usize, llama: bool) {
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
            WorkerEvent::Telemetry { seq, result } => {
                self.apply_telemetry_result(seq, result.map(|snapshot| *snapshot))
            }
            WorkerEvent::OperationPhase {
                kind,
                target,
                phase,
            } => {
                if let Some(active) = &mut self.active_operation
                    && active.kind == kind
                    && active.target == target
                {
                    active.phase = phase;
                }
            }
            WorkerEvent::OperationFinished {
                kind,
                target,
                result,
            } => {
                if self
                    .active_operation
                    .as_ref()
                    .is_some_and(|active| active.kind == kind && active.target == target)
                {
                    self.active_operation = None;
                    self.apply_operation_result(result);
                }
            }
        }
    }

    fn apply_refresh_result(&mut self, seq: u64, result: Result<Snapshot, BackendError>) {
        if self.active_operation.is_some() || !self.refreshing || seq != self.refresh_seq {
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

    fn apply_operation_result(&mut self, result: OperationResult) {
        match result {
            OperationResult::Switch(result) => match result {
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
                Err(failure) => self.apply_failure(failure),
            },
            OperationResult::Unload(result) => match result {
                Ok(UnloadOutcome::Unloaded { target, snapshot }) => {
                    self.apply_snapshot(snapshot);
                    self.select_id(&target);
                    self.status_error = None;
                    self.last_updated = Some(Instant::now());
                    self.notice = Some(Notice::success(format!(
                        "Entladen bestätigt: {target} ist entladen."
                    )));
                }
                Ok(UnloadOutcome::NotLoaded { target, snapshot }) => {
                    self.apply_snapshot(snapshot);
                    self.select_id(&target);
                    self.status_error = None;
                    self.last_updated = Some(Instant::now());
                    self.notice = Some(Notice::success(format!(
                        "{target} ist nicht geladen; nichts geändert."
                    )));
                }
                Err(failure) => self.apply_failure(failure),
            },
        }
    }

    fn apply_failure(&mut self, failure: SwitchFailure) {
        let SwitchFailure {
            phase,
            detail,
            last_confirmed,
            ..
        } = failure;
        let last_text = match &last_confirmed {
            Some(snapshot) => summarize_snapshot(snapshot),
            None => "Status unbekannt (keine erfolgreiche Statusabfrage)".to_owned(),
        };
        if let Some(snapshot) = last_confirmed {
            self.apply_snapshot(snapshot);
            self.status_error = None;
            self.last_updated = Some(Instant::now());
        } else {
            self.status_error =
                Some("letzte Statusabfrage fehlgeschlagen (Details siehe Meldung)".to_owned());
        }
        self.notice = Some(Notice::error(format!(
            "Fehler in Phase {}: {} — Zuletzt bestätigter Zustand: {last_text}",
            phase.label(),
            detail
        )));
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

fn decode_pointer_segments(pointer: &str) -> Vec<String> {
    pointer
        .split('/')
        .skip(1)
        .map(|segment| segment.replace("~1", "/").replace("~0", "~"))
        .collect()
}

fn pointer_targets_model(pointer: &str, model_id: &str) -> bool {
    let segments = decode_pointer_segments(pointer);
    segments
        .windows(2)
        .any(|pair| pair[0] == "models" && pair[1] == model_id)
}

fn opencode_param_label(pointer: &str, model_id: &str) -> String {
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

fn spawn_telemetry<B>(backend: Arc<B>, sender: Sender<WorkerEvent>, seq: u64) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    spawn_telemetry_with_probe(backend, sender, seq, SystemHostProbe)
}

fn spawn_telemetry_with_probe<B, H>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    seq: u64,
    mut host: H,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
    H: HostProbe + 'static,
{
    thread::Builder::new()
        .name("deepthought-telemetry".to_owned())
        .spawn(move || {
            let mut collector = TelemetryCollector::new(&*backend, &mut host);
            let result = collector.collect().map(Box::new);
            let _ = sender.send(WorkerEvent::Telemetry { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Telemetrie konnte nicht gestartet werden: {error}"))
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
                let _ = sender.send(WorkerEvent::OperationPhase {
                    kind: OperationKind::Switch,
                    target: phase_target.clone(),
                    phase,
                });
            });
            let _ = sender.send(WorkerEvent::OperationFinished {
                kind: OperationKind::Switch,
                target,
                result: OperationResult::Switch(result),
            });
        })
        .map(|_| ())
        .map_err(|error| format!("Modellwechsel konnte nicht gestartet werden: {error}"))
}

fn spawn_unload<B>(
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
        .name("deepthought-unload".to_owned())
        .spawn(move || {
            let _lock = lock;
            let clock = SystemClock::new();
            let manager = Manager::new(&*backend, &clock, switch_options);
            let phase_target = target.clone();
            let result = manager.unload_observed(&target, |phase| {
                let _ = sender.send(WorkerEvent::OperationPhase {
                    kind: OperationKind::Unload,
                    target: phase_target.clone(),
                    phase,
                });
            });
            let _ = sender.send(WorkerEvent::OperationFinished {
                kind: OperationKind::Unload,
                target,
                result: OperationResult::Unload(result),
            });
        })
        .map(|_| ())
        .map_err(|error| format!("Entladen konnte nicht gestartet werden: {error}"))
}

fn run_loop<B>(
    terminal: &mut DefaultTerminal,
    backend: Arc<B>,
    options: TuiOptions,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    let (sender, receiver) = mpsc::channel();
    let mut state = TuiState::new();
    state.configure_files(options.models_ini.clone(), options.opencode_jsonc.clone());
    let refresh_interval = options.refresh_interval.max(Duration::from_secs(1));
    let telemetry_interval = options.telemetry_interval.max(Duration::from_millis(100));
    let mut next_auto_refresh = Instant::now() + refresh_interval;
    let mut next_telemetry_refresh = Instant::now();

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

        if state.telemetry_open
            && !state.telemetry_refreshing
            && state.active_operation.is_none()
            && now >= next_telemetry_refresh
        {
            next_telemetry_refresh = now + telemetry_interval;
            if let Some(seq) = state.begin_telemetry_refresh()
                && let Err(message) = spawn_telemetry(Arc::clone(&backend), sender.clone(), seq)
            {
                state.fail_telemetry_start(message);
                next_telemetry_refresh = Instant::now() + telemetry_interval;
            }
        }

        terminal
            .draw(|frame| draw(frame, &mut state, &options.router_url))
            .map_err(|error| format!("Zeichnen fehlgeschlagen: {error}"))?;

        let timeout = if state.active_operation.is_some()
            || state.refreshing
            || state.telemetry_refreshing
        {
            WORKER_POLL_INTERVAL
        } else if state.confirm.is_some() || state.edit.is_some() || state.config_confirm.is_some()
        {
            IDLE_POLL_INTERVAL
        } else {
            let next = if state.telemetry_open {
                next_telemetry_refresh
            } else {
                next_auto_refresh
            };
            next.saturating_duration_since(Instant::now())
                .min(IDLE_POLL_INTERVAL)
        };

        let has_event = event::poll(timeout)
            .map_err(|error| format!("Terminalereignis fehlgeschlagen: {error}"))?;
        if !has_event {
            continue;
        }
        let terminal_event =
            event::read().map_err(|error| format!("Terminalereignis fehlgeschlagen: {error}"))?;
        let action = match terminal_event {
            Event::Key(key) => state.handle_key(key),
            Event::Mouse(mouse) => state.handle_mouse(mouse),
            _ => continue,
        };

        match action {
            UiAction::None => {}
            UiAction::Quit => break,
            UiAction::Refresh => {
                state.reload_config();
                if let Some(seq) = state.begin_refresh() {
                    next_auto_refresh = Instant::now() + refresh_interval;
                    if let Err(message) =
                        spawn_refresh(Arc::clone(&backend), sender.clone(), options.switch, seq)
                    {
                        state.fail_refresh_start(message);
                    }
                }
            }
            UiAction::TelemetryRefresh => {
                if let Some(seq) = state.begin_telemetry_refresh() {
                    next_telemetry_refresh = Instant::now() + telemetry_interval;
                    if let Err(message) = spawn_telemetry(Arc::clone(&backend), sender.clone(), seq)
                    {
                        state.fail_telemetry_start(message);
                    }
                }
            }
            UiAction::StartOperation(kind, target) => match SwitchLock::acquire() {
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
                    let spawned = match kind {
                        OperationKind::Switch => spawn_switch(
                            Arc::clone(&backend),
                            sender.clone(),
                            options.switch,
                            target.clone(),
                            lock,
                        ),
                        OperationKind::Unload => spawn_unload(
                            Arc::clone(&backend),
                            sender.clone(),
                            options.switch,
                            target.clone(),
                            lock,
                        ),
                    };
                    match spawned {
                        Ok(()) => state.begin_operation(kind, target),
                        Err(message) => state.set_notice_error(message),
                    }
                }
            },
            UiAction::SaveConfig(edit) => state.save_config_edit(edit),
        }
    }

    Ok(())
}

fn rect_contains(rect: Rect, column: u16, row: u16) -> bool {
    rect.width > 0
        && rect.height > 0
        && column >= rect.x
        && column < rect.x.saturating_add(rect.width)
        && row >= rect.y
        && row < rect.y.saturating_add(rect.height)
}

fn table_row_at(area: Rect, offset: usize, column: u16, row: u16) -> Option<usize> {
    let inner_left = area.x.saturating_add(1);
    let inner_right = area.x.saturating_add(area.width).saturating_sub(1);
    let first_row = area.y.saturating_add(2);
    let last_row_exclusive = area.y.saturating_add(area.height).saturating_sub(1);
    if column < inner_left || column >= inner_right || row < first_row || row >= last_row_exclusive
    {
        return None;
    }
    Some(offset.saturating_add((row - first_row) as usize))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct UiLayout {
    header_area: Rect,
    status_area: Rect,
    models_area: Rect,
    actions_area: Rect,
    info_area: Rect,
    llama_area: Rect,
    opencode_area: Rect,
    notice_area: Rect,
    footer_area: Rect,
}

impl UiLayout {
    fn compute(area: Rect, state: &TuiState) -> Self {
        let notice_text = state
            .notice
            .as_ref()
            .map(|notice| notice.text.as_str())
            .unwrap_or("Bereit.");
        let inner_width = area.width.saturating_sub(2).max(1) as usize;
        let estimated_lines = estimate_wrapped_lines(notice_text, inner_width) + 1;
        let max_notice_height = area.height.saturating_sub(1 + 4 + 13 + 1).clamp(3, 10);
        let notice_height = (estimated_lines as u16 + 2).clamp(3, max_notice_height);

        let [
            header_area,
            status_area,
            main_area,
            notice_area,
            footer_area,
        ] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(4),
            Constraint::Min(13),
            Constraint::Length(notice_height),
            Constraint::Length(1),
        ])
        .areas(area);
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Percentage(40), Constraint::Percentage(60)])
                .areas(main_area);
        let [models_area, actions_area] =
            Layout::vertical([Constraint::Min(5), Constraint::Length(4)]).areas(left_area);
        let [info_area, llama_area, opencode_area] = Layout::vertical([
            Constraint::Length(5),
            Constraint::Min(4),
            Constraint::Min(4),
        ])
        .areas(right_area);
        Self {
            header_area,
            status_area,
            models_area,
            actions_area,
            info_area,
            llama_area,
            opencode_area,
            notice_area,
            footer_area,
        }
    }
}

fn action_button_rects(actions_area: Rect) -> (Rect, Rect) {
    let x = actions_area.x.saturating_add(1);
    let width = actions_area.width.saturating_sub(2);
    let y = actions_area.y.saturating_add(1);
    (
        Rect::new(x, y, width, 1),
        Rect::new(x, y.saturating_add(1), width, 1),
    )
}

fn popup_inner(popup: Rect) -> Rect {
    Rect::new(
        popup.x.saturating_add(1),
        popup.y.saturating_add(1),
        popup.width.saturating_sub(2),
        popup.height.saturating_sub(2),
    )
}

fn confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

fn edit_popup_area(area: Rect) -> Rect {
    popup_area(area, 11)
}

fn config_confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, 12)
}

fn popup_button_rects(popup: Rect, confirm_label: &str, cancel_label: &str) -> (Rect, Rect) {
    let inner = popup_inner(popup);
    let y = inner.y.saturating_add(inner.height.saturating_sub(1));
    let confirm_text = format!("[ {confirm_label} ]");
    let confirm_width = (confirm_text.chars().count() as u16).min(inner.width);
    let gap = 2u16.min(inner.width.saturating_sub(confirm_width));
    let cancel_x = inner.x.saturating_add(confirm_width).saturating_add(gap);
    let remaining = inner.x.saturating_add(inner.width).saturating_sub(cancel_x);
    let cancel_text = format!("[ {cancel_label} ]");
    let cancel_width = (cancel_text.chars().count() as u16).min(remaining);
    (
        Rect::new(inner.x, y, confirm_width, 1),
        Rect::new(cancel_x, y, cancel_width, 1),
    )
}

fn draw_popup_buttons(frame: &mut Frame, popup: Rect, confirm_label: &str, cancel_label: &str) {
    let (confirm_rect, cancel_rect) = popup_button_rects(popup, confirm_label, cancel_label);
    let style = Style::new()
        .fg(Color::Black)
        .bg(Color::Yellow)
        .add_modifier(Modifier::BOLD);
    frame.render_widget(
        Paragraph::new(format!("[ {confirm_label} ]")).style(style),
        confirm_rect,
    );
    frame.render_widget(
        Paragraph::new(format!("[ {cancel_label} ]")).style(style),
        cancel_rect,
    );
}

fn draw_dialog_popup<'a>(
    frame: &mut Frame,
    popup: Rect,
    title: &str,
    content: Vec<Line<'a>>,
    confirm_label: &str,
    cancel_label: &str,
) {
    frame.render_widget(Clear, popup);
    let block = Block::bordered()
        .title(format!(" {title} "))
        .border_style(Style::new().fg(Color::Yellow));
    frame.render_widget(block, popup);
    let inner = popup_inner(popup);
    let content_area = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(1),
    );
    frame.render_widget(
        Paragraph::new(content).wrap(Wrap { trim: true }),
        content_area,
    );
    draw_popup_buttons(frame, popup, confirm_label, cancel_label);
}

fn draw(frame: &mut Frame, state: &mut TuiState, router_url: &str) {
    let area = frame.area();
    if area.width < MIN_WIDTH || area.height < MIN_HEIGHT {
        let mut text = format!(
            "Terminal zu klein (benötigt mindestens {MIN_WIDTH}x{MIN_HEIGHT}, aktuell {}x{}).",
            area.width, area.height
        );
        if state.active_operation.is_some() {
            text.push_str(" Vorgang läuft; Terminal nicht schließen.");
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

    state.last_area = area;
    if state.telemetry_open {
        draw_telemetry_view(frame, area, state, router_url);
        return;
    }
    let layout = UiLayout::compute(area, state);
    let notice_text = state
        .notice
        .as_ref()
        .map(|notice| notice.text.clone())
        .unwrap_or_else(|| "Bereit.".to_owned());

    let mut header_spans = vec![Span::styled(
        " DeepThought ",
        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
    )];
    if !router_url.is_empty() {
        header_spans.push(Span::raw(format!("· {router_url}")));
    }
    frame.render_widget(Paragraph::new(Line::from(header_spans)), layout.header_area);

    let status_is_error = state.status_error.is_some();
    let status_style = if status_is_error {
        Style::new().fg(Color::Red).add_modifier(Modifier::BOLD)
    } else {
        Style::new()
    };
    let status_border = if status_is_error {
        Style::new().fg(Color::Red)
    } else {
        Style::new().fg(Color::Gray)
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
        layout.status_area,
    );

    draw_models(frame, layout.models_area, state);
    draw_actions(frame, layout.actions_area, state);
    draw_selected_model_info(frame, layout.info_area, state);
    draw_llama_params(frame, layout.llama_area, state);
    draw_opencode_params(frame, layout.opencode_area, state);

    let notice_kind = state.notice.as_ref().map(|notice| notice.kind);
    let (notice_border, notice_style) = match notice_kind {
        Some(NoticeKind::Error) => (
            Style::new().fg(Color::Red),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        ),
        Some(NoticeKind::Success) => (Style::new().fg(Color::Green), Style::new().fg(Color::Green)),
        Some(NoticeKind::Info) => (Style::new().fg(Color::Gray), Style::new()),
        None => (Style::new().fg(Color::Gray), Style::new().fg(Color::Gray)),
    };
    let notice_block = Block::bordered()
        .title(" Meldung ")
        .border_style(notice_border);
    frame.render_widget(
        Paragraph::new(notice_text)
            .style(notice_style)
            .wrap(Wrap { trim: true })
            .block(notice_block),
        layout.notice_area,
    );

    let footer = if let Some(active) = &state.active_operation {
        match active.kind {
            OperationKind::Switch => "Wechsel läuft – bitte warten; Terminal nicht schließen.",
            OperationKind::Unload => "Entladen läuft – bitte warten; Terminal nicht schließen.",
        }
    } else if state.confirm.is_some() {
        "Klick auf Schaltfläche oder y/Enter: Bestätigen   n/Esc: Abbrechen"
    } else if state.edit.is_some() {
        "Text eingeben   Klick auf Schaltfläche oder Enter: Bestätigen   Esc: Abbrechen"
    } else if state.config_confirm.is_some() {
        "Klick auf Schaltfläche oder y/Enter: Schreiben   n/Esc: Abbrechen"
    } else {
        match state.focus {
            Focus::Models => {
                "↑/↓/Maus: Modell   Enter/Klick: Laden/Wechseln   u: Entladen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   q: Beenden"
            }
            Focus::LoadButton => {
                "Enter/Klick: Laden/Wechseln   ↓: Entladen   Tab: Fokus   r: Aktualisieren   t: Telemetrie   q: Beenden"
            }
            Focus::UnloadButton => {
                "Enter/Klick: Entladen   ↑: Laden/Wechseln   Tab: Fokus   r: Aktualisieren   t: Telemetrie   q: Beenden"
            }
            Focus::LlamaParams | Focus::OpencodeParams => {
                "↑/↓/Maus: Parameter   Enter/Klick: Bearbeiten   Tab: Fokus   r: Aktualisieren   t: Telemetrie   q: Beenden"
            }
        }
    };
    frame.render_widget(
        Paragraph::new(footer).style(Style::new().fg(Color::White)),
        layout.footer_area,
    );

    if let Some(active) = &state.active_operation {
        draw_operation_popup(frame, area, active);
    } else if let Some(dialog) = &state.confirm {
        draw_confirm_popup(frame, area, dialog);
    } else if let Some(edit) = &state.edit {
        draw_config_edit_popup(frame, area, edit);
    } else if let Some(confirm) = &state.config_confirm {
        draw_config_confirm_popup(frame, area, confirm);
    }
}

fn normalized_percent(value: Option<f64>) -> Option<u64> {
    value
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0).round() as u64)
}

fn push_telemetry_history(history: &mut Vec<Option<u64>>, value: Option<u64>) {
    if history.len() >= TELEMETRY_HISTORY_LEN {
        history.remove(0);
    }
    history.push(value);
}

fn telemetry_panel(title: String, color: Color) -> Block<'static> {
    Block::bordered()
        .title(Line::from(Span::styled(
            title,
            Style::new().fg(color).add_modifier(Modifier::BOLD),
        )))
        .border_style(Style::new().fg(color))
}

fn draw_telemetry_view(frame: &mut Frame, area: Rect, state: &TuiState, router_url: &str) {
    if area.width < MIN_WIDTH || area.height < TELEMETRY_MIN_HEIGHT {
        let text = format!(
            "Terminal zu klein für Telemetrie (benötigt mindestens {MIN_WIDTH}x{TELEMETRY_MIN_HEIGHT}, aktuell {}x{}). Bitte Fenster vergrößern; Esc/t zurück, q beendet.",
            area.width, area.height
        );
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: true })
                .alignment(Alignment::Center)
                .style(Style::new().add_modifier(Modifier::BOLD)),
            area,
        );
        return;
    }

    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);

    let mut header_spans = vec![
        Span::styled(
            " DeepThought ",
            Style::new()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            " Telemetrie ",
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        ),
    ];
    if !router_url.is_empty() && area.width >= 80 {
        header_spans.push(Span::styled(
            format!("· {router_url} "),
            Style::new().fg(Color::Gray),
        ));
    }
    let (status_text, status_color) = if state.telemetry_error.is_some() {
        ("● FEHLER", Color::Red)
    } else if state.telemetry.is_some() {
        ("● LIVE", Color::Green)
    } else {
        ("… LÄDT", Color::Yellow)
    };
    header_spans.push(Span::styled(
        status_text,
        Style::new().fg(status_color).add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(Paragraph::new(Line::from(header_spans)), header_area);

    let footer_text = if area.width >= 72 {
        "  r/F5: aktualisieren  ·  Esc/t: zurück  ·  q: beenden"
    } else {
        "  r/F5  ·  Esc/t  ·  q"
    };
    let footer = Line::from(vec![
        Span::styled(
            " 1-s-Aktualisierung ",
            Style::new().fg(Color::Black).bg(Color::Green),
        ),
        Span::raw(footer_text),
    ]);
    frame.render_widget(
        Paragraph::new(footer).style(Style::new().fg(Color::White)),
        footer_area,
    );

    let (error_area, dashboard_area) = if state.telemetry_error.is_some() {
        let [error_area, dashboard_area] =
            Layout::vertical([Constraint::Length(1), Constraint::Min(3)]).areas(body_area);
        (Some(error_area), dashboard_area)
    } else {
        (None, body_area)
    };
    if let (Some(error_area), Some(error)) = (error_area, state.telemetry_error.as_ref()) {
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    " Aktualisierung fehlgeschlagen: ",
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                ),
                Span::styled(error.clone(), Style::new().fg(Color::Red)),
                Span::styled(
                    "  ·  letzter Stand bleibt sichtbar",
                    Style::new().fg(Color::Gray),
                ),
            ])),
            error_area,
        );
    }

    let Some(snapshot) = state.telemetry.as_ref() else {
        let block = telemetry_panel(" Telemetrie ".to_owned(), Color::Cyan);
        let message = if let Some(error) = &state.telemetry_error {
            format!("Keine Telemetrie verfügbar: {error}")
        } else {
            "Telemetrie wird geladen ...".to_owned()
        };
        frame.render_widget(
            Paragraph::new(message)
                .centered()
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            dashboard_area,
        );
        return;
    };

    let slot_lines = telemetry_slot_line_count(snapshot);
    let slots_height = (slot_lines as u16 + 2)
        .clamp(3, 8)
        .min(dashboard_area.height.saturating_sub(8).max(3));

    if dashboard_area.width >= 100 && dashboard_area.height >= 30 {
        let [left_area, right_area] =
            Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)])
                .areas(dashboard_area);
        let router_height = router_full_height(snapshot);
        let [router_area, gpu_area, slots_area] = Layout::vertical([
            Constraint::Length(router_height),
            Constraint::Min(5),
            Constraint::Length(slots_height),
        ])
        .areas(left_area);
        let host_min_height = host_full_height(snapshot);
        let threads_height = wide_threads_panel_height(
            right_area.width.saturating_sub(2),
            snapshot.host.cpu_threads.len(),
            dashboard_area.height,
            host_min_height,
        );
        let [host_area, threads_area] = Layout::vertical([
            Constraint::Min(host_min_height),
            Constraint::Length(threads_height),
        ])
        .areas(right_area);
        draw_router_panel(frame, router_area, snapshot, state);
        draw_gpu_panel(frame, gpu_area, snapshot, state);
        draw_slots_panel(frame, slots_area, snapshot);
        draw_host_panel(frame, host_area, snapshot, state);
        draw_cpu_threads_panel(frame, threads_area, &snapshot.host.cpu_threads);
    } else {
        let compact_slots_height = slots_height.min(5);
        let threads_min = min_thread_panel_height(
            dashboard_area.width.saturating_sub(2),
            snapshot.host.cpu_threads.len(),
        );
        let available_panels = dashboard_area
            .height
            .saturating_sub(compact_slots_height + threads_min);
        let (router_height, gpu_height, host_height) =
            narrow_panel_heights(available_panels, snapshot);
        let threads_height = dashboard_area
            .height
            .saturating_sub(router_height + gpu_height + host_height + compact_slots_height)
            .max(threads_min);
        let [router_area, gpu_area, host_area, threads_area, slots_area] = Layout::vertical([
            Constraint::Length(router_height),
            Constraint::Length(gpu_height),
            Constraint::Length(host_height),
            Constraint::Length(threads_height),
            Constraint::Length(compact_slots_height),
        ])
        .areas(dashboard_area);
        draw_router_panel(frame, router_area, snapshot, state);
        draw_gpu_panel(frame, gpu_area, snapshot, state);
        draw_host_panel(frame, host_area, snapshot, state);
        draw_cpu_threads_panel(frame, threads_area, &snapshot.host.cpu_threads);
        draw_slots_panel(frame, slots_area, snapshot);
    }
}

const GPU_COMPACT_HEIGHT: u16 = 6;
const GPU_FULL_HEIGHT: u16 = 14;

fn router_text_lines(snapshot: &TelemetrySnapshot) -> usize {
    match &snapshot.model {
        ModelTelemetry::NoModel => 1,
        ModelTelemetry::MultipleModels(_) => 2,
        ModelTelemetry::Model { metrics, .. } => match metrics {
            Ok(_) => 5,
            Err(_) => 2,
        },
    }
}

fn router_full_height(snapshot: &TelemetrySnapshot) -> u16 {
    let sparklines = match &snapshot.model {
        ModelTelemetry::Model { metrics: Ok(_), .. } => 2,
        _ => 0,
    };
    (router_text_lines(snapshot) + sparklines + 2) as u16
}

fn host_content_lines(snapshot: &TelemetrySnapshot, sparklines: bool) -> usize {
    let notes = if snapshot.host.notes.is_empty() { 0 } else { 1 };
    // Name, CPU-Balken, RAM, Swap, Load Average (+ Sparkline, Hinweis).
    let base = if sparklines { 6 } else { 5 };
    base + notes
}

fn host_full_height(snapshot: &TelemetrySnapshot) -> u16 {
    (host_content_lines(snapshot, true) + 2) as u16
}

fn min_thread_panel_height(inner_width: u16, count: usize) -> u16 {
    let width = inner_width as usize;
    let count = count.max(1);
    let gap = 1;
    // Schmalster Balken (1 Zeichen): "T00 " + Balken + " " + "100%".
    let cell_width = 4 + 1 + 1 + 4;
    let columns = ((width + gap) / (cell_width + gap)).max(1);
    let rows = count.div_ceil(columns);
    rows as u16 + 2
}

fn threads_panel_height_for_bar_width(inner_width: u16, count: usize, bar_width: u16) -> u16 {
    let width = inner_width as usize;
    let count = count.max(1);
    let cell_width = 4 + bar_width as usize + 1 + 4;
    let gap = if cell_width >= 13 { 2 } else { 1 };
    let columns = ((width + gap) / (cell_width + gap)).max(1);
    let rows = count.div_ceil(columns);
    rows as u16 + 2
}

fn wide_threads_panel_height(
    inner_width: u16,
    count: usize,
    main_height: u16,
    host_min_height: u16,
) -> u16 {
    let min_height = min_thread_panel_height(inner_width, count);
    let desired = threads_panel_height_for_bar_width(inner_width, count, 8).max(min_height);
    let max_allowed = main_height.saturating_sub(host_min_height).max(min_height);
    desired.min(max_allowed)
}

fn narrow_panel_heights(available: u16, snapshot: &TelemetrySnapshot) -> (u16, u16, u16) {
    let full_router = router_full_height(snapshot);
    let full_host = host_full_height(snapshot);
    let full_total = full_router + full_host + GPU_FULL_HEIGHT;
    let compact_router = (router_text_lines(snapshot) as u16 + 2).max(5);
    let compact_host = ((host_content_lines(snapshot, false) + 2) as u16).max(6);
    let compact_total = compact_router + compact_host + GPU_COMPACT_HEIGHT;
    if available >= full_total {
        return (full_router, GPU_FULL_HEIGHT, full_host);
    }
    if available >= compact_total {
        return (compact_router, GPU_COMPACT_HEIGHT, compact_host);
    }

    let mut deficit = compact_total - available;
    let mut router_height = compact_router;
    let shrink = deficit.min(router_height.saturating_sub(5));
    router_height -= shrink;
    deficit -= shrink;
    let mut host_height = compact_host;
    let shrink = deficit.min(host_height.saturating_sub(6));
    host_height -= shrink;
    deficit -= shrink;
    let mut gpu_height = GPU_COMPACT_HEIGHT;
    let shrink = deficit.min(gpu_height.saturating_sub(5));
    gpu_height -= shrink;
    deficit -= shrink;
    if deficit > 0 {
        let shrink = deficit.min(router_height.saturating_sub(3));
        router_height -= shrink;
        deficit -= shrink;
    }
    if deficit > 0 {
        let shrink = deficit.min(host_height.saturating_sub(3));
        host_height -= shrink;
        deficit -= shrink;
    }
    if deficit > 0 {
        gpu_height = gpu_height.saturating_sub(deficit.min(gpu_height.saturating_sub(3)));
    }
    (router_height, gpu_height, host_height)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ThreadGridLayout {
    columns: usize,
    rows: usize,
    bar_width: usize,
    gap: usize,
}

fn cpu_thread_grid_layout(inner_width: u16, inner_height: u16, count: usize) -> ThreadGridLayout {
    let width = inner_width as usize;
    let height = (inner_height as usize).max(1);
    let mut fallback = ThreadGridLayout {
        columns: 1,
        rows: count.max(1),
        bar_width: 1,
        gap: 1,
    };
    for bar_width in (1..=20).rev() {
        // "T00 " + Balken + " " + "100%"
        let cell_width = 4 + bar_width + 1 + 4;
        let gap = if cell_width >= 13 { 2 } else { 1 };
        let columns = ((width + gap) / (cell_width + gap)).max(1);
        let rows = count.max(1).div_ceil(columns);
        let layout = ThreadGridLayout {
            columns,
            rows,
            bar_width,
            gap,
        };
        if rows <= height {
            return layout;
        }
        fallback = layout;
    }
    fallback
}

fn draw_cpu_threads_panel(frame: &mut Frame, area: Rect, threads: &[Option<f64>]) {
    let block = telemetry_panel(format!(" CPU-Threads · {} ", threads.len()), Color::Blue);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    if threads.is_empty() {
        frame.render_widget(
            Paragraph::new("CPU-Threads nicht verfügbar").style(Style::new().fg(Color::Gray)),
            inner,
        );
        return;
    }
    let layout = cpu_thread_grid_layout(inner.width, inner.height, threads.len());
    let bar_width = layout.bar_width;
    let lines: Vec<Line<'static>> = threads
        .chunks(layout.columns)
        .enumerate()
        .take(inner.height as usize)
        .map(|(row, chunk)| {
            let mut spans = Vec::new();
            for (offset, percent) in chunk.iter().enumerate() {
                if offset > 0 {
                    spans.push(Span::raw(" ".repeat(layout.gap)));
                }
                let index = row * layout.columns + offset;
                spans.push(Span::styled(
                    format!("T{index:02} "),
                    Style::new().fg(Color::Gray),
                ));
                let value = percent
                    .filter(|value| value.is_finite())
                    .map(|value| value.clamp(0.0, 100.0));
                let filled = value
                    .map(|value| (value / 100.0 * bar_width as f64).round() as usize)
                    .unwrap_or(0)
                    .min(bar_width);
                let color = match value {
                    None => Color::Gray,
                    Some(value) if value >= 85.0 => Color::Red,
                    Some(value) if value >= 60.0 => Color::Yellow,
                    Some(_) => Color::Green,
                };
                spans.push(Span::styled(
                    "█".repeat(filled),
                    Style::new().fg(color).add_modifier(Modifier::BOLD),
                ));
                spans.push(Span::styled(
                    "░".repeat(bar_width - filled),
                    Style::new().fg(Color::DarkGray),
                ));
                let text = match value {
                    Some(value) => format!("{value:>3.0}%"),
                    None => format!("{:>4}", "–"),
                };
                spans.push(Span::raw(" "));
                spans.push(Span::styled(text, Style::new().fg(color)));
            }
            Line::from(spans)
        })
        .collect();
    let lines_height = lines.len() as u16;
    let top_padding = inner.height.saturating_sub(lines_height) / 2;
    frame.render_widget(
        Paragraph::new(lines),
        Rect {
            y: inner.y + top_padding,
            height: inner.height.saturating_sub(top_padding),
            ..inner
        },
    );
}

fn telemetry_slot_line_count(snapshot: &TelemetrySnapshot) -> usize {
    match &snapshot.model {
        ModelTelemetry::Model {
            slots: Ok(slots), ..
        } => slots.len().max(1),
        _ => 1,
    }
}

fn draw_router_panel(
    frame: &mut Frame,
    area: Rect,
    snapshot: &TelemetrySnapshot,
    state: &TuiState,
) {
    let block = telemetry_panel(" Modell / Router ".to_owned(), Color::Cyan);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    match &snapshot.model {
        ModelTelemetry::NoModel => {
            lines.push(Line::from(Span::styled(
                "Kein Modell geladen.",
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            )));
        }
        ModelTelemetry::MultipleModels(ids) => {
            lines.push(Line::from(vec![
                Span::styled(
                    "Mehrere Modelle aktiv: ",
                    Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
                ),
                Span::styled(ids.join(", "), Style::new().fg(Color::Yellow)),
            ]));
            lines.push(Line::from(Span::styled(
                "Router-Metriken werden nicht abgefragt.",
                Style::new().fg(Color::Gray),
            )));
        }
        ModelTelemetry::Model {
            id,
            state,
            runtime_seconds,
            metrics,
            slots: _,
        } => {
            let state_color = match state {
                ModelState::Loaded => Color::Green,
                ModelState::Loading => Color::Yellow,
                ModelState::Sleeping => Color::Blue,
                _ => Color::Gray,
            };
            let runtime = runtime_seconds
                .map(format_duration)
                .unwrap_or_else(|| "unbekannt".to_owned());
            lines.push(Line::from(vec![
                Span::styled(
                    id.clone(),
                    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ),
                Span::raw(" "),
                Span::styled(
                    format!("[{}]", state.as_str()),
                    Style::new().fg(state_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    format!("  ·  Laufzeit: {runtime}"),
                    Style::new().fg(Color::Gray),
                ),
            ]));

            match metrics {
                Ok(metrics) => {
                    lines.push(Line::from(vec![
                        Span::styled("Anfragen  ", Style::new().fg(Color::Gray)),
                        Span::styled(
                            format!("{} aktiv", format_opt_u64(metrics.requests_processing)),
                            Style::new().fg(Color::Yellow),
                        ),
                        Span::raw(" · "),
                        Span::styled(
                            format!("{} wartend", format_opt_u64(metrics.requests_deferred)),
                            Style::new().fg(Color::Yellow),
                        ),
                        Span::raw(" · Busy/Decode "),
                        Span::styled(
                            format_opt_f64(metrics.busy_slots_per_decode, 2, ""),
                            Style::new().fg(Color::Cyan),
                        ),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("Ø-Durchsatz ", Style::new().fg(Color::Gray)),
                        Span::raw("Prompt "),
                        Span::styled(
                            format_opt_f64(
                                metrics.cumulative_prompt_tokens_per_second(),
                                1,
                                "tok/s",
                            ),
                            Style::new().fg(Color::Cyan),
                        ),
                        Span::raw(" · Generierung "),
                        Span::styled(
                            format_opt_f64(
                                metrics.cumulative_predicted_tokens_per_second(),
                                1,
                                "tok/s",
                            ),
                            Style::new().fg(Color::Green),
                        ),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("Tokens    ", Style::new().fg(Color::Gray)),
                        Span::raw(format!(
                            "Prompt {} · Cache {} · Generiert {}",
                            format_opt_u64(metrics.prompt_tokens_total),
                            format_opt_u64(metrics.prompt_tokens_cached_total),
                            format_opt_u64(metrics.predicted_tokens_total),
                        )),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("          ", Style::new().fg(Color::Gray)),
                        Span::raw(format!(
                            "Decode {} · Max. Sequenz {}",
                            format_opt_u64(metrics.decode_total),
                            format_opt_u64(metrics.max_sequence_tokens),
                        )),
                    ]));
                }
                Err(error) => {
                    lines.push(
                        Line::from(format!("Router-Metriken: nicht verfügbar: {error}"))
                            .style(Style::new().fg(Color::Red)),
                    );
                }
            }
        }
    }

    let line_count = lines.len() as u16;
    let text_height = line_count.min(inner.height);
    let graph_height = inner.height.saturating_sub(text_height);
    let text_area = Rect {
        x: inner.x,
        y: inner.y,
        width: inner.width,
        height: text_height,
    };
    frame.render_widget(Paragraph::new(lines), text_area);

    let mut y = inner.y + text_height;
    if graph_height >= 2 {
        draw_inline_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            "Prompt tok/s ",
            &state.telemetry_prompt_history,
            Color::Cyan,
            10,
        );
        y += 1;
        draw_inline_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            "Generierung tok/s ",
            &state.telemetry_gen_history,
            Color::Green,
            10,
        );
    } else if graph_height == 1 {
        draw_inline_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            "Generierung tok/s ",
            &state.telemetry_gen_history,
            Color::Green,
            10,
        );
    }
}

fn draw_inline_sparkline(
    frame: &mut Frame,
    area: Rect,
    label: &str,
    history: &[Option<u64>],
    color: Color,
    min_max: u64,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let label_width = label.chars().count() as u16;
    if area.width <= label_width + 1 {
        frame.render_widget(
            Paragraph::new(label.to_owned()).style(Style::new().fg(Color::Gray)),
            area,
        );
        return;
    }
    let [label_area, graph_area] =
        Layout::horizontal([Constraint::Length(label_width), Constraint::Min(1)]).areas(area);
    frame.render_widget(
        Paragraph::new(label.to_owned()).style(Style::new().fg(Color::Gray)),
        label_area,
    );
    let start = history.len().saturating_sub(graph_area.width as usize);
    let visible = &history[start..];
    let max = sparkline_ceiling(visible, min_max);
    frame.render_widget(
        Sparkline::default()
            .data(visible.iter().copied())
            .max(max)
            .absent_value_symbol(" ")
            .absent_value_style(Style::new().fg(Color::DarkGray))
            .style(Style::new().fg(color)),
        graph_area,
    );
}

fn draw_percent_gauge(
    frame: &mut Frame,
    area: Rect,
    label: String,
    percent: Option<f64>,
    low_color: Color,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let ratio = percent
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0) / 100.0)
        .unwrap_or(0.0);
    let gauge_color = match percent {
        None => Color::Gray,
        Some(value) if value >= 85.0 => Color::Red,
        Some(value) if value >= 60.0 => Color::Yellow,
        Some(_) => low_color,
    };
    frame.render_widget(
        LineGauge::default()
            .ratio(ratio)
            .label(Line::from(Span::styled(
                label,
                Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
            )))
            .filled_symbol("█")
            .unfilled_symbol("░")
            .filled_style(Style::new().fg(gauge_color))
            .unfilled_style(Style::new().fg(Color::Gray))
            .style(Style::new().fg(Color::White)),
        area,
    );
}

fn draw_host_panel(frame: &mut Frame, area: Rect, snapshot: &TelemetrySnapshot, state: &TuiState) {
    let host = &snapshot.host;
    let block = telemetry_panel(" CPU ".to_owned(), Color::Blue);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let cpu_spark_height = host_sparkline_height(inner.height, !host.notes.is_empty());
    let mut y = inner.y;
    let mut remaining = inner.height;

    if remaining > 0 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                host.cpu_name.as_deref().unwrap_or("–").to_owned(),
                Style::new().fg(Color::Blue).add_modifier(Modifier::BOLD),
            ))),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("CPU  {}", format_opt_f64(host.cpu_percent, 1, "%")),
            host.cpu_percent,
            Color::Cyan,
        );
        y += 1;
        remaining -= 1;
    }
    if cpu_spark_height > 0 && remaining >= cpu_spark_height {
        draw_history_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: cpu_spark_height,
            },
            &state.telemetry_cpu_history,
            Color::Cyan,
        );
        y += cpu_spark_height;
        remaining -= cpu_spark_height;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("RAM  {}", format_memory(host.memory.as_ref())),
            host.memory.as_ref().and_then(MemoryTelemetry::percent),
            Color::Cyan,
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("Swap {}", format_memory(host.swap.as_ref())),
            host.swap.as_ref().and_then(MemoryTelemetry::percent),
            Color::Cyan,
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        let notes = if host.notes.is_empty() {
            String::new()
        } else {
            format!("  ·  {}", host.notes.join("  ·  "))
        };
        let load = match &host.load {
            Some(load) => format!("{:.2} / {:.2} / {:.2}", load.one, load.five, load.fifteen),
            None => "–".to_owned(),
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("Load Average  ", Style::new().fg(Color::Gray)),
                Span::styled(load, Style::new().fg(Color::White)),
                Span::styled(notes, Style::new().fg(Color::Gray)),
            ]))
            .wrap(Wrap { trim: false }),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: remaining,
            },
        );
    }
}

const PERCENT_SPARKLINE_MAX: u64 = 100;

fn sparkline_ceiling(history: &[Option<u64>], min_max: u64) -> u64 {
    history
        .iter()
        .flatten()
        .copied()
        .max()
        .unwrap_or(0)
        .max(min_max)
}

fn draw_history_sparkline(frame: &mut Frame, area: Rect, history: &[Option<u64>], color: Color) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let start = history.len().saturating_sub(area.width as usize);
    let visible = &history[start..];
    let max = sparkline_ceiling(visible, PERCENT_SPARKLINE_MAX);
    frame.render_widget(
        Sparkline::default()
            .data(visible.iter().copied())
            .max(max)
            .absent_value_symbol(" ")
            .absent_value_style(Style::new().fg(Color::DarkGray))
            .style(Style::new().fg(color)),
        area,
    );
}

fn gpu_sparkline_height(inner_height: u16) -> u16 {
    // Feste Textzeilen: Name, GPU-Balken, VRAM-Balken, Temp./Leistung/Takt.
    const FIXED_LINES: u16 = 4;
    inner_height.saturating_sub(FIXED_LINES)
}

fn host_sparkline_height(inner_height: u16, has_notes: bool) -> u16 {
    // Feste Textzeilen: Name, CPU-Balken, RAM-Balken, Swap, Load Average (+ Hinweis).
    let fixed_lines = 5 + u16::from(has_notes);
    inner_height.saturating_sub(fixed_lines)
}

fn draw_gpu_panel(frame: &mut Frame, area: Rect, snapshot: &TelemetrySnapshot, state: &TuiState) {
    let block = telemetry_panel(" GPU ".to_owned(), Color::Magenta);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let Some(gpu) = &snapshot.host.gpu else {
        frame.render_widget(
            Paragraph::new("nicht verfügbar").style(Style::new().fg(Color::Gray)),
            inner,
        );
        return;
    };

    let gpu_spark_height = gpu_sparkline_height(inner.height);

    let mut y = inner.y;
    let mut remaining = inner.height;

    if remaining > 0 {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                gpu.name.clone(),
                Style::new().fg(Color::Magenta).add_modifier(Modifier::BOLD),
            ))),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("GPU  {}", format_opt_f64(gpu.utilization_percent, 1, "%")),
            gpu.utilization_percent,
            Color::Magenta,
        );
        y += 1;
        remaining -= 1;
    }
    if gpu_spark_height > 0 && remaining >= gpu_spark_height {
        draw_history_sparkline(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: gpu_spark_height,
            },
            &state.telemetry_gpu_history,
            Color::Magenta,
        );
        y += gpu_spark_height;
        remaining -= gpu_spark_height;
    }
    if remaining > 0 {
        let vram_percent = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            (Some(used), Some(total)) if total > 0 => Some(100.0 * used as f64 / total as f64),
            (Some(_), Some(_)) => Some(0.0),
            _ => None,
        };
        let vram = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
            (Some(used), Some(total)) => format_memory(Some(&MemoryTelemetry {
                used_bytes: used,
                total_bytes: total,
            })),
            _ => "–".to_owned(),
        };
        draw_percent_gauge(
            frame,
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
            format!("VRAM {vram}"),
            vram_percent,
            Color::Magenta,
        );
        y += 1;
        remaining -= 1;
    }
    if remaining > 0 {
        let temp_color = match gpu.temperature_c {
            Some(value) if value >= 80.0 => Color::Red,
            Some(value) if value >= 65.0 => Color::Yellow,
            Some(_) => Color::Green,
            None => Color::Gray,
        };
        let temp_text = format_opt_f64(gpu.temperature_c, 1, "°C");
        let power_text = format_power(gpu.power_draw_w, gpu.power_limit_w);
        let clock_text = format_opt_f64(gpu.graphics_clock_mhz, 0, "MHz");
        let full_width = "Temperatur ".len()
            + temp_text.chars().count()
            + " · Leistung ".len()
            + power_text.chars().count()
            + " · Takt ".len()
            + clock_text.chars().count();
        let (temp_label, power_label) = if full_width <= inner.width as usize {
            ("Temperatur", "Leistung")
        } else {
            ("Temp.", "Leist.")
        };
        let line = Line::from(vec![
            Span::styled(format!("{temp_label} "), Style::new().fg(Color::Gray)),
            Span::styled(temp_text, Style::new().fg(temp_color)),
            Span::styled(" · ", Style::new().fg(Color::Gray)),
            Span::styled(format!("{power_label} "), Style::new().fg(Color::Gray)),
            Span::styled(power_text, Style::new().fg(Color::White)),
            Span::styled(" · ", Style::new().fg(Color::Gray)),
            Span::styled("Takt ", Style::new().fg(Color::Gray)),
            Span::styled(clock_text, Style::new().fg(Color::White)),
        ]);
        frame.render_widget(
            Paragraph::new(line),
            Rect {
                x: inner.x,
                y,
                width: inner.width,
                height: 1,
            },
        );
    }
}

fn draw_slots_panel(frame: &mut Frame, area: Rect, snapshot: &TelemetrySnapshot) {
    let title = match &snapshot.model {
        ModelTelemetry::Model {
            slots: Ok(slots), ..
        } => {
            let active = slots.iter().filter(|slot| slot.is_processing).count();
            format!(" Slots · {active}/{} aktiv ", slots.len())
        }
        _ => " Slots ".to_owned(),
    };
    let block = telemetry_panel(title, Color::Green);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    match &snapshot.model {
        ModelTelemetry::NoModel => {
            lines.push(Line::from(Span::styled(
                "Kein Modell geladen.",
                Style::new().fg(Color::Gray),
            )));
        }
        ModelTelemetry::MultipleModels(_) => {
            lines.push(Line::from(Span::styled(
                "Mehrere Modelle aktiv; Slots werden nicht abgefragt.",
                Style::new().fg(Color::Yellow),
            )));
        }
        ModelTelemetry::Model { slots, .. } => match slots {
            Ok(slots) => {
                if slots.is_empty() {
                    lines.push(Line::from(Span::styled(
                        "Keine Slots gemeldet.",
                        Style::new().fg(Color::Gray),
                    )));
                }
                let compact = inner.width < 72;
                let decoded_label = if compact { "Gen." } else { "Generiert" };
                let max_bar_width: usize = if compact { 6 } else { 12 };
                for slot in slots {
                    let status_color = if slot.is_processing {
                        Color::Green
                    } else {
                        Color::Gray
                    };
                    let status_text = if slot.is_processing { "aktiv" } else { "frei" };
                    let dot = if slot.is_processing { "●" } else { "○" };
                    let context = match (slot.n_prompt_tokens, slot.n_ctx) {
                        (Some(used), Some(total)) => format!("{used}/{total}"),
                        _ => format!(
                            "{}/{}",
                            format_opt_u64(slot.n_prompt_tokens),
                            format_opt_u64(slot.n_ctx)
                        ),
                    };
                    let decoded = format_opt_u64(slot.n_decoded);
                    let slot_label = format!("Slot {} ", slot.id);
                    let fixed_width = 2
                        + slot_label.chars().count()
                        + 5
                        + " Kontext ".chars().count()
                        + 2
                        + 1
                        + context.chars().count()
                        + 1
                        + decoded_label.chars().count()
                        + 1
                        + decoded.chars().count();
                    let available_bar_width =
                        (inner.width as usize).saturating_sub(fixed_width) / 2;
                    let bar_width = max_bar_width.min(available_bar_width);
                    let filled = match (slot.n_prompt_tokens, slot.n_ctx) {
                        (Some(used), Some(total)) if total > 0 => {
                            let ratio = used.min(total) as f64 / total as f64;
                            (ratio * bar_width as f64).round() as usize
                        }
                        _ => 0,
                    }
                    .min(bar_width);
                    let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled));
                    lines.push(Line::from(vec![
                        Span::styled(dot, Style::new().fg(status_color)),
                        Span::raw(" "),
                        Span::styled(
                            slot_label,
                            Style::new().fg(Color::White).add_modifier(Modifier::BOLD),
                        ),
                        Span::styled(format!("{status_text:<5}"), Style::new().fg(status_color)),
                        Span::raw(" Kontext "),
                        Span::styled(bar, Style::new().fg(status_color)),
                        Span::raw(format!(" {context} {decoded_label} {decoded}")),
                    ]));
                }
            }
            Err(error) => {
                lines.push(
                    Line::from(format!("Slots: nicht verfügbar: {error}"))
                        .style(Style::new().fg(Color::Red)),
                );
            }
        },
    }

    frame.render_widget(Paragraph::new(lines), inner);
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

fn model_state_style(state: &ModelState, failed: bool) -> Style {
    match state {
        ModelState::Loaded => Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
        ModelState::Loading | ModelState::Sleeping => Style::new().fg(Color::Yellow),
        ModelState::Unknown(_) => Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        _ if failed => Style::new().fg(Color::Red),
        _ => Style::new().fg(Color::Gray),
    }
}

fn model_hint(model: &ModelEntry) -> String {
    if model.failed {
        match model.exit_code {
            Some(code) => format!("fehlgeschlagen (exit_code {code})"),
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
        "–".to_owned()
    }
}

fn focused_table_style(focused: bool) -> Style {
    if focused {
        Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
    } else {
        Style::new()
    }
}

fn table_visible_rows(area: Rect) -> usize {
    usize::from(area.height.saturating_sub(3))
}

fn scrollbar_area_for_list(area: Rect, total: usize) -> Option<Rect> {
    let viewport = table_visible_rows(area);
    if viewport == 0 || total <= viewport || area.width < 3 {
        return None;
    }
    Some(Rect::new(
        area.x + area.width - 2,
        area.y + 2,
        1,
        area.height.saturating_sub(3),
    ))
}

fn scrollbar_thumb_bounds(
    track_len: usize,
    viewport: usize,
    total: usize,
    offset: usize,
) -> (usize, usize) {
    if track_len == 0 {
        return (0, 0);
    }
    let max_position = total.saturating_sub(1);
    let start_position = offset.min(max_position);
    let max_viewport_position = max_position.saturating_add(viewport);
    if max_viewport_position == 0 {
        return (0, track_len);
    }
    let thumb_len = ((viewport.saturating_mul(track_len) + max_viewport_position / 2)
        / max_viewport_position)
        .clamp(1, track_len);
    let thumb_start = ((start_position.saturating_mul(track_len) + max_viewport_position / 2)
        / max_viewport_position)
        .min(track_len - thumb_len);
    (thumb_start, thumb_len)
}

fn scrollbar_offset_for_thumb_start(
    track_len: usize,
    thumb_len: usize,
    max_offset: usize,
    thumb_start: usize,
) -> usize {
    let max_thumb_start = track_len.saturating_sub(thumb_len);
    if max_thumb_start == 0 {
        return 0;
    }
    let thumb_start = thumb_start.min(max_thumb_start);
    (thumb_start
        .saturating_mul(max_offset)
        .saturating_add(max_thumb_start / 2)
        / max_thumb_start)
        .min(max_offset)
}

fn draw_table_scrollbar(frame: &mut Frame, area: Rect, total: usize, offset: usize) {
    let Some(scrollbar_area) = scrollbar_area_for_list(area, total) else {
        return;
    };
    let viewport = table_visible_rows(area);
    let mut scrollbar_state = ScrollbarState::new(total)
        .position(offset)
        .viewport_content_length(viewport);
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .thumb_symbol("█")
        .track_symbol(Some("│"))
        .thumb_style(Style::new().fg(Color::White).add_modifier(Modifier::BOLD))
        .track_style(Style::new().fg(Color::Gray));
    frame.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
}

fn draw_models(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let models = state
        .snapshot
        .as_ref()
        .map(|snapshot| snapshot.models.clone())
        .unwrap_or_default();
    let focused = state.focus == Focus::Models;
    let border = if focused {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new().fg(Color::Gray)
    };
    let block = Block::bordered()
        .title(format!(" Modelle ({}) · ● geladen ", models.len()))
        .border_style(border);

    if models.is_empty() {
        let message = match &state.status_error {
            Some(_) => "Kein Bestand verfügbar; Status unbekannt.",
            None if state.snapshot.is_none() => "Bestand wird geladen ...",
            None => "Keine Modelle im Bestand.",
        };
        frame.render_widget(
            Paragraph::new(message)
                .style(Style::new().fg(Color::Gray))
                .wrap(Wrap { trim: true })
                .block(block),
            area,
        );
        return;
    }

    let rows: Vec<Row> = models
        .iter()
        .map(|model| {
            let state_style = model_state_style(&model.state, model.failed);
            let marker = if model.state.is_loaded() {
                Cell::from("●").style(Style::new().fg(Color::Green).add_modifier(Modifier::BOLD))
            } else {
                Cell::from(" ")
            };
            Row::new(vec![
                marker,
                Cell::from(sanitize_cell(&model.id)),
                Cell::from(model.state.as_str().to_owned()).style(state_style),
            ])
        })
        .collect();

    let header = Row::new(vec![
        Cell::from(" "),
        Cell::from("ID"),
        Cell::from("Zustand"),
    ])
    .style(Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD));

    let overflow = models.len() > table_visible_rows(area);
    let block = if overflow {
        block.padding(Padding::right(1))
    } else {
        block
    };
    let table = Table::new(
        rows,
        [
            Constraint::Length(1),
            Constraint::Fill(3),
            Constraint::Length(10),
        ],
    )
    .header(header)
    .block(block)
    .column_spacing(1)
    .highlight_symbol("> ")
    .highlight_spacing(HighlightSpacing::Always)
    .row_highlight_style(focused_table_style(focused));

    frame.render_stateful_widget(table, area, &mut state.table_state);
    draw_table_scrollbar(frame, area, models.len(), state.table_state.offset());
}

fn draw_actions(frame: &mut Frame, area: Rect, state: &TuiState) {
    let focused = matches!(state.focus, Focus::LoadButton | Focus::UnloadButton);
    let border = if focused {
        Style::new().fg(Color::Cyan)
    } else {
        Style::new().fg(Color::Gray)
    };
    let block = Block::bordered().title(" Aktionen ").border_style(border);
    let load_focused = state.focus == Focus::LoadButton;
    let unload_focused = state.focus == Focus::UnloadButton;
    let button_style = |focused: bool| {
        if focused {
            Style::new()
                .fg(Color::Yellow)
                .add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::new()
        }
    };
    let marker_style = Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD);
    let load_line = Line::from(vec![
        Span::styled(if load_focused { "> " } else { "  " }, marker_style),
        Span::styled("[ Laden/Wechseln ]", button_style(load_focused)),
    ]);
    let unload_line = Line::from(vec![
        Span::styled(if unload_focused { "> " } else { "  " }, marker_style),
        Span::styled("[ Entladen ]", button_style(unload_focused)),
    ]);
    frame.render_widget(
        Paragraph::new(vec![load_line, unload_line]).block(block),
        area,
    );
}

fn draw_selected_model_info(frame: &mut Frame, area: Rect, state: &TuiState) {
    let model = state.selected_model().cloned();
    let title = match &model {
        Some(model) => format!(" Info · {} ", sanitize_cell(&model.id)),
        None => " Info ".to_owned(),
    };
    let block = Block::bordered()
        .title(title)
        .border_style(Style::new().fg(Color::Gray));
    let Some(model) = model else {
        frame.render_widget(
            Paragraph::new("Kein Modell ausgewählt.")
                .style(Style::new().fg(Color::Gray))
                .block(block),
            area,
        );
        return;
    };
    let state_style = model_state_style(&model.state, model.failed);
    let aliases = if model.aliases.is_empty() {
        "–".to_owned()
    } else {
        sanitize_cell(&model.aliases.join(", "))
    };
    let lines = vec![
        Line::from(vec![
            Span::raw("Zustand: "),
            Span::styled(model.state.as_str().to_owned(), state_style),
        ]),
        Line::from(format!("Aliase: {aliases}")),
        Line::from(format!("Hinweis: {}", model_hint(&model))),
    ];
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(block),
        area,
    );
}

fn build_param_table<'a>(block: Block<'a>, rows: Vec<Row<'a>>, focused: bool) -> Table<'a> {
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

fn draw_llama_params(frame: &mut Frame, area: Rect, state: &mut TuiState) {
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

fn draw_opencode_params(frame: &mut Frame, area: Rect, state: &mut TuiState) {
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

fn draw_config_edit_popup(frame: &mut Frame, area: Rect, dialog: &ConfigEditDialog) {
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

fn draw_config_confirm_popup(frame: &mut Frame, area: Rect, dialog: &ConfigEditDialog) {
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

fn draw_confirm_popup(frame: &mut Frame, area: Rect, dialog: &ConfirmDialog) {
    let popup = confirm_popup_area(area);
    let content = vec![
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
    ];
    draw_dialog_popup(
        frame,
        popup,
        "Bestätigung",
        content,
        dialog.action.confirm_button_label(),
        CONFIRM_CANCEL_LABEL,
    );
}

fn draw_operation_popup(frame: &mut Frame, area: Rect, active: &ActiveOperation) {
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
                format!("{} läuft: {}", active.kind.noun(), active.target),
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
        .title(match active.kind {
            OperationKind::Switch => " Modellwechsel ",
            OperationKind::Unload => " Entladen ",
        })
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
    use crate::app::FailureKind;
    use crate::telemetry::{
        HostTelemetry, MemoryTelemetry, ModelTelemetry, RouterMetrics, SlotTelemetry,
        TelemetryBackend,
    };
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::fs;
    use std::sync::mpsc;
    use tempfile::TempDir;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn click(column: u16, row: u16) -> MouseEvent {
        mouse(MouseEventKind::Down(MouseButton::Left), column, row)
    }

    fn click_in(state: &mut TuiState, rect: Rect) -> UiAction {
        assert!(
            rect.width > 0 && rect.height > 0,
            "Klickfläche muss sichtbar sein"
        );
        let column = rect.x + rect.width / 2;
        let row = rect.y + rect.height / 2;
        state.handle_mouse(click(column, row))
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

    fn telemetry_sample() -> TelemetrySnapshot {
        TelemetrySnapshot {
            observed_at_unix: 100,
            model: ModelTelemetry::Model {
                id: "alpha".to_owned(),
                state: ModelState::Loaded,
                runtime_seconds: Some(65),
                metrics: Ok(Box::new(RouterMetrics {
                    prompt_tokens_per_second: Some(123.5),
                    predicted_tokens_per_second: Some(45.25),
                    prompt_tokens_total: Some(1000),
                    predicted_tokens_total: Some(500),
                    prompt_seconds_total: Some(8.0),
                    predicted_seconds_total: Some(10.0),
                    requests_processing: Some(1),
                    requests_deferred: Some(0),
                    ..RouterMetrics::default()
                })),
                slots: Ok(vec![SlotTelemetry {
                    id: 0,
                    n_ctx: Some(32768),
                    is_processing: true,
                    n_prompt_tokens: Some(1200),
                    n_prompt_tokens_processed: Some(1000),
                    n_prompt_tokens_cache: Some(200),
                    n_decoded: Some(55),
                }]),
            },
            host: HostTelemetry {
                cpu_name: Some("Test-CPU".to_owned()),
                cpu_percent: Some(12.5),
                cpu_threads: (0..44)
                    .map(|index| Some((index as f64 * 7.0) % 100.0))
                    .collect(),
                memory: Some(MemoryTelemetry {
                    used_bytes: 8 * 1024 * 1024 * 1024,
                    total_bytes: 16 * 1024 * 1024 * 1024,
                }),
                gpu: Some(crate::telemetry::GpuTelemetry {
                    name: "Test-GPU".to_owned(),
                    utilization_percent: Some(25.0),
                    memory_used_bytes: Some(4 * 1024 * 1024 * 1024),
                    memory_total_bytes: Some(8 * 1024 * 1024 * 1024),
                    temperature_c: Some(45.0),
                    power_draw_w: Some(50.0),
                    power_limit_w: Some(250.0),
                    graphics_clock_mhz: Some(1500.0),
                }),
                ..HostTelemetry::default()
            },
        }
    }

    struct FakeHostProbe {
        value: HostTelemetry,
    }

    impl HostProbe for FakeHostProbe {
        fn sample(&mut self) -> HostTelemetry {
            self.value.clone()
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

    fn finish_switch(
        state: &mut TuiState,
        target: &str,
        result: Result<SwitchOutcome, SwitchFailure>,
    ) {
        state.handle_worker_event(WorkerEvent::OperationFinished {
            kind: OperationKind::Switch,
            target: target.to_owned(),
            result: OperationResult::Switch(result),
        });
    }

    fn finish_unload(
        state: &mut TuiState,
        target: &str,
        result: Result<UnloadOutcome, SwitchFailure>,
    ) {
        state.handle_worker_event(WorkerEvent::OperationFinished {
            kind: OperationKind::Unload,
            target: target.to_owned(),
            result: OperationResult::Unload(result),
        });
    }

    fn render_buffer(state: &mut TuiState, width: u16, height: u16) -> ratatui::buffer::Buffer {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).expect("TestBackend-Terminal");
        terminal
            .draw(|frame| draw(frame, state, "http://127.0.0.1:8080"))
            .expect("Zeichnen sollte klappen")
            .buffer
            .clone()
    }

    fn render(state: &mut TuiState, width: u16, height: u16) -> String {
        let buffer = render_buffer(state, width, height);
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

    fn write_models_ini(directory: &TempDir) -> PathBuf {
        let path = directory.path().join("models.ini");
        fs::write(
            &path,
            "[*]\nctx-size = 65536\napi-key = synthetisches-ini-geheimnis\n\n[alpha]\ntemp = 0.7\ntop-p = 0.95\n",
        )
        .expect("models.ini schreiben");
        path
    }

    fn write_opencode_jsonc(directory: &TempDir) -> PathBuf {
        let path = directory.path().join("opencode.jsonc");
        fs::write(
            &path,
            r#"{
  // bleibt erhalten
  "providers": {
    "DeepThought": {
      "models": {
        "alpha": {
          "name": "Alpha (lokal)",
          "limit": { "context": 32768, "output": 4096 },
          "apiKey": "synthetisches-json-geheimnis"
        },
        "beta": {
          "name": "Beta (lokal)"
        }
      }
    }
  }
}
"#,
        )
        .expect("opencode.jsonc schreiben");
        path
    }

    #[test]
    fn initial_status_is_loaded_and_rendered() {
        let mut state = TuiState::new();
        let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
        let text = render(&mut state, 100, 24);
        assert!(text.contains("DeepThought"));
        assert!(text.contains("Status wird geladen"));
        assert!(text.contains("Bestand wird geladen"));
        assert!(text.contains("Laden/Wechseln"));
        assert!(text.contains("Entladen"));

        state.handle_worker_event(WorkerEvent::Refresh {
            seq,
            result: Ok(snapshot_ab()),
        });
        let text = render(&mut state, 120, 24);
        assert!(text.contains("Geladen: alpha"));
        assert!(text.contains("alpha"));
        assert!(text.contains("alpha-alias"));
        assert!(text.contains("beta"));
        assert!(text.contains("loaded"));
        assert!(text.contains("unloaded"));
        assert!(text.contains("Info · alpha"));
        assert!(text.contains("llama · models.ini"));
        assert!(text.contains("OpenCode · opencode.jsonc"));
        assert!(!text.contains("Status unbekannt"));
    }

    #[test]
    fn loaded_model_is_marked_and_preselected() {
        let order = Snapshot::new(vec![
            entry("beta", ModelState::Unloaded),
            entry("alpha", ModelState::Loaded),
        ]);
        let mut state = state_with(order);
        assert_eq!(state.selected_model().unwrap().id, "alpha");
        let text = render(&mut state, 120, 24);
        assert!(text.contains("●"));
        assert!(text.contains("Info · alpha"));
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
        assert_eq!(dialog.action, OperationKind::Switch);
        assert_eq!(dialog.target, "beta");
        assert_eq!(dialog.active_ids, vec!["alpha"]);

        assert_eq!(
            state.handle_key(key(KeyCode::Char('y'))),
            UiAction::StartOperation(OperationKind::Switch, "beta".to_owned())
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
    fn tab_and_backtab_cycle_focus_through_all_panes() {
        let mut state = state_with(snapshot_ab());
        assert_eq!(state.focus, Focus::Models);
        assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
        assert_eq!(state.focus, Focus::LoadButton);
        assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
        assert_eq!(state.focus, Focus::UnloadButton);
        assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
        assert_eq!(state.focus, Focus::LlamaParams);
        assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
        assert_eq!(state.focus, Focus::OpencodeParams);
        assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
        assert_eq!(state.focus, Focus::Models);
        assert_eq!(state.handle_key(key(KeyCode::BackTab)), UiAction::None);
        assert_eq!(state.focus, Focus::OpencodeParams);
        assert_eq!(state.handle_key(key(KeyCode::BackTab)), UiAction::None);
        assert_eq!(state.focus, Focus::LlamaParams);
    }

    #[test]
    fn load_and_unload_buttons_open_confirmation_and_start_operations() {
        let mut state = state_with(snapshot_ab());
        state.handle_key(key(KeyCode::Tab));
        assert_eq!(state.focus, Focus::LoadButton);
        assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
        assert_eq!(state.focus, Focus::UnloadButton);
        assert_eq!(state.handle_key(key(KeyCode::Up)), UiAction::None);
        assert_eq!(state.focus, Focus::LoadButton);

        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let dialog = state.confirm.as_ref().expect("Wechselbestätigung");
        assert_eq!(dialog.action, OperationKind::Switch);
        assert_eq!(dialog.target, "alpha");
        assert_eq!(
            state.handle_key(key(KeyCode::Esc)),
            UiAction::None,
            "Abbrechen ohne Aktion"
        );

        assert_eq!(state.focus, Focus::LoadButton);
        state.handle_key(key(KeyCode::Tab));
        assert_eq!(state.focus, Focus::UnloadButton);
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let dialog = state.confirm.as_ref().expect("Entladebestätigung");
        assert_eq!(dialog.action, OperationKind::Unload);
        assert_eq!(dialog.target, "alpha");
        assert!(dialog.action_text().contains("entladen"));
        assert_eq!(
            state.handle_key(key(KeyCode::Char('y'))),
            UiAction::StartOperation(OperationKind::Unload, "alpha".to_owned())
        );
    }

    #[test]
    fn unload_shortcut_opens_confirmation_with_action_hint() {
        let mut state = state_with(snapshot_ab());
        assert_eq!(state.handle_key(key(KeyCode::Char('u'))), UiAction::None);
        let dialog = state.confirm.as_ref().expect("Entladebestätigung");
        assert_eq!(dialog.action, OperationKind::Unload);
        assert_eq!(dialog.target, "alpha");
        assert!(
            dialog
                .action_text()
                .contains("Das geladene Modell wird entladen")
        );
        let text = render(&mut state, 110, 24);
        assert!(text.contains("y/Enter: Entladen starten"));
        assert!(text.contains("n/Esc: Abbrechen"));
        state.handle_key(key(KeyCode::Esc));

        state.handle_key(key(KeyCode::Down));
        assert_eq!(state.handle_key(key(KeyCode::Char('u'))), UiAction::None);
        let dialog = state.confirm.as_ref().expect("Entladebestätigung");
        assert_eq!(dialog.target, "beta");
        assert!(
            dialog
                .action_text()
                .contains("nicht geladen (Zustand 'unloaded'); es wird nichts geändert."),
            "Text: {}",
            dialog.action_text()
        );
    }

    #[test]
    fn unload_confirmation_warns_about_other_active_models() {
        let snapshot = Snapshot::new(vec![
            entry("alpha", ModelState::Loaded),
            entry("beta", ModelState::Sleeping),
        ]);
        let mut state = state_with(snapshot);
        assert_eq!(state.handle_key(key(KeyCode::Char('u'))), UiAction::None);
        let dialog = state.confirm.as_ref().expect("Entladebestätigung");
        assert!(
            dialog
                .action_text()
                .contains("Weitere Modelle sind aktiv (beta)"),
            "Text: {}",
            dialog.action_text()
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
        state.begin_operation(OperationKind::Switch, "beta".to_owned());
        assert!(!state.refreshing);
        assert!(state.active_operation.is_some());

        state.handle_worker_event(WorkerEvent::Refresh {
            seq: stale_seq,
            result: Ok(Snapshot::new(vec![entry("nur-alt", ModelState::Unloaded)])),
        });
        assert_eq!(state.snapshot.as_ref().unwrap().models[0].id, "alpha");
        assert!(state.active_operation.is_some());
    }

    #[test]
    fn switch_phase_events_update_progress_and_block_quit_keys() {
        let mut state = state_with(snapshot_ab());
        state.begin_operation(OperationKind::Switch, "beta".to_owned());
        state.handle_worker_event(WorkerEvent::OperationPhase {
            kind: OperationKind::Switch,
            target: "beta".to_owned(),
            phase: Phase::UnloadConfirm,
        });
        assert_eq!(
            state.active_operation.as_ref().unwrap().phase,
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
    fn unload_phase_events_update_progress_and_block_quit_keys() {
        let mut state = state_with(snapshot_ab());
        state.begin_operation(OperationKind::Unload, "alpha".to_owned());
        state.handle_worker_event(WorkerEvent::OperationPhase {
            kind: OperationKind::Unload,
            target: "alpha".to_owned(),
            phase: Phase::UnloadRequest,
        });
        assert_eq!(
            state.active_operation.as_ref().unwrap().phase,
            Phase::UnloadRequest
        );
        assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::None);
        assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
        let text = render(&mut state, 100, 24);
        assert!(text.contains("Entladen läuft: alpha"));
        assert!(text.contains("Phase: Entladen anfordern"));
        assert!(text.contains("Terminal nicht schließen"));
    }

    #[test]
    fn successful_switch_updates_inventory_selects_target_and_reports_result() {
        let mut state = state_with(snapshot_ab());
        state.begin_operation(OperationKind::Switch, "beta".to_owned());
        let final_snapshot = Snapshot::new(vec![
            entry("alpha", ModelState::Unloaded),
            entry("beta", ModelState::Loaded),
        ]);
        finish_switch(
            &mut state,
            "beta",
            Ok(SwitchOutcome::Switched {
                previous: Some("alpha".to_owned()),
                target: "beta".to_owned(),
                snapshot: final_snapshot,
            }),
        );
        assert!(state.active_operation.is_none());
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
        state.begin_operation(OperationKind::Switch, "alpha".to_owned());
        finish_switch(
            &mut state,
            "alpha",
            Ok(SwitchOutcome::AlreadyLoaded {
                target: "alpha".to_owned(),
                snapshot: snapshot_ab(),
            }),
        );
        let notice = &state.notice.as_ref().unwrap().text;
        assert!(notice.contains("alpha ist bereits geladen; nichts geändert."));
    }

    #[test]
    fn successful_unload_updates_inventory_selects_target_and_reports_result() {
        let mut state = state_with(snapshot_ab());
        state.begin_operation(OperationKind::Unload, "alpha".to_owned());
        state.handle_worker_event(WorkerEvent::OperationPhase {
            kind: OperationKind::Unload,
            target: "alpha".to_owned(),
            phase: Phase::UnloadConfirm,
        });
        let final_snapshot = Snapshot::new(vec![
            entry("alpha", ModelState::Unloaded),
            entry("beta", ModelState::Unloaded),
        ]);
        finish_unload(
            &mut state,
            "alpha",
            Ok(UnloadOutcome::Unloaded {
                target: "alpha".to_owned(),
                snapshot: final_snapshot,
            }),
        );
        assert!(state.active_operation.is_none());
        assert_eq!(state.selected_model().unwrap().id, "alpha");
        assert!(state.status_error.is_none());
        let notice = state.notice.as_ref().unwrap();
        assert_eq!(notice.kind, NoticeKind::Success);
        assert!(
            notice
                .text
                .contains("Entladen bestätigt: alpha ist entladen.")
        );
        let text = render(&mut state, 120, 24);
        assert!(text.contains("Kein Modell geladen"));
        assert!(text.contains("Entladen bestätigt"));
        assert!(text.contains("unloaded"));
    }

    #[test]
    fn unload_not_loaded_result_is_reported_without_change_claim() {
        let mut state = state_with(snapshot_ab());
        state.begin_operation(OperationKind::Unload, "beta".to_owned());
        finish_unload(
            &mut state,
            "beta",
            Ok(UnloadOutcome::NotLoaded {
                target: "beta".to_owned(),
                snapshot: snapshot_ab(),
            }),
        );
        let notice = &state.notice.as_ref().unwrap().text;
        assert!(notice.contains("beta ist nicht geladen; nichts geändert."));
    }

    #[test]
    fn unload_failure_reports_phase_and_last_confirmed_state() {
        let mut state = state_with(snapshot_ab());
        state.begin_operation(OperationKind::Unload, "alpha".to_owned());
        state.handle_worker_event(WorkerEvent::OperationPhase {
            kind: OperationKind::Unload,
            target: "alpha".to_owned(),
            phase: Phase::UnloadConfirm,
        });
        finish_unload(
            &mut state,
            "alpha",
            Err(SwitchFailure {
                phase: Phase::UnloadConfirm,
                kind: FailureKind::Unconfirmed,
                detail: "Zustand 'kein Modell aktiv' wurde nicht bestätigt".to_owned(),
                last_confirmed: Some(snapshot_ab()),
            }),
        );
        assert!(state.active_operation.is_none());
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
    }

    #[test]
    fn unconfirmed_switch_failure_reports_phase_and_last_confirmed_state() {
        let mut state = state_with(snapshot_ab());
        state.begin_operation(OperationKind::Switch, "beta".to_owned());
        state.handle_worker_event(WorkerEvent::OperationPhase {
            kind: OperationKind::Switch,
            target: "beta".to_owned(),
            phase: Phase::UnloadConfirm,
        });
        finish_switch(
            &mut state,
            "beta",
            Err(SwitchFailure {
                phase: Phase::UnloadConfirm,
                kind: FailureKind::Unconfirmed,
                detail: "Zustand 'kein Modell aktiv' wurde nicht bestätigt".to_owned(),
                last_confirmed: Some(snapshot_ab()),
            }),
        );
        assert!(state.active_operation.is_none());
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
        state.begin_operation(OperationKind::Switch, "beta".to_owned());
        finish_switch(
            &mut state,
            "beta",
            Err(SwitchFailure {
                phase: Phase::Preflight,
                kind: FailureKind::StatusUnavailable,
                detail: "Statusabfrage fehlgeschlagen: Verbindungsfehler".to_owned(),
                last_confirmed: None,
            }),
        );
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
        assert!(text.contains("60x22"));
        assert!(text.contains("aktuell 40x8"));
    }

    #[test]
    fn auto_refresh_allowed_only_when_idle_without_dialog_or_switch() {
        let mut state = state_with(snapshot_ab());
        assert!(state.auto_refresh_allowed());
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(!state.auto_refresh_allowed());
        state.confirm = None;
        state.begin_operation(OperationKind::Switch, "beta".to_owned());
        assert!(!state.auto_refresh_allowed());
        state.active_operation = None;
        state.begin_operation(OperationKind::Unload, "alpha".to_owned());
        assert!(!state.auto_refresh_allowed());
        state.active_operation = None;
        state.open_telemetry();
        assert!(!state.auto_refresh_allowed());
        state.close_telemetry();
        let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
        assert!(!state.auto_refresh_allowed());
        state.handle_worker_event(WorkerEvent::Refresh {
            seq,
            result: Ok(snapshot_ab()),
        });
        assert!(state.auto_refresh_allowed());
    }

    #[test]
    fn merged_view_shows_selected_model_params_masked_and_refuses_sensitive_edit() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = write_models_ini(&directory);
        let opencode_path = write_opencode_jsonc(&directory);
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path), Some(opencode_path));

        let text = render(&mut state, 140, 30);
        assert!(text.contains("Info · alpha"));
        assert!(text.contains("[*] ctx-size"));
        assert!(text.contains("65536"));
        assert!(text.contains("temp"));
        assert!(text.contains("0.7"));
        assert!(text.contains("name"));
        assert!(text.contains("Alpha (lokal)"));
        assert!(text.contains("limit/context"));
        assert!(text.contains("32768"));
        assert!(text.contains("limit/output"));
        assert!(text.contains("4096"));
        assert!(text.contains("<redacted>"));
        assert!(!text.contains("synthetisches-ini-geheimnis"));
        assert!(!text.contains("synthetisches-json-geheimnis"));
        assert!(!text.contains("/providers/DeepThought/models/alpha/name"));
        assert!(!text.contains("Beta (lokal)"));

        // Fokus auf llama-Parameter: Einträge sind ctx-size, api-key, temp, top-p.
        for _ in 0..3 {
            state.handle_key(key(KeyCode::Tab));
        }
        assert_eq!(state.focus, Focus::LlamaParams);
        assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
        assert_eq!(state.llama_selected, 1);
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        assert!(
            state.edit.is_none(),
            "sensible Werte sind nicht bearbeitbar"
        );
        assert!(
            state
                .notice
                .as_ref()
                .is_some_and(|notice| notice.text.contains("nicht bearbeitet"))
        );

        // Fokus auf OpenCode-Parameter: apiKey (Index 3) ist ebenfalls geschützt.
        state.handle_key(key(KeyCode::Tab));
        assert_eq!(state.focus, Focus::OpencodeParams);
        for _ in 0..3 {
            state.handle_key(key(KeyCode::Down));
        }
        assert_eq!(state.opencode_selected, 3);
        state.handle_key(key(KeyCode::Char('e')));
        assert!(state.edit.is_none());
    }

    #[test]
    fn models_without_params_show_hint() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(&models_path, "[beta]\nx = 1\n").expect("models.ini schreiben");
        let opencode_path = directory.path().join("opencode.jsonc");
        fs::write(
            &opencode_path,
            r#"{"providers":{"DeepThought":{"models":{"beta":{"name":"Beta"}}}}}"#,
        )
        .expect("opencode.jsonc schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path), Some(opencode_path));

        let text = render(&mut state, 120, 24);
        assert!(
            text.matches("Keine Parameter für dieses Modell.").count() >= 2,
            "Text: {text}"
        );
        assert!(!text.contains("Beta"));

        state.handle_key(key(KeyCode::Down));
        let text = render(&mut state, 120, 24);
        assert!(text.contains("x"));
        assert!(text.contains("Beta"));
    }

    #[test]
    fn config_edit_requires_confirmation_and_writes_only_after_it() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path.clone()), None);
        state.focus = Focus::LlamaParams;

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
            "[alpha]\nc = 4096\n",
            "vor der Bestätigung darf nichts geschrieben werden"
        );

        let action = state.handle_key(key(KeyCode::Char('y')));
        let UiAction::SaveConfig(edit) = action else {
            panic!("Speichern erwartet, erhalten: {action:?}");
        };
        state.save_config_edit(edit);
        assert_eq!(
            fs::read_to_string(&models_path).unwrap(),
            "[alpha]\nc = 8192\n"
        );
        assert!(state.edit.is_none());
        assert!(
            state
                .notice
                .as_ref()
                .is_some_and(|notice| notice.kind == NoticeKind::Success)
        );
    }

    #[test]
    fn config_edit_works_for_opencode_param_pointer() {
        let directory = TempDir::new().expect("Tempdir");
        let opencode_path = write_opencode_jsonc(&directory);
        let mut state = state_with(snapshot_ab());
        state.configure_files(None, Some(opencode_path.clone()));
        state.focus = Focus::OpencodeParams;
        assert_eq!(state.opencode_selected, 0);

        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let edit = state.edit.as_ref().expect("Eingabedialog");
        assert_eq!(
            edit.entry.label(),
            "/providers/DeepThought/models/alpha/name"
        );
        for _ in 0.."Alpha (lokal)".len() {
            state.handle_key(key(KeyCode::Backspace));
        }
        for character in "Alpha neu".chars() {
            state.handle_key(key(KeyCode::Char(character)));
        }
        assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
        let UiAction::SaveConfig(edit) = state.handle_key(key(KeyCode::Char('y'))) else {
            panic!("Speichern erwartet");
        };
        state.save_config_edit(edit);
        let updated = fs::read_to_string(&opencode_path).unwrap();
        assert!(updated.contains("// bleibt erhalten"));
        assert!(updated.contains("\"name\": \"Alpha neu\""));
        assert!(updated.contains("\"apiKey\": \"synthetisches-json-geheimnis\""));
    }

    #[test]
    fn config_edit_refuses_when_file_changed_externally() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path.clone()), None);
        state.focus = Focus::LlamaParams;
        state.handle_key(key(KeyCode::Enter));
        state.handle_key(key(KeyCode::Char('9')));
        state.handle_key(key(KeyCode::Enter));
        let UiAction::SaveConfig(edit) = state.handle_key(key(KeyCode::Char('y'))) else {
            panic!("Speichern erwartet");
        };

        fs::write(&models_path, "[alpha]\nc = 1\n").expect("Externe Änderung");
        state.save_config_edit(edit);
        assert_eq!(
            fs::read_to_string(&models_path).unwrap(),
            "[alpha]\nc = 1\n"
        );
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

    impl TelemetryBackend for ScriptedBackend {
        fn fetch_router_metrics(&self, _model_id: &str) -> Result<RouterMetrics, BackendError> {
            Ok(RouterMetrics::default())
        }

        fn fetch_slots(&self, _model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn telemetry_dashboard_renders_at_minimum_size() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });

        let text = render(&mut state, 60, 34);
        assert!(text.contains("Modell / Router"));
        assert!(text.contains("alpha [loaded]"));
        assert!(text.contains("Test-CPU"));
        assert!(!text.contains("Host"));
        assert!(text.contains("CPU"));
        assert!(text.contains("CPU-Threads · 44"));
        assert!(text.contains("T00"));
        assert!(text.contains("T43"));
        let thread_line = text
            .lines()
            .find(|line| line.contains("T43"))
            .expect("Thread-Zeile");
        assert!(thread_line.contains('%'), "Thread-Zeile zeigt Prozentwert");
        assert!(text.contains("GPU"));
        assert!(text.contains("Slots"));
        assert!(text.contains("1-s-Aktualisierung"));
        assert!(text.contains("Esc/t"));
        assert!(text.contains("q"));
    }

    #[test]
    fn telemetry_wide_layout_uses_equal_columns_and_requested_order() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });

        let text = render(&mut state, 120, 40);
        let lines: Vec<&str> = text.lines().collect();
        let position = |needle: &str| {
            let row = lines
                .iter()
                .position(|line| line.contains(needle))
                .unwrap_or_else(|| panic!("{needle} fehlt"));
            let byte = lines[row].find(needle).expect("Spalte");
            (lines[row][..byte].chars().count(), row)
        };
        let router = position("Modell / Router");
        let gpu = position("GPU");
        let slots = position("Slots");
        let cpu = position("CPU ");
        let cpu_name = position("Test-CPU");
        let threads = position("CPU-Threads");

        assert!(router.0 < 10);
        assert_eq!(
            cpu.0 - router.0,
            60,
            "rechte Spalte beginnt bei der halben Breite"
        );
        assert_eq!(router.1, cpu.1, "obere Panels beginnen in derselben Zeile");
        assert_eq!(cpu_name.1, cpu.1 + 1, "CPU-Name ist die erste Zeile");
        assert!(cpu_name.0 >= 60, "CPU-Name steht im rechten Panel");
        assert!(gpu.1 > router.1, "GPU steht unter Modell/Router");
        assert!(
            slots.0 < 10 && slots.1 > gpu.1,
            "Slots stehen links unter GPU"
        );
        assert!(threads.1 > cpu.1, "CPU-Threads stehen unter CPU");
        assert!(text.contains("Prompt tok/s"), "Prompt-Sparkline benannt");
        assert!(
            text.contains("Generierung tok/s"),
            "Generierungs-Sparkline benannt"
        );
    }

    #[test]
    fn gpu_metrics_fit_one_line_with_full_labels_when_space_allows() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });

        let wide = render(&mut state, 140, 40);
        let wide_line = wide
            .lines()
            .find(|line| line.contains("Temperatur"))
            .expect("ausgeschriebene Temperatur");
        assert!(wide_line.contains("Temperatur"));
        assert!(wide_line.contains("Leistung"));
        assert!(wide_line.contains("Takt"));
        assert!(wide_line.contains("45.0 °C"));
        assert!(wide_line.contains("50.0 / 250.0 W"));
        assert!(wide_line.contains("1500 MHz"));

        let narrow = render(&mut state, 100, 40);
        assert!(!narrow.contains("Temperatur"));
        let narrow_line = narrow
            .lines()
            .find(|line| line.contains("Temp."))
            .expect("abgekürzte Temperatur");
        assert!(narrow_line.contains("Leist."));
        assert!(narrow_line.contains("Takt"));
        assert!(narrow_line.contains("45.0 °C"));
    }

    #[test]
    fn slot_line_fits_half_width_column_without_separator_dot() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });

        let text = render(&mut state, 100, 40);
        let line = text
            .lines()
            .find(|line| line.contains("Slot 0"))
            .expect("Slot-Zeile");
        let left: String = line.chars().take(50).collect();
        assert!(left.contains("Slot 0"));
        assert!(left.contains("1200/32768"));
        assert!(left.contains("Gen. 55"));
        assert!(!left.contains('·'), "kein Trennpunkt vor Gen.: {left:?}");
    }

    #[test]
    fn telemetry_host_panel_grows_with_terminal_height() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });
        let threads_row = |state: &mut TuiState, height: u16| {
            render(state, 120, height)
                .lines()
                .position(|line| line.contains("CPU-Threads"))
                .expect("CPU-Threads sichtbar")
        };
        let small = threads_row(&mut state, 40);
        let large = threads_row(&mut state, 56);
        assert!(
            large > small + 4,
            "CPU-Panel wächst mit der Terminalhöhe: {small} -> {large}"
        );
    }

    #[test]
    fn telemetry_minimum_size_uses_compact_panels_without_sparklines() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });

        let text = render(&mut state, 60, 34);
        assert!(text.contains("CPU-Threads · 44"));
        assert!(text.contains("T43"));
        assert!(!text.contains("Prompt tok/s"));
        assert!(!text.contains("Generierung tok/s"));
    }

    #[test]
    fn telemetry_narrow_layout_shows_sparklines_when_height_allows() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });

        let text = render(&mut state, 60, 48);
        assert!(text.contains("CPU-Threads · 44"));
        assert!(text.contains("T43"));
        assert!(text.contains("Prompt tok/s"));
        assert!(text.contains("Generierung tok/s"));
    }

    #[test]
    fn gpu_sparkline_fills_available_height() {
        assert_eq!(gpu_sparkline_height(24), 20);
        assert_eq!(gpu_sparkline_height(20), 16);
        assert_eq!(gpu_sparkline_height(12), 8);
        assert_eq!(gpu_sparkline_height(6), 2);
        assert_eq!(gpu_sparkline_height(5), 1);
        assert_eq!(gpu_sparkline_height(4), 0);
    }

    #[test]
    fn cpu_sparkline_fills_available_height() {
        assert_eq!(host_sparkline_height(24, false), 19);
        assert_eq!(host_sparkline_height(24, true), 18);
        assert_eq!(host_sparkline_height(8, false), 3);
        assert_eq!(host_sparkline_height(8, true), 2);
        assert_eq!(host_sparkline_height(6, false), 1);
        assert_eq!(host_sparkline_height(5, false), 0);
        assert_eq!(host_sparkline_height(6, true), 0);
    }

    #[test]
    fn narrow_panel_heights_prefer_full_then_compact_then_shrink_router() {
        let sample = telemetry_sample();
        assert_eq!(host_full_height(&sample), 8);
        assert_eq!(narrow_panel_heights(31, &sample), (9, 14, 8));
        assert_eq!(narrow_panel_heights(30, &sample), (7, 6, 7));
        assert_eq!(narrow_panel_heights(29, &sample), (7, 6, 7));
        assert_eq!(narrow_panel_heights(28, &sample), (7, 6, 7));
        assert_eq!(narrow_panel_heights(20, &sample), (7, 6, 7));
        assert_eq!(narrow_panel_heights(19, &sample), (6, 6, 7));
        assert_eq!(narrow_panel_heights(18, &sample), (5, 6, 7));
        assert_eq!(narrow_panel_heights(17, &sample), (5, 6, 6));
    }

    #[test]
    fn sparkline_ceiling_scales_to_visible_values_with_floor() {
        assert_eq!(sparkline_ceiling(&[Some(2), Some(7), None], 1), 7);
        assert_eq!(sparkline_ceiling(&[Some(0), None], 1), 1);
        assert_eq!(sparkline_ceiling(&[], 5), 5);
        assert_eq!(sparkline_ceiling(&[Some(3)], 10), 10);
        assert_eq!(
            sparkline_ceiling(&[Some(87)], PERCENT_SPARKLINE_MAX),
            100,
            "Prozent-Sparklines bleiben auf 0–100 skaliert"
        );
    }

    #[test]
    fn thread_grid_uses_wider_bars_when_height_allows() {
        let layout = cpu_thread_grid_layout(58, 15, 44);
        assert_eq!(layout.rows, 15);
        assert_eq!(layout.columns, 3);
        assert!(layout.bar_width >= 8, "Balken werden breiter: {layout:?}");
        assert_eq!(min_thread_panel_height(58, 44), 11);
    }

    #[test]
    fn wide_threads_panel_leaves_remaining_height_for_cpu_sparklines() {
        assert_eq!(wide_threads_panel_height(58, 44, 35, 8), 17);
        assert_eq!(wide_threads_panel_height(58, 44, 55, 8), 17);
        assert_eq!(wide_threads_panel_height(98, 44, 35, 8), 11);
        assert_eq!(wide_threads_panel_height(48, 44, 27, 8), 19);
    }

    #[test]
    fn telemetry_view_asks_for_larger_terminal_below_minimum_height() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let text = render(&mut state, 60, 22);
        assert!(text.contains("Terminal zu klein für Telemetrie"));
        assert!(text.contains("60x34"));
    }

    #[test]
    fn telemetry_history_tracks_rounded_values_and_resets_on_open() {
        let mut state = TuiState::new();
        state.open_telemetry();
        let mut sample = telemetry_sample();
        sample.host.gpu = Some(crate::telemetry::GpuTelemetry {
            name: "Test-GPU".to_owned(),
            utilization_percent: Some(76.0),
            memory_used_bytes: Some(9 * 1024 * 1024 * 1024),
            memory_total_bytes: Some(11 * 1024 * 1024 * 1024),
            temperature_c: None,
            power_draw_w: None,
            power_limit_w: None,
            graphics_clock_mhz: None,
        });
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(sample.clone())),
        });
        assert_eq!(state.telemetry_cpu_history, vec![Some(13)]);
        assert_eq!(state.telemetry_gpu_history, vec![Some(76)]);
        assert_eq!(state.telemetry_prompt_history, vec![None]);
        assert_eq!(state.telemetry_gen_history, vec![None]);

        let mut advanced = sample.clone();
        if let ModelTelemetry::Model {
            metrics: Ok(metrics),
            ..
        } = &mut advanced.model
        {
            metrics.prompt_tokens_total = Some(1080);
            metrics.prompt_seconds_total = Some(8.5);
            metrics.predicted_tokens_total = Some(530);
            metrics.predicted_seconds_total = Some(10.4);
        }
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(advanced.clone())),
        });
        assert_eq!(state.telemetry_prompt_history, vec![None, Some(160)]);
        assert_eq!(state.telemetry_gen_history, vec![None, Some(75)]);

        for _ in 0..70 {
            let seq = state
                .begin_telemetry_refresh()
                .expect("Telemetrie startbar");
            state.handle_worker_event(WorkerEvent::Telemetry {
                seq,
                result: Ok(Box::new(advanced.clone())),
            });
        }
        assert_eq!(state.telemetry_cpu_history.len(), TELEMETRY_HISTORY_LEN);
        assert_eq!(state.telemetry_gen_history.len(), TELEMETRY_HISTORY_LEN);

        state.close_telemetry();
        state.open_telemetry();
        assert!(state.telemetry_cpu_history.is_empty());
        assert!(state.telemetry_gpu_history.is_empty());
        assert!(state.telemetry_prompt_history.is_empty());
        assert!(state.telemetry_gen_history.is_empty());
    }

    #[test]
    fn interval_throughput_uses_counter_deltas_and_ignores_resets() {
        assert_eq!(
            interval_tokens_per_second(Some(100), Some(2.0), Some(160), Some(2.5)),
            Some(120.0)
        );
        assert_eq!(
            interval_tokens_per_second(Some(100), Some(2.0), Some(100), Some(2.0)),
            None
        );
        assert_eq!(
            interval_tokens_per_second(Some(100), Some(2.0), Some(90), Some(2.5)),
            None
        );
        assert_eq!(
            interval_tokens_per_second(Some(100), Some(2.0), Some(120), Some(1.9)),
            None
        );
    }

    #[test]
    fn telemetry_view_toggles_with_t_and_escape_and_renders_without_countdown() {
        let mut state = state_with(snapshot_ab());
        assert!(state.begin_telemetry_refresh().is_none());
        assert_eq!(
            state.handle_key(key(KeyCode::Char('t'))),
            UiAction::TelemetryRefresh
        );
        assert!(state.telemetry_open);
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        assert!(
            state.begin_telemetry_refresh().is_none(),
            "laufende Abfrage darf nicht überlappen"
        );
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });
        assert!(!state.telemetry_refreshing);

        let text = render(&mut state, 120, 34);
        assert!(text.contains("Telemetrie"));
        assert!(text.contains("Modell / Router"));
        assert!(text.contains("alpha [loaded]"));
        assert!(text.contains("Laufzeit: 1m 05s"));
        assert!(text.contains("CPU  12.5 %"));
        assert!(text.contains("Test-CPU"));
        assert!(!text.contains("Host"));
        assert!(text.contains("CPU-Threads · 44"));
        assert!(text.contains("T43"));
        let thread_line = text
            .lines()
            .find(|line| line.contains("T43"))
            .expect("Thread-Zeile");
        assert!(thread_line.contains('%'));
        assert!(text.contains("Temp."));
        assert!(text.contains("Leist."));
        assert!(text.contains("GPU"));
        assert!(text.contains("Slots"));
        assert!(text.contains("1-s-Aktualisierung"));
        assert!(!text.contains("vor "));
        assert!(!text.contains("Countdown"));

        assert_eq!(
            state.handle_key(key(KeyCode::Char('r'))),
            UiAction::TelemetryRefresh
        );
        assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
        assert!(!state.telemetry_open);
        assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::Quit);
    }

    #[test]
    fn telemetry_ignores_closed_and_stale_results_and_keeps_last_on_error() {
        let mut state = state_with(snapshot_ab());
        state.open_telemetry();
        let stale = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.close_telemetry();
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq: stale,
            result: Ok(Box::new(telemetry_sample())),
        });
        assert!(state.telemetry.is_none());

        state.open_telemetry();
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Err(BackendError::Transport("Router weg".to_owned())),
        });
        assert!(state.telemetry.is_some());
        assert_eq!(
            state.telemetry_error.as_deref(),
            Some("Verbindungsfehler: Router weg")
        );
        let text = render(&mut state, 120, 34);
        assert!(text.contains("Aktualisierung fehlgeschlagen"));
        assert!(text.contains("letzter Stand"));
        assert!(text.contains("alpha [loaded]"));

        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(telemetry_sample())),
        });
        assert!(state.telemetry_error.is_none());
    }

    #[test]
    fn telemetry_worker_uses_fake_host_and_backend() {
        let backend = Arc::new(ScriptedBackend::new(vec![snapshot_ab()]));
        let (sender, receiver) = mpsc::channel();
        let host = FakeHostProbe {
            value: HostTelemetry {
                cpu_percent: Some(12.5),
                ..HostTelemetry::default()
            },
        };
        spawn_telemetry_with_probe(backend, sender, 9, host).expect("Telemetrie-Worker");

        let event = receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("Telemetrie-Ereignis");
        match event {
            WorkerEvent::Telemetry { seq, result } => {
                assert_eq!(seq, 9);
                let snapshot = result.expect("Momentaufnahme");
                assert_eq!(snapshot.host.cpu_percent, Some(12.5));
                assert!(matches!(
                    snapshot.model,
                    ModelTelemetry::Model { ref id, .. } if id == "alpha"
                ));
            }
            _ => panic!("unerwartetes Ereignis"),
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
                WorkerEvent::OperationPhase {
                    kind,
                    target,
                    phase,
                } => {
                    assert_eq!(kind, OperationKind::Switch);
                    assert_eq!(target, "beta");
                    phases.push(phase);
                }
                WorkerEvent::OperationFinished { target, result, .. } => {
                    assert_eq!(target, "beta");
                    break result;
                }
                WorkerEvent::Refresh { .. } => panic!("unerwartetes Refresh-Ereignis"),
                WorkerEvent::Telemetry { .. } => panic!("unerwartetes Telemetrie-Ereignis"),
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
        match finished {
            OperationResult::Switch(Ok(SwitchOutcome::Switched { target, .. })) => {
                assert_eq!(target, "beta")
            }
            _ => panic!("unerwartetes Ergebnis"),
        }
        assert!(
            SwitchLock::acquire_in(directory.path()).is_ok(),
            "Sperre muss nach dem Worker freigegeben sein"
        );
    }

    #[test]
    fn unload_worker_uses_manager_phases_and_releases_lock_afterwards() {
        let backend = Arc::new(ScriptedBackend::new(vec![
            snapshot_ab(),
            Snapshot::new(vec![
                entry("alpha", ModelState::Unloaded),
                entry("beta", ModelState::Unloaded),
            ]),
        ]));
        let directory = TempDir::new().expect("Tempdir");
        let lock = SwitchLock::acquire_in(directory.path()).expect("Sperre");
        let (sender, receiver) = mpsc::channel();
        let options = SwitchOptions {
            wait_timeout: Duration::from_secs(5),
            poll_interval: Duration::from_millis(10),
        };
        spawn_unload(backend, sender, options, "alpha".to_owned(), lock).expect("Unload-Worker");

        let mut phases = Vec::new();
        let finished = loop {
            match receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("Unload-Ereignis")
            {
                WorkerEvent::OperationPhase {
                    kind,
                    target,
                    phase,
                } => {
                    assert_eq!(kind, OperationKind::Unload);
                    assert_eq!(target, "alpha");
                    phases.push(phase);
                }
                WorkerEvent::OperationFinished { target, result, .. } => {
                    assert_eq!(target, "alpha");
                    break result;
                }
                WorkerEvent::Refresh { .. } => panic!("unerwartetes Refresh-Ereignis"),
                WorkerEvent::Telemetry { .. } => panic!("unerwartetes Telemetrie-Ereignis"),
            }
        };

        assert_eq!(
            phases,
            vec![Phase::Preflight, Phase::UnloadRequest, Phase::UnloadConfirm,]
        );
        match finished {
            OperationResult::Unload(Ok(UnloadOutcome::Unloaded { target, .. })) => {
                assert_eq!(target, "alpha")
            }
            _ => panic!("unerwartetes Ergebnis"),
        }
        assert!(
            SwitchLock::acquire_in(directory.path()).is_ok(),
            "Sperre muss nach dem Worker freigegeben sein"
        );
    }
    #[test]
    fn mouse_click_selects_model_and_action_buttons_open_and_resolve_confirmation() {
        let mut state = state_with(snapshot_ab());
        let area = Rect::new(0, 0, 120, 30);
        let _ = render(&mut state, area.width, area.height);
        let layout = UiLayout::compute(area, &state);

        let second_row = layout.models_area.y + 2 + 1;
        let row_click = click(layout.models_area.x + 3, second_row);
        assert_eq!(state.handle_mouse(row_click), UiAction::None);
        assert_eq!(state.focus, Focus::Models);
        assert_eq!(state.selected, 1);
        assert_eq!(state.selected_model_id(), Some("beta"));

        let (load_button, unload_button) = action_button_rects(layout.actions_area);
        assert_eq!(
            state.handle_mouse(click(load_button.x + 2, load_button.y)),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::LoadButton);
        let dialog = state.confirm.as_ref().expect("Wechselbestätigung");
        assert_eq!(dialog.action, OperationKind::Switch);
        assert_eq!(dialog.target, "beta");

        let popup = confirm_popup_area(area);
        let (_, cancel) = popup_button_rects(
            popup,
            OperationKind::Switch.confirm_button_label(),
            CONFIRM_CANCEL_LABEL,
        );
        assert_eq!(click_in(&mut state, cancel), UiAction::None);
        assert!(state.confirm.is_none());

        let first_row = layout.models_area.y + 2;
        assert_eq!(
            state.handle_mouse(click(layout.models_area.x + 2, first_row)),
            UiAction::None
        );
        assert_eq!(state.selected_model_id(), Some("alpha"));

        assert_eq!(
            state.handle_mouse(click(unload_button.x + 2, unload_button.y)),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::UnloadButton);
        let dialog = state.confirm.as_ref().expect("Entladebestätigung");
        assert_eq!(dialog.action, OperationKind::Unload);
        assert_eq!(dialog.target, "alpha");

        let popup = confirm_popup_area(area);
        let (confirm, _) = popup_button_rects(
            popup,
            OperationKind::Unload.confirm_button_label(),
            CONFIRM_CANCEL_LABEL,
        );
        assert_eq!(
            click_in(&mut state, confirm),
            UiAction::StartOperation(OperationKind::Unload, "alpha".to_owned())
        );
        assert!(state.confirm.is_none());
    }

    #[test]
    fn mouse_wheel_scrolls_models_and_parameter_lists() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = write_models_ini(&directory);
        let opencode_path = write_opencode_jsonc(&directory);
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path), Some(opencode_path));
        let area = Rect::new(0, 0, 140, 30);
        let _ = render(&mut state, area.width, area.height);
        let layout = UiLayout::compute(area, &state);

        let models_point = (layout.models_area.x + 2, layout.models_area.y + 2);
        assert_eq!(
            state.handle_mouse(mouse(
                MouseEventKind::ScrollDown,
                models_point.0,
                models_point.1
            )),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::Models);
        assert_eq!(state.selected, 1);
        assert_eq!(
            state.handle_mouse(mouse(
                MouseEventKind::ScrollUp,
                models_point.0,
                models_point.1
            )),
            UiAction::None
        );
        assert_eq!(state.selected, 0);

        let llama_point = (layout.llama_area.x + 2, layout.llama_area.y + 2);
        assert_eq!(
            state.handle_mouse(mouse(
                MouseEventKind::ScrollDown,
                llama_point.0,
                llama_point.1
            )),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::LlamaParams);
        assert_eq!(state.llama_selected, 1);

        let opencode_point = (layout.opencode_area.x + 2, layout.opencode_area.y + 2);
        assert_eq!(
            state.handle_mouse(mouse(
                MouseEventKind::ScrollDown,
                opencode_point.0,
                opencode_point.1
            )),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::OpencodeParams);
        assert_eq!(state.opencode_selected, 1);
    }

    #[test]
    fn mouse_click_selects_param_and_second_click_opens_edit_dialog() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path.clone()), None);
        let area = Rect::new(0, 0, 120, 30);
        let _ = render(&mut state, area.width, area.height);
        let layout = UiLayout::compute(area, &state);

        let row = layout.llama_area.y + 2;
        let column = layout.llama_area.x + 3;
        assert_eq!(state.handle_mouse(click(column, row)), UiAction::None);
        assert_eq!(state.focus, Focus::LlamaParams);
        assert_eq!(state.llama_selected, 0);
        assert!(state.edit.is_none());

        assert_eq!(state.handle_mouse(click(column, row)), UiAction::None);
        let edit = state.edit.as_ref().expect("Bearbeitungsdialog");
        assert_eq!(edit.entry.label(), "[alpha] c");

        let popup = edit_popup_area(area);
        let (confirm, _) = popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
        assert_eq!(click_in(&mut state, confirm), UiAction::None);
        assert!(state.edit.is_none());
        assert!(state.config_confirm.is_some());

        let popup = config_confirm_popup_area(area);
        let (_, cancel) =
            popup_button_rects(popup, CONFIG_CONFIRM_LABEL, CONFIG_CONFIRM_CANCEL_LABEL);
        assert_eq!(click_in(&mut state, cancel), UiAction::None);
        assert!(state.config_confirm.is_none());
        assert_eq!(
            fs::read_to_string(&models_path).unwrap(),
            "[alpha]\nc = 4096\n"
        );

        assert_eq!(state.handle_mouse(click(column, row)), UiAction::None);
        let popup = edit_popup_area(area);
        let (confirm, _) = popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
        assert_eq!(click_in(&mut state, confirm), UiAction::None);
        let popup = config_confirm_popup_area(area);
        let (confirm, _) =
            popup_button_rects(popup, CONFIG_CONFIRM_LABEL, CONFIG_CONFIRM_CANCEL_LABEL);
        let UiAction::SaveConfig(edit) = click_in(&mut state, confirm) else {
            panic!("Speichern per Mausklick erwartet");
        };
        state.save_config_edit(edit);
        assert!(state.notice.as_ref().is_some_and(|notice| {
            notice.kind == NoticeKind::Success && notice.text.contains("unverändert")
        }));
    }

    #[test]
    fn mouse_click_can_cancel_edit_dialog_and_is_ignored_during_operation() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path), None);
        let area = Rect::new(0, 0, 120, 30);
        let _ = render(&mut state, area.width, area.height);
        let layout = UiLayout::compute(area, &state);
        let column = layout.llama_area.x + 3;
        let row = layout.llama_area.y + 2;
        state.handle_mouse(click(column, row));
        state.handle_mouse(click(column, row));
        assert!(state.edit.is_some());

        let popup = edit_popup_area(area);
        let (_, cancel) = popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
        assert_eq!(click_in(&mut state, cancel), UiAction::None);
        assert!(state.edit.is_none());

        state.begin_operation(OperationKind::Switch, "beta".to_owned());
        let (load_button, unload_button) = action_button_rects(layout.actions_area);
        assert_eq!(
            state.handle_mouse(click(load_button.x + 1, load_button.y)),
            UiAction::None
        );
        assert_eq!(
            state.handle_mouse(click(unload_button.x + 1, unload_button.y)),
            UiAction::None
        );
        assert!(state.confirm.is_none());
    }

    #[test]
    fn footer_hint_uses_bright_white_text() {
        let mut state = state_with(snapshot_ab());
        let area = Rect::new(0, 0, 120, 30);
        let backend = TestBackend::new(area.width, area.height);
        let mut terminal = Terminal::new(backend).expect("TestBackend-Terminal");
        terminal
            .draw(|frame| draw(frame, &mut state, "http://127.0.0.1:8080"))
            .expect("Zeichnen");
        let buffer = terminal.backend().buffer();
        let layout = UiLayout::compute(area, &state);
        let footer_cell = buffer
            .cell((layout.footer_area.x, layout.footer_area.y))
            .expect("Footer-Zelle");
        assert_eq!(footer_cell.style().fg, Some(Color::White));
        let footer: String = (layout.footer_area.x..layout.footer_area.right())
            .filter_map(|column| buffer.cell((column, layout.footer_area.y)))
            .map(|cell| cell.symbol())
            .collect();
        assert!(footer.contains("Aktualisieren"));
        assert!(footer.contains("Maus"));
    }
    #[test]
    fn scrollbar_appears_only_when_model_list_overflows() {
        let area = Rect::new(0, 0, 120, 24);
        let mut short = state_with(snapshot_ab());
        let buffer = render_buffer(&mut short, area.width, area.height);
        let layout = UiLayout::compute(area, &short);
        let scrollbar_column = layout.models_area.x + layout.models_area.width - 2;
        let short_cell = buffer
            .cell((scrollbar_column, layout.models_area.y + 2))
            .expect("Zelle sollte im Puffer liegen");
        assert_ne!(short_cell.symbol(), "█");
        assert_ne!(short_cell.symbol(), "│");

        let visible = table_visible_rows(layout.models_area);
        let models: Vec<ModelEntry> = (0..visible * 3)
            .map(|index| entry(&format!("modell-{index}"), ModelState::Unloaded))
            .collect();
        let mut long = state_with(Snapshot::new(models));
        let buffer = render_buffer(&mut long, area.width, area.height);
        let layout = UiLayout::compute(area, &long);
        let scrollbar_column = layout.models_area.x + layout.models_area.width - 2;
        let thumb = buffer
            .cell((scrollbar_column, layout.models_area.y + 2))
            .expect("Zelle sollte im Puffer liegen");
        assert_eq!(thumb.symbol(), "█");
        assert_eq!(thumb.style().fg, Some(Color::White));
        let last_data_row = layout.models_area.y + 2 + visible as u16 - 1;
        let track = buffer
            .cell((scrollbar_column, last_data_row))
            .expect("Zelle sollte im Puffer liegen");
        assert_eq!(track.symbol(), "│");
        assert_eq!(track.style().fg, Some(Color::Gray));

        assert_eq!(long.handle_key(key(KeyCode::End)), UiAction::None);
        let _ = render_buffer(&mut long, area.width, area.height);
        assert!(long.table_state.offset() > 0);
    }

    #[test]
    fn scrollbar_appears_when_parameter_lists_overflow() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        let mut ini = String::from("[alpha]\n");
        for index in 0..20 {
            ini.push_str(&format!("top-{index} = {index}\n"));
        }
        fs::write(&models_path, ini).expect("models.ini schreiben");
        let opencode_path = directory.path().join("opencode.jsonc");
        let mut json = String::from(
            "{\n  \"providers\": {\n    \"DeepThought\": {\n      \"models\": {\n        \"alpha\": {\n",
        );
        for index in 0..20 {
            json.push_str(&format!("          \"limit-{index}\": {index},\n"));
        }
        json.push_str("          \"name\": \"Alpha\"\n        }\n      }\n    }\n  }\n}\n");
        fs::write(&opencode_path, json).expect("opencode.jsonc schreiben");

        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path), Some(opencode_path));
        let area = Rect::new(0, 0, 120, 30);
        let buffer = render_buffer(&mut state, area.width, area.height);
        let layout = UiLayout::compute(area, &state);
        assert!(state.llama_entries().len() > table_visible_rows(layout.llama_area));
        assert!(state.opencode_entries().len() > table_visible_rows(layout.opencode_area));

        for area in [layout.llama_area, layout.opencode_area] {
            let scrollbar_column = area.x + area.width - 2;
            let cell = buffer
                .cell((scrollbar_column, area.y + 2))
                .expect("Zelle sollte im Puffer liegen");
            assert_eq!(cell.symbol(), "█");
            assert_eq!(cell.style().fg, Some(Color::White));
        }
    }
    #[test]
    fn scrollbar_can_be_clicked_and_dragged_with_mouse() {
        let area = Rect::new(0, 0, 120, 24);
        let mut probe = state_with(snapshot_ab());
        let _ = render_buffer(&mut probe, area.width, area.height);
        let layout = UiLayout::compute(area, &probe);
        let visible = table_visible_rows(layout.models_area);
        let total = visible * 3;
        let models: Vec<ModelEntry> = (0..total)
            .map(|index| entry(&format!("modell-{index}"), ModelState::Unloaded))
            .collect();
        let mut state = state_with(Snapshot::new(models));
        let _ = render_buffer(&mut state, area.width, area.height);
        let layout = UiLayout::compute(area, &state);
        let scrollbar = scrollbar_area_for_list(layout.models_area, total)
            .expect("Scrollbar bei Überlauf erwartet");
        let bottom_row = scrollbar.y + scrollbar.height - 1;

        assert_eq!(
            state.handle_mouse(click(scrollbar.x, bottom_row)),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::Models);
        assert_eq!(state.table_state.offset(), total - visible);
        assert_eq!(state.selected, total - visible);
        assert!(state.scrollbar_drag.is_some());

        assert_eq!(
            state.handle_mouse(mouse(
                MouseEventKind::Drag(MouseButton::Left),
                scrollbar.x,
                scrollbar.y,
            )),
            UiAction::None
        );
        assert_eq!(state.table_state.offset(), 0);
        assert_eq!(state.selected, visible - 1);

        assert_eq!(
            state.handle_mouse(mouse(
                MouseEventKind::Up(MouseButton::Left),
                scrollbar.x,
                scrollbar.y,
            )),
            UiAction::None
        );
        assert!(state.scrollbar_drag.is_none());
        assert_eq!(
            state.handle_mouse(mouse(
                MouseEventKind::Drag(MouseButton::Left),
                scrollbar.x,
                bottom_row,
            )),
            UiAction::None
        );
        assert_eq!(state.table_state.offset(), 0);
    }

    #[test]
    fn parameter_scrollbars_react_to_mouse_clicks() {
        let directory = TempDir::new().expect("Tempdir");
        let models_path = directory.path().join("models.ini");
        let mut ini = String::from("[alpha]\n");
        for index in 0..20 {
            ini.push_str(&format!("top-{index} = {index}\n"));
        }
        fs::write(&models_path, ini).expect("models.ini schreiben");
        let opencode_path = directory.path().join("opencode.jsonc");
        let mut json = String::from(
            "{\n  \"providers\": {\n    \"DeepThought\": {\n      \"models\": {\n        \"alpha\": {\n",
        );
        for index in 0..20 {
            json.push_str(&format!("          \"limit-{index}\": {index},\n"));
        }
        json.push_str("          \"name\": \"Alpha\"\n        }\n      }\n    }\n  }\n}\n");
        fs::write(&opencode_path, json).expect("opencode.jsonc schreiben");

        let mut state = state_with(snapshot_ab());
        state.configure_files(Some(models_path), Some(opencode_path));
        let area = Rect::new(0, 0, 120, 30);
        let _ = render_buffer(&mut state, area.width, area.height);
        let layout = UiLayout::compute(area, &state);

        let llama_total = state.llama_entries().len();
        let llama_scrollbar = scrollbar_area_for_list(layout.llama_area, llama_total)
            .expect("llama-Scrollbar erwartet");
        let llama_bottom = llama_scrollbar.y + llama_scrollbar.height - 1;
        assert_eq!(
            state.handle_mouse(click(llama_scrollbar.x, llama_bottom)),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::LlamaParams);
        let llama_visible = table_visible_rows(layout.llama_area);
        assert_eq!(
            state.llama_table_state.offset(),
            llama_total - llama_visible
        );
        assert_eq!(state.llama_selected, llama_total - llama_visible);

        let opencode_total = state.opencode_entries().len();
        let opencode_scrollbar = scrollbar_area_for_list(layout.opencode_area, opencode_total)
            .expect("OpenCode-Scrollbar erwartet");
        let opencode_bottom = opencode_scrollbar.y + opencode_scrollbar.height - 1;
        assert_eq!(
            state.handle_mouse(click(opencode_scrollbar.x, opencode_bottom)),
            UiAction::None
        );
        assert_eq!(state.focus, Focus::OpencodeParams);
        let opencode_visible = table_visible_rows(layout.opencode_area);
        assert_eq!(
            state.opencode_table_state.offset(),
            opencode_total - opencode_visible
        );
        assert_eq!(state.opencode_selected, opencode_total - opencode_visible);
    }
}
