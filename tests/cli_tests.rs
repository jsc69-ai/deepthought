mod common;

use std::fs::{self, OpenOptions};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};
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
            "api_key = \"{TEST_KEY}\"\nmodels_ini = \"relative/models.ini\"\nopencode_jsonc = \"~/.config/opencode/opencode.jsonc\"\n"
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
        "models.ini: {}",
        directory.path().join("relative/models.ini").display()
    )));
    assert!(out.contains(&format!(
        "opencode.jsonc: {}",
        directory.path().join(".config/opencode/opencode.jsonc").display()
    )));
    assert!(!out.contains(TEST_KEY));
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
    assert!(out.contains("opencode.jsonc: nicht konfiguriert"));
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
        "api_key = \"synthetic-config-key\"\nmodels_ini = \"/tmp/models.ini\"\n",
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
