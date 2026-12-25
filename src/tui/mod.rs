//! Interaktive Terminal-Oberfläche (SSH-TUI) auf Basis von `ratatui`.
//!
//! Die TUI verwendet dieselbe [`Manager`](crate::app::Manager)-Logik und
//! dieselbe Wechselsperre wie das CLI. Netzwerkzugriffe laufen in einfachen
//! Hintergrundthreads; der Hauptthread zeichnet und verarbeitet Tastatureingaben.
//! Ein Modellwechsel wird erst nach ausdrücklicher Bestätigung gestartet und
//! kann während seines Laufs nicht durch Beenden abgebrochen werden.

use std::borrow::Cow;
use std::fmt;
use std::io::{self, IsTerminal};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{
    self, DisableMouseCapture, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEvent, MouseEventKind,
};
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{
    Block, BorderType, Cell, Clear, HighlightSpacing, LineGauge, Padding, Paragraph, Row,
    Scrollbar, ScrollbarOrientation, ScrollbarState, Table, TableState, Wrap,
};
use ratatui::{DefaultTerminal, Frame};

use crate::app::{
    BackendError, Manager, ModelEntry, ModelState, Phase, ReloadExpectation, ReloadOutcome,
    RouterBackend, Snapshot, SwitchFailure, SwitchOptions, SwitchOutcome, SystemClock,
    UnloadOutcome,
};
use crate::bench::{
    BenchBackend, BenchEvent, BenchKind, BenchPlan, BenchPrompt, CheckRow, Disturbed, ResultRow,
    RunningModel, TestResult,
};
use crate::cli::{describe_unknown, summarize_snapshot};
use crate::edit::{read_text, write_text_preserving_format};
use crate::hf::{
    self, DEFAULT_OUTPUT_LIMIT, DownloadError, DownloadOutcome, DownloadPlan, DownloadProgress,
    Gate, HfClient, Phase as HfPhase, Quantization, RealHfHttp, RepoFiles, RepoSummary,
};
use crate::lock::{LockError, SwitchLock};
use crate::simulation::RunMode;
use crate::telemetry::{
    HostMemory, HostProbe, MemoryTelemetry, ModelTelemetry, RouterMetrics, SystemHostProbe,
    TelemetryBackend, TelemetryCollector, TelemetrySnapshot, format_duration, format_memory,
    format_opt_f64, format_opt_u64, format_power, sample_host_memory,
};
use crate::{models_ini, opencode};

pub const NOT_INTERACTIVE_MESSAGE: &str =
    "TUI benötigt ein interaktives Terminal (stdin und stdout müssen ein Terminal sein).";

const MIN_WIDTH: u16 = 60;
const MIN_HEIGHT: u16 = 22;
const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Für Ergebnisse, die in wenigen Millisekunden da sind und auf die jemand wartet.
const FAST_POLL_INTERVAL: Duration = Duration::from_millis(15);
const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(250);

/// Einstellungen der TUI.
#[derive(Clone)]
pub struct TuiOptions {
    /// Anzeige der Router-URL im Kopfbereich (validiert, ohne Zugangsdaten).
    pub router_url: String,
    /// Timeouts und Poll-Abstand für bestätigte Modellwechsel.
    pub switch: SwitchOptions,
    /// Abstand automatischer Statusaktualisierungen, solange kein Dialog offen ist.
    pub refresh_interval: Duration,
    /// Abstand der Messwerte in Hauptfenster und Telemetrie-Ansicht.
    pub telemetry_interval: Duration,
    /// Konfigurierter Pfad zur `models.ini` für die Anzeige/Bearbeitung in der TUI.
    pub models_ini: Option<PathBuf>,
    /// Konfigurierter Pfad zur `opencode.jsonc` für die Anzeige/Bearbeitung in der TUI.
    pub opencode_jsonc: Option<PathBuf>,
    /// Programm, dessen `--help` die llama-Parameter liefert (sonst aus dem `PATH`).
    pub llama_server: Option<PathBuf>,
    /// Ordner für `testprompts/` und die Ergebnisdateien.
    pub benchmark_dir: Option<PathBuf>,
    /// Zielverzeichnis für heruntergeladene Modelle.
    pub models_dir: Option<PathBuf>,
    /// HuggingFace-Token; wird nie ausgegeben oder geloggt.
    /// Provider-Schlüssel in `opencode.jsonc` für neue Modelle.
    pub opencode_provider: String,
    pub hf_token: Option<String>,
    /// Echter Betrieb oder Simulation (`--simulation`).
    pub mode: RunMode,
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
            .field("mode", &self.mode)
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
            llama_server: None,
            benchmark_dir: None,
            models_dir: None,
            opencode_provider: crate::hf::DEFAULT_OPENCODE_PROVIDER.to_owned(),
            hf_token: None,
            mode: RunMode::default(),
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
    B: RouterBackend + TelemetryBackend + BenchBackend + Send + Sync + 'static,
{
    if !terminal_is_interactive() {
        return Err(NOT_INTERACTIVE_MESSAGE.to_owned());
    }

    let mut terminal = ratatui::try_init().map_err(|error| {
        ratatui::restore();
        format!("Terminal konnte nicht initialisiert werden: {error}")
    })?;
    // Der Wächter endet vor `restore`, auf jedem Weg aus der Ereignisschleife.
    let result = MouseCapture::enable(io::stdout())
        .map_err(|error| format!("Maussteuerung konnte nicht aktiviert werden: {error}"))
        .and_then(|_mouse| run_loop(&mut terminal, backend, options));
    ratatui::restore();
    result
}

mod bench;
mod config;
mod delete;
mod download;
mod event_loop;
mod events;
mod layout;
mod main_view;
mod screen;
mod simulation;
mod state;
mod tabs;
mod telemetry;
mod terminal;
mod theme;
mod types;
mod widgets;
mod worker;

#[cfg(test)]
mod tests;

use self::bench::*;
use self::config::*;
use self::delete::*;
use self::download::*;
use self::event_loop::*;
use self::layout::*;
use self::main_view::*;
use self::screen::*;
use self::state::*;
use self::tabs::*;
use self::telemetry::*;
use self::terminal::*;
use self::types::*;
use self::widgets::*;
use self::worker::*;
