//! Gemeinsame UI-Typen (Hinweise, Fokus, Aktionen, Worker-Ereignisse).

use super::*;
use crate::params::ParamSpec;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum NoticeKind {
    Info,
    Success,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct Notice {
    pub(in crate::tui) kind: NoticeKind,
    pub(in crate::tui) text: String,
}

impl Notice {
    pub(in crate::tui) fn info(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Info,
            text: text.into(),
        }
    }

    pub(in crate::tui) fn success(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Success,
            text: text.into(),
        }
    }

    pub(in crate::tui) fn error(text: impl Into<String>) -> Self {
        Self {
            kind: NoticeKind::Error,
            text: text.into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum Focus {
    Models,
    LoadButton,
    UnloadButton,
    LlamaParams,
    OpencodeParams,
}

impl Focus {
    pub(in crate::tui) fn next(self) -> Self {
        match self {
            Self::Models => Self::LoadButton,
            Self::LoadButton => Self::UnloadButton,
            Self::UnloadButton => Self::LlamaParams,
            Self::LlamaParams => Self::OpencodeParams,
            Self::OpencodeParams => Self::Models,
        }
    }

    pub(in crate::tui) fn previous(self) -> Self {
        match self {
            Self::Models => Self::OpencodeParams,
            Self::LoadButton => Self::Models,
            Self::UnloadButton => Self::LoadButton,
            Self::LlamaParams => Self::UnloadButton,
            Self::OpencodeParams => Self::LlamaParams,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::tui) enum UiAction {
    None,
    Quit,
    Refresh,
    TelemetryRefresh,
    StartOperation(OperationKind, String),
    SaveConfig(ConfigEditDialog),
    LoadLlamaOptions,
    MoveParam(ParamMove),
    BenchLoad,
    BenchPrepare,
    StartBench(BenchPlan),
    SaveBench(FinishedRows),
    DeleteBench(ResultRows),
    StartDownload(DownloadPlan),
    StartDelete(crate::remove::RemovalPlan),
    HfSearch {
        seq: u64,
        query: String,
    },
    HfList {
        seq: u64,
        repo: String,
        /// Kontextlänge aus der Suche; spart eine Anfrage.
        context_length: Option<u64>,
    },
    HfPrepare {
        seq: u64,
        repo: String,
        first_file: String,
        hf_default: Option<u64>,
    },
}

pub(in crate::tui) enum WorkerEvent {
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
    DeleteFinished {
        model_id: String,
        result: Result<crate::remove::RemovalOutcome, crate::remove::RemovalError>,
    },
    HfSearch {
        seq: u64,
        result: Result<Vec<RepoSummary>, String>,
    },
    HostMemory(HostMemory),
    ModelNeeds {
        seq: u64,
        needs: ModelNeeds,
    },
    BenchLoaded(BenchFiles),
    BenchPrepared(Result<Option<RunningModel>, String>),
    BenchProgress(BenchEvent),
    BenchFinished(Result<bool, String>),
    LlamaOptions(Result<Vec<ParamSpec>, String>),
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
pub(in crate::tui) struct ScrollbarDrag {
    pub(in crate::tui) pane: Focus,
    pub(in crate::tui) grab_offset: usize,
}

/// Aktive Vollbild-Ansicht der TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum ActiveView {
    Main,
    Telemetry,
    Download,
    Bench,
}
