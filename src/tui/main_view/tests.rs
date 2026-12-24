use super::*;
use crate::app::FailureKind;
use crate::tui::tests::*;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::fs;
use std::sync::mpsc;
use tempfile::TempDir;

/// Der Worker gibt die Sperre kurz nach dem Abschlussereignis frei.
fn lock_released_soon(directory: &std::path::Path) -> bool {
    for _ in 0..100 {
        if SwitchLock::acquire_in(directory).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn finish_switch(state: &mut TuiState, target: &str, result: Result<SwitchOutcome, SwitchFailure>) {
    state.handle_worker_event(WorkerEvent::OperationFinished {
        kind: OperationKind::Switch,
        target: target.to_owned(),
        result: OperationResult::Switch(result),
    });
}

fn finish_unload(state: &mut TuiState, target: &str, result: Result<UnloadOutcome, SwitchFailure>) {
    state.handle_worker_event(WorkerEvent::OperationFinished {
        kind: OperationKind::Unload,
        target: target.to_owned(),
        result: OperationResult::Unload(result),
    });
}

#[test]
fn initial_status_is_loaded_and_rendered() {
    let mut state = TuiState::new();
    let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
    let text = render(&mut state, 100, 24);
    assert!(text.contains("DeepThought"));
    assert!(text.contains("Status wird geladen"));
    assert!(text.contains("Bestand wird geladen"));
    assert!(text.contains("Laden/Wechseln"));
    assert!(text.contains("Entladen"));

    state.handle_worker_event(WorkerEvent::Refresh {
        seq,
        result: Ok(snapshot_ab()),
    });
    let text = render(&mut state, 120, 24);
    assert!(text.contains("Geladen: alpha"));
    assert!(text.contains("alpha"));
    assert!(text.contains("alpha-alias"));
    assert!(text.contains("beta"));
    assert!(text.contains("loaded"));
    assert!(text.contains("unloaded"));
    assert!(text.contains("Info · alpha"));
    assert!(text.contains("llama · models.ini"));
    assert!(text.contains("OpenCode · opencode.jsonc"));
    assert!(!text.contains("Status unbekannt"));
}

#[test]
fn loaded_model_is_marked_and_preselected() {
    let order = Snapshot::new(vec![
        entry("beta", ModelState::Unloaded),
        entry("alpha", ModelState::Loaded),
    ]);
    let mut state = state_with(order);
    assert_eq!(state.selected_model().unwrap().id, "alpha");
    let text = render(&mut state, 120, 24);
    assert!(text.contains("●"));
    assert!(text.contains("Info · alpha"));
}

#[test]
fn navigation_changes_selection_and_enter_opens_confirmation_for_canonical_id() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(state.selected, 0);
    assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
    assert_eq!(state.selected, 1);
    assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
    assert_eq!(state.selected, 1);
    assert_eq!(state.handle_key(key(KeyCode::Up)), UiAction::None);
    assert_eq!(state.selected, 0);
    assert_eq!(state.handle_key(key(KeyCode::End)), UiAction::None);
    assert_eq!(state.selected, 1);
    assert_eq!(state.handle_key(key(KeyCode::Home)), UiAction::None);
    assert_eq!(state.selected, 0);

    assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let dialog = state.confirm.as_ref().expect("Bestätigungsdialog erwartet");
    assert_eq!(dialog.action, OperationKind::Switch);
    assert_eq!(dialog.target, "beta");
    assert_eq!(dialog.active_ids, vec!["alpha"]);

    assert_eq!(
        state.handle_key(key(KeyCode::Char('y'))),
        UiAction::StartOperation(OperationKind::Switch, "beta".to_owned())
    );
    assert!(state.confirm.is_none());
}

#[test]
fn confirmation_can_be_cancelled_with_n_or_escape() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.confirm.is_some());
    assert_eq!(state.handle_key(key(KeyCode::Char('n'))), UiAction::None);
    assert!(state.confirm.is_none());

    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.confirm.is_some());
    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
    assert!(state.confirm.is_none());
}

#[test]
fn refresh_and_quit_keys_return_actions() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(state.handle_key(key(KeyCode::Char('r'))), UiAction::Refresh);
    assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::Quit);
    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::Quit);
    assert_eq!(
        state.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
        UiAction::Quit
    );
}

#[test]
fn tab_and_backtab_cycle_focus_through_all_panes() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(state.focus, Focus::Models);
    assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
    assert_eq!(state.focus, Focus::LoadButton);
    assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
    assert_eq!(state.focus, Focus::UnloadButton);
    assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
    assert_eq!(state.focus, Focus::LlamaParams);
    assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
    assert_eq!(state.focus, Focus::OpencodeParams);
    assert_eq!(state.handle_key(key(KeyCode::Tab)), UiAction::None);
    assert_eq!(state.focus, Focus::Models);
    assert_eq!(state.handle_key(key(KeyCode::BackTab)), UiAction::None);
    assert_eq!(state.focus, Focus::OpencodeParams);
    assert_eq!(state.handle_key(key(KeyCode::BackTab)), UiAction::None);
    assert_eq!(state.focus, Focus::LlamaParams);
}

#[test]
fn load_and_unload_buttons_open_confirmation_and_start_operations() {
    let mut state = state_with(snapshot_ab());
    state.handle_key(key(KeyCode::Tab));
    assert_eq!(state.focus, Focus::LoadButton);
    assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
    assert_eq!(state.focus, Focus::UnloadButton);
    assert_eq!(state.handle_key(key(KeyCode::Up)), UiAction::None);
    assert_eq!(state.focus, Focus::LoadButton);

    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let dialog = state.confirm.as_ref().expect("Wechselbestätigung");
    assert_eq!(dialog.action, OperationKind::Switch);
    assert_eq!(dialog.target, "alpha");
    assert_eq!(
        state.handle_key(key(KeyCode::Esc)),
        UiAction::None,
        "Abbrechen ohne Aktion"
    );

    assert_eq!(state.focus, Focus::LoadButton);
    state.handle_key(key(KeyCode::Tab));
    assert_eq!(state.focus, Focus::UnloadButton);
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let dialog = state.confirm.as_ref().expect("Entladebestätigung");
    assert_eq!(dialog.action, OperationKind::Unload);
    assert_eq!(dialog.target, "alpha");
    assert!(dialog.action_text().contains("entladen"));
    assert_eq!(
        state.handle_key(key(KeyCode::Char('y'))),
        UiAction::StartOperation(OperationKind::Unload, "alpha".to_owned())
    );
}

#[test]
fn unload_shortcut_opens_confirmation_with_action_hint() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(state.handle_key(key(KeyCode::Char('u'))), UiAction::None);
    let dialog = state.confirm.as_ref().expect("Entladebestätigung");
    assert_eq!(dialog.action, OperationKind::Unload);
    assert_eq!(dialog.target, "alpha");
    assert!(
        dialog
            .action_text()
            .contains("Das geladene Modell wird entladen")
    );
    let text = render(&mut state, 110, 24);
    assert!(text.contains("y/Enter: Entladen starten"));
    assert!(text.contains("n/Esc: Abbrechen"));
    state.handle_key(key(KeyCode::Esc));

    state.handle_key(key(KeyCode::Down));
    assert_eq!(state.handle_key(key(KeyCode::Char('u'))), UiAction::None);
    let dialog = state.confirm.as_ref().expect("Entladebestätigung");
    assert_eq!(dialog.target, "beta");
    assert!(
        dialog
            .action_text()
            .contains("nicht geladen (Zustand 'unloaded'); es wird nichts geändert."),
        "Text: {}",
        dialog.action_text()
    );
}

#[test]
fn unload_confirmation_warns_about_other_active_models() {
    let snapshot = Snapshot::new(vec![
        entry("alpha", ModelState::Loaded),
        entry("beta", ModelState::Sleeping),
    ]);
    let mut state = state_with(snapshot);
    assert_eq!(state.handle_key(key(KeyCode::Char('u'))), UiAction::None);
    let dialog = state.confirm.as_ref().expect("Entladebestätigung");
    assert!(
        dialog
            .action_text()
            .contains("Weitere Modelle sind aktiv (beta)"),
        "Text: {}",
        dialog.action_text()
    );
}

#[test]
fn unknown_state_marks_status_unknown_and_blocks_switch_confirmation() {
    let mut unknown = entry("zukunft", ModelState::Unknown("neu".to_owned()));
    unknown.aliases = Vec::new();
    let snapshot = Snapshot::new(vec![entry("alpha", ModelState::Loaded), unknown]);
    let mut state = state_with(snapshot);
    assert!(
        state
            .status_error
            .as_deref()
            .is_some_and(|error| error.contains("unbekannte Modellzustände"))
    );
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.confirm.is_none());
    let text = render(&mut state, 120, 24);
    assert!(text.contains("Status unbekannt"));
    assert!(text.contains("zukunft"));
    assert!(text.contains("neu"));
    assert!(text.contains("bitte zuerst aktualisieren"));
}

#[test]
fn failed_refresh_keeps_last_inventory_but_blocks_switch_confirmation() {
    let mut state = state_with(snapshot_ab());
    let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
    state.handle_worker_event(WorkerEvent::Refresh {
        seq,
        result: Err(BackendError::Transport(
            "Router nicht erreichbar".to_owned(),
        )),
    });
    let text = render(&mut state, 120, 24);
    assert!(text.contains("Status unbekannt: Verbindungsfehler: Router nicht erreichbar"));
    assert!(text.contains("Geladen: alpha"));
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.confirm.is_none());
    let text = render(&mut state, 120, 24);
    assert!(text.contains("bitte zuerst aktualisieren"));
}

#[test]
fn stale_refresh_result_is_ignored_during_switch() {
    let mut state = state_with(snapshot_ab());
    let stale_seq = state.begin_refresh().expect("Refresh sollte startbar sein");
    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    assert!(!state.refreshing);
    assert!(state.active_operation.is_some());

    state.handle_worker_event(WorkerEvent::Refresh {
        seq: stale_seq,
        result: Ok(Snapshot::new(vec![entry("nur-alt", ModelState::Unloaded)])),
    });
    assert_eq!(state.snapshot.as_ref().unwrap().models[0].id, "alpha");
    assert!(state.active_operation.is_some());
}

#[test]
fn switch_phase_events_update_progress_and_block_quit_keys() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    state.handle_worker_event(WorkerEvent::OperationPhase {
        kind: OperationKind::Switch,
        target: "beta".to_owned(),
        phase: Phase::UnloadConfirm,
    });
    assert_eq!(
        state.active_operation.as_ref().unwrap().phase,
        Phase::UnloadConfirm
    );
    assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::None);
    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
    assert_eq!(
        state.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
        UiAction::None
    );
    let text = render(&mut state, 100, 24);
    assert!(text.contains("Modellwechsel läuft: beta"));
    assert!(text.contains("Phase: Entladen bestätigen"));
    assert!(text.contains("Terminal nicht schließen"));
    assert!(!text.contains("Bestätigung"));
}

#[test]
fn unload_phase_events_update_progress_and_block_quit_keys() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Unload, "alpha".to_owned());
    state.handle_worker_event(WorkerEvent::OperationPhase {
        kind: OperationKind::Unload,
        target: "alpha".to_owned(),
        phase: Phase::UnloadRequest,
    });
    assert_eq!(
        state.active_operation.as_ref().unwrap().phase,
        Phase::UnloadRequest
    );
    assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::None);
    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
    let text = render(&mut state, 100, 24);
    assert!(text.contains("Entladen läuft: alpha"));
    assert!(text.contains("Phase: Entladen anfordern"));
    assert!(text.contains("Terminal nicht schließen"));
}

#[test]
fn successful_switch_updates_inventory_selects_target_and_reports_result() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    let final_snapshot = Snapshot::new(vec![
        entry("alpha", ModelState::Unloaded),
        entry("beta", ModelState::Loaded),
    ]);
    finish_switch(
        &mut state,
        "beta",
        Ok(SwitchOutcome::Switched {
            previous: Some("alpha".to_owned()),
            target: "beta".to_owned(),
            snapshot: final_snapshot,
        }),
    );
    assert!(state.active_operation.is_none());
    assert_eq!(state.selected_model().unwrap().id, "beta");
    assert!(state.status_error.is_none());
    let notice = &state.notice.as_ref().unwrap().text;
    assert!(notice.contains("Modellwechsel bestätigt: beta ist geladen (vorher: alpha)"));
    let text = render(&mut state, 120, 24);
    assert!(text.contains("Geladen: beta"));
    assert!(text.contains("Modellwechsel bestätigt"));
}

#[test]
fn already_loaded_result_is_reported_without_change_claim() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Switch, "alpha".to_owned());
    finish_switch(
        &mut state,
        "alpha",
        Ok(SwitchOutcome::AlreadyLoaded {
            target: "alpha".to_owned(),
            snapshot: snapshot_ab(),
        }),
    );
    let notice = &state.notice.as_ref().unwrap().text;
    assert!(notice.contains("alpha ist bereits geladen; nichts geändert."));
}

#[test]
fn successful_unload_updates_inventory_selects_target_and_reports_result() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Unload, "alpha".to_owned());
    state.handle_worker_event(WorkerEvent::OperationPhase {
        kind: OperationKind::Unload,
        target: "alpha".to_owned(),
        phase: Phase::UnloadConfirm,
    });
    let final_snapshot = Snapshot::new(vec![
        entry("alpha", ModelState::Unloaded),
        entry("beta", ModelState::Unloaded),
    ]);
    finish_unload(
        &mut state,
        "alpha",
        Ok(UnloadOutcome::Unloaded {
            target: "alpha".to_owned(),
            snapshot: final_snapshot,
        }),
    );
    assert!(state.active_operation.is_none());
    assert_eq!(state.selected_model().unwrap().id, "alpha");
    assert!(state.status_error.is_none());
    let notice = state.notice.as_ref().unwrap();
    assert_eq!(notice.kind, NoticeKind::Success);
    assert!(
        notice
            .text
            .contains("Entladen bestätigt: alpha ist entladen.")
    );
    let text = render(&mut state, 120, 24);
    assert!(text.contains("Kein Modell geladen"));
    assert!(text.contains("Entladen bestätigt"));
    assert!(text.contains("unloaded"));
}

#[test]
fn unload_not_loaded_result_is_reported_without_change_claim() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Unload, "beta".to_owned());
    finish_unload(
        &mut state,
        "beta",
        Ok(UnloadOutcome::NotLoaded {
            target: "beta".to_owned(),
            snapshot: snapshot_ab(),
        }),
    );
    let notice = &state.notice.as_ref().unwrap().text;
    assert!(notice.contains("beta ist nicht geladen; nichts geändert."));
}

#[test]
fn unload_failure_reports_phase_and_last_confirmed_state() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Unload, "alpha".to_owned());
    state.handle_worker_event(WorkerEvent::OperationPhase {
        kind: OperationKind::Unload,
        target: "alpha".to_owned(),
        phase: Phase::UnloadConfirm,
    });
    finish_unload(
        &mut state,
        "alpha",
        Err(SwitchFailure {
            phase: Phase::UnloadConfirm,
            kind: FailureKind::Unconfirmed,
            detail: "Zustand 'kein Modell aktiv' wurde nicht bestätigt".to_owned(),
            last_confirmed: Some(snapshot_ab()),
        }),
    );
    assert!(state.active_operation.is_none());
    let notice = state.notice.as_ref().unwrap();
    assert_eq!(notice.kind, NoticeKind::Error);
    assert!(notice.text.contains("Fehler in Phase Entladen bestätigen"));
    assert!(notice.text.contains("nicht bestätigt"));
    assert!(
        notice
            .text
            .contains("Zuletzt bestätigter Zustand: Geladen: alpha")
    );
    assert!(state.status_error.is_none());
    assert_eq!(state.snapshot, Some(snapshot_ab()));
}

#[test]
fn unconfirmed_switch_failure_reports_phase_and_last_confirmed_state() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    state.handle_worker_event(WorkerEvent::OperationPhase {
        kind: OperationKind::Switch,
        target: "beta".to_owned(),
        phase: Phase::UnloadConfirm,
    });
    finish_switch(
        &mut state,
        "beta",
        Err(SwitchFailure {
            phase: Phase::UnloadConfirm,
            kind: FailureKind::Unconfirmed,
            detail: "Zustand 'kein Modell aktiv' wurde nicht bestätigt".to_owned(),
            last_confirmed: Some(snapshot_ab()),
        }),
    );
    assert!(state.active_operation.is_none());
    let notice = state.notice.as_ref().unwrap();
    assert_eq!(notice.kind, NoticeKind::Error);
    assert!(notice.text.contains("Fehler in Phase Entladen bestätigen"));
    assert!(notice.text.contains("nicht bestätigt"));
    assert!(
        notice
            .text
            .contains("Zuletzt bestätigter Zustand: Geladen: alpha")
    );
    assert!(state.status_error.is_none());
    assert_eq!(state.snapshot, Some(snapshot_ab()));

    let text = render(&mut state, 160, 30);
    assert!(text.contains("Fehler in Phase Entladen bestätigen"));
    assert!(text.contains("nicht bestätigt"));
    assert!(text.contains("Geladen: alpha"));
}

#[test]
fn switch_failure_without_confirmed_snapshot_marks_status_unknown() {
    let mut state = state_with(snapshot_ab());
    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    finish_switch(
        &mut state,
        "beta",
        Err(SwitchFailure {
            phase: Phase::Preflight,
            kind: FailureKind::StatusUnavailable,
            detail: "Statusabfrage fehlgeschlagen: Verbindungsfehler".to_owned(),
            last_confirmed: None,
        }),
    );
    assert!(state.status_error.is_some());
    let text = render(&mut state, 120, 24);
    assert!(text.contains("Status unbekannt"));
    assert!(text.contains("Fehler in Phase Vorprüfung"));
    assert!(text.contains("keine erfolgreiche Statusabfrage"));
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.confirm.is_none());
}

#[test]
fn confirm_popup_contains_target_action_and_keys() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let text = render(&mut state, 100, 24);
    assert!(text.contains("Bestätigung"));
    assert!(text.contains("Ziel: beta"));
    assert!(text.contains("Zustand: unloaded"));
    assert!(text.contains("Vor dem Laden wird entladen: alpha."));
    assert!(text.contains("y/Enter: Wechsel starten"));
    assert!(text.contains("n/Esc: Abbrechen"));
    assert!(text.contains("Erfolg wird nur bei bestätigtem Endzustand gemeldet."));
}

#[test]
fn confirm_popup_marks_already_loaded_target_as_noop() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let text = render(&mut state, 100, 24);
    assert!(text.contains("Ziel: alpha"));
    assert!(text.contains("Ziel ist bereits geladen; es wird nichts geändert."));
}

#[test]
fn confirm_popup_warns_about_non_loadable_target_state() {
    let snapshot = Snapshot::new(vec![
        entry("geladen", ModelState::Loaded),
        entry("schlaf", ModelState::Sleeping),
    ]);
    let mut state = state_with(snapshot);
    assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let text = render(&mut state, 120, 24);
    assert!(text.contains("Ziel: schlaf"));
    assert!(text.contains("Zielzustand 'sleeping' ist nicht ladbar"));
}

#[test]
fn render_too_small_terminal_shows_hint_instead_of_panicking() {
    let mut state = state_with(snapshot_ab());
    let text = render(&mut state, 40, 8);
    assert!(text.contains("Terminal zu klein"));
    assert!(text.contains("60x22"));
    assert!(text.contains("aktuell 40x8"));
}

#[test]
fn auto_refresh_allowed_only_when_idle_without_dialog_or_switch() {
    let mut state = state_with(snapshot_ab());
    assert!(state.auto_refresh_allowed());
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(!state.auto_refresh_allowed());
    state.confirm = None;
    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    assert!(!state.auto_refresh_allowed());
    state.active_operation = None;
    state.begin_operation(OperationKind::Unload, "alpha".to_owned());
    assert!(!state.auto_refresh_allowed());
    state.active_operation = None;
    state.open_telemetry();
    assert!(!state.auto_refresh_allowed());
    state.close_telemetry();
    let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
    assert!(!state.auto_refresh_allowed());
    state.handle_worker_event(WorkerEvent::Refresh {
        seq,
        result: Ok(snapshot_ab()),
    });
    assert!(state.auto_refresh_allowed());
}

#[test]
fn duplicate_or_outdated_refresh_sequence_is_ignored() {
    let mut state = TuiState::new();
    let first = state.begin_refresh().expect("erster Refresh");
    let second_attempt = state.begin_refresh();
    assert!(second_attempt.is_none());
    state.handle_worker_event(WorkerEvent::Refresh {
        seq: first,
        result: Ok(snapshot_ab()),
    });
    assert!(!state.refreshing);
    assert!(state.snapshot.is_some());
    state.handle_worker_event(WorkerEvent::Refresh {
        seq: first,
        result: Err(BackendError::Transport("verspätet".to_owned())),
    });
    assert!(state.status_error.is_none());
    assert_eq!(state.snapshot, Some(snapshot_ab()));
}

#[test]
fn refresh_worker_sends_snapshot_with_request_sequence() {
    let backend = Arc::new(ScriptedBackend::new(vec![snapshot_ab()]));
    let (sender, receiver) = mpsc::channel();
    spawn_refresh(backend, sender, SwitchOptions::default(), 7).expect("Refresh-Worker");

    let event = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("Refresh-Ereignis");
    match event {
        WorkerEvent::Refresh { seq, result } => {
            assert_eq!(seq, 7);
            assert_eq!(result.expect("Status"), snapshot_ab());
        }
        _ => panic!("unerwartetes Ereignis"),
    }
}

#[test]
fn switch_worker_uses_manager_phases_and_releases_lock_afterwards() {
    let backend = Arc::new(ScriptedBackend::new(vec![
        snapshot_ab(),
        Snapshot::new(vec![
            entry("alpha", ModelState::Unloaded),
            entry("beta", ModelState::Unloaded),
        ]),
        Snapshot::new(vec![
            entry("alpha", ModelState::Unloaded),
            entry("beta", ModelState::Loaded),
        ]),
    ]));
    let directory = TempDir::new().expect("Tempdir");
    let lock = SwitchLock::acquire_in(directory.path()).expect("Sperre");
    let (sender, receiver) = mpsc::channel();
    let options = SwitchOptions {
        wait_timeout: Duration::from_secs(5),
        poll_interval: Duration::from_millis(10),
    };
    spawn_operation(
        OperationKind::Switch,
        backend,
        sender,
        options,
        "beta".to_owned(),
        None,
        Some(lock),
    )
    .expect("Switch-Worker");

    let mut phases = Vec::new();
    let finished = loop {
        match receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("Switch-Ereignis")
        {
            WorkerEvent::OperationPhase {
                kind,
                target,
                phase,
            } => {
                assert_eq!(kind, OperationKind::Switch);
                assert_eq!(target, "beta");
                phases.push(phase);
            }
            WorkerEvent::OperationFinished { target, result, .. } => {
                assert_eq!(target, "beta");
                break result;
            }
            WorkerEvent::Refresh { .. } => panic!("unerwartetes Refresh-Ereignis"),
            WorkerEvent::Telemetry { .. } => panic!("unerwartetes Telemetrie-Ereignis"),
            _ => panic!("unerwartetes HuggingFace-Ereignis"),
        }
    };

    assert_eq!(
        phases,
        vec![
            Phase::Preflight,
            Phase::UnloadRequest,
            Phase::UnloadConfirm,
            Phase::LoadRequest,
            Phase::LoadConfirm,
        ]
    );
    match finished {
        OperationResult::Switch(Ok(SwitchOutcome::Switched { target, .. })) => {
            assert_eq!(target, "beta")
        }
        _ => panic!("unerwartetes Ergebnis"),
    }
    assert!(
        lock_released_soon(directory.path()),
        "Sperre muss nach dem Worker freigegeben sein"
    );
}

#[test]
fn unload_worker_uses_manager_phases_and_releases_lock_afterwards() {
    let backend = Arc::new(ScriptedBackend::new(vec![
        snapshot_ab(),
        Snapshot::new(vec![
            entry("alpha", ModelState::Unloaded),
            entry("beta", ModelState::Unloaded),
        ]),
    ]));
    let directory = TempDir::new().expect("Tempdir");
    let lock = SwitchLock::acquire_in(directory.path()).expect("Sperre");
    let (sender, receiver) = mpsc::channel();
    let options = SwitchOptions {
        wait_timeout: Duration::from_secs(5),
        poll_interval: Duration::from_millis(10),
    };
    spawn_operation(
        OperationKind::Unload,
        backend,
        sender,
        options,
        "alpha".to_owned(),
        None,
        Some(lock),
    )
    .expect("Unload-Worker");

    let mut phases = Vec::new();
    let finished = loop {
        match receiver
            .recv_timeout(Duration::from_secs(5))
            .expect("Unload-Ereignis")
        {
            WorkerEvent::OperationPhase {
                kind,
                target,
                phase,
            } => {
                assert_eq!(kind, OperationKind::Unload);
                assert_eq!(target, "alpha");
                phases.push(phase);
            }
            WorkerEvent::OperationFinished { target, result, .. } => {
                assert_eq!(target, "alpha");
                break result;
            }
            WorkerEvent::Refresh { .. } => panic!("unerwartetes Refresh-Ereignis"),
            WorkerEvent::Telemetry { .. } => panic!("unerwartetes Telemetrie-Ereignis"),
            _ => panic!("unerwartetes HuggingFace-Ereignis"),
        }
    };

    assert_eq!(
        phases,
        vec![Phase::Preflight, Phase::UnloadRequest, Phase::UnloadConfirm,]
    );
    match finished {
        OperationResult::Unload(Ok(UnloadOutcome::Unloaded { target, .. })) => {
            assert_eq!(target, "alpha")
        }
        _ => panic!("unerwartetes Ergebnis"),
    }
    assert!(
        lock_released_soon(directory.path()),
        "Sperre muss nach dem Worker freigegeben sein"
    );
}

#[test]
fn mouse_click_selects_model_and_action_buttons_open_and_resolve_confirmation() {
    let mut state = state_with(snapshot_ab());
    let area = Rect::new(0, 0, 120, 30);
    let _ = render(&mut state, area.width, area.height);
    let layout = UiLayout::compute(area, &state);

    let second_row = layout.models_area.y + 2 + 1;
    let row_click = click(layout.models_area.x + 3, second_row);
    assert_eq!(state.handle_mouse(row_click), UiAction::None);
    assert_eq!(state.focus, Focus::Models);
    assert_eq!(state.selected, 1);
    assert_eq!(state.selected_model_id(), Some("beta"));

    let (load_button, unload_button) = action_button_rects(layout.actions_area);
    assert_eq!(
        state.handle_mouse(click(load_button.x + 2, load_button.y)),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::LoadButton);
    let dialog = state.confirm.as_ref().expect("Wechselbestätigung");
    assert_eq!(dialog.action, OperationKind::Switch);
    assert_eq!(dialog.target, "beta");

    let popup = confirm_popup_area(area);
    let (_, cancel) = popup_button_rects(
        popup,
        OperationKind::Switch.confirm_button_label(),
        CONFIRM_CANCEL_LABEL,
    );
    assert_eq!(click_in(&mut state, cancel), UiAction::None);
    assert!(state.confirm.is_none());

    let first_row = layout.models_area.y + 2;
    assert_eq!(
        state.handle_mouse(click(layout.models_area.x + 2, first_row)),
        UiAction::None
    );
    assert_eq!(state.selected_model_id(), Some("alpha"));

    assert_eq!(
        state.handle_mouse(click(unload_button.x + 2, unload_button.y)),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::UnloadButton);
    let dialog = state.confirm.as_ref().expect("Entladebestätigung");
    assert_eq!(dialog.action, OperationKind::Unload);
    assert_eq!(dialog.target, "alpha");

    let popup = confirm_popup_area(area);
    let (confirm, _) = popup_button_rects(
        popup,
        OperationKind::Unload.confirm_button_label(),
        CONFIRM_CANCEL_LABEL,
    );
    assert_eq!(
        click_in(&mut state, confirm),
        UiAction::StartOperation(OperationKind::Unload, "alpha".to_owned())
    );
    assert!(state.confirm.is_none());
}

#[test]
fn mouse_wheel_scrolls_models_and_parameter_lists() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = write_models_ini(&directory);
    let opencode_path = write_opencode_jsonc(&directory);
    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path), Some(opencode_path));
    let area = Rect::new(0, 0, 140, 30);
    let _ = render(&mut state, area.width, area.height);
    let layout = UiLayout::compute(area, &state);

    let models_point = (layout.models_area.x + 2, layout.models_area.y + 2);
    assert_eq!(
        state.handle_mouse(mouse(
            MouseEventKind::ScrollDown,
            models_point.0,
            models_point.1
        )),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::Models);
    assert_eq!(state.selected, 1);
    assert_eq!(
        state.handle_mouse(mouse(
            MouseEventKind::ScrollUp,
            models_point.0,
            models_point.1
        )),
        UiAction::None
    );
    assert_eq!(state.selected, 0);

    let llama_point = (layout.llama_area.x + 2, layout.llama_area.y + 2);
    assert_eq!(
        state.handle_mouse(mouse(
            MouseEventKind::ScrollDown,
            llama_point.0,
            llama_point.1
        )),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::LlamaParams);
    assert_eq!(state.llama_selected, 1);

    let opencode_point = (layout.opencode_area.x + 2, layout.opencode_area.y + 2);
    assert_eq!(
        state.handle_mouse(mouse(
            MouseEventKind::ScrollDown,
            opencode_point.0,
            opencode_point.1
        )),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::OpencodeParams);
    assert_eq!(state.opencode_selected, 1);
}

#[test]
fn footer_hint_uses_bright_white_text() {
    let mut state = state_with(snapshot_ab());
    let area = Rect::new(0, 0, 120, 30);
    let backend = TestBackend::new(area.width, area.height);
    let mut terminal = Terminal::new(backend).expect("TestBackend-Terminal");
    terminal
        .draw(|frame| draw(frame, &mut state, "http://127.0.0.1:8080"))
        .expect("Zeichnen");
    let buffer = terminal.backend().buffer();
    let layout = UiLayout::compute(area, &state);
    let footer_cell = buffer
        .cell((layout.footer_area.x, layout.footer_area.y))
        .expect("Footer-Zelle");
    assert_eq!(footer_cell.style().fg, Some(Color::Cyan), "Taste betont");
    // „↑/↓/Maus: Modell“
    let effect = buffer
        .cell((layout.footer_area.x + 10, layout.footer_area.y))
        .expect("Footer-Zelle");
    assert_eq!(effect.symbol(), "M");
    assert_eq!(effect.style().fg, Some(Color::White));
    let footer: String = (layout.footer_area.x..layout.footer_area.right())
        .filter_map(|column| buffer.cell((column, layout.footer_area.y)))
        .map(|cell| cell.symbol())
        .collect();
    assert!(footer.contains("Aktualisieren"));
    assert!(footer.contains("Maus"));
}

#[test]
fn scrollbar_appears_only_when_model_list_overflows() {
    let area = Rect::new(0, 0, 120, 24);
    let mut short = state_with(snapshot_ab());
    let buffer = render_buffer(&mut short, area.width, area.height);
    let layout = UiLayout::compute(area, &short);
    let scrollbar_column = layout.models_area.x + layout.models_area.width - 2;
    let short_cell = buffer
        .cell((scrollbar_column, layout.models_area.y + 2))
        .expect("Zelle sollte im Puffer liegen");
    assert_ne!(short_cell.symbol(), "█");
    assert_ne!(short_cell.symbol(), "│");

    let visible = table_visible_rows(layout.models_area);
    let models: Vec<ModelEntry> = (0..visible * 3)
        .map(|index| entry(&format!("modell-{index}"), ModelState::Unloaded))
        .collect();
    let mut long = state_with(Snapshot::new(models));
    let buffer = render_buffer(&mut long, area.width, area.height);
    let layout = UiLayout::compute(area, &long);
    let scrollbar_column = layout.models_area.x + layout.models_area.width - 2;
    let thumb = buffer
        .cell((scrollbar_column, layout.models_area.y + 2))
        .expect("Zelle sollte im Puffer liegen");
    assert_eq!(thumb.symbol(), "█");
    assert_eq!(thumb.style().fg, Some(Color::White));
    let last_data_row = layout.models_area.y + 2 + visible as u16 - 1;
    let track = buffer
        .cell((scrollbar_column, last_data_row))
        .expect("Zelle sollte im Puffer liegen");
    assert_eq!(track.symbol(), "│");
    assert_eq!(track.style().fg, Some(Color::Gray));

    assert_eq!(long.handle_key(key(KeyCode::End)), UiAction::None);
    let _ = render_buffer(&mut long, area.width, area.height);
    assert!(long.table_state.offset() > 0);
}

#[test]
fn scrollbar_appears_when_parameter_lists_overflow() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    let mut ini = String::from("[alpha]\n");
    for index in 0..20 {
        ini.push_str(&format!("top-{index} = {index}\n"));
    }
    fs::write(&models_path, ini).expect("models.ini schreiben");
    let opencode_path = directory.path().join("opencode.jsonc");
    let mut json = String::from(
        "{\n  \"providers\": {\n    \"DeepThought\": {\n      \"models\": {\n        \"alpha\": {\n",
    );
    for index in 0..20 {
        json.push_str(&format!("          \"limit-{index}\": {index},\n"));
    }
    json.push_str("          \"name\": \"Alpha\"\n        }\n      }\n    }\n  }\n}\n");
    fs::write(&opencode_path, json).expect("opencode.jsonc schreiben");

    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path), Some(opencode_path));
    let area = Rect::new(0, 0, 120, 30);
    let buffer = render_buffer(&mut state, area.width, area.height);
    let layout = UiLayout::compute(area, &state);
    assert!(state.llama_entries().len() > table_visible_rows(layout.llama_area));
    assert!(state.opencode_entries().len() > table_visible_rows(layout.opencode_area));

    for area in [layout.llama_area, layout.opencode_area] {
        let scrollbar_column = area.x + area.width - 2;
        let cell = buffer
            .cell((scrollbar_column, area.y + 2))
            .expect("Zelle sollte im Puffer liegen");
        assert_eq!(cell.symbol(), "█");
        assert_eq!(cell.style().fg, Some(Color::White));
    }
}

#[test]
fn scrollbar_can_be_clicked_and_dragged_with_mouse() {
    let area = Rect::new(0, 0, 120, 24);
    let mut probe = state_with(snapshot_ab());
    let _ = render_buffer(&mut probe, area.width, area.height);
    let layout = UiLayout::compute(area, &probe);
    let visible = table_visible_rows(layout.models_area);
    let total = visible * 3;
    let models: Vec<ModelEntry> = (0..total)
        .map(|index| entry(&format!("modell-{index}"), ModelState::Unloaded))
        .collect();
    let mut state = state_with(Snapshot::new(models));
    let _ = render_buffer(&mut state, area.width, area.height);
    let layout = UiLayout::compute(area, &state);
    let scrollbar = scrollbar_area_for_list(layout.models_area, total)
        .expect("Scrollbar bei Überlauf erwartet");
    let bottom_row = scrollbar.y + scrollbar.height - 1;

    assert_eq!(
        state.handle_mouse(click(scrollbar.x, bottom_row)),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::Models);
    assert_eq!(state.table_state.offset(), total - visible);
    assert_eq!(state.selected, total - visible);
    assert!(state.scrollbar_drag.is_some());

    assert_eq!(
        state.handle_mouse(mouse(
            MouseEventKind::Drag(MouseButton::Left),
            scrollbar.x,
            scrollbar.y,
        )),
        UiAction::None
    );
    assert_eq!(state.table_state.offset(), 0);
    assert_eq!(state.selected, visible - 1);

    assert_eq!(
        state.handle_mouse(mouse(
            MouseEventKind::Up(MouseButton::Left),
            scrollbar.x,
            scrollbar.y,
        )),
        UiAction::None
    );
    assert!(state.scrollbar_drag.is_none());
    assert_eq!(
        state.handle_mouse(mouse(
            MouseEventKind::Drag(MouseButton::Left),
            scrollbar.x,
            bottom_row,
        )),
        UiAction::None
    );
    assert_eq!(state.table_state.offset(), 0);
}

#[test]
fn parameter_scrollbars_react_to_mouse_clicks() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    let mut ini = String::from("[alpha]\n");
    for index in 0..20 {
        ini.push_str(&format!("top-{index} = {index}\n"));
    }
    fs::write(&models_path, ini).expect("models.ini schreiben");
    let opencode_path = directory.path().join("opencode.jsonc");
    let mut json = String::from(
        "{\n  \"providers\": {\n    \"DeepThought\": {\n      \"models\": {\n        \"alpha\": {\n",
    );
    for index in 0..20 {
        json.push_str(&format!("          \"limit-{index}\": {index},\n"));
    }
    json.push_str("          \"name\": \"Alpha\"\n        }\n      }\n    }\n  }\n}\n");
    fs::write(&opencode_path, json).expect("opencode.jsonc schreiben");

    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path), Some(opencode_path));
    let area = Rect::new(0, 0, 120, 30);
    let _ = render_buffer(&mut state, area.width, area.height);
    let layout = UiLayout::compute(area, &state);

    let llama_total = state.llama_entries().len();
    let llama_scrollbar =
        scrollbar_area_for_list(layout.llama_area, llama_total).expect("llama-Scrollbar erwartet");
    let llama_bottom = llama_scrollbar.y + llama_scrollbar.height - 1;
    assert_eq!(
        state.handle_mouse(click(llama_scrollbar.x, llama_bottom)),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::LlamaParams);
    let llama_visible = table_visible_rows(layout.llama_area);
    assert_eq!(
        state.llama_table_state.offset(),
        llama_total - llama_visible
    );
    assert_eq!(state.llama_selected, llama_total - llama_visible);

    let opencode_total = state.opencode_entries().len();
    let opencode_scrollbar = scrollbar_area_for_list(layout.opencode_area, opencode_total)
        .expect("OpenCode-Scrollbar erwartet");
    let opencode_bottom = opencode_scrollbar.y + opencode_scrollbar.height - 1;
    assert_eq!(
        state.handle_mouse(click(opencode_scrollbar.x, opencode_bottom)),
        UiAction::None
    );
    assert_eq!(state.focus, Focus::OpencodeParams);
    let opencode_visible = table_visible_rows(layout.opencode_area);
    assert_eq!(
        state.opencode_table_state.offset(),
        opencode_total - opencode_visible
    );
    assert_eq!(state.opencode_selected, opencode_total - opencode_visible);
}

#[test]
fn notices_are_coloured_by_kind() {
    let mut state = state_with(snapshot_ab());
    for (notice, expected) in [
        (Notice::error("Meldungstext"), Color::Red),
        (Notice::success("Meldungstext"), Color::Green),
    ] {
        state.notice = Some(notice);
        let area = Rect::new(0, 0, 100, 30);
        let buffer = render_buffer(&mut state, area.width, area.height);
        let text = UiLayout::compute(area, &state).notice_area;
        // Nach dem Zeichen für die Art der Meldung.
        let cell = buffer.cell((text.x + 2, text.y)).expect("Meldungszeile");
        assert_eq!(cell.symbol(), "M");
        assert_eq!(cell.style().fg, Some(expected));
    }
}

fn reload_finished(result: Result<ReloadOutcome, SwitchFailure>) -> WorkerEvent {
    WorkerEvent::OperationFinished {
        kind: OperationKind::Reload,
        target: RELOAD_TARGET.to_owned(),
        result: OperationResult::Reload(result),
    }
}

#[test]
fn reload_extends_the_notice_and_selects_the_new_model() {
    let mut state = state_with(snapshot_ab());
    state.notice = Some(Notice::success("Download fertig."));
    state.request_reload(Some(ReloadExpectation::Listed("neu".to_owned())));
    assert!(state.reload.as_ref().is_some_and(|request| request.due));
    state.begin_operation(OperationKind::Reload, RELOAD_TARGET.to_owned());
    assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::None);
    assert!(render(&mut state, 100, 30).contains("Neueinlesen läuft: models.ini"));

    state.handle_worker_event(reload_finished(Ok(ReloadOutcome {
        snapshot: Snapshot::new(vec![
            entry("alpha", ModelState::Unloaded),
            entry("neu", ModelState::Unloaded),
        ]),
        unloaded: vec!["alpha".to_owned()],
    })));
    assert!(state.reload.is_none() && !state.input_blocked());
    assert_eq!(state.selected_model_id(), Some("neu"));
    let notice = state.notice.as_ref().expect("Meldung");
    assert_eq!(notice.kind, NoticeKind::Success);
    assert!(notice.text.starts_with("Download fertig. Modellliste"));
    assert!(notice.text.contains("entladen: alpha"), "{}", notice.text);
}

#[test]
fn failed_reload_keeps_the_first_message_and_waits_for_refresh_key() {
    let mut state = state_with(snapshot_ab());
    assert!(!state.retry_reload());
    state.notice = Some(Notice::success("Gespeichert."));
    state.request_reload(Some(ReloadExpectation::Removed("weg".to_owned())));
    state.begin_operation(OperationKind::Reload, RELOAD_TARGET.to_owned());
    state.handle_worker_event(reload_finished(Err(SwitchFailure {
        phase: Phase::ReloadRequest,
        kind: crate::app::FailureKind::RequestFailed,
        detail: "HTTP 500: kaputt".to_owned(),
        last_confirmed: Some(snapshot_ab()),
    })));
    let notice = state.notice.as_ref().expect("Meldung");
    assert_eq!(notice.kind, NoticeKind::Error);
    assert!(notice.text.starts_with("Gespeichert. "));
    assert!(notice.text.contains("HTTP 500: kaputt") && notice.text.contains("r versucht"));
    assert!(state.status_error.is_none());
    assert!(state.reload.as_ref().is_some_and(|request| !request.due));

    // Eine weitere Änderung ohne eigene Erwartung behält die offene.
    state.request_reload(None);
    assert_eq!(
        state.reload,
        Some(ReloadRequest {
            expected: Some(ReloadExpectation::Removed("weg".to_owned())),
            due: true,
        })
    );
}

fn state_with_live_values() -> TuiState {
    let mut state = state_with(snapshot_ab());
    let seq = state.begin_telemetry_refresh().expect("Messwerte abrufbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(crate::tui::telemetry::tests::telemetry_sample())),
    });
    const GIB: u64 = 1024 * 1024 * 1024;
    let need = |gib: u64, with_context| hf::VramNeed {
        file_bytes: gib * GIB,
        required_bytes: (gib + 2) * GIB,
        with_context,
    };
    state.config.needs = ModelNeeds::from([
        ("alpha".to_owned(), need(2, true)),
        ("beta".to_owned(), need(10, false)),
    ]);
    state
}

#[test]
fn live_values_and_vram_needs_are_shown_next_to_the_models() {
    let mut state = state_with_live_values();
    let text = render(&mut state, 130, 38);
    // GPU der Probe: 4 von 8 GiB belegt.
    for expected in [
        "Durchsatz",
        "arbeitet",
        "25 %",
        "45 °C · 50 W",
        "12 %",
        "RAM 8.0 / 16.0 GiB",
        "4.0 / 8.0 GiB",
        "2.00 GiB",
        " 50 %",
        "≥150 %",
        "passt in die GPU",
        "läuft seit 1m 05s",
    ] {
        assert!(text.contains(expected), "{expected} fehlt:\n{text}");
    }
    state.handle_key(key(KeyCode::Down));
    assert!(render(&mut state, 130, 38).contains("passt nicht ganz in die GPU"));

    let seq = state.begin_telemetry_refresh().expect("Messwerte abrufbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Err(BackendError::Transport("weg".to_owned())),
    });
    assert!(render(&mut state, 130, 38).contains("GPU (veraltet)"));
}

#[test]
fn long_ids_keep_their_place_before_size_columns() {
    let id = "Ein-sehr-langer-Modellname-30B-A3B-Instruct-Q3_K_M";
    let mut state = state_with_live_values();
    state.accept_snapshot(Snapshot::new(vec![entry(id, ModelState::Unloaded)]));
    let need = state.config.needs["beta"];
    state.config.needs.insert(id.to_owned(), need);
    let text = render(&mut state, 140, 38);
    assert!(text.contains(id), "{text}");
    assert!(!text.contains("Größe"), "{text}");
}

#[test]
fn live_strip_yields_to_long_notices_and_small_terminals() {
    let mut state = state_with_live_values();
    let height = |state: &TuiState, height| {
        let layout = UiLayout::compute(Rect::new(0, 0, 80, height), state);
        (layout.live_area.height, layout.notice_area.height)
    };
    assert_eq!(height(&state, 40), (9, 1));
    assert!(height(&state, MIN_HEIGHT).0 >= 3);
    state.notice = Some(Notice::error("Wort ".repeat(100)));
    let (live, notice) = height(&state, MIN_HEIGHT);
    assert_eq!(live, 0);
    assert!(notice >= 4);
    for (width, height) in [(MIN_WIDTH, MIN_HEIGHT), (80, 24), (200, 60)] {
        for depth in [theme::ColorDepth::Indexed, theme::ColorDepth::True] {
            state.colors = depth;
            render(&mut state, width, height);
        }
    }
}
