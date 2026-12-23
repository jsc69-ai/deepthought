//! Ergebnisse der HuggingFace-Worker übernehmen. Veraltete Antworten
//! (andere Sequenznummer, Phase oder geschlossene Ansicht) werden verworfen.

use super::*;

impl TuiState {
    pub(in crate::tui) fn apply_hf_search(
        &mut self,
        seq: u64,
        result: Result<Vec<RepoSummary>, String>,
    ) {
        if !self.download_open()
            || self.download.seq != seq
            || self.download.phase != DownloadUiPhase::Searching
        {
            return;
        }
        match result {
            Ok(results) => {
                let empty = results.is_empty();
                self.download.search_results = results;
                self.download.selected_result = 0;
                self.download.phase = DownloadUiPhase::RepoResults;
                self.download.error = if empty {
                    Some("Keine GGUF-Treffer gefunden; Suchbegriff anpassen.".to_owned())
                } else {
                    None
                };
            }
            Err(message) => {
                self.download.phase = DownloadUiPhase::SearchInput;
                self.download.error = Some(message);
            }
        }
    }

    pub(in crate::tui) fn apply_hf_repo(&mut self, seq: u64, result: Result<RepoFiles, String>) {
        if !self.download_open()
            || self.download.seq != seq
            || self.download.phase != DownloadUiPhase::LoadingRepo
        {
            return;
        }
        match result {
            Ok(files) => {
                self.download.repo_files = Some(files);
                self.download.selected_mmproj = None;
                self.download.wanted_mtp = None;
                self.rank_quantizations();
                // Vorschlag: die am besten geeignete Quantisierung.
                self.download.selected_quant = 0;
                self.download.phase = DownloadUiPhase::SelectQuant;
                self.download.error = None;
            }
            Err(message) => {
                self.download.phase = DownloadUiPhase::RepoResults;
                self.download.error = Some(message);
            }
        }
    }

    pub(in crate::tui) fn apply_hf_prepared(&mut self, seq: u64, result: Result<u64, String>) {
        if !self.download_open()
            || self.download.seq != seq
            || self.download.phase != DownloadUiPhase::Preparing
        {
            return;
        }
        match result {
            Ok(context_length) => self.initialize_download_form(context_length),
            Err(message) => {
                self.download.phase = DownloadUiPhase::SelectQuant;
                self.download.error = Some(message);
            }
        }
    }

    pub(in crate::tui) fn apply_hf_progress(&mut self, seq: u64, progress: DownloadProgress) {
        if self.download_open()
            && self.download.seq == seq
            && self.download.phase == DownloadUiPhase::Downloading
        {
            self.download.progress = Some(progress);
        }
    }

    pub(in crate::tui) fn apply_hf_finished(
        &mut self,
        seq: u64,
        result: Result<DownloadOutcome, DownloadError>,
    ) {
        if !self.download_open()
            || self.download.seq != seq
            || self.download.phase != DownloadUiPhase::Downloading
        {
            return;
        }
        self.download.cancel = None;
        self.download.cancel_requested = false;
        self.download.phase = DownloadUiPhase::Finished;
        match result {
            Ok(outcome) => {
                let model_id = outcome.model_id.clone();
                let model_path = outcome.model_path.display().to_string();
                self.download.outcome = Some(Ok(outcome));
                self.config.reload();
                self.sync_param_selections();
                self.notice = Some(Notice::success(
                    self.mode.download_done_notice(&model_id, &model_path),
                ));
                self.request_reload(Some(ReloadExpectation::Listed(model_id)));
            }
            Err(error) => {
                let text = error.to_string();
                self.download.outcome = Some(Err(error));
                self.notice = Some(Notice::error(format!("Download fehlgeschlagen: {text}")));
            }
        }
    }
}
