//! Lokale Tool-Konfiguration (API-Key und Pfade zu weiterführenden Dateien).
//!
//! Die Standarddatei liegt unter `$XDG_CONFIG_HOME/deepthought/config.toml`
//! beziehungsweise `~/.config/deepthought/config.toml` und kann mit
//! `--config` überschrieben werden. Enthält die Datei einen `api_key`, muss
//! sie auf Unix für Gruppe und Andere unzugänglich sein (z. B. `chmod 600`).
//! Inhalte und Geheimnisse werden nie in Fehlermeldungen oder Debug-Ausgaben
//! ausgegeben; im Repository liegt nur eine schlüsselfreie Vorlage.

use std::env;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Geladene Tool-Konfiguration. Alle Felder sind optional, damit CLI-Aufrufe
/// auch ohne Datei oder nur mit Teilangaben funktionieren.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct Config {
    /// Tatsächlich gelesene Konfigurationsdatei; `None`, wenn keine vorhanden war.
    pub path: Option<PathBuf>,
    /// Basis-URL des Routers.
    pub url: Option<String>,
    /// API-Key aus der Konfigurationsdatei. Wird nie ausgegeben.
    pub api_key: Option<String>,
    /// Aufgelöster Pfad zum Modellverzeichnis. Enthält `models.ini`.
    pub models_dir: Option<PathBuf>,
    /// Aufgelöster Pfad zur `opencode.jsonc` (relativ zur Konfigurationsdatei).
    pub opencode_jsonc: Option<PathBuf>,
    /// Programm `llama-server`; dessen `--help` liefert die Parameterliste.
    pub llama_server: Option<PathBuf>,
    /// Ordner für `testprompts/` und `benchmarks.csv` (Standard: neben dem Programm).
    pub benchmark_dir: Option<PathBuf>,
    /// Provider-Schlüssel in `opencode.jsonc` für neue Modelle (Standard: `DeepThought`).
    pub opencode_provider: Option<String>,
    /// HuggingFace-Token für gated/private Repositories. Wird nie ausgegeben.
    pub hf_token: Option<String>,
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let api_key = self.api_key.as_ref().map(|_| "<redacted>");
        let hf_token = self.hf_token.as_ref().map(|_| "<redacted>");
        f.debug_struct("Config")
            .field("path", &self.path)
            .field("url", &self.url)
            .field("api_key", &api_key)
            .field("models_dir", &self.models_dir)
            .field("opencode_jsonc", &self.opencode_jsonc)
            .field("llama_server", &self.llama_server)
            .field("benchmark_dir", &self.benchmark_dir)
            .field("opencode_provider", &self.opencode_provider)
            .field("hf_token", &hf_token)
            .finish()
    }
}

impl Config {
    /// Standardpfad der Tool-Konfiguration.
    pub fn default_path() -> Option<PathBuf> {
        if let Some(xdg) = env::var_os("XDG_CONFIG_HOME")
            && !xdg.is_empty()
        {
            return Some(PathBuf::from(xdg).join("deepthought").join("config.toml"));
        }
        if let Some(home) = env::var_os("HOME")
            && !home.is_empty()
        {
            return Some(
                PathBuf::from(home)
                    .join(".config")
                    .join("deepthought")
                    .join("config.toml"),
            );
        }
        None
    }

    /// Ordner für eigene Prompts und Ergebnisse des Benchmarks.
    pub fn benchmark_dir(&self) -> Option<PathBuf> {
        self.benchmark_dir
            .clone()
            .or_else(crate::bench::default_benchmark_dir)
    }

    /// Provider für neue `opencode.jsonc`-Einträge (konfiguriert oder Standard).
    pub fn opencode_provider_name(&self) -> String {
        self.opencode_provider
            .clone()
            .unwrap_or_else(|| crate::hf::DEFAULT_OPENCODE_PROVIDER.to_owned())
    }

    /// Liefert den Pfad zu `models.ini` aus dem `models_dir`.
    /// Gibt `None` zurück, wenn `models_dir` nicht gesetzt ist.
    pub fn models_ini_path(&self) -> Option<PathBuf> {
        self.models_dir.as_ref().map(|dir| dir.join("models.ini"))
    }

    /// Lädt die angegebene Konfigurationsdatei oder, ohne explizite Angabe,
    /// die Standarddatei falls vorhanden.
    ///
    /// Eine fehlende Standarddatei ist kein Fehler; eine explizit angegebene
    /// fehlende oder ungültige Datei dagegen schon.
    pub fn load(explicit_path: Option<&Path>) -> Result<Self, String> {
        let Some(path) = explicit_path
            .map(Path::to_path_buf)
            .or_else(Self::default_path)
        else {
            return Ok(Self::default());
        };

        match fs::read_to_string(&path) {
            Ok(content) => parse_config(&path, &content),
            Err(error) if explicit_path.is_none() && error.kind() == io::ErrorKind::NotFound => {
                Ok(Self::default())
            }
            Err(error) => Err(format!(
                "Konfigurationsdatei '{}' kann nicht gelesen werden: {error}",
                path.display()
            )),
        }
    }
}

fn parse_config(path: &Path, content: &str) -> Result<Config, String> {
    let table: toml::Table = content.parse().map_err(|error: toml::de::Error| {
        let location = error
            .span()
            .map(|span| {
                let (line, column) = line_column(content, span.start);
                format!("Zeile {line}, Spalte {column}")
            })
            .unwrap_or_else(|| "unbekannte Position".to_owned());
        format!(
            "Konfigurationsdatei '{}' ist kein gültiges TOML ({location}).",
            path.display()
        )
    })?;

    let config_dir = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let mut config = Config {
        path: Some(path.to_path_buf()),
        ..Config::default()
    };

    for (key, value) in table {
        match key.as_str() {
            "url" => {
                let value = string_field(value, "url", path)?;
                if !is_router_url(&value) {
                    return Err(format!(
                        "Konfigurationsdatei '{}': url muss eine Adresse mit http:// oder https:// ohne Zugangsdaten sein.",
                        path.display()
                    ));
                }
                config.url = Some(value);
            }
            "api_key" => {
                let value = string_field(value, "api_key", path)?;
                if value.is_empty()
                    || value
                        .chars()
                        .any(|character| character.is_control() || character.is_whitespace())
                {
                    return Err(format!(
                        "Konfigurationsdatei '{}': api_key ist leer oder enthält unzulässige Zeichen.",
                        path.display()
                    ));
                }
                config.api_key = Some(value);
            }
            "models_dir" => {
                let mut dir = path_field(value, "models_dir", path, config_dir)?;
                if dir.to_string_lossy().ends_with('/') {
                    let path_str = dir.to_string_lossy().to_string();
                    dir = PathBuf::from(path_str.trim_end_matches('/'));
                }
                config.models_dir = Some(dir);
            }
            "opencode_jsonc" => {
                config.opencode_jsonc =
                    Some(path_field(value, "opencode_jsonc", path, config_dir)?);
            }
            "llama_server" => {
                config.llama_server = Some(path_field(value, "llama_server", path, config_dir)?);
            }
            "benchmark_dir" => {
                config.benchmark_dir = Some(path_field(value, "benchmark_dir", path, config_dir)?);
            }
            "opencode_provider" => {
                let value = string_field(value, "opencode_provider", path)?;
                if value.trim().is_empty() || value.chars().any(char::is_control) {
                    return Err(format!(
                        "Konfigurationsdatei '{}': opencode_provider ist leer oder enthält unzulässige Zeichen.",
                        path.display()
                    ));
                }
                config.opencode_provider = Some(value);
            }
            "hf_token" => {
                let value = string_field(value, "hf_token", path)?;
                if value.is_empty()
                    || value
                        .chars()
                        .any(|character| character.is_control() || character.is_whitespace())
                {
                    return Err(format!(
                        "Konfigurationsdatei '{}': hf_token ist leer oder enthält unzulässige Zeichen.",
                        path.display()
                    ));
                }
                config.hf_token = Some(value);
            }
            _ => {
                return Err(format!(
                    "Konfigurationsdatei '{}': unbekanntes Feld; erlaubt sind url, api_key, models_dir, opencode_jsonc, llama_server, benchmark_dir, opencode_provider und hf_token.",
                    path.display()
                ));
            }
        }
    }

    if config.api_key.is_some() || config.hf_token.is_some() {
        check_secret_permissions(path)?;
    }
    Ok(config)
}

/// Die Adresse wird angezeigt und darf deshalb keine Zugangsdaten enthalten.
fn is_router_url(value: &str) -> bool {
    reqwest::Url::parse(value).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn string_field(value: toml::Value, field: &str, path: &Path) -> Result<String, String> {
    match value {
        toml::Value::String(value) => Ok(value),
        _ => Err(format!(
            "Konfigurationsdatei '{}': Feld '{field}' muss ein String sein.",
            path.display()
        )),
    }
}

fn path_field(
    value: toml::Value,
    field: &str,
    path: &Path,
    config_dir: &Path,
) -> Result<PathBuf, String> {
    let raw = string_field(value, field, path)?;
    if raw.trim().is_empty() || raw.chars().any(char::is_control) {
        return Err(format!(
            "Konfigurationsdatei '{}': Feld '{field}' ist leer oder enthält unzulässige Zeichen.",
            path.display()
        ));
    }
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    resolve_path(&raw, config_dir, home.as_deref()).map_err(|reason| {
        format!(
            "Konfigurationsdatei '{}': Feld '{field}': {reason}",
            path.display()
        )
    })
}

/// Löst einen `--models-dir`-Pfad relativ zum aktuellen Verzeichnis auf.
pub fn resolve_cli_path(raw: &Path) -> Result<PathBuf, String> {
    let text = raw
        .to_str()
        .ok_or_else(|| "Pfad enthält ungültige Zeichen.".to_owned())?;
    if text.is_empty() || text.trim().is_empty() || text.chars().any(char::is_control) {
        return Err("Pfad ist leer oder enthält unzulässige Zeichen.".to_owned());
    }
    let home = env::var_os("HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from);
    let candidate = if let Some(rest) = text.strip_prefix("~/") {
        let home = home.ok_or_else(|| {
            "HOME ist nicht gesetzt; '~/' kann nicht aufgelöst werden.".to_owned()
        })?;
        home.join(rest)
    } else if text == "~" {
        home.ok_or_else(|| "HOME ist nicht gesetzt; '~' kann nicht aufgelöst werden.".to_owned())?
    } else {
        raw.to_path_buf()
    };
    if candidate.is_absolute() {
        Ok(candidate)
    } else {
        let current = env::current_dir()
            .map_err(|error| format!("Arbeitsverzeichnis kann nicht bestimmt werden: {error}"))?;
        Ok(current.join(candidate))
    }
}

fn resolve_path(raw: &str, config_dir: &Path, home: Option<&Path>) -> Result<PathBuf, String> {
    let candidate = if let Some(rest) = raw.strip_prefix("~/") {
        let home = home.ok_or_else(|| {
            "HOME ist nicht gesetzt; Pfad mit '~/' kann nicht aufgelöst werden.".to_owned()
        })?;
        home.join(rest)
    } else if raw == "~" {
        home.ok_or_else(|| {
            "HOME ist nicht gesetzt; Pfad mit '~' kann nicht aufgelöst werden.".to_owned()
        })?
        .to_path_buf()
    } else {
        PathBuf::from(raw)
    };
    if candidate.is_absolute() {
        Ok(candidate)
    } else {
        Ok(config_dir.join(candidate))
    }
}

#[cfg(unix)]
fn check_secret_permissions(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;

    let metadata = fs::metadata(path).map_err(|error| {
        format!(
            "Konfigurationsdatei '{}' kann nicht geprüft werden: {error}",
            path.display()
        )
    })?;
    if metadata.permissions().mode() & 0o077 != 0 {
        return Err(format!(
            "Konfigurationsdatei '{}' enthält api_key oder hf_token, ist aber für Gruppe oder Andere zugänglich; bitte Rechte auf 0600 setzen (chmod 600).",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_secret_permissions(_path: &Path) -> Result<(), String> {
    Ok(())
}

fn line_column(content: &str, offset: usize) -> (usize, usize) {
    let prefix = &content[..offset.min(content.len())];
    let line = prefix.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let column = prefix
        .rsplit('\n')
        .next()
        .map(|text| text.chars().count() + 1)
        .unwrap_or(1);
    (line, column)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn write_private(path: &Path, content: &str) {
        fs::write(path, content).expect("Konfigurationsdatei schreiben");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600)).expect("Rechte setzen");
        }
    }

    #[test]
    fn loads_all_fields_and_resolves_relative_paths() {
        let directory = TempDir::new().expect("Tempdir");
        let path = directory.path().join("config.toml");
        write_private(
            &path,
            r#"
url = "http://127.0.0.1:9931"
api_key = "synthetic-secret-key"
models_dir = "router"
llama_server = "bin/llama-server"
benchmark_dir = "bench"
opencode_jsonc = "/etc/opencode/opencode.jsonc"
"#,
        );

        let config = Config::load(Some(&path)).expect("Konfiguration");

        assert_eq!(config.path.as_deref(), Some(path.as_path()));
        assert_eq!(config.url.as_deref(), Some("http://127.0.0.1:9931"));
        assert_eq!(config.api_key.as_deref(), Some("synthetic-secret-key"));
        assert_eq!(
            config.models_dir.as_deref(),
            Some(directory.path().join("router").as_path())
        );
        assert_eq!(
            config.llama_server,
            Some(directory.path().join("bin/llama-server"))
        );
        assert_eq!(config.benchmark_dir(), Some(directory.path().join("bench")));
        assert_eq!(
            config.opencode_jsonc.as_deref(),
            Some(Path::new("/etc/opencode/opencode.jsonc"))
        );
    }

    #[test]
    fn loads_models_dir_and_redacts_hf_token_in_debug_output() {
        let directory = TempDir::new().expect("Tempdir");
        let path = directory.path().join("config.toml");
        write_private(
            &path,
            r#"
models_dir = "modelle"
hf_token = "hf_synthetischer-token"
"#,
        );

        let config = Config::load(Some(&path)).expect("Konfiguration");
        assert_eq!(
            config.models_dir.as_deref(),
            Some(directory.path().join("modelle").as_path())
        );
        assert_eq!(config.hf_token.as_deref(), Some("hf_synthetischer-token"));
        let rendered = format!("{config:?}");
        assert!(rendered.contains("<redacted>"));
        assert!(!rendered.contains("hf_synthetischer-token"));
    }

    #[test]
    fn resolve_cli_path_uses_absolute_and_current_directory_paths() {
        assert_eq!(
            resolve_cli_path(Path::new("/opt/modelle")).expect("absoluter Pfad"),
            PathBuf::from("/opt/modelle")
        );
        let expected = env::current_dir()
            .expect("Arbeitsverzeichnis")
            .join("modelle");
        assert_eq!(
            resolve_cli_path(Path::new("modelle")).expect("relativer Pfad"),
            expected
        );
        assert!(resolve_cli_path(Path::new("  ")).is_err());
    }

    #[test]
    fn resolves_tilde_absolute_and_relative_paths() {
        let config_dir = Path::new("/etc/deepthought");
        let home = Path::new("/home/test");
        assert_eq!(
            resolve_path("~/.config/opencode/opencode.jsonc", config_dir, Some(home))
                .expect("Tilde-Pfad"),
            PathBuf::from("/home/test/.config/opencode/opencode.jsonc")
        );
        assert_eq!(
            resolve_path("~", config_dir, Some(home)).expect("Tilde"),
            PathBuf::from("/home/test")
        );
        assert_eq!(
            resolve_path("/opt/models.ini", config_dir, Some(home)).expect("absoluter Pfad"),
            PathBuf::from("/opt/models.ini")
        );
        assert_eq!(
            resolve_path("models/models.ini", config_dir, Some(home)).expect("relativer Pfad"),
            PathBuf::from("/etc/deepthought/models/models.ini")
        );
        assert!(resolve_path("~/models.ini", config_dir, None).is_err());
    }

    #[test]
    fn explicit_missing_file_is_an_error_but_template_without_values_is_valid() {
        let directory = TempDir::new().expect("Tempdir");
        let missing = directory.path().join("fehlt.toml");
        let error = Config::load(Some(&missing)).expect_err("fehlende Datei");
        assert!(error.contains("kann nicht gelesen werden"));
        assert!(error.contains("fehlt.toml"));

        let template = directory.path().join("config.example.toml");
        write_private(&template, include_str!("../config.example.toml"));
        let config = Config::load(Some(&template)).expect("Vorlage muss gültig sein");
        assert!(config.api_key.is_none());
        assert!(config.models_dir.is_none());
        assert!(config.opencode_jsonc.is_none());
        assert!(config.hf_token.is_none());
    }

    #[test]
    fn template_contains_no_active_api_key_or_secret_assignment() {
        let content = include_str!("../config.example.toml");
        let table: toml::Table = content.parse().expect("Vorlage ist gültiges TOML");
        for key in ["api_key", "hf_token"] {
            assert!(
                !table.contains_key(key),
                "Vorlage darf keinen aktiven {key} enthalten"
            );
            for line in content.lines() {
                let trimmed = line.trim_start();
                assert!(
                    !trimmed.starts_with(key),
                    "{key} muss in der Vorlage auskommentiert bleiben"
                );
            }
        }
    }

    #[test]
    fn invalid_toml_error_does_not_echo_secret_content() {
        let directory = TempDir::new().expect("Tempdir");
        let path = directory.path().join("config.toml");
        write_private(&path, "api_key = \"synthetic-secret-key\n");
        let error = Config::load(Some(&path)).expect_err("ungültiges TOML");
        assert!(error.contains("kein gültiges TOML"));
        assert!(error.contains("Zeile"));
        assert!(!error.contains("synthetic-secret-key"));
    }

    #[test]
    fn rejects_unknown_fields_wrong_types_empty_values_and_invalid_key_chars() {
        let directory = TempDir::new().expect("Tempdir");

        let cases = [
            ("unbekannt = \"x\"\n", "unbekanntes Feld"),
            ("models_dir = 42\n", "muss ein String sein"),
            ("opencode_jsonc = \"  \"\n", "ist leer"),
            ("api_key = \"\"\n", "api_key ist leer"),
            ("api_key = \"mit leerzeichen\"\n", "unzulässige Zeichen"),
            ("hf_token = \"\"\n", "hf_token ist leer"),
            ("hf_token = \"mit leerzeichen\"\n", "unzulässige Zeichen"),
            ("models_dir = \"  \"\n", "ist leer"),
        ];
        for (index, (content, expected)) in cases.iter().enumerate() {
            let path = directory.path().join(format!("case-{index}.toml"));
            write_private(&path, content);
            let error = Config::load(Some(&path)).expect_err("ungültige Konfiguration");
            assert!(error.contains(expected), "Fehler war: {error}");
            assert!(!error.contains("mit leerzeichen"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn api_key_requires_private_file_permissions_but_plain_paths_do_not() {
        use std::os::unix::fs::PermissionsExt;

        let directory = TempDir::new().expect("Tempdir");
        let path = directory.path().join("config.toml");
        fs::write(&path, "api_key = \"synthetic-secret-key\"\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();

        let error = Config::load(Some(&path)).expect_err("zu offene Rechte");
        assert!(error.contains("chmod 600"));
        assert!(!error.contains("synthetic-secret-key"));

        fs::write(&path, "hf_token = \"hf_synthetischer-token\"\n").unwrap();
        let error = Config::load(Some(&path)).expect_err("zu offene Rechte für hf_token");
        assert!(error.contains("chmod 600"));
        assert!(!error.contains("hf_synthetischer-token"));

        fs::write(
            &path,
            "models_dir = \"/tmp/modelle\"\nopencode_jsonc = \"/tmp/opencode.jsonc\"\n",
        )
        .unwrap();
        let config = Config::load(Some(&path)).expect("Pfade ohne Key sind unkritisch");
        assert_eq!(
            config.models_dir.as_deref(),
            Some(Path::new("/tmp/modelle"))
        );
        assert_eq!(
            config.opencode_jsonc.as_deref(),
            Some(Path::new("/tmp/opencode.jsonc"))
        );
    }

    #[test]
    fn debug_output_redacts_api_key_and_hf_token() {
        let config = Config {
            api_key: Some("synthetic-secret-key".to_owned()),
            hf_token: Some("hf_synthetischer-token".to_owned()),
            ..Config::default()
        };
        let rendered = format!("{config:?}");
        assert!(rendered.contains("<redacted>"));
        assert!(!rendered.contains("synthetic-secret-key"));
        assert!(!rendered.contains("hf_synthetischer-token"));
    }
}
