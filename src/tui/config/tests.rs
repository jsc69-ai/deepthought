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

    assert_eq!(
        state.handle_key(key(KeyCode::Enter)),
        UiAction::LoadLlamaOptions
    );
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

    assert_eq!(
        state.handle_mouse(click(column, row)),
        UiAction::LoadLlamaOptions
    );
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

    assert_eq!(
        state.handle_mouse(click(column, row)),
        UiAction::LoadLlamaOptions
    );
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

const HELP: &str = "\
----- common params -----

-c,    --ctx-size N                     synthetic context size
-ctk,  --cache-type-k TYPE              synthetic cache type
                                        allowed values: f16, q8_0
--temp, --temperature N                 synthetic temperature
--threads N                             synthetic cache of threads
";

/// Hauptfenster mit beiden Dateien, Fokus auf der Liste `pane`.
fn param_state(directory: &TempDir, pane: Focus) -> TuiState {
    let mut state = state_with(snapshot_ab());
    state.configure_files(
        Some(write_models_ini(directory)),
        Some(write_opencode_jsonc(directory)),
    );
    state.focus = pane;
    render(&mut state, 120, 36);
    state
}

fn press(state: &mut TuiState, codes: &[KeyCode]) -> UiAction {
    let mut action = UiAction::None;
    for code in codes {
        action = state.handle_key(key(*code));
        // Wie die Ereignisschleife, nur ohne eigenen Thread.
        match action.clone() {
            UiAction::SaveConfig(edit) => state.save_config_edit(edit),
            UiAction::MoveParam(request) => state.save_param_move(&request),
            UiAction::LoadLlamaOptions => state.handle_worker_event(WorkerEvent::LlamaOptions(Ok(
                crate::params::parse_llama_help(HELP),
            ))),
            _ => {}
        }
    }
    action
}

fn type_text(state: &mut TuiState, text: &str) {
    for character in text.chars() {
        press(state, &[KeyCode::Char(character)]);
    }
}

fn ini(directory: &TempDir) -> String {
    fs::read_to_string(directory.path().join("models.ini")).unwrap()
}

fn jsonc(directory: &TempDir) -> String {
    fs::read_to_string(directory.path().join("opencode.jsonc")).unwrap()
}

#[test]
fn new_llama_parameter_is_searched_explained_and_written() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    let before = ini(&directory);
    press(&mut state, &[KeyCode::Char('n')]);
    let text = render(&mut state, 120, 36);
    assert!(text.contains("Neuer Parameter · llama"), "{text}");
    assert!(text.contains("[*] 65536"), "geerbter Wert: {text}");
    assert!(text.contains("✓ 0.7"), "temp unter temperature: {text}");
    assert!(text.contains("synthetic context size"), "{text}");
    assert!(text.contains("65536 (aus [*])"), "{text}");
    assert!(text.contains("Tippen: Suchen"), "Hinweise sichtbar: {text}");

    // Buchstaben suchen, auch solche mit Bedeutung im Hauptfenster.
    type_text(&mut state, "cache");
    let text = render(&mut state, 80, 24);
    assert!(
        text.contains("2 von 4"),
        "Treffer im Namen und Text: {text}"
    );
    assert!(text.contains("synthetic cache type"), "{text}");
    press(&mut state, &[KeyCode::Enter, KeyCode::Down, KeyCode::Down]);
    let text = render(&mut state, 60, 22);
    assert!(text.contains("[alpha] cache-type-k"), "{text}");
    assert!(text.contains("> q8_0"), "{text}");
    press(&mut state, &[KeyCode::Enter]);
    assert_eq!(ini(&directory), before, "erst nach Bestätigung schreiben");
    press(&mut state, &[KeyCode::Enter]);
    assert_eq!(
        ini(&directory),
        before.replace("top-p = 0.95\n", "top-p = 0.95\ncache-type-k = q8_0\n")
    );
    assert!(!state.dialog_open());
    assert!(state.reload.is_some(), "Modellliste neu einlesen");
    let entries = state.llama_entries();
    assert_eq!(entries[state.llama_selected].key, "cache-type-k");
}

#[test]
fn picker_edits_existing_values_and_adds_global_ones() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    press(&mut state, &[KeyCode::Char('n')]);
    type_text(&mut state, "temperature");
    press(&mut state, &[KeyCode::Enter]);
    let edit = state.edit.as_ref().expect("Werteingabe");
    assert_eq!(edit.change, ConfigChange::Edit);
    assert_eq!(edit.input, "0.7", "vorhandene Schreibweise temp");
    // Zurück zur Auswahl, dann für alle Modelle.
    press(&mut state, &[KeyCode::Esc]);
    assert!(state.edit.is_none() && state.picker.is_some());
    press(&mut state, &[KeyCode::Tab, KeyCode::Enter]);
    type_text(&mut state, "0.5");
    press(&mut state, &[KeyCode::Enter]);
    let text = render(&mut state, 80, 24);
    assert!(text.contains("gilt für alle Modelle"), "{text}");
    press(&mut state, &[KeyCode::Char('y')]);
    let content = ini(&directory);
    let (global, alpha) = content.split_once("[alpha]").unwrap();
    assert!(global.contains("temperature = 0.5"), "{content}");
    assert!(alpha.contains("temp = 0.7"), "{content}");
}

#[test]
fn list_errors_unknown_and_sensitive_names_are_handled() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    let before = ini(&directory);
    assert_eq!(
        state.handle_key(key(KeyCode::Char('n'))),
        UiAction::LoadLlamaOptions
    );
    assert!(render(&mut state, 60, 22).contains("Liste wird gelesen"));
    state.handle_worker_event(WorkerEvent::LlamaOptions(Err("Testfehler.".to_owned())));
    let text = render(&mut state, 60, 22);
    assert!(text.contains("Testfehler."), "{text}");

    type_text(&mut state, "api-token");
    press(&mut state, &[KeyCode::Enter]);
    assert!(state.edit.is_none());
    assert!(render(&mut state, 120, 36).contains("--stdin"));

    for _ in 0.."api-token".len() {
        press(&mut state, &[KeyCode::Backspace]);
    }
    type_text(&mut state, "--neu-x");
    assert!(render(&mut state, 120, 36).contains("startet das Modell"));
    press(&mut state, &[KeyCode::Enter]);
    type_text(&mut state, "1");
    // Eine Änderung von außen verhindert das Schreiben.
    let path = directory.path().join("models.ini");
    fs::write(&path, format!("{before}# extern\n")).unwrap();
    press(&mut state, &[KeyCode::Enter, KeyCode::Enter]);
    assert_eq!(ini(&directory), format!("{before}# extern\n"));
    assert!(state.edit.as_ref().is_some_and(|edit| edit.error.is_some()));

    // Ein verspätetes Ergebnis öffnet nichts wieder.
    press(&mut state, &[KeyCode::Esc, KeyCode::Esc]);
    assert!(!state.dialog_open());
    state.handle_worker_event(WorkerEvent::LlamaOptions(Ok(Vec::new())));
    assert!(!state.dialog_open());
}

#[test]
fn new_opencode_fields_create_parents_and_check_types() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::OpencodeParams);
    let path = "/providers/DeepThought/models/alpha";
    let add = |state: &mut TuiState, name: &str, value: &str| {
        press(state, &[KeyCode::Char('n')]);
        type_text(state, name);
        press(state, &[KeyCode::Enter]);
        type_text(state, value);
        press(state, &[KeyCode::Enter, KeyCode::Enter]);
    };
    add(&mut state, "capabilities/tools", "true");
    let value = opencode::get(
        &jsonc(&directory),
        "t",
        &format!("{path}/capabilities/tools"),
    );
    assert_eq!(value.unwrap(), "true", "{}", jsonc(&directory));
    assert!(!state.dialog_open());

    add(&mut state, "capabilities/input", "[\"text\"]");
    assert!(jsonc(&directory).contains("[\"text\"]"));
    // Gesetzte Listen werden nicht überschrieben.
    press(&mut state, &[KeyCode::Char('n')]);
    type_text(&mut state, "capabilities/input");
    press(&mut state, &[KeyCode::Enter]);
    assert!(state.edit.is_none());
    assert!(render(&mut state, 120, 36).contains("ist schon gesetzt"));
    press(&mut state, &[KeyCode::Esc]);
    let last = state.opencode_entries().len() - 1;
    state.opencode_selected = last;
    press(&mut state, &[KeyCode::Delete, KeyCode::Char('y')]);
    assert!(
        !jsonc(&directory).contains("\"text\""),
        "Listenelement entfernt"
    );

    let before = jsonc(&directory);
    for (name, value) in [
        ("cost/input", "viel"),
        ("body", "7"),
        ("body", "{\"apiKey\": \"x\"}"),
    ] {
        add(&mut state, name, value);
        assert!(
            state.edit.as_ref().is_some_and(|edit| edit.error.is_some()),
            "{name} = {value}"
        );
        assert_eq!(jsonc(&directory), before, "{name} = {value}");
        press(&mut state, &[KeyCode::Esc, KeyCode::Esc]);
    }
    press(&mut state, &[KeyCode::Char('n')]);
    type_text(&mut state, "leer/");
    press(&mut state, &[KeyCode::Enter]);
    assert!(state.edit.is_none());
    assert!(render(&mut state, 120, 36).contains("leeren Teil"));
}

#[test]
fn delete_key_removes_the_parameter_only_after_y() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    let before = ini(&directory);
    let index = |state: &TuiState, name: &str| {
        let entries = state.llama_entries();
        entries.iter().position(|entry| entry.key == name).unwrap()
    };
    state.llama_selected = index(&state, "temp");
    press(&mut state, &[KeyCode::Delete]);
    assert!(state.delete_confirm.is_none(), "nicht das Modell löschen");
    let text = render(&mut state, 80, 24);
    assert!(text.contains("Parameter entfernen"), "{text}");
    press(&mut state, &[KeyCode::Enter]);
    assert_eq!(ini(&directory), before, "Enter entfernt nicht");
    press(&mut state, &[KeyCode::Char('y')]);
    assert_eq!(ini(&directory), before.replace("temp = 0.7\n", ""));
    assert!(state.reload.is_some());

    // Auch ein sensibler Eintrag lässt sich entfernen, ohne ihn zu zeigen.
    state.llama_selected = index(&state, "api-key");
    press(&mut state, &[KeyCode::Delete]);
    assert!(!render(&mut state, 80, 24).contains("synthetisches"));
    press(&mut state, &[KeyCode::Char('y')]);
    assert!(!ini(&directory).contains("api-key"));

    state.focus = Focus::OpencodeParams;
    state.opencode_selected = 0;
    press(&mut state, &[KeyCode::Delete, KeyCode::Char('y')]);
    assert!(!jsonc(&directory).contains("Alpha (lokal)"));
}

#[test]
fn picker_works_with_the_mouse() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::Models);
    let area = Rect::new(0, 0, 120, 36);
    let pane = UiLayout::compute(area, &state).llama_area;
    let title = param_panel_title(Focus::LlamaParams, state.llama_entries().len());
    let button = add_button_rect(pane, &title).expect("Platz für die Schaltfläche");
    assert_eq!(click_in(&mut state, button), UiAction::LoadLlamaOptions);
    state.handle_worker_event(WorkerEvent::LlamaOptions(Ok(
        crate::params::parse_llama_help(HELP),
    )));
    render(&mut state, 120, 36);
    let layout = PickerLayout::compute(area);
    // Rahmen, Kopfzeile, Gruppe, ctx-size, cache-type-k.
    let row = layout.list.y + 4;
    let entry = Rect::new(layout.list.x + 3, row, 1, 1);
    click_in(&mut state, entry);
    assert!(state.edit.is_none(), "erster Klick wählt nur aus");
    assert!(render(&mut state, 120, 36).contains("synthetic cache type"));
    state.handle_mouse(mouse(MouseEventKind::ScrollDown, entry.x, entry.y));
    state.handle_mouse(mouse(MouseEventKind::ScrollUp, entry.x, entry.y));
    click_in(&mut state, entry);
    assert!(state.edit.is_none(), "Mausrad hat die Auswahl bewegt");
    click_in(&mut state, layout.target);
    assert!(render(&mut state, 120, 36).contains("alle Modelle [*]"));
    click_in(&mut state, entry);
    let edit = state.edit.as_ref().expect("zweiter Klick öffnet");
    assert!(matches!(&edit.entry, ConfigEntry::Models(entry)
        if entry.section == "*" && entry.key == "cache-type-k"));
    press(&mut state, &[KeyCode::Esc]);
    let (_, cancel) = popup_button_rects(layout.popup, PICKER_CONFIRM_LABEL, PICKER_CANCEL_LABEL);
    click_in(&mut state, cancel);
    assert!(!state.dialog_open());
}

#[test]
fn edit_dialog_explains_the_parameter() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    let entries = state.llama_entries();
    let index = |name: &str| entries.iter().position(|entry| entry.key == name).unwrap();
    // `temp` ist die Kurzform von `temperature`.
    state.llama_selected = index("temp");
    state.handle_key(key(KeyCode::Enter));
    assert!(render(&mut state, 60, 22).contains("wird gelesen"));
    press(&mut state, &[KeyCode::Esc, KeyCode::Enter]);
    for (width, height) in [(60, 22), (80, 24), (120, 36)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("Eintrag bearbeiten"), "{text}");
        assert!(text.contains("synthetic temperature"), "{text}");
        assert!(text.contains("Esc: Abbrechen ]"), "{text}");
        assert!(text.contains("Text eingeben"), "Hinweise sichtbar: {text}");
    }
    press(&mut state, &[KeyCode::Esc]);

    // Ohne Eintrag in der Liste und ohne lesbare Liste bleibt es bearbeitbar.
    state.llama_selected = index("top-p");
    press(&mut state, &[KeyCode::Enter]);
    assert!(render(&mut state, 80, 24).contains("keine Erklärung"));
    let error = Err("Testfehler.".to_owned());
    state.handle_worker_event(WorkerEvent::LlamaOptions(error));
    assert!(render(&mut state, 80, 24).contains("Testfehler."));
    press(&mut state, &[KeyCode::Backspace, KeyCode::Enter]);
    assert!(state.config_confirm.is_some());
    press(&mut state, &[KeyCode::Esc]);

    state.focus = Focus::OpencodeParams;
    let entries = state.opencode_entries();
    state.opencode_selected = entries
        .iter()
        .position(|entry| entry.pointer.ends_with("/limit/output"))
        .unwrap();
    assert_eq!(state.handle_key(key(KeyCode::Enter)), UiAction::None);
    assert!(render(&mut state, 80, 24).contains("eine Antwort lang"));
}

#[test]
fn long_explanations_scroll_in_the_edit_dialog() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    let long = format!("--top-p N {:30}{}ENDE\n", "", "langer Text ".repeat(100));
    let entries = state.llama_entries();
    state.llama_selected = entries.iter().position(|e| e.key == "top-p").unwrap();
    state.handle_key(key(KeyCode::Enter));
    let specs = crate::params::parse_llama_help(&long);
    state.handle_worker_event(WorkerEvent::LlamaOptions(Ok(specs)));
    assert!(!render(&mut state, 80, 24).contains("ENDE"));
    for _ in 0..20 {
        press(&mut state, &[KeyCode::Right]);
    }
    assert!(render(&mut state, 80, 24).contains("ENDE"));
    // Das Mausrad blättert ebenso zurück.
    for _ in 0..40 {
        state.handle_mouse(mouse(MouseEventKind::ScrollUp, 40, 12));
    }
    assert!(!render(&mut state, 80, 24).contains("ENDE"));
}

fn select_llama(state: &mut TuiState, section: &str, name: &str) {
    state.llama_selected = state
        .llama_entries()
        .iter()
        .position(|entry| entry.section == section && entry.key == name)
        .expect("Eintrag");
}

#[test]
fn llama_parameter_moves_between_all_models_and_this_one() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    let before = ini(&directory);
    select_llama(&mut state, "*", "ctx-size");
    press(&mut state, &[KeyCode::Char('v')]);
    for (width, height) in [(60, 22), (80, 24), (120, 36)] {
        let text = render(&mut state, width, height);
        assert!(text.contains("Parameter verschieben"), "{text}");
        assert!(text.contains("ctx-size = 65536"), "{text}");
        assert!(text.contains("Nach: [alpha] nur dieses Modell"), "{text}");
        assert!(text.contains("alpha ist aktiv"), "{text}");
        assert!(text.contains("n/Esc: Abbrechen ]"), "{text}");
    }
    press(&mut state, &[KeyCode::Enter]);
    assert_eq!(ini(&directory), before, "Enter verschiebt nicht");
    press(&mut state, &[KeyCode::Char('y')]);
    let content = ini(&directory);
    let (global, alpha) = content.split_once("[alpha]").unwrap();
    assert!(!global.contains("ctx-size"), "{content}");
    assert!(alpha.contains("ctx-size = 65536"), "{content}");
    assert!(!state.dialog_open());
    assert!(state.reload.is_some());
    let selected = &state.llama_entries()[state.llama_selected];
    assert_eq!((&*selected.section, &*selected.key), ("alpha", "ctx-size"));

    // Der verschobene Eintrag bleibt ausgewählt; zurück mit der Maus.
    press(&mut state, &[KeyCode::Char('v')]);
    render(&mut state, 120, 36);
    let (confirm, _) = move_button_rects(Rect::new(0, 0, 120, 36));
    let UiAction::MoveParam(request) = click_in(&mut state, confirm) else {
        panic!("Klick bestätigt");
    };
    state.save_param_move(&request);
    let content = ini(&directory);
    let (global, alpha) = content.split_once("[alpha]").unwrap();
    assert!(global.contains("ctx-size = 65536"), "{content}");
    assert!(!alpha.contains("ctx-size"), "{content}");
}

#[test]
fn moving_replaces_other_spellings_at_the_target() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    let path = directory.path().join("models.ini");
    fs::write(&path, "[*]\ntemperature = 0.5\n\n[alpha]\ntemp = 0.7\n").unwrap();
    state.reload_config();
    select_llama(&mut state, "alpha", "temp");
    // Vor dem Lesen der Schreibweisen ist noch nichts zu bestätigen.
    state.handle_key(key(KeyCode::Char('v')));
    assert_eq!(state.handle_key(key(KeyCode::Char('y'))), UiAction::None);
    let specs = crate::params::parse_llama_help(HELP);
    state.handle_worker_event(WorkerEvent::LlamaOptions(Ok(specs)));
    assert!(render(&mut state, 80, 24).contains("Ersetzt am Ziel: temperature = 0.5"));
    press(&mut state, &[KeyCode::Char('y')]);
    let content = ini(&directory);
    assert!(!content.contains("temperature"), "{content}");
    let (global, alpha) = content.split_once("[alpha]").unwrap();
    assert!(global.contains("temp = 0.7"), "{content}");
    assert!(!alpha.contains("temp"), "{content}");
}

#[test]
fn moving_refuses_sensitive_model_files_and_external_changes() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    select_llama(&mut state, "*", "api-key");
    press(&mut state, &[KeyCode::Char('v')]);
    assert!(!state.dialog_open());

    let path = directory.path().join("models.ini");
    let content = "[*]\nc = 1\n[alpha]\nmodel = /m/a.gguf\ntemp = 1\n";
    fs::write(&path, content).unwrap();
    state.reload_config();
    select_llama(&mut state, "alpha", "model");
    press(&mut state, &[KeyCode::Char('v')]);
    assert!(!state.dialog_open());

    select_llama(&mut state, "alpha", "temp");
    state.handle_key(key(KeyCode::Char('v')));
    let error = Err("Testfehler.".to_owned());
    state.handle_worker_event(WorkerEvent::LlamaOptions(error));
    assert!(render(&mut state, 60, 22).contains("nicht lesbar"));
    fs::write(&path, format!("{content}# extern\n")).unwrap();
    press(&mut state, &[KeyCode::Char('y')]);
    assert_eq!(ini(&directory), format!("{content}# extern\n"));
    let notice = state.notice.as_ref().expect("Meldung");
    assert!(notice.text.contains("extern geändert"), "{}", notice.text);
}

#[test]
fn llama_hints_fit_into_the_footer() {
    for width in 60..=220 {
        assert!(
            wrap_hints(LLAMA_HINTS, width).len() <= wrap_hints(MODELS_HINTS, width).len(),
            "{width}"
        );
    }
}

#[test]
fn picker_scrollbar_jumps_and_drags() {
    let directory = TempDir::new().unwrap();
    let mut state = param_state(&directory, Focus::LlamaParams);
    state.handle_key(key(KeyCode::Char('n')));
    let help: String = (0..200)
        .map(|n| format!("--opt-{n:<33} text {n}\n"))
        .collect();
    let specs = crate::params::parse_llama_help(&help);
    state.handle_worker_event(WorkerEvent::LlamaOptions(Ok(specs)));
    render(&mut state, 120, 36);
    let list = PickerLayout::compute(Rect::new(0, 0, 120, 36)).list;
    let track = scrollbar_area_for_list(list, 201).expect("Scrollbalken");
    state.handle_mouse(click(track.x, track.bottom() - 1));
    assert!(render(&mut state, 120, 36).contains("opt-199"));
    let drag = MouseEventKind::Drag(MouseButton::Left);
    state.handle_mouse(mouse(drag, track.x, track.y + track.height / 2));
    let text = render(&mut state, 120, 36);
    assert!(
        text.contains("opt-100") && !text.contains("opt-199"),
        "{text}"
    );
    state.handle_mouse(mouse(drag, track.x, 0));
    assert!(render(&mut state, 120, 36).contains("opt-0 "));
    // Ziehen, das nicht am Balken begann, bewegt nichts.
    state.handle_mouse(click(list.x + 5, list.y + 5));
    let selected = state.picker.as_ref().unwrap().selected;
    state.handle_mouse(mouse(drag, track.x, track.bottom() - 1));
    assert_eq!(state.picker.as_ref().unwrap().selected, selected);
}
