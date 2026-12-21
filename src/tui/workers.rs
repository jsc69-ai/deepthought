//! Hintergrund-Worker für Status, Modellwechsel und Entladen.

use super::*;

pub(super) fn spawn_refresh<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    switch_options: SwitchOptions,
    seq: u64,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    thread::Builder::new()
        .name("deepthought-refresh".to_owned())
        .spawn(move || {
            let clock = SystemClock::new();
            let manager = Manager::new(&*backend, &clock, switch_options);
            let result = manager.status();
            let _ = sender.send(WorkerEvent::Refresh { seq, result });
        })
        .map(|_| ())
        .map_err(|error| format!("Aktualisierung konnte nicht gestartet werden: {error}"))
}

pub(super) fn spawn_switch<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    switch_options: SwitchOptions,
    target: String,
    lock: SwitchLock,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    thread::Builder::new()
        .name("deepthought-switch".to_owned())
        .spawn(move || {
            let _lock = lock;
            let clock = SystemClock::new();
            let manager = Manager::new(&*backend, &clock, switch_options);
            let phase_target = target.clone();
            let result = manager.switch_observed(&target, |phase| {
                let _ = sender.send(WorkerEvent::OperationPhase {
                    kind: OperationKind::Switch,
                    target: phase_target.clone(),
                    phase,
                });
            });
            let _ = sender.send(WorkerEvent::OperationFinished {
                kind: OperationKind::Switch,
                target,
                result: OperationResult::Switch(result),
            });
        })
        .map(|_| ())
        .map_err(|error| format!("Modellwechsel konnte nicht gestartet werden: {error}"))
}

pub(super) fn spawn_unload<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    switch_options: SwitchOptions,
    target: String,
    lock: SwitchLock,
) -> Result<(), String>
where
    B: RouterBackend + Send + Sync + 'static,
{
    thread::Builder::new()
        .name("deepthought-unload".to_owned())
        .spawn(move || {
            let _lock = lock;
            let clock = SystemClock::new();
            let manager = Manager::new(&*backend, &clock, switch_options);
            let phase_target = target.clone();
            let result = manager.unload_observed(&target, |phase| {
                let _ = sender.send(WorkerEvent::OperationPhase {
                    kind: OperationKind::Unload,
                    target: phase_target.clone(),
                    phase,
                });
            });
            let _ = sender.send(WorkerEvent::OperationFinished {
                kind: OperationKind::Unload,
                target,
                result: OperationResult::Unload(result),
            });
        })
        .map(|_| ())
        .map_err(|error| format!("Entladen konnte nicht gestartet werden: {error}"))
}
