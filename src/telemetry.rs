//! Telemetrie für den lokalen llama.cpp-Router und den ausführenden Host.
//!
//! Die Telemetrie ist ausschließlich lesend: Sie fragt `/models`, `/metrics`
//! und `/slots` ab und liest lokale Systemwerte über `/proc` sowie
//! `nvidia-smi`. Es werden keine Modellzustände geändert und keine Prompt-
//! oder Generierungstexte ausgewertet. Verlaufsdaten werden nicht gespeichert.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::app::{BackendError, ModelState, RouterBackend};

const CPU_SAMPLE_WINDOW: Duration = Duration::from_millis(200);
const GPU_COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

/// Kennzahlen aus dem Prometheus-Text von `GET /metrics`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RouterMetrics {
    /// Durchsatz-Gauge des Routers (letzter/aktueller Request, im Leerlauf 0).
    pub prompt_tokens_per_second: Option<f64>,
    pub predicted_tokens_per_second: Option<f64>,
    pub requests_processing: Option<u64>,
    pub requests_deferred: Option<u64>,
    pub busy_slots_per_decode: Option<f64>,
    pub prompt_tokens_total: Option<u64>,
    pub prompt_tokens_cached_total: Option<u64>,
    pub predicted_tokens_total: Option<u64>,
    /// Kumulierte Zeit für Prompt-Verarbeitung bzw. Generierung in Sekunden.
    pub prompt_seconds_total: Option<f64>,
    pub predicted_seconds_total: Option<f64>,
    pub decode_total: Option<u64>,
    pub max_sequence_tokens: Option<u64>,
    /// Monotoner Zeitstempel in Mikrosekunden seit dem Booten aus dem Header
    /// `Process-Start-Time-Unix`. Der Header-Name ist irreführend: llama.cpp
    /// b12977 setzt ihn aus `ggml_time_us()` (`CLOCK_MONOTONIC`), nicht aus
    /// Unix-Sekunden. `0` bedeutet „unbekannt“.
    pub process_start_monotonic_us: Option<u64>,
}

impl RouterMetrics {
    /// Kumulierter Prompt-Durchsatz über die tatsächliche Verarbeitungszeit.
    pub fn cumulative_prompt_tokens_per_second(&self) -> Option<f64> {
        cumulative_tokens_per_second(
            self.prompt_tokens_total,
            self.prompt_seconds_total,
            self.prompt_tokens_per_second,
        )
    }

    /// Kumulierter Generierungsdurchsatz über die tatsächliche Verarbeitungszeit.
    pub fn cumulative_predicted_tokens_per_second(&self) -> Option<f64> {
        cumulative_tokens_per_second(
            self.predicted_tokens_total,
            self.predicted_seconds_total,
            self.predicted_tokens_per_second,
        )
    }
}

fn cumulative_tokens_per_second(
    tokens: Option<u64>,
    seconds: Option<f64>,
    fallback: Option<f64>,
) -> Option<f64> {
    match seconds {
        Some(seconds) if seconds.is_finite() && seconds > 0.0 => tokens
            .map(|tokens| tokens as f64 / seconds)
            .filter(|value| value.is_finite()),
        Some(_) => None,
        None => fallback.filter(|value| value.is_finite()),
    }
}

/// Numerische Werte eines Slots aus `GET /slots`.
///
/// Prompt- und Generierungstexte werden bewusst nicht deserialisiert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotTelemetry {
    pub id: u64,
    pub n_ctx: Option<u64>,
    pub is_processing: bool,
    pub n_prompt_tokens: Option<u64>,
    pub n_prompt_tokens_processed: Option<u64>,
    pub n_prompt_tokens_cache: Option<u64>,
    pub n_decoded: Option<u64>,
}

/// Lokale Speicherwerte in Bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryTelemetry {
    pub used_bytes: u64,
    pub total_bytes: u64,
}

impl MemoryTelemetry {
    pub fn percent(&self) -> Option<f64> {
        if self.total_bytes == 0 {
            return Some(0.0);
        }
        Some(100.0 * self.used_bytes as f64 / self.total_bytes as f64)
    }
}

/// Load Average des lokalen Hosts.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadTelemetry {
    pub one: f64,
    pub five: f64,
    pub fifteen: f64,
}

/// GPU-Werte aus `nvidia-smi`.
#[derive(Debug, Clone, PartialEq)]
pub struct GpuTelemetry {
    pub name: String,
    pub utilization_percent: Option<f64>,
    pub memory_used_bytes: Option<u64>,
    pub memory_total_bytes: Option<u64>,
    pub temperature_c: Option<f64>,
    pub power_draw_w: Option<f64>,
    pub power_limit_w: Option<f64>,
    pub graphics_clock_mhz: Option<f64>,
}

/// Lokale Host-Werte einer Momentaufnahme.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HostTelemetry {
    /// Prozessorname aus `/proc/cpuinfo` (z. B. `model name`).
    pub cpu_name: Option<String>,
    pub cpu_percent: Option<f64>,
    /// Auslastung je logischem CPU-Thread aus `/proc/stat` (`cpu0`, `cpu1`, ...).
    pub cpu_threads: Vec<Option<f64>>,
    pub memory: Option<MemoryTelemetry>,
    pub swap: Option<MemoryTelemetry>,
    pub load: Option<LoadTelemetry>,
    pub gpu: Option<GpuTelemetry>,
    /// Uptime des Hosts in Sekunden aus `/proc/uptime`. Dieselbe monotone
    /// Zeitbasis wie der Router-Header `Process-Start-Time-Unix`
    /// (`ggml_time_us()`/`CLOCK_MONOTONIC`), sofern beide auf demselben Host
    /// laufen; wird zur Umrechnung der Modell-Laufzeit benötigt.
    pub uptime_seconds: Option<f64>,
    /// Kurze Hinweise zu nicht verfügbaren Quellen, ohne Rohausgaben.
    pub notes: Vec<String>,
}

/// Quittung für lokale Systemwerte; für Tests injizierbar.
pub trait HostProbe: Send {
    fn sample(&mut self) -> HostTelemetry;
}

/// Echte lokale Abfrage über `/proc` und `nvidia-smi`.
#[derive(Debug, Default)]
pub struct SystemHostProbe;

impl HostProbe for SystemHostProbe {
    fn sample(&mut self) -> HostTelemetry {
        let mut host = HostTelemetry {
            cpu_name: read_cpu_name(),
            ..HostTelemetry::default()
        };

        match sample_cpu() {
            Ok((cpu_percent, cpu_threads)) => {
                host.cpu_percent = Some(cpu_percent);
                host.cpu_threads = cpu_threads;
            }
            Err(message) => host.notes.push(message),
        }

        match read_meminfo() {
            Ok((memory, swap)) => {
                host.memory = Some(memory);
                host.swap = swap;
            }
            Err(message) => host.notes.push(message),
        }

        match read_loadavg() {
            Ok(load) => host.load = Some(load),
            Err(message) => host.notes.push(message),
        }

        host.uptime_seconds = read_uptime_seconds();

        match sample_gpu() {
            Ok(gpu) => host.gpu = Some(gpu),
            Err(message) => host.notes.push(message),
        }

        host
    }
}

/// Router-Telemetrie-Endpunkte für ein laufendes Modell.
pub trait TelemetryBackend {
    fn fetch_router_metrics(&self, model_id: &str) -> Result<RouterMetrics, BackendError>;
    fn fetch_slots(&self, model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError>;
}

/// Ergebnis der Modellauswahl in einer Telemetrie-Momentaufnahme.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelTelemetry {
    NoModel,
    MultipleModels(Vec<String>),
    Model {
        id: String,
        state: ModelState,
        runtime_seconds: Option<u64>,
        metrics: Result<Box<RouterMetrics>, String>,
        slots: Result<Vec<SlotTelemetry>, String>,
    },
}

/// Vollständige Momentaufnahme aus Router und Host.
#[derive(Debug, Clone, PartialEq)]
pub struct TelemetrySnapshot {
    pub observed_at_unix: u64,
    pub model: ModelTelemetry,
    pub host: HostTelemetry,
}

/// Sammelt eine Momentaufnahme. `collect_at` erlaubt deterministische Tests.
pub struct TelemetryCollector<'a, R: ?Sized, H: ?Sized> {
    backend: &'a R,
    host: &'a mut H,
}

impl<'a, R, H> TelemetryCollector<'a, R, H>
where
    R: RouterBackend + TelemetryBackend + ?Sized,
    H: HostProbe + ?Sized,
{
    pub fn new(backend: &'a R, host: &'a mut H) -> Self {
        Self { backend, host }
    }

    pub fn collect(&mut self) -> Result<TelemetrySnapshot, BackendError> {
        self.collect_at(current_unix())
    }

    pub fn collect_at(&mut self, observed_at_unix: u64) -> Result<TelemetrySnapshot, BackendError> {
        let snapshot = self.backend.fetch_snapshot()?;
        let active = snapshot.active_models();
        let host = self.host.sample();

        let model = match active.as_slice() {
            [] => ModelTelemetry::NoModel,
            [only] => {
                let metrics = self
                    .backend
                    .fetch_router_metrics(&only.id)
                    .map(Box::new)
                    .map_err(|error| error.to_string());
                let slots = self
                    .backend
                    .fetch_slots(&only.id)
                    .map_err(|error| error.to_string());
                let runtime_seconds = metrics.as_ref().ok().and_then(|metrics| {
                    runtime_seconds_from_monotonic(
                        metrics.process_start_monotonic_us,
                        host.uptime_seconds,
                    )
                });
                ModelTelemetry::Model {
                    id: only.id.clone(),
                    state: only.state.clone(),
                    runtime_seconds,
                    metrics,
                    slots,
                }
            }
            many => {
                ModelTelemetry::MultipleModels(many.iter().map(|model| model.id.clone()).collect())
            }
        };

        Ok(TelemetrySnapshot {
            observed_at_unix,
            model,
            host,
        })
    }
}

/// Rechnet den monotonen Startzeitstempel des Routers (Mikrosekunden seit dem
/// Booten) über die lokale Host-Uptime in Laufzeit-Sekunden um.
///
/// Der Header `Process-Start-Time-Unix` enthält in llama.cpp b12977
/// `ggml_time_us()` (`CLOCK_MONOTONIC`) statt Unix-Sekunden; da Router und
/// DeepThought auf demselben Host laufen, liefert `/proc/uptime` dieselbe
/// monotone Zeitbasis. Wert `0`, fehlende oder unplausible Uptime sowie
/// Ergebnisse außerhalb von `0 ..= Uptime` (etwa ein Unix-Mikrosekunden-
/// Zeitstempel) gelten als „unbekannt“.
fn runtime_seconds_from_monotonic(
    start_monotonic_us: Option<u64>,
    uptime_seconds: Option<f64>,
) -> Option<u64> {
    let start_us = start_monotonic_us?;
    if start_us == 0 {
        return None;
    }
    let uptime = uptime_seconds?;
    if !uptime.is_finite() || uptime < 0.0 {
        return None;
    }
    let runtime = uptime - start_us as f64 / 1_000_000.0;
    if !runtime.is_finite() || runtime < 0.0 || runtime > uptime {
        return None;
    }
    Some(runtime as u64)
}

fn current_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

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
struct RawSlot {
    id: u64,
    #[serde(default)]
    n_ctx: Option<u64>,
    #[serde(default)]
    is_processing: bool,
    #[serde(default)]
    n_prompt_tokens: Option<u64>,
    #[serde(default)]
    n_prompt_tokens_processed: Option<u64>,
    #[serde(default)]
    n_prompt_tokens_cache: Option<u64>,
    #[serde(default)]
    next_token: Vec<RawNextToken>,
}

#[derive(Debug, Deserialize)]
struct RawNextToken {
    #[serde(default)]
    n_decoded: Option<u64>,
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

/// Formatiert eine Momentaufnahme als deutsche Textausgabe mit Balkenanzeigen.
pub fn format_telemetry(snapshot: &TelemetrySnapshot) -> String {
    format_telemetry_impl(snapshot, false)
}

/// Wie [`format_telemetry`], aber mit ANSI-Farben für ein interaktives Terminal.
pub fn format_telemetry_colored(snapshot: &TelemetrySnapshot) -> String {
    format_telemetry_impl(snapshot, true)
}

fn format_telemetry_impl(snapshot: &TelemetrySnapshot, color: bool) -> String {
    let mut out = String::new();
    push_heading(&mut out, "Modell", color);

    match &snapshot.model {
        ModelTelemetry::NoModel => {
            out.push_str("  Kein Modell geladen.\n");
        }
        ModelTelemetry::MultipleModels(ids) => {
            let _ = writeln!(
                out,
                "  Mehrere Modelle aktiv: {}; Router-Metriken werden nicht abgefragt.",
                ids.join(", ")
            );
        }
        ModelTelemetry::Model {
            id,
            state,
            runtime_seconds,
            metrics,
            slots,
        } => {
            let runtime = runtime_seconds
                .map(format_duration)
                .unwrap_or_else(|| "unbekannt".to_owned());
            let _ = writeln!(out, "  {id} [{}] · Laufzeit: {runtime}", state.as_str());

            match metrics {
                Ok(metrics) => {
                    let _ = writeln!(
                        out,
                        "  Anfragen: {} aktiv, {} wartend · Busy Slots/Decode: {}",
                        format_opt_u64(metrics.requests_processing),
                        format_opt_u64(metrics.requests_deferred),
                        format_opt_f64(metrics.busy_slots_per_decode, 2, "")
                    );
                    let _ = writeln!(
                        out,
                        "  Durchsatz kumuliert: Prompt {} · Generierung {}",
                        format_opt_f64(metrics.cumulative_prompt_tokens_per_second(), 1, "tok/s"),
                        format_opt_f64(
                            metrics.cumulative_predicted_tokens_per_second(),
                            1,
                            "tok/s"
                        )
                    );
                    let _ = writeln!(
                        out,
                        "  Tokens: Prompt {} (Cache {}) · Generiert {} · Max. Sequenz {}",
                        format_opt_u64(metrics.prompt_tokens_total),
                        format_opt_u64(metrics.prompt_tokens_cached_total),
                        format_opt_u64(metrics.predicted_tokens_total),
                        format_opt_u64(metrics.max_sequence_tokens)
                    );
                }
                Err(error) => {
                    let _ = writeln!(out, "  Router-Metriken: nicht verfügbar: {error}");
                }
            }

            match slots {
                Ok(slots) => {
                    let active = slots.iter().filter(|slot| slot.is_processing).count();
                    let _ = writeln!(out, "  Slots: {active}/{} aktiv", slots.len());
                    for slot in slots {
                        let status = if slot.is_processing { "aktiv" } else { "frei" };
                        let context = format_context_ratio(slot.n_prompt_tokens, slot.n_ctx);
                        let _ = writeln!(
                            out,
                            "    Slot {}: {status} · Kontext {} · Generiert {}",
                            slot.id,
                            context,
                            format_opt_u64(slot.n_decoded)
                        );
                    }
                }
                Err(error) => {
                    let _ = writeln!(out, "  Slots: nicht verfügbar: {error}");
                }
            }
        }
    }

    push_heading(&mut out, "Host", color);
    let host = &snapshot.host;

    let cpu_percent = host.cpu_percent.map(clamp_percent);
    let _ = writeln!(
        out,
        "  CPU   {} {} · Load: {}",
        format_meter(cpu_percent, color),
        format_opt_f64(host.cpu_percent, 1, "%"),
        format_load(host.load.as_ref())
    );
    format_cpu_threads(&mut out, &host.cpu_threads, color);

    let ram_percent = host.memory.as_ref().and_then(MemoryTelemetry::percent);
    let _ = writeln!(
        out,
        "  RAM   {} {}",
        format_meter(ram_percent.map(clamp_percent), color),
        format_memory(host.memory.as_ref())
    );

    let swap_percent = host.swap.as_ref().and_then(MemoryTelemetry::percent);
    let _ = writeln!(
        out,
        "  Swap  {} {}",
        format_meter(swap_percent.map(clamp_percent), color),
        format_memory(host.swap.as_ref())
    );

    match &host.gpu {
        Some(gpu) => {
            let _ = writeln!(out, "  GPU   {}", gpu.name);
            let utilization = gpu.utilization_percent.map(clamp_percent);
            let _ = writeln!(
                out,
                "        Auslastung {} {}",
                format_meter(utilization, color),
                format_opt_f64(gpu.utilization_percent, 1, "%")
            );
            let vram_percent = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
                (Some(used), Some(total)) if total > 0 => {
                    Some(clamp_percent(100.0 * used as f64 / total as f64))
                }
                (Some(_), Some(_)) => Some(0.0),
                _ => None,
            };
            let vram = match (gpu.memory_used_bytes, gpu.memory_total_bytes) {
                (Some(used), Some(total)) => format_memory(Some(&MemoryTelemetry {
                    used_bytes: used,
                    total_bytes: total,
                })),
                _ => "–".to_owned(),
            };
            let _ = writeln!(
                out,
                "        VRAM       {} {}",
                format_meter(vram_percent, color),
                vram
            );
            let _ = writeln!(
                out,
                "        Temperatur {} · Leistung {} · Takt {}",
                format_opt_f64(gpu.temperature_c, 1, "°C"),
                format_power(gpu.power_draw_w, gpu.power_limit_w),
                format_opt_f64(gpu.graphics_clock_mhz, 0, "MHz")
            );
        }
        None => out.push_str("  GPU   nicht verfügbar\n"),
    }
    for note in &host.notes {
        let _ = writeln!(out, "  Hinweis: {note}");
    }

    out
}

fn push_heading(out: &mut String, title: &str, color: bool) {
    if color {
        let _ = writeln!(out, "\x1b[1;36m{title}\x1b[0m");
    } else {
        out.push_str(title);
        out.push('\n');
    }
}

fn clamp_percent(value: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 100.0)
    } else {
        0.0
    }
}

fn format_meter(percent: Option<f64>, color: bool) -> String {
    const WIDTH: usize = 20;
    let filled = percent
        .map(|value| (clamp_percent(value) / 100.0 * WIDTH as f64).round() as usize)
        .unwrap_or(0)
        .min(WIDTH);
    let plain = format!("[{}{}]", "█".repeat(filled), "░".repeat(WIDTH - filled));
    if !color {
        return plain;
    }
    let code = meter_ansi_code(percent);
    format!("\x1b[{code}m{plain}\x1b[0m")
}

fn meter_ansi_code(percent: Option<f64>) -> &'static str {
    match percent {
        None => "90",
        Some(value) if value >= 85.0 => "1;31",
        Some(value) if value >= 60.0 => "1;33",
        Some(_) => "1;32",
    }
}

fn format_cpu_threads(out: &mut String, threads: &[Option<f64>], color: bool) {
    if threads.is_empty() {
        return;
    }
    const COLUMNS: usize = 3;
    const BAR_WIDTH: usize = 10;
    for (row, chunk) in threads.chunks(COLUMNS).enumerate() {
        out.push_str("        ");
        for (offset, percent) in chunk.iter().enumerate() {
            if offset > 0 {
                out.push_str("  ");
            }
            let index = row * COLUMNS + offset;
            let filled = percent
                .map(|value| (clamp_percent(value) / 100.0 * BAR_WIDTH as f64).round() as usize)
                .unwrap_or(0)
                .min(BAR_WIDTH);
            let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(BAR_WIDTH - filled));
            let bar = if color {
                let code = meter_ansi_code(*percent);
                format!("\x1b[{code}m{bar}\x1b[0m")
            } else {
                bar
            };
            let percent_text = match percent {
                Some(value) => format!("{:.1}%", clamp_percent(*value)),
                None => "–".to_owned(),
            };
            let _ = write!(out, "T{index:02} {bar} {percent_text:>6}");
        }
        out.push('\n');
    }
}

fn format_context_ratio(used: Option<u64>, total: Option<u64>) -> String {
    format!("{}/{}", format_opt_u64(used), format_opt_u64(total))
}

pub(crate) fn format_opt_u64(value: Option<u64>) -> String {
    value
        .map(|value| value.to_string())
        .unwrap_or_else(|| "–".to_owned())
}

pub(crate) fn format_opt_f64(value: Option<f64>, decimals: usize, unit: &str) -> String {
    match value {
        Some(value) if unit.is_empty() => format!("{value:.decimals$}"),
        Some(value) => format!("{value:.decimals$} {unit}"),
        None => "–".to_owned(),
    }
}

pub(crate) fn format_duration(seconds: u64) -> String {
    let hours = seconds / 3600;
    let minutes = (seconds % 3600) / 60;
    let seconds = seconds % 60;
    if hours > 0 {
        format!("{hours}h {minutes:02}m {seconds:02}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds:02}s")
    } else {
        format!("{seconds}s")
    }
}

pub(crate) fn format_load(load: Option<&LoadTelemetry>) -> String {
    match load {
        Some(load) => format!("{:.2} / {:.2} / {:.2}", load.one, load.five, load.fifteen),
        None => "–".to_owned(),
    }
}

pub(crate) fn format_memory(memory: Option<&MemoryTelemetry>) -> String {
    let Some(memory) = memory else {
        return "–".to_owned();
    };
    let used = bytes_to_gib(memory.used_bytes);
    let total = bytes_to_gib(memory.total_bytes);
    let percent = memory.percent().unwrap_or(0.0);
    format!("{used:.2} / {total:.2} GiB ({percent:.1} %)")
}

pub(crate) fn format_power(draw: Option<f64>, limit: Option<f64>) -> String {
    match (draw, limit) {
        (Some(draw), Some(limit)) => format!("{draw:.1} / {limit:.1} W"),
        (Some(draw), None) => format!("{draw:.1} W"),
        _ => "–".to_owned(),
    }
}

pub(crate) fn bytes_to_gib(bytes: u64) -> f64 {
    bytes as f64 / (1024.0 * 1024.0 * 1024.0)
}

fn read_cpu_name() -> Option<String> {
    let content = fs::read_to_string("/proc/cpuinfo").ok()?;
    parse_cpu_name(&content)
}

fn parse_cpu_name(content: &str) -> Option<String> {
    let mut fallback = None;
    for line in content.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let value = value.trim();
        if value.is_empty() {
            continue;
        }
        match key.trim() {
            "model name" => return Some(value.to_owned()),
            "Hardware" | "Processor" if fallback.is_none() => fallback = Some(value.to_owned()),
            _ => {}
        }
    }
    fallback
}

fn sample_cpu() -> Result<(f64, Vec<Option<f64>>), String> {
    let first = read_cpu_stat()?;
    thread::sleep(CPU_SAMPLE_WINDOW);
    let second = read_cpu_stat()?;
    let aggregate = cpu_usage_percent(first.aggregate, second.aggregate);
    let threads = second
        .threads
        .iter()
        .enumerate()
        .map(|(index, second_thread)| {
            first
                .threads
                .get(index)
                .map(|first_thread| cpu_usage_percent(*first_thread, *second_thread))
        })
        .collect();
    Ok((aggregate, threads))
}

fn cpu_usage_percent(first: CpuTimes, second: CpuTimes) -> f64 {
    let total_delta = second.total.saturating_sub(first.total);
    if total_delta == 0 {
        return 0.0;
    }
    let idle_delta = second.idle.saturating_sub(first.idle);
    let busy_delta = total_delta.saturating_sub(idle_delta);
    (100.0 * busy_delta as f64 / total_delta as f64).clamp(0.0, 100.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CpuTimes {
    total: u64,
    idle: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CpuStat {
    aggregate: CpuTimes,
    threads: Vec<CpuTimes>,
}

fn read_cpu_stat() -> Result<CpuStat, String> {
    let content = fs::read_to_string("/proc/stat")
        .map_err(|_| "CPU-Auslastung nicht verfügbar (/proc/stat)".to_owned())?;
    parse_cpu_stat(&content).ok_or_else(|| "CPU-Auslastung nicht verfügbar (/proc/stat)".to_owned())
}

fn parse_cpu_stat(content: &str) -> Option<CpuStat> {
    let mut aggregate = None;
    let mut indexed_threads: Vec<(usize, CpuTimes)> = Vec::new();
    for line in content.lines() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else {
            continue;
        };
        if name == "cpu" {
            aggregate = Some(parse_cpu_line(parts)?);
        } else if let Some(index) = name
            .strip_prefix("cpu")
            .filter(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()))
            .and_then(|rest| rest.parse::<usize>().ok())
        {
            indexed_threads.push((index, parse_cpu_line(parts)?));
        }
    }
    indexed_threads.sort_by_key(|(index, _)| *index);
    Some(CpuStat {
        aggregate: aggregate?,
        threads: indexed_threads
            .into_iter()
            .map(|(_, times)| times)
            .collect(),
    })
}

fn parse_cpu_line<'a>(parts: impl Iterator<Item = &'a str>) -> Option<CpuTimes> {
    let values: Vec<u64> = parts
        .take(8)
        .filter_map(|part| part.parse::<u64>().ok())
        .collect();
    if values.len() < 4 {
        return None;
    }
    let total = values.iter().sum();
    let idle = values[3] + values.get(4).copied().unwrap_or(0);
    Some(CpuTimes { total, idle })
}

fn read_meminfo() -> Result<(MemoryTelemetry, Option<MemoryTelemetry>), String> {
    let content = fs::read_to_string("/proc/meminfo")
        .map_err(|_| "Speicherwerte nicht verfügbar (/proc/meminfo)".to_owned())?;
    parse_meminfo(&content)
        .ok_or_else(|| "Speicherwerte nicht verfügbar (/proc/meminfo)".to_owned())
}

fn parse_meminfo(content: &str) -> Option<(MemoryTelemetry, Option<MemoryTelemetry>)> {
    let mut values = HashMap::new();
    for line in content.lines() {
        let Some((key, rest)) = line.split_once(':') else {
            continue;
        };
        let Some(value) = rest.split_whitespace().next() else {
            continue;
        };
        let Ok(value) = value.parse::<u64>() else {
            continue;
        };
        values.insert(key.trim(), value);
    }

    // „Gebraucht“ ist Gesamt minus freier Speicher und umfasst damit bewusst
    // auch Puffer/Cache und gemeinsam genutzten Speicher; MemAvailable wird
    // nicht herangezogen.
    let total_kb = *values.get("MemTotal")?;
    let free_kb = *values.get("MemFree")?;
    let used_kb = total_kb.saturating_sub(free_kb);
    let memory = MemoryTelemetry {
        used_bytes: used_kb.saturating_mul(1024),
        total_bytes: total_kb.saturating_mul(1024),
    };

    let swap = match (values.get("SwapTotal"), values.get("SwapFree")) {
        (Some(total), Some(free)) => Some(MemoryTelemetry {
            used_bytes: total.saturating_sub(*free).saturating_mul(1024),
            total_bytes: total.saturating_mul(1024),
        }),
        _ => None,
    };

    Some((memory, swap))
}

fn read_loadavg() -> Result<LoadTelemetry, String> {
    let content = fs::read_to_string("/proc/loadavg")
        .map_err(|_| "Load Average nicht verfügbar (/proc/loadavg)".to_owned())?;
    parse_loadavg(&content).ok_or_else(|| "Load Average nicht verfügbar (/proc/loadavg)".to_owned())
}

fn parse_loadavg(content: &str) -> Option<LoadTelemetry> {
    let mut parts = content.split_whitespace();
    let one = parts.next()?.parse::<f64>().ok()?;
    let five = parts.next()?.parse::<f64>().ok()?;
    let fifteen = parts.next()?.parse::<f64>().ok()?;
    Some(LoadTelemetry { one, five, fifteen })
}

/// Liest die Host-Uptime in Sekunden aus `/proc/uptime`.
///
/// Der erste Wert ist die seit dem Booten vergangene Zeit auf derselben
/// monotonen Zeitbasis wie `ggml_time_us()` des Routers. Fehlt die Datei oder
/// ist der Wert unplausibel, wird `None` geliefert; das erscheint dann als
/// „unbekannt“ statt als Fehler.
fn read_uptime_seconds() -> Option<f64> {
    let content = fs::read_to_string("/proc/uptime").ok()?;
    parse_uptime_seconds(&content)
}

fn parse_uptime_seconds(content: &str) -> Option<f64> {
    let first = content.split_whitespace().next()?;
    let seconds = first.parse::<f64>().ok()?;
    if seconds.is_finite() && seconds >= 0.0 {
        Some(seconds)
    } else {
        None
    }
}

fn sample_gpu() -> Result<GpuTelemetry, String> {
    let mut child = Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw,power.limit,clocks.current.graphics",
            "--format=csv,noheader,nounits",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "nvidia-smi nicht verfügbar".to_owned())?;
    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "GPU-Ausgabe nicht verfügbar".to_owned())?;

    let deadline = Instant::now() + GPU_COMMAND_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("GPU-Abfrage hat das Zeitlimit überschritten".to_owned());
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("GPU-Abfrage fehlgeschlagen".to_owned());
            }
        }
    };

    let mut output = String::new();
    stdout
        .read_to_string(&mut output)
        .map_err(|_| "GPU-Ausgabe nicht lesbar".to_owned())?;
    if !status.success() {
        return Err("GPU-Werte nicht verfügbar (nvidia-smi)".to_owned());
    }
    parse_gpu_output(&output)
}

fn parse_gpu_output(output: &str) -> Result<GpuTelemetry, String> {
    let line = output
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .ok_or_else(|| "GPU-Werte nicht verfügbar (nvidia-smi)".to_owned())?;
    parse_gpu_line(line).ok_or_else(|| "GPU-Werte nicht verfügbar (nvidia-smi)".to_owned())
}

fn parse_gpu_line(line: &str) -> Option<GpuTelemetry> {
    let fields: Vec<&str> = line.split(',').map(str::trim).collect();
    if fields.len() != 8 || fields[0].is_empty() {
        return None;
    }
    let memory_used_bytes =
        parse_optional_f64(fields[2]).map(|mib| (mib.max(0.0) * 1024.0 * 1024.0).round() as u64);
    let memory_total_bytes =
        parse_optional_f64(fields[3]).map(|mib| (mib.max(0.0) * 1024.0 * 1024.0).round() as u64);
    Some(GpuTelemetry {
        name: fields[0].to_owned(),
        utilization_percent: parse_optional_f64(fields[1]),
        memory_used_bytes,
        memory_total_bytes,
        temperature_c: parse_optional_f64(fields[4]),
        power_draw_w: parse_optional_f64(fields[5]),
        power_limit_w: parse_optional_f64(fields[6]),
        graphics_clock_mhz: parse_optional_f64(fields[7]),
    })
}

fn parse_optional_f64(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    if raw.is_empty() || raw.starts_with('[') || raw.eq_ignore_ascii_case("n/a") {
        return None;
    }
    raw.parse::<f64>().ok().filter(|value| value.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{ModelEntry, Snapshot};
    use std::cell::RefCell;

    fn entry(id: &str, state: ModelState) -> ModelEntry {
        ModelEntry {
            id: id.to_owned(),
            aliases: Vec::new(),
            state,
            failed: false,
            exit_code: None,
        }
    }

    fn metrics_text() -> &'static str {
        "# HELP llamacpp:prompt_tokens_seconds Average prompt throughput\n\
         # TYPE llamacpp:prompt_tokens_seconds gauge\n\
         llamacpp:prompt_tokens_seconds 123.5\n\
         llamacpp:predicted_tokens_seconds 45.25\n\
         llamacpp:requests_processing 1\n\
         llamacpp:requests_deferred 2\n\
         llamacpp:n_busy_slots_per_decode 0.75\n\
         llamacpp:prompt_tokens_total 1000\n\
         llamacpp:prompt_tokens_cached_total 200\n\
         llamacpp:tokens_predicted_total 500\n\
         llamacpp:prompt_seconds_total 8.0\n\
         llamacpp:tokens_predicted_seconds_total 10.0\n\
         llamacpp:n_decode_total 42\n\
         llamacpp:n_tokens_max 4096\n\
         llamacpp:spec_decode_num_accepted_tokens_per_pos_total{position=\"0\"} 10\n"
    }

    #[test]
    fn prometheus_parser_reads_verified_metric_names_and_ignores_labeled_series() {
        let metrics = parse_prometheus_metrics(metrics_text(), Some(1_700_000_000_123_456))
            .expect("Metriken sollten lesbar sein");
        assert_eq!(metrics.prompt_tokens_per_second, Some(123.5));
        assert_eq!(metrics.predicted_tokens_per_second, Some(45.25));
        assert_eq!(metrics.requests_processing, Some(1));
        assert_eq!(metrics.requests_deferred, Some(2));
        assert_eq!(metrics.busy_slots_per_decode, Some(0.75));
        assert_eq!(metrics.prompt_tokens_total, Some(1000));
        assert_eq!(metrics.prompt_tokens_cached_total, Some(200));
        assert_eq!(metrics.predicted_tokens_total, Some(500));
        assert_eq!(metrics.prompt_seconds_total, Some(8.0));
        assert_eq!(metrics.predicted_seconds_total, Some(10.0));
        assert_eq!(metrics.cumulative_prompt_tokens_per_second(), Some(125.0));
        assert_eq!(metrics.cumulative_predicted_tokens_per_second(), Some(50.0));
        assert_eq!(metrics.decode_total, Some(42));
        assert_eq!(metrics.max_sequence_tokens, Some(4096));
        assert_eq!(
            metrics.process_start_monotonic_us,
            Some(1_700_000_000_123_456)
        );
    }

    #[test]
    fn cumulative_throughput_falls_back_to_gauges_without_seconds_and_hides_zero_window() {
        let fallback = RouterMetrics {
            prompt_tokens_per_second: Some(123.5),
            predicted_tokens_per_second: Some(45.25),
            ..RouterMetrics::default()
        };
        assert_eq!(fallback.cumulative_prompt_tokens_per_second(), Some(123.5));
        assert_eq!(
            fallback.cumulative_predicted_tokens_per_second(),
            Some(45.25)
        );

        let zero_window = RouterMetrics {
            prompt_tokens_per_second: Some(123.5),
            predicted_tokens_per_second: Some(45.25),
            prompt_tokens_total: Some(0),
            predicted_tokens_total: Some(0),
            prompt_seconds_total: Some(0.0),
            predicted_seconds_total: Some(0.0),
            ..RouterMetrics::default()
        };
        assert_eq!(zero_window.cumulative_prompt_tokens_per_second(), None);
        assert_eq!(zero_window.cumulative_predicted_tokens_per_second(), None);
    }

    #[test]
    fn prometheus_parser_rejects_empty_or_unknown_body() {
        assert!(parse_prometheus_metrics("", None).is_err());
        assert!(parse_prometheus_metrics("# nur Kommentar\nother_metric 1\n", None).is_err());
    }

    #[test]
    fn slots_parser_keeps_only_numeric_fields_and_ignores_prompt_text() {
        let body = r#"[
            {
                "id": 0,
                "n_ctx": 32768,
                "is_processing": true,
                "n_prompt_tokens": 1200,
                "n_prompt_tokens_processed": 1000,
                "n_prompt_tokens_cache": 200,
                "next_token": [{"n_decoded": 55, "has_next_token": true}],
                "prompt": "geheimer Prompt",
                "generated": "geheime Antwort"
            },
            {
                "id": 1,
                "n_ctx": 32768,
                "is_processing": false
            }
        ]"#;
        let slots = parse_slots_json(body).expect("Slots sollten lesbar sein");
        assert_eq!(slots.len(), 2);
        assert_eq!(
            slots[0],
            SlotTelemetry {
                id: 0,
                n_ctx: Some(32768),
                is_processing: true,
                n_prompt_tokens: Some(1200),
                n_prompt_tokens_processed: Some(1000),
                n_prompt_tokens_cache: Some(200),
                n_decoded: Some(55),
            }
        );
        assert_eq!(slots[1].id, 1);
        assert!(!slots[1].is_processing);
        assert_eq!(slots[1].n_decoded, None);
        let text = format_telemetry(&TelemetrySnapshot {
            observed_at_unix: 0,
            model: ModelTelemetry::Model {
                id: "alpha".to_owned(),
                state: ModelState::Loaded,
                runtime_seconds: Some(90),
                metrics: Ok(Box::new(RouterMetrics::default())),
                slots: Ok(slots),
            },
            host: HostTelemetry::default(),
        });
        assert!(!text.contains("geheimer Prompt"));
        assert!(!text.contains("geheime Antwort"));
    }

    #[test]
    fn slots_parser_rejects_invalid_json() {
        assert!(parse_slots_json("{}").is_err());
        assert!(parse_slots_json("nicht json").is_err());
    }

    #[test]
    fn meminfo_and_loadavg_parsers_handle_standard_proc_fixtures() {
        // Gebraucht ist Gesamt minus freier Speicher; MemAvailable wird
        // bewusst ignoriert.
        let meminfo = "MemTotal:       32768000 kB\n\
                       MemFree:        1000000 kB\n\
                       MemAvailable:   16384000 kB\n\
                       SwapTotal:       8388608 kB\n\
                       SwapFree:        4194304 kB\n";
        let (memory, swap) = parse_meminfo(meminfo).expect("meminfo");
        assert_eq!(memory.total_bytes, 32768000 * 1024);
        assert_eq!(memory.used_bytes, (32768000 - 1000000) * 1024);
        let swap = swap.expect("Swap");
        assert_eq!(swap.total_bytes, 8388608 * 1024);
        assert_eq!(swap.used_bytes, 4194304 * 1024);

        // Ohne MemAvailable zählen Puffer/Cache mit: used = total - free.
        let without_available =
            "MemTotal: 1000 kB\nMemFree: 100 kB\nBuffers: 50 kB\nCached: 150 kB\n";
        let (memory, swap) = parse_meminfo(without_available).expect("ohne MemAvailable");
        assert_eq!(memory.used_bytes, 900 * 1024);
        assert!(swap.is_none());

        let load = parse_loadavg("0.10 0.20 0.30 1/123 456\n").expect("loadavg");
        assert_eq!(
            load,
            LoadTelemetry {
                one: 0.10,
                five: 0.20,
                fifteen: 0.30,
            }
        );
    }

    #[test]
    fn cpu_parser_reads_aggregate_and_every_thread() {
        let stat = "cpu0 1 2 3 4\ncpu1 5 0 0 5\ncpu  100 0 50 800 50 0 0 0 0 0\n";
        assert_eq!(
            parse_cpu_stat(stat),
            Some(CpuStat {
                aggregate: CpuTimes {
                    total: 1000,
                    idle: 850,
                },
                threads: vec![
                    CpuTimes { total: 10, idle: 4 },
                    CpuTimes { total: 10, idle: 5 },
                ],
            })
        );
    }

    #[test]
    fn cpu_usage_delta_computes_percent_and_zero_window() {
        let first = CpuTimes {
            total: 100,
            idle: 40,
        };
        let second = CpuTimes {
            total: 200,
            idle: 80,
        };
        assert_eq!(cpu_usage_percent(first, second), 60.0);
        assert_eq!(cpu_usage_percent(second, second), 0.0);
    }

    #[test]
    fn gpu_parser_handles_numeric_and_unavailable_fields() {
        let gpu =
            parse_gpu_line("NVIDIA GeForce GTX 1080 Ti, 12, 10465, 11264, 37, 20.39, 260.00, 139")
                .expect("GPU-Zeile");
        assert_eq!(gpu.name, "NVIDIA GeForce GTX 1080 Ti");
        assert_eq!(gpu.utilization_percent, Some(12.0));
        assert_eq!(gpu.memory_used_bytes, Some(10465 * 1024 * 1024));
        assert_eq!(gpu.temperature_c, Some(37.0));
        assert_eq!(gpu.graphics_clock_mhz, Some(139.0));

        let partial = parse_gpu_line("GPU, [N/A], 1, 2, [Not Supported], [N/A], 100, 50")
            .expect("GPU-Zeile mit N/A");
        assert_eq!(partial.utilization_percent, None);
        assert_eq!(partial.temperature_c, None);
        assert_eq!(partial.power_draw_w, None);
        assert_eq!(partial.power_limit_w, Some(100.0));
    }

    #[test]
    fn cpu_name_is_read_from_model_name_or_platform_fallback() {
        let x86 = "processor\t: 0\nmodel name\t: Test-CPU 16-Core\nHardware\t: Board\n";
        assert_eq!(parse_cpu_name(x86).as_deref(), Some("Test-CPU 16-Core"));
        let arm = "processor\t: 0\nProcessor\t: ARMv8 Processor\nHardware\t: Testboard\n";
        assert_eq!(parse_cpu_name(arm).as_deref(), Some("ARMv8 Processor"));
        assert_eq!(parse_cpu_name("processor\t: 0\n"), None);
    }

    #[test]
    fn format_includes_router_and_host_values_without_inventing_missing_data() {
        let snapshot = TelemetrySnapshot {
            observed_at_unix: 10,
            model: ModelTelemetry::Model {
                id: "alpha".to_owned(),
                state: ModelState::Loaded,
                runtime_seconds: Some(3_665),
                metrics: Ok(Box::new(
                    parse_prometheus_metrics(metrics_text(), Some(1)).unwrap(),
                )),
                slots: Ok(vec![SlotTelemetry {
                    id: 0,
                    n_ctx: Some(32768),
                    is_processing: true,
                    n_prompt_tokens: Some(1200),
                    n_prompt_tokens_processed: Some(1000),
                    n_prompt_tokens_cache: Some(200),
                    n_decoded: Some(55),
                }]),
            },
            host: HostTelemetry {
                cpu_name: Some("Test-CPU".to_owned()),
                cpu_percent: Some(12.5),
                cpu_threads: (0..44)
                    .map(|index| Some((index as f64 * 7.5) % 100.0))
                    .collect(),
                memory: Some(MemoryTelemetry {
                    used_bytes: 8 * 1024 * 1024 * 1024,
                    total_bytes: 16 * 1024 * 1024 * 1024,
                }),
                swap: None,
                load: Some(LoadTelemetry {
                    one: 0.1,
                    five: 0.2,
                    fifteen: 0.3,
                }),
                gpu: None,
                uptime_seconds: None,
                notes: vec!["nvidia-smi nicht verfügbar".to_owned()],
            },
        };
        let text = format_telemetry(&snapshot);
        assert!(text.contains("alpha [loaded] · Laufzeit: 1h 01m 05s"));
        assert!(text.contains("Durchsatz kumuliert: Prompt 125.0 tok/s · Generierung 50.0 tok/s"));
        assert!(text.contains("Slots: 1/1 aktiv"));
        assert!(text.contains("CPU   ["));
        assert!(text.contains("12.5 % · Load: 0.10 / 0.20 / 0.30"));
        assert!(text.contains("T00 ["));
        assert!(text.contains("T43 ["));
        assert!(text.contains("8.00 / 16.00 GiB (50.0 %)"));
        assert!(text.contains("GPU   nicht verfügbar"));
        assert!(text.contains("Hinweis: nvidia-smi nicht verfügbar"));
        assert!(text.contains('█'));
        assert!(text.contains('░'));

        let no_model = format_telemetry(&TelemetrySnapshot {
            observed_at_unix: 10,
            model: ModelTelemetry::NoModel,
            host: HostTelemetry::default(),
        });
        assert!(no_model.contains("Kein Modell geladen."));

        let multiple = format_telemetry(&TelemetrySnapshot {
            observed_at_unix: 10,
            model: ModelTelemetry::MultipleModels(vec!["alpha".to_owned(), "beta".to_owned()]),
            host: HostTelemetry::default(),
        });
        assert!(multiple.contains("Mehrere Modelle aktiv: alpha, beta"));
        assert!(multiple.contains("nicht abgefragt"));
    }

    #[test]
    fn colored_format_adds_ansi_and_keeps_plain_clean() {
        let snapshot = TelemetrySnapshot {
            observed_at_unix: 10,
            model: ModelTelemetry::NoModel,
            host: HostTelemetry {
                cpu_percent: Some(96.0),
                memory: Some(MemoryTelemetry {
                    used_bytes: 7 * 1024 * 1024 * 1024,
                    total_bytes: 8 * 1024 * 1024 * 1024,
                }),
                ..HostTelemetry::default()
            },
        };
        let plain = format_telemetry(&snapshot);
        assert!(!plain.contains('\x1b'));
        let colored = format_telemetry_colored(&snapshot);
        assert!(colored.contains("\x1b[1;36mModell\x1b[0m"));
        assert!(colored.contains("\x1b[1;31m["));
        assert!(colored.contains('█'));
    }

    #[derive(Default)]
    struct FakeHost {
        value: HostTelemetry,
    }

    impl HostProbe for FakeHost {
        fn sample(&mut self) -> HostTelemetry {
            self.value.clone()
        }
    }

    struct FakeBackend {
        snapshot: Snapshot,
        metrics: Result<RouterMetrics, BackendError>,
        slots: Result<Vec<SlotTelemetry>, BackendError>,
        calls: RefCell<Vec<String>>,
    }

    impl FakeBackend {
        fn new(snapshot: Snapshot) -> Self {
            Self {
                snapshot,
                metrics: Ok(RouterMetrics::default()),
                slots: Ok(Vec::new()),
                calls: RefCell::new(Vec::new()),
            }
        }
    }

    impl RouterBackend for FakeBackend {
        fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
            self.calls.borrow_mut().push("models".to_owned());
            Ok(self.snapshot.clone())
        }

        fn load_model(&self, _model_id: &str) -> Result<(), BackendError> {
            panic!("Telemetrie darf nicht laden")
        }

        fn unload_model(&self, _model_id: &str) -> Result<(), BackendError> {
            panic!("Telemetrie darf nicht entladen")
        }
    }

    impl TelemetryBackend for FakeBackend {
        fn fetch_router_metrics(&self, model_id: &str) -> Result<RouterMetrics, BackendError> {
            self.calls.borrow_mut().push(format!("metrics:{model_id}"));
            self.metrics.clone()
        }

        fn fetch_slots(&self, model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
            self.calls.borrow_mut().push(format!("slots:{model_id}"));
            self.slots.clone()
        }
    }

    #[test]
    fn collector_skips_router_metrics_when_no_or_multiple_models_are_active() {
        let backend = FakeBackend::new(Snapshot::new(vec![entry("alpha", ModelState::Unloaded)]));
        let mut host = FakeHost::default();
        let mut collector = TelemetryCollector::new(&backend, &mut host);
        let snapshot = collector.collect_at(100).expect("Momentaufnahme");
        assert_eq!(snapshot.model, ModelTelemetry::NoModel);
        assert_eq!(backend.calls.borrow().as_slice(), ["models"]);

        let backend = FakeBackend::new(Snapshot::new(vec![
            entry("alpha", ModelState::Loaded),
            entry("beta", ModelState::Sleeping),
        ]));
        let mut host = FakeHost::default();
        let mut collector = TelemetryCollector::new(&backend, &mut host);
        let snapshot = collector.collect_at(100).expect("Momentaufnahme");
        assert_eq!(
            snapshot.model,
            ModelTelemetry::MultipleModels(vec!["alpha".to_owned(), "beta".to_owned()])
        );
        assert_eq!(backend.calls.borrow().as_slice(), ["models"]);
    }

    #[test]
    fn collector_queries_single_active_model_and_computes_runtime() {
        let mut backend = FakeBackend::new(Snapshot::new(vec![
            entry("alpha", ModelState::Loaded),
            entry("beta", ModelState::Unloaded),
        ]));
        backend.metrics = Ok(RouterMetrics {
            process_start_monotonic_us: Some(40_000_000),
            ..RouterMetrics::default()
        });
        backend.slots = Err(BackendError::Http {
            status: 501,
            message: Some("Slots nicht aktiviert".to_owned()),
        });
        let mut host = FakeHost {
            value: HostTelemetry {
                cpu_percent: Some(1.0),
                uptime_seconds: Some(100.0),
                ..HostTelemetry::default()
            },
        };
        let mut collector = TelemetryCollector::new(&backend, &mut host);
        let snapshot = collector.collect_at(100).expect("Momentaufnahme");
        match snapshot.model {
            ModelTelemetry::Model {
                id,
                runtime_seconds,
                metrics,
                slots,
                ..
            } => {
                assert_eq!(id, "alpha");
                assert_eq!(runtime_seconds, Some(60));
                assert!(metrics.is_ok());
                assert!(slots.unwrap_err().contains("HTTP 501"));
            }
            other => panic!("unerwartetes Modell: {other:?}"),
        }
        assert_eq!(
            backend.calls.borrow().as_slice(),
            ["models", "metrics:alpha", "slots:alpha"]
        );
    }

    #[test]
    fn runtime_from_monotonic_header_uses_host_uptime_and_rejects_implausible_values() {
        // Normalfall: 40 s nach dem Booten gestartet, Uptime 100 s.
        assert_eq!(
            runtime_seconds_from_monotonic(Some(40_000_000), Some(100.0)),
            Some(60)
        );
        // Wert 0 bedeutet „unbekannt“.
        assert_eq!(runtime_seconds_from_monotonic(Some(0), Some(100.0)), None);
        // Fehlender Header oder fehlende Uptime.
        assert_eq!(runtime_seconds_from_monotonic(None, Some(100.0)), None);
        assert_eq!(runtime_seconds_from_monotonic(Some(1), None), None);
        // Start vor dem Booten (Header größer als Uptime) ist unplausibel.
        assert_eq!(
            runtime_seconds_from_monotonic(Some(200_000_000), Some(100.0)),
            None
        );
        // Ein Unix-Mikrosekunden-Zeitstempel wäre riesig und wird verworfen.
        assert_eq!(
            runtime_seconds_from_monotonic(Some(1_700_000_000_123_456), Some(100.0)),
            None
        );
        // Unendliche oder negative Uptime.
        assert_eq!(
            runtime_seconds_from_monotonic(Some(1), Some(f64::NAN)),
            None
        );
        assert_eq!(runtime_seconds_from_monotonic(Some(1), Some(-5.0)), None);
    }

    #[test]
    fn parse_uptime_seconds_reads_first_value_of_proc_uptime() {
        assert_eq!(parse_uptime_seconds("12345.67 8901.23\n"), Some(12345.67));
        assert_eq!(parse_uptime_seconds("0.00 0.00\n"), Some(0.0));
        assert_eq!(parse_uptime_seconds(""), None);
        assert_eq!(parse_uptime_seconds("kaputt rest"), None);
        assert_eq!(parse_uptime_seconds("-1.0 2.0"), None);
    }
}
