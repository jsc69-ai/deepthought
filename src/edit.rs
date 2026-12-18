//! Gemeinsame Helfer zum sicheren Anzeigen und formatwahrenden Bearbeiten
//! lokaler Konfigurationsdateien.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

/// Fehler beim Lesen oder Bearbeiten einer lokalen Konfigurationsdatei.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileEditError {
    /// Ungültige Datei, ungültige Argumente oder Schreibfehler (Exitcode 2).
    Invalid(String),
    /// Angeforderter Eintrag ist nicht vorhanden (Exitcode 7).
    NotFound(String),
}

impl fmt::Display for FileEditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileEditError::Invalid(message) | FileEditError::NotFound(message) => {
                f.write_str(message)
            }
        }
    }
}

/// Erkennt Schlüsselnamen, deren Werte nie ausgegeben werden dürfen.
///
/// Die Prüfung ignoriert Groß-/Kleinschreibung sowie `-`, `_` und `.`, damit
/// Schreibweisen wie `api_key`, `api-key` und `apiKey` gleich behandelt werden.
/// Zähler wie `max_tokens` gelten nicht als sensibel.
pub fn is_sensitive_key(key: &str) -> bool {
    let normalized: String = key
        .chars()
        .filter(|character| character.is_ascii_alphanumeric())
        .map(|character| character.to_ascii_lowercase())
        .collect();
    const SENSITIVE_SUFFIXES: [&str; 7] = [
        "apikey",
        "token",
        "secret",
        "password",
        "passwd",
        "credential",
        "credentials",
    ];
    const SENSITIVE_EXACT: [&str; 6] = [
        "authorization",
        "privatekey",
        "passphrase",
        "sessionkey",
        "authtoken",
        "bearertoken",
    ];
    normalized == "privatekey"
        || normalized == "credential"
        || normalized == "credentials"
        || SENSITIVE_EXACT.contains(&normalized.as_str())
        || SENSITIVE_SUFFIXES
            .iter()
            .any(|suffix| normalized.ends_with(suffix))
}

/// Liest eine Datei als UTF-8-Text; Fehlermeldungen enthalten keine Inhalte.
pub fn read_text(path: &Path, label: &str) -> Result<String, FileEditError> {
    fs::read_to_string(path).map_err(|error| {
        FileEditError::Invalid(format!(
            "{label} '{}' kann nicht gelesen werden: {error}",
            path.display()
        ))
    })
}

/// Schreibt geänderten Inhalt atomar zurück und bewahrt die Dateirechte.
///
/// Symbolische Links werden aufgelöst und die Zieldatei ersetzt. Gibt `false`
/// zurück, wenn sich der Inhalt nicht geändert hat; in dem Fall wird nicht
/// geschrieben.
pub fn write_text_preserving_format(
    path: &Path,
    label: &str,
    original: &str,
    updated: &str,
) -> Result<bool, FileEditError> {
    if original == updated {
        return Ok(false);
    }

    let target = fs::canonicalize(path).map_err(|error| {
        FileEditError::Invalid(format!(
            "{label} '{}' kann nicht aufgelöst werden: {error}",
            path.display()
        ))
    })?;
    let metadata = fs::metadata(&target).map_err(|error| {
        FileEditError::Invalid(format!(
            "{label} '{}' kann nicht geprüft werden: {error}",
            path.display()
        ))
    })?;
    if !metadata.is_file() {
        return Err(FileEditError::Invalid(format!(
            "{label} '{}' ist keine reguläre Datei.",
            path.display()
        )));
    }
    let directory = target.parent().ok_or_else(|| {
        FileEditError::Invalid(format!(
            "{label} '{}' hat kein übergeordnetes Verzeichnis.",
            path.display()
        ))
    })?;
    let file_name = target
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "datei".to_owned());

    for attempt in 0..1000u32 {
        let temporary =
            directory.join(format!(".{file_name}.tmp-{}-{attempt}", std::process::id()));
        let mut file = match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&temporary)
        {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(FileEditError::Invalid(format!(
                    "{label} '{}' kann nicht geschrieben werden: {error}",
                    path.display()
                )));
            }
        };

        let write_result = (|| -> io::Result<()> {
            file.set_permissions(metadata.permissions())?;
            file.write_all(updated.as_bytes())?;
            file.sync_all()
        })();
        drop(file);

        if let Err(error) = write_result {
            let _ = fs::remove_file(&temporary);
            return Err(FileEditError::Invalid(format!(
                "{label} '{}' kann nicht geschrieben werden: {error}",
                path.display()
            )));
        }
        if let Err(error) = fs::rename(&temporary, &target) {
            let _ = fs::remove_file(&temporary);
            return Err(FileEditError::Invalid(format!(
                "{label} '{}' kann nicht ersetzt werden: {error}",
                path.display()
            )));
        }
        return Ok(true);
    }

    Err(FileEditError::Invalid(format!(
        "{label} '{}' kann nicht geschrieben werden: keine freie temporäre Datei.",
        path.display()
    )))
}

/// Liest einen Wert vollständig von `stdin` und entfernt einen abschließenden
/// Zeilenumbruch.
pub fn read_stdin_value() -> Result<String, FileEditError> {
    let mut value = String::new();
    io::stdin().read_to_string(&mut value).map_err(|error| {
        FileEditError::Invalid(format!("Wert kann nicht von stdin gelesen werden: {error}"))
    })?;
    while value.ends_with('\n') || value.ends_with('\r') {
        value.pop();
    }
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_sensitive_key_variants_without_flagging_token_counts() {
        for key in [
            "api_key",
            "api-key",
            "apiKey",
            "LLAMA_API_KEY",
            "access_token",
            "githubToken",
            "client_secret",
            "password",
            "authorization",
            "credentials",
        ] {
            assert!(is_sensitive_key(key), "{key} sollte sensibel sein");
        }
        for key in [
            "max_tokens",
            "outputTokens",
            "token_count",
            "model",
            "baseURL",
            "timeout",
        ] {
            assert!(!is_sensitive_key(key), "{key} sollte nicht sensibel sein");
        }
    }
}
