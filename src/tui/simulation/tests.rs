use super::*;
use crate::simulation::{SimulatedRouter, SimulationSandbox};
use crate::tui::tests::{entry, key, open_download_confirming, render, run_delete, state_with};

/// TUI in der Simulation, mit Beispieldateien wie beim Start mit `--simulation`.
fn simulation_state() -> (TuiState, SimulationSandbox) {
    let sandbox = SimulationSandbox::create().expect("Sandbox");
    let mut state = state_with(Snapshot::new(vec![entry(
        "sim-qwen3-8b",
        ModelState::Unloaded,
    )]));
    state.mode = RunMode::Simulation;
    state.configure_files(
        Some(sandbox.models_dir().join("models.ini")),
        Some(sandbox.opencode_jsonc()),
    );
    state.models_dir = Some(sandbox.models_dir());
    (state, sandbox)
}

#[test]
fn download_plan_targets_only_the_sandbox() {
    let (mut state, sandbox) = simulation_state();
    open_download_confirming(&mut state);
    let UiAction::StartDownload(plan) = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Simulation sollte gestartet werden");
    };
    assert_eq!(plan.model_id, "model-Q4_K_M");
    assert_eq!(plan.models_dir, hf::absolute_path(&sandbox.models_dir()));
    assert_eq!(
        plan.opencode_jsonc,
        hf::absolute_path(&sandbox.opencode_jsonc())
    );
    assert_eq!(plan.files.len(), 2);
}

#[test]
fn parameters_are_editable_and_labelled() {
    let (mut state, _sandbox) = simulation_state();
    assert!(!state.llama_entries().is_empty());
    assert!(!state.opencode_entries().is_empty());

    state.focus = Focus::LlamaParams;
    state.handle_key(key(KeyCode::Enter));
    assert!(render(&mut state, 100, 30).contains("(SIMULATION)"));
    state.handle_key(key(KeyCode::Char('1')));
    state.handle_key(key(KeyCode::Enter));
    let UiAction::SaveConfig(edit) = state.handle_key(key(KeyCode::Enter)) else {
        panic!("Speichern sollte ausgelöst werden");
    };
    state.save_config_edit(edit);
    let notice = state.notice.as_ref().expect("Meldung");
    assert!(notice.text.starts_with("SIMULATION"), "{}", notice.text);
}

#[test]
fn delete_is_labelled_and_removes_sample_files() {
    let (mut state, sandbox) = simulation_state();
    state.handle_key(key(KeyCode::Char('x')));
    assert!(render(&mut state, 100, 30).contains("(SIMULATION)"));
    let action = state.handle_key(key(KeyCode::Char('y')));
    run_delete(&mut state, action, SimulatedRouter::new());
    let notice = state.notice.as_ref().expect("Meldung");
    assert!(notice.text.starts_with("SIMULATION"), "{}", notice.text);
    assert!(!sandbox.models_dir().join("sim-qwen3-8b").exists());
}

#[test]
fn live_mode_keeps_titles_and_notices_unchanged() {
    assert_eq!(RunMode::Live.title("Bestätigung"), "Bestätigung");
    assert_eq!(RunMode::Live.file_change_notice("x".to_owned()), "x");
    assert!(RunMode::Live.download_texts().banner.is_none());
}

fn file(name: &str, size: u64) -> RemoteFile {
    RemoteFile {
        path: name.to_owned(),
        file_name: name.to_owned(),
        size,
        sha256: None,
    }
}

fn plan() -> DownloadPlan {
    DownloadPlan {
        repo: "synthetic/repo".to_owned(),
        model_id: "sim-model".to_owned(),
        display_name: "Sim".to_owned(),
        context_limit: 4096,
        output_limit: 4096,
        models_dir: PathBuf::from("/simulation/models"),
        models_ini: PathBuf::from("/simulation/models.ini"),
        opencode_jsonc: PathBuf::from("/simulation/opencode.jsonc"),
        opencode_provider: "DeepThought".to_owned(),
        files: vec![file("a-00001.gguf", 60), file("a-00002.gguf", 40)],
        mmproj: Some(file("mmproj.gguf", 10)),
        mtp: hf::MtpChoice::Off,
    }
}

#[test]
fn simulated_download_reports_monotone_progress_to_100_percent() {
    let mut seen = Vec::new();
    let cancel = AtomicBool::new(false);
    let outcome = run_simulated_download(&plan(), &cancel, Duration::ZERO, &mut |p| seen.push(p))
        .expect("Simulation erfolgreich");

    let transfer: Vec<_> = seen
        .iter()
        .filter(|p| p.phase == HfPhase::Downloading)
        .collect();
    assert_eq!(transfer.len(), TRANSFER_STEPS as usize);
    assert!(
        transfer
            .windows(2)
            .all(|w| w[0].overall_done <= w[1].overall_done)
    );
    let last = transfer.last().unwrap();
    assert_eq!(last.overall_done, last.overall_total);
    assert_eq!(last.overall_total, 110);
    assert!(seen.iter().any(|p| p.phase == HfPhase::Registering));

    assert_eq!(outcome.model_id, "sim-model");
    assert_eq!(outcome.verified_files.len(), 3);
    assert!(outcome.router_hint.starts_with("SIMULATION"));
}

#[test]
fn simulated_download_switches_file_at_boundary() {
    let files_owned = [file("a", 60), file("b", 40)];
    let files: Vec<&RemoteFile> = files_owned.iter().collect();
    assert_eq!(file_position(&files, 30), (0, "a".to_owned(), 30, 60));
    assert_eq!(file_position(&files, 60), (1, "b".to_owned(), 0, 40));
    assert_eq!(file_position(&files, 100), (1, "b".to_owned(), 40, 40));
}

#[test]
fn cancel_before_start_writes_nothing_and_reports_error() {
    let cancel = AtomicBool::new(true);
    let error =
        run_simulated_download(&plan(), &cancel, Duration::ZERO, &mut |_| {}).expect_err("Abbruch");
    assert_eq!(error.phase, HfPhase::Downloading);
    assert!(error.message.contains("Simulation"));
}
