use super::*;

#[test]
fn parses_dotenv_values_without_leaking_them_in_errors() {
    assert_eq!(parse_dotenv_value("abc123\n").unwrap(), "abc123");
    assert_eq!(
        parse_dotenv_value("  abc123 # Kommentar").unwrap(),
        "abc123"
    );
    assert_eq!(parse_dotenv_value("\"a#b\"").unwrap(), "a#b");
    assert_eq!(parse_dotenv_value("'a b' # Kommentar").unwrap(), "a b");
    assert!(parse_dotenv_value("\"offen").is_err());
    assert!(parse_dotenv_value("\"wert\" trailing").is_err());
}

#[test]
fn formats_empty_inventory_as_no_model_loaded() {
    let snapshot = Snapshot::new(Vec::new());
    let output = format_inventory(&snapshot);
    assert!(output.contains("Status: Kein Modell geladen"));
}

#[test]
fn formats_single_loaded_model() {
    let snapshot = Snapshot::new(vec![crate::app::ModelEntry {
        id: "modell-a".to_owned(),
        aliases: vec!["alias-a".to_owned()],
        state: ModelState::Loaded,
        failed: false,
        exit_code: None,
    }]);
    let output = format_inventory(&snapshot);
    assert!(output.contains("modell-a  [loaded]  Aliase: alias-a"));
    assert!(output.contains("Status: Geladen: modell-a"));
}

#[test]
fn reports_unknown_state_separately() {
    let snapshot = Snapshot::new(vec![crate::app::ModelEntry {
        id: "modell-a".to_owned(),
        aliases: Vec::new(),
        state: ModelState::Unknown("zukunft".to_owned()),
        failed: false,
        exit_code: None,
    }]);
    assert_eq!(describe_unknown(&snapshot), "modell-a (zukunft)");
}

#[test]
fn phase_labels_are_stable() {
    use crate::app::Phase;
    assert_eq!(Phase::Preflight.label(), "Vorprüfung");
    assert_eq!(Phase::UnloadConfirm.label(), "Entladen bestätigen");
    assert_eq!(Phase::LoadConfirm.label(), "Laden bestätigen");
}
