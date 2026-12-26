//! Sammelt Router- und Host-Telemetrie zu einer Momentaufnahme.

use super::*;

/// Router-Telemetrie-Endpunkte für ein laufendes Modell.
pub trait TelemetryBackend {
    fn fetch_router_metrics(&self, model_id: &str) -> Result<RouterMetrics, BackendError>;
    fn fetch_slots(&self, model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError>;

    /// Alle Modelle des Routers mit ihren Startargumenten.
    fn fetch_inventory(&self) -> Result<Vec<InventoryModel>, BackendError> {
        Ok(Vec::new())
    }
}

/// Ein Modell mit den Argumenten, mit denen der Router es startet. Bewusst ohne
/// `Debug`: Argumente können sensible Werte enthalten.
#[derive(Clone)]
pub struct InventoryModel {
    pub entry: ModelEntry,
    pub args: Vec<String>,
}

/// Ergebnis der Modellauswahl in einer Telemetrie-Momentaufnahme.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelTelemetry {
    /// Der Router wurde absichtlich nicht gefragt ([`TelemetryCollector::collect_host`]).
    Paused,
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
    pub(super) backend: &'a R,
    pub(super) host: &'a mut H,
    slots_only_while_busy: bool,
}

impl<'a, R, H> TelemetryCollector<'a, R, H>
where
    R: RouterBackend + TelemetryBackend + ?Sized,
    H: HostProbe + ?Sized,
{
    pub fn new(backend: &'a R, host: &'a mut H) -> Self {
        Self {
            backend,
            host,
            slots_only_while_busy: false,
        }
    }

    /// Fragt `/slots` nur ab, solange `/metrics` laufende Anfragen meldet.
    /// Anders als `/metrics` setzt `/slots` in llama.cpp (Stand `1579b0254`)
    /// die Leerlaufzeit zurück und weckt ein schlafendes Modell; während einer
    /// laufenden Anfrage ist beides ohne Belang.
    pub fn slots_only_while_busy(mut self) -> Self {
        self.slots_only_while_busy = true;
        self
    }

    pub fn collect(&mut self) -> Result<TelemetrySnapshot, BackendError> {
        self.collect_at(current_unix())
    }

    /// Nur die Werte dieses Rechners, ohne Anfrage an den Router.
    pub fn collect_host(&mut self) -> TelemetrySnapshot {
        TelemetrySnapshot {
            observed_at_unix: current_unix(),
            model: ModelTelemetry::Paused,
            host: self.host.sample(),
        }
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
                // Im Schlaf stammen die Metriken aus einem alten Zwischenstand.
                let busy = only.state != ModelState::Sleeping
                    && metrics
                        .as_ref()
                        .is_ok_and(|metrics| metrics.requests_processing > Some(0));
                let slots = if busy || !self.slots_only_while_busy {
                    self.backend
                        .fetch_slots(&only.id)
                        .map_err(|error| error.to_string())
                } else {
                    Err("nicht abgefragt".to_owned())
                };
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
pub(super) fn runtime_seconds_from_monotonic(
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

pub(super) fn current_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
