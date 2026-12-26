//! HTTP-Umsetzung der Router-Schnittstelle für llama.cpp b12977.
//!
//! Geprüfte Endpunkte aus `tools/server/server.cpp` und
//! `tools/server/server-models.cpp` (Commit `1579b0254`):
//! - `GET /models` liefert Bestand und Zustand in `data[]`.
//! - `POST /models/load` und `POST /models/unload` erwarten `{"model":"..."}`
//!   und bestätigen nur die Annahme, nicht den erreichten Zustand.
//! - Alle drei Endpunkte verlangen `Authorization: Bearer <LLAMA_API_KEY>`.

use std::collections::HashSet;
use std::fmt;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use reqwest::blocking::{Client, Response};
use reqwest::redirect::Policy;
use serde::Deserialize;
use serde_json::Value;

use crate::app::{BackendError, ModelEntry, ModelState, RouterBackend, Snapshot};
use crate::bench::{
    BenchBackend, GenerateRequest, OnProgress, RunningModel, Sample, parse_running_model,
    read_stream,
};
use crate::telemetry::{
    InventoryModel, RouterMetrics, SlotTelemetry, TelemetryBackend, parse_prometheus_metrics,
    parse_slots_json,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouterInitError(String);

impl fmt::Display for RouterInitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RouterInitError {}

/// Blockierender HTTP-Client für den llama.cpp-Router.
///
/// Der API-Key wird nur im Authorization-Header verwendet und nicht
/// protokolliert. Debug-Ausgaben sind bewusst nicht abgeleitet.
pub struct HttpRouter {
    client: Client,
    base: reqwest::Url,
    api_key: String,
}

impl HttpRouter {
    pub fn new(
        base_url: &str,
        api_key: String,
        connect_timeout: Duration,
        request_timeout: Duration,
    ) -> Result<Self, RouterInitError> {
        if connect_timeout.is_zero() || request_timeout.is_zero() {
            return Err(RouterInitError(
                "HTTP-Zeitlimits müssen größer als null sein.".to_owned(),
            ));
        }
        if api_key.is_empty()
            || api_key
                .chars()
                .any(|character| character.is_control() || character.is_whitespace())
        {
            return Err(RouterInitError(
                "API-Key ist leer oder enthält unzulässige Zeichen.".to_owned(),
            ));
        }

        let trimmed = base_url.trim().trim_end_matches('/');
        let base = reqwest::Url::parse(trimmed)
            .map_err(|_| RouterInitError("Router-URL ist ungültig.".to_owned()))?;
        if !matches!(base.scheme(), "http" | "https") {
            return Err(RouterInitError(
                "Router-URL muss mit http:// oder https:// beginnen.".to_owned(),
            ));
        }
        if base.host_str().is_none() {
            return Err(RouterInitError(
                "Router-URL enthält keinen Host.".to_owned(),
            ));
        }
        if !base.username().is_empty() || base.password().is_some() {
            return Err(RouterInitError(
                "Router-URL darf keine Zugangsdaten enthalten.".to_owned(),
            ));
        }
        if base.query().is_some() || base.fragment().is_some() {
            return Err(RouterInitError(
                "Router-URL darf keine Query und kein Fragment enthalten.".to_owned(),
            ));
        }

        let client = Client::builder()
            .connect_timeout(connect_timeout)
            .timeout(request_timeout)
            .redirect(Policy::none())
            .no_proxy()
            .user_agent(concat!("deepthought/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(|_| {
                RouterInitError("HTTP-Client konnte nicht initialisiert werden.".to_owned())
            })?;

        Ok(Self {
            client,
            base,
            api_key,
        })
    }

    fn endpoint(&self, path: &str) -> Result<reqwest::Url, BackendError> {
        let mut url = self.base.clone();
        let base_path = self.base.path().trim_end_matches('/');
        url.set_path(&format!("{base_path}{path}"));
        Ok(url)
    }

    fn post_model(&self, path: &str, model_id: &str) -> Result<(), BackendError> {
        let url = self.endpoint(path)?;
        let response = self
            .client
            .post(url)
            .bearer_auth(&self.api_key)
            .json(&serde_json::json!({ "model": model_id }))
            .send()
            .map_err(map_reqwest)?;
        let body = self.read_success_body(response)?;
        let parsed: SuccessResponse = serde_json::from_str(&body).map_err(|error| {
            BackendError::Protocol(format!("POST {path} lieferte ungültiges JSON: {error}"))
        })?;
        if !parsed.success {
            return Err(BackendError::Protocol(format!(
                "POST {path} meldete keinen Erfolg."
            )));
        }
        Ok(())
    }

    fn get_text_for_model(
        &self,
        path: &str,
        model_id: &str,
    ) -> Result<(String, Option<u64>), BackendError> {
        let mut url = self.endpoint(path)?;
        // Ohne `autoload=false` lädt der Router ein inzwischen entladenes Modell
        // allein durch diese lesende Abfrage wieder.
        url.query_pairs_mut()
            .append_pair("model", model_id)
            .append_pair("autoload", "false");
        let response = self
            .client
            .get(url)
            .bearer_auth(&self.api_key)
            .send()
            .map_err(map_reqwest)?;
        // Der Header heißt `Process-Start-Time-Unix`, enthält in b12977 aber
        // `ggml_time_us()`: monotone Mikrosekunden seit dem Booten.
        let process_start_monotonic_us = response
            .headers()
            .get("process-start-time-unix")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.trim().parse::<u64>().ok());
        let body = self.read_success_body(response)?;
        Ok((body, process_start_monotonic_us))
    }

    /// Liest den Bestand. Mit `reload` liest der Router vorher seine `models.ini`
    /// neu ein und kann dabei geänderte aktive Modelle entladen.
    fn get_models(&self, reload: bool) -> Result<Vec<InventoryModel>, BackendError> {
        let mut url = self.endpoint("/models")?;
        if reload {
            url.set_query(Some("reload=1"));
        }
        let response = self
            .client
            .get(url)
            .bearer_auth(&self.api_key)
            .send()
            .map_err(map_reqwest)?;
        let body = self.read_success_body(response)?;
        let parsed: ModelsResponse = serde_json::from_str(&body).map_err(|error| {
            BackendError::Protocol(format!("GET /models lieferte ungültiges JSON: {error}"))
        })?;

        let mut seen = HashSet::new();
        let mut models = Vec::with_capacity(parsed.data.len());
        for raw in parsed.data {
            if raw.id.trim().is_empty() {
                return Err(BackendError::Protocol(
                    "GET /models enthält eine leere Modell-ID.".to_owned(),
                ));
            }
            if !seen.insert(raw.id.clone()) {
                return Err(BackendError::Protocol(format!(
                    "GET /models enthält die Modell-ID '{}' mehrfach.",
                    raw.id
                )));
            }
            models.push(InventoryModel {
                entry: ModelEntry {
                    id: raw.id,
                    aliases: raw.aliases,
                    state: ModelState::parse(&raw.status.value),
                    failed: raw.status.failed,
                    exit_code: raw.status.exit_code,
                },
                args: raw.status.args,
            });
        }
        Ok(models)
    }

    fn get_snapshot(&self, reload: bool) -> Result<Snapshot, BackendError> {
        let models = self.get_models(reload)?;
        Ok(Snapshot::new(
            models.into_iter().map(|model| model.entry).collect(),
        ))
    }

    fn read_success_body(&self, response: Response) -> Result<String, BackendError> {
        read_redacted_body(response, &self.api_key)
    }
}

/// Liest die Antwort und entfernt den API-Key vorsorglich aus Fehlermeldungen.
fn read_redacted_body(response: Response, api_key: &str) -> Result<String, BackendError> {
    match read_success_body(response) {
        Err(BackendError::Http { status, message }) => Err(BackendError::Http {
            status,
            message: message.map(|message| message.replace(api_key, "[redacted]")),
        }),
        other => other,
    }
}

impl RouterBackend for HttpRouter {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
        self.get_snapshot(false)
    }

    fn reload_models(&self) -> Result<Snapshot, BackendError> {
        self.get_snapshot(true)
    }

    fn load_model(&self, model_id: &str) -> Result<(), BackendError> {
        self.post_model("/models/load", model_id)
    }

    fn unload_model(&self, model_id: &str) -> Result<(), BackendError> {
        self.post_model("/models/unload", model_id)
    }
}

impl TelemetryBackend for HttpRouter {
    fn fetch_router_metrics(&self, model_id: &str) -> Result<RouterMetrics, BackendError> {
        let (body, process_start_monotonic_us) = self.get_text_for_model("/metrics", model_id)?;
        parse_prometheus_metrics(&body, process_start_monotonic_us).map_err(BackendError::Protocol)
    }

    fn fetch_slots(&self, model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
        let (body, _) = self.get_text_for_model("/slots", model_id)?;
        parse_slots_json(&body).map_err(BackendError::Protocol)
    }

    fn fetch_inventory(&self) -> Result<Vec<InventoryModel>, BackendError> {
        self.get_models(false)
    }
}

impl BenchBackend for HttpRouter {
    fn running_model(&self) -> Result<Option<RunningModel>, BackendError> {
        let response = self
            .client
            .get(self.endpoint("/models")?)
            .bearer_auth(&self.api_key)
            .send()
            .map_err(map_reqwest)?;
        parse_running_model(&self.read_success_body(response)?)
    }

    fn generate(
        &self,
        request: &GenerateRequest<'_>,
        progress: &mut OnProgress<'_>,
    ) -> Result<Option<Sample>, BackendError> {
        let mut url = self.endpoint("/v1/chat/completions")?;
        // Ein inzwischen entladenes Modell nicht nebenbei wieder laden.
        url.set_query(Some("autoload=false"));
        let body = serde_json::json!({
            "model": request.model,
            "messages": [{ "role": "user", "content": request.prompt }],
            "max_tokens": request.max_tokens,
            // Temperatur usw. bleiben die des Modells.
            "seed": request.seed,
            // Sonst entfiele das Einlesen ab dem zweiten Lauf.
            "cache_prompt": false,
            "stream": true,
            // Meldet sich auch während des Einlesens, damit ein Abbruch ankommt.
            "return_progress": true,
        });
        let api_key = self.api_key.clone();
        let post = self
            .client
            .post(url)
            .bearer_auth(&self.api_key)
            .timeout(BENCH_REQUEST_TIMEOUT)
            .json(&body);
        let open = move || {
            let response = post.send().map_err(map_reqwest)?;
            if response.status().is_success() {
                return Ok(response);
            }
            read_redacted_body(response, &api_key)?;
            Err(BackendError::Protocol("unerwartete Antwort".to_owned()))
        };
        read_stream(open, Instant::now(), progress)
    }
}

/// Eine Antwort darf deutlich länger dauern als die übrigen Anfragen.
const BENCH_REQUEST_TIMEOUT: Duration = Duration::from_secs(3600);

#[derive(Deserialize)]
struct ModelsResponse {
    data: Vec<RawModel>,
}

#[derive(Deserialize)]
struct RawModel {
    id: String,
    #[serde(default)]
    aliases: Vec<String>,
    status: RawStatus,
}

/// `failed` und `exit_code` stehen laut `get_router_models` im `status`-Objekt.
#[derive(Deserialize)]
struct RawStatus {
    value: String,
    #[serde(default)]
    args: Vec<String>,
    #[serde(default)]
    failed: bool,
    #[serde(default)]
    exit_code: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct SuccessResponse {
    #[serde(default)]
    success: bool,
}

fn map_reqwest(error: reqwest::Error) -> BackendError {
    if error.is_timeout() {
        BackendError::Timeout("keine vollständige Antwort innerhalb des Zeitlimits".to_owned())
    } else if error.is_connect() {
        BackendError::Transport("Verbindung zum Router fehlgeschlagen".to_owned())
    } else {
        BackendError::Transport(format!(
            "HTTP-Anfrage fehlgeschlagen: {}",
            error.without_url()
        ))
    }
}

fn read_success_body(response: Response) -> Result<String, BackendError> {
    let status = response.status();
    let body = response.text().map_err(map_reqwest)?;
    if !status.is_success() {
        return Err(BackendError::Http {
            status: status.as_u16(),
            message: error_message(status, &body),
        });
    }
    Ok(body)
}

/// Extrahiert höchstens eine kurze Fehlermeldung; bei Auth-Fehlern bewusst ohne Body.
fn error_message(status: StatusCode, body: &str) -> Option<String> {
    if matches!(status, StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN) {
        return Some("Authentifizierung fehlgeschlagen; API-Key prüfen.".to_owned());
    }

    let value: Value = serde_json::from_str(body).ok()?;
    let message = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| value.get("message").and_then(Value::as_str))?
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(240)
        .collect::<String>();
    let message = message.trim();
    if message.is_empty() {
        None
    } else {
        Some(message.to_owned())
    }
}
