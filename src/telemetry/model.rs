//! Datentypen der Telemetrie (Router-Metriken, Slots, Host-Werte).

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

pub(super) fn cumulative_tokens_per_second(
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

/// Speicher, der für ein Modell infrage kommt.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostMemory {
    /// Gesamter VRAM: Ein geladenes Modell wird beim Wechsel ohnehin entladen.
    pub vram_total: Option<u64>,
    /// Ohne Auslagern nutzbarer RAM (`MemAvailable`).
    pub ram_available: Option<u64>,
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
