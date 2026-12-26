//! Kommandozeilenargumente (`clap`).

use super::*;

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
    /// Basis-URL des Routers (überschreibt url aus der Konfigurationsdatei; Standard: http://192.168.178.42:8080)
    #[arg(long, global = true, value_name = "URL")]
    pub url: Option<String>,

    /// Simulierter Router ohne Konfiguration, API-Key und Netzwerk (zum Ausprobieren)
    #[arg(long, global = true)]
    pub simulation: bool,

    /// Konfigurationsdatei (Standard: $XDG_CONFIG_HOME/deepthought/config.toml bzw. ~/.config/deepthought/config.toml)
    #[arg(long, global = true, value_name = "PFAD")]
    pub config: Option<PathBuf>,

    /// Datei mit LLAMA_API_KEY (z. B. /etc/llm/llama.env); wird nur bei ausdrücklicher Angabe gelesen
    #[arg(long, global = true, value_name = "PFAD")]
    pub api_key_file: Option<PathBuf>,

    /// Zielverzeichnis für Modell-Downloads (überschreibt models_dir aus der Konfigurationsdatei)
    #[arg(long, global = true, value_name = "PFAD")]
    pub models_dir: Option<PathBuf>,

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
    /// Kurzer JSON-Bericht zu Modellen, Tempo, Startfehlern und Host, etwa zur Analyse mit Claude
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
