use super::*;
use crate::tui::tests::*;
use std::fs;
use tempfile::TempDir;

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
    assert!(repo_text.contains("Downloads (30 Tage): 1234"));
    assert!(repo_text.contains("Likes: 56"));
    assert!(repo_text.contains("Tags: chat"));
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
        router_hint: "Hinweis zum Router".to_owned(),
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
    assert_eq!(
        state.reload.as_ref().and_then(|r| r.expected.clone()),
        Some(ReloadExpectation::Listed("my-model".to_owned()))
    );
    let text = render(&mut state, 120, 30);
    assert!(text.contains("Download erfolgreich und SHA256-verifiziert"));
    assert!(text.contains("Modell-ID: my-model"));
    assert!(text.contains("Hinweis zum Router"));
    assert_eq!(
        fs::read_to_string(&config_models_path).expect("models.ini lesen"),
        before,
        "TUI-Registrierung selbst erfolgt im Worker; Event darf Dateien nicht anfassen"
    );
    // Das Ergebnis des Neueinlesens ersetzt den Hinweis in der Download-Ansicht.
    state.fail_reload("Sperre belegt");
    assert!(render(&mut state, 120, 30).contains("Sperre belegt"));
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
    first.gated = None;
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
    assert!(text.contains("Zugang: nur nach Freigabe durch den Anbieter · privat"));
    assert!(text.contains("Pipeline: text-generation · Bibliothek: gguf"));
    assert!(text.contains("Downloads (30 Tage): 12345 · Likes: 56"));
    assert!(text.contains("Tags: chat"));

    state.download.selected_result = 0;
    let text = render(&mut state, 100, 26);
    assert!(text.contains("Auswahl: prism-ml/Ternary-Bonsai-2.5-27B-GGUF"));
    assert!(text.contains("Downloads (30 Tage): 1987024 · Likes: 1739"));
    assert!(text.contains("Tags: llama.cpp, ternary, 2-bit"));

    state.download.search_results[0]
        .tags
        .push("sehr-langes-tag-zur-pruefung-der-kuerzung-in-schmalen-terminals".to_owned());
    let narrow = render(&mut state, 60, 22);
    assert!(narrow.contains("…"), "lange Inhalte sollten gekürzt werden");
    assert!(narrow.lines().all(|line| line.chars().count() <= 60));
}

#[test]
fn search_details_show_everything_and_shrink_before_the_list_does() {
    let (mut state, _directory, _, _) = download_fixture();
    state.view = ActiveView::Download;
    state.download.phase = DownloadUiPhase::RepoResults;
    let full = RepoSummary {
        architecture: Some("qwen3".to_owned()),
        parameters: Some(8_190_735_360),
        context_length: Some(40960),
        supports_tools: Some(true),
        quantizations: vec!["Q4_K_M".to_owned(), "Q8_0".to_owned()],
        has_mmproj: true,
        license: Some("apache-2.0".to_owned()),
        languages: vec!["de".to_owned()],
        base_models: vec!["owner/basis".to_owned()],
        downloads_all_time: Some(99_999),
        modified: Some("2025-11-01".to_owned()),
        tags: ["license:apache-2.0", "de", "base_model:owner/basis", "chat"]
            .map(str::to_owned)
            .to_vec(),
        ..download_repo_summary()
    };
    let empty = RepoSummary {
        id: "owner/leer".to_owned(),
        ..RepoSummary::default()
    };
    state.download.search_results = std::iter::once(full)
        .chain(std::iter::repeat_n(empty, 11))
        .collect();

    let text = render(&mut state, 124, 34);
    for expected in [
        "Architektur: qwen3 · Parameter: 8,2 Mrd. · Kontext: 40960 · Tools: ja",
        "mmproj vorhanden · Quantisierungen: Q4_K_M, Q8_0",
        "Lizenz: apache-2.0 · Sprachen: de",
        "Basismodell: owner/basis",
        "gesamt: 99999",
        "Geändert: 01.11.2025",
        "Tags: chat",
    ] {
        assert!(text.contains(expected), "{expected} fehlt:\n{text}");
    }

    assert!(
        !text.contains("Dieser Rechner"),
        "ohne Speicherwerte keine Zeile"
    );
    state.handle_worker_event(WorkerEvent::HostMemory(HostMemory {
        vram_total: Some(11 << 30),
        ram_available: Some(28 << 30),
    }));
    assert!(
        render(&mut state, 124, 34).contains("Dieser Rechner (geschätzt): GPU bis Q8_0 (~8,1 GiB)")
    );

    // In der Simulation nimmt der Hinweis oben zusätzlich Platz weg.
    state.mode = RunMode::Simulation;
    let text = render(&mut state, MIN_WIDTH, MIN_HEIGHT);
    assert!(text.contains("Architektur: qwen3"), "{text}");
    assert!(text.matches("owner/leer").count() >= 3, "{text}");

    state.download.selected_result = 11;
    let text = render(&mut state, 124, 34);
    assert!(text.contains("Keine Angaben."), "{text}");
    let UiAction::HfList { context_length, .. } = ({
        state.download.selected_result = 0;
        state.handle_key(key(KeyCode::Enter))
    }) else {
        panic!("Repository sollte geladen werden");
    };
    assert_eq!(context_length, Some(40960));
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

#[test]
fn quantizations_are_ranked_for_this_computer_and_follow_the_mmproj() {
    const GIB: u64 = 1024 * 1024 * 1024;
    let (mut state, directory, _, _) = download_fixture();
    let ini = directory.path().join("speicher.ini");
    fs::write(&ini, "[*]\ncache-type-k = q8_0\ncache-type-v = q8_0\n").unwrap();
    state.configure_files(Some(ini), None);
    state.view = ActiveView::Download;
    state.download.phase = DownloadUiPhase::LoadingRepo;
    state.download.repo = Some("owner/model".to_owned());
    state.download.search_results = vec![RepoSummary {
        parameters: Some(8_190_735_360),
        ..download_repo_summary()
    }];
    let quant = |name: &str, size: f64| {
        let size = (size * GIB as f64) as u64;
        let file_name = format!("{name}.gguf");
        Quantization {
            name: name.to_owned(),
            files: vec![hf::RemoteFile {
                path: file_name.clone(),
                file_name,
                size,
                sha256: None,
            }],
            total_size: size,
            shards: 1,
            built_in_mtp: false,
        }
    };
    let mut files = download_repo_files();
    files.mmproj_files[0].size = 14 * GIB / 10;
    files.quantizations = vec![
        quant("m-BF16", 15.3),
        quant("m-Q2_K", 3.1),
        quant("m-Q4_K_M", 4.7),
        quant("m-Q5_K_M", 5.45),
        quant("m-Q8_0", 8.1),
        quant("m-F32", 30.5),
    ];
    let header = hf::GgufHeader {
        architecture: Some("qwen3".to_owned()),
        context_length: Some(40960),
        block_count: Some(36),
        head_count: vec![32],
        head_count_kv: vec![8],
        key_length: Some(128),
        value_length: Some(128),
        ..hf::GgufHeader::default()
    };
    files.header = Some(("m-Q5_K_M.gguf".to_owned(), Box::new(header)));
    state.handle_worker_event(WorkerEvent::HostMemory(HostMemory {
        vram_total: Some(11 * GIB),
        ram_available: Some(20 * GIB),
    }));
    let seq = state.download.seq;
    state.handle_worker_event(WorkerEvent::HfRepo {
        seq,
        result: Ok(files),
    });

    let selected = |state: &TuiState| state.download.selected_quantization().unwrap().name.clone();
    assert_eq!(
        selected(&state),
        "m-Q5_K_M",
        "bester Vorschlag vorausgewählt"
    );
    let text = render(&mut state, 124, 34);
    for expected in [
        "Dieser Rechner: 11,0 GiB VRAM · 20,0 GiB RAM frei · qwen3 · Kontext bis 40k",
        "> 1  Q5_K_M",
        "GPU · Kontext 40k · Qualität sehr gut",
        "GPU+RAM, langsam",
        "zu groß",
        "Auswahl: m-Q5_K_M",
        "Datei 5,4 + Kontext 3,0 + Reserve 1,5 = 9,9 GiB",
    ] {
        assert!(text.contains(expected), "{expected} fehlt:\n{text}");
    }
    let last = text.lines().find(|line| line.contains("zu groß")).unwrap();
    assert!(last.contains("–  F32"), "ohne Rang: {last}");

    // Mit mmproj wird neu gerechnet, die Auswahl bleibt auf derselben Datei.
    state.handle_key(key(KeyCode::Down));
    let before = selected(&state);
    state.handle_key(key(KeyCode::Char('m')));
    assert_eq!(selected(&state), before);
    assert!(render(&mut state, 124, 34).contains("+ mmproj 1,4 +"));

    let small = render(&mut state, MIN_WIDTH, MIN_HEIGHT);
    assert!(
        small.contains("Bedarf") && small.contains("mmproj (m"),
        "{small}"
    );

    // Der Kopf dieser Datei ist bekannt: direkt zur Bestätigung.
    state.handle_key(key(KeyCode::Home));
    while selected(&state) != "m-Q5_K_M" {
        state.handle_key(key(KeyCode::Down));
    }
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert_eq!(state.download.phase, DownloadUiPhase::Confirming);
    assert_eq!(state.download.form.context_limit, "40960");
}

#[test]
fn quantizations_without_estimate_stay_sorted_by_name() {
    let (mut state, _directory, _, _) = download_fixture();
    open_download_confirming(&mut state);
    state.handle_key(key(KeyCode::Esc));
    let text = render(&mut state, 100, 30);
    assert!(text.contains("VRAM unbekannt"), "{text}");
    assert!(text.contains("Dateikopf nicht lesbar"));
    assert!(text.contains("keine Einschätzung"));
}

#[test]
fn mtp_is_preselected_counted_and_can_be_switched_off_everywhere() {
    const MIB: u64 = 1024 * 1024;
    let (mut state, _directory, _, _) = download_fixture();
    let draft = hf::RemoteFile {
        path: "MTP/mtp-model-Q8_0.gguf".to_owned(),
        file_name: "mtp-model-Q8_0.gguf".to_owned(),
        size: 512 * MIB,
        sha256: Some("d".repeat(64)),
    };
    open_download_confirming(&mut state);
    state.handle_key(key(KeyCode::Esc));
    let without = render(&mut state, 124, 34);
    assert!(
        without.contains("MTP: bietet dieses Modell nicht"),
        "{without}"
    );

    let files = state.download.repo_files.as_mut().unwrap();
    files.mtp_files = vec![draft.clone()];
    files.quantizations[0].total_size = 5 * 1024 * MIB;
    files.header = Some((
        "anderer-kopf.gguf".to_owned(),
        Box::new(hf::GgufHeader {
            context_length: Some(32768),
            block_count: Some(36),
            head_count: vec![32],
            head_count_kv: vec![8],
            key_length: Some(128),
            value_length: Some(128),
            ..hf::GgufHeader::default()
        }),
    ));
    state.download.search_results[0].parameters = Some(8_190_735_360);
    state.download.memory = HostMemory {
        vram_total: Some(24 * 1024 * MIB),
        ram_available: Some(28 * 1024 * MIB),
    };
    state.rank_quantizations();
    let text = render(&mut state, 124, 34);
    assert!(text.contains("+ MTP 0,5 +"), "{text}");
    assert!(
        text.contains("MTP (t wechselt): mtp-model-Q8_0.gguf"),
        "{text}"
    );
    assert!(text.contains("Qualität gut · MTP"), "{text}");
    assert!(render(&mut state, MIN_WIDTH, MIN_HEIGHT).contains("MTP (t wechselt)"));

    state.handle_key(key(KeyCode::Char('t')));
    let text = render(&mut state, 124, 34);
    assert!(text.contains("MTP (t wechselt): ohne"), "{text}");
    assert!(!text.contains("+ MTP"), "{text}");
    state.handle_key(key(KeyCode::Char('t')));
    assert_eq!(
        state.download.mtp_choice(),
        hf::MtpChoice::File(draft.clone())
    );

    // Formular: letztes Feld, Tippen ändert nichts, Rücktaste schaltet ab.
    state.initialize_download_form(32768);
    state.handle_key(key(KeyCode::Up));
    assert_eq!(state.download.form_field, MTP_FIELD);
    state.handle_key(key(KeyCode::Char('x')));
    let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
    let mmproj = state.download.form.mmproj.clone();
    state.handle_key(ctrl_u);
    assert_eq!(state.download.form.mmproj, mmproj);
    let text = render(&mut state, 124, 40);
    assert!(text.contains("> MTP: [‹ mtp-model-Q8_0.gguf ›"), "{text}");
    assert!(text.contains("spec-type = draft-mtp · model-draft = …/mtp-model-Q8_0.gguf"));
    assert_eq!(
        state.build_download_plan().unwrap().mtp,
        hf::MtpChoice::File(draft)
    );

    state.handle_key(key(KeyCode::Backspace));
    assert_eq!(state.build_download_plan().unwrap().mtp, hf::MtpChoice::Off);
    assert!(!render(&mut state, 124, 40).contains("spec-type"));
}
