//! Hintergrund-Worker der Telemetrie.

use super::*;

/// Was eine Abfrage den Router fragen darf.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::tui) enum TelemetryScope {
    Full,
    /// `/slots` nur während laufender Anfragen, sonst weckt es schlafende Modelle.
    SlotsWhileBusy,
    /// Nichts: Jede Anfrage könnte eine Geschwindigkeitsmessung verfälschen.
    HostOnly,
}

pub(in crate::tui) fn spawn_telemetry<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    seq: u64,
    scope: TelemetryScope,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    spawn_telemetry_with_probe(backend, sender, seq, scope, SystemHostProbe)
}

pub(in crate::tui) fn spawn_telemetry_with_probe<B, H>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    seq: u64,
    scope: TelemetryScope,
    mut host: H,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
    H: HostProbe + 'static,
{
    spawn_worker("telemetry", "Telemetrie", move || {
        let mut collector = TelemetryCollector::new(&*backend, &mut host);
        let result = match scope {
            TelemetryScope::Full => collector.collect(),
            TelemetryScope::SlotsWhileBusy => collector.slots_only_while_busy().collect(),
            TelemetryScope::HostOnly => Ok(collector.collect_host()),
        }
        .map(Box::new);
        let _ = sender.send(WorkerEvent::Telemetry { seq, result });
    })
}
