//! Textausgaben für Konfiguration, Status und Fehler.

use super::*;

pub(super) fn print_config_summary(config: &Config, cli: &Cli) {
    match &config.path {
        Some(path) => println!("Konfigurationsdatei: {}", path.display()),
        None => match Config::default_path() {
            Some(path) => println!(
                "Konfigurationsdatei: keine vorhanden (Standard: {})",
                path.display()
            ),
            None => {
                println!("Konfigurationsdatei: keine vorhanden (Standardpfad nicht ermittelbar)")
            }
        },
    }

    let url_source = if cli.url.is_some() {
        " (--url)"
    } else if config.url.is_some() {
        ""
    } else {
        " (Standard)"
    };
    println!("url: {}{url_source}", router_url(cli, config));

    let key_source = if let Some(path) = &cli.api_key_file {
        format!("--api-key-file ({})", path.display())
    } else if config.api_key.is_some() {
        "api_key in Konfigurationsdatei (Wert wird nicht angezeigt)".to_owned()
    } else if api_key_env_present() {
        "Umgebungsvariable LLAMA_API_KEY (Wert wird nicht angezeigt)".to_owned()
    } else {
        "nicht konfiguriert".to_owned()
    };
    println!("API-Key: {key_source}");

    match &config.models_dir {
        Some(path) => {
            let source = if cli.models_dir.is_some() {
                " (überschrieben durch --models-dir)"
            } else {
                ""
            };
            println!("models_dir: {}{source}", path.display());
            println!("models.ini: {}", path.join("models.ini").display());
        }
        None => {
            println!("models_dir: nicht konfiguriert");
            println!("models.ini: nicht konfiguriert (benötigt models_dir)");
        }
    }
    match &config.opencode_jsonc {
        Some(path) => println!("opencode.jsonc: {}", path.display()),
        None => println!("opencode.jsonc: nicht konfiguriert"),
    }
    match &config.llama_server {
        Some(path) => println!("llama_server: {}", path.display()),
        None => println!("llama_server: nicht konfiguriert (gesucht wird im PATH)"),
    }
    if let Some(dir) = config.benchmark_dir() {
        let source = match config.benchmark_dir {
            Some(_) => "",
            None => " (Standard, neben dem Programm)",
        };
        println!("benchmark_dir: {}{source}", dir.display());
    }
    println!(
        "opencode_provider: {}{}",
        config.opencode_provider_name(),
        if config.opencode_provider.is_some() {
            ""
        } else {
            " (Standard)"
        }
    );
    match &config.hf_token {
        Some(_) => println!("hf_token: in Konfigurationsdatei gesetzt (Wert wird nicht angezeigt)"),
        None => println!("hf_token: nicht konfiguriert"),
    }
}

pub(super) fn api_key_env_present() -> bool {
    matches!(env::var("LLAMA_API_KEY"), Ok(value) if !value.trim().is_empty())
}

pub(super) fn exit_code_for(failure: &SwitchFailure) -> u8 {
    match failure.kind {
        FailureKind::UnknownTarget => EXIT_UNKNOWN_TARGET,
        FailureKind::StatusUnavailable => EXIT_STATUS_UNKNOWN,
        FailureKind::InvalidState | FailureKind::RequestFailed | FailureKind::Unconfirmed => {
            EXIT_SWITCH_UNCONFIRMED
        }
    }
}

pub(super) fn print_failure(failure: &SwitchFailure) {
    eprintln!(
        "Fehler in Phase {}: {}",
        failure.phase.label(),
        failure.detail
    );
    eprintln!(
        "Zuletzt bestätigter Zustand: {}",
        format_last_state(failure.last_confirmed.as_ref())
    );
}

pub(super) fn format_last_state(snapshot: Option<&Snapshot>) -> String {
    match snapshot {
        Some(snapshot) => summarize_snapshot(snapshot),
        None => "Status unbekannt (keine erfolgreiche Statusabfrage)".to_owned(),
    }
}

pub(super) fn format_inventory(snapshot: &Snapshot) -> String {
    let mut output = String::new();
    if snapshot.models.is_empty() {
        output.push_str("Bestand: keine Modelle im Router gemeldet\n");
    } else {
        output.push_str("Bestand:\n");
        for model in &snapshot.models {
            let _ = write!(output, "  {}  [{}]", model.id, model.state.as_str());
            if !model.aliases.is_empty() {
                let _ = write!(output, "  Aliase: {}", model.aliases.join(", "));
            }
            if model.failed {
                match model.exit_code {
                    Some(code) => {
                        let _ = write!(output, "  fehlgeschlagen (exit_code {code})");
                    }
                    None => output.push_str("  fehlgeschlagen"),
                }
            }
            output.push('\n');
        }
    }
    let _ = writeln!(output, "Status: {}", summarize_snapshot(snapshot));
    output
}

pub(crate) fn summarize_snapshot(snapshot: &Snapshot) -> String {
    let active = snapshot.active_models();
    match active.as_slice() {
        [] => "Kein Modell geladen".to_owned(),
        [model] if model.state.is_loaded() => format!("Geladen: {}", model.id),
        [model] => match model.state {
            ModelState::Loading => format!("Kein Modell geladen; {} wird geladen", model.id),
            ModelState::Sleeping => {
                format!("{} ist im Schlafzustand (nicht bereit)", model.id)
            }
            _ => format!("{} ({})", model.id, model.state.as_str()),
        },
        many => {
            let entries = many
                .iter()
                .map(|model| format!("{} ({})", model.id, model.state.as_str()))
                .collect::<Vec<_>>()
                .join(", ");
            format!("Mehrere Modelle aktiv: {entries}")
        }
    }
}

pub(crate) fn describe_unknown(snapshot: &Snapshot) -> String {
    snapshot
        .unknown_models()
        .iter()
        .map(|model| format!("{} ({})", model.id, model.state.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}
