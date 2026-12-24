//! Router-Bestand abfragen und übernehmen.

use super::*;

pub(in crate::tui) fn spawn_refresh<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    switch_options: SwitchOptions,
    seq: u64,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    spawn_worker("refresh", "Aktualisierung", move || {
        let clock = SystemClock::new();
        let manager = Manager::new(&*backend, &clock, switch_options);
        let result = manager.status();
        let _ = sender.send(WorkerEvent::Refresh { seq, result });
    })
}

impl TuiState {
    pub(in crate::tui) fn apply_snapshot(&mut self, snapshot: Snapshot) {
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

    pub(in crate::tui) fn begin_refresh(&mut self) -> Option<u64> {
        if self.refreshing || self.active_operation.is_some() {
            return None;
        }
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        self.refreshing = true;
        Some(self.refresh_seq)
    }

    pub(in crate::tui) fn fail_refresh_start(&mut self, message: String) {
        self.refreshing = false;
        self.status_error = Some(message);
    }

    pub(in crate::tui) fn apply_refresh_result(
        &mut self,
        seq: u64,
        result: Result<Snapshot, BackendError>,
    ) {
        if self.active_operation.is_some() || !self.refreshing || seq != self.refresh_seq {
            return;
        }
        self.refreshing = false;
        match result {
            Ok(snapshot) => self.accept_snapshot(snapshot),
            Err(error) => {
                self.status_error = Some(error.to_string());
            }
        }
    }

    /// Übernimmt einen frisch abgefragten Bestand samt Statusanzeige.
    pub(in crate::tui) fn accept_snapshot(&mut self, snapshot: Snapshot) {
        if snapshot.has_unknown_states() {
            self.status_error = Some(format!(
                "Router meldet unbekannte Modellzustände: {}",
                describe_unknown(&snapshot)
            ));
        } else {
            self.status_error = None;
            self.last_updated = Some(Instant::now());
        }
        self.apply_snapshot(snapshot);
    }

    pub(in crate::tui) fn status_text(&self) -> String {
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

    /// Statuszeile des Hauptfensters.
    pub(in crate::tui) fn status_line(&self) -> String {
        let marker = if self.status_error.is_some() {
            "!"
        } else if self
            .snapshot
            .as_ref()
            .is_some_and(|snapshot| !snapshot.active_models().is_empty())
        {
            "●"
        } else {
            "○"
        };
        let runtime = self
            .runtime_text()
            .filter(|_| self.status_error.is_none())
            .map_or_else(String::new, |runtime| format!(" · {runtime}"));
        format!("{marker} {}{runtime}", self.status_text())
    }

    /// Meldungszeile; das Zeichen davor unterscheidet auch ohne Farbe.
    pub(in crate::tui) fn notice_line(&self) -> String {
        match &self.notice {
            Some(notice) => {
                let marker = match notice.kind {
                    NoticeKind::Error => "!",
                    NoticeKind::Success => "✓",
                    NoticeKind::Info => "·",
                };
                format!("{marker} {}", notice.text)
            }
            None => "· Bereit.".to_owned(),
        }
    }

    pub(in crate::tui) fn status_label(&self) -> String {
        if self.refreshing {
            "Status · aktualisiere ...".to_owned()
        } else if let Some(updated) = self.last_updated {
            format!("Status · Stand vor {} s", updated.elapsed().as_secs())
        } else {
            "Status".to_owned()
        }
    }
}
