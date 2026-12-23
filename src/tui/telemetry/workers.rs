//! Hintergrund-Worker der Telemetrie.

use super::*;

pub(in crate::tui) fn spawn_telemetry<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    seq: u64,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    spawn_telemetry_with_probe(backend, sender, seq, SystemHostProbe)
}

pub(in crate::tui) fn spawn_telemetry_with_probe<B, H>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    seq: u64,
    mut host: H,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
    H: HostProbe + 'static,
{
    spawn_worker("telemetry", "Telemetrie", move || {
        let mut collector = TelemetryCollector::new(&*backend, &mut host);
        let result = collector.collect().map(Box::new);
        let _ = sender.send(WorkerEvent::Telemetry { seq, result });
    })
}
