//! Ablauf eines Benchmarks: Warmlauf, Wiederholungen, Mittelwerte.

use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::{
    BASE_SEED, BenchBackend, BenchPrompt, CheckRow, GenerateRequest, Reply, ResultRow,
    RunningModel, Sample, Stat, Tally,
};
use crate::app::BackendError;
use crate::telemetry::TelemetryBackend;

/// Abstand, in dem während einer Messung nach fremden Anfragen gesehen wird.
const BUSY_CHECK_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BenchKind {
    Speed,
    /// Richtigkeit der Antworten; Token/s werden nebenbei gemessen.
    Check,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchPlan {
    pub kind: BenchKind,
    pub model: RunningModel,
    pub comment: String,
    pub prompts: Vec<BenchPrompt>,
    pub runs: u32,
    pub max_tokens: u32,
}

/// Ergebnis eines einzelnen Tests.
#[derive(Debug, Clone, PartialEq)]
pub enum TestResult {
    Speed(Box<ResultRow>),
    Check(Tally),
}

#[derive(Debug, Clone, PartialEq)]
pub enum BenchEvent {
    WarmUp,
    /// Beide Zähler beginnen bei 0.
    Run {
        test: usize,
        run: u32,
    },
    Tokens(u32),
    TestDone {
        test: usize,
        result: Result<TestResult, String>,
    },
    /// Eine bewertete Antwort der Richtigkeitsprüfung.
    Replied {
        test: usize,
        reply: Reply,
    },
    /// Gesamtergebnis einer Richtigkeitsprüfung.
    Checked(Box<CheckRow>),
}

/// Ob andere Anfragen die Messung gestört haben.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Disturbed {
    No,
    /// Ohne `/metrics` nicht feststellbar.
    Unknown,
    Yes,
}

/// Führt den Plan aus; `Ok(false)` nach einem Abbruch. Fertige Tests kommen
/// einzeln über `progress`, damit sie auch nach einem Fehler erhalten bleiben.
pub fn run_benchmark<B: BenchBackend + TelemetryBackend + ?Sized>(
    backend: &B,
    plan: &BenchPlan,
    vram: &mut dyn FnMut() -> Option<u64>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(BenchEvent),
) -> Result<bool, String> {
    let Some(first) = plan.prompts.first() else {
        return Err("Kein Test ausgewählt.".to_owned());
    };
    ensure_unchanged(backend, plan)?;
    // Eine Zeit für alle Tests, damit sie in der Tabelle zusammenbleiben.
    let date = local_time();
    let runner = Runner {
        backend,
        plan,
        cancel,
    };

    progress(BenchEvent::WarmUp);
    // Ein zu langer erster Prompt soll nicht alle anderen Tests verhindern.
    let warm_up = runner.measure(&first.text, BASE_SEED, progress);
    let mut skip_first = None;
    match warm_up {
        Ok(None) => return Ok(false),
        Ok(Some(_)) => {}
        Err(error) if is_prompt_error(&error) => skip_first = Some(error.to_string()),
        Err(error) => return Err(format!("Warmlauf: {error}")),
    }
    let vram_bytes = vram();

    for (test, prompt) in plan.prompts.iter().enumerate() {
        ensure_unchanged(backend, plan)?;
        let mut samples = Vec::new();
        let mut disturbed = Disturbed::No;
        let mut failure = skip_first.take();
        for run in 0..plan.runs {
            if failure.is_some() {
                break;
            }
            progress(BenchEvent::Run { test, run });
            match runner.measure(&prompt.text, BASE_SEED, progress) {
                Ok(None) => return Ok(false),
                Ok(Some((sample, busy))) => {
                    samples.push(sample);
                    disturbed = disturbed.max(busy);
                }
                Err(error) if is_prompt_error(&error) => failure = Some(error.to_string()),
                Err(error) => return Err(format!("{}: {error}", prompt.name)),
            }
        }
        let result = match failure {
            Some(message) => Err(message),
            None => Ok(TestResult::Speed(Box::new(ResultRow {
                date: date.clone(),
                ..result_row(plan, prompt, &samples, vram_bytes, disturbed)
            }))),
        };
        progress(BenchEvent::TestDone { test, result });
    }
    // Sonst gälten die Werte womöglich für andere Einstellungen.
    ensure_unchanged(backend, plan)?;
    Ok(true)
}

/// Der Server lehnt genau diese Eingabe ab, etwa weil sie zu lang ist.
pub(super) fn is_prompt_error(error: &BackendError) -> bool {
    matches!(
        error,
        BackendError::Http {
            status: 400 | 413,
            ..
        }
    )
}

pub(super) fn ensure_unchanged<B: BenchBackend + ?Sized>(
    backend: &B,
    plan: &BenchPlan,
) -> Result<(), String> {
    match backend.running_model().map_err(|error| error.to_string())? {
        Some(model) if model == plan.model => Ok(()),
        Some(model) if model.id == plan.model.id => {
            Err("Das Modell läuft inzwischen mit anderen Einstellungen.".to_owned())
        }
        _ => Err(format!("{} ist nicht mehr geladen.", plan.model.id)),
    }
}

pub(super) struct Runner<'a, B: ?Sized> {
    pub(super) backend: &'a B,
    pub(super) plan: &'a BenchPlan,
    pub(super) cancel: &'a AtomicBool,
}

impl<B: BenchBackend + TelemetryBackend + ?Sized> Runner<'_, B> {
    /// Stellt eine Anfrage und achtet dabei auf fremde; `Ok(None)` nach einem Abbruch.
    pub(super) fn measure(
        &self,
        prompt: &str,
        seed: u32,
        progress: &mut dyn FnMut(BenchEvent),
    ) -> Result<Option<(Sample, Disturbed)>, BackendError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(None);
        }
        let mut disturbed = self.busier_than(0);
        let request = GenerateRequest {
            model: &self.plan.model.id,
            prompt,
            max_tokens: self.plan.max_tokens,
            seed,
        };
        let mut last_check = Instant::now();
        let mut shown = 0;
        let sample = self.backend.generate(&request, &mut |tokens| {
            if tokens != shown {
                shown = tokens;
                progress(BenchEvent::Tokens(tokens));
            }
            if last_check.elapsed() >= BUSY_CHECK_INTERVAL {
                last_check = Instant::now();
                disturbed = disturbed.max(self.busier_than(1));
            }
            !self.cancel.load(Ordering::Relaxed)
        })?;
        Ok(sample.map(|sample| (sample, disturbed)))
    }

    /// Ob mehr als `own` Anfragen laufen oder warten.
    fn busier_than(&self, own: u64) -> Disturbed {
        match self.backend.fetch_router_metrics(&self.plan.model.id) {
            Ok(metrics) => match metrics.requests_processing {
                Some(running) if running + metrics.requests_deferred.unwrap_or(0) > own => {
                    Disturbed::Yes
                }
                Some(_) => Disturbed::No,
                None => Disturbed::Unknown,
            },
            Err(_) => Disturbed::Unknown,
        }
    }
}

fn result_row(
    plan: &BenchPlan,
    prompt: &BenchPrompt,
    samples: &[Sample],
    vram_bytes: Option<u64>,
    disturbed: Disturbed,
) -> ResultRow {
    let stat = |value: fn(&Sample) -> Option<f64>| {
        Stat::of(&samples.iter().filter_map(value).collect::<Vec<_>>())
    };
    let drafted = samples
        .iter()
        .filter_map(|sample| sample.drafted)
        .reduce(|sum, sample| (sum.0 + sample.0, sum.1 + sample.1));
    ResultRow {
        model: plan.model.id.clone(),
        settings: plan.model.settings.clone(),
        comment: plan.comment.clone(),
        test: prompt.name.clone(),
        date: String::new(),
        build: samples
            .last()
            .map(|sample| sample.build.clone())
            .unwrap_or_default(),
        runs: samples.len() as u64,
        max_tokens: u64::from(plan.max_tokens),
        generation: stat(|sample| sample.predicted_per_second),
        prompt: stat(|sample| sample.prompt_per_second),
        first_token: stat(|sample| sample.first_token_seconds).map(|stat| stat.mean),
        total: stat(|sample| Some(sample.total_seconds)).map(|stat| stat.mean),
        accepted_percent: drafted
            .map(|(drafted, accepted)| 100.0 * accepted as f64 / drafted as f64),
        vram_mib: vram_bytes.map(|bytes| bytes / (1024 * 1024)),
        prompt_tokens: samples.first().map_or(0, |sample| sample.prompt_tokens),
        predicted_tokens: stat(|sample| Some(sample.predicted_tokens as f64))
            .map_or(0, |stat| stat.mean.round() as u64),
        disturbed,
    }
}

/// Ortszeit als `JJJJ-MM-TT hh:mm`. Die Standardbibliothek kennt keine
/// Zeitzonen; dafür allein lohnt keine Abhängigkeit.
pub(super) fn local_time() -> String {
    Command::new("date")
        .arg("+%Y-%m-%d %H:%M")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned())
        .unwrap_or_default()
}
