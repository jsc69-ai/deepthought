//! Dünnes CLI: Argumente, API-Key-Quelle, eigene Wechselsperre, Ausgabe und Exitcodes.

use std::env;
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::{Parser, Subcommand};

use crate::app::{
    FailureKind, Manager, ModelState, Snapshot, SwitchFailure, SwitchOptions, SwitchOutcome,
    SystemClock,
};
use crate::router::HttpRouter;

pub const EXIT_OK: u8 = 0;
pub const EXIT_CONFIG: u8 = 2;
pub const EXIT_STATUS_UNKNOWN: u8 = 3;
pub const EXIT_UNKNOWN_TARGET: u8 = 4;
pub const EXIT_SWITCH_UNCONFIRMED: u8 = 5;
pub const EXIT_SWITCH_IN_PROGRESS: u8 = 6;

const DEFAULT_URL: &str = "http://192.168.178.72:8080";

#[derive(Debug, Parser)]
#[command(
    name = "deepthought",
    version,
    about = "Verwaltung des lokalen llama.cpp-Routers DeepThought",
    after_help = "API-Key: --api-key-file hat Vorrang vor der Umgebungsvariable LLAMA_API_KEY.\n\
                  Exitcodes: 0 Erfolg, 2 ungültige Argumente/Konfiguration, 3 Status unbekannt,\n\
                  4 Zielmodell unbekannt, 5 Modellwechsel nicht bestätigt, 6 eigener Wechsel läuft bereits."
)]
pub struct Cli {
    /// Basis-URL des Routers
    #[arg(long, global = true, default_value = DEFAULT_URL, value_name = "URL")]
    pub url: String,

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
    if let Command::Switch { model } = &cli.command
        && model.trim().is_empty()
    {
        eprintln!("Ungültiger Modellname: darf nicht leer sein.");
        return EXIT_CONFIG;
    }

    let api_key = match resolve_api_key(&cli) {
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
    }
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
        Some(snapshot) => summarize(snapshot),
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
    let _ = writeln!(output, "Status: {}", summarize(snapshot));
    output
}

fn summarize(snapshot: &Snapshot) -> String {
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

fn describe_unknown(snapshot: &Snapshot) -> String {
    snapshot
        .unknown_models()
        .iter()
        .map(|model| format!("{} ({})", model.id, model.state.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

fn resolve_api_key(cli: &Cli) -> Result<String, String> {
    let key = match &cli.api_key_file {
        Some(path) => read_api_key_file(path)?,
        None => read_api_key_env()?,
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
            "LLAMA_API_KEY ist leer; Umgebungsvariable setzen oder --api-key-file angeben."
                .to_owned(),
        ),
        Err(env::VarError::NotPresent) => {
            Err("API-Key fehlt: LLAMA_API_KEY setzen oder --api-key-file angeben.".to_owned())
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

enum LockError {
    Busy,
    Io(String),
}

/// Prozessübergreifende, nicht blockierende Sperre nur für eigene Wechsel.
struct SwitchLock {
    file: File,
}

impl SwitchLock {
    fn acquire() -> Result<Self, LockError> {
        let directory = lock_directory()?;
        Self::acquire_in(&directory)
    }

    fn acquire_in(directory: &Path) -> Result<Self, LockError> {
        create_private_dir(directory).map_err(LockError::Io)?;
        let path = directory.join("switch.lock");
        let mut options = OpenOptions::new();
        options.create(true).truncate(false).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(&path).map_err(|error| {
            LockError::Io(format!(
                "Sperrdatei '{}' kann nicht geöffnet werden: {error}",
                path.display()
            ))
        })?;
        match fs2::FileExt::try_lock_exclusive(&file) {
            Ok(()) => Ok(Self { file }),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Err(LockError::Busy),
            Err(error) => Err(LockError::Io(format!(
                "Sperrdatei '{}' kann nicht gesperrt werden: {error}",
                path.display()
            ))),
        }
    }
}

impl Drop for SwitchLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.file);
    }
}

fn lock_directory() -> Result<PathBuf, LockError> {
    if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR")
        && !runtime.is_empty()
    {
        return Ok(PathBuf::from(runtime).join("deepthought"));
    }
    if let Some(home) = env::var_os("HOME")
        && !home.is_empty()
    {
        return Ok(PathBuf::from(home).join(".cache").join("deepthought"));
    }
    Err(LockError::Io(
        "Weder XDG_RUNTIME_DIR noch HOME gesetzt; Sperrdatei kann nicht angelegt werden."
            .to_owned(),
    ))
}

fn create_private_dir(directory: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)
            .map_err(|error| {
                format!(
                    "Sperrverzeichnis '{}' kann nicht angelegt werden: {error}",
                    directory.display()
                )
            })?;
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).map_err(|error| {
            format!(
                "Rechte des Sperrverzeichnisses '{}' können nicht gesetzt werden: {error}",
                directory.display()
            )
        })?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(directory).map_err(|error| {
            format!(
                "Sperrverzeichnis '{}' kann nicht angelegt werden: {error}",
                directory.display()
            )
        })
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
