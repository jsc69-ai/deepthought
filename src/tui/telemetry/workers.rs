//! Hintergrund-Worker der Telemetrie.

use super::*;

pub(in crate::tui) fn spawn_telemetry<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    seq: u64,
    idle_slots: bool,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
{
    spawn_telemetry_with_probe(backend, sender, seq, idle_slots, SystemHostProbe)
}

pub(in crate::tui) fn spawn_telemetry_with_probe<B, H>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    seq: u64,
    idle_slots: bool,
    mut host: H,
) -> Result<(), String>
where
    B: RouterBackend + TelemetryBackend + Send + Sync + 'static,
    H: HostProbe + 'static,
{
    spawn_worker("telemetry", "Telemetrie", move || {
        let mut collector = TelemetryCollector::new(&*backend, &mut host);
        if !idle_slots {
            collector = collector.slots_only_while_busy();
        }
        let result = collector.collect().map(Box::new);
        let _ = sender.send(WorkerEvent::Telemetry { seq, result });
    })
}
