use super::*;
use crate::tui::bench::tests::{open as open_bench, start as start_bench};
use crate::tui::tests::*;
use tempfile::TempDir;

const SIZES: [(u16, u16); 3] = [(60, 22), (80, 24), (130, 36)];

fn press(state: &mut TuiState, code: KeyCode) -> UiAction {
    state.handle_key(key(code))
}

fn click_tab(state: &mut TuiState, view: ActiveView) -> UiAction {
    let rect = tabs(tab_bar_area(state.last_area), state)
        .into_iter()
        .find(|tab| tab.view == view)
        .expect("Tab vorhanden")
        .rect;
    click_in(state, rect)
}

fn progress(phase: HfPhase, done: u64) -> DownloadProgress {
    DownloadProgress {
        phase,
        file_index: 0,
        file_count: 1,
        file_name: "model.gguf".to_owned(),
        file_done: done,
        file_total: 200,
        overall_done: done,
        overall_total: 200,
    }
}

fn start_download(state: &mut TuiState) {
    state.view = ActiveView::Download;
    state.download.phase = DownloadUiPhase::Downloading;
    state.download.cancel = Some(Arc::new(AtomicBool::new(false)));
    let seq = state.download.seq;
    state.handle_worker_event(WorkerEvent::HfProgress {
        seq,
        progress: progress(HfPhase::Downloading, 86),
    });
}

fn first_line(state: &mut TuiState, width: u16, height: u16) -> String {
    let text = render(state, width, height);
    text.lines().next().unwrap_or_default().to_owned()
}

#[test]
fn every_tab_opens_by_mouse_and_digit() {
    for (width, height) in SIZES {
        let mut state = state_with(snapshot_ab());
        for (index, (view, name)) in TABS.into_iter().enumerate().rev() {
            assert!(first_line(&mut state, width, height).contains(name));
            click_tab(&mut state, view);
            assert_eq!(state.view, view, "{width}x{height}");
            press(&mut state, KeyCode::Esc);
            if view == ActiveView::Main {
                state.quit_confirm = false;
            }
            assert_eq!(state.view, ActiveView::Main);
            press(&mut state, KeyCode::Char((b'1' + index as u8) as char));
            assert_eq!(state.view, view);
        }
    }
}

#[test]
fn all_tabs_fit_with_long_badges() {
    let directory = TempDir::new().unwrap();
    let mut state = open_bench(&directory);
    let plan = start_bench(&mut state);
    start_download(&mut state);
    for (width, height) in SIZES {
        let line = first_line(&mut state, width, height);
        assert!(line.contains("Download 43 %"), "{line}");
        let badge = format!("Benchmark 0/{}", plan.prompts.len());
        assert!(line.contains(&badge), "{line}");
    }
}

#[test]
fn dialogs_and_operations_lock_the_tabs() {
    let mut state = state_with(snapshot_ab());
    render(&mut state, 80, 24);
    press(&mut state, KeyCode::Down);
    press(&mut state, KeyCode::Enter);
    assert!(state.confirm.is_some());
    click_tab(&mut state, ActiveView::Telemetry);
    press(&mut state, KeyCode::Char('2'));
    assert_eq!(state.view, ActiveView::Main);

    state.begin_operation(OperationKind::Switch, "beta".to_owned());
    click_tab(&mut state, ActiveView::Telemetry);
    press(&mut state, KeyCode::Char('2'));
    assert_eq!(state.view, ActiveView::Main);
}

#[test]
fn digits_belong_to_the_search_text() {
    let mut state = state_with(snapshot_ab());
    press(&mut state, KeyCode::Char('3'));
    press(&mut state, KeyCode::Char('4'));
    assert_eq!(state.view, ActiveView::Download);
    assert_eq!(state.download.search_input, "4");
    // Der Tab behält seinen Stand.
    press(&mut state, KeyCode::Esc);
    press(&mut state, KeyCode::Char('d'));
    assert_eq!(state.download.search_input, "4");
}

#[test]
fn download_goes_on_in_the_background_and_marks_its_end() {
    let mut state = state_with(snapshot_ab());
    start_download(&mut state);
    let cancel = state.download.cancel.clone().unwrap();
    press(&mut state, KeyCode::Char('1'));
    press(&mut state, KeyCode::Esc);
    assert!(state.quit_confirm, "Esc beendet nicht ohne Rückfrage");
    press(&mut state, KeyCode::Char('n'));
    assert!(!cancel.load(Ordering::Relaxed));

    let seq = state.download.seq;
    state.handle_worker_event(WorkerEvent::HfProgress {
        seq,
        progress: progress(HfPhase::Downloading, 100),
    });
    assert!(first_line(&mut state, 80, 24).contains("Download 50 %"));
    state.handle_worker_event(WorkerEvent::HfFinished {
        seq,
        result: Err(DownloadError {
            phase: HfPhase::Downloading,
            message: "Verbindung getrennt".to_owned(),
        }),
    });
    assert!(first_line(&mut state, 80, 24).contains("Download ✗"));
    press(&mut state, KeyCode::Char('3'));
    assert_eq!(state.download.phase, DownloadUiPhase::Finished);
    assert!(!first_line(&mut state, 80, 24).contains('✗'));
}

#[test]
fn benchmark_goes_on_in_the_background_and_blocks_model_changes() {
    let directory = TempDir::new().unwrap();
    let mut state = open_bench(&directory);
    start_bench(&mut state);
    let cancel = state.bench.cancel_flag();
    press(&mut state, KeyCode::Char('1'));
    assert_eq!(state.view, ActiveView::Main);
    assert!(!cancel.load(Ordering::Relaxed));

    press(&mut state, KeyCode::Enter);
    assert!(state.confirm.is_none());
    press(&mut state, KeyCode::Char('x'));
    assert!(state.delete_confirm.is_none());
    assert!(render(&mut state, 80, 24).contains("Benchmark läuft"));

    // Während der Zeitmessung wird der Router nicht gefragt.
    assert!(!state.auto_refresh_allowed());
    assert_eq!(state.telemetry_scope(), TelemetryScope::HostOnly);
    press(&mut state, KeyCode::Char('2'));
    assert_eq!(state.telemetry_scope(), TelemetryScope::HostOnly);

    // Ein Fehlschlag bleibt am Tab sichtbar, bis er geöffnet wird.
    state.handle_worker_event(WorkerEvent::BenchFinished(Err("weg".to_owned())));
    assert_eq!(state.telemetry_scope(), TelemetryScope::Full);
    assert!(first_line(&mut state, 80, 24).contains("Benchmark ✗"));
    press(&mut state, KeyCode::Char('4'));
    let text = render(&mut state, 80, 24);
    assert!(text.contains("Nichts gespeichert"), "{text}");
    assert!(!text.lines().next().unwrap().contains('✗'));
}

#[test]
fn quitting_asks_first_and_cancels_running_work() {
    let directory = TempDir::new().unwrap();
    let mut state = open_bench(&directory);
    start_bench(&mut state);
    let bench = state.bench.cancel_flag();
    start_download(&mut state);
    let download = state.download.cancel.clone().unwrap();
    press(&mut state, KeyCode::Char('1'));

    assert_eq!(press(&mut state, KeyCode::Char('q')), UiAction::None);
    for (width, height) in SIZES {
        let text = render(&mut state, width, height);
        assert!(text.contains("Benchmark läuft noch"), "{text}");
        assert!(text.contains("Download läuft noch"), "{text}");
        assert!(text.contains(QUIT_LABEL), "{text}");
        assert!(text.contains(STAY_LABEL), "{text}");
    }
    // Enter genügt nicht, und beim Schreiben der Dateien muss man warten.
    assert_eq!(press(&mut state, KeyCode::Enter), UiAction::None);
    let seq = state.download.seq;
    state.handle_worker_event(WorkerEvent::HfProgress {
        seq,
        progress: progress(HfPhase::Registering, 200),
    });
    assert_eq!(press(&mut state, KeyCode::Char('y')), UiAction::None);
    assert!(!bench.load(Ordering::Relaxed));

    state.handle_worker_event(WorkerEvent::HfProgress {
        seq,
        progress: progress(HfPhase::Downloading, 100),
    });
    let popup = quit_popup_area(state.last_area);
    let (quit, _) = popup_button_rects(popup, QUIT_LABEL, STAY_LABEL);
    assert_eq!(click_in(&mut state, quit), UiAction::Quit);
    assert!(bench.load(Ordering::Relaxed) && download.load(Ordering::Relaxed));
}

#[test]
fn quitting_is_immediate_when_nothing_runs() {
    let mut state = state_with(snapshot_ab());
    assert_eq!(press(&mut state, KeyCode::Char('q')), UiAction::Quit);
}
