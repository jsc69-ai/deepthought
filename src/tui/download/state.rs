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

pub(in crate::tui) const DOWNLOAD_FORM_FIELDS: usize = 6;

/// Index des mmproj-Auswahlfelds im Bestätigungsformular.
pub(in crate::tui) const MMPROJ_FIELD: usize = 4;

/// Index des MTP-Auswahlfelds; sein Wert steht in [`DownloadState::mtp_choice`].
pub(in crate::tui) const MTP_FIELD: usize = 5;

pub(in crate::tui) struct DownloadState {
    pub(in crate::tui) phase: DownloadUiPhase,
    pub(in crate::tui) seq: u64,
    pub(in crate::tui) search_input: String,
    pub(in crate::tui) search_results: Vec<RepoSummary>,
    pub(in crate::tui) selected_result: usize,
    pub(in crate::tui) repo: Option<String>,
    pub(in crate::tui) repo_files: Option<RepoFiles>,
    /// Einschätzungen in der Reihenfolge von `repo_files.quantizations`.
    pub(in crate::tui) fits: Vec<Option<hf::Fit>>,
    /// Zuletzt gelesene Speicherwerte dieses Rechners.
    pub(in crate::tui) memory: HostMemory,
    pub(in crate::tui) selected_quant: usize,
    pub(in crate::tui) selected_mmproj: Option<usize>,
    /// Ausdrücklich gewählte MTP-Einstellung; sonst gilt die empfohlene.
    pub(in crate::tui) wanted_mtp: Option<hf::MtpChoice>,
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
            fits: Vec::new(),
            memory: HostMemory::default(),
            selected_quant: 0,
            selected_mmproj: None,
            wanted_mtp: None,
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

    pub(in crate::tui) fn running(&self) -> bool {
        self.phase == DownloadUiPhase::Downloading
    }

    /// Fortschritt für die Tab-Leiste.
    pub(in crate::tui) fn badge(&self) -> Option<String> {
        if !self.running() {
            return None;
        }
        let progress = self.progress.as_ref();
        let percent = progress.map_or(0, |progress| {
            100 * progress.overall_done.min(progress.overall_total) / progress.overall_total.max(1)
        });
        Some(format!("{percent} %"))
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

impl DownloadState {
    /// MTP-Einstellung der ausgewählten Quantisierung.
    pub(in crate::tui) fn mtp_choice(&self) -> hf::MtpChoice {
        match (&self.repo_files, self.selected_quantization()) {
            (Some(files), Some(quant)) => files.mtp_choice(quant, self.wanted_mtp.as_ref()),
            _ => hf::MtpChoice::Off,
        }
    }
}

impl TuiState {
    /// Wählt die nächste/vorherige MTP-Einstellung (zyklisch) und rechnet neu.
    pub(in crate::tui) fn cycle_mtp(&mut self, delta: isize) {
        let current = self.download.mtp_choice();
        let options = match (
            &self.download.repo_files,
            self.download.selected_quantization(),
        ) {
            (Some(files), Some(quant)) => files.mtp_options(quant),
            _ => return,
        };
        let index = options
            .iter()
            .position(|option| *option == current)
            .unwrap_or(0) as isize;
        let next = (index + delta).rem_euclid(options.len() as isize) as usize;
        self.set_mtp(options[next].clone());
    }

    pub(in crate::tui) fn set_mtp(&mut self, choice: hf::MtpChoice) {
        self.download.wanted_mtp = Some(choice);
        self.download.error = None;
        self.download.form_error = None;
        self.rank_quantizations();
    }

    /// Sortiert die Quantisierungen nach Eignung für diesen Rechner; die
    /// ausgewählte Datei bleibt ausgewählt.
    pub(in crate::tui) fn rank_quantizations(&mut self) {
        let cache = self.default_cache_types();
        let download = &mut self.download;
        let mmproj_bytes = download.selected_mmproj_file().map_or(0, |file| file.size);
        let selected = download
            .selected_quantization()
            .map(|quant| quant.name.clone());
        let Some(files) = &mut download.repo_files else {
            return;
        };
        let parameters = download
            .search_results
            .iter()
            .find(|summary| summary.id == files.repo)
            .and_then(|summary| summary.parameters);
        let input = files.header.as_ref().map(|(_, header)| hf::FitInput {
            header,
            parameters,
            memory: download.memory,
            cache,
            mmproj_bytes,
        });
        let quantizations = std::mem::take(&mut files.quantizations);
        (files.quantizations, download.fits) =
            hf::rank_quantizations(quantizations, input.as_ref(), |quant| {
                files.mtp_choice(quant, download.wanted_mtp.as_ref())
            })
            .into_iter()
            .unzip();
        download.selected_quant = files
            .quantizations
            .iter()
            .position(|quant| Some(&quant.name) == selected.as_ref())
            .unwrap_or(0);
    }

    /// Cache-Typen aus `[*]` der eigenen `models.ini`; sie gelten auch für neue
    /// Modelle.
    fn default_cache_types(&self) -> hf::CacheTypes {
        let global = |wanted: &str| {
            self.config
                .models
                .entries
                .iter()
                .find_map(|entry| match entry {
                    ConfigEntry::Models(entry) if entry.section == "*" && entry.key == wanted => {
                        entry.value.as_deref()
                    }
                    _ => None,
                })
        };
        hf::CacheTypes::from_names(global("cache-type-k"), global("cache-type-v"))
    }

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

    /// Verwirft Suche und Ergebnis und kehrt ins Hauptfenster zurück.
    pub(in crate::tui) fn close_download_view(&mut self) {
        let seq = self.download.seq.wrapping_add(1);
        self.view = ActiveView::Main;
        self.download = DownloadState::new();
        self.download.seq = seq;
    }

    pub(in crate::tui) fn download_worker_active(&self) -> bool {
        matches!(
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
