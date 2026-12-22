//! Simulierter Router für den Dummy-Modus (`--dummy`).
//!
//! Der Dummy-Modus startet ohne Konfigurationsdatei, ohne API-Key und ohne
//! Netzwerkzugriff. Modelle, Ladezustände und Telemetrie werden im Speicher
//! simuliert, damit CLI und TUI ohne echten llama.cpp-Router ausprobiert werden
//! können. Der Zustand gilt nur für den laufenden Prozess.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::app::{BackendError, ModelEntry, ModelState, RouterBackend, Snapshot};
use crate::telemetry::{RouterMetrics, SlotTelemetry, TelemetryBackend};

/// Anzeige-URL im Kopfbereich der TUI und in Ausgaben.
pub const DUMMY_URL: &str = "Dummy-Modus (simuliert)";

/// Dauer, bis ein simuliertes Laden als abgeschlossen gilt.
const LOAD_DURATION: Duration = Duration::from_millis(1500);

/// Simulierte Durchsatzwerte für die Telemetrie.
const PREDICTED_TOKENS_PER_SECOND: f64 = 28.0;
const PROMPT_TOKENS_PER_SECOND: f64 = 410.0;
const SIMULATED_CONTEXT: u64 = 4096;

struct DummyModel {
    id: &'static str,
    aliases: &'static [&'static str],
    state: ModelState,
    /// Zeitpunkt, ab dem ein Laden als abgeschlossen gilt.
    ready_at: Option<Instant>,
    /// Zeitpunkt, zu dem das Modell geladen wurde (Grundlage der Telemetrie).
    loaded_at: Option<Instant>,
}

struct DummyState {
    models: Vec<DummyModel>,
}

/// Simulierter Router ohne HTTP. Implementiert dieselben Traits wie [`HttpRouter`](crate::router::HttpRouter).
pub struct DummyRouter {
    state: Mutex<DummyState>,
}

impl Default for DummyRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl DummyRouter {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(DummyState {
                models: vec![
                    DummyModel {
                        id: "dummy-qwen3-8b",
                        aliases: &["qwen"],
                        state: ModelState::Unloaded,
                        ready_at: None,
                        loaded_at: None,
                    },
                    DummyModel {
                        id: "dummy-llama-70b",
                        aliases: &["llama"],
                        state: ModelState::Unloaded,
                        ready_at: None,
                        loaded_at: None,
                    },
                    DummyModel {
                        id: "dummy-gemma-27b",
                        aliases: &[],
                        state: ModelState::Downloaded,
                        ready_at: None,
                        loaded_at: None,
                    },
                ],
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, DummyState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl DummyState {
    /// Schließt abgelaufene simulierte Ladevorgänge ab.
    fn advance(&mut self, now: Instant) {
        for model in &mut self.models {
            if let (ModelState::Loading, Some(ready_at)) = (&model.state, model.ready_at)
                && now >= ready_at
            {
                model.state = ModelState::Loaded;
                model.ready_at = None;
                model.loaded_at = Some(ready_at);
            }
        }
    }

    fn find_mut(&mut self, id: &str) -> Result<&mut DummyModel, BackendError> {
        self.models
            .iter_mut()
            .find(|model| model.id == id)
            .ok_or_else(|| BackendError::Http {
                status: 404,
                message: Some(format!("Modell {id} ist im Dummy-Modus nicht bekannt")),
            })
    }
}

impl RouterBackend for DummyRouter {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
        let mut state = self.lock();
        state.advance(Instant::now());
        let models = state
            .models
            .iter()
            .map(|model| ModelEntry {
                id: model.id.to_owned(),
                aliases: model
                    .aliases
                    .iter()
                    .map(|alias| (*alias).to_owned())
                    .collect(),
                state: model.state.clone(),
                failed: false,
                exit_code: None,
            })
            .collect();
        Ok(Snapshot::new(models))
    }

    fn load_model(&self, model_id: &str) -> Result<(), BackendError> {
        let mut state = self.lock();
        let model = state.find_mut(model_id)?;
        if model.state.is_loaded() {
            return Ok(());
        }
        model.state = ModelState::Loading;
        model.ready_at = Some(Instant::now() + LOAD_DURATION);
        Ok(())
    }

    fn unload_model(&self, model_id: &str) -> Result<(), BackendError> {
        let mut state = self.lock();
        let model = state.find_mut(model_id)?;
        model.state = ModelState::Unloaded;
        model.ready_at = None;
        model.loaded_at = None;
        Ok(())
    }
}

impl TelemetryBackend for DummyRouter {
    fn fetch_router_metrics(&self, model_id: &str) -> Result<RouterMetrics, BackendError> {
        let mut state = self.lock();
        state.advance(Instant::now());
        let model = state
            .models
            .iter()
            .find(|model| model.id == model_id)
            .ok_or_else(|| BackendError::Protocol(format!("unbekanntes Modell {model_id}")))?;
        let Some(loaded_at) = model.loaded_at else {
            return Err(BackendError::Protocol(format!(
                "Modell {model_id} ist nicht geladen"
            )));
        };
        let elapsed = Instant::now()
            .saturating_duration_since(loaded_at)
            .as_secs_f64();
        let predicted_seconds = elapsed * 0.9;
        let prompt_seconds = elapsed * 0.1;
        Ok(RouterMetrics {
            prompt_tokens_per_second: Some(PROMPT_TOKENS_PER_SECOND),
            predicted_tokens_per_second: Some(PREDICTED_TOKENS_PER_SECOND),
            requests_processing: Some(0),
            requests_deferred: Some(0),
            busy_slots_per_decode: Some(0.0),
            prompt_tokens_total: Some((prompt_seconds * PROMPT_TOKENS_PER_SECOND) as u64),
            prompt_tokens_cached_total: Some(0),
            predicted_tokens_total: Some((predicted_seconds * PREDICTED_TOKENS_PER_SECOND) as u64),
            prompt_seconds_total: Some(prompt_seconds),
            predicted_seconds_total: Some(predicted_seconds),
            decode_total: Some(0),
            max_sequence_tokens: Some(SIMULATED_CONTEXT),
            ..RouterMetrics::default()
        })
    }

    fn fetch_slots(&self, model_id: &str) -> Result<Vec<SlotTelemetry>, BackendError> {
        let mut state = self.lock();
        state.advance(Instant::now());
        let model = state
            .models
            .iter()
            .find(|model| model.id == model_id)
            .ok_or_else(|| BackendError::Protocol(format!("unbekanntes Modell {model_id}")))?;
        if !model.state.is_loaded() {
            return Err(BackendError::Protocol(format!(
                "Modell {model_id} ist nicht geladen"
            )));
        }
        Ok(vec![SlotTelemetry {
            id: 0,
            n_ctx: Some(SIMULATED_CONTEXT),
            is_processing: false,
            n_prompt_tokens: Some(0),
            n_prompt_tokens_processed: Some(0),
            n_prompt_tokens_cache: Some(0),
            n_decoded: Some(0),
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_becomes_loaded_after_simulated_delay_and_unload_is_immediate() {
        let router = DummyRouter::new();
        router.load_model("dummy-qwen3-8b").unwrap();
        let loading = router.fetch_snapshot().unwrap();
        assert_eq!(
            loading.model("dummy-qwen3-8b").unwrap().state,
            ModelState::Loading
        );

        {
            // Simulierten Ablauf der Ladezeit erzwingen, ohne zu warten.
            let mut state = router.lock();
            state.models[0].ready_at = Some(Instant::now() - Duration::from_millis(1));
        }
        let loaded = router.fetch_snapshot().unwrap();
        assert_eq!(
            loaded.model("dummy-qwen3-8b").unwrap().state,
            ModelState::Loaded
        );

        router.unload_model("dummy-qwen3-8b").unwrap();
        let unloaded = router.fetch_snapshot().unwrap();
        assert_eq!(
            unloaded.model("dummy-qwen3-8b").unwrap().state,
            ModelState::Unloaded
        );
    }

    #[test]
    fn alias_resolves_to_dummy_model() {
        let snapshot = DummyRouter::new().fetch_snapshot().unwrap();
        assert_eq!(
            snapshot.resolve_target("qwen").unwrap().id,
            "dummy-qwen3-8b"
        );
    }

    #[test]
    fn unknown_model_is_rejected() {
        let router = DummyRouter::new();
        assert!(router.load_model("gibt-es-nicht").is_err());
        assert!(router.unload_model("gibt-es-nicht").is_err());
    }

    #[test]
    fn telemetry_requires_loaded_model() {
        let router = DummyRouter::new();
        assert!(router.fetch_router_metrics("dummy-qwen3-8b").is_err());
        assert!(router.fetch_slots("dummy-qwen3-8b").is_err());
    }
}
