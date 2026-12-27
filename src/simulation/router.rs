//! Simulierter Router ohne HTTP.

use super::*;

/// Dauer, bis ein simuliertes Laden als abgeschlossen gilt.
const LOAD_DURATION: Duration = Duration::from_millis(1500);

/// Simulierte Durchsatzwerte für die Telemetrie.
const PREDICTED_TOKENS_PER_SECOND: f64 = 28.0;
const PROMPT_TOKENS_PER_SECOND: f64 = 410.0;

pub(super) struct SimulatedModel {
    spec: &'static ModelSpec,
    state: ModelState,
    /// Zeitpunkt, ab dem ein Laden als abgeschlossen gilt.
    pub(super) ready_at: Option<Instant>,
    /// Zeitpunkt, zu dem das Modell geladen wurde (Grundlage der Telemetrie).
    loaded_at: Option<Instant>,
}

pub(super) struct RouterState {
    pub(super) models: Vec<SimulatedModel>,
}

/// Simulierter Router. Implementiert dieselben Traits wie [`HttpRouter`](crate::router::HttpRouter);
/// der Zustand gilt nur für den laufenden Prozess.
pub struct SimulatedRouter {
    state: Mutex<RouterState>,
}

impl Default for SimulatedRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl SimulatedRouter {
    pub fn new() -> Self {
        let models = MODELS
            .iter()
            .map(|spec| SimulatedModel {
                spec,
                state: spec.initial_state.clone(),
                ready_at: None,
                loaded_at: None,
            })
            .collect();
        Self {
            state: Mutex::new(RouterState { models }),
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, RouterState> {
        self.state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl RouterState {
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

    fn find_mut(&mut self, id: &str) -> Result<&mut SimulatedModel, BackendError> {
        self.models
            .iter_mut()
            .find(|model| model.spec.id == id)
            .ok_or_else(|| BackendError::Http {
                status: 404,
                message: Some(format!("Modell {id} ist im Simulationsmodus nicht bekannt")),
            })
    }
}

impl RouterBackend for SimulatedRouter {
    fn fetch_snapshot(&self) -> Result<Snapshot, BackendError> {
        let mut state = self.lock();
        state.advance(Instant::now());
        let models = state
            .models
            .iter()
            .map(|model| ModelEntry {
                id: model.spec.id.to_owned(),
                aliases: model
                    .spec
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

    /// Der simulierte Bestand ist fest; Dateiänderungen wirken sich nicht aus.
    fn reload_models(&self) -> Result<Snapshot, BackendError> {
        self.fetch_snapshot()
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

impl BenchBackend for SimulatedRouter {
    fn running_model(&self) -> Result<Option<RunningModel>, BackendError> {
        let snapshot = self.fetch_snapshot()?;
        let loaded = snapshot.models.iter().find(|model| model.state.is_loaded());
        Ok(loaded.map(|model| RunningModel {
            id: model.id.clone(),
            settings: format!("ctx-size={SIMULATED_CONTEXT} flash-attn=on n-gpu-layers=99"),
        }))
    }

    /// Antwortet nach Bruchteilen einer Sekunde mit erfundenen, leicht
    /// schwankenden Werten.
    fn generate(
        &self,
        request: &GenerateRequest<'_>,
        progress: &mut OnProgress<'_>,
    ) -> Result<Option<Sample>, BackendError> {
        const STEPS: u32 = 8;
        let started = Instant::now();
        for step in 1..=STEPS {
            if !progress(request.max_tokens * step / STEPS) {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(40));
        }
        let jitter = f64::from(started.elapsed().subsec_micros() % 100) / 100.0;
        let rate = PREDICTED_TOKENS_PER_SECOND + jitter;
        let prompt_tokens = request.prompt.len() as u64 / 4 + 1;
        let first_token = prompt_tokens as f64 / PROMPT_TOKENS_PER_SECOND;
        // Bei der Richtigkeitsprüfung meist die Lösung, damit alles vorkommt.
        let variant = (request.prompt.len() as u32 + request.seed) % 9;
        let task = check_prompts()
            .into_iter()
            .find(|task| request.prompt.starts_with(&task.text));
        let answer = match task.and_then(|task| task.solution) {
            Some(_) if variant == 1 => "Ich prüfe das noch einmal. ".repeat(20),
            Some(solution) if variant != 0 => solution.example(),
            _ => "Simulierte Antwort".to_owned(),
        };
        Ok(Some(Sample {
            prompt_tokens,
            prompt_per_second: Some(PROMPT_TOKENS_PER_SECOND + jitter * 10.0),
            predicted_tokens: u64::from(request.max_tokens),
            predicted_per_second: Some(rate),
            first_token_seconds: Some(first_token),
            total_seconds: first_token + f64::from(request.max_tokens) / rate,
            drafted: None,
            build: "Simulation".to_owned(),
            answer,
            thinking: "Simulierte Überlegungen".to_owned(),
            cut: variant == 1,
        }))
    }
}

impl TelemetryBackend for SimulatedRouter {
    fn fetch_inventory(&self) -> Result<Vec<InventoryModel>, BackendError> {
        let args = format!("--ctx-size {SIMULATED_CONTEXT} --flash-attn on --n-gpu-layers 99");
        let args: Vec<String> = args.split(' ').map(str::to_owned).collect();
        let models = self.fetch_snapshot()?.models.into_iter();
        Ok(models
            .map(|entry| InventoryModel {
                entry,
                args: args.clone(),
            })
            .collect())
    }

    fn fetch_router_metrics(&self, model_id: &str) -> Result<RouterMetrics, BackendError> {
        let mut state = self.lock();
        state.advance(Instant::now());
        let model = state
            .models
            .iter()
            .find(|model| model.spec.id == model_id)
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
            .find(|model| model.spec.id == model_id)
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
