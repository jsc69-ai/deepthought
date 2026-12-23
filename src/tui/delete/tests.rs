use super::*;
use crate::tui::tests::*;
use std::fs;
use tempfile::TempDir;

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
    for (width, height) in [(MIN_WIDTH, MIN_HEIGHT), (124, 34)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("nicht rückgängig"), "{width}x{height}");
        assert!(text.contains(DELETE_CONFIRM_LABEL), "{width}x{height}");
    }

    // Abbrechen ändert nichts.
    assert_eq!(state.handle_key(key(KeyCode::Char('n'))), UiAction::None);
    assert!(state.delete_confirm.is_none());
    assert!(directory.path().join("models/gone/gone.gguf").exists());

    state.handle_key(key(KeyCode::Char('x')));
    // Die Ansicht dahinter ruht, auch die automatische Aktualisierung.
    assert!(state.dialog_open());
    assert!(!state.auto_refresh_allowed());
    // Enter löscht nicht; der Dialog bleibt offen.
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(state.delete_confirm.is_some());
    let action = state.handle_key(key(KeyCode::Char('y')));
    assert!(state.delete_confirm.is_none());
    let backend = ScriptedBackend::new(vec![Snapshot::new(vec![entry(
        "gone",
        ModelState::Unloaded,
    )])]);
    run_delete(&mut state, action, backend);
    assert!(!directory.path().join("models/gone").exists());
    let ini = fs::read_to_string(directory.path().join("models/models.ini")).unwrap();
    assert!(ini.contains("[keep]") && !ini.contains("[gone]"));
    let json = fs::read_to_string(directory.path().join("opencode.jsonc")).unwrap();
    assert!(json.contains("\"keep\"") && !json.contains("\"gone\""));
    let notice = state.notice.as_ref().expect("Meldung");
    assert!(notice.text.contains("entfernt"), "Meldung: {}", notice.text);
    assert_eq!(
        state.reload,
        Some(ReloadRequest {
            expected: Some(ReloadExpectation::Removed("gone".to_owned())),
            due: true,
        })
    );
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
fn delete_is_refused_if_the_model_was_loaded_while_the_dialog_was_open() {
    let (mut state, directory) = delete_fixture(ModelState::Unloaded);
    state.handle_key(key(KeyCode::Char('x')));
    let action = state.handle_key(key(KeyCode::Char('y')));
    let backend =
        ScriptedBackend::new(vec![Snapshot::new(vec![entry("gone", ModelState::Loaded)])]);
    run_delete(&mut state, action, backend);
    let notice = state.notice.as_ref().expect("Meldung");
    assert_eq!(notice.kind, NoticeKind::Error);
    assert!(state.reload.is_none());
    assert!(
        notice.text.contains("inzwischen geladen"),
        "{}",
        notice.text
    );
    assert!(directory.path().join("models/gone/gone.gguf").exists());
}

#[test]
fn delete_needs_a_known_status_and_blocks_input_while_running() {
    let (mut state, _directory) = delete_fixture(ModelState::Unloaded);
    state.status_error = Some("test".to_owned());
    state.handle_key(key(KeyCode::Char('x')));
    assert!(state.delete_confirm.is_none());
    let notice = state.notice.as_ref().expect("Meldung");
    assert!(notice.text.contains("Status ist unbekannt"));

    state.status_error = None;
    state.begin_delete("gone".to_owned());
    assert_eq!(state.handle_key(key(KeyCode::Char('q'))), UiAction::None);
    assert!(!state.auto_refresh_allowed());
    assert!(render(&mut state, 100, 30).contains("Löschen läuft"));
}
