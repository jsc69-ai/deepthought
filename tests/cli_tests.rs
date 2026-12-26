mod common;

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use common::{StubResponse, StubServer};
use tempfile::TempDir;

const TEST_KEY: &str = "synthetic-secret-key";

/// Isoliertes leeres XDG_CONFIG_HOME, damit Tests nie eine echte
/// Benutzerkonfiguration unter ~/.config/deepthought lesen.
fn empty_config_home() -> &'static Path {
    static EMPTY: OnceLock<TempDir> = OnceLock::new();
    EMPTY
        .get_or_init(|| TempDir::new().expect("Tempdir für XDG_CONFIG_HOME"))
        .path()
}

fn binary() -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_deepthought"));
    cmd.env("XDG_CONFIG_HOME", empty_config_home());
    cmd
}

fn write_private_config(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("Konfigurationsverzeichnis");
    }
    fs::write(path, content).expect("Konfigurationsdatei schreiben");
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("Rechte setzen");
}

fn command(url: &str) -> Command {
    let mut cmd = binary();
    cmd.arg("--url").arg(url);
    cmd.env_remove("LLAMA_API_KEY");
    cmd
}

fn command_with_runtime(url: &str, runtime: &Path) -> Command {
    let mut cmd = command(url);
    cmd.env("XDG_RUNTIME_DIR", runtime);
    cmd
}

fn output_of(mut cmd: Command) -> Output {
    cmd.output().expect("CLI konnte nicht gestartet werden")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn json(output: &Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).expect("gültiges JSON")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn models(models: &str) -> String {
    format!(r#"{{"data":[{models}],"object":"list"}}"#)
}

fn model(id: &str, state: &str) -> String {
    format!(
        r#"{{"id":"{id}","aliases":[],"status":{{"value":"{state}","args":[]}},"source":"preset"}}"#
    )
}

#[test]
fn status_prints_inventory_and_exits_zero() {
    let body = models(
        r#"{"id":"qwen-test","aliases":["qwen-alias"],"status":{"value":"loaded","args":[]},"source":"preset"},
           {"id":"coder-test","aliases":[],"status":{"value":"unloaded","args":[],"failed":true,"exit_code":7},"source":"preset"}"#,
    );
    let stub = StubServer::start(vec![StubResponse::json(200, body)]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY).arg("status");

    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0));
    let out = stdout(&output);
    assert!(out.contains("Bestand:"));
    assert!(out.contains("qwen-test  [loaded]  Aliase: qwen-alias"));
    assert!(out.contains("coder-test  [unloaded]  fehlgeschlagen (exit_code 7)"));
    assert!(out.contains("Status: Geladen: qwen-test"));
    assert!(!out.contains(TEST_KEY));
    assert_eq!(stderr(&output), "");

    let requests = stub.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].path, "/models");
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
}

#[test]
fn status_distinguishes_no_model_loaded_from_status_unknown() {
    let empty = StubServer::start(vec![StubResponse::json(
        200,
        models(&format!(
            "{},{}",
            model("a", "unloaded"),
            model("b", "downloaded")
        )),
    )]);
    let mut cmd = command(&empty.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY).arg("status");
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0));
    let out = stdout(&output);
    assert!(out.contains("Status: Kein Modell geladen"));
    assert!(!out.contains("Status unbekannt"));

    let failing = StubServer::start(vec![StubResponse::json(
        500,
        r#"{"error":{"message":"Router defekt","code":500}}"#,
    )]);
    let mut cmd = command(&failing.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY).arg("status");
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("Status unbekannt"));
    assert!(err.contains("HTTP 500"));
    assert!(err.contains("Router defekt"));
    assert!(!err.contains(TEST_KEY));

    let unknown_state = StubServer::start(vec![StubResponse::json(
        200,
        models(r#"{"id":"a","aliases":[],"status":{"value":"zukunft","args":[]}}"#),
    )]);
    let mut cmd = command(&unknown_state.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY).arg("status");
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("Status unbekannt"));
    assert!(err.contains("unbekannte Modellzustände"));
    assert!(err.contains("a (zukunft)"));
}

#[test]
fn status_auth_error_exits_three_without_leaking_key() {
    let stub = StubServer::start(vec![StubResponse::json(
        401,
        format!(r#"{{"error":{{"message":"Invalid API Key {TEST_KEY}","code":401}}}}"#),
    )]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY).arg("status");
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(3));
    let err = stderr(&output);
    assert!(err.contains("Status unbekannt"));
    assert!(err.contains("HTTP 401"));
    assert!(!err.contains(TEST_KEY));
    assert!(!stdout(&output).contains(TEST_KEY));
}

#[test]
fn switch_success_sequence_exits_zero_and_confirms_final_state() {
    let runtime = TempDir::new().expect("Tempdir");
    let stub = StubServer::start(vec![
        StubResponse::json(
            200,
            models(&format!(
                "{},{}",
                model("a", "loaded"),
                model("b", "unloaded")
            )),
        ),
        StubResponse::json(200, r#"{"success":true}"#),
        StubResponse::json(
            200,
            models(&format!(
                "{},{}",
                model("a", "unloaded"),
                model("b", "unloaded")
            )),
        ),
        StubResponse::json(200, r#"{"success":true}"#),
        StubResponse::json(
            200,
            models(&format!(
                "{},{}",
                model("a", "unloaded"),
                model("b", "loaded")
            )),
        ),
    ]);

    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args([
        "--wait-timeout",
        "2",
        "--poll-interval-ms",
        "5",
        "switch",
        "b",
    ]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("Modellwechsel bestätigt: b ist geladen (vorher: a)."));
    assert!(!out.contains(TEST_KEY));
    assert_eq!(stderr(&output), "");

    let requests = stub.requests();
    assert_eq!(requests.len(), 5);
    assert_eq!(
        (requests[0].method.as_str(), requests[0].path.as_str()),
        ("GET", "/models")
    );
    assert_eq!(
        (requests[1].method.as_str(), requests[1].path.as_str()),
        ("POST", "/models/unload")
    );
    assert_eq!(requests[1].json_body(), serde_json::json!({"model":"a"}));
    assert_eq!(
        (requests[2].method.as_str(), requests[2].path.as_str()),
        ("GET", "/models")
    );
    assert_eq!(
        (requests[3].method.as_str(), requests[3].path.as_str()),
        ("POST", "/models/load")
    );
    assert_eq!(requests[3].json_body(), serde_json::json!({"model":"b"}));
    assert_eq!(
        (requests[4].method.as_str(), requests[4].path.as_str()),
        ("GET", "/models")
    );
    for request in &requests {
        assert_eq!(
            request.header("authorization"),
            Some("Bearer synthetic-secret-key")
        );
    }

    let lock_dir = runtime.path().join("deepthought");
    let lock_file = lock_dir.join("switch.lock");
    assert!(lock_file.is_file());
    assert_eq!(
        fs::metadata(&lock_dir).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        fs::metadata(&lock_file).unwrap().permissions().mode() & 0o777,
        0o600
    );
}

#[test]
fn switch_unknown_target_exits_four_with_phase_and_last_state() {
    let runtime = TempDir::new().expect("Tempdir");
    let stub = StubServer::start(vec![StubResponse::json(
        200,
        models(&format!(
            "{},{}",
            model("a", "loaded"),
            model("b", "unloaded")
        )),
    )]);
    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY)
        .args(["switch", "missing"]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(4));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("Fehler in Phase Vorprüfung"));
    assert!(err.contains("Unbekanntes Zielmodell 'missing'"));
    assert!(err.contains("Zuletzt bestätigter Zustand: Geladen: a"));
    assert!(!err.contains(TEST_KEY));

    let requests = stub.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/models");
}

#[test]
fn switch_already_loaded_exits_zero_without_changing_anything() {
    let runtime = TempDir::new().expect("Tempdir");
    let stub = StubServer::start(vec![StubResponse::json(200, models(&model("a", "loaded")))]);
    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args(["switch", "a"]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("a ist bereits geladen; nichts geändert."));
    assert_eq!(stderr(&output), "");
    let requests = stub.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
}

#[test]
fn switch_unconfirmed_exits_five_and_reports_phase_and_last_state() {
    let runtime = TempDir::new().expect("Tempdir");
    let loaded = models(&format!(
        "{},{}",
        model("a", "loaded"),
        model("b", "unloaded")
    ));
    let stub = StubServer::start(vec![
        StubResponse::json(200, loaded.clone()),
        StubResponse::json(200, r#"{"success":true}"#),
        StubResponse::json(200, loaded.clone()),
        StubResponse::json(200, loaded),
    ]);
    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args([
        "--wait-timeout",
        "1",
        "--poll-interval-ms",
        "1000",
        "switch",
        "b",
    ]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(5), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("Fehler in Phase Entladen bestätigen"));
    assert!(err.contains("nicht bestätigt"));
    assert!(err.contains("Zuletzt bestätigter Zustand: Geladen: a"));
    assert!(!err.contains(TEST_KEY));

    let requests = stub.requests();
    assert!(
        requests
            .iter()
            .all(|request| request.path != "/models/load"),
        "Nach unbestätigtem Entladen darf nicht geladen werden"
    );
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.path == "/models/unload")
            .count(),
        1,
        "Entladen darf nicht wiederholt werden"
    );
    assert!(requests.len() >= 4);
}

#[test]
fn unload_success_sequence_exits_zero_and_confirms_final_state() {
    let runtime = TempDir::new().expect("Tempdir");
    let stub = StubServer::start(vec![
        StubResponse::json(
            200,
            models(&format!(
                "{},{}",
                model("a", "loaded"),
                model("b", "unloaded")
            )),
        ),
        StubResponse::json(200, r#"{"success":true}"#),
        StubResponse::json(
            200,
            models(&format!(
                "{},{}",
                model("a", "unloaded"),
                model("b", "unloaded")
            )),
        ),
    ]);

    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args([
        "--wait-timeout",
        "2",
        "--poll-interval-ms",
        "5",
        "unload",
        "a",
    ]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("Entladen bestätigt: a ist entladen."));
    assert!(!out.contains(TEST_KEY));
    assert_eq!(stderr(&output), "");

    let requests = stub.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(
        (requests[0].method.as_str(), requests[0].path.as_str()),
        ("GET", "/models")
    );
    assert_eq!(
        (requests[1].method.as_str(), requests[1].path.as_str()),
        ("POST", "/models/unload")
    );
    assert_eq!(requests[1].json_body(), serde_json::json!({"model":"a"}));
    assert_eq!(
        (requests[2].method.as_str(), requests[2].path.as_str()),
        ("GET", "/models")
    );
    for request in &requests {
        assert_eq!(
            request.header("authorization"),
            Some("Bearer synthetic-secret-key")
        );
    }

    let lock_file = runtime.path().join("deepthought").join("switch.lock");
    assert!(lock_file.is_file());
}

#[test]
fn unload_not_loaded_exits_zero_without_changing_anything() {
    let runtime = TempDir::new().expect("Tempdir");
    let stub = StubServer::start(vec![StubResponse::json(
        200,
        models(&model("a", "unloaded")),
    )]);
    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args(["unload", "a"]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("a ist nicht geladen; nichts geändert."));
    assert_eq!(stderr(&output), "");
    let requests = stub.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
}

#[test]
fn unload_unknown_target_exits_four_with_phase_and_last_state() {
    let runtime = TempDir::new().expect("Tempdir");
    let stub = StubServer::start(vec![StubResponse::json(200, models(&model("a", "loaded")))]);
    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY)
        .args(["unload", "missing"]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(4));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("Fehler in Phase Vorprüfung"));
    assert!(err.contains("Unbekanntes Modell 'missing'"));
    assert!(err.contains("Zuletzt bestätigter Zustand: Geladen: a"));
    assert!(!err.contains(TEST_KEY));

    let requests = stub.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].path, "/models");
}

#[test]
fn unload_unconfirmed_exits_five_and_reports_phase_and_last_state() {
    let runtime = TempDir::new().expect("Tempdir");
    let loaded = models(&model("a", "loaded"));
    let stub = StubServer::start(vec![
        StubResponse::json(200, loaded.clone()),
        StubResponse::json(200, r#"{"success":true}"#),
        StubResponse::json(200, loaded.clone()),
        StubResponse::json(200, loaded),
    ]);
    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args([
        "--wait-timeout",
        "1",
        "--poll-interval-ms",
        "1000",
        "unload",
        "a",
    ]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(5), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("Fehler in Phase Entladen bestätigen"));
    assert!(err.contains("nicht bestätigt"));
    assert!(err.contains("Zuletzt bestätigter Zustand: Geladen: a"));
    assert!(!err.contains(TEST_KEY));

    let requests = stub.requests();
    assert_eq!(
        requests
            .iter()
            .filter(|request| request.path == "/models/unload")
            .count(),
        1,
        "Entladen darf nicht wiederholt werden"
    );
    assert!(
        requests
            .iter()
            .all(|request| request.path != "/models/load")
    );
}

#[test]
fn missing_api_key_is_configuration_error_exit_two() {
    let output = output_of({
        let mut cmd = binary();
        cmd.args(["--url", "http://127.0.0.1:1", "status"]);
        cmd.env_remove("LLAMA_API_KEY");
        cmd
    });
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("Konfigurationsfehler"));
    assert!(err.contains("API-Key fehlt"));
}

#[test]
fn api_key_file_is_explicit_and_takes_precedence_without_leaking_key() {
    let directory = TempDir::new().expect("Tempdir");
    let key_file = directory.path().join("llama.env");
    fs::write(
        &key_file,
        format!("# Beispiel\nANDERER_WERT=egal\nexport LLAMA_API_KEY=\"{TEST_KEY}\" # Kommentar\n"),
    )
    .unwrap();
    fs::set_permissions(&key_file, fs::Permissions::from_mode(0o600)).unwrap();

    let stub = StubServer::start(vec![StubResponse::json(200, models(""))]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", "falscher-env-key")
        .arg("--api-key-file")
        .arg(&key_file)
        .arg("status");
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(stdout(&output).contains("Status: Kein Modell geladen"));
    assert!(!stdout(&output).contains(TEST_KEY));
    assert!(!stderr(&output).contains(TEST_KEY));
    assert_eq!(
        stub.requests()[0].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
}

#[test]
fn invalid_api_key_file_exits_two_without_echoing_file_values() {
    let directory = TempDir::new().expect("Tempdir");
    let key_file = directory.path().join("llama.env");
    fs::write(&key_file, format!("ANDERER_WERT={TEST_KEY}\n")).unwrap();

    let output = output_of({
        let mut cmd = binary();
        cmd.args(["--url", "http://127.0.0.1:1", "--api-key-file"])
            .arg(&key_file)
            .arg("status");
        cmd.env_remove("LLAMA_API_KEY");
        cmd
    });
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("keinen Eintrag LLAMA_API_KEY"));
    assert!(!err.contains(TEST_KEY));
}

#[test]
fn second_own_switch_exits_six_before_contacting_router() {
    let runtime = TempDir::new().expect("Tempdir");
    let lock_dir = runtime.path().join("deepthought");
    fs::create_dir_all(&lock_dir).unwrap();
    let lock_path = lock_dir.join("switch.lock");
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .unwrap();
    fs2::FileExt::lock_exclusive(&lock_file).expect("Test konnte Sperre nicht halten");

    let stub = StubServer::start(Vec::new());
    let mut cmd = command_with_runtime(&stub.base_url(), runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args(["switch", "a"]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(6));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("läuft bereits"));
    assert!(!err.contains(TEST_KEY));
    assert!(stub.requests().is_empty(), "Sperre muss vor HTTP greifen");

    fs2::FileExt::unlock(&lock_file).unwrap();
}

#[test]
fn empty_target_and_missing_command_are_usage_errors() {
    let runtime = TempDir::new().expect("Tempdir");
    let mut cmd = command_with_runtime("http://127.0.0.1:1", runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args(["switch", ""]);
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("darf nicht leer sein"));

    let mut cmd = command_with_runtime("http://127.0.0.1:1", runtime.path());
    cmd.env("LLAMA_API_KEY", TEST_KEY).args(["unload", ""]);
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("darf nicht leer sein"));

    let output = output_of(binary());
    assert_eq!(output.status.code(), Some(2));
}

#[test]
fn tui_without_interactive_terminal_exits_two_before_key_or_http() {
    let stub = StubServer::start(Vec::new());
    let missing_config = empty_config_home().join("nicht-vorhanden.toml");
    let mut cmd = binary();
    cmd.env_remove("LLAMA_API_KEY")
        .arg("--config")
        .arg(&missing_config)
        .args(["--url", &stub.base_url(), "tui"]);
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(2));
    assert_eq!(stdout(&output), "");
    let err = stderr(&output);
    assert!(err.contains("interaktives Terminal"), "stderr: {err}");
    assert!(!err.contains(TEST_KEY));
    assert!(
        stub.requests().is_empty(),
        "TUI ohne Terminal darf weder API-Key lesen noch HTTP senden"
    );
}

#[test]
fn config_command_shows_sources_and_paths_without_api_key() {
    let directory = TempDir::new().expect("Tempdir");
    let config_path = directory.path().join("deepthought.toml");
    write_private_config(
        &config_path,
        &format!(
            "api_key = \"{TEST_KEY}\"\nmodels_dir = \"modelle\"\nopencode_jsonc = \"~/.config/opencode/opencode.jsonc\"\nllama_server = \"bin/llama-server\"\n"
        ),
    );

    let mut cmd = binary();
    cmd.env_remove("LLAMA_API_KEY")
        .env("HOME", directory.path())
        .arg("--config")
        .arg(&config_path)
        .arg("config");
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stderr(&output), "");
    let out = stdout(&output);
    assert!(out.contains(&format!("Konfigurationsdatei: {}", config_path.display())));
    assert!(out.contains("API-Key: api_key in Konfigurationsdatei (Wert wird nicht angezeigt)"));
    assert!(out.contains(&format!(
        "models_dir: {}",
        directory.path().join("modelle").display()
    )));
    assert!(out.contains(&format!(
        "models.ini: {}",
        directory.path().join("modelle/models.ini").display()
    )));
    assert!(out.contains(&format!(
        "opencode.jsonc: {}",
        directory.path().join(".config/opencode/opencode.jsonc").display()
    )));
    assert!(out.contains(&format!(
        "llama_server: {}",
        directory.path().join("bin/llama-server").display()
    )));
    assert!(!out.contains(TEST_KEY));
}

#[test]
fn config_command_shows_models_dir_and_hf_token_without_token_value() {
    let directory = TempDir::new().expect("Tempdir");
    let config_path = directory.path().join("deepthought.toml");
    write_private_config(
        &config_path,
        "models_dir = \"modelle\"\nopencode_jsonc = \"opencode.jsonc\"\nhf_token = \"hf_synthetischer-token\"\n",
    );

    let output = output_of({
        let mut cmd = binary();
        cmd.env_remove("LLAMA_API_KEY")
            .arg("--config")
            .arg(&config_path)
            .arg("config");
        cmd
    });
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains(&format!(
        "models_dir: {}",
        directory.path().join("modelle").display()
    )));
    assert!(out.contains(&format!(
        "models.ini: {}",
        directory.path().join("modelle/models.ini").display()
    )));
    assert!(out.contains("hf_token: in Konfigurationsdatei gesetzt (Wert wird nicht angezeigt)"));
    assert!(!out.contains("hf_synthetischer-token"));

    let override_dir = directory.path().join("anderes-ziel");
    let output = output_of({
        let mut cmd = binary();
        cmd.env_remove("LLAMA_API_KEY")
            .arg("--config")
            .arg(&config_path)
            .arg("--models-dir")
            .arg(&override_dir)
            .arg("config");
        cmd
    });
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains(&format!(
        "models_dir: {} (überschrieben durch --models-dir)",
        override_dir.display()
    )));
    assert!(!out.contains("hf_synthetischer-token"));
}

#[test]
fn config_with_hf_token_rejects_open_permissions_without_echoing_token() {
    let directory = TempDir::new().expect("Tempdir");
    let config_path = directory.path().join("config.toml");
    fs::write(&config_path, "hf_token = \"hf_synthetischer-token\"\n").unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o644)).unwrap();

    let output = output_of({
        let mut cmd = binary();
        cmd.env_remove("LLAMA_API_KEY")
            .arg("--config")
            .arg(&config_path)
            .args(["--url", "http://127.0.0.1:1", "config"]);
        cmd
    });
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("chmod 600"));
    assert!(err.contains("hf_token"));
    assert!(!err.contains("hf_synthetischer-token"));
    assert!(!stdout(&output).contains("hf_synthetischer-token"));
}

#[test]
fn config_command_without_file_reports_unconfigured_values() {
    let mut cmd = binary();
    cmd.env_remove("LLAMA_API_KEY").arg("config");
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stderr(&output), "");
    let out = stdout(&output);
    assert!(out.contains("Konfigurationsdatei: keine vorhanden"));
    assert!(out.contains("API-Key: nicht konfiguriert"));
    assert!(out.contains("models.ini: nicht konfiguriert"));
    assert!(out.contains("models_dir: nicht konfiguriert"));
    assert!(out.contains("opencode.jsonc: nicht konfiguriert"));
    assert!(out.contains("hf_token: nicht konfiguriert"));
}

#[test]
fn router_url_comes_from_argument_then_config_then_default() {
    let directory = TempDir::new().expect("Tempdir");
    let config_path = directory.path().join("config.toml");
    let stub = StubServer::start(vec![StubResponse::json(200, models(""))]);
    let run = |content: &str, args: &[&str]| {
        write_private_config(&config_path, content);
        let mut cmd = binary();
        cmd.env("LLAMA_API_KEY", TEST_KEY)
            .arg("--config")
            .arg(&config_path)
            .args(args);
        output_of(cmd)
    };
    let from_config = format!("url = \"{}\"\n", stub.base_url());

    let output = run(&from_config, &["status"]);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stub.requests().len(), 1);

    let shown = |content: &str, args: &[&str]| stdout(&run(content, args));
    assert!(shown(&from_config, &["config"]).contains(&format!("url: {}\n", stub.base_url())));
    assert!(
        shown(&from_config, &["--url", "http://127.0.0.1:1", "config"])
            .contains("url: http://127.0.0.1:1 (--url)")
    );
    assert!(shown("", &["config"]).contains("url: http://192.168.178.42:8080 (Standard)"));

    for invalid in ["ftp://host", "host:8080", "", "http://nutzer:geheim@host"] {
        let output = run(&format!("url = \"{invalid}\"\n"), &["config"]);
        assert_eq!(output.status.code(), Some(2), "{invalid}");
        assert!(!stderr(&output).contains("geheim"));
    }
}

#[test]
fn api_key_from_default_config_file_is_used_for_status() {
    let xdg = TempDir::new().expect("Tempdir");
    let config_path = xdg.path().join("deepthought").join("config.toml");
    write_private_config(&config_path, &format!("api_key = \"{TEST_KEY}\"\n"));
    let stub = StubServer::start(vec![StubResponse::json(200, models(""))]);

    let mut cmd = command(&stub.base_url());
    cmd.env("XDG_CONFIG_HOME", xdg.path()).arg("status");
    let output = output_of(cmd);

    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(stdout(&output).contains("Status: Kein Modell geladen"));
    assert!(!stdout(&output).contains(TEST_KEY));
    assert!(!stderr(&output).contains(TEST_KEY));
    assert_eq!(
        stub.requests()[0].header("authorization"),
        Some("Bearer synthetic-secret-key")
    );
}

#[test]
fn api_key_precedence_is_file_then_config_then_environment() {
    let directory = TempDir::new().expect("Tempdir");
    let config_path = directory.path().join("config.toml");
    write_private_config(
        &config_path,
        "api_key = \"synthetic-config-key\"\nmodels_dir = \"/tmp/models\"\n",
    );
    let key_file = directory.path().join("llama.env");
    write_private_config(&key_file, "LLAMA_API_KEY=\"synthetic-file-key\"\n");

    let stub = StubServer::start(vec![
        StubResponse::json(200, models("")),
        StubResponse::json(200, models("")),
        StubResponse::json(200, models("")),
    ]);

    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", "synthetic-env-key")
        .arg("--config")
        .arg(&config_path)
        .arg("status");
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let mut cmd = command(&stub.base_url());
    cmd.arg("--config").arg(&config_path).arg("status");
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", "synthetic-env-key")
        .arg("--config")
        .arg(&config_path)
        .arg("--api-key-file")
        .arg(&key_file)
        .arg("status");
    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));

    let requests = stub.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(
        requests[0].header("authorization"),
        Some("Bearer synthetic-config-key")
    );
    assert_eq!(
        requests[1].header("authorization"),
        Some("Bearer synthetic-config-key")
    );
    assert_eq!(
        requests[2].header("authorization"),
        Some("Bearer synthetic-file-key")
    );
    for key in [
        "synthetic-config-key",
        "synthetic-file-key",
        "synthetic-env-key",
    ] {
        assert!(!stdout(&output).contains(key));
        assert!(!stderr(&output).contains(key));
    }
}

#[test]
fn config_errors_exit_two_without_echoing_secret_content() {
    let directory = TempDir::new().expect("Tempdir");
    let missing = directory.path().join("fehlt.toml");
    let output = output_of({
        let mut cmd = binary();
        cmd.env_remove("LLAMA_API_KEY")
            .arg("--config")
            .arg(&missing)
            .args(["--url", "http://127.0.0.1:1", "status"]);
        cmd
    });
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("Konfigurationsdatei"));
    assert!(stderr(&output).contains("kann nicht gelesen werden"));

    let invalid = directory.path().join("invalid.toml");
    write_private_config(&invalid, "api_key = \"synthetic-secret-key\n");
    let output = output_of({
        let mut cmd = binary();
        cmd.env_remove("LLAMA_API_KEY")
            .arg("--config")
            .arg(&invalid)
            .args(["--url", "http://127.0.0.1:1", "status"]);
        cmd
    });
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("kein gültiges TOML"));
    assert!(!err.contains("synthetic-secret-key"));
    assert!(!stdout(&output).contains("synthetic-secret-key"));
}

fn output_with_stdin(mut cmd: Command, input: &str) -> Output {
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("CLI konnte nicht gestartet werden");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("stdin schreiben");
    child.wait_with_output().expect("auf CLI warten")
}

fn file_tool_command(config_path: &Path, args: &[&str]) -> Command {
    let mut cmd = binary();
    cmd.env_remove("LLAMA_API_KEY")
        .arg("--config")
        .arg(config_path)
        .args(args);
    cmd
}

#[test]
fn models_commands_preserve_format_redact_secrets_and_edit_safely() {
    let directory = TempDir::new().expect("Tempdir");
    let models_dir = directory.path().join("models");
    fs::create_dir(&models_dir).unwrap();
    let models_path = models_dir.join("models.ini");
    let config_path = directory.path().join("config.toml");
    write_private_config(
        &config_path,
        &format!("models_dir = \"{}\"\n", models_dir.display()),
    );
    let original = "; Kopfkommentar\r\nversion = 1\r\n\r\n[*]\r\nc = 4096\r\napi-key = synthetisches-ini-geheimnis ; inline\r\n\r\n[qwen3-8b]\r\nmodel = /models/qwen.gguf\r\nalias = qwen\r\n";
    fs::write(&models_path, original).unwrap();
    fs::set_permissions(&models_path, fs::Permissions::from_mode(0o640)).unwrap();

    let output = output_of(file_tool_command(&config_path, &["models", "show"]));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("; Kopfkommentar\r\n"));
    assert!(out.contains("api-key = <redacted> ; inline\r\n"));
    assert!(!out.contains("synthetisches-ini-geheimnis"));
    assert_eq!(stderr(&output), "");

    let output = output_of(file_tool_command(
        &config_path,
        &["models", "get", "*", "c"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "4096\n");

    let output = output_of(file_tool_command(
        &config_path,
        &["models", "get", "*", "api-key"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "<redacted>\n");

    let output = output_of(file_tool_command(
        &config_path,
        &["models", "get", "qwen3-8b", "fehlt"],
    ));
    assert_eq!(output.status.code(), Some(7));
    assert!(stderr(&output).contains("nicht gefunden"));

    let output = output_of(file_tool_command(
        &config_path,
        &["models", "set", "qwen3-8b", "alias", "qwen-neu"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let after_set = fs::read_to_string(&models_path).unwrap();
    assert!(after_set.contains("alias = qwen-neu\r\n"));
    assert!(after_set.contains("; Kopfkommentar\r\n"));
    assert!(after_set.contains("api-key = synthetisches-ini-geheimnis ; inline\r\n"));
    assert_eq!(
        fs::metadata(&models_path).unwrap().permissions().mode() & 0o777,
        0o640
    );

    let output = output_of(file_tool_command(
        &config_path,
        &["models", "set", "*", "threads", "8"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let after_add = fs::read_to_string(&models_path).unwrap();
    assert!(after_add.contains("threads = 8\r\n"));
    assert!(after_add.contains("api-key = synthetisches-ini-geheimnis ; inline\r\n"));

    let output = output_of(file_tool_command(
        &config_path,
        &["models", "unset", "qwen3-8b", "alias"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(!fs::read_to_string(&models_path).unwrap().contains("alias"));

    let before_refused = fs::read_to_string(&models_path).unwrap();
    let output = output_of(file_tool_command(
        &config_path,
        &["models", "set", "*", "api-key", "argument-geheimnis"],
    ));
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("--stdin"));
    assert!(!err.contains("argument-geheimnis"));
    assert_eq!(fs::read_to_string(&models_path).unwrap(), before_refused);

    let output = output_with_stdin(
        file_tool_command(&config_path, &["models", "set", "*", "api-key", "--stdin"]),
        "neues-ini-geheimnis\n",
    );
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(!stdout(&output).contains("neues-ini-geheimnis"));
    assert!(!stderr(&output).contains("neues-ini-geheimnis"));
    let after_secret = fs::read_to_string(&models_path).unwrap();
    assert!(after_secret.contains("api-key = neues-ini-geheimnis ; inline\r\n"));
    assert!(after_secret.contains("; Kopfkommentar\r\n"));
    assert_eq!(
        fs::metadata(&models_path).unwrap().permissions().mode() & 0o777,
        0o640
    );

    let output = output_of(file_tool_command(&config_path, &["models", "show"]));
    assert!(!stdout(&output).contains("neues-ini-geheimnis"));
}

#[test]
fn opencode_commands_preserve_jsonc_comments_and_edit_safely() {
    let directory = TempDir::new().expect("Tempdir");
    let jsonc_path = directory.path().join("opencode.jsonc");
    let config_path = directory.path().join("config.toml");
    write_private_config(
        &config_path,
        &format!("opencode_jsonc = \"{}\"\n", jsonc_path.display()),
    );
    let original = r#"{
  // Provider-Konfiguration
  "provider": {
    "llama": {
      "options": {
        "baseURL": "http://192.168.178.42:8080/v1",
        "apiKey": "synthetisches-jsonc-geheimnis",
        "timeout": 30000,
      },
      "models": {
        "qwen3-8b": {
          "name": "Qwen3 8B",
          "limit": { "output": 16384 },
        },
      },
    },
  },
}
"#;
    fs::write(&jsonc_path, original).unwrap();
    fs::set_permissions(&jsonc_path, fs::Permissions::from_mode(0o640)).unwrap();

    let output = output_of(file_tool_command(&config_path, &["opencode", "show"]));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("// Provider-Konfiguration"));
    assert!(out.contains("\"apiKey\": \"<redacted>\""));
    assert!(out.contains("\"timeout\": 30000,"));
    assert!(!out.contains("synthetisches-jsonc-geheimnis"));

    let output = output_of(file_tool_command(
        &config_path,
        &["opencode", "get", "/provider/llama/options/baseURL"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "http://192.168.178.42:8080/v1\n");

    let output = output_of(file_tool_command(
        &config_path,
        &["opencode", "get", "/provider/llama/options/apiKey"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "<redacted>\n");

    let output = output_of(file_tool_command(
        &config_path,
        &["opencode", "get", "/provider/llama/models/fehlt/name"],
    ));
    assert_eq!(output.status.code(), Some(7));
    assert!(stderr(&output).contains("nicht gefunden"));

    let output = output_of(file_tool_command(
        &config_path,
        &[
            "opencode",
            "set",
            "/provider/llama/models/qwen3-8b/name",
            "Qwen3 8B neu",
        ],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let after_set = fs::read_to_string(&jsonc_path).unwrap();
    assert!(after_set.contains("// Provider-Konfiguration"));
    assert!(after_set.contains("\"name\": \"Qwen3 8B neu\""));
    assert!(after_set.contains("\"apiKey\": \"synthetisches-jsonc-geheimnis\""));
    assert!(after_set.contains("\"timeout\": 30000,"));
    assert_eq!(
        fs::metadata(&jsonc_path).unwrap().permissions().mode() & 0o777,
        0o640
    );

    let output = output_of(file_tool_command(
        &config_path,
        &[
            "opencode",
            "set",
            "/provider/llama/models/qwen3-8b/limit/input",
            "65536",
        ],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let after_add = fs::read_to_string(&jsonc_path).unwrap();
    assert!(after_add.contains("\"input\": 65536"));
    assert!(after_add.contains("\"output\": 16384"));
    assert!(after_add.contains("// Provider-Konfiguration"));

    let output = output_of(file_tool_command(
        &config_path,
        &["opencode", "unset", "/provider/llama/options/timeout"],
    ));
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    let after_unset = fs::read_to_string(&jsonc_path).unwrap();
    assert!(!after_unset.contains("\"timeout\""));
    assert!(after_unset.contains("\"apiKey\": \"synthetisches-jsonc-geheimnis\""));
    assert!(after_unset.contains("// Provider-Konfiguration"));

    let before_refused = fs::read_to_string(&jsonc_path).unwrap();
    let output = output_of(file_tool_command(
        &config_path,
        &[
            "opencode",
            "set",
            "/provider/llama/options/apiKey",
            "argument-geheimnis",
        ],
    ));
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("--stdin"));
    assert!(!err.contains("argument-geheimnis"));
    assert_eq!(fs::read_to_string(&jsonc_path).unwrap(), before_refused);

    let output = output_with_stdin(
        file_tool_command(
            &config_path,
            &[
                "opencode",
                "set",
                "/provider/llama/options/apiKey",
                "--stdin",
            ],
        ),
        "neues-jsonc-geheimnis\n",
    );
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(!stdout(&output).contains("neues-jsonc-geheimnis"));
    assert!(!stderr(&output).contains("neues-jsonc-geheimnis"));
    let after_secret = fs::read_to_string(&jsonc_path).unwrap();
    assert!(after_secret.contains("\"apiKey\": \"neues-jsonc-geheimnis\""));
    assert!(after_secret.contains("// Provider-Konfiguration"));
    assert_eq!(
        fs::metadata(&jsonc_path).unwrap().permissions().mode() & 0o777,
        0o640
    );

    let output = output_of(file_tool_command(&config_path, &["opencode", "show"]));
    assert!(!stdout(&output).contains("neues-jsonc-geheimnis"));
}

#[test]
fn file_commands_report_missing_configuration_and_invalid_jsonc_without_leaks() {
    let directory = TempDir::new().expect("Tempdir");
    let config_path = directory.path().join("config.toml");
    write_private_config(&config_path, "");

    let output = output_of(file_tool_command(&config_path, &["models", "show"]));
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("models_dir"));
    assert_eq!(stdout(&output), "");

    let output = output_of(file_tool_command(&config_path, &["opencode", "show"]));
    assert_eq!(output.status.code(), Some(2));
    assert!(stderr(&output).contains("opencode_jsonc"));
    assert_eq!(stdout(&output), "");

    let invalid_path = directory.path().join("invalid.jsonc");
    fs::write(
        &invalid_path,
        "{ \"apiKey\": 'synthetischer-inhalt-geheim' }",
    )
    .unwrap();
    write_private_config(
        &config_path,
        &format!("opencode_jsonc = \"{}\"\n", invalid_path.display()),
    );
    let output = output_of(file_tool_command(&config_path, &["opencode", "show"]));
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("kein gültiges JSONC"));
    assert!(err.contains("Zeile 1"));
    assert!(!err.contains("synthetischer-inhalt-geheim"));
    assert!(!stdout(&output).contains("synthetischer-inhalt-geheim"));

    let models_dir = directory.path().join("models");
    fs::create_dir(&models_dir).unwrap();
    let models_path = models_dir.join("models.ini");
    fs::write(&models_path, "keine gueltige zeile synthetischer-inhalt\n").unwrap();
    write_private_config(
        &config_path,
        &format!("models_dir = \"{}\"\n", models_dir.display()),
    );
    let output = output_of(file_tool_command(&config_path, &["models", "show"]));
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("Zeile 1"));
    assert!(!err.contains("synthetischer-inhalt"));
}

#[test]
fn config_with_api_key_rejects_open_permissions() {
    let directory = TempDir::new().expect("Tempdir");
    let config_path = directory.path().join("config.toml");
    fs::write(&config_path, format!("api_key = \"{TEST_KEY}\"\n")).unwrap();
    fs::set_permissions(&config_path, fs::Permissions::from_mode(0o644)).unwrap();

    let output = output_of({
        let mut cmd = binary();
        cmd.env_remove("LLAMA_API_KEY")
            .arg("--config")
            .arg(&config_path)
            .args(["--url", "http://127.0.0.1:1", "status"]);
        cmd
    });
    assert_eq!(output.status.code(), Some(2));
    let err = stderr(&output);
    assert!(err.contains("chmod 600"));
    assert!(err.contains("api_key"));
    assert!(!err.contains(TEST_KEY));
    assert!(!stdout(&output).contains(TEST_KEY));
}

#[test]
fn telemetry_prints_router_and_host_snapshot_without_secrets() {
    let metrics_body = "\
llamacpp:prompt_tokens_seconds 123.5\n\
llamacpp:predicted_tokens_seconds 45.25\n\
llamacpp:requests_processing 1\n\
llamacpp:requests_deferred 2\n\
llamacpp:n_busy_slots_per_decode 0.75\n\
llamacpp:prompt_tokens_total 1000\n\
llamacpp:prompt_tokens_cached_total 200\n\
llamacpp:tokens_predicted_total 500\n\
llamacpp:prompt_seconds_total 8\n\
llamacpp:tokens_predicted_seconds_total 10\n\
llamacpp:n_decode_total 42\n\
llamacpp:n_tokens_max 4096\n";
    let slots_body = r#"[{"id":0,"n_ctx":32768,"is_processing":true,"n_prompt_tokens":1200,
        "n_prompt_tokens_processed":1000,"n_prompt_tokens_cache":200,
        "next_token":[{"n_decoded":55}],"prompt":"geheimer Prompt","generated":"geheime Antwort"}]"#;
    let directory = TempDir::new().unwrap();
    let missing = directory.path().join("fehlt.gguf");
    let inventory = models(&format!(
        r#"{},{{"id":"kaputt","aliases":[],"status":{{"value":"unloaded","failed":true,"exit_code":1,
        "args":["/bin/llama-server","--port","1","--api-key","geheimes-argument","--ctx-size","8192","--model","{}"]}}}}"#,
        model("qwen-test", "loaded"),
        missing.display()
    ));
    let stub = StubServer::start(vec![
        StubResponse::json(200, inventory.clone()),
        StubResponse::json(200, inventory),
        StubResponse::text(200, metrics_body),
        StubResponse::json(200, slots_body),
    ]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY);
    cmd.env("PATH", "/nonexistent");
    cmd.arg("telemetry");

    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0));
    let out = stdout(&output);
    let report = json(&output);
    let failed = &report["models"][1];
    assert_eq!(failed["failed"], true);
    assert_eq!(failed["exit_code"], 1);
    assert_eq!(failed["settings"], "ctx-size=8192");
    assert_eq!(failed["unreadable_files"][0], missing.display().to_string());
    assert!(!out.contains("geheimes-argument"));
    let active = &report["active"];
    assert_eq!(active["id"], "qwen-test");
    assert_eq!(active["prompt_tokens_per_s"], 125.0);
    assert_eq!(active["generated_tokens_per_s"], 50.0);
    assert_eq!(active["requests_waiting"], 2);
    assert_eq!(active["slots"][0]["ctx"], 32768);
    assert!(report["host"]["ram_available_mib"].is_u64());
    assert!(report["host"].get("gpu").is_none());
    assert!(!out.contains('\x1b'));
    assert!(!out.contains(TEST_KEY));
    assert!(!out.contains("geheimer Prompt"));
    assert!(!out.contains("geheime Antwort"));
    assert_eq!(stderr(&output), "");

    let requests = stub.requests();
    assert_eq!(requests.len(), 4);
    assert_eq!(requests[0].path, "/models");
    assert_eq!(requests[1].path, "/models");
    assert_eq!(requests[2].path, "/metrics?model=qwen-test&autoload=false");
    assert_eq!(requests[3].path, "/slots?model=qwen-test&autoload=false");
    for request in requests {
        assert_eq!(request.method, "GET");
        assert_eq!(
            request.header("authorization"),
            Some("Bearer synthetic-secret-key")
        );
    }
}

#[test]
fn telemetry_reports_unavailable_router_metrics_but_keeps_host_values() {
    let stub = StubServer::start(vec![
        StubResponse::json(200, models(&model("qwen-test", "loaded"))),
        StubResponse::json(200, models(&model("qwen-test", "loaded"))),
        StubResponse::json(
            501,
            r#"{"error":{"message":"Start it with --metrics","code":501}}"#,
        ),
        StubResponse::json(
            501,
            r#"{"error":{"message":"Start it with --slots","code":501}}"#,
        ),
    ]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY);
    cmd.env("PATH", "/nonexistent");
    cmd.arg("telemetry");

    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0));
    let out = stdout(&output);
    let active = &json(&output)["active"];
    for field in ["metrics_error", "slots_error"] {
        assert!(active[field].as_str().unwrap().contains("HTTP 501"));
    }
    assert!(out.contains("\"host\""));
    assert!(!out.contains(TEST_KEY));
}

#[test]
fn telemetry_exits_with_status_unknown_when_models_endpoint_fails() {
    let stub = StubServer::start(vec![StubResponse::json(
        500,
        r#"{"error":{"message":"Router defekt","code":500}}"#,
    )]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY);
    cmd.env("PATH", "/nonexistent");
    cmd.arg("telemetry");

    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(3));
    // Host-Werte helfen auch dann, wenn der Router nicht antwortet.
    let report = json(&output);
    assert!(
        report["router_error"]
            .as_str()
            .unwrap()
            .contains("HTTP 500")
    );
    assert!(report["host"].is_object());
    assert!(report.get("models").is_none());
    let err = stderr(&output);
    assert!(err.contains("Status unbekannt"));
    assert!(err.contains("HTTP 500"));
    assert!(!err.contains(TEST_KEY));
}

#[test]
fn telemetry_without_loaded_model_reports_no_model_and_host_values() {
    let body = models(&model("qwen-test", "unloaded"));
    let stub = StubServer::start(vec![
        StubResponse::json(200, body.clone()),
        StubResponse::json(200, body),
    ]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY);
    cmd.env("PATH", "/nonexistent");
    cmd.arg("telemetry");

    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0));
    let report = json(&output);
    assert!(report["active"].is_null());
    assert_eq!(report["models"][0]["state"], "unloaded");
    assert!(report["host"].is_object());
    let requests = stub.requests();
    assert!(requests.iter().all(|request| request.path == "/models"));
}

#[test]
fn telemetry_with_multiple_active_models_reports_ambiguity_without_guessing() {
    let body = models(&format!(
        "{},{}",
        model("qwen-test", "loaded"),
        model("llama-test", "sleeping")
    ));
    let stub = StubServer::start(vec![
        StubResponse::json(200, body.clone()),
        StubResponse::json(200, body),
    ]);
    let mut cmd = command(&stub.base_url());
    cmd.env("LLAMA_API_KEY", TEST_KEY);
    cmd.env("PATH", "/nonexistent");
    cmd.arg("telemetry");

    let output = output_of(cmd);
    assert_eq!(output.status.code(), Some(0));
    let active = &json(&output)["active"];
    assert_eq!(
        active["ids"],
        serde_json::json!(["qwen-test", "llama-test"])
    );
    assert!(active["error"].is_string());
    let requests = stub.requests();
    assert!(requests.iter().all(|request| request.path == "/models"));
}

// --- Simulationsmodus: kein Router, keine Konfiguration, kein API-Key ----------

fn simulation_binary() -> Command {
    // Bewusst ohne API-Key-Quelle und mit nicht vorhandener Konfiguration:
    // der Simulationsmodus darf davon nichts lesen und nichts benötigen.
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_deepthought"));
    cmd.env("XDG_CONFIG_HOME", empty_config_home())
        .env_remove("LLAMA_API_KEY")
        .stdin(Stdio::null());
    cmd
}

#[test]
fn simulation_status_lists_simulated_models_without_config_or_key() {
    let output = simulation_binary()
        .args(["--simulation", "status"])
        .output()
        .expect("deepthought starten");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(stdout.contains("sim-qwen3-8b"), "{stdout}");
    assert!(stdout.contains("sim-llama-70b"), "{stdout}");
}

#[test]
fn simulation_switch_to_alias_confirms_loaded_state() {
    let output = simulation_binary()
        .args(["--simulation", "switch", "qwen"])
        .output()
        .expect("deepthought starten");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert!(stdout.contains("sim-qwen3-8b ist geladen"), "{stdout}");
}

#[test]
fn simulation_unknown_model_exits_with_unknown_target_code() {
    let output = simulation_binary()
        .args(["--simulation", "switch", "gibt-es-nicht"])
        .output()
        .expect("deepthought starten");
    assert_eq!(output.status.code(), Some(4), "{output:?}");
}

#[test]
fn simulation_telemetry_runs_offline() {
    let output = simulation_binary()
        .args(["--simulation", "telemetry"])
        .output()
        .expect("deepthought starten");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(json(&output)["models"][0]["id"], "sim-qwen3-8b");
}

#[test]
fn simulation_rejects_config_commands_without_reading_config() {
    let output = simulation_binary()
        .args(["--simulation", "config"])
        .output()
        .expect("deepthought starten");
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--simulation"), "{stderr}");
}
