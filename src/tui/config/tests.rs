use super::*;
use crate::tui::tests::*;
use std::fs;
use tempfile::TempDir;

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
    // alpha ist geladen: Der Dialog sagt das Entladen an, auch bei Mindestgröße.
    let text = render(&mut state, MIN_WIDTH, MIN_HEIGHT);
    assert!(text.contains("alpha ist aktiv und wird"), "{text}");
    assert!(text.contains(CONFIG_CONFIRM_LABEL), "{text}");
    assert_eq!(
        fs::read_to_string(&models_path).unwrap(),
        "[alpha]\nc = 4096\n",
        "vor der Bestätigung darf nichts geschrieben werden"
    );

    let action = state.handle_key(key(KeyCode::Char('y')));
    let UiAction::SaveConfig(edit) = action else {
        panic!("Speichern erwartet, erhalten: {action:?}");
    };
    let unchanged = ConfigEditDialog {
        input: "4096".to_owned(),
        ..edit.clone()
    };
    assert!(state.unload_warning(&unchanged).is_none());
    state.save_config_edit(unchanged);
    assert!(state.reload.is_none(), "ohne Änderung kein Neueinlesen");
    state.save_config_edit(edit);
    assert!(state.reload.as_ref().is_some_and(|request| request.due));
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
fn needs_request_reads_model_section_before_global_values() {
    let directory = TempDir::new().expect("Tempdir");
    let models_path = directory.path().join("models.ini");
    fs::write(
        &models_path,
        "[*]\nctx-size = 8192\ncache-type-k = q8_0\n\n[alpha]\nmodel = /m/a.gguf\nc = 4096\nmmproj = /m/p.gguf\nspec-type = draft-mtp\n\n[beta]\nmodel = /m/b.gguf\n\n[ohne]\ntemp = 1\n",
    )
    .expect("models.ini schreiben");
    let mut state = TuiState::new();
    state.configure_files(Some(models_path), None);
    let (seq, models) = state.config.take_needs_request().expect("Schätzung fällig");
    assert!(state.config.take_needs_request().is_none(), "nur einmal");
    let [(alpha, a), (beta, b)] = &models[..] else {
        panic!("{models:?}");
    };
    assert_eq!((alpha.as_str(), beta.as_str()), ("alpha", "beta"));
    assert_eq!((a.context, b.context), (Some(4096), Some(8192)));
    assert_eq!(a.extra, [PathBuf::from("/m/p.gguf")]);
    assert!(a.built_in_mtp && !b.built_in_mtp);
    assert_eq!(b.cache, hf::CacheTypes::from_names(Some("q8_0"), None));

    let need = hf::VramNeed {
        file_bytes: 1,
        required_bytes: 2,
        with_context: true,
    };
    let needs = ModelNeeds::from([("alpha".to_owned(), need)]);
    state.config.apply_needs(seq.wrapping_sub(1), needs.clone());
    assert!(state.config.needs.is_empty(), "veraltetes Ergebnis");
    state.config.apply_needs(seq, needs);
    assert_eq!(state.config.needs.len(), 1);
}
