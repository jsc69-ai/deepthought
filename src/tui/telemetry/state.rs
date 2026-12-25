//! Zustand, Verlauf und Durchsatz der Telemetrie.

use super::*;
use crate::telemetry::SlotTelemetry;

/// Fortschritt der gerade arbeitenden Slots. llama.cpp zählt erzeugte Token in
/// `/metrics` erst am Ende einer Antwort; nur die Slots zeigen sie laufend.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::tui) struct SlotProgress {
    observed_at: Instant,
    /// Slot-ID, gelesene Prompt-Token, erzeugte Token.
    busy: Vec<(u64, u64, u64)>,
}

impl SlotProgress {
    /// `None`, wenn Anfragen laufen, ihre Slots aber nicht lesbar sind.
    fn new(
        metrics: &RouterMetrics,
        slots: &Result<Vec<SlotTelemetry>, String>,
        observed_at: Instant,
    ) -> Option<Self> {
        let busy = match slots {
            Ok(slots) => slots
                .iter()
                .filter(|slot| slot.is_processing)
                .map(|slot| {
                    let prompt = slot.n_prompt_tokens_processed.unwrap_or(0);
                    (slot.id, prompt, slot.n_decoded.unwrap_or(0))
                })
                .collect(),
            Err(_) if metrics.requests_processing == Some(0) => Vec::new(),
            Err(_) => return None,
        };
        Some(Self { observed_at, busy })
    }

    /// Prompt- und Generierungsdurchsatz seit `previous`; `None` ohne neue Token.
    fn rates_since(&self, previous: &Self) -> (Option<f64>, Option<f64>) {
        let seconds = self
            .observed_at
            .saturating_duration_since(previous.observed_at)
            .as_secs_f64();
        // Ein kleinerer Stand als zuvor gehört zu einer neuen Anfrage.
        let new = |now: u64, before: u64| if now < before { now } else { now - before };
        let (mut prompt, mut generated) = (0, 0);
        for &(id, prompt_now, generated_now) in &self.busy {
            let (_, prompt_before, generated_before) = previous
                .busy
                .iter()
                .copied()
                .find(|slot| slot.0 == id)
                .unwrap_or_default();
            prompt += new(prompt_now, prompt_before);
            generated += new(generated_now, generated_before);
        }
        let rate = |tokens: u64| (tokens > 0 && seconds > 0.0).then(|| tokens as f64 / seconds);
        (rate(prompt), rate(generated))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(in crate::tui) struct ThroughputCounters {
    pub(in crate::tui) prompt_tokens: Option<u64>,
    pub(in crate::tui) prompt_seconds: Option<f64>,
    pub(in crate::tui) predicted_tokens: Option<u64>,
    pub(in crate::tui) predicted_seconds: Option<f64>,
}

impl ThroughputCounters {
    pub(in crate::tui) fn from_metrics(metrics: &RouterMetrics) -> Self {
        Self {
            prompt_tokens: metrics.prompt_tokens_total,
            prompt_seconds: metrics.prompt_seconds_total,
            predicted_tokens: metrics.predicted_tokens_total,
            predicted_seconds: metrics.predicted_seconds_total,
        }
    }
}

pub(in crate::tui) fn interval_tokens_per_second(
    previous_tokens: Option<u64>,
    previous_seconds: Option<f64>,
    tokens: Option<u64>,
    seconds: Option<f64>,
) -> Option<f64> {
    let (Some(previous_tokens), Some(previous_seconds), Some(tokens), Some(seconds)) =
        (previous_tokens, previous_seconds, tokens, seconds)
    else {
        return None;
    };
    if tokens < previous_tokens || seconds < previous_seconds {
        return None;
    }
    let seconds_delta = seconds - previous_seconds;
    if !seconds_delta.is_finite() || seconds_delta <= 0.0 {
        return None;
    }
    let tokens_delta = tokens - previous_tokens;
    Some(tokens_delta as f64 / seconds_delta).filter(|value| value.is_finite())
}

pub(in crate::tui) fn normalized_percent(value: Option<f64>) -> Option<u64> {
    value
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0).round() as u64)
}

pub(in crate::tui) fn push_telemetry_history(history: &mut Vec<Option<u64>>, value: Option<u64>) {
    if history.len() >= TELEMETRY_HISTORY_LEN {
        history.remove(0);
    }
    history.push(value);
}

impl TuiState {
    pub(in crate::tui) fn open_telemetry(&mut self) {
        self.view = ActiveView::Telemetry;
        // Der letzten Momentaufnahme fehlen die Slots; der Verlauf gilt weiter.
        self.telemetry = None;
        self.telemetry_error = None;
        self.discard_running_telemetry();
    }

    pub(in crate::tui) fn show_main(&mut self) {
        self.view = ActiveView::Main;
        self.discard_running_telemetry();
    }

    /// Verwirft das Ergebnis einer noch laufenden Abfrage der vorigen Ansicht.
    fn discard_running_telemetry(&mut self) {
        self.telemetry_refreshing = false;
        self.telemetry_seq = self.telemetry_seq.wrapping_add(1);
    }

    pub(in crate::tui) fn telemetry_scope(&self) -> TelemetryScope {
        if self.bench.measuring() {
            TelemetryScope::HostOnly
        } else if self.telemetry_open() {
            TelemetryScope::Full
        } else {
            TelemetryScope::SlotsWhileBusy
        }
    }

    /// Hauptfenster und Telemetrie-Ansicht zeigen laufend Messwerte.
    pub(in crate::tui) fn telemetry_visible(&self) -> bool {
        matches!(self.view, ActiveView::Main | ActiveView::Telemetry)
    }

    pub(in crate::tui) fn begin_telemetry_refresh(&mut self) -> Option<u64> {
        if !self.telemetry_visible() || self.telemetry_refreshing || self.active_operation.is_some()
        {
            return None;
        }
        self.telemetry_seq = self.telemetry_seq.wrapping_add(1);
        self.telemetry_refreshing = true;
        Some(self.telemetry_seq)
    }

    pub(in crate::tui) fn fail_telemetry_start(&mut self, message: String) {
        self.telemetry_refreshing = false;
        self.telemetry_error = Some(message);
    }

    pub(in crate::tui) fn apply_telemetry_result(
        &mut self,
        seq: u64,
        result: Result<TelemetrySnapshot, BackendError>,
    ) {
        if !self.telemetry_refreshing || seq != self.telemetry_seq {
            return;
        }
        self.telemetry_refreshing = false;
        match result {
            Ok(snapshot) => {
                self.record_telemetry_history(&snapshot, Instant::now());
                self.telemetry = Some(snapshot);
                self.telemetry_error = None;
            }
            Err(error) => {
                self.telemetry_error = Some(error.to_string());
                self.telemetry_prev_throughput = None;
                self.telemetry_prev_slots = None;
            }
        }
    }

    pub(in crate::tui) fn record_telemetry_history(
        &mut self,
        snapshot: &TelemetrySnapshot,
        observed_at: Instant,
    ) {
        let cpu = normalized_percent(snapshot.host.cpu_percent);
        let gpu = normalized_percent(
            snapshot
                .host
                .gpu
                .as_ref()
                .and_then(|gpu| gpu.utilization_percent),
        );
        let (prompt, generation) = match &snapshot.model {
            ModelTelemetry::Model {
                metrics: Ok(metrics),
                slots,
                ..
            } => {
                let progress = SlotProgress::new(metrics, slots, observed_at);
                let (live_prompt, live_generation) = progress
                    .as_ref()
                    .zip(self.telemetry_prev_slots.as_ref())
                    .map_or((None, None), |(now, before)| now.rates_since(before));
                self.telemetry_prev_slots = progress;
                let current = ThroughputCounters::from_metrics(metrics);
                let previous = self.telemetry_prev_throughput;
                let prompt = previous
                    .and_then(|previous| {
                        interval_tokens_per_second(
                            previous.prompt_tokens,
                            previous.prompt_seconds,
                            current.prompt_tokens,
                            current.prompt_seconds,
                        )
                    })
                    // Der Zähler misst reine Rechenzeit und ist damit genauer.
                    .or(live_prompt)
                    .map(|value| value.round() as u64);
                // Der Zähler springt erst am Ende einer Antwort weiter.
                let generation = live_generation
                    .or_else(|| {
                        previous.and_then(|previous| {
                            interval_tokens_per_second(
                                previous.predicted_tokens,
                                previous.predicted_seconds,
                                current.predicted_tokens,
                                current.predicted_seconds,
                            )
                        })
                    })
                    .map(|value| value.round() as u64);
                self.telemetry_prev_throughput = Some(current);
                (prompt, generation)
            }
            _ => {
                self.telemetry_prev_throughput = None;
                self.telemetry_prev_slots = None;
                (None, None)
            }
        };
        push_telemetry_history(&mut self.telemetry_cpu_history, cpu);
        push_telemetry_history(&mut self.telemetry_gpu_history, gpu);
        push_telemetry_history(&mut self.telemetry_prompt_history, prompt);
        push_telemetry_history(&mut self.telemetry_gen_history, generation);
    }
}
