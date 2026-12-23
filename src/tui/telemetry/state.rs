//! Zustand, Verlauf und Durchsatz der Telemetrie.

use super::*;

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
        self.telemetry = None;
        self.telemetry_error = None;
        self.telemetry_cpu_history.clear();
        self.telemetry_gpu_history.clear();
        self.telemetry_prompt_history.clear();
        self.telemetry_gen_history.clear();
        self.telemetry_prev_throughput = None;
    }

    pub(in crate::tui) fn close_telemetry(&mut self) {
        self.view = ActiveView::Main;
        self.telemetry_refreshing = false;
        self.telemetry_seq = self.telemetry_seq.wrapping_add(1);
        self.telemetry_prev_throughput = None;
    }

    pub(in crate::tui) fn begin_telemetry_refresh(&mut self) -> Option<u64> {
        if !self.telemetry_open() || self.telemetry_refreshing || self.active_operation.is_some() {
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
                self.record_telemetry_history(&snapshot);
                self.telemetry = Some(snapshot);
                self.telemetry_error = None;
            }
            Err(error) => {
                self.telemetry_error = Some(error.to_string());
                self.telemetry_prev_throughput = None;
            }
        }
    }

    pub(in crate::tui) fn record_telemetry_history(&mut self, snapshot: &TelemetrySnapshot) {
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
                ..
            } => {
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
                    .filter(|value| value.is_finite())
                    .map(|value| value.max(0.0).round() as u64);
                let generation = previous
                    .and_then(|previous| {
                        interval_tokens_per_second(
                            previous.predicted_tokens,
                            previous.predicted_seconds,
                            current.predicted_tokens,
                            current.predicted_seconds,
                        )
                    })
                    .filter(|value| value.is_finite())
                    .map(|value| value.max(0.0).round() as u64);
                self.telemetry_prev_throughput = Some(current);
                (prompt, generation)
            }
            _ => {
                self.telemetry_prev_throughput = None;
                (None, None)
            }
        };
        push_telemetry_history(&mut self.telemetry_cpu_history, cpu);
        push_telemetry_history(&mut self.telemetry_gpu_history, gpu);
        push_telemetry_history(&mut self.telemetry_prompt_history, prompt);
        push_telemetry_history(&mut self.telemetry_gen_history, generation);
    }
}
