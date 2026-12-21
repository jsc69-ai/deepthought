//! Dünnes CLI: Argumente, API-Key-Quelle, Formatierung und Exitcodes.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};

use crate::app::{
    FailureKind, Manager, ModelState, Snapshot, SwitchFailure, SwitchOptions, SwitchOutcome,
    SystemClock, UnloadOutcome,
};
use crate::config::Config;
use crate::edit::{
    FileEditError, is_sensitive_key, read_stdin_value, read_text, write_text_preserving_format,
};
use crate::lock::{LockError, SwitchLock};
use crate::models_ini;
use crate::opencode;
use crate::router::HttpRouter;
use crate::telemetry::{
    SystemHostProbe, TelemetryCollector, format_telemetry, format_telemetry_colored,
};
use crate::tui::{self, TuiOptions};

pub const EXIT_OK: u8 = 0;
pub const EXIT_CONFIG: u8 = 2;
pub const EXIT_STATUS_UNKNOWN: u8 = 3;
pub const EXIT_UNKNOWN_TARGET: u8 = 4;
pub const EXIT_SWITCH_UNCONFIRMED: u8 = 5;
pub const EXIT_SWITCH_IN_PROGRESS: u8 = 6;
pub const EXIT_ENTRY_NOT_FOUND: u8 = 7;

const DEFAULT_URL: &str = "http://192.168.178.42:8080";

#[derive(Debug, Parser)]
#[command(
    name = "deepthought",
    version,
    about = "Verwaltung des lokalen llama.cpp-Routers DeepThought",
    after_help = "API-Key: --api-key-file hat Vorrang vor api_key in der Konfigurationsdatei,\n\
                  danach gilt die Umgebungsvariable LLAMA_API_KEY.\n\
                  Exitcodes: 0 Erfolg, 2 ungültige Argumente/Konfiguration, 3 Status unbekannt,\n\
                  4 Zielmodell unbekannt, 5 Modellwechsel nicht bestätigt, 6 eigener Wechsel läuft bereits,\n\
                  7 Eintrag in models.ini/opencode.jsonc nicht gefunden."
)]
pub struct Cli {
    /// Basis-URL des Routers
    #[arg(long, global = true, default_value = DEFAULT_URL, value_name = "URL")]
    pub url: String,

    /// Konfigurationsdatei (Standard: $XDG_CONFIG_HOME/deepthought/config.toml bzw. ~/.config/deepthought/config.toml)
    #[arg(long, global = true, value_name = "PFAD")]
    pub config: Option<PathBuf>,

    /// Datei mit LLAMA_API_KEY (z. B. /etc/llm/llama.env); wird nur bei ausdrücklicher Angabe gelesen
    #[arg(long, global = true, value_name = "PFAD")]
    pub api_key_file: Option<PathBuf>,

    /// Verbindungs-Timeout in Sekunden
    #[arg(
        long,
        global = true,
        default_value_t = 3,
        value_name = "SEKUNDEN",
        value_parser = clap::value_parser!(u64).range(1..=86_400)
    )]
    pub connect_timeout: u64,

    /// Timeout einer einzelnen HTTP-Anfrage in Sekunden
    #[arg(
        long,
        global = true,
        default_value_t = 10,
        value_name = "SEKUNDEN",
        value_parser = clap::value_parser!(u64).range(1..=86_400)
    )]
    pub request_timeout: u64,

    /// Maximale Wartezeit auf bestätigte Entlade-/Ladezustände in Sekunden
    #[arg(
        long,
        global = true,
        default_value_t = 300,
        value_name = "SEKUNDEN",
        value_parser = clap::value_parser!(u64).range(1..=86_400)
    )]
    pub wait_timeout: u64,

    /// Abstand zwischen Statusabfragen beim Warten in Millisekunden
    #[arg(
        long,
        global = true,
        default_value_t = 500,
        value_name = "MILLISEKUNDEN",
        value_parser = clap::value_parser!(u64).range(1..=60_000)
    )]
    pub poll_interval_ms: u64,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Bestand und Ladezustand aus dem Router anzeigen
    Status,
    /// Bestätigt auf ein Zielmodell wechseln
    Switch {
        /// Modell-ID oder Alias laut Router
        #[arg(value_name = "MODELL")]
        model: String,
    },
    /// Geladenes Modell bestätigt entladen
    Unload {
        /// Modell-ID oder Alias laut Router
        #[arg(value_name = "MODELL")]
        model: String,
    },
    /// Momentaufnahme der Router- und Host-Telemetrie anzeigen
    Telemetry,
    /// Interaktive Terminal-Oberfläche für Status, Modellwechsel und Entladen
    Tui,
    /// Wirksame Tool-Konfiguration ohne API-Key-Wert anzeigen
    Config,
    /// Konfigurierte models.ini anzeigen oder formatwahrend bearbeiten
    Models {
        #[command(subcommand)]
        command: ModelsCommand,
    },
    /// Konfigurierte opencode.jsonc anzeigen oder formatwahrend bearbeiten
    Opencode {
        #[command(subcommand)]
        command: OpencodeCommand,
    },
}

#[derive(Debug, Subcommand)]
pub enum ModelsCommand {
    /// Datei anzeigen (sensible Werte maskiert)
    Show,
    /// Wert eines Schlüssels anzeigen (sensible Werte maskiert)
    Get {
        /// Sektionsname, z. B. [*] oder ein Modellname
        #[arg(value_name = "SEKTION")]
        section: String,
        /// Schlüsselname in der Sektion
        #[arg(value_name = "SCHLÜSSEL")]
        key: String,
    },
    /// Wert setzen oder Schlüssel beziehungsweise Sektion anlegen
    Set {
        /// Sektionsname, z. B. [*] oder ein Modellname
        #[arg(value_name = "SEKTION")]
        section: String,
        /// Schlüsselname in der Sektion
        #[arg(value_name = "SCHLÜSSEL")]
        key: String,
        /// Neuer Wert; bei sensiblen Schlüsseln nur über --stdin
        #[arg(
            value_name = "WERT",
            required_unless_present = "stdin",
            conflicts_with = "stdin"
        )]
        value: Option<String>,
        /// Wert von stdin lesen (bei sensiblen Schlüsseln Pflicht)
        #[arg(long)]
        stdin: bool,
    },
    /// Schlüssel samt Zeile entfernen
    Unset {
        /// Sektionsname, z. B. [*] oder ein Modellname
        #[arg(value_name = "SEKTION")]
        section: String,
        /// Schlüsselname in der Sektion
        #[arg(value_name = "SCHLÜSSEL")]
        key: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum OpencodeCommand {
    /// Datei anzeigen (sensible Werte maskiert)
    Show,
    /// Wert an einem JSON-Pointer anzeigen (sensible Werte maskiert)
    Get {
        /// JSON-Pointer, z. B. /provider/llama/models/qwen3-8b/name
        #[arg(value_name = "JSON-POINTER")]
        pointer: String,
    },
    /// Wert setzen oder Objektfeld anlegen
    Set {
        /// JSON-Pointer, z. B. /provider/llama/models/qwen3-8b/name
        #[arg(value_name = "JSON-POINTER")]
        pointer: String,
        /// Gültiger JSON-Wert (true, 123, "text", {...}) oder Zeichenkette; bei sensiblen Feldern nur über --stdin
        #[arg(
            value_name = "WERT",
            required_unless_present = "stdin",
            conflicts_with = "stdin"
        )]
        value: Option<String>,
        /// Wert als Zeichenkette von stdin lesen (bei sensiblen Feldern Pflicht)
        #[arg(long)]
        stdin: bool,
    },
    /// Objektfeld oder Array-Element entfernen
    Unset {
        /// JSON-Pointer, z. B. /provider/llama/models/qwen3-8b/name
        #[arg(value_name = "JSON-POINTER")]
        pointer: String,
    },
}

pub fn run() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            let code = error.exit_code();
            let _ = error.print();
            return ExitCode::from(u8::try_from(code).unwrap_or(EXIT_CONFIG));
        }
    };
    ExitCode::from(execute(cli))
}

fn execute(cli: Cli) -> u8 {
    if let Command::Switch { model } | Command::Unload { model } = &cli.command
        && model.trim().is_empty()
    {
        eprintln!("Ungültiger Modellname: darf nicht leer sein.");
        return EXIT_CONFIG;
    }

    if matches!(&cli.command, Command::Tui) && !tui::terminal_is_interactive() {
        eprintln!("{}", tui::NOT_INTERACTIVE_MESSAGE);
        return EXIT_CONFIG;
    }

    let config = match Config::load(cli.config.as_deref()) {
        Ok(config) => config,
        Err(message) => {
            eprintln!("Konfigurationsfehler: {message}");
            return EXIT_CONFIG;
        }
    };

    if matches!(&cli.command, Command::Config) {
        print_config_summary(&config, &cli);
        return EXIT_OK;
    }

    if let Command::Models { command } = &cli.command {
        return execute_models(&config, command);
    }
    if let Command::Opencode { command } = &cli.command {
        return execute_opencode(&config, command);
    }

    let api_key = match resolve_api_key(&cli, &config) {
        Ok(key) => key,
        Err(message) => {
            eprintln!("Konfigurationsfehler: {message}");
            return EXIT_CONFIG;
        }
    };

    let router = match HttpRouter::new(
        &cli.url,
        api_key,
        Duration::from_secs(cli.connect_timeout),
        Duration::from_secs(cli.request_timeout),
    ) {
        Ok(router) => router,
        Err(error) => {
            eprintln!("Konfigurationsfehler: {error}");
            return EXIT_CONFIG;
        }
    };

    let clock = SystemClock::new();
    let options = SwitchOptions {
        wait_timeout: Duration::from_secs(cli.wait_timeout),
        poll_interval: Duration::from_millis(cli.poll_interval_ms),
    };

    match cli.command {
        Command::Status => {
            let manager = Manager::new(&router, &clock, options);
            match manager.status() {
                Ok(snapshot) if snapshot.has_unknown_states() => {
                    eprintln!(
                        "Status unbekannt: Router meldet unbekannte Modellzustände: {}",
                        describe_unknown(&snapshot)
                    );
                    EXIT_STATUS_UNKNOWN
                }
                Ok(snapshot) => {
                    print!("{}", format_inventory(&snapshot));
                    EXIT_OK
                }
                Err(error) => {
                    eprintln!("Status unbekannt: {error}");
                    EXIT_STATUS_UNKNOWN
                }
            }
        }
        Command::Switch { model } => {
            let _lock = match SwitchLock::acquire() {
                Ok(lock) => lock,
                Err(LockError::Busy) => {
                    eprintln!("Ein eigener Modellwechsel läuft bereits; nichts geändert.");
                    return EXIT_SWITCH_IN_PROGRESS;
                }
                Err(LockError::Io(message)) => {
                    eprintln!("Konfigurationsfehler: {message}");
                    return EXIT_CONFIG;
                }
            };

            let manager = Manager::new(&router, &clock, options);
            match manager.switch(&model) {
                Ok(SwitchOutcome::Switched {
                    previous, target, ..
                }) => {
                    let previous = previous
                        .as_deref()
                        .unwrap_or("kein Modell geladen")
                        .to_owned();
                    println!("Modellwechsel bestätigt: {target} ist geladen (vorher: {previous}).");
                    EXIT_OK
                }
                Ok(SwitchOutcome::AlreadyLoaded { target, .. }) => {
                    println!("{target} ist bereits geladen; nichts geändert.");
                    EXIT_OK
                }
                Err(failure) => {
                    print_failure(&failure);
                    exit_code_for(&failure)
                }
            }
        }
        Command::Unload { model } => {
            let _lock = match SwitchLock::acquire() {
                Ok(lock) => lock,
                Err(LockError::Busy) => {
                    eprintln!("Ein eigener Modellwechsel läuft bereits; nichts geändert.");
                    return EXIT_SWITCH_IN_PROGRESS;
                }
                Err(LockError::Io(message)) => {
                    eprintln!("Konfigurationsfehler: {message}");
                    return EXIT_CONFIG;
                }
            };

            let manager = Manager::new(&router, &clock, options);
            match manager.unload(&model) {
                Ok(UnloadOutcome::Unloaded { target, .. }) => {
                    println!("Entladen bestätigt: {target} ist entladen.");
                    EXIT_OK
                }
                Ok(UnloadOutcome::NotLoaded { target, .. }) => {
                    println!("{target} ist nicht geladen; nichts geändert.");
                    EXIT_OK
                }
                Err(failure) => {
                    print_failure(&failure);
                    exit_code_for(&failure)
                }
            }
        }
        Command::Telemetry => {
            let mut host = SystemHostProbe;
            let mut collector = TelemetryCollector::new(&router, &mut host);
            match collector.collect() {
                Ok(snapshot) => {
                    let color = std::io::stdout().is_terminal()
                        && std::env::var_os("NO_COLOR").is_none()
                        && std::env::var("TERM")
                            .map(|term| term != "dumb")
                            .unwrap_or(true);
                    if color {
                        print!("{}", format_telemetry_colored(&snapshot));
                    } else {
                        print!("{}", format_telemetry(&snapshot));
                    }
                    EXIT_OK
                }
                Err(error) => {
                    eprintln!("Status unbekannt: {error}");
                    EXIT_STATUS_UNKNOWN
                }
            }
        }
        Command::Tui => {
            let router_url = cli.url.clone();
            let tui_options = TuiOptions {
                router_url,
                switch: options,
                refresh_interval: Duration::from_secs(5),
                telemetry_interval: Duration::from_secs(1),
                models_ini: config.models_ini.clone(),
                opencode_jsonc: config.opencode_jsonc.clone(),
            };
            match tui::run(Arc::new(router), tui_options) {
                Ok(()) => EXIT_OK,
                Err(message) => {
                    eprintln!("TUI-Fehler: {message}");
                    EXIT_CONFIG
                }
            }
        }
        Command::Config => unreachable!("config wird vor der API-Key-Auflösung behandelt"),
        Command::Models { .. } | Command::Opencode { .. } => {
            unreachable!("Dateibearbeitung wird vor der API-Key-Auflösung behandelt")
        }
    }
}

fn configured_file<'a>(path: Option<&'a PathBuf>, field: &str) -> Result<&'a Path, u8> {
    match path {
        Some(path) => Ok(path.as_path()),
        None => {
            eprintln!(
                "Konfigurationsfehler: {field} ist in der Tool-Konfiguration nicht konfiguriert."
            );
            Err(EXIT_CONFIG)
        }
    }
}

fn report_file_error(error: FileEditError) -> u8 {
    match error {
        FileEditError::Invalid(message) => {
            eprintln!("Konfigurationsfehler: {message}");
            EXIT_CONFIG
        }
        FileEditError::NotFound(message) => {
            eprintln!("Nicht gefunden: {message}");
            EXIT_ENTRY_NOT_FOUND
        }
    }
}

fn commit_file(
    path: &Path,
    label: &str,
    original: &str,
    updated: &str,
    success_message: &str,
) -> u8 {
    match write_text_preserving_format(path, label, original, updated) {
        Ok(true) => {
            println!("{success_message}");
            EXIT_OK
        }
        Ok(false) => {
            println!("{success_message} (unverändert)");
            EXIT_OK
        }
        Err(error) => report_file_error(error),
    }
}

fn value_for_set(
    raw: Option<&str>,
    use_stdin: bool,
    sensitive: bool,
    field_label: &str,
) -> Result<(String, bool), FileEditError> {
    if sensitive && !use_stdin {
        return Err(FileEditError::Invalid(format!(
            "Sensible Werte für '{field_label}' werden nur über --stdin gelesen, nicht als Argument."
        )));
    }
    if use_stdin {
        Ok((read_stdin_value()?, true))
    } else {
        Ok((raw.unwrap_or_default().to_owned(), false))
    }
}

fn execute_models(config: &Config, command: &ModelsCommand) -> u8 {
    const LABEL: &str = "models.ini";
    let path = match configured_file(config.models_ini.as_ref(), "models_ini") {
        Ok(path) => path,
        Err(code) => return code,
    };
    let content = match read_text(path, LABEL) {
        Ok(content) => content,
        Err(error) => return report_file_error(error),
    };

    match command {
        ModelsCommand::Show => match models_ini::show(&content, LABEL) {
            Ok(shown) => {
                print!("{shown}");
                EXIT_OK
            }
            Err(error) => report_file_error(error),
        },
        ModelsCommand::Get { section, key } => {
            match models_ini::get(&content, LABEL, section, key) {
                Ok(value) => {
                    println!("{value}");
                    EXIT_OK
                }
                Err(error) => report_file_error(error),
            }
        }
        ModelsCommand::Set {
            section,
            key,
            value,
            stdin,
        } => {
            let sensitive = is_sensitive_key(key);
            let field_label = format!("{section}.{key}");
            let (value, _from_stdin) =
                match value_for_set(value.as_deref(), *stdin, sensitive, &field_label) {
                    Ok(value) => value,
                    Err(error) => return report_file_error(error),
                };
            let updated = match models_ini::set(&content, LABEL, section, key, &value) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {section}.{key} gesetzt (Wert nicht angezeigt)."),
            )
        }
        ModelsCommand::Unset { section, key } => {
            let updated = match models_ini::unset(&content, LABEL, section, key) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {section}.{key} entfernt."),
            )
        }
    }
}

fn execute_opencode(config: &Config, command: &OpencodeCommand) -> u8 {
    const LABEL: &str = "opencode.jsonc";
    let path = match configured_file(config.opencode_jsonc.as_ref(), "opencode_jsonc") {
        Ok(path) => path,
        Err(code) => return code,
    };
    let content = match read_text(path, LABEL) {
        Ok(content) => content,
        Err(error) => return report_file_error(error),
    };

    match command {
        OpencodeCommand::Show => match opencode::show(&content, LABEL) {
            Ok(shown) => {
                print!("{shown}");
                EXIT_OK
            }
            Err(error) => report_file_error(error),
        },
        OpencodeCommand::Get { pointer } => match opencode::get(&content, LABEL, pointer) {
            Ok(value) => {
                println!("{value}");
                EXIT_OK
            }
            Err(error) => report_file_error(error),
        },
        OpencodeCommand::Set {
            pointer,
            value,
            stdin,
        } => {
            let sensitive = match opencode::pointer_targets_sensitive(pointer, LABEL) {
                Ok(sensitive) => sensitive,
                Err(error) => return report_file_error(error),
            };
            let (raw_value, from_stdin) =
                match value_for_set(value.as_deref(), *stdin, sensitive, pointer) {
                    Ok(value) => value,
                    Err(error) => return report_file_error(error),
                };
            let parsed = match opencode::parse_value(&raw_value, from_stdin) {
                Ok(value) => value,
                Err(error) => return report_file_error(error),
            };
            let updated = match opencode::set(&content, LABEL, pointer, parsed) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {pointer} gesetzt (Wert nicht angezeigt)."),
            )
        }
        OpencodeCommand::Unset { pointer } => {
            let updated = match opencode::unset(&content, LABEL, pointer) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {pointer} entfernt."),
            )
        }
    }
}

fn print_config_summary(config: &Config, cli: &Cli) {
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

    match &config.models_ini {
        Some(path) => println!("models.ini: {}", path.display()),
        None => println!("models.ini: nicht konfiguriert"),
    }
    match &config.opencode_jsonc {
        Some(path) => println!("opencode.jsonc: {}", path.display()),
        None => println!("opencode.jsonc: nicht konfiguriert"),
    }
}

fn api_key_env_present() -> bool {
    matches!(env::var("LLAMA_API_KEY"), Ok(value) if !value.trim().is_empty())
}

fn exit_code_for(failure: &SwitchFailure) -> u8 {
    match failure.kind {
        FailureKind::UnknownTarget => EXIT_UNKNOWN_TARGET,
        FailureKind::StatusUnavailable => EXIT_STATUS_UNKNOWN,
        FailureKind::InvalidState | FailureKind::RequestFailed | FailureKind::Unconfirmed => {
            EXIT_SWITCH_UNCONFIRMED
        }
    }
}

fn print_failure(failure: &SwitchFailure) {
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

fn format_last_state(snapshot: Option<&Snapshot>) -> String {
    match snapshot {
        Some(snapshot) => summarize_snapshot(snapshot),
        None => "Status unbekannt (keine erfolgreiche Statusabfrage)".to_owned(),
    }
}

fn format_inventory(snapshot: &Snapshot) -> String {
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

fn resolve_api_key(cli: &Cli, config: &Config) -> Result<String, String> {
    let key = match &cli.api_key_file {
        Some(path) => read_api_key_file(path)?,
        None => match &config.api_key {
            Some(key) => key.clone(),
            None => read_api_key_env()?,
        },
    };
    if key.is_empty() || key.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("API-Key ist leer oder enthält unzulässige Zeichen.".to_owned());
    }
    Ok(key)
}

fn read_api_key_env() -> Result<String, String> {
    match env::var("LLAMA_API_KEY") {
        Ok(value) if !value.trim().is_empty() => Ok(value.trim().to_owned()),
        Ok(_) => Err(
            "LLAMA_API_KEY ist leer; Umgebungsvariable setzen, api_key in der Konfigurationsdatei eintragen oder --api-key-file angeben."
                .to_owned(),
        ),
        Err(env::VarError::NotPresent) => {
            Err(
                "API-Key fehlt: --api-key-file angeben, api_key in der Konfigurationsdatei eintragen oder LLAMA_API_KEY setzen."
                    .to_owned(),
            )
        }
        Err(env::VarError::NotUnicode(_)) => {
            Err("LLAMA_API_KEY enthält ungültige Zeichen.".to_owned())
        }
    }
}

fn read_api_key_file(path: &Path) -> Result<String, String> {
    let content = fs::read_to_string(path).map_err(|error| {
        format!(
            "API-Key-Datei '{}' kann nicht gelesen werden: {}",
            path.display(),
            error
        )
    })?;

    let mut found: Option<String> = None;
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let assignment = trimmed
            .strip_prefix("export ")
            .map(str::trim_start)
            .unwrap_or(trimmed);
        let Some((raw_key, raw_value)) = assignment.split_once('=') else {
            continue;
        };
        if raw_key.trim() != "LLAMA_API_KEY" {
            continue;
        }
        if found.is_some() {
            return Err(format!(
                "API-Key-Datei '{}' enthält LLAMA_API_KEY mehrfach.",
                path.display()
            ));
        }
        let value = parse_dotenv_value(raw_value).map_err(|reason| {
            format!(
                "API-Key-Datei '{}': ungültiger Wert für LLAMA_API_KEY ({reason}).",
                path.display()
            )
        })?;
        if value.is_empty() {
            return Err(format!(
                "API-Key-Datei '{}': LLAMA_API_KEY ist leer.",
                path.display()
            ));
        }
        found = Some(value);
    }

    found.ok_or_else(|| {
        format!(
            "API-Key-Datei '{}' enthält keinen Eintrag LLAMA_API_KEY.",
            path.display()
        )
    })
}

/// Kleiner Parser für `KEY=WERT`-Zeilen; Fehlermeldungen enthalten nie den Wert.
fn parse_dotenv_value(raw: &str) -> Result<String, &'static str> {
    let value = raw.trim_start();
    if let Some(rest) = value.strip_prefix('"') {
        let mut parsed = String::new();
        let mut chars = rest.chars();
        let mut closed = false;
        while let Some(character) = chars.next() {
            match character {
                '\\' => match chars.next() {
                    Some('n') => parsed.push('\n'),
                    Some('r') => parsed.push('\r'),
                    Some('t') => parsed.push('\t'),
                    Some('\\') => parsed.push('\\'),
                    Some('"') => parsed.push('"'),
                    Some(other) => {
                        parsed.push('\\');
                        parsed.push(other);
                    }
                    None => return Err("unvollständige Escape-Sequenz"),
                },
                '"' => {
                    closed = true;
                    break;
                }
                other => parsed.push(other),
            }
        }
        if !closed {
            return Err("Anführungszeichen nicht geschlossen");
        }
        let trailing = chars.as_str().trim_start();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return Err("unerwarteter Text nach schließendem Anführungszeichen");
        }
        Ok(parsed)
    } else if let Some(rest) = value.strip_prefix('\'') {
        let Some(end) = rest.find('\'') else {
            return Err("Anführungszeichen nicht geschlossen");
        };
        let (inside, after) = rest.split_at(end);
        let trailing = after[1..].trim_start();
        if !trailing.is_empty() && !trailing.starts_with('#') {
            return Err("unerwarteter Text nach schließendem Anführungszeichen");
        }
        Ok(inside.to_owned())
    } else {
        Ok(value
            .split('#')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_owned())
    }
}

#[cfg(test)]
mod tests {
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
}
