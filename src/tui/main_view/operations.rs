//! Laden, Wechseln, Entladen und Neueinlesen der Modellliste: Bestätigung,
//! Worker und Ergebnis.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum OperationKind {
    Switch,
    Unload,
    /// Der Router liest seine `models.ini` neu ein; startet ohne eigenen Dialog,
    /// weil die auslösende Änderung bereits bestätigt wurde.
    Reload,
}

/// Anzeigename des Ziels beim Neueinlesen.
pub(in crate::tui) const RELOAD_TARGET: &str = "models.ini";

/// Ausstehendes Neueinlesen der Modellliste.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ReloadRequest {
    pub(in crate::tui) expected: Option<ReloadExpectation>,
    /// Sofort starten; nach einem Fehlschlag erst wieder mit `r`.
    pub(in crate::tui) due: bool,
}

impl OperationKind {
    pub(in crate::tui) fn noun(self) -> &'static str {
        match self {
            Self::Switch => "Modellwechsel",
            Self::Unload => "Entladen",
            Self::Reload => "Neueinlesen",
        }
    }

    pub(in crate::tui) fn confirm_button_label(self) -> &'static str {
        match self {
            Self::Switch => "y/Enter: Wechsel starten",
            Self::Unload => "y/Enter: Entladen starten",
            Self::Reload => "y/Enter: Neu einlesen",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ConfirmDialog {
    pub(in crate::tui) action: OperationKind,
    pub(in crate::tui) target: String,
    pub(in crate::tui) target_state: ModelState,
    pub(in crate::tui) active_ids: Vec<String>,
}

impl ConfirmDialog {
    pub(in crate::tui) fn action_text(&self) -> String {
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
            OperationKind::Reload => "Der Router liest seine Modellliste neu ein.".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::tui) struct ActiveOperation {
    pub(in crate::tui) kind: OperationKind,
    pub(in crate::tui) target: String,
    pub(in crate::tui) phase: Phase,
    pub(in crate::tui) started: Instant,
}

pub(in crate::tui) enum OperationResult {
    Switch(Result<SwitchOutcome, SwitchFailure>),
    Unload(Result<UnloadOutcome, SwitchFailure>),
    Reload(Result<ReloadOutcome, SwitchFailure>),
}

/// `expected` gilt nur für [`OperationKind::Reload`].
pub(in crate::tui) fn spawn_operation<B>(
    kind: OperationKind,
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    switch_options: SwitchOptions,
    target: String,
    expected: Option<ReloadExpectation>,
    lock: Option<SwitchLock>,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    let name = match kind {
        OperationKind::Switch => "switch",
        OperationKind::Unload => "unload",
        OperationKind::Reload => "reload",
    };
    spawn_worker(name, kind.noun(), move || {
        let clock = SystemClock::new();
        let manager = Manager::new(&*backend, &clock, switch_options);
        let on_phase = |phase| {
            let _ = sender.send(WorkerEvent::OperationPhase {
                kind,
                target: target.clone(),
                phase,
            });
        };
        let result = match kind {
            OperationKind::Switch => {
                OperationResult::Switch(manager.switch_observed(&target, on_phase))
            }
            OperationKind::Unload => {
                OperationResult::Unload(manager.unload_observed(&target, on_phase))
            }
            OperationKind::Reload => {
                OperationResult::Reload(manager.reload_observed(expected.as_ref(), on_phase))
            }
        };
        // Vor der Meldung freigeben, damit ein Folgevorgang die Sperre bekommt.
        drop(lock);
        let _ = sender.send(WorkerEvent::OperationFinished {
            kind,
            target,
            result,
        });
    })
}

impl TuiState {
    pub(in crate::tui) fn begin_operation(&mut self, kind: OperationKind, target: String) {
        self.scrollbar_drag = None;
        self.refresh_seq = self.refresh_seq.wrapping_add(1);
        self.refreshing = false;
        self.telemetry_refreshing = false;
        self.telemetry_seq = self.telemetry_seq.wrapping_add(1);
        self.confirm = None;
        // Das Neueinlesen ergänzt die Meldung der Änderung, die es ausgelöst hat.
        if kind != OperationKind::Reload {
            self.notice = None;
        }
        self.active_operation = Some(ActiveOperation {
            kind,
            target,
            phase: Phase::Preflight,
            started: Instant::now(),
        });
    }

    /// Der Benchmark hält die Wechselsperre und braucht das geladene Modell.
    pub(in crate::tui) fn blocked_by_bench(&mut self) -> bool {
        let busy = self.bench.busy();
        if busy {
            self.set_notice_error(
                "Benchmark läuft: Laden, Entladen und Löschen gehen erst danach wieder.",
            );
        }
        busy
    }

    pub(in crate::tui) fn request_operation(&mut self, action: OperationKind) -> UiAction {
        if self.blocked_by_bench() {
            return UiAction::None;
        }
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

    pub(in crate::tui) fn apply_operation_result(&mut self, result: OperationResult) {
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
            OperationResult::Reload(result) => self.apply_reload_result(result),
        }
    }

    /// Merkt das Neueinlesen vor; die Ereignisschleife startet es.
    pub(in crate::tui) fn request_reload(&mut self, expected: Option<ReloadExpectation>) {
        // Eine noch offene Erwartung bleibt, wenn die neue Änderung keine hat.
        let expected = expected.or_else(|| self.reload.take().and_then(|open| open.expected));
        self.reload = Some(ReloadRequest {
            expected: expected.filter(|_| self.mode == RunMode::Live),
            due: true,
        });
    }

    /// Holt ein gescheitertes Neueinlesen nach; `false`, wenn keines offen ist.
    pub(in crate::tui) fn retry_reload(&mut self) -> bool {
        if let Some(request) = &mut self.reload {
            request.due = true;
        }
        self.reload.is_some()
    }

    fn apply_reload_result(&mut self, result: Result<ReloadOutcome, SwitchFailure>) {
        match result {
            Ok(ReloadOutcome { snapshot, unloaded }) => {
                let request = self.reload.take();
                self.accept_snapshot(snapshot);
                if let Some(ReloadExpectation::Listed(id)) =
                    request.and_then(|request| request.expected)
                {
                    self.select_id(&id);
                }
                let mut text = self.mode.reload_done_notice().to_owned();
                if !unloaded.is_empty() {
                    text.push_str(&format!(
                        " Dabei vom Router entladen: {}.",
                        unloaded.join(", ")
                    ));
                }
                self.add_reload_notice(NoticeKind::Success, &text);
            }
            Err(failure) => {
                if let Some(snapshot) = failure.last_confirmed {
                    self.accept_snapshot(snapshot);
                }
                self.fail_reload(&failure.detail);
            }
        }
    }

    /// Das Neueinlesen ist gescheitert; der Bedarf bleibt für `r` vorgemerkt.
    pub(in crate::tui) fn fail_reload(&mut self, reason: &str) {
        if let Some(request) = &mut self.reload {
            request.due = false;
        }
        self.add_reload_notice(
            NoticeKind::Error,
            &format!(
                "Modellliste des Routers nicht neu eingelesen (r versucht es erneut): {}",
                sanitize_cell(reason)
            ),
        );
    }

    /// Ergänzt die Meldung der auslösenden Änderung und das Download-Ergebnis.
    fn add_reload_notice(&mut self, kind: NoticeKind, text: &str) {
        if let Some(Ok(outcome)) = &mut self.download.outcome {
            outcome.router_hint = text.to_owned();
        }
        let text = match &self.notice {
            Some(notice) => format!("{} {text}", notice.text),
            None => text.to_owned(),
        };
        self.notice = Some(Notice { kind, text });
    }

    pub(in crate::tui) fn apply_failure(&mut self, failure: SwitchFailure) {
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

    pub(in crate::tui) fn apply_operation_phase(
        &mut self,
        kind: OperationKind,
        target: &str,
        phase: Phase,
    ) {
        if let Some(active) = &mut self.active_operation
            && active.kind == kind
            && active.target == target
        {
            active.phase = phase;
        }
    }

    pub(in crate::tui) fn finish_operation(
        &mut self,
        kind: OperationKind,
        target: &str,
        result: OperationResult,
    ) {
        if self
            .active_operation
            .as_ref()
            .is_some_and(|active| active.kind == kind && active.target == target)
        {
            self.active_operation = None;
            self.apply_operation_result(result);
        }
    }

    /// Tasten im Bestätigungsdialog für Wechsel und Entladen.
    pub(in crate::tui) fn handle_confirm_key(&mut self, key: &KeyEvent, ctrl_c: bool) -> UiAction {
        if ctrl_c || matches!(key.code, KeyCode::Esc | KeyCode::Char('n' | 'N')) {
            self.confirm = None;
        } else if matches!(key.code, KeyCode::Char('y' | 'Y') | KeyCode::Enter)
            && let Some(dialog) = self.confirm.take()
        {
            return UiAction::StartOperation(dialog.action, dialog.target);
        }
        UiAction::None
    }

    /// Klick in diesem Dialog.
    pub(in crate::tui) fn handle_confirm_click(
        &mut self,
        column: u16,
        row: u16,
        area: Rect,
    ) -> UiAction {
        let Some(dialog) = &self.confirm else {
            return UiAction::None;
        };
        let popup = confirm_popup_area(area);
        let (confirm, cancel) = popup_button_rects(
            popup,
            dialog.action.confirm_button_label(),
            CONFIRM_CANCEL_LABEL,
        );
        if rect_contains(confirm, column, row) {
            if let Some(dialog) = self.confirm.take() {
                return UiAction::StartOperation(dialog.action, dialog.target);
            }
        } else if rect_contains(cancel, column, row) {
            self.confirm = None;
        }
        UiAction::None
    }
}
