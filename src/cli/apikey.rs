//! Auflösung des API-Keys (Datei, Konfiguration, Umgebung).

use super::*;

pub(super) fn resolve_api_key(cli: &Cli, config: &Config) -> Result<String, String> {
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

pub(super) fn read_api_key_env() -> Result<String, String> {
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

pub(super) fn read_api_key_file(path: &Path) -> Result<String, String> {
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
pub(super) fn parse_dotenv_value(raw: &str) -> Result<String, &'static str> {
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
