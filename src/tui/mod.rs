//! Interaktive Terminal-Oberfläche (SSH-TUI) auf Basis von `ratatui`.
//!
//! Die TUI verwendet dieselbe [`Manager`](crate::app::Manager)-Logik und
//! dieselbe Wechselsperre wie das CLI. Netzwerkzugriffe laufen in einfachen
//! Hintergrundthreads; der Hauptthread zeichnet und verarbeitet Tastatureingaben.
//! Ein Modellwechsel wird erst nach ausdrücklicher Bestätigung gestartet und
//! kann während seines Laufs nicht durch Beenden abgebrochen werden.

use std::fmt;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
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
use crate::hf::{
    self, DEFAULT_OUTPUT_LIMIT, DownloadError, DownloadOutcome, DownloadPlan, DownloadProgress,
    HfClient, Phase as HfPhase, Quantization, RealHfHttp, RepoFiles, RepoSummary,
};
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
const DOWNLOAD_CONFIRM_LABEL: &str = "Enter: Download starten";
const DOWNLOAD_CANCEL_LABEL: &str = "Esc: Abbrechen";

/// Einstellungen der TUI.
#[derive(Clone)]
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
    /// Zielverzeichnis für heruntergeladene Modelle.
    pub models_dir: Option<PathBuf>,
    /// HuggingFace-Token; wird nie ausgegeben oder geloggt.
    /// Provider-Schlüssel in `opencode.jsonc` für neue Modelle.
    pub opencode_provider: String,
    pub hf_token: Option<String>,
    /// Simulierter Router (`--dummy`): HuggingFace-Zugriffe sind dann deaktiviert.
    pub dummy: bool,
}

impl fmt::Debug for TuiOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TuiOptions")
            .field("router_url", &self.router_url)
            .field("switch", &self.switch)
            .field("refresh_interval", &self.refresh_interval)
            .field("telemetry_interval", &self.telemetry_interval)
            .field("models_ini", &self.models_ini)
            .field("opencode_jsonc", &self.opencode_jsonc)
            .field("models_dir", &self.models_dir)
            .field("opencode_provider", &self.opencode_provider)
            .field("hf_token", &self.hf_token.as_ref().map(|_| "<redacted>"))
            .field("dummy", &self.dummy)
            .finish()
    }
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
            models_dir: None,
            opencode_provider: crate::hf::DEFAULT_OPENCODE_PROVIDER.to_owned(),
            hf_token: None,
            dummy: false,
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

mod config_view;
mod delete;
mod download;
mod download_view;
mod event_loop;
mod events;
mod input;
mod layout;
mod render;
mod screen;
mod simulation;
mod state;
mod telemetry_state;
mod telemetry_view;
mod types;
mod workers;

#[cfg(test)]
mod tests;

use self::config_view::*;
use self::delete::*;
use self::download::*;
use self::download_view::*;
use self::event_loop::*;
use self::layout::*;
use self::render::*;
use self::simulation::*;
use self::state::*;
use self::telemetry_state::*;
use self::telemetry_view::*;
use self::types::*;
use self::workers::*;
