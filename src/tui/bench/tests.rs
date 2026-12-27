use super::*;
use crate::bench::{
    CutCause, PROMPT_DIR, Reply, Stat, StoredRow, Tally, Verdict, delete_results, load_results,
    save_results,
};
use crate::simulation::SimulatedRouter;
use crate::tui::tests::{click_in, entry, key, mouse, render, snapshot_ab, state_with};
use std::fs;
use std::sync::mpsc::Receiver;
use std::thread;
use tempfile::TempDir;

fn wait(state: &mut TuiState, receiver: &Receiver<WorkerEvent>) {
    let event = receiver
        .recv_timeout(Duration::from_secs(10))
        .expect("Ergebnis des Workers");
    state.handle_worker_event(event);
}

fn press(state: &mut TuiState, code: KeyCode) -> UiAction {
    state.handle_key(key(code))
}

/// Geöffnete Ansicht mit eingelesenen Dateien aus `directory`.
pub(in crate::tui) fn open(directory: &TempDir) -> TuiState {
    let mut state = state_with(snapshot_ab());
    state.bench.dir = Some(directory.path().to_owned());
    assert_eq!(press(&mut state, KeyCode::Char('b')), UiAction::BenchLoad);
    let (sender, receiver) = mpsc::channel();
    spawn_bench_load(sender, state.bench.dir.clone()).unwrap();
    wait(&mut state, &receiver);
    state
}

fn model() -> RunningModel {
    RunningModel {
        id: "alpha".to_owned(),
        settings: "ctx-size=8192".to_owned(),
    }
}

fn row(test: &str, comment: &str) -> ResultRow {
    ResultRow {
        model: "alpha".to_owned(),
        settings: "ctx-size=8192".to_owned(),
        comment: comment.to_owned(),
        test: test.to_owned(),
        date: "2026-12-24 18:00".to_owned(),
        build: "b12977".to_owned(),
        runs: 3,
        max_tokens: 256,
        generation: Stat::of(&[28.0, 29.0]),
        prompt: Stat::of(&[410.0]),
        first_token: Some(0.25),
        total: Some(9.5),
        accepted_percent: Some(81.0),
        vram_mib: Some(2048),
        prompt_tokens: 30,
        predicted_tokens: 256,
        disturbed: Disturbed::Yes,
    }
}

/// Öffnet den Startdialog und bestätigt ihn.
pub(in crate::tui) fn start(state: &mut TuiState) -> BenchPlan {
    assert_eq!(press(state, KeyCode::Enter), UiAction::BenchPrepare);
    state.handle_worker_event(WorkerEvent::BenchPrepared(Ok(Some(model()))));
    let UiAction::StartBench(plan) = press(state, KeyCode::Enter) else {
        panic!("Benchmark sollte starten");
    };
    state.begin_bench(plan.clone(), Arc::new(AtomicBool::new(false)));
    plan
}

#[test]
fn tests_and_options_can_be_chosen_by_key_and_mouse() {
    let directory = TempDir::new().unwrap();
    fs::create_dir(directory.path().join(PROMPT_DIR)).unwrap();
    fs::write(directory.path().join(PROMPT_DIR).join("eigen.txt"), "Hallo").unwrap();
    let mut state = open(&directory);
    let text = render(&mut state, 120, 34);
    assert!(text.contains("Tests (9 von 9)"), "{text}");
    assert!(text.contains("Noch keine Ergebnisse"), "{text}");
    assert!(text.contains("MT-Bench, Frage 121"), "{text}");

    press(&mut state, KeyCode::Char(' '));
    assert!(!state.bench.speed.tests[0].enabled);
    press(&mut state, KeyCode::Char('a'));
    assert_eq!(state.bench.enabled_prompts().len(), 9);
    press(&mut state, KeyCode::Char('+'));
    press(&mut state, KeyCode::Right);
    assert_eq!(
        (state.bench.speed.runs, state.bench.speed.max_tokens),
        (4, 512)
    );

    let layout = BenchLayout::compute(state.last_area);
    for button in option_buttons(layout.options, false) {
        if button.kind == BenchButton::Kind {
            continue;
        }
        let action = click_in(&mut state, button.rect);
        let starts = button.kind == BenchButton::Start;
        assert_eq!(action == UiAction::BenchPrepare, starts);
    }
    assert_eq!(
        (state.bench.speed.runs, state.bench.speed.max_tokens),
        (4, 512)
    );
    state.bench.waiting = false;

    // Kästchen schaltet sofort, der Name erst, wenn die Zeile gewählt ist.
    let at = |x: u16, line: u16| Rect::new(layout.tests.x + x, layout.tests.y + 2 + line, 1, 1);
    click_in(&mut state, at(3, 1));
    assert!(!state.bench.speed.tests[1].enabled);
    click_in(&mut state, at(12, 2));
    assert!(state.bench.speed.tests[2].enabled);
    click_in(&mut state, at(12, 2));
    assert!(!state.bench.speed.tests[2].enabled);

    // Abgewählte bleiben beim Neueinlesen abgewählt.
    state.handle_worker_event(WorkerEvent::BenchLoaded(BenchFiles {
        prompts: Vec::new(),
        results: Ok(Vec::new()),
        checks: Ok(Vec::new()),
        problems: Vec::new(),
    }));
    assert_eq!(state.bench.enabled_prompts().len(), 6);
    press(&mut state, KeyCode::Esc);
    assert_eq!(state.view, ActiveView::Main);
}

#[test]
fn start_dialog_asks_for_the_comment_and_warns_before_overwriting() {
    let directory = TempDir::new().unwrap();
    save(&directory, &[row("Mathe", "neu"), row("Mathe", "alt")]);
    let mut state = open(&directory);
    press(&mut state, KeyCode::Enter);
    state.handle_worker_event(WorkerEvent::BenchPrepared(Ok(Some(model()))));
    assert!(!render(&mut state, 80, 24).contains("überschreibt"));
    for character in "neu".chars() {
        press(&mut state, KeyCode::Char(character));
    }
    let text = render(&mut state, 80, 24);
    assert!(text.contains("Kommentar: neu"), "{text}");
    assert!(text.contains("überschreibt 1"), "{text}");
    press(&mut state, KeyCode::Backspace);
    assert_eq!(state.bench.start.as_ref().unwrap().replaces, 0);

    let popup = bench_popup_area(state.last_area);
    let (begin, cancel) = popup_button_rects(popup, START_LABEL, START_CANCEL_LABEL);
    let mut again = |rect| {
        let action = click_in(&mut state, rect);
        assert!(state.bench.start.is_none());
        state.handle_worker_event(WorkerEvent::BenchPrepared(Ok(Some(model()))));
        action
    };
    assert_eq!(again(cancel), UiAction::None);
    assert!(matches!(again(begin), UiAction::StartBench(plan) if plan.comment == "ne"));
}

fn save(directory: &TempDir, rows: &[ResultRow]) {
    crate::bench::save_results(directory.path(), rows).unwrap();
}

#[test]
fn nothing_starts_without_model_or_tests() {
    let directory = TempDir::new().unwrap();
    let mut state = open(&directory);
    press(&mut state, KeyCode::Enter);
    state.handle_worker_event(WorkerEvent::BenchPrepared(Ok(None)));
    assert!(render(&mut state, 80, 24).contains("Kein Modell geladen"));
    press(&mut state, KeyCode::Char('a'));
    assert_eq!(press(&mut state, KeyCode::Enter), UiAction::None);
    assert!(render(&mut state, 80, 24).contains("Kein Test ausgewählt"));
}

#[test]
fn simulated_run_fills_table_and_file() {
    let directory = TempDir::new().unwrap();
    let mut state = open(&directory);
    state.mode = RunMode::Simulation;
    press(&mut state, KeyCode::Char('a'));
    press(&mut state, KeyCode::Char(' '));
    press(&mut state, KeyCode::Char('-'));

    let backend = Arc::new(SimulatedRouter::new());
    if backend.running_model().unwrap().is_none() {
        let id = backend.fetch_snapshot().unwrap().models[0].id.clone();
        backend.load_model(&id).unwrap();
        while backend.running_model().unwrap().is_none() {
            thread::sleep(Duration::from_millis(50));
        }
    }
    let (sender, receiver) = mpsc::channel();
    press(&mut state, KeyCode::Enter);
    spawn_bench_prepare(Arc::clone(&backend), sender.clone()).unwrap();
    wait(&mut state, &receiver);
    let UiAction::StartBench(plan) = press(&mut state, KeyCode::Enter) else {
        panic!("Benchmark sollte starten");
    };
    let cancel = Arc::new(AtomicBool::new(false));
    spawn_bench(backend, sender, plan.clone(), Arc::clone(&cancel), None).unwrap();
    state.begin_bench(plan, cancel);
    while state.bench.busy() {
        wait(&mut state, &receiver);
    }
    let stored = load_results::<ResultRow>(directory.path()).unwrap();
    assert_eq!(stored.len(), 1);
    assert_eq!(
        (stored[0].test.as_str(), stored[0].runs),
        ("Code schreiben", 2)
    );
    let text = render(&mut state, 120, 34);
    assert!(text.contains("Ergebnisse (1 von 1)"), "{text}");
    assert!(text.contains("SIMULATION"), "{text}");
}

#[test]
fn running_benchmark_blocks_quitting_and_offers_finished_tests_after_abort() {
    let directory = TempDir::new().unwrap();
    let mut state = open(&directory);
    let plan = start(&mut state);
    assert!(render(&mut state, 80, 24).contains("Warmlauf"));
    state.handle_worker_event(WorkerEvent::BenchProgress(BenchEvent::Run {
        test: 0,
        run: 1,
    }));
    state.handle_worker_event(WorkerEvent::BenchProgress(BenchEvent::Tokens(128)));
    let text = render(&mut state, 80, 24);
    assert!(text.contains("Test 1 von 8 · Lauf 2 von 3"), "{text}");
    assert!(text.contains("▸ Lauf 2"), "{text}");
    assert_eq!(press(&mut state, KeyCode::Char('q')), UiAction::None);
    assert!(state.quit_confirm);
    press(&mut state, KeyCode::Char('n'));
    assert_eq!(state.view, ActiveView::Bench);

    state.handle_worker_event(WorkerEvent::BenchProgress(BenchEvent::TestDone {
        test: 0,
        result: Ok(TestResult::Speed(Box::new(row(&plan.prompts[0].name, "")))),
    }));
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_eq!(state.handle_key(ctrl_c), UiAction::None);
    let run = state.bench.run.as_ref().unwrap();
    assert!(run.cancel.load(Ordering::Relaxed));
    state.handle_worker_event(WorkerEvent::BenchFinished(Ok(false)));
    assert!(render(&mut state, 80, 24).contains("Speichern?"));
    // Ungespeichertes geht nicht ohne Rückfrage verloren.
    assert_eq!(state.handle_key(ctrl_c), UiAction::None);
    assert!(render(&mut state, 80, 24).contains("noch nicht gespeichert"));
    press(&mut state, KeyCode::Esc);
    let UiAction::SaveBench(rows) = press(&mut state, KeyCode::Char('y')) else {
        panic!("fertige Tests sollten gespeichert werden");
    };
    state.save_bench(rows);
    assert_eq!(
        load_results::<ResultRow>(directory.path()).unwrap().len(),
        1
    );
    assert_eq!(state.bench.results.len(), 1);
}

#[test]
fn results_stay_available_when_saving_fails() {
    let directory = TempDir::new().unwrap();
    let mut state = open(&directory);
    fs::write(
        directory.path().join(crate::bench::RESULT_FILE),
        "fremd;x\n",
    )
    .unwrap();
    let rows = FinishedRows::Speed(vec![row("Mathe", "")]);
    state.save_bench(rows.clone());
    assert_eq!(state.bench.unsaved.as_ref().unwrap().rows, rows);
    assert!(render(&mut state, 80, 24).contains("Speichern fehlgeschlagen"));
}

#[test]
fn view_fits_the_smallest_terminal_and_scrolls_results() {
    let directory = TempDir::new().unwrap();
    let rows: Vec<_> = (0..40).map(|n| row(&format!("Test {n}"), "")).collect();
    save(&directory, &rows);
    let mut state = open(&directory);
    for (width, height) in [(60, 22), (80, 24), (200, 60)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("Token/s"), "{text}");
        assert!(text.contains("28,5 ±0,7 !"), "{text}");
        assert!(text.contains("Esc: zurück"), "{text}");
    }
    render(&mut state, 80, 24);
    let results = BenchLayout::compute(state.last_area).results;
    let track = scrollbar_area_for_list(results, 40).unwrap();
    click_in(&mut state, Rect::new(track.x, track.bottom() - 1, 1, 1));
    assert!(render(&mut state, 80, 24).contains("Test 39"));
    let up = MouseEventKind::ScrollUp;
    let before = state.bench.results_table.selected();
    state.handle_mouse(mouse(up, results.x + 5, results.y + 3));
    assert!(state.bench.results_table.selected() < before);
}

#[test]
fn simulated_check_judges_answers_and_keeps_its_own_file() {
    let directory = TempDir::new().unwrap();
    let folder = directory.path().join(PROMPT_DIR);
    fs::create_dir(&folder).unwrap();
    fs::write(folder.join("frei.txt"), "Erzähle etwas.").unwrap();
    fs::write(folder.join("rechnen.txt"), "Was ist 2 + 3?").unwrap();
    fs::write(folder.join("rechnen.antwort.txt"), "5\n").unwrap();
    let mut state = open(&directory);
    state.mode = RunMode::Simulation;
    press(&mut state, KeyCode::Char('m'));
    for (width, height) in [(60, 22), (80, 24), (130, 34)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("Aufgaben (30 von 30)"), "{text}");
        assert!(text.contains("Richtigkeit"), "{text}");
        assert!(text.contains("Lösung: 280"), "{text}");
        assert!(text.contains("[ Modus ]"), "{text}");
        assert!(text.contains("Esc: zurück"), "{text}");
    }
    press(&mut state, KeyCode::Right);
    let text = render(&mut state, 60, 22);
    assert!(text.contains("[-] 16384 [+]"), "{text}");
    // Drei Aufgaben genügen.
    press(&mut state, KeyCode::Char('a'));
    for index in 0..3 {
        state.bench.toggle_test(index);
    }

    let backend = Arc::new(SimulatedRouter::new());
    if backend.running_model().unwrap().is_none() {
        let id = backend.fetch_snapshot().unwrap().models[0].id.clone();
        backend.load_model(&id).unwrap();
        while backend.running_model().unwrap().is_none() {
            thread::sleep(Duration::from_millis(50));
        }
    }
    let (sender, receiver) = mpsc::channel();
    press(&mut state, KeyCode::Enter);
    spawn_bench_prepare(Arc::clone(&backend), sender.clone()).unwrap();
    wait(&mut state, &receiver);
    assert!(render(&mut state, 80, 24).contains("Richtigkeitsprüfung starten"));
    let UiAction::StartBench(plan) = press(&mut state, KeyCode::Enter) else {
        panic!("Prüfung sollte starten");
    };
    assert_eq!((plan.kind, plan.runs), (BenchKind::Check, 1));
    let cancel = Arc::new(AtomicBool::new(false));
    spawn_bench(backend, sender, plan.clone(), Arc::clone(&cancel), None).unwrap();
    state.begin_bench(plan, cancel);
    press(&mut state, KeyCode::Char('m'));
    assert_eq!(state.bench.kind, BenchKind::Check, "gesperrt im Lauf");
    while state.bench.busy() {
        wait(&mut state, &receiver);
    }
    let stored = load_results::<CheckRow>(directory.path()).unwrap();
    assert_eq!((stored.len(), stored[0].tally.total()), (1, 3));
    assert!(
        load_results::<ResultRow>(directory.path())
            .unwrap()
            .is_empty()
    );
    let text = render(&mut state, 130, 34);
    assert!(text.contains("Prüfungen (1 von 1)"), "{text}");
    assert!(text.contains(&stored[0].tally.summary()), "{text}");
    assert!(text.contains("SIMULATION"), "{text}");

    // Derselbe Key warnt; das Ergebnis des anderen Modus bleibt getrennt.
    press(&mut state, KeyCode::Enter);
    let model = RunningModel {
        id: stored[0].model.clone(),
        settings: stored[0].settings.clone(),
    };
    state.handle_worker_event(WorkerEvent::BenchPrepared(Ok(Some(model))));
    assert_eq!(state.bench.start.as_ref().unwrap().replaces, 1);
    press(&mut state, KeyCode::Esc);
    let layout = BenchLayout::compute(state.last_area);
    let buttons = option_buttons(layout.options, false);
    let button = buttons
        .iter()
        .find(|b| b.kind == BenchButton::Kind)
        .unwrap();
    click_in(&mut state, button.rect);
    assert!(render(&mut state, 80, 24).contains("Tests (10 von 10)"));
}

#[test]
fn aborted_check_reports_the_count_and_saves_nothing() {
    let directory = TempDir::new().unwrap();
    let mut state = open(&directory);
    press(&mut state, KeyCode::Char('m'));
    start(&mut state);
    assert!(!render(&mut state, 80, 24).contains("Warmlauf"));
    let tally = crate::bench::Tally {
        cut: 1,
        ..Default::default()
    };
    state.handle_worker_event(WorkerEvent::BenchProgress(BenchEvent::TestDone {
        test: 0,
        result: Ok(TestResult::Check(tally)),
    }));
    assert!(render(&mut state, 80, 24).contains("~ gekürzt"));
    state.handle_worker_event(WorkerEvent::BenchFinished(Ok(false)));
    assert!(state.bench.unsaved.is_none());
    let text = render(&mut state, 130, 34);
    assert!(
        text.contains("0 von 1 richtig, 0 falsch, 1 abgeschnitten"),
        "{text}"
    );
    assert!(!directory.path().join(crate::bench::CHECK_FILE).exists());
}

fn reply(verdict: Verdict, given: &str, text: &str) -> Reply {
    Reply {
        verdict,
        cut_cause: None,
        solution_seen: false,
        given: Some(given.to_owned()),
        thinking: "Erst rechnen".to_owned(),
        text: text.to_owned(),
        predicted_tokens: 312,
        predicted_per_second: Some(28.5),
        prompt_per_second: Some(410.0),
    }
}

#[test]
fn outputs_can_be_read_during_and_after_a_check() {
    let directory = TempDir::new().unwrap();
    let mut state = open(&directory);
    press(&mut state, KeyCode::Char('p'));
    assert!(render(&mut state, 130, 34).contains("nur bei der Richtigkeitsprüfung"));
    press(&mut state, KeyCode::Char('m'));
    press(&mut state, KeyCode::Char('p'));
    assert!(render(&mut state, 130, 34).contains("noch keine Ausgabe"));
    press(&mut state, KeyCode::Char('+'));
    start(&mut state);
    let send = |state: &mut TuiState, reply| {
        let event = BenchEvent::Replied { test: 0, reply };
        state.handle_worker_event(WorkerEvent::BenchProgress(event));
    };
    assert!(render(&mut state, 130, 34).contains("Prompt · MT-Bench"));
    let long = (1..=80)
        .map(|n| format!("Schritt {n}.\n"))
        .collect::<String>();
    send(&mut state, reply(Verdict::Wrong, "270", &long));
    let text = render(&mut state, 130, 34);
    for part in [
        "Ausgabe · Mathe · Lauf 1 von 1",
        "✗ falsch",
        "Lösung:  280",
        "Antwort: 270",
        "Erst rechnen",
        "Schritt 1.",
    ] {
        assert!(text.contains(part), "{part}\n{text}");
    }

    // Blättern und Läufe wechseln, während der Rest noch läuft.
    send(&mut state, reply(Verdict::Correct, "280", "Kurz"));
    press(&mut state, KeyCode::Tab);
    press(&mut state, KeyCode::End);
    let text = render(&mut state, 130, 34);
    assert!(
        text.contains("Schritt 80.") && !text.contains("✗ falsch"),
        "{text}"
    );
    press(&mut state, KeyCode::Right);
    let text = render(&mut state, 130, 34);
    assert!(
        text.contains("Lauf 2 von 2") && text.contains("✓ richtig"),
        "{text}"
    );
    press(&mut state, KeyCode::Char('p'));
    assert!(render(&mut state, 130, 34).contains("Prompt · MT-Bench"));
    press(&mut state, KeyCode::Char('p'));

    // Bleibt nach dem Abbruch, die nächste Prüfung beginnt leer.
    state.handle_worker_event(WorkerEvent::BenchFinished(Ok(false)));
    for (width, height) in [(60, 22), (80, 24)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("Antwort: 280"), "{text}");
        assert!(text.contains("✗ 1/2"), "{text}");
        assert!(text.contains("Esc: zurück"), "{text}");
    }
    start(&mut state);
    assert!(state.bench.replies.is_empty());
}

#[test]
fn long_prompts_scroll_by_key_wheel_and_scrollbar() {
    let directory = TempDir::new().unwrap();
    let mut state = open(&directory);
    // „Lange Eingabe“ ist der letzte Standardtest.
    press(&mut state, KeyCode::End);
    let text = render(&mut state, 100, 30);
    assert!(text.contains("Read the following log"), "{text}");
    let panel = BenchLayout::compute(state.last_area).panel;
    let down = MouseEventKind::ScrollDown;
    state.handle_mouse(mouse(down, panel.x + 3, panel.y + 3));
    assert_eq!(state.bench.panel.offset, 3);
    assert_eq!(state.bench.focus, BenchFocus::Tests);

    let track =
        scrollbar_area_for_list(panel_scroll_area(panel), state.bench.panel.total()).unwrap();
    assert!(track.y > panel.y && track.bottom() < panel.bottom());
    click_in(&mut state, Rect::new(track.x, track.bottom() - 1, 1, 1));
    assert_eq!(state.bench.focus, BenchFocus::Text);
    assert_eq!(state.bench.panel.offset, state.bench.panel.max_offset());
    assert!(render(&mut state, 100, 30).contains("Entry 105"));
    let drag = MouseEventKind::Drag(MouseButton::Left);
    state.handle_mouse(mouse(drag, track.x, track.y));
    assert_eq!(state.bench.panel.offset, 0);

    // Beim Vergrößern bleibt der Text gefüllt, ein anderer Test beginnt oben.
    press(&mut state, KeyCode::End);
    render(&mut state, 200, 60);
    assert_eq!(state.bench.panel.offset, state.bench.panel.max_offset());
    press(&mut state, KeyCode::BackTab);
    press(&mut state, KeyCode::Home);
    render(&mut state, 100, 30);
    assert_eq!(state.bench.panel.offset, 0);
}

fn row_of(model: &str, test: &str, comment: &str) -> ResultRow {
    ResultRow {
        model: model.to_owned(),
        ..row(test, comment)
    }
}

fn check_of(model: &str, wrong: &str) -> CheckRow {
    CheckRow {
        model: model.to_owned(),
        settings: "ctx-size=8192".to_owned(),
        comment: String::new(),
        date: "2026-12-25 18:00".to_owned(),
        build: "b12977".to_owned(),
        runs: 1,
        max_tokens: 2048,
        tasks: 3,
        tally: Tally {
            correct: 2,
            wrong: 1,
            ..Tally::default()
        },
        wrong_tasks: wrong.to_owned(),
        cut_tasks: String::new(),
        generation: Stat::of(&[28.0, 29.0]),
        prompt: Stat::of(&[410.0]),
        disturbed: Disturbed::Yes,
    }
}

#[test]
fn check_shows_the_token_rate_per_task_and_result() {
    let directory = TempDir::new().unwrap();
    save_results(directory.path(), &[check_of("alpha", "Mathe")]).unwrap();
    let mut state = open(&directory);
    press(&mut state, KeyCode::Char('m'));
    for (width, height) in [(60, 22), (80, 24), (130, 34)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("28,5 ±0,7 !"), "{text}");
        assert!(text.contains("andere Anfragen"), "{text}");
    }
    start(&mut state);
    // Schon während des Laufs, nach der ersten Antwort.
    let name = state.bench.check.tests[0].prompt.name.clone();
    for rate in [30.0, 40.0] {
        let reply = Reply {
            predicted_per_second: Some(rate),
            ..reply(Verdict::Correct, "5", "ANSWER: 5")
        };
        state.handle_worker_event(WorkerEvent::BenchProgress(BenchEvent::Replied {
            test: 0,
            reply,
        }));
    }
    assert_eq!(state.bench.reply_rate(&name), Some(35.0));
    let text = render(&mut state, 130, 34);
    assert!(text.contains("35,0"), "{text}");
    assert!(text.contains("Tempo:   30,0 Token/s · 312 Token"), "{text}");
    // Bei knapper Breite bleibt der Name lesbar.
    let text = render(&mut state, 60, 22);
    assert!(!text.contains("35,0"), "{text}");
    assert!(text.contains(&name), "{text}");
}

fn shown(state: &BenchState) -> Vec<(String, String)> {
    let rows = state.shown_results().into_iter();
    rows.map(|row| (row.model.clone(), row.test.clone()))
        .collect()
}

#[test]
fn results_are_filtered_by_model_and_search() {
    let directory = TempDir::new().unwrap();
    let rows = [
        row_of("alpha", "Mathe", "mit MTP"),
        row_of("alpha", "Logik", ""),
        row_of("alpha-q4", "Mathe", ""),
        row_of("beta", "Mathe", ""),
    ];
    save(&directory, &rows);
    let mut state = open(&directory);
    // Vorgabe ist das geladene Modell, genau und nicht nur dem Anfang nach.
    let text = render(&mut state, 130, 34);
    assert!(
        text.contains("Ergebnisse (2 von 4) · alpha (geladen)"),
        "{text}"
    );
    assert_eq!(state.bench.filter.shown_count(), 2);

    press(&mut state, KeyCode::Char('f'));
    assert_eq!(state.bench.filter.shown_count(), 4);
    press(&mut state, KeyCode::Char('f'));
    assert_eq!(shown(&state.bench), [("alpha-q4".into(), "Mathe".into())]);
    press(&mut state, KeyCode::Char('f'));
    assert_eq!(shown(&state.bench), [("beta".into(), "Mathe".into())]);
    press(&mut state, KeyCode::Char('f'));
    assert_eq!(state.bench.filter.shown_count(), 2);

    // Alle Wörter müssen passen; Ziffern und Buchstaben gehören zur Suche.
    press(&mut state, KeyCode::Char('/'));
    for character in "mtp mathe 2026".chars() {
        assert_eq!(press(&mut state, KeyCode::Char(character)), UiAction::None);
    }
    assert_eq!(state.view, ActiveView::Bench);
    assert_eq!(shown(&state.bench), [("alpha".into(), "Mathe".into())]);
    for (width, height) in [(60, 22), (80, 24), (130, 34)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("Suche: mtp mathe 2026▏"), "{text}");
        assert!(text.contains("[ X: Alle ]"), "{text}");
    }
    press(&mut state, KeyCode::Enter);
    assert_eq!(state.bench.filter.shown_count(), 1);
    press(&mut state, KeyCode::Char('/'));
    press(&mut state, KeyCode::Esc);
    assert_eq!(state.bench.filter.shown_count(), 2);
}

#[test]
fn filter_follows_the_loaded_model_and_shows_all_without_one() {
    let directory = TempDir::new().unwrap();
    save(
        &directory,
        &[row_of("alpha", "A", ""), row_of("beta", "B", "")],
    );
    let mut state = open(&directory);
    render(&mut state, 80, 24);
    assert_eq!(shown(&state.bench), [("alpha".into(), "A".into())]);
    state.snapshot = Some(Snapshot::new(vec![entry("beta", ModelState::Loaded)]));
    render(&mut state, 80, 24);
    assert_eq!(shown(&state.bench), [("beta".into(), "B".into())]);
    state.snapshot = Some(Snapshot::new(vec![entry("beta", ModelState::Unloaded)]));
    let text = render(&mut state, 80, 24);
    assert!(text.contains("alle Modelle (keines geladen)"), "{text}");
    assert_eq!(state.bench.filter.shown_count(), 2);
}

#[test]
fn one_or_all_shown_results_can_be_deleted() {
    let directory = TempDir::new().unwrap();
    // Mehr Stellen als in der Datei: Gelöscht wird trotzdem die richtige Zeile.
    let mut precise = row_of("alpha", "A", "");
    precise.generation = Stat::of(&[28.123_456, 29.0]);
    let rows = [
        precise.clone(),
        row_of("alpha", "B", ""),
        row_of("alpha", "C", ""),
        row_of("beta", "D", ""),
    ];
    save(&directory, &rows);
    let mut state = open(&directory);
    state.bench.set_results(rows.to_vec());
    let stored = |directory: &TempDir| -> Vec<String> {
        let rows = load_results::<ResultRow>(directory.path()).unwrap();
        rows.into_iter().map(|row| row.test).collect()
    };

    render(&mut state, 80, 24);
    press(&mut state, KeyCode::Char('x'));
    let text = render(&mut state, 60, 22);
    assert!(text.contains("Dieses Ergebnis löschen"), "{text}");
    // Enter löscht nicht, Esc bricht ab, und die Tabs sind gesperrt.
    assert_eq!(press(&mut state, KeyCode::Enter), UiAction::None);
    press(&mut state, KeyCode::Char('1'));
    assert_eq!(state.view, ActiveView::Bench);
    press(&mut state, KeyCode::Esc);
    assert_eq!(stored(&directory).len(), 4);

    press(&mut state, KeyCode::Delete);
    let UiAction::DeleteBench(rows) = press(&mut state, KeyCode::Char('y')) else {
        panic!("sollte löschen");
    };
    state.delete_bench(rows);
    assert_eq!(stored(&directory), ["B", "C", "D"]);

    // Alle angezeigten per Maus; das andere Modell bleibt.
    render(&mut state, 80, 24);
    let results = BenchLayout::compute(state.last_area).results;
    let button = result_buttons(results)[3].2;
    click_in(&mut state, button);
    let text = render(&mut state, 80, 24);
    assert!(
        text.contains("Alle angezeigten Ergebnisse löschen: 2"),
        "{text}"
    );
    assert!(
        text.contains("Nicht angezeigte bleiben erhalten: 1"),
        "{text}"
    );
    let (delete, _) =
        popup_button_rects(bench_popup_area(state.last_area), DELETE_LABEL, KEEP_LABEL);
    let UiAction::DeleteBench(rows) = click_in(&mut state, delete) else {
        panic!("sollte löschen");
    };
    state.delete_bench(rows);
    assert_eq!(stored(&directory), ["D"]);
    assert!(render(&mut state, 80, 24).contains("Nichts passt zum Filter"));
}

#[test]
fn correctness_results_have_the_same_filter_and_deletion() {
    let directory = TempDir::new().unwrap();
    let mut rows = [
        check_of("alpha", "Logik"),
        check_of("alpha", "Mathe"),
        check_of("beta", "Mathe"),
    ];
    rows[1].comment = "zweiter".to_owned();
    save_results(directory.path(), &rows).unwrap();
    save(&directory, &[row("A", "")]);
    let mut state = open(&directory);
    press(&mut state, KeyCode::Char('m'));
    let text = render(&mut state, 80, 24);
    assert!(text.contains("Prüfungen (2 von 3)"), "{text}");
    press(&mut state, KeyCode::Char('/'));
    for character in "mathe".chars() {
        press(&mut state, KeyCode::Char(character));
    }
    press(&mut state, KeyCode::Enter);
    press(&mut state, KeyCode::Char('X'));
    let UiAction::DeleteBench(rows) = press(&mut state, KeyCode::Char('y')) else {
        panic!("sollte löschen");
    };
    state.delete_bench(rows);
    let left = load_results::<CheckRow>(directory.path()).unwrap();
    let left: Vec<_> = left
        .iter()
        .map(|row| (&*row.model, &*row.wrong_tasks))
        .collect();
    assert_eq!(left, [("alpha", "Logik"), ("beta", "Mathe")]);
    // Die Datei der anderen Art bleibt unberührt.
    assert_eq!(
        load_results::<ResultRow>(directory.path()).unwrap().len(),
        1
    );
}

#[test]
fn deleting_waits_for_the_run_and_respects_foreign_changes() {
    let directory = TempDir::new().unwrap();
    save(&directory, &[row("A", "")]);
    let mut state = open(&directory);
    start(&mut state);
    press(&mut state, KeyCode::Char('X'));
    assert!(state.bench.delete.is_none());
    state.bench.run = None;

    // Inzwischen steht etwas anderes in der Datei.
    let file = directory.path().join(ResultRow::FILE);
    fs::remove_file(&file).unwrap();
    save(&directory, &[row("B", "")]);
    press(&mut state, KeyCode::Char('X'));
    let UiAction::DeleteBench(rows) = press(&mut state, KeyCode::Char('y')) else {
        panic!("sollte löschen");
    };
    state.delete_bench(rows);
    assert!(render(&mut state, 100, 24).contains("inzwischen geändert"));
    assert_eq!(
        load_results::<ResultRow>(directory.path()).unwrap().len(),
        1
    );

    // Eine unlesbare Datei bleibt, wie sie ist.
    fs::write(&file, "fremd;anders\r\n").unwrap();
    assert!(delete_results(directory.path(), &[row("B", "")]).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), "fremd;anders\r\n");
}

#[test]
fn cut_replies_name_their_cause() {
    let directory = TempDir::new().unwrap();
    for (cause, word, explanation) in [
        (CutCause::Loop, "~ Loop", "Schleife"),
        (CutCause::ServerLimit, "~ Limit", "ctx-size"),
        (CutCause::Length, "~ gekürzt", "Höchstlänge erreicht"),
    ] {
        let mut state = open(&directory);
        press(&mut state, KeyCode::Char('m'));
        press(&mut state, KeyCode::Char('p'));
        start(&mut state);
        let reply = Reply {
            cut_cause: Some(cause),
            solution_seen: true,
            ..reply(Verdict::Cut, "", "noch einmal prüfen")
        };
        let tally = crate::bench::Tally {
            cut: 1,
            ..Default::default()
        };
        for event in [
            BenchEvent::Replied { test: 0, reply },
            BenchEvent::TestDone {
                test: 0,
                result: Ok(TestResult::Check(tally)),
            },
        ] {
            state.handle_worker_event(WorkerEvent::BenchProgress(event));
        }
        assert!(render(&mut state, 60, 22).contains(word), "{word}");
        let text = render(&mut state, 130, 34);
        for part in [word, explanation, "Die Lösung kommt im Text schon vor."] {
            assert!(text.contains(part), "{part}\n{text}");
        }
    }
}
