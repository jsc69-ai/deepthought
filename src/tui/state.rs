//! Hauptzustand der TUI und Status-/Operationslogik.

use super::*;

pub(super) struct TuiState {
    pub(super) models_dir: Option<PathBuf>,
    pub(super) dummy: bool,
    pub(super) opencode_provider: String,
    pub(super) view: ActiveView,
    pub(super) download: DownloadState,
    pub(super) snapshot: Option<Snapshot>,
    pub(super) status_error: Option<String>,
    pub(super) refreshing: bool,
    pub(super) refresh_seq: u64,
    pub(super) selected: usize,
    pub(super) table_state: TableState,
    pub(super) focus: Focus,
    pub(super) confirm: Option<ConfirmDialog>,
    pub(super) delete_confirm: Option<crate::remove::RemovalPlan>,
    pub(super) active_operation: Option<ActiveOperation>,
    pub(super) notice: Option<Notice>,
    pub(super) last_updated: Option<Instant>,
    pub(super) config: ConfigState,
    pub(super) llama_selected: usize,
    pub(super) llama_table_state: TableState,
    pub(super) opencode_selected: usize,
    pub(super) opencode_table_state: TableState,
    pub(super) edit: Option<ConfigEditDialog>,
    pub(super) config_confirm: Option<ConfigEditDialog>,
    pub(super) telemetry: Option<TelemetrySnapshot>,
    pub(super) telemetry_error: Option<String>,
    pub(super) telemetry_refreshing: bool,
    pub(super) telemetry_seq: u64,
    pub(super) telemetry_cpu_history: Vec<Option<u64>>,
    pub(super) telemetry_gpu_history: Vec<Option<u64>>,
    pub(super) telemetry_prompt_history: Vec<Option<u64>>,
    pub(super) telemetry_gen_history: Vec<Option<u64>>,
    pub(super) telemetry_prev_throughput: Option<ThroughputCounters>,
    pub(super) last_area: Rect,
    pub(super) scrollbar_drag: Option<ScrollbarDrag>,
}

impl TuiState {
    pub(super) fn new() -> Self {
        Self {
            models_dir: None,
            dummy: false,
            opencode_provider: hf::DEFAULT_OPENCODE_PROVIDER.to_owned(),
            view: ActiveView::Main,
            download: DownloadState::new(),
            snapshot: None,
            status_error: None,
            refreshing: false,
            refresh_seq: 0,
            selected: 0,
            table_state: TableState::new(),
            focus: Focus::Models,
            confirm: None,
            delete_confirm: None,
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
}

impl TuiState {
    pub(super) fn selected_model(&self) -> Option<&crate::app::ModelEntry> {
        self.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.models.get(self.selected))
    }

    pub(super) fn selected_model_id(&self) -> Option<&str> {
        self.selected_model().map(|model| model.id.as_str())
    }
}

impl TuiState {
    pub(super) fn apply_snapshot(&mut self, snapshot: Snapshot) {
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

    pub(super) fn set_selected_index(&mut self, index: usize) {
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

    pub(super) fn set_selection(&mut self, index: usize) {
        self.set_selected_index(index);
    }

    pub(super) fn select_relative(&mut self, delta: isize) {
        let next = self.selected.saturating_add_signed(delta);
        self.set_selected_index(next);
    }

    pub(super) fn select_id(&mut self, id: &str) {
        if let Some(index) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.models.iter().position(|model| model.id == id))
        {
            self.set_selected_index(index);
        }
    }

    pub(super) fn begin_refresh(&mut self) -> Option<u64> {
        if self.refreshing || self.active_operation.is_some() {
            return None;
        }
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        self.refreshing = true;
        Some(self.refresh_seq)
    }

    pub(super) fn fail_refresh_start(&mut self, message: String) {
        self.refreshing = false;
        self.status_error = Some(message);
    }
}

impl TuiState {
    pub(super) fn auto_refresh_allowed(&self) -> bool {
        !self.refreshing
            && !self.telemetry_open()
            && !self.download_open()
            && self.active_operation.is_none()
            && self.confirm.is_none()
            && self.delete_confirm.is_none()
            && self.edit.is_none()
            && self.config_confirm.is_none()
    }
}

impl TuiState {
    pub(super) fn begin_operation(&mut self, kind: OperationKind, target: String) {
        self.scrollbar_drag = None;
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        self.refreshing = false;
        if self.view == ActiveView::Telemetry {
            self.view = ActiveView::Main;
        }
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

    pub(super) fn request_operation(&mut self, action: OperationKind) -> UiAction {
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

    pub(super) fn set_notice_error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::error(text));
    }
}
