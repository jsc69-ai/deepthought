//! Verarbeitung von Worker-Ereignissen.

use super::*;

impl TuiState {
    pub(super) fn handle_worker_event(&mut self, event: WorkerEvent) {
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
            WorkerEvent::HfSearch { seq, result } => {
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
            WorkerEvent::HfRepo { seq, result } => {
                if !self.download_open()
                    || self.download.seq != seq
                    || self.download.phase != DownloadUiPhase::LoadingRepo
                {
                    return;
                }
                match result {
                    Ok(files) => {
                        self.download.repo_files = Some(files);
                        self.download.selected_quant = 0;
                        self.download.selected_mmproj = None;
                        self.download.phase = DownloadUiPhase::SelectQuant;
                        self.download.error = None;
                    }
                    Err(message) => {
                        self.download.phase = DownloadUiPhase::RepoResults;
                        self.download.error = Some(message);
                    }
                }
            }
            WorkerEvent::HfPrepared { seq, result } => {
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
            WorkerEvent::HfProgress { seq, progress } => {
                if self.download_open()
                    && self.download.seq == seq
                    && self.download.phase == DownloadUiPhase::Downloading
                {
                    self.download.progress = Some(progress);
                }
            }
            WorkerEvent::HfFinished { seq, result } => {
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
                        if self.dummy {
                            self.notice = Some(Notice::success(format!(
                                "SIMULATION: Download von {model_id} simuliert ({model_path}); keine Datei geschrieben, nichts registriert."
                            )));
                        } else {
                            self.config.reload();
                            self.sync_param_selections();
                            self.notice = Some(Notice::success(format!(
                                "Download verifiziert und registriert: {model_id} ({model_path}). Router ggf. neu starten oder neu laden."
                            )));
                        }
                    }
                    Err(error) => {
                        let text = error.to_string();
                        self.download.outcome = Some(Err(error));
                        self.notice =
                            Some(Notice::error(format!("Download fehlgeschlagen: {text}")));
                    }
                }
            }
        }
    }

    pub(super) fn apply_refresh_result(
        &mut self,
        seq: u64,
        result: Result<Snapshot, BackendError>,
    ) {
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

    pub(super) fn apply_operation_result(&mut self, result: OperationResult) {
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

    pub(super) fn apply_failure(&mut self, failure: SwitchFailure) {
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

    pub(super) fn status_text(&self) -> String {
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

    pub(super) fn status_label(&self) -> String {
        if self.refreshing {
            "Status · aktualisiere ...".to_owned()
        } else if let Some(updated) = self.last_updated {
            format!("Status · Stand vor {} s", updated.elapsed().as_secs())
        } else {
            "Status".to_owned()
        }
    }
}
