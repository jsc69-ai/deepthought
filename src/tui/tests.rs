use super::*;
use crate::app::FailureKind;
use crate::hf::RemoteFile;
use crate::telemetry::{
    HostTelemetry, MemoryTelemetry, ModelTelemetry, RouterMetrics, SlotTelemetry, TelemetryBackend,
};
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use std::fs;
use std::sync::mpsc;
use tempfile::TempDir;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn click(column: u16, row: u16) -> MouseEvent {
    mouse(MouseEventKind::Down(MouseButton::Left), column, row)
}

fn click_in(state: &mut TuiState, rect: Rect) -> UiAction {
    assert!(
        rect.width > 0 && rect.height > 0,
        "Klickfläche muss sichtbar sein"
    );
    let column = rect.x + rect.width / 2;
    let row = rect.y + rect.height / 2;
    state.handle_mouse(click(column, row))
}

fn entry(id: &str, state: ModelState) -> ModelEntry {
    ModelEntry {
        id: id.to_owned(),
        aliases: Vec::new(),
        state,
        failed: false,
        exit_code: None,
    }
}

fn telemetry_sample() -> TelemetrySnapshot {
    TelemetrySnapshot {
        observed_at_unix: 100,
        model: ModelTelemetry::Model {
            id: "alpha".to_owned(),
            state: ModelState::Loaded,
            runtime_seconds: Some(65),
            metrics: Ok(Box::new(RouterMetrics {
                prompt_tokens_per_second: Some(123.5),
                predicted_tokens_per_second: Some(45.25),
                prompt_tokens_total: Some(1000),
                predicted_tokens_total: Some(500),
                prompt_seconds_total: Some(8.0),
                predicted_seconds_total: Some(10.0),
                requests_processing: Some(1),
                requests_deferred: Some(0),
                ..RouterMetrics::default()
            })),
            slots: Ok(vec![SlotTelemetry {
                id: 0,
                n_ctx: Some(32768),
                is_processing: true,
                n_prompt_tokens: Some(1200),
                n_prompt_tokens_processed: Some(1000),
                n_prompt_tokens_cache: Some(200),
                n_decoded: Some(55),
            }]),
        },
        host: HostTelemetry {
            cpu_name: Some("Test-CPU".to_owned()),
            cpu_percent: Some(12.5),
            cpu_threads: (0..44)
                .map(|index| Some((index as f64 * 7.0) % 100.0))
                .collect(),
            memory: Some(MemoryTelemetry {
                used_bytes: 8 * 1024 * 1024 * 1024,
                total_bytes: 16 * 1024 * 1024 * 1024,
            }),
            gpu: Some(crate::telemetry::GpuTelemetry {
                name: "Test-GPU".to_owned(),
                utilization_percent: Some(25.0),
                memory_used_bytes: Some(4 * 1024 * 1024 * 1024),
                memory_total_bytes: Some(8 * 1024 * 1024 * 1024),
                temperature_c: Some(45.0),
                power_draw_w: Some(50.0),
                power_limit_w: Some(250.0),
                graphics_clock_mhz: Some(1500.0),
            }),
            ..HostTelemetry::default()
        },
    }
}

struct FakeHostProbe {
    value: HostTelemetry,
}

impl HostProbe for FakeHostProbe {
    fn sample(&mut self) -> HostTelemetry {
        self.value.clone()
    }
}

fn snapshot_ab() -> Snapshot {
    Snapshot::new(vec![
        ModelEntry {
            aliases: vec!["alpha-alias".to_owned()],
            ..entry("alpha", ModelState::Loaded)
        },
        entry("beta", ModelState::Unloaded),
    ])
}

fn state_with(snapshot: Snapshot) -> TuiState {
    let mut state = TuiState::new();
    let seq = state.begin_refresh().expect("Refresh sollte startbar sein");
    state.handle_worker_event(WorkerEvent::Refresh {
        seq,
        result: Ok(snapshot),
    });
    state
}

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

fn render_buffer(state: &mut TuiState, width: u16, height: u16) -> ratatui::buffer::Buffer {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("TestBackend-Terminal");
    terminal
        .draw(|frame| draw(frame, state, "http://127.0.0.1:8080"))
        .expect("Zeichnen sollte klappen")
        .buffer
        .clone()
}

fn render(state: &mut TuiState, width: u16, height: u16) -> String {
    let buffer = render_buffer(state, width, height);
    let mut text = String::new();
    for row in 0..buffer.area.height {
        for column in 0..buffer.area.width {
            let cell = buffer
                .cell((column, row))
                .expect("Zelle sollte im Puffer liegen");
            text.push_str(cell.symbol());
        }
        text.push('\n');
    }
    text
}

fn write_models_ini(directory: &TempDir) -> PathBuf {
    let path = directory.path().join("models.ini");
    fs::write(
        &path,
        "[*]\nctx-size = 65536\napi-key = synthetisches-ini-geheimnis\n\n[alpha]\ntemp = 0.7\ntop-p = 0.95\n",
    )
    .expect("models.ini schreiben");
    path
}

fn write_opencode_jsonc(directory: &TempDir) -> PathBuf {
    let path = directory.path().join("opencode.jsonc");
    fs::write(
        &path,
        r#"{
  // bleibt erhalten
  "providers": {
"DeepThought": {
  "models": {
    "alpha": {
      "name": "Alpha (lokal)",
      "limit": { "context": 32768, "output": 4096 },
      "apiKey": "synthetisches-json-geheimnis"
    },
    "beta": {
      "name": "Beta (lokal)"
    }
  }
}
  }
}
"#,
    )
    .expect("opencode.jsonc schreiben");
    path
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
fn merged_view_shows_selected_model_params_masked_and_refuses_sensitive_edit() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = write_models_ini(&directory);
    let opencode_path = write_opencode_jsonc(&directory);
    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path), Some(opencode_path));

    let text = render(&mut state, 140, 30);
    assert!(text.contains("Info · alpha"));
    assert!(text.contains("[*] ctx-size"));
    assert!(text.contains("65536"));
    assert!(text.contains("temp"));
    assert!(text.contains("0.7"));
    assert!(text.contains("name"));
    assert!(text.contains("Alpha (lokal)"));
    assert!(text.contains("limit/context"));
    assert!(text.contains("32768"));
    assert!(text.contains("limit/output"));
    assert!(text.contains("4096"));
    assert!(text.contains("<redacted>"));
    assert!(!text.contains("synthetisches-ini-geheimnis"));
    assert!(!text.contains("synthetisches-json-geheimnis"));
    assert!(!text.contains("/providers/DeepThought/models/alpha/name"));
    assert!(!text.contains("Beta (lokal)"));

    // Fokus auf llama-Parameter: Einträge sind ctx-size, api-key, temp, top-p.
    for _ in 0..3 {
        state.handle_key(key(KeyCode::Tab));
    }
    assert_eq!(state.focus, Focus::LlamaParams);
    assert_eq!(state.handle_key(key(KeyCode::Down)), UiAction::None);
    assert_eq!(state.llama_selected, 1);
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(
        state.edit.is_none(),
        "sensible Werte sind nicht bearbeitbar"
    );
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("nicht bearbeitet"))
    );

    // Fokus auf OpenCode-Parameter: apiKey (Index 3) ist ebenfalls geschützt.
    state.handle_key(key(KeyCode::Tab));
    assert_eq!(state.focus, Focus::OpencodeParams);
    for _ in 0..3 {
        state.handle_key(key(KeyCode::Down));
    }
    assert_eq!(state.opencode_selected, 3);
    state.handle_key(key(KeyCode::Char('e')));
    assert!(state.edit.is_none());
}

#[test]
fn models_without_params_show_hint() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    fs::write(&models_path, "[beta]\nx = 1\n").expect("models.ini schreiben");
    let opencode_path = directory.path().join("opencode.jsonc");
    fs::write(
        &opencode_path,
        r#"{"providers":{"DeepThought":{"models":{"beta":{"name":"Beta"}}}}}"#,
    )
    .expect("opencode.jsonc schreiben");
    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path), Some(opencode_path));

    let text = render(&mut state, 120, 24);
    assert!(
        text.matches("Keine Parameter für dieses Modell.").count() >= 2,
        "Text: {text}"
    );
    assert!(!text.contains("Beta"));

    state.handle_key(key(KeyCode::Down));
    let text = render(&mut state, 120, 24);
    assert!(text.contains("x"));
    assert!(text.contains("Beta"));
}

#[test]
fn config_edit_requires_confirmation_and_writes_only_after_it() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path.clone()), None);
    state.focus = Focus::LlamaParams;

    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.edit.is_some());
    for _ in 0..4 {
        state.handle_key(key(KeyCode::Backspace));
    }
    for character in "8192".chars() {
        state.handle_key(key(KeyCode::Char(character)));
    }
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.config_confirm.is_some());
    assert_eq!(
        fs::read_to_string(&models_path).unwrap(),
        "[alpha]\nc = 4096\n",
        "vor der Bestätigung darf nichts geschrieben werden"
    );

    let action = state.handle_key(key(KeyCode::Char('y')));
    let UiAction::SaveConfig(edit) = action else {
        panic!("Speichern erwartet, erhalten: {action:?}");
    };
    state.save_config_edit(edit);
    assert_eq!(
        fs::read_to_string(&models_path).unwrap(),
        "[alpha]\nc = 8192\n"
    );
    assert!(state.edit.is_none());
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.kind == NoticeKind::Success)
    );
}

#[test]
fn config_edit_works_for_opencode_param_pointer() {
    let directory = TempDir::new().expect("Tempdir");
    let opencode_path = write_opencode_jsonc(&directory);
    let mut state = state_with(snapshot_ab());
    state.configure_files(None, Some(opencode_path.clone()));
    state.focus = Focus::OpencodeParams;
    assert_eq!(state.opencode_selected, 0);

    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let edit = state.edit.as_ref().expect("Eingabedialog");
    assert_eq!(
        edit.entry.label(),
        "/providers/DeepThought/models/alpha/name"
    );
    for _ in 0.."Alpha (lokal)".len() {
        state.handle_key(key(KeyCode::Backspace));
    }
    for character in "Alpha neu".chars() {
        state.handle_key(key(KeyCode::Char(character)));
    }
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    let UiAction::SaveConfig(edit) = state.handle_key(key(KeyCode::Char('y'))) else {
        panic!("Speichern erwartet");
    };
    state.save_config_edit(edit);
    let updated = fs::read_to_string(&opencode_path).unwrap();
    assert!(updated.contains("// bleibt erhalten"));
    assert!(updated.contains("\"name\": \"Alpha neu\""));
    assert!(updated.contains("\"apiKey\": \"synthetisches-json-geheimnis\""));
}

#[test]
fn config_edit_refuses_when_file_changed_externally() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path.clone()), None);
    state.focus = Focus::LlamaParams;
    state.handle_key(key(KeyCode::Enter));
    state.handle_key(key(KeyCode::Char('9')));
    state.handle_key(key(KeyCode::Enter));
    let UiAction::SaveConfig(edit) = state.handle_key(key(KeyCode::Char('y'))) else {
        panic!("Speichern erwartet");
    };

    fs::write(&models_path, "[alpha]\nc = 1\n").expect("Externe Änderung");
    state.save_config_edit(edit);
    assert_eq!(
        fs::read_to_string(&models_path).unwrap(),
        "[alpha]\nc = 1\n"
    );
    assert!(state.edit.is_some());
    let error = state
        .edit
        .as_ref()
        .unwrap()
        .error
        .clone()
        .unwrap_or_default();
    assert!(error.contains("extern geändert"));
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

struct ScriptedBackend {
    snapshots: std::sync::Mutex<std::collections::VecDeque<Snapshot>>,
    last: std::sync::Mutex<Snapshot>,
}

impl ScriptedBackend {
    fn new(snapshots: Vec<Snapshot>) -> Self {
        let last = snapshots.last().cloned().expect("mindestens ein Snapshot");
        Self {
            snapshots: std::sync::Mutex::new(snapshots.into()),
            last: std::sync::Mutex::new(last),
        }
    }
}

impl RouterBackend for ScriptedBackend {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
        let mut snapshots = self.snapshots.lock().expect("Snapshots");
        if let Some(next) = snapshots.pop_front() {
            *self.last.lock().expect("letzter Snapshot") = next.clone();
            Ok(next)
        } else {
            Ok(self.last.lock().expect("letzter Snapshot").clone())
        }
    }

    fn load_model(&self, _model_id: &str) -> Result<(), BackendError> {
        Ok(())
    }

    fn unload_model(&self, _model_id: &str) -> Result<(), BackendError> {
        Ok(())
    }
}

impl TelemetryBackend for ScriptedBackend {
    fn fetch_router_metrics(&self, _model_id: &str) -> Result<RouterMetrics, BackendError> {
        Ok(RouterMetrics::default())
    }

    fn fetch_slots(&self, _model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
        Ok(Vec::new())
    }
}

#[test]
fn telemetry_dashboard_renders_at_minimum_size() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 60, 34);
    assert!(text.contains("Modell / Router"));
    assert!(text.contains("alpha [loaded]"));
    assert!(text.contains("Test-CPU"));
    assert!(!text.contains("Host"));
    assert!(text.contains("CPU"));
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T00"));
    assert!(text.contains("T43"));
    let thread_line = text
        .lines()
        .find(|line| line.contains("T43"))
        .expect("Thread-Zeile");
    assert!(thread_line.contains('%'), "Thread-Zeile zeigt Prozentwert");
    assert!(text.contains("GPU"));
    assert!(text.contains("Slots"));
    assert!(text.contains("1-s-Aktualisierung"));
    assert!(text.contains("Esc/t"));
    assert!(text.contains("q"));
}

#[test]
fn telemetry_wide_layout_uses_equal_columns_and_requested_order() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 120, 40);
    let lines: Vec<&str> = text.lines().collect();
    let position = |needle: &str| {
        let row = lines
            .iter()
            .position(|line| line.contains(needle))
            .unwrap_or_else(|| panic!("{needle} fehlt"));
        let byte = lines[row].find(needle).expect("Spalte");
        (lines[row][..byte].chars().count(), row)
    };
    let router = position("Modell / Router");
    let gpu = position("GPU");
    let slots = position("Slots");
    let cpu = position("CPU ");
    let cpu_name = position("Test-CPU");
    let threads = position("CPU-Threads");

    assert!(router.0 < 10);
    assert_eq!(
        cpu.0 - router.0,
        60,
        "rechte Spalte beginnt bei der halben Breite"
    );
    assert_eq!(router.1, cpu.1, "obere Panels beginnen in derselben Zeile");
    assert_eq!(cpu_name.1, cpu.1 + 1, "CPU-Name ist die erste Zeile");
    assert!(cpu_name.0 >= 60, "CPU-Name steht im rechten Panel");
    assert!(gpu.1 > router.1, "GPU steht unter Modell/Router");
    assert!(
        slots.0 < 10 && slots.1 > gpu.1,
        "Slots stehen links unter GPU"
    );
    assert!(threads.1 > cpu.1, "CPU-Threads stehen unter CPU");
    assert!(text.contains("Prompt tok/s"), "Prompt-Sparkline benannt");
    assert!(
        text.contains("Generierung tok/s"),
        "Generierungs-Sparkline benannt"
    );
}

#[test]
fn gpu_metrics_fit_one_line_with_full_labels_when_space_allows() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let wide = render(&mut state, 140, 40);
    let wide_line = wide
        .lines()
        .find(|line| line.contains("Temperatur"))
        .expect("ausgeschriebene Temperatur");
    assert!(wide_line.contains("Temperatur"));
    assert!(wide_line.contains("Leistung"));
    assert!(wide_line.contains("Takt"));
    assert!(wide_line.contains("45.0 °C"));
    assert!(wide_line.contains("50.0 / 250.0 W"));
    assert!(wide_line.contains("1500 MHz"));

    let narrow = render(&mut state, 100, 40);
    assert!(!narrow.contains("Temperatur"));
    let narrow_line = narrow
        .lines()
        .find(|line| line.contains("Temp."))
        .expect("abgekürzte Temperatur");
    assert!(narrow_line.contains("Leist."));
    assert!(narrow_line.contains("Takt"));
    assert!(narrow_line.contains("45.0 °C"));
}

#[test]
fn slot_line_fits_half_width_column_without_separator_dot() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 100, 40);
    let line = text
        .lines()
        .find(|line| line.contains("Slot 0"))
        .expect("Slot-Zeile");
    let left: String = line.chars().take(50).collect();
    assert!(left.contains("Slot 0"));
    assert!(left.contains("1200/32768"));
    assert!(left.contains("Gen. 55"));
    assert!(!left.contains('·'), "kein Trennpunkt vor Gen.: {left:?}");
}

#[test]
fn telemetry_host_panel_grows_with_terminal_height() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    let threads_row = |state: &mut TuiState, height: u16| {
        render(state, 120, height)
            .lines()
            .position(|line| line.contains("CPU-Threads"))
            .expect("CPU-Threads sichtbar")
    };
    let small = threads_row(&mut state, 40);
    let large = threads_row(&mut state, 56);
    assert!(
        large > small + 4,
        "CPU-Panel wächst mit der Terminalhöhe: {small} -> {large}"
    );
}

#[test]
fn telemetry_minimum_size_uses_compact_panels_without_sparklines() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 60, 34);
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T43"));
    assert!(!text.contains("Prompt tok/s"));
    assert!(!text.contains("Generierung tok/s"));
}

#[test]
fn telemetry_narrow_layout_shows_sparklines_when_height_allows() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });

    let text = render(&mut state, 60, 48);
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T43"));
    assert!(text.contains("Prompt tok/s"));
    assert!(text.contains("Generierung tok/s"));
}

#[test]
fn gpu_sparkline_fills_available_height() {
    assert_eq!(gpu_sparkline_height(24), 20);
    assert_eq!(gpu_sparkline_height(20), 16);
    assert_eq!(gpu_sparkline_height(12), 8);
    assert_eq!(gpu_sparkline_height(6), 2);
    assert_eq!(gpu_sparkline_height(5), 1);
    assert_eq!(gpu_sparkline_height(4), 0);
}

#[test]
fn cpu_sparkline_fills_available_height() {
    assert_eq!(host_sparkline_height(24, false), 19);
    assert_eq!(host_sparkline_height(24, true), 18);
    assert_eq!(host_sparkline_height(8, false), 3);
    assert_eq!(host_sparkline_height(8, true), 2);
    assert_eq!(host_sparkline_height(6, false), 1);
    assert_eq!(host_sparkline_height(5, false), 0);
    assert_eq!(host_sparkline_height(6, true), 0);
}

#[test]
fn narrow_panel_heights_prefer_full_then_compact_then_shrink_router() {
    let sample = telemetry_sample();
    assert_eq!(host_full_height(&sample), 8);
    assert_eq!(narrow_panel_heights(31, &sample), (9, 14, 8));
    assert_eq!(narrow_panel_heights(30, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(29, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(28, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(20, &sample), (7, 6, 7));
    assert_eq!(narrow_panel_heights(19, &sample), (6, 6, 7));
    assert_eq!(narrow_panel_heights(18, &sample), (5, 6, 7));
    assert_eq!(narrow_panel_heights(17, &sample), (5, 6, 6));
}

#[test]
fn sparkline_ceiling_scales_to_visible_values_with_floor() {
    assert_eq!(sparkline_ceiling(&[Some(2), Some(7), None], 1), 7);
    assert_eq!(sparkline_ceiling(&[Some(0), None], 1), 1);
    assert_eq!(sparkline_ceiling(&[], 5), 5);
    assert_eq!(sparkline_ceiling(&[Some(3)], 10), 10);
    assert_eq!(
        sparkline_ceiling(&[Some(87)], PERCENT_SPARKLINE_MAX),
        100,
        "Prozent-Sparklines bleiben auf 0–100 skaliert"
    );
}

#[test]
fn thread_grid_uses_wider_bars_when_height_allows() {
    let layout = cpu_thread_grid_layout(58, 15, 44);
    assert_eq!(layout.rows, 15);
    assert_eq!(layout.columns, 3);
    assert!(layout.bar_width >= 8, "Balken werden breiter: {layout:?}");
    assert_eq!(min_thread_panel_height(58, 44), 11);
}

#[test]
fn wide_threads_panel_leaves_remaining_height_for_cpu_sparklines() {
    assert_eq!(wide_threads_panel_height(58, 44, 35, 8), 17);
    assert_eq!(wide_threads_panel_height(58, 44, 55, 8), 17);
    assert_eq!(wide_threads_panel_height(98, 44, 35, 8), 11);
    assert_eq!(wide_threads_panel_height(48, 44, 27, 8), 19);
}

#[test]
fn telemetry_view_asks_for_larger_terminal_below_minimum_height() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let text = render(&mut state, 60, 22);
    assert!(text.contains("Terminal zu klein für Telemetrie"));
    assert!(text.contains("60x34"));
}

#[test]
fn telemetry_history_tracks_rounded_values_and_resets_on_open() {
    let mut state = TuiState::new();
    state.open_telemetry();
    let mut sample = telemetry_sample();
    sample.host.gpu = Some(crate::telemetry::GpuTelemetry {
        name: "Test-GPU".to_owned(),
        utilization_percent: Some(76.0),
        memory_used_bytes: Some(9 * 1024 * 1024 * 1024),
        memory_total_bytes: Some(11 * 1024 * 1024 * 1024),
        temperature_c: None,
        power_draw_w: None,
        power_limit_w: None,
        graphics_clock_mhz: None,
    });
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(sample.clone())),
    });
    assert_eq!(state.telemetry_cpu_history, vec![Some(13)]);
    assert_eq!(state.telemetry_gpu_history, vec![Some(76)]);
    assert_eq!(state.telemetry_prompt_history, vec![None]);
    assert_eq!(state.telemetry_gen_history, vec![None]);

    let mut advanced = sample.clone();
    if let ModelTelemetry::Model {
        metrics: Ok(metrics),
        ..
    } = &mut advanced.model
    {
        metrics.prompt_tokens_total = Some(1080);
        metrics.prompt_seconds_total = Some(8.5);
        metrics.predicted_tokens_total = Some(530);
        metrics.predicted_seconds_total = Some(10.4);
    }
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(advanced.clone())),
    });
    assert_eq!(state.telemetry_prompt_history, vec![None, Some(160)]);
    assert_eq!(state.telemetry_gen_history, vec![None, Some(75)]);

    for _ in 0..70 {
        let seq = state
            .begin_telemetry_refresh()
            .expect("Telemetrie startbar");
        state.handle_worker_event(WorkerEvent::Telemetry {
            seq,
            result: Ok(Box::new(advanced.clone())),
        });
    }
    assert_eq!(state.telemetry_cpu_history.len(), TELEMETRY_HISTORY_LEN);
    assert_eq!(state.telemetry_gen_history.len(), TELEMETRY_HISTORY_LEN);

    state.close_telemetry();
    state.open_telemetry();
    assert!(state.telemetry_cpu_history.is_empty());
    assert!(state.telemetry_gpu_history.is_empty());
    assert!(state.telemetry_prompt_history.is_empty());
    assert!(state.telemetry_gen_history.is_empty());
}

#[test]
fn interval_throughput_uses_counter_deltas_and_ignores_resets() {
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(160), Some(2.5)),
        Some(120.0)
    );
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(100), Some(2.0)),
        None
    );
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(90), Some(2.5)),
        None
    );
    assert_eq!(
        interval_tokens_per_second(Some(100), Some(2.0), Some(120), Some(1.9)),
        None
    );
}

#[test]
fn telemetry_view_toggles_with_t_and_escape_and_renders_without_countdown() {
    let mut state = state_with(snapshot_ab());
    assert!(state.begin_telemetry_refresh().is_none());
    assert_eq!(
        state.handle_key(key(KeyCode::Char('t'))),
        UiAction::TelemetryRefresh
    );
    assert!(state.telemetry_open());
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    assert!(
        state.begin_telemetry_refresh().is_none(),
        "laufende Abfrage darf nicht überlappen"
    );
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    assert!(!state.telemetry_refreshing);

    let text = render(&mut state, 120, 34);
    assert!(text.contains("Telemetrie"));
    assert!(text.contains("Modell / Router"));
    assert!(text.contains("alpha [loaded]"));
    assert!(text.contains("Laufzeit: 1m 05s"));
    assert!(text.contains("CPU  12.5 %"));
    assert!(text.contains("Test-CPU"));
    assert!(!text.contains("Host"));
    assert!(text.contains("CPU-Threads · 44"));
    assert!(text.contains("T43"));
    let thread_line = text
        .lines()
        .find(|line| line.contains("T43"))
        .expect("Thread-Zeile");
    assert!(thread_line.contains('%'));
    assert!(text.contains("Temp."));
    assert!(text.contains("Leist."));
    assert!(text.contains("GPU"));
    assert!(text.contains("Slots"));
    assert!(text.contains("1-s-Aktualisierung"));
    assert!(!text.contains("vor "));
    assert!(!text.contains("Countdown"));

    assert_eq!(
        state.handle_key(key(KeyCode::Char('r'))),
        UiAction::TelemetryRefresh
    );
    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
    assert!(!state.telemetry_open());
    assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::Quit);
}

#[test]
fn telemetry_ignores_closed_and_stale_results_and_keeps_last_on_error() {
    let mut state = state_with(snapshot_ab());
    state.open_telemetry();
    let stale = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.close_telemetry();
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq: stale,
        result: Ok(Box::new(telemetry_sample())),
    });
    assert!(state.telemetry.is_none());

    state.open_telemetry();
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Err(BackendError::Transport("Router weg".to_owned())),
    });
    assert!(state.telemetry.is_some());
    assert_eq!(
        state.telemetry_error.as_deref(),
        Some("Verbindungsfehler: Router weg")
    );
    let text = render(&mut state, 120, 34);
    assert!(text.contains("Aktualisierung fehlgeschlagen"));
    assert!(text.contains("letzter Stand"));
    assert!(text.contains("alpha [loaded]"));

    let seq = state
        .begin_telemetry_refresh()
        .expect("Telemetrie startbar");
    state.handle_worker_event(WorkerEvent::Telemetry {
        seq,
        result: Ok(Box::new(telemetry_sample())),
    });
    assert!(state.telemetry_error.is_none());
}

#[test]
fn telemetry_worker_uses_fake_host_and_backend() {
    let backend = Arc::new(ScriptedBackend::new(vec![snapshot_ab()]));
    let (sender, receiver) = mpsc::channel();
    let host = FakeHostProbe {
        value: HostTelemetry {
            cpu_percent: Some(12.5),
            ..HostTelemetry::default()
        },
    };
    spawn_telemetry_with_probe(backend, sender, 9, host).expect("Telemetrie-Worker");

    let event = receiver
        .recv_timeout(Duration::from_secs(5))
        .expect("Telemetrie-Ereignis");
    match event {
        WorkerEvent::Telemetry { seq, result } => {
            assert_eq!(seq, 9);
            let snapshot = result.expect("Momentaufnahme");
            assert_eq!(snapshot.host.cpu_percent, Some(12.5));
            assert!(matches!(
                snapshot.model,
                ModelTelemetry::Model { ref id, .. } if id == "alpha"
            ));
        }
        _ => panic!("unerwartetes Ereignis"),
    }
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
    spawn_switch(backend, sender, options, "beta".to_owned(), lock).expect("Switch-Worker");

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
    spawn_unload(backend, sender, options, "alpha".to_owned(), lock).expect("Unload-Worker");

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
fn mouse_click_selects_param_and_second_click_opens_edit_dialog() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path.clone()), None);
    let area = Rect::new(0, 0, 120, 30);
    let _ = render(&mut state, area.width, area.height);
    let layout = UiLayout::compute(area, &state);

    let row = layout.llama_area.y + 2;
    let column = layout.llama_area.x + 3;
    assert_eq!(state.handle_mouse(click(column, row)), UiAction::None);
    assert_eq!(state.focus, Focus::LlamaParams);
    assert_eq!(state.llama_selected, 0);
    assert!(state.edit.is_none());

    assert_eq!(state.handle_mouse(click(column, row)), UiAction::None);
    let edit = state.edit.as_ref().expect("Bearbeitungsdialog");
    assert_eq!(edit.entry.label(), "[alpha] c");

    let popup = edit_popup_area(area);
    let (confirm, _) = popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
    assert_eq!(click_in(&mut state, confirm), UiAction::None);
    assert!(state.edit.is_none());
    assert!(state.config_confirm.is_some());

    let popup = config_confirm_popup_area(area);
    let (_, cancel) = popup_button_rects(popup, CONFIG_CONFIRM_LABEL, CONFIG_CONFIRM_CANCEL_LABEL);
    assert_eq!(click_in(&mut state, cancel), UiAction::None);
    assert!(state.config_confirm.is_none());
    assert_eq!(
        fs::read_to_string(&models_path).unwrap(),
        "[alpha]\nc = 4096\n"
    );

    assert_eq!(state.handle_mouse(click(column, row)), UiAction::None);
    let popup = edit_popup_area(area);
    let (confirm, _) = popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
    assert_eq!(click_in(&mut state, confirm), UiAction::None);
    let popup = config_confirm_popup_area(area);
    let (confirm, _) = popup_button_rects(popup, CONFIG_CONFIRM_LABEL, CONFIG_CONFIRM_CANCEL_LABEL);
    let UiAction::SaveConfig(edit) = click_in(&mut state, confirm) else {
        panic!("Speichern per Mausklick erwartet");
    };
    state.save_config_edit(edit);
    assert!(state.notice.as_ref().is_some_and(|notice| {
        notice.kind == NoticeKind::Success && notice.text.contains("unverändert")
    }));
}

#[test]
fn mouse_click_can_cancel_edit_dialog_and_is_ignored_during_operation() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    fs::write(&models_path, "[alpha]\nc = 4096\n").expect("models.ini schreiben");
    let mut state = state_with(snapshot_ab());
    state.configure_files(Some(models_path), None);
    let area = Rect::new(0, 0, 120, 30);
    let _ = render(&mut state, area.width, area.height);
    let layout = UiLayout::compute(area, &state);
    let column = layout.llama_area.x + 3;
    let row = layout.llama_area.y + 2;
    state.handle_mouse(click(column, row));
    state.handle_mouse(click(column, row));
    assert!(state.edit.is_some());

    let popup = edit_popup_area(area);
    let (_, cancel) = popup_button_rects(popup, EDIT_CONFIRM_LABEL, EDIT_CANCEL_LABEL);
    assert_eq!(click_in(&mut state, cancel), UiAction::None);
    assert!(state.edit.is_none());

    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    let (load_button, unload_button) = action_button_rects(layout.actions_area);
    assert_eq!(
        state.handle_mouse(click(load_button.x + 1, load_button.y)),
        UiAction::None
    );
    assert_eq!(
        state.handle_mouse(click(unload_button.x + 1, unload_button.y)),
        UiAction::None
    );
    assert!(state.confirm.is_none());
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
    assert_eq!(footer_cell.style().fg, Some(Color::White));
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
fn download_fixture() -> (TuiState, TempDir, PathBuf, PathBuf) {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    fs::write(&models_path, "[existing]\nmodel = /models/existing.gguf\n")
        .expect("models.ini schreiben");
    let opencode_path = directory.path().join("opencode.jsonc");
    fs::write(
        &opencode_path,
        "{\n  // bleibt erhalten\n  \"provider\": {\n    \"llama\": {\n      \"models\": {\n        \"existing\": { \"name\": \"Existing\" }\n      }\n    }\n  }\n}\n",
    )
    .expect("opencode.jsonc schreiben");
    let mut state = TuiState::new();
    state.configure_files(Some(models_path.clone()), Some(opencode_path.clone()));
    state.models_dir = Some(directory.path().join("models"));
    state.opencode_provider = "llama".to_owned();
    (state, directory, models_path, opencode_path)
}

fn download_repo_summary() -> RepoSummary {
    RepoSummary {
        id: "owner/model".to_owned(),
        pipeline_tag: Some("text-generation".to_owned()),
        library_name: Some("gguf".to_owned()),
        tags: vec!["gguf".to_owned(), "chat".to_owned()],
        downloads: Some(1234),
        likes: Some(56),
        gated: true,
        private: true,
    }
}

fn download_repo_files() -> RepoFiles {
    let sha_a = "a".repeat(64);
    let sha_b = "b".repeat(64);
    let sha_m = "c".repeat(64);
    RepoFiles {
        repo: "owner/model".to_owned(),
        quantizations: vec![Quantization {
            name: "model-Q4_K_M".to_owned(),
            files: vec![
                RemoteFile {
                    path: "model-Q4_K_M-00001-of-00002.gguf".to_owned(),
                    file_name: "model-Q4_K_M-00001-of-00002.gguf".to_owned(),
                    size: 100,
                    sha256: Some(sha_a),
                },
                RemoteFile {
                    path: "model-Q4_K_M-00002-of-00002.gguf".to_owned(),
                    file_name: "model-Q4_K_M-00002-of-00002.gguf".to_owned(),
                    size: 200,
                    sha256: Some(sha_b),
                },
            ],
            total_size: 300,
            shards: 2,
        }],
        mmproj_files: vec![RemoteFile {
            path: "mmproj-model-f16.gguf".to_owned(),
            file_name: "mmproj-model-f16.gguf".to_owned(),
            size: 50,
            sha256: Some(sha_m),
        }],
        hf_context_length: Some(32768),
    }
}

fn open_download_confirming(state: &mut TuiState) {
    assert_eq!(state.handle_key(key(KeyCode::Char('d'))), UiAction::None);
    for character in "qwen".chars() {
        assert_eq!(
            state.handle_key(key(KeyCode::Char(character))),
            UiAction::None
        );
    }
    let UiAction::HfSearch { seq, query } = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Suche sollte gestartet werden");
    };
    assert_eq!(query, "qwen");
    state.handle_worker_event(WorkerEvent::HfSearch {
        seq,
        result: Ok(vec![download_repo_summary()]),
    });
    let UiAction::HfList { seq, repo } = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Repository sollte geladen werden");
    };
    assert_eq!(repo, "owner/model");
    state.handle_worker_event(WorkerEvent::HfRepo {
        seq,
        result: Ok(download_repo_files()),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::SelectQuant);
    assert_eq!(state.handle_key(key(KeyCode::Char('m'))), UiAction::None);
    assert_eq!(state.download.selected_mmproj, Some(0));
    let UiAction::HfPrepare {
        seq,
        repo,
        first_file,
        hf_default,
    } = state.handle_key(key(KeyCode::Enter))
    else {
        panic!("Metadaten sollten vorbereitet werden");
    };
    assert_eq!(repo, "owner/model");
    assert_eq!(first_file, "model-Q4_K_M-00001-of-00002.gguf");
    assert_eq!(hf_default, Some(32768));
    state.handle_worker_event(WorkerEvent::HfPrepared {
        seq,
        result: Ok(131_072),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::Confirming);
}

#[test]
fn download_view_searches_selects_quantization_and_previews_confirmation() {
    let (mut state, directory, models_path, opencode_path) = download_fixture();
    open_download_confirming(&mut state);

    assert_eq!(state.download.form.model_id, "model-Q4_K_M");
    assert_eq!(state.download.form.display_name, "model-Q4_K_M");
    assert_eq!(state.download.form.context_limit, "131072");
    assert_eq!(state.download.form.output_limit, "4096");
    assert_eq!(state.download.form.mmproj, "mmproj-model-f16.gguf");

    let text = render(&mut state, 120, 40);
    assert!(text.contains("Download bestätigen"));
    assert!(text.contains("Model-ID"));
    assert!(text.contains("Geplante Einträge"));
    assert!(text.contains("models.ini: [model-Q4_K_M]"));
    assert!(text.contains("model-Q4_K_M-00001-of-00002.gguf"));
    assert!(text.contains("mmproj = "));
    assert!(text.contains("opencode.jsonc: /provider/llama/models/model-Q4_K_M"));
    assert!(text.contains("context: 131072, output: 4096"));

    let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
    assert_eq!(state.handle_key(ctrl_u), UiAction::None);
    for character in "existing".chars() {
        assert_eq!(
            state.handle_key(key(KeyCode::Char(character))),
            UiAction::None
        );
    }
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert_eq!(state.download.phase, DownloadUiPhase::Confirming);
    let error = state
        .download
        .form_error
        .as_ref()
        .expect("doppelte Model-ID muss abgelehnt werden");
    assert!(error.contains("bereits"), "Fehler war: {error}");
    assert!(render(&mut state, 120, 40).contains("bereits"));

    assert_eq!(state.handle_key(ctrl_u), UiAction::None);
    for character in "my-model".chars() {
        assert_eq!(
            state.handle_key(key(KeyCode::Char(character))),
            UiAction::None
        );
    }
    let UiAction::StartDownload(plan) = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Bestätigter Download sollte gestartet werden");
    };
    assert_eq!(plan.model_id, "my-model");
    assert_eq!(plan.display_name, "model-Q4_K_M");
    assert_eq!(plan.context_limit, 131_072);
    assert_eq!(plan.output_limit, 4096);
    assert_eq!(plan.files.len(), 2);
    assert_eq!(
        plan.mmproj.as_ref().map(|file| file.file_name.as_str()),
        Some("mmproj-model-f16.gguf")
    );
    assert_eq!(
        plan.models_dir,
        hf::absolute_path(&directory.path().join("models"))
    );
    assert_eq!(plan.models_ini, hf::absolute_path(&models_path));
    assert_eq!(plan.opencode_jsonc, hf::absolute_path(&opencode_path));

    let repo_text = {
        let (mut search_state, _, _, _) = download_fixture();
        assert_eq!(
            search_state.handle_key(key(KeyCode::Char('d'))),
            UiAction::None
        );
        for character in "qwen".chars() {
            search_state.handle_key(key(KeyCode::Char(character)));
        }
        let UiAction::HfSearch { seq, .. } = search_state.handle_key(key(KeyCode::Enter)) else {
            panic!("Suche erwartet");
        };
        search_state.handle_worker_event(WorkerEvent::HfSearch {
            seq,
            result: Ok(vec![download_repo_summary()]),
        });
        render(&mut search_state, 120, 30)
    };
    assert!(repo_text.contains("GGUF-Treffer"));
    assert!(repo_text.contains("owner/model"));
    assert!(repo_text.contains("gguf"));
    assert!(repo_text.contains("text-generation"));
    assert!(repo_text.contains("gated"));
    assert!(repo_text.contains("privat"));
    assert!(repo_text.contains("1234 Downloads"));
    assert!(repo_text.contains("56 Likes"));
    assert!(repo_text.contains("Tags: gguf, chat"));
}

#[test]
fn download_progress_cancel_and_finish_render_truthfully() {
    let (mut state, _directory, _, _) = download_fixture();
    open_download_confirming(&mut state);
    let UiAction::StartDownload(plan) = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Downloadplan erwartet");
    };
    let seq = state.download.bump_seq();
    let cancel = Arc::new(AtomicBool::new(false));
    state.download.plan = Some(plan.clone());
    state.download.phase = DownloadUiPhase::Downloading;
    state.download.cancel = Some(Arc::clone(&cancel));
    state.download.progress = None;

    let text = render(&mut state, 120, 30);
    assert!(text.contains("Download wird vorbereitet"));
    assert!(text.contains("model-Q4_K_M-00001-of-00002.gguf"));

    state.handle_worker_event(WorkerEvent::HfProgress {
        seq,
        progress: DownloadProgress {
            phase: HfPhase::Downloading,
            file_index: 0,
            file_count: 3,
            file_name: "model-Q4_K_M-00001-of-00002.gguf".to_owned(),
            file_done: 50,
            file_total: 100,
            overall_done: 50,
            overall_total: 350,
        },
    });
    let text = render(&mut state, 120, 30);
    assert!(text.contains("Phase: Download"));
    assert!(text.contains("Datei 1/3"));
    assert!(text.contains("50%"));

    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
    assert!(cancel.load(Ordering::Relaxed));
    assert!(state.download.cancel_requested);
    assert!(render(&mut state, 120, 30).contains("Abbruch angefordert"));

    state.handle_worker_event(WorkerEvent::HfFinished {
        seq,
        result: Err(DownloadError {
            phase: HfPhase::Downloading,
            message: hf::DOWNLOAD_CANCELLED_MESSAGE.to_owned(),
        }),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::Finished);
    assert!(state.download.cancel.is_none());
    let text = render(&mut state, 120, 30);
    assert!(text.contains("Download nicht erfolgreich abgeschlossen"));
    assert!(text.contains("Download abgebrochen"));
    assert!(text.contains("kein Erfolg"));
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("Download fehlgeschlagen"))
    );

    let (mut state, directory, _, _) = download_fixture();
    state.view = ActiveView::Download;
    let seq = state.download.bump_seq();
    let cancel = Arc::new(AtomicBool::new(false));
    state.download.phase = DownloadUiPhase::Downloading;
    state.download.cancel = Some(Arc::clone(&cancel));
    state.download.progress = Some(DownloadProgress {
        phase: HfPhase::Registering,
        file_index: 0,
        file_count: 1,
        file_name: "model.gguf".to_owned(),
        file_done: 10,
        file_total: 10,
        overall_done: 10,
        overall_total: 10,
    });
    assert_eq!(state.handle_key(key(KeyCode::Esc)), UiAction::None);
    assert!(!cancel.load(Ordering::Relaxed));
    assert!(
        state
            .download
            .error
            .as_ref()
            .is_some_and(|error| error.contains("nicht mehr möglich"))
    );

    let outcome = DownloadOutcome {
        model_id: "my-model".to_owned(),
        display_name: "My Model".to_owned(),
        model_path: directory.path().join("models/my-model/model.gguf"),
        mmproj_path: None,
        verified_files: vec![directory.path().join("models/my-model/model.gguf")],
        router_hint: "Router ggf. neu starten oder neu laden; DeepThought startet ihn nicht neu."
            .to_owned(),
    };
    state.download.cancel = None;
    state.download.phase = DownloadUiPhase::Downloading;
    let config_models_path = state.config.models.path.clone().expect("models.ini Pfad");
    let before = fs::read_to_string(&config_models_path).expect("models.ini lesen");
    state.handle_worker_event(WorkerEvent::HfFinished {
        seq,
        result: Ok(outcome),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::Finished);
    assert!(matches!(state.download.outcome, Some(Ok(_))));
    assert!(state.notice.as_ref().is_some_and(|notice| {
        notice
            .text
            .contains("Download verifiziert und registriert: my-model")
    }));
    let text = render(&mut state, 120, 30);
    assert!(text.contains("Download erfolgreich und SHA256-verifiziert"));
    assert!(text.contains("Modell-ID: my-model"));
    assert!(text.contains("Router ggf. neu starten"));
    assert_eq!(
        fs::read_to_string(&config_models_path).expect("models.ini lesen"),
        before,
        "TUI-Registrierung selbst erfolgt im Worker; Event darf Dateien nicht anfassen"
    );
}

#[test]
fn download_search_results_render_compact_rows_and_selected_details() {
    let (mut state, _directory, _, _) = download_fixture();
    state.view = ActiveView::Download;
    state.download.phase = DownloadUiPhase::RepoResults;
    state.download.search_input = "bonsai".to_owned();
    let mut first = download_repo_summary();
    first.id = "prism-ml/Ternary-Bonsai-2.5-27B-GGUF".to_owned();
    first.downloads = Some(1_987_024);
    first.likes = Some(1_739);
    first.gated = false;
    first.private = false;
    first.tags = vec![
        "llama.cpp".to_owned(),
        "gguf".to_owned(),
        "ternary".to_owned(),
        "2-bit".to_owned(),
    ];
    let mut second = download_repo_summary();
    second.id = "owner/second".to_owned();
    second.pipeline_tag = Some("text-generation".to_owned());
    second.library_name = Some("gguf".to_owned());
    second.downloads = Some(12_345);
    second.likes = Some(56);
    second.tags = vec!["gguf".to_owned(), "chat".to_owned()];
    state.download.search_results = vec![first, second];
    state.download.selected_result = 1;

    let text = render(&mut state, 100, 26);
    let rows: Vec<&str> = text
        .lines()
        .filter(|line| {
            line.contains("prism-ml/Ternary-Bonsai-2.5-27B-GGUF") || line.contains("owner/second")
        })
        .collect();
    assert!(
        rows.iter().any(|line| {
            line.contains("prism-ml/Ternary-Bonsai-2.5-27B-GGUF")
                && line.contains("1.99M DL")
                && line.contains("1.7k ♥")
        }),
        "kompakte Trefferzeile fehlt: {rows:?}"
    );
    assert!(
        rows.iter().any(|line| {
            line.contains("> owner/second")
                && line.contains("text-generation")
                && line.contains("12.3k DL")
                && line.contains("gated")
                && line.contains("privat")
        }),
        "ausgewählte Trefferzeile fehlt: {rows:?}"
    );
    assert!(
        !text.contains("Tags: llama.cpp"),
        "Tags dürfen nicht die gesamte Trefferliste aufblähen"
    );
    assert!(text.contains("Auswahl: owner/second"));
    assert!(text.contains("Bibliothek: gguf · Pipeline: text-generation · gated · privat"));
    assert!(text.contains("12345 Downloads · 56 Likes"));
    assert!(text.contains("Tags: gguf, chat"));

    state.download.selected_result = 0;
    let text = render(&mut state, 100, 26);
    assert!(text.contains("Auswahl: prism-ml/Ternary-Bonsai-2.5-27B-GGUF"));
    assert!(text.contains("1987024 Downloads · 1739 Likes"));
    assert!(text.contains("Tags: llama.cpp, gguf, ternary, 2-bit"));

    state.download.search_results[0]
        .tags
        .push("sehr-langes-tag-zur-pruefung-der-kuerzung-in-schmalen-terminals".to_owned());
    let narrow = render(&mut state, 60, 22);
    assert!(narrow.contains("…"), "lange Inhalte sollten gekürzt werden");
    assert!(narrow.lines().all(|line| line.chars().count() <= 60));
}

#[test]
fn download_worker_events_with_stale_sequence_are_ignored() {
    let (mut state, _directory, _, _) = download_fixture();
    state.view = ActiveView::Download;
    state.download.phase = DownloadUiPhase::Searching;
    state.download.seq = 5;
    state.handle_worker_event(WorkerEvent::HfSearch {
        seq: 4,
        result: Ok(vec![download_repo_summary()]),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::Searching);
    assert!(state.download.search_results.is_empty());

    state.handle_worker_event(WorkerEvent::HfSearch {
        seq: 5,
        result: Ok(Vec::new()),
    });
    assert_eq!(state.download.phase, DownloadUiPhase::RepoResults);
    assert!(
        state
            .download
            .error
            .as_ref()
            .is_some_and(|error| error.contains("Keine GGUF-Treffer"))
    );
}

#[test]
fn mmproj_is_selected_with_arrow_keys_and_space_instead_of_typing() {
    let (mut state, _directory, _models_path, _opencode_path) = download_fixture();
    open_download_confirming(&mut state);
    state.download.form_field = MMPROJ_FIELD;
    assert_eq!(state.download.form.mmproj, "mmproj-model-f16.gguf");
    assert!(render(&mut state, 120, 40).contains("‹ mmproj-model-f16.gguf ›"));

    // Tippen ändert die Auswahl nicht.
    assert_eq!(state.handle_key(key(KeyCode::Char('x'))), UiAction::None);
    assert_eq!(state.download.form.mmproj, "mmproj-model-f16.gguf");

    // Einzige Datei: Rechts wechselt zu „ohne“, nochmal zurück zur Datei.
    assert_eq!(state.handle_key(key(KeyCode::Right)), UiAction::None);
    assert_eq!(state.download.form.mmproj, "");
    assert!(render(&mut state, 120, 40).contains("‹ ohne mmproj ›"));
    assert_eq!(state.handle_key(key(KeyCode::Char(' '))), UiAction::None);
    assert_eq!(state.download.form.mmproj, "mmproj-model-f16.gguf");
    assert_eq!(state.handle_key(key(KeyCode::Left)), UiAction::None);
    assert_eq!(state.download.form.mmproj, "");

    // Rücktaste setzt ebenfalls auf „ohne“.
    state.cycle_mmproj(1);
    assert_eq!(state.handle_key(key(KeyCode::Backspace)), UiAction::None);
    assert_eq!(state.download.form.mmproj, "");
}

fn delete_fixture(state_of_model: ModelState) -> (TuiState, TempDir) {
    let directory = TempDir::new().expect("Tempdir");
    let models_dir = directory.path().join("models");
    fs::create_dir_all(models_dir.join("gone")).unwrap();
    fs::write(models_dir.join("gone/gone.gguf"), b"12345678").unwrap();
    let models_path = models_dir.join("models.ini");
    fs::write(
        &models_path,
        format!(
            "[keep]\nmodel = /x/keep.gguf\n\n[gone]\nmodel = {}/gone/gone.gguf\n",
            models_dir.display()
        ),
    )
    .unwrap();
    let opencode_path = directory.path().join("opencode.jsonc");
    fs::write(
        &opencode_path,
        "{\n  \"providers\": { \"DT\": { \"models\": {\n    \"keep\": { \"name\": \"Keep\" },\n    \"gone\": { \"name\": \"Gone\" }\n  } } }\n}\n",
    )
    .unwrap();
    let mut state = state_with(Snapshot::new(vec![
        entry("gone", state_of_model),
        entry("keep", ModelState::Unloaded),
    ]));
    state.configure_files(Some(models_path), Some(opencode_path));
    state.models_dir = Some(models_dir);
    (state, directory)
}

#[test]
fn delete_dialog_lists_targets_and_confirm_removes_entries_and_files() {
    let (mut state, directory) = delete_fixture(ModelState::Unloaded);
    assert_eq!(state.selected_model_id(), Some("gone"));
    assert_eq!(state.handle_key(key(KeyCode::Char('x'))), UiAction::None);
    assert!(state.delete_confirm.is_some());
    let text = render(&mut state, 120, 40);
    assert!(text.contains("Löschen bestätigen"));
    assert!(text.contains("models.ini: Sektion [gone]"));
    assert!(text.contains("/providers/DT/models/gone"));
    assert!(text.contains("gone.gguf"));

    // Abbrechen ändert nichts.
    assert_eq!(state.handle_key(key(KeyCode::Char('n'))), UiAction::None);
    assert!(state.delete_confirm.is_none());
    assert!(directory.path().join("models/gone/gone.gguf").exists());

    state.handle_key(key(KeyCode::Char('x')));
    assert_eq!(state.handle_key(key(KeyCode::Char('y'))), UiAction::None);
    assert!(state.delete_confirm.is_none());
    assert!(!directory.path().join("models/gone").exists());
    let ini = fs::read_to_string(directory.path().join("models/models.ini")).unwrap();
    assert!(ini.contains("[keep]") && !ini.contains("[gone]"));
    let json = fs::read_to_string(directory.path().join("opencode.jsonc")).unwrap();
    assert!(json.contains("\"keep\"") && !json.contains("\"gone\""));
    let notice = state.notice.as_ref().expect("Meldung");
    assert!(notice.text.contains("entfernt"), "Meldung: {}", notice.text);
    assert!(
        !state
            .config
            .models
            .content
            .as_deref()
            .unwrap_or("")
            .contains("[gone]")
    );
}

#[test]
fn delete_is_refused_for_loaded_models_and_works_via_button_click() {
    let (mut state, directory) = delete_fixture(ModelState::Loaded);
    state.handle_key(key(KeyCode::Char('x')));
    assert!(state.delete_confirm.is_none());
    assert!(
        state
            .notice
            .as_ref()
            .is_some_and(|notice| notice.text.contains("entladen"))
    );
    assert!(directory.path().join("models/gone/gone.gguf").exists());

    let (mut state, _directory) = delete_fixture(ModelState::Unloaded);
    render(&mut state, 120, 40);
    let layout = UiLayout::compute(state.last_area, &state);
    let button = delete_button_rect(layout.actions_area);
    let column = button.x + 2;
    assert_eq!(state.handle_mouse(click(column, button.y)), UiAction::None);
    assert!(state.delete_confirm.is_some());
    let popup = delete_popup_area(state.last_area, state.delete_confirm.as_ref().unwrap());
    let (_, cancel) = popup_button_rects(popup, DELETE_CONFIRM_LABEL, DELETE_CANCEL_LABEL);
    assert_eq!(
        state.handle_mouse(click(cancel.x, cancel.y)),
        UiAction::None
    );
    assert!(state.delete_confirm.is_none());
}

#[test]
fn dummy_download_confirms_and_starts_simulation_without_config() {
    let mut state = TuiState::new();
    state.dummy = true;
    open_download_confirming(&mut state);
    let UiAction::StartDownload(plan) = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Simulation sollte gestartet werden");
    };
    assert_eq!(plan.model_id, "model-Q4_K_M");
    assert_eq!(plan.models_dir, PathBuf::from("/simulation/models"));
    assert_eq!(plan.files.len(), 2);
}

#[test]
fn dummy_plan_does_not_require_configured_paths() {
    let mut state = TuiState::new();
    state.dummy = true;
    open_download_confirming(&mut state);
    assert!(state.build_download_plan().is_ok());

    let mut real = TuiState::new();
    open_download_confirming(&mut real);
    assert!(real.build_download_plan().is_err());
}
