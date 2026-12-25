//! Ergebnisse der Hintergrund-Worker an die zuständige Funktion verteilen.

use super::*;

impl TuiState {
    pub(in crate::tui) fn handle_worker_event(&mut self, event: WorkerEvent) {
        match event {
            WorkerEvent::Refresh { seq, result } => self.apply_refresh_result(seq, result),
            WorkerEvent::Telemetry { seq, result } => {
                self.apply_telemetry_result(seq, result.map(|snapshot| *snapshot))
            }
            WorkerEvent::OperationPhase {
                kind,
                target,
                phase,
            } => self.apply_operation_phase(kind, &target, phase),
            WorkerEvent::OperationFinished {
                kind,
                target,
                result,
            } => self.finish_operation(kind, &target, result),
            WorkerEvent::DeleteFinished { model_id, result } => {
                self.finish_delete(&model_id, result)
            }
            WorkerEvent::HfSearch { seq, result } => self.apply_hf_search(seq, result),
            WorkerEvent::HostMemory(memory) => self.download.memory = memory,
            WorkerEvent::ModelNeeds { seq, needs } => self.config.apply_needs(seq, needs),
            WorkerEvent::BenchLoaded(files) => self.apply_bench_files(files),
            WorkerEvent::BenchPrepared(result) => self.apply_bench_prepared(result),
            WorkerEvent::BenchProgress(event) => self.apply_bench_event(event),
            WorkerEvent::BenchFinished(result) => self.finish_bench(result),
            WorkerEvent::LlamaOptions(result) => self.apply_llama_options(result),
            WorkerEvent::HfRepo { seq, result } => self.apply_hf_repo(seq, result),
            WorkerEvent::HfPrepared { seq, result } => self.apply_hf_prepared(seq, result),
            WorkerEvent::HfProgress { seq, progress } => self.apply_hf_progress(seq, progress),
            WorkerEvent::HfFinished { seq, result } => self.apply_hf_finished(seq, result),
        }
    }
}
