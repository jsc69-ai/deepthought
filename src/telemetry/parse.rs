//! Parser für Prometheus-Text und `/slots`-JSON.

use super::*;

/// Parst den Prometheus-Text aus `GET /metrics`.
///
/// Unbekannte, kommentierte und gelabelte Zeitreihen werden ignoriert; die für
/// die Anzeige relevanten Metriken sind ungelabelt. Der optionale Startwert
/// stammt aus dem Header `Process-Start-Time-Unix` und ist ein monotoner
/// Mikrosekunden-Zeitstempel (`ggml_time_us()`), keine Unix-Sekunden.
pub fn parse_prometheus_metrics(
    body: &str,
    process_start_monotonic_us: Option<u64>,
) -> Result<RouterMetrics, String> {
    let mut values: HashMap<&str, f64> = HashMap::new();
    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(raw_name) = parts.next() else {
            continue;
        };
        let Some(raw_value) = parts.next() else {
            continue;
        };
        if raw_name.contains('{') {
            continue;
        }
        let Some(name) = raw_name.strip_prefix("llamacpp:") else {
            continue;
        };
        let Ok(value) = raw_value.parse::<f64>() else {
            continue;
        };
        if value.is_finite() {
            values.insert(name, value);
        }
    }

    if values.is_empty() {
        return Err("Antwort enthält keine bekannten Router-Metriken".to_owned());
    }

    let counter = |name: &str| values.get(name).map(|value| value.max(0.0).round() as u64);
    let gauge = |name: &str| values.get(name).copied();

    Ok(RouterMetrics {
        prompt_tokens_per_second: gauge("prompt_tokens_seconds"),
        predicted_tokens_per_second: gauge("predicted_tokens_seconds"),
        requests_processing: counter("requests_processing"),
        requests_deferred: counter("requests_deferred"),
        busy_slots_per_decode: gauge("n_busy_slots_per_decode"),
        prompt_tokens_total: counter("prompt_tokens_total"),
        prompt_tokens_cached_total: counter("prompt_tokens_cached_total"),
        predicted_tokens_total: counter("tokens_predicted_total"),
        prompt_seconds_total: gauge("prompt_seconds_total").map(|value| value.max(0.0)),
        predicted_seconds_total: gauge("tokens_predicted_seconds_total")
            .map(|value| value.max(0.0)),
        decode_total: counter("n_decode_total"),
        max_sequence_tokens: counter("n_tokens_max"),
        process_start_monotonic_us,
    })
}

#[derive(Debug, Deserialize)]
pub(super) struct RawSlot {
    pub(super) id: u64,
    #[serde(default)]
    pub(super) n_ctx: Option<u64>,
    #[serde(default)]
    pub(super) is_processing: bool,
    #[serde(default)]
    pub(super) n_prompt_tokens: Option<u64>,
    #[serde(default)]
    pub(super) n_prompt_tokens_processed: Option<u64>,
    #[serde(default)]
    pub(super) n_prompt_tokens_cache: Option<u64>,
    #[serde(default)]
    pub(super) next_token: Vec<RawNextToken>,
}

#[derive(Debug, Deserialize)]
pub(super) struct RawNextToken {
    #[serde(default)]
    pub(super) n_decoded: Option<u64>,
}

/// Parst `GET /slots` und übernimmt nur die numerischen Metrikfelder.
pub fn parse_slots_json(body: &str) -> Result<Vec<SlotTelemetry>, String> {
    let raw: Vec<RawSlot> = serde_json::from_str(body)
        .map_err(|error| format!("GET /slots lieferte ungültiges JSON: {error}"))?;
    Ok(raw
        .into_iter()
        .map(|slot| SlotTelemetry {
            id: slot.id,
            n_ctx: slot.n_ctx,
            is_processing: slot.is_processing,
            n_prompt_tokens: slot.n_prompt_tokens,
            n_prompt_tokens_processed: slot.n_prompt_tokens_processed,
            n_prompt_tokens_cache: slot.n_prompt_tokens_cache,
            n_decoded: slot.next_token.first().and_then(|token| token.n_decoded),
        })
        .collect())
}
