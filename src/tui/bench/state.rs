//! Zustand der Benchmark-Ansicht und Verarbeitung der Worker-Ergebnisse.

use super::*;
use crate::bench::{RESULT_FILE, save_results, standard_prompts};

pub(super) const TOKEN_STEPS: [u32; 6] = [64, 128, 256, 512, 1024, 2048];
pub(super) const MAX_RUNS: u32 = 20;

pub(super) struct BenchTest {
    pub(super) prompt: BenchPrompt,
    pub(super) enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BenchFocus {
    Tests,
    Results,
}

/// Dialog vor dem Start; das Modell ist frisch vom Router gemeldet.
pub(super) struct StartDialog {
    pub(super) model: RunningModel,
    /// Ergebnisse, die dieser Lauf ersetzen würde.
    pub(super) replaces: usize,
}

pub(super) struct BenchRun {
    pub(super) plan: BenchPlan,
    pub(super) cancel: Arc<AtomicBool>,
    /// Laufender Test und Durchlauf; `None` während des Warmlaufs.
    pub(super) current: Option<(usize, u32)>,
    pub(super) tokens: u32,
    /// Ende des Warmlaufs; Grundlage der Restzeit.
    measuring_since: Option<Instant>,
    pub(super) results: Vec<Option<Result<ResultRow, String>>>,
}

impl BenchRun {
    /// Erledigter Anteil der gemessenen Durchläufe.
    pub(super) fn ratio(&self) -> f64 {
        let Some((test, run)) = self.current else {
            return 0.0;
        };
        let runs = f64::from(self.plan.runs);
        let done = if self.results.get(test).is_some_and(Option::is_some) {
            runs
        } else {
            let part = f64::from(self.tokens) / f64::from(self.plan.max_tokens.max(1));
            f64::from(run) + part.min(1.0)
        };
        (test as f64 * runs + done) / (self.plan.prompts.len() as f64 * runs)
    }

    /// Geschätzte Restzeit, sobald ein Durchlauf fertig ist.
    pub(super) fn remaining(&self) -> Option<Duration> {
        let one_run = 1.0 / (self.plan.prompts.len() as f64 * f64::from(self.plan.runs));
        let ratio = self.ratio();
        if ratio < one_run {
            return None;
        }
        let elapsed = self.measuring_since?.elapsed().as_secs_f64();
        Some(Duration::from_secs_f64(elapsed * (1.0 - ratio) / ratio))
    }
}

/// Ergebnisse eines abgebrochenen Laufs oder eines gescheiterten Speicherns.
pub(super) struct UnsavedResults {
    pub(super) rows: Vec<ResultRow>,
    pub(super) reason: String,
}

pub(in crate::tui) struct BenchState {
    pub(in crate::tui) dir: Option<PathBuf>,
    pub(super) tests: Vec<BenchTest>,
    pub(super) tests_table: TableState,
    pub(super) focus: BenchFocus,
    pub(super) runs: u32,
    pub(super) max_tokens: u32,
    /// Neueste zuerst.
    pub(super) results: Vec<ResultRow>,
    pub(super) results_table: TableState,
    pub(super) dragging: bool,
    /// Ein kurzer Worker läuft, dessen Ergebnis gleich da ist.
    pub(in crate::tui) waiting: bool,
    /// Bleibt für den nächsten Lauf stehen.
    pub(super) comment: String,
    pub(super) start: Option<StartDialog>,
    pub(super) run: Option<BenchRun>,
    pub(super) unsaved: Option<UnsavedResults>,
    pub(super) notice: Option<Notice>,
}

impl BenchState {
    pub(in crate::tui) fn new() -> Self {
        Self {
            dir: None,
            tests: standard_prompts()
                .into_iter()
                .map(|prompt| BenchTest {
                    prompt,
                    enabled: true,
                })
                .collect(),
            tests_table: TableState::new().with_selected(0),
            focus: BenchFocus::Tests,
            runs: 3,
            max_tokens: 256,
            results: Vec::new(),
            results_table: TableState::new(),
            dragging: false,
            waiting: false,
            comment: String::new(),
            start: None,
            run: None,
            unsaved: None,
            notice: None,
        }
    }

    /// Ein Benchmark läuft: kein Beenden, kein Neueinlesen, keine Abfragen.
    pub(in crate::tui) fn busy(&self) -> bool {
        self.run.is_some()
    }

    pub(in crate::tui) fn fail(&mut self, message: String) {
        self.waiting = false;
        self.notice = Some(Notice::error(message));
    }

    pub(super) fn enabled_prompts(&self) -> Vec<BenchPrompt> {
        self.tests
            .iter()
            .filter(|test| test.enabled)
            .map(|test| test.prompt.clone())
            .collect()
    }

    pub(super) fn selected_test(&self) -> Option<&BenchTest> {
        self.tests.get(self.tests_table.selected()?)
    }

    pub(super) fn selected_result(&self) -> Option<&ResultRow> {
        self.results.get(self.results_table.selected()?)
    }

    pub(super) fn toggle_test(&mut self, index: usize) {
        if self.busy() {
            return;
        }
        if let Some(test) = self.tests.get_mut(index) {
            test.enabled = !test.enabled;
        }
    }

    /// Alle an; sind schon alle an, alle aus.
    pub(super) fn toggle_all(&mut self) {
        if self.busy() {
            return;
        }
        let enable = self.tests.iter().any(|test| !test.enabled);
        for test in &mut self.tests {
            test.enabled = enable;
        }
    }

    pub(super) fn change_runs(&mut self, delta: i32) {
        if !self.busy() {
            self.runs = self.runs.saturating_add_signed(delta).clamp(1, MAX_RUNS);
        }
    }

    pub(super) fn change_tokens(&mut self, delta: isize) {
        if self.busy() {
            return;
        }
        let index = TOKEN_STEPS
            .iter()
            .position(|step| *step == self.max_tokens)
            .unwrap_or(0);
        self.max_tokens = TOKEN_STEPS[index
            .saturating_add_signed(delta)
            .min(TOKEN_STEPS.len() - 1)];
    }

    fn set_results(&mut self, mut results: Vec<ResultRow>) {
        // Stabil: Die Tests eines Laufs behalten ihre Reihenfolge.
        results.sort_by(|a, b| b.date.cmp(&a.date));
        let selected = (!results.is_empty()).then_some(0);
        self.results = results;
        self.results_table = TableState::new().with_selected(selected);
    }
}

impl TuiState {
    pub(in crate::tui) fn open_bench(&mut self) -> UiAction {
        self.view = ActiveView::Bench;
        self.bench.notice = None;
        self.bench.waiting = true;
        UiAction::BenchLoad
    }

    pub(in crate::tui) fn apply_bench_files(&mut self, files: BenchFiles) {
        let bench = &mut self.bench;
        bench.waiting = false;
        let disabled: Vec<String> = bench
            .tests
            .iter()
            .filter(|test| !test.enabled)
            .map(|test| test.prompt.name.clone())
            .collect();
        bench.tests.retain(|test| !test.prompt.custom);
        bench.tests.extend(files.prompts.into_iter().map(|prompt| {
            let enabled = !disabled.contains(&prompt.name);
            BenchTest { prompt, enabled }
        }));
        let last = bench.tests.len() - 1;
        let selected = bench.tests_table.selected().unwrap_or(0).min(last);
        bench.tests_table.select(Some(selected));
        let mut problems = files.problems;
        match files.results {
            Ok(results) => bench.set_results(results),
            Err(message) => problems.push(message),
        }
        if !problems.is_empty() {
            bench.notice = Some(Notice::error(problems.join("  ")));
        }
    }

    /// Fragt den Router nach dem Modell; danach öffnet sich der Startdialog.
    pub(super) fn request_bench(&mut self) -> UiAction {
        let bench = &mut self.bench;
        if bench.busy() || bench.waiting {
            return UiAction::None;
        }
        if !bench.tests.iter().any(|test| test.enabled) {
            bench.fail("Kein Test ausgewählt.".to_owned());
            return UiAction::None;
        }
        bench.notice = None;
        bench.waiting = true;
        UiAction::BenchPrepare
    }

    pub(in crate::tui) fn apply_bench_prepared(
        &mut self,
        result: Result<Option<RunningModel>, String>,
    ) {
        self.bench.waiting = false;
        if self.view != ActiveView::Bench || self.bench.busy() {
            return;
        }
        match result {
            Ok(Some(model)) => {
                self.bench.start = Some(StartDialog { model, replaces: 0 });
                self.count_replaced();
            }
            Ok(None) => self
                .bench
                .fail("Kein Modell geladen. Zuerst im Hauptfenster eines laden.".to_owned()),
            Err(message) => self.bench.fail(message),
        }
    }

    pub(super) fn count_replaced(&mut self) {
        let bench = &mut self.bench;
        let comment = bench.comment.trim();
        let Some(dialog) = &mut bench.start else {
            return;
        };
        let runs_again = |row: &&ResultRow| {
            row.has_key(&dialog.model.id, &dialog.model.settings, comment)
                && bench
                    .tests
                    .iter()
                    .any(|test| test.enabled && test.prompt.name == row.test)
        };
        dialog.replaces = bench.results.iter().filter(runs_again).count();
    }

    pub(super) fn confirm_bench(&mut self) -> UiAction {
        let Some(dialog) = self.bench.start.take() else {
            return UiAction::None;
        };
        UiAction::StartBench(BenchPlan {
            model: dialog.model,
            comment: self.bench.comment.trim().to_owned(),
            prompts: self.bench.enabled_prompts(),
            runs: self.bench.runs,
            max_tokens: self.bench.max_tokens,
        })
    }

    pub(in crate::tui) fn begin_bench(&mut self, plan: BenchPlan, cancel: Arc<AtomicBool>) {
        self.bench.notice = None;
        self.bench.run = Some(BenchRun {
            results: vec![None; plan.prompts.len()],
            plan,
            cancel,
            current: None,
            tokens: 0,
            measuring_since: None,
        });
    }

    pub(super) fn cancel_bench(&mut self) {
        if let Some(run) = &self.bench.run {
            run.cancel.store(true, Ordering::Relaxed);
        }
    }

    pub(in crate::tui) fn apply_bench_event(&mut self, event: BenchEvent) {
        let Some(run) = &mut self.bench.run else {
            return;
        };
        match event {
            BenchEvent::WarmUp => run.current = None,
            BenchEvent::Run { test, run: number } => {
                run.current = Some((test, number));
                run.tokens = 0;
                run.measuring_since.get_or_insert_with(Instant::now);
            }
            BenchEvent::Tokens(tokens) => run.tokens = tokens,
            BenchEvent::TestDone { test, result } => {
                run.current = Some((test, run.plan.runs - 1));
                if let Some(slot) = run.results.get_mut(test) {
                    *slot = Some(*result);
                }
            }
        }
    }

    pub(in crate::tui) fn finish_bench(&mut self, result: Result<bool, String>) {
        let Some(run) = self.bench.run.take() else {
            return;
        };
        let mut rows = Vec::new();
        let mut failed = Vec::new();
        for (prompt, result) in run.plan.prompts.iter().zip(run.results) {
            match result {
                Some(Ok(row)) => rows.push(row),
                Some(Err(message)) => failed.push(format!("{}: {message}", prompt.name)),
                None => {}
            }
        }
        let reason = match result {
            Ok(true) => {
                if !rows.is_empty() {
                    self.save_bench(rows);
                }
                if !failed.is_empty() {
                    self.bench
                        .fail(format!("Fehlgeschlagen: {}", failed.join("  ")));
                }
                return;
            }
            Ok(false) => "Benchmark abgebrochen.".to_owned(),
            Err(message) => format!("Benchmark gescheitert: {message}"),
        };
        if rows.is_empty() {
            self.bench.fail(format!("{reason} Nichts gespeichert."));
        } else {
            self.bench.unsaved = Some(UnsavedResults { rows, reason });
        }
    }

    pub(in crate::tui) fn save_bench(&mut self, rows: Vec<ResultRow>) {
        let saved = match &self.bench.dir {
            Some(dir) => save_results(dir, &rows),
            None => Err("Kein Ordner bekannt.".to_owned()),
        };
        match saved {
            Ok(all) => {
                let count = rows.len();
                self.bench.set_results(all);
                let text = format!("{count} Ergebnisse in {RESULT_FILE} gespeichert.");
                self.bench.notice = Some(Notice::success(self.mode.file_change_notice(text)));
            }
            Err(message) => {
                self.bench.unsaved = Some(UnsavedResults {
                    rows,
                    reason: format!("Speichern fehlgeschlagen: {message}"),
                });
            }
        }
    }
}
