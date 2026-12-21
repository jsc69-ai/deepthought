//! Gemeinsame UI-Typen (Hinweise, Fokus, Dialoge, Worker-Ereignisse).

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NoticeKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Notice {
    pub(super) kind: NoticeKind,
    pub(super) text: String,
}

impl Notice {
    pub(super) fn info(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Info,
            text: text.into(),
        }
    }

    pub(super) fn success(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Success,
            text: text.into(),
        }
    }

    pub(super) fn error(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Error,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OperationKind {
    Switch,
    Unload,
}

impl OperationKind {
    pub(super) fn noun(self) -> &'static str {
        match self {
            Self::Switch => "Modellwechsel",
            Self::Unload => "Entladen",
        }
    }

    pub(super) fn confirm_button_label(self) -> &'static str {
        match self {
            Self::Switch => "y/Enter: Wechsel starten",
            Self::Unload => "y/Enter: Entladen starten",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Focus {
    Models,
    LoadButton,
    UnloadButton,
    LlamaParams,
    OpencodeParams,
}

impl Focus {
    pub(super) fn next(self) -> Self {
        match self {
            Self::Models => Self::LoadButton,
            Self::LoadButton => Self::UnloadButton,
            Self::UnloadButton => Self::LlamaParams,
            Self::LlamaParams => Self::OpencodeParams,
            Self::OpencodeParams => Self::Models,
        }
    }

    pub(super) fn previous(self) -> Self {
        match self {
            Self::Models => Self::OpencodeParams,
            Self::LoadButton => Self::Models,
            Self::UnloadButton => Self::LoadButton,
            Self::LlamaParams => Self::UnloadButton,
            Self::OpencodeParams => Self::LlamaParams,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ConfirmDialog {
    pub(super) action: OperationKind,
    pub(super) target: String,
    pub(super) target_state: ModelState,
    pub(super) active_ids: Vec<String>,
}

impl ConfirmDialog {
    pub(super) fn action_text(&self) -> String {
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
pub(super) struct ActiveOperation {
    pub(super) kind: OperationKind,
    pub(super) target: String,
    pub(super) phase: Phase,
    pub(super) started: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum UiAction {
    None,
    Quit,
    Refresh,
    TelemetryRefresh,
    StartOperation(OperationKind, String),
    SaveConfig(ConfigEditDialog),
    StartDownload(DownloadPlan),
    HfSearch {
        seq: u64,
        query: String,
    },
    HfList {
        seq: u64,
        repo: String,
    },
    HfPrepare {
        seq: u64,
        repo: String,
        first_file: String,
        hf_default: Option<u64>,
    },
}

pub(super) enum OperationResult {
    Switch(Result<SwitchOutcome, SwitchFailure>),
    Unload(Result<UnloadOutcome, SwitchFailure>),
}

pub(super) enum WorkerEvent {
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
    HfSearch {
        seq: u64,
        result: Result<Vec<RepoSummary>, String>,
    },
    HfRepo {
        seq: u64,
        result: Result<RepoFiles, String>,
    },
    HfPrepared {
        seq: u64,
        result: Result<u64, String>,
    },
    HfProgress {
        seq: u64,
        progress: DownloadProgress,
    },
    HfFinished {
        seq: u64,
        result: Result<DownloadOutcome, DownloadError>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ScrollbarDrag {
    pub(super) pane: Focus,
    pub(super) grab_offset: usize,
}

/// Aktive Vollbild-Ansicht der TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ActiveView {
    Main,
    Telemetry,
    Download,
}
