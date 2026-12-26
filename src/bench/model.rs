//! Gemeinsame Typen und die Schnittstelle zum Router.

use std::path::Path;

use serde_json::Value;

use crate::app::{BackendError, ModelState};
use crate::edit::is_sensitive_key;

/// Das geladene Modell mit den Einstellungen, mit denen es gestartet wurde.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningModel {
    pub id: String,
    pub settings: String,
}

/// Startwert des ersten Laufs.
pub const BASE_SEED: u32 = 42;

#[derive(Debug, Clone, Copy)]
pub struct GenerateRequest<'a> {
    pub model: &'a str,
    pub prompt: &'a str,
    pub max_tokens: u32,
    pub seed: u32,
}

/// Messwerte einer Anfrage.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sample {
    pub prompt_tokens: u64,
    pub prompt_per_second: Option<f64>,
    pub predicted_tokens: u64,
    pub predicted_per_second: Option<f64>,
    /// Vom Absenden bis zum ersten Token der Antwort.
    pub first_token_seconds: Option<f64>,
    pub total_seconds: f64,
    /// Von MTP oder einem Entwurfsmodell vorgeschlagene und übernommene Token.
    pub drafted: Option<(u64, u64)>,
    pub build: String,
    /// Texte der Antwort: nur für Vergleich und Anzeige, nie speichern.
    pub answer: String,
    pub thinking: String,
    /// Die Höchstlänge war erreicht, bevor das Modell fertig war.
    pub cut: bool,
}

/// Wird während einer Anfrage regelmäßig mit der Zahl der bisher empfangenen
/// Antwortstücke aufgerufen; `false` bricht ab.
pub type OnProgress<'a> = dyn FnMut(u32) -> bool + 'a;

pub trait BenchBackend {
    /// Das einzige geladene Modell; `None`, wenn keines oder mehrere aktiv sind.
    fn running_model(&self) -> Result<Option<RunningModel>, BackendError>;

    /// Führt eine Anfrage aus; `Ok(None)` nach einem Abbruch.
    fn generate(
        &self,
        request: &GenerateRequest<'_>,
        progress: &mut OnProgress<'_>,
    ) -> Result<Option<Sample>, BackendError>;
}

/// Liest das geladene Modell aus der Antwort von `GET /models`.
pub(crate) fn parse_running_model(body: &str) -> Result<Option<RunningModel>, BackendError> {
    let invalid = || BackendError::Protocol("GET /models lieferte ungültiges JSON".to_owned());
    let root: Value = serde_json::from_str(body).map_err(|_| invalid())?;
    let models = root["data"].as_array().ok_or_else(invalid)?;
    let state = |model: &Value| ModelState::parse(model["status"]["value"].as_str().unwrap_or(""));
    let active: Vec<&Value> = models
        .iter()
        .filter(|model| state(model).is_active())
        .collect();
    let [model] = active[..] else {
        return Ok(None);
    };
    if state(model) == ModelState::Loading {
        return Ok(None);
    }
    let args: Vec<&str> = model["status"]["args"]
        .as_array()
        .map(|args| args.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    Ok(Some(RunningModel {
        id: model["id"].as_str().ok_or_else(invalid)?.to_owned(),
        settings: settings_text(&args),
    }))
}

/// Startargumente ohne das, was der Router vorgibt oder das Modell nur benennt.
/// Sortiert, damit dieselben Einstellungen immer denselben Text ergeben.
pub(crate) fn settings_text(args: &[&str]) -> String {
    const IGNORED: [&str; 7] = [
        "host",
        "port",
        "alias",
        "log-colors",
        "model",
        "metrics",
        "slots",
    ];
    let mut settings = Vec::new();
    for (name, value) in start_options(args) {
        if IGNORED.contains(&name) || is_sensitive_key(name) || name.contains("api-key") {
            continue;
        }
        settings.push(match value {
            // Von Dateien genügt der Name.
            Some(value) if value.starts_with('/') => {
                let file = Path::new(value).file_name().unwrap_or_default();
                format!("{name}={}", file.to_string_lossy())
            }
            Some(value) => format!("{name}={value}"),
            None => name.to_owned(),
        });
    }
    settings.sort();
    settings.join(" ")
}

/// Zerlegt Startargumente in Namen ohne führende Striche und Werte.
pub(crate) fn start_options<'a>(args: &[&'a str]) -> Vec<(&'a str, Option<&'a str>)> {
    let is_option = |arg: &str| {
        arg.strip_prefix('-').is_some_and(|rest| {
            rest.trim_start_matches('-')
                .starts_with(|character: char| character.is_ascii_alphabetic())
        })
    };
    let mut options = Vec::new();
    let mut index = 0;
    while index < args.len() {
        if !is_option(args[index]) {
            index += 1;
            continue;
        }
        let name = args[index].trim_start_matches('-');
        let value = args.get(index + 1).filter(|value| !is_option(value));
        index += 1 + usize::from(value.is_some());
        options.push((name, value.copied()));
    }
    options
}
