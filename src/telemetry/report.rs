//! Kurzer JSON-Bericht für die Analyse, etwa durch Claude: Warum lädt ein
//! Modell nicht, was bremst es? Einheiten stehen in den Feldnamen.

use serde_json::{Map, Value, json};

use super::*;
use crate::bench::{settings_text, start_options};
use crate::hf;

/// Felder in Ausgabereihenfolge.
pub type Report = Vec<(&'static str, Value)>;

/// Sammelt den Bericht. Ohne Router bleiben Host und Protokoll; der Fehler
/// steht dann im Bericht und in der Rückgabe.
pub fn diagnose<R, H>(
    backend: &R,
    host: &mut H,
    log: Result<String, String>,
) -> (Report, Option<BackendError>)
where
    R: RouterBackend + TelemetryBackend + ?Sized,
    H: HostProbe + ?Sized,
{
    let mut collector = TelemetryCollector::new(backend, host);
    let result = backend
        .fetch_inventory()
        .and_then(|models| Ok((models, collector.collect()?)));
    let (models, snapshot, error) = match result {
        Ok((models, snapshot)) => (models, snapshot, None),
        Err(error) => (Vec::new(), collector.collect_host(), Some(error)),
    };

    let mut report: Report = vec![("time_unix", json!(snapshot.observed_at_unix))];
    if let Some(error) = &error {
        report.push(("router_error", json!(error.to_string())));
    } else {
        report.push(("models", models.iter().map(model_json).collect()));
        report.push(("active", active_json(&snapshot.model)));
    }
    report.push(("host", host_json(&snapshot.host)));
    // Ohne Antwort des Routers ist der Bestand unbekannt; dann alle Starts zeigen.
    let known = |id: &str| error.is_some() || models.iter().any(|model| model.entry.id == id);
    match log {
        Ok(log) => report.push(("last_starts", starts_json(&log, known))),
        Err(message) => report.push(("log_error", json!(message))),
    }
    (report, error)
}

/// Gültiges JSON mit einer Zeile je Feld und Listeneintrag.
pub fn render_report(report: &Report) -> String {
    let fields: Vec<String> = report
        .iter()
        .map(|(name, value)| match value {
            Value::Array(items) if !items.is_empty() => {
                let items: Vec<String> = items.iter().map(|item| format!("  {item}")).collect();
                format!("\"{name}\":[\n{}\n]", items.join(",\n"))
            }
            _ => format!("\"{name}\":{value}"),
        })
        .collect();
    format!("{{\n{}\n}}\n", fields.join(",\n"))
}

/// Objekt ohne Felder, zu denen es keine Angabe gibt.
fn compact(value: Value) -> Value {
    match value {
        Value::Object(fields) => fields
            .into_iter()
            .filter(|(_, value)| !value.is_null())
            .collect::<Map<_, _>>()
            .into(),
        other => other,
    }
}

fn rounded(value: Option<f64>) -> Option<f64> {
    value.map(|value| (value * 10.0).round() / 10.0)
}

fn mib(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

fn model_json(model: &InventoryModel) -> Value {
    let entry = &model.entry;
    let args: Vec<&str> = model.args.iter().map(String::as_str).collect();
    let options = start_options(&args);
    let local = hf::LocalModel::from_options(|names| {
        options
            .iter()
            .find(|(name, _)| names.contains(name))
            .and_then(|(_, value)| *value)
    });
    let need = local.as_ref().and_then(hf::local_vram_need);
    let header = local
        .as_ref()
        .filter(|local| local.model.is_absolute())
        .and_then(|local| hf::read_local_header(&local.model));
    let header = header.as_ref();
    let missing: Vec<String> = local
        .iter()
        .flat_map(hf::LocalModel::missing_files)
        .map(|path| path.display().to_string())
        .collect();
    compact(json!({
        "id": entry.id,
        "state": entry.state.as_str(),
        "failed": entry.failed.then_some(true),
        "exit_code": entry.exit_code,
        "settings": settings_text(&args),
        "file_mib": need.map(|need| mib(need.file_bytes)),
        "vram_need_mib": need.map(|need| mib(need.required_bytes)),
        // Der Kontext ließ sich nicht einrechnen.
        "vram_need_is_minimum": need.filter(|need| !need.with_context).map(|_| true),
        "unreadable_files": (!missing.is_empty()).then_some(missing),
        "arch": header.and_then(|header| header.architecture.clone()),
        "layers": header.and_then(|header| header.block_count),
        "moe": header.filter(|header| header.is_moe()).map(|_| true),
        "ctx_train": header.and_then(|header| header.context_length),
    }))
}

fn active_json(model: &ModelTelemetry) -> Value {
    let (id, state, runtime, metrics, slots) = match model {
        ModelTelemetry::Paused | ModelTelemetry::NoModel => return Value::Null,
        ModelTelemetry::MultipleModels(ids) => {
            return json!({ "error": "mehrere Modelle aktiv, Messwerte nicht abgefragt", "ids": ids });
        }
        ModelTelemetry::Model {
            id,
            state,
            runtime_seconds,
            metrics,
            slots,
        } => (id, state, runtime_seconds, metrics, slots),
    };
    let values = metrics.as_ref().ok();
    let slots_json = slots.as_ref().ok().map(|slots| {
        let slots = slots.iter().map(|slot| {
            compact(json!({
                "busy": slot.is_processing,
                "ctx": slot.n_ctx,
                "prompt_tokens": slot.n_prompt_tokens,
                "generated": slot.n_decoded,
            }))
        });
        slots.collect::<Vec<_>>()
    });
    compact(json!({
        "id": id,
        "state": state.as_str(),
        "uptime_s": runtime,
        "prompt_tokens_per_s":
            rounded(values.and_then(|values| values.cumulative_prompt_tokens_per_second())),
        "generated_tokens_per_s":
            rounded(values.and_then(|values| values.cumulative_predicted_tokens_per_second())),
        "prompt_tokens": values.and_then(|values| values.prompt_tokens_total),
        "prompt_tokens_cached": values.and_then(|values| values.prompt_tokens_cached_total),
        "generated_tokens": values.and_then(|values| values.predicted_tokens_total),
        "requests_running": values.and_then(|values| values.requests_processing),
        "requests_waiting": values.and_then(|values| values.requests_deferred),
        "max_ctx_used": values.and_then(|values| values.max_sequence_tokens),
        "metrics_error": metrics.as_ref().err(),
        "slots": slots_json,
        "slots_error": slots.as_ref().err(),
    }))
}

fn host_json(host: &HostTelemetry) -> Value {
    let gpu = host.gpu.as_ref().map(|gpu| {
        compact(json!({
            "name": gpu.name,
            "util_pct": rounded(gpu.utilization_percent),
            "vram_used_mib": gpu.memory_used_bytes.map(mib),
            "vram_total_mib": gpu.memory_total_bytes.map(mib),
            "temp_c": rounded(gpu.temperature_c),
            "power_w": rounded(gpu.power_draw_w),
            "power_limit_w": rounded(gpu.power_limit_w),
            "clock_mhz": rounded(gpu.graphics_clock_mhz),
        }))
    });
    compact(json!({
        "cpu": host.cpu_name,
        "cpu_threads": (!host.cpu_threads.is_empty()).then_some(host.cpu_threads.len()),
        "cpu_util_pct": rounded(host.cpu_percent),
        "load_1m": rounded(host.load.as_ref().map(|load| load.one)),
        "ram_total_mib": host.memory.as_ref().map(|memory| mib(memory.total_bytes)),
        "ram_available_mib": available_ram().map(mib),
        "swap_used_mib": host.swap.as_ref().map(|swap| mib(swap.used_bytes)),
        "gpu": gpu,
        "notes": (!host.notes.is_empty()).then_some(&host.notes),
    }))
}

/// Unauffällige Starts entfallen, ebenso Modelle, die es nicht mehr gibt: Eine
/// Protokolldatei reicht oft Wochen zurück.
pub(super) fn starts_json(log: &str, known: impl Fn(&str) -> bool) -> Value {
    start_attempts(log)
        .into_iter()
        .filter(|start| known(&start.model))
        .filter(|start| !start.lines.is_empty() || start.exit_status.is_some_and(|code| code != 0))
        .map(|start| {
            compact(json!({
                "id": start.model,
                "exit_status": start.exit_status,
                "log": start.lines,
            }))
        })
        .collect()
}
