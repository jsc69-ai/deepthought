//! Hintergrund-Worker des Benchmarks.

use super::*;
use crate::bench::{load_custom_prompts, load_results, run_benchmark, run_check};

/// Eigene Prompts und gespeicherte Ergebnisse.
pub(in crate::tui) struct BenchFiles {
    pub(super) prompts: Vec<BenchPrompt>,
    pub(super) results: Result<Vec<ResultRow>, String>,
    pub(super) checks: Result<Vec<CheckRow>, String>,
    pub(super) problems: Vec<String>,
}

pub(in crate::tui) fn spawn_bench_load(
    sender: Sender<WorkerEvent>,
    dir: Option<PathBuf>,
) -> Result<(), String> {
    spawn_worker("bench-load", "Laden der Benchmark-Dateien", move || {
        let files = match dir {
            Some(dir) => {
                let (prompts, problems) = load_custom_prompts(&dir);
                BenchFiles {
                    prompts,
                    results: load_results(&dir),
                    checks: load_results(&dir),
                    problems,
                }
            }
            None => BenchFiles {
                prompts: Vec::new(),
                results: Err(
                    "Kein Ordner bekannt; benchmark_dir in der config.toml setzen.".into(),
                ),
                checks: Ok(Vec::new()),
                problems: Vec::new(),
            },
        };
        let _ = sender.send(WorkerEvent::BenchLoaded(files));
    })
}

pub(in crate::tui) fn spawn_bench_prepare<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
) -> Result<(), String>
where
    B: BenchBackend + Send + Sync + 'static,
{
    spawn_worker("bench-prepare", "Benchmark", move || {
        let result = backend.running_model().map_err(|error| error.to_string());
        let _ = sender.send(WorkerEvent::BenchPrepared(result));
    })
}

pub(in crate::tui) fn spawn_bench<B>(
    backend: Arc<B>,
    sender: Sender<WorkerEvent>,
    plan: BenchPlan,
    cancel: Arc<AtomicBool>,
    lock: Option<SwitchLock>,
) -> Result<(), String>
where
    B: BenchBackend + TelemetryBackend + Send + Sync + 'static,
{
    spawn_worker("bench", "Benchmark", move || {
        let mut vram = || SystemHostProbe.sample().gpu?.memory_used_bytes;
        let mut progress = |event| {
            let _ = sender.send(WorkerEvent::BenchProgress(event));
        };
        let result = match plan.kind {
            BenchKind::Speed => run_benchmark(&*backend, &plan, &mut vram, &cancel, &mut progress),
            BenchKind::Check => run_check(&*backend, &plan, &cancel, &mut progress),
        };
        // Vor dem Ergebnis freigeben, sonst scheitert ein Folgevorgang.
        drop(lock);
        let _ = sender.send(WorkerEvent::BenchFinished(result));
    })
}
