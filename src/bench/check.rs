//! Ablauf und Ergebnis der Richtigkeitsprüfung.
//!
//! Die Antworttexte bleiben im Speicher und stehen nicht in der Ergebnisdatei.

use std::sync::atomic::AtomicBool;

use super::run::{Runner, ensure_unchanged, is_prompt_error, local_time};
use super::store::{parse_stat, stat_fields};
use super::{BASE_SEED, BenchBackend, BenchEvent, BenchPlan, Disturbed, Reply};
use super::{Stat, StoredRow, TestResult, Verdict};
use crate::telemetry::TelemetryBackend;

pub const CHECK_FILE: &str = "richtigkeit.csv";

/// Zahl der Antworten je Bewertung.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    pub correct: u64,
    pub wrong: u64,
    pub cut: u64,
}

impl Tally {
    pub fn total(&self) -> u64 {
        self.correct + self.wrong + self.cut
    }

    pub fn add(&mut self, other: Self) {
        self.correct += other.correct;
        self.wrong += other.wrong;
        self.cut += other.cut;
    }

    pub fn summary(&self) -> String {
        format!(
            "{} von {} richtig, {} falsch, {} abgeschnitten",
            self.correct,
            self.total(),
            self.wrong,
            self.cut
        )
    }

    pub fn count(&mut self, verdict: Verdict) {
        match verdict {
            Verdict::Correct => self.correct += 1,
            Verdict::Wrong => self.wrong += 1,
            Verdict::Cut => self.cut += 1,
        }
    }
}

/// Ergebnis einer ganzen Prüfung.
#[derive(Debug, Clone, PartialEq)]
pub struct CheckRow {
    pub model: String,
    pub settings: String,
    pub comment: String,
    pub date: String,
    pub build: String,
    pub tasks: u64,
    pub runs: u64,
    pub max_tokens: u64,
    pub tally: Tally,
    /// Namen der Aufgaben mit mindestens einer falschen Antwort.
    pub wrong_tasks: String,
    pub cut_tasks: String,
    /// Token/s über alle gezählten Antworten; fehlt in älteren Dateien.
    pub generation: Option<Stat>,
    pub prompt: Option<Stat>,
    pub disturbed: Disturbed,
}

impl CheckRow {
    pub fn has_key(&self, model: &str, settings: &str, comment: &str) -> bool {
        self.model == model && self.settings == settings && self.comment == comment
    }
}

impl StoredRow for CheckRow {
    const FILE: &'static str = CHECK_FILE;
    const HEADER: &'static [&'static str] = &[
        "Modell",
        "Einstellungen",
        "Kommentar",
        "Datum",
        "llama.cpp",
        "Aufgaben",
        "Durchläufe",
        "Antwortlänge max.",
        "Richtig",
        "Falsch",
        "Abgeschnitten",
        "Falsche Aufgaben",
        "Abgeschnittene Aufgaben",
        "Erzeugen Token/s",
        "Erzeugen Streuung",
        "Einlesen Token/s",
        "Einlesen Streuung",
        "Gestört",
    ];
    const ADDED: usize = 5;

    fn replaces(&self, old: &Self) -> bool {
        old.has_key(&self.model, &self.settings, &self.comment)
    }

    fn fields(&self) -> Vec<String> {
        let [generation, generation_deviation] = stat_fields(self.generation);
        let [prompt, prompt_deviation] = stat_fields(self.prompt);
        vec![
            self.model.clone(),
            self.settings.clone(),
            self.comment.clone(),
            self.date.clone(),
            self.build.clone(),
            self.tasks.to_string(),
            self.runs.to_string(),
            self.max_tokens.to_string(),
            self.tally.correct.to_string(),
            self.tally.wrong.to_string(),
            self.tally.cut.to_string(),
            self.wrong_tasks.clone(),
            self.cut_tasks.clone(),
            generation,
            generation_deviation,
            prompt,
            prompt_deviation,
            self.disturbed.field(),
        ]
    }

    fn from_fields(fields: &[String]) -> Option<Self> {
        let count = |index: usize| fields[index].trim().parse::<u64>().ok();
        Some(Self {
            model: fields[0].clone(),
            settings: fields[1].clone(),
            comment: fields[2].clone(),
            date: fields[3].clone(),
            build: fields[4].clone(),
            tasks: count(5)?,
            runs: count(6)?,
            max_tokens: count(7)?,
            tally: Tally {
                correct: count(8)?,
                wrong: count(9)?,
                cut: count(10)?,
            },
            wrong_tasks: fields[11].clone(),
            cut_tasks: fields[12].clone(),
            generation: parse_stat(&fields[13], &fields[14])?,
            prompt: parse_stat(&fields[15], &fields[16])?,
            disturbed: Disturbed::parse(&fields[17]),
        })
    }
}

/// Stellt alle Aufgaben; `Ok(false)` nach einem Abbruch. Das Gesamtergebnis
/// kommt zum Schluss als [`BenchEvent::Checked`], also nur nach vollem Lauf.
pub fn run_check<B: BenchBackend + TelemetryBackend + ?Sized>(
    backend: &B,
    plan: &BenchPlan,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(BenchEvent),
) -> Result<bool, String> {
    if plan.prompts.is_empty() {
        return Err("Keine Aufgabe ausgewählt.".to_owned());
    }
    let mut row = CheckRow {
        model: plan.model.id.clone(),
        settings: plan.model.settings.clone(),
        comment: plan.comment.clone(),
        date: local_time(),
        build: String::new(),
        tasks: 0,
        runs: u64::from(plan.runs),
        max_tokens: u64::from(plan.max_tokens),
        tally: Tally::default(),
        wrong_tasks: String::new(),
        cut_tasks: String::new(),
        generation: None,
        prompt: None,
        disturbed: Disturbed::No,
    };
    let runner = Runner {
        backend,
        plan,
        cancel,
    };
    let (mut generation, mut reading) = (Vec::new(), Vec::new());
    for (test, prompt) in plan.prompts.iter().enumerate() {
        ensure_unchanged(backend, plan)?;
        let Some(solution) = &prompt.solution else {
            return Err(format!("{}: keine Lösung bekannt.", prompt.name));
        };
        let text = solution.request(&prompt.text);
        let mut tally = Tally::default();
        let mut samples = Vec::new();
        let mut disturbed = Disturbed::No;
        let mut failure = None;
        for run in 0..plan.runs {
            progress(BenchEvent::Run { test, run });
            // Mit gleichem Startwert wären weitere Läufe nur Wiederholungen.
            match runner.measure(&text, BASE_SEED + run, progress) {
                Ok(None) => return Ok(false),
                Ok(Some((sample, busy))) => {
                    disturbed = disturbed.max(busy);
                    samples.push((sample.predicted_per_second, sample.prompt_per_second));
                    let reply = Reply::judge(solution, &prompt.text, &sample, plan.max_tokens);
                    tally.count(reply.verdict);
                    progress(BenchEvent::Replied { test, reply });
                    row.build = sample.build;
                }
                Err(error) if is_prompt_error(&error) => {
                    failure = Some(error.to_string());
                    break;
                }
                Err(error) => return Err(format!("{}: {error}", prompt.name)),
            }
        }
        let result = match failure {
            Some(message) => Err(message),
            None => {
                row.tasks += 1;
                row.tally.add(tally);
                row.disturbed = row.disturbed.max(disturbed);
                generation.extend(samples.iter().filter_map(|sample| sample.0));
                reading.extend(samples.iter().filter_map(|sample| sample.1));
                for (count, names) in [
                    (tally.wrong, &mut row.wrong_tasks),
                    (tally.cut, &mut row.cut_tasks),
                ] {
                    if count > 0 {
                        if !names.is_empty() {
                            names.push_str(", ");
                        }
                        names.push_str(&prompt.name);
                    }
                }
                Ok(TestResult::Check(tally))
            }
        };
        progress(BenchEvent::TestDone { test, result });
    }
    ensure_unchanged(backend, plan)?;
    row.generation = Stat::of(&generation);
    row.prompt = Stat::of(&reading);
    if row.tasks > 0 {
        progress(BenchEvent::Checked(Box::new(row)));
    }
    Ok(true)
}
