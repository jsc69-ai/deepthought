//! Hauptzustand der TUI und Modellauswahl.

use super::*;

pub(in crate::tui) struct TuiState {
    pub(in crate::tui) models_dir: Option<PathBuf>,
    pub(in crate::tui) mode: RunMode,
    pub(in crate::tui) colors: theme::ColorDepth,
    pub(in crate::tui) opencode_provider: String,
    pub(in crate::tui) view: ActiveView,
    /// Rückfrage vor dem Beenden, solange im Hintergrund etwas läuft.
    pub(in crate::tui) quit_confirm: bool,
    /// Ende eines Downloads oder Benchmarks (`true`: gelungen), bis der Tab geöffnet wird.
    pub(in crate::tui) download_finished: Option<bool>,
    pub(in crate::tui) bench_finished: Option<bool>,
    pub(in crate::tui) download: DownloadState,
    pub(in crate::tui) bench: BenchState,
    pub(in crate::tui) snapshot: Option<Snapshot>,
    pub(in crate::tui) status_error: Option<String>,
    pub(in crate::tui) refreshing: bool,
    pub(in crate::tui) refresh_seq: u64,
    pub(in crate::tui) selected: usize,
    pub(in crate::tui) table_state: TableState,
    pub(in crate::tui) focus: Focus,
    pub(in crate::tui) confirm: Option<ConfirmDialog>,
    pub(in crate::tui) delete_confirm: Option<crate::remove::RemovalPlan>,
    pub(in crate::tui) active_operation: Option<ActiveOperation>,
    /// Model-ID, solange ein Löschvorgang läuft.
    pub(in crate::tui) deleting: Option<String>,
    /// Vorgemerktes Neueinlesen der Modellliste.
    pub(in crate::tui) reload: Option<ReloadRequest>,
    pub(in crate::tui) notice: Option<Notice>,
    pub(in crate::tui) last_updated: Option<Instant>,
    pub(in crate::tui) config: ConfigState,
    pub(in crate::tui) llama_selected: usize,
    pub(in crate::tui) llama_table_state: TableState,
    pub(in crate::tui) opencode_selected: usize,
    pub(in crate::tui) opencode_table_state: TableState,
    /// Auswahl eines neuen Parameters; bleibt hinter der Werteingabe offen.
    pub(in crate::tui) picker: Option<ParamPicker>,
    pub(in crate::tui) param_move: Option<ParamMove>,
    pub(in crate::tui) edit: Option<ConfigEditDialog>,
    pub(in crate::tui) config_confirm: Option<ConfigEditDialog>,
    pub(in crate::tui) telemetry: Option<TelemetrySnapshot>,
    pub(in crate::tui) telemetry_error: Option<String>,
    pub(in crate::tui) telemetry_refreshing: bool,
    pub(in crate::tui) telemetry_seq: u64,
    pub(in crate::tui) telemetry_cpu_history: Vec<Option<u64>>,
    pub(in crate::tui) telemetry_gpu_history: Vec<Option<u64>>,
    pub(in crate::tui) telemetry_prompt_history: Vec<Option<u64>>,
    pub(in crate::tui) telemetry_gen_history: Vec<Option<u64>>,
    pub(in crate::tui) telemetry_prev_throughput: Option<ThroughputCounters>,
    pub(in crate::tui) telemetry_prev_slots: Option<SlotProgress>,
    pub(in crate::tui) last_area: Rect,
    pub(in crate::tui) scrollbar_drag: Option<ScrollbarDrag>,
}

impl TuiState {
    pub(in crate::tui) fn new() -> Self {
        Self {
            models_dir: None,
            mode: RunMode::default(),
            colors: theme::ColorDepth::Basic,
            opencode_provider: hf::DEFAULT_OPENCODE_PROVIDER.to_owned(),
            view: ActiveView::Main,
            quit_confirm: false,
            download_finished: None,
            bench_finished: None,
            download: DownloadState::new(),
            bench: BenchState::new(),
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
            deleting: None,
            reload: None,
            notice: None,
            last_updated: None,
            config: ConfigState::new(),
            llama_selected: 0,
            llama_table_state: TableState::new(),
            opencode_selected: 0,
            opencode_table_state: TableState::new(),
            picker: None,
            param_move: None,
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
            telemetry_prev_slots: None,
            last_area: Rect::default(),
            scrollbar_drag: None,
        }
    }

    pub(in crate::tui) fn selected_model(&self) -> Option<&crate::app::ModelEntry> {
        self.snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.models.get(self.selected))
    }

    pub(in crate::tui) fn selected_model_id(&self) -> Option<&str> {
        self.selected_model().map(|model| model.id.as_str())
    }

    pub(in crate::tui) fn set_selected_index(&mut self, index: usize) {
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

    pub(in crate::tui) fn set_selection(&mut self, index: usize) {
        self.set_selected_index(index);
    }

    pub(in crate::tui) fn select_relative(&mut self, delta: isize) {
        let next = self.selected.saturating_add_signed(delta);
        self.set_selected_index(next);
    }

    pub(in crate::tui) fn select_id(&mut self, id: &str) {
        if let Some(index) = self
            .snapshot
            .as_ref()
            .and_then(|snapshot| snapshot.models.iter().position(|model| model.id == id))
        {
            self.set_selected_index(index);
        }
    }

    pub(in crate::tui) fn auto_refresh_allowed(&self) -> bool {
        !self.refreshing
            && !self.telemetry_open()
            && !self.download_open()
            && !self.bench.measuring()
            && !self.input_blocked()
            && !self.modal_open()
    }

    /// Wechsel, Entladen, Neueinlesen oder Löschen läuft: keine Eingaben, kein Beenden.
    pub(in crate::tui) fn input_blocked(&self) -> bool {
        self.active_operation.is_some() || self.deleting.is_some()
    }

    /// Ein Dialog wartet auf die Parameterliste.
    pub(in crate::tui) fn awaits_llama_options(&self) -> bool {
        self.picker.as_ref().is_some_and(|picker| picker.loading)
            || self.edit.as_ref().is_some_and(|edit| edit.help.is_empty())
            || self
                .param_move
                .as_ref()
                .is_some_and(|request| request.loading)
    }

    /// Ein Dialog ist offen; die Ansicht dahinter reagiert dann nicht.
    pub(in crate::tui) fn dialog_open(&self) -> bool {
        self.confirm.is_some()
            || self.delete_confirm.is_some()
            || self.picker.is_some()
            || self.param_move.is_some()
            || self.edit.is_some()
            || self.config_confirm.is_some()
    }

    pub(in crate::tui) fn set_notice_error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::error(text));
    }
}

/// Neue Auswahl in einer Liste für Pfeile, `j`/`k`, `Pos1` und `Ende`;
/// `None` für andere Tasten.
pub(in crate::tui) fn moved_selection(code: KeyCode, index: usize, len: usize) -> Option<usize> {
    let last = len.saturating_sub(1);
    match code {
        KeyCode::Up | KeyCode::Char('k') => Some(index.saturating_sub(1)),
        KeyCode::Down | KeyCode::Char('j') => Some((index + 1).min(last)),
        KeyCode::Home => Some(0),
        KeyCode::End => Some(last),
        _ => None,
    }
}
