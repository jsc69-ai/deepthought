//! Zustand der Download-Ansicht und ihre Übergänge.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum DownloadUiPhase {
    SearchInput,
    Searching,
    RepoResults,
    LoadingRepo,
    SelectQuant,
    Preparing,
    Confirming,
    Downloading,
    Finished,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct DownloadForm {
    pub(in crate::tui) model_id: String,
    pub(in crate::tui) display_name: String,
    pub(in crate::tui) context_limit: String,
    pub(in crate::tui) output_limit: String,
    pub(in crate::tui) mmproj: String,
}

impl DownloadForm {
    pub(in crate::tui) fn field(&self, index: usize) -> &str {
        match index {
            0 => &self.model_id,
            1 => &self.display_name,
            2 => &self.context_limit,
            3 => &self.output_limit,
            _ => &self.mmproj,
        }
    }

    pub(in crate::tui) fn field_mut(&mut self, index: usize) -> &mut String {
        match index {
            0 => &mut self.model_id,
            1 => &mut self.display_name,
            2 => &mut self.context_limit,
            3 => &mut self.output_limit,
            _ => &mut self.mmproj,
        }
    }
}

pub(in crate::tui) const DOWNLOAD_FORM_FIELDS: usize = 5;

/// Index des mmproj-Auswahlfelds im Bestätigungsformular.
pub(in crate::tui) const MMPROJ_FIELD: usize = 4;

pub(in crate::tui) struct DownloadState {
    pub(in crate::tui) phase: DownloadUiPhase,
    pub(in crate::tui) seq: u64,
    pub(in crate::tui) search_input: String,
    pub(in crate::tui) search_results: Vec<RepoSummary>,
    pub(in crate::tui) selected_result: usize,
    pub(in crate::tui) repo: Option<String>,
    pub(in crate::tui) repo_files: Option<RepoFiles>,
    pub(in crate::tui) selected_quant: usize,
    pub(in crate::tui) selected_mmproj: Option<usize>,
    pub(in crate::tui) form: DownloadForm,
    pub(in crate::tui) form_field: usize,
    pub(in crate::tui) form_error: Option<String>,
    pub(in crate::tui) error: Option<String>,
    pub(in crate::tui) progress: Option<DownloadProgress>,
    pub(in crate::tui) plan: Option<DownloadPlan>,
    pub(in crate::tui) outcome: Option<Result<DownloadOutcome, DownloadError>>,
    pub(in crate::tui) cancel: Option<Arc<AtomicBool>>,
    pub(in crate::tui) cancel_requested: bool,
}

impl DownloadState {
    pub(in crate::tui) fn new() -> Self {
        Self {
            phase: DownloadUiPhase::SearchInput,
            seq: 0,
            search_input: String::new(),
            search_results: Vec::new(),
            selected_result: 0,
            repo: None,
            repo_files: None,
            selected_quant: 0,
            selected_mmproj: None,
            form: DownloadForm {
                model_id: String::new(),
                display_name: String::new(),
                context_limit: String::new(),
                output_limit: String::new(),
                mmproj: String::new(),
            },
            form_field: 0,
            form_error: None,
            error: None,
            progress: None,
            plan: None,
            outcome: None,
            cancel: None,
            cancel_requested: false,
        }
    }

    pub(in crate::tui) fn bump_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1);
        self.seq
    }

    pub(in crate::tui) fn selected_quantization(&self) -> Option<&Quantization> {
        self.repo_files
            .as_ref()
            .and_then(|files| files.quantizations.get(self.selected_quant))
    }

    pub(in crate::tui) fn selected_mmproj_file(&self) -> Option<&hf::RemoteFile> {
        let index = self.selected_mmproj?;
        self.repo_files
            .as_ref()
            .and_then(|files| files.mmproj_files.get(index))
    }
}

impl TuiState {
    /// Wählt die nächste/vorherige mmproj-Datei (zyklisch inklusive „ohne“).
    pub(in crate::tui) fn cycle_mmproj(&mut self, delta: i32) {
        let names: Vec<String> = self
            .download
            .repo_files
            .as_ref()
            .map(|files| {
                files
                    .mmproj_files
                    .iter()
                    .map(|file| file.file_name.clone())
                    .collect()
            })
            .unwrap_or_default();
        if names.is_empty() {
            return;
        }
        let current = names
            .iter()
            .position(|name| *name == self.download.form.mmproj)
            .map(|index| index as i32 + 1)
            .unwrap_or(0);
        let total = names.len() as i32 + 1;
        let next = (current + delta).rem_euclid(total);
        self.download.form.mmproj = if next == 0 {
            String::new()
        } else {
            names[(next - 1) as usize].clone()
        };
        self.download.form_error = None;
    }

    pub(in crate::tui) fn open_download(&mut self) {
        self.scrollbar_drag = None;
        let seq = self.download.seq;
        self.view = ActiveView::Download;
        self.download = DownloadState::new();
        self.download.seq = seq;
    }

    pub(in crate::tui) fn close_download_view(&mut self) {
        let seq = self.download.seq.wrapping_add(1);
        self.view = ActiveView::Main;
        self.download = DownloadState::new();
        self.download.seq = seq;
    }

    pub(in crate::tui) fn download_worker_active(&self) -> bool {
        self.download_open()
            && matches!(
                self.download.phase,
                DownloadUiPhase::Searching
                    | DownloadUiPhase::LoadingRepo
                    | DownloadUiPhase::Preparing
                    | DownloadUiPhase::Downloading
            )
    }

    pub(in crate::tui) fn request_download_cancel(&mut self) {
        if let Some(progress) = &self.download.progress
            && progress.phase == HfPhase::Registering
        {
            self.download.error =
                Some("Registrierung läuft bereits; Abbruch nicht mehr möglich.".to_owned());
            return;
        }
        if let Some(cancel) = &self.download.cancel {
            cancel.store(true, Ordering::Relaxed);
            self.download.cancel_requested = true;
        }
    }

    pub(in crate::tui) fn start_download_search(&mut self) -> UiAction {
        let query = self.download.search_input.trim().to_owned();
        if query.is_empty() {
            self.download.error = Some("Suchbegriff darf nicht leer sein.".to_owned());
            return UiAction::None;
        }
        let seq = self.download.bump_seq();
        self.download.phase = DownloadUiPhase::Searching;
        self.download.error = None;
        self.download.search_results.clear();
        self.download.selected_result = 0;
        UiAction::HfSearch { seq, query }
    }
}
