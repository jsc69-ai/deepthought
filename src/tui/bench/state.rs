//! Zustand der Benchmark-Ansicht und Verarbeitung der Worker-Ergebnisse.

use super::*;
use crate::bench::{
    CHECK_FILE, RESULT_FILE, Reply, Tally, check_prompts, save_results, standard_prompts,
};

const SPEED_TOKENS: [u32; 6] = [64, 128, 256, 512, 1024, 2048];
/// Modelle mit Überlegungen brauchen Platz bis zur Lösung.
const CHECK_TOKENS: [u32; 5] = [512, 1024, 2048, 4096, 8192];
pub(super) const MAX_RUNS: u32 = 20;

pub(super) struct BenchTest {
    pub(super) prompt: BenchPrompt,
    pub(super) enabled: bool,
}

/// Tests und Einstellungen einer der beiden Arten.
pub(super) struct TestList {
    pub(super) tests: Vec<BenchTest>,
    pub(super) table: TableState,
    pub(super) runs: u32,
    pub(super) max_tokens: u32,
    token_steps: &'static [u32],
}

impl TestList {
    fn new(prompts: Vec<BenchPrompt>, runs: u32, tokens: u32, steps: &'static [u32]) -> Self {
        let test = |prompt| BenchTest {
            prompt,
            enabled: true,
        };
        Self {
            tests: prompts.into_iter().map(test).collect(),
            table: TableState::new().with_selected(0),
            runs,
            max_tokens: tokens,
            token_steps: steps,
        }
    }

    /// Ersetzt die eigenen Prompts; abgewählte bleiben abgewählt.
    fn set_custom(&mut self, prompts: impl Iterator<Item = BenchPrompt>) {
        let disabled: Vec<String> = self
            .tests
            .iter()
            .filter(|test| !test.enabled)
            .map(|test| test.prompt.name.clone())
            .collect();
        self.tests.retain(|test| !test.prompt.custom);
        self.tests.extend(prompts.map(|prompt| {
            let enabled = !disabled.contains(&prompt.name);
            BenchTest { prompt, enabled }
        }));
        let last = self.tests.len() - 1;
        let selected = self.table.selected().unwrap_or(0).min(last);
        self.table.select(Some(selected));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BenchFocus {
    Tests,
    /// Prompt oder Ausgabe.
    Text,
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
    pub(super) results: Vec<Option<Result<TestResult, String>>>,
    /// Gesamtergebnis einer Richtigkeitsprüfung.
    checked: Option<CheckRow>,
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

/// Fertige Zeilen für die Ergebnisdatei der jeweiligen Art.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::tui) enum FinishedRows {
    Speed(Vec<ResultRow>),
    Check(Box<CheckRow>),
}

/// Ergebnisse eines abgebrochenen Laufs oder eines gescheiterten Speicherns.
pub(super) struct UnsavedResults {
    pub(super) rows: FinishedRows,
    pub(super) reason: String,
}

pub(in crate::tui) struct BenchState {
    pub(in crate::tui) dir: Option<PathBuf>,
    pub(super) kind: BenchKind,
    pub(super) speed: TestList,
    pub(super) check: TestList,
    pub(super) focus: BenchFocus,
    /// Neueste zuerst.
    pub(super) results: Vec<ResultRow>,
    pub(super) results_table: TableState,
    /// Ergebnisse der Richtigkeitsprüfung, neueste zuerst.
    pub(super) checks: Vec<CheckRow>,
    pub(super) checks_table: TableState,
    /// Ausgaben der letzten Prüfung je Aufgabe, nur im Speicher.
    pub(super) replies: Vec<(String, Vec<Reply>)>,
    pub(super) panel: TextPanel,
    /// Bereich, dessen Scrollbalken gezogen wird.
    pub(super) dragging: Option<BenchFocus>,
    /// Ein kurzer Worker läuft, dessen Ergebnis gleich da ist.
    pub(in crate::tui) waiting: bool,
    /// Bleibt für den nächsten Lauf stehen.
    pub(super) comment: String,
    pub(super) start: Option<StartDialog>,
    pub(super) run: Option<BenchRun>,
    pub(super) unsaved: Option<UnsavedResults>,
    pub(super) notice: Option<Notice>,
    pub(super) filter: ResultFilter,
    pub(super) delete: Option<DeleteDialog>,
    /// Dateien wurden schon gelesen; danach nur noch mit `r`.
    loaded: bool,
}

impl BenchState {
    pub(in crate::tui) fn new() -> Self {
        Self {
            dir: None,
            kind: BenchKind::Speed,
            speed: TestList::new(standard_prompts(), 3, 256, &SPEED_TOKENS),
            check: TestList::new(check_prompts(), 1, 2048, &CHECK_TOKENS),
            focus: BenchFocus::Tests,
            results: Vec::new(),
            results_table: TableState::new(),
            checks: Vec::new(),
            checks_table: TableState::new(),
            replies: Vec::new(),
            panel: TextPanel::default(),
            dragging: None,
            waiting: false,
            comment: String::new(),
            start: None,
            run: None,
            unsaved: None,
            notice: None,
            filter: ResultFilter::new(),
            delete: None,
            loaded: false,
        }
    }

    /// Ein Benchmark läuft: kein Modellwechsel, kein Neueinlesen, Beenden nur mit Rückfrage.
    pub(in crate::tui) fn busy(&self) -> bool {
        self.run.is_some()
    }

    /// Eine Zeitmessung läuft; Anfragen an den Router könnten sie verfälschen.
    pub(in crate::tui) fn measuring(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|run| run.plan.kind == BenchKind::Speed)
    }

    pub(in crate::tui) fn dialog_open(&self) -> bool {
        self.start.is_some() || self.has_unsaved() || self.delete.is_some()
    }

    pub(in crate::tui) fn has_unsaved(&self) -> bool {
        self.unsaved.is_some()
    }

    #[cfg(test)]
    pub(in crate::tui) fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.run.as_ref().expect("laufender Benchmark").cancel)
    }

    /// Ziffern gehören zum Suchtext.
    pub(in crate::tui) fn typing(&self) -> bool {
        self.filter.typing
    }

    /// Beim Wechsel in einen anderen Tab.
    pub(in crate::tui) fn leave(&mut self) {
        self.dragging = None;
        self.filter.typing = false;
    }

    /// Fortschritt für die Tab-Leiste.
    pub(in crate::tui) fn badge(&self) -> Option<String> {
        let run = self.run.as_ref()?;
        let current = run.current.map_or(0, |(test, _)| test + 1);
        Some(format!("{current}/{}", run.plan.prompts.len()))
    }

    pub(in crate::tui) fn fail(&mut self, message: String) {
        self.waiting = false;
        self.notice = Some(Notice::error(message));
    }

    pub(super) fn list(&self) -> &TestList {
        match self.kind {
            BenchKind::Speed => &self.speed,
            BenchKind::Check => &self.check,
        }
    }

    pub(super) fn list_mut(&mut self) -> &mut TestList {
        match self.kind {
            BenchKind::Speed => &mut self.speed,
            BenchKind::Check => &mut self.check,
        }
    }

    /// Tabelle und Zeilenzahl eines Bereichs in der gewählten Art.
    pub(super) fn table_of(&mut self, focus: BenchFocus) -> (&mut TableState, usize) {
        match (focus, self.kind) {
            (BenchFocus::Tests, _) => {
                let list = self.list_mut();
                (&mut list.table, list.tests.len())
            }
            (BenchFocus::Results | BenchFocus::Text, BenchKind::Speed) => {
                (&mut self.results_table, self.filter.shown_count())
            }
            (BenchFocus::Results | BenchFocus::Text, BenchKind::Check) => {
                (&mut self.checks_table, self.filter.shown_count())
            }
        }
    }

    pub(super) fn focused_table(&mut self) -> (&mut TableState, usize) {
        self.table_of(self.focus)
    }

    /// Wechselt zwischen Geschwindigkeit und Richtigkeit.
    pub(super) fn switch_kind(&mut self) {
        if self.busy() || self.waiting {
            return;
        }
        self.notice = None;
        self.kind = match self.kind {
            BenchKind::Speed => BenchKind::Check,
            BenchKind::Check => BenchKind::Speed,
        };
        self.refilter();
    }

    pub(super) fn enabled_prompts(&self) -> Vec<BenchPrompt> {
        self.list()
            .tests
            .iter()
            .filter(|test| test.enabled)
            .map(|test| test.prompt.clone())
            .collect()
    }

    pub(super) fn selected_test(&self) -> Option<&BenchTest> {
        let list = self.list();
        list.tests.get(list.table.selected()?)
    }

    pub(super) fn selected_result(&self) -> Option<&ResultRow> {
        let shown = self.shown_results();
        shown.get(self.results_table.selected()?).copied()
    }

    pub(super) fn toggle_test(&mut self, index: usize) {
        if self.busy() {
            return;
        }
        if let Some(test) = self.list_mut().tests.get_mut(index) {
            test.enabled = !test.enabled;
        }
    }

    /// Alle an; sind schon alle an, alle aus.
    pub(super) fn toggle_all(&mut self) {
        if self.busy() {
            return;
        }
        let tests = &mut self.list_mut().tests;
        let enable = tests.iter().any(|test| !test.enabled);
        for test in tests {
            test.enabled = enable;
        }
    }

    pub(super) fn change_runs(&mut self, delta: i32) {
        if !self.busy() {
            let list = self.list_mut();
            list.runs = list.runs.saturating_add_signed(delta).clamp(1, MAX_RUNS);
        }
    }

    pub(super) fn change_tokens(&mut self, delta: isize) {
        if self.busy() {
            return;
        }
        let list = self.list_mut();
        let steps = list.token_steps;
        let index = steps
            .iter()
            .position(|step| *step == list.max_tokens)
            .unwrap_or(0);
        list.max_tokens = steps[index.saturating_add_signed(delta).min(steps.len() - 1)];
    }

    pub(super) fn set_results(&mut self, mut results: Vec<ResultRow>) {
        // Stabil: Die Tests eines Laufs behalten ihre Reihenfolge.
        results.sort_by(|a, b| b.date.cmp(&a.date));
        self.results = results;
        self.results_table = TableState::new();
        self.refilter();
    }

    pub(super) fn set_checks(&mut self, mut checks: Vec<CheckRow>) {
        checks.sort_by(|a, b| b.date.cmp(&a.date));
        self.checks = checks;
        self.checks_table = TableState::new();
        self.refilter();
    }
}

impl TuiState {
    pub(in crate::tui) fn open_bench(&mut self) -> UiAction {
        self.view = ActiveView::Bench;
        if self.bench.loaded {
            return UiAction::None;
        }
        self.reload_bench()
    }

    pub(super) fn reload_bench(&mut self) -> UiAction {
        self.bench.loaded = true;
        self.bench.notice = None;
        self.bench.waiting = true;
        UiAction::BenchLoad
    }

    pub(in crate::tui) fn apply_bench_files(&mut self, files: BenchFiles) {
        let bench = &mut self.bench;
        bench.waiting = false;
        let solvable = files.prompts.iter().filter(|p| p.solution.is_some());
        bench.check.set_custom(solvable.cloned());
        bench.speed.set_custom(files.prompts.into_iter());
        bench.panel.stale = true;
        let mut problems = files.problems;
        match files.results {
            Ok(results) => bench.set_results(results),
            Err(message) => problems.push(message),
        }
        match files.checks {
            Ok(checks) => bench.set_checks(checks),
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
        if !bench.list().tests.iter().any(|test| test.enabled) {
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
        let (model, settings) = (&dialog.model.id, &dialog.model.settings);
        let runs_again = |row: &&ResultRow| {
            row.has_key(model, settings, comment)
                && bench
                    .speed
                    .tests
                    .iter()
                    .any(|test| test.enabled && test.prompt.name == row.test)
        };
        let checks = bench.checks.iter();
        dialog.replaces = match bench.kind {
            BenchKind::Speed => bench.results.iter().filter(runs_again).count(),
            BenchKind::Check => checks
                .filter(|row| row.has_key(model, settings, comment))
                .count(),
        };
    }

    pub(super) fn confirm_bench(&mut self) -> UiAction {
        let Some(dialog) = self.bench.start.take() else {
            return UiAction::None;
        };
        UiAction::StartBench(BenchPlan {
            kind: self.bench.kind,
            model: dialog.model,
            comment: self.bench.comment.trim().to_owned(),
            prompts: self.bench.enabled_prompts(),
            runs: self.bench.list().runs,
            max_tokens: self.bench.list().max_tokens,
        })
    }

    pub(in crate::tui) fn begin_bench(&mut self, plan: BenchPlan, cancel: Arc<AtomicBool>) {
        self.bench.notice = None;
        self.bench.panel.stale = true;
        self.sync_result_filter();
        self.bench.set_loaded_model(Some(plan.model.id.clone()));
        if plan.kind == BenchKind::Check {
            self.bench.replies.clear();
            self.bench.panel.show_output = true;
        }
        self.bench.run = Some(BenchRun {
            results: vec![None; plan.prompts.len()],
            plan,
            cancel,
            current: None,
            tokens: 0,
            measuring_since: None,
            checked: None,
        });
    }

    pub(in crate::tui) fn cancel_bench(&mut self) {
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
            BenchEvent::Replied { test, reply } => {
                if let Some(prompt) = run.plan.prompts.get(test) {
                    let name = prompt.name.clone();
                    self.bench.add_reply(name, reply);
                }
            }
            BenchEvent::Checked(row) => run.checked = Some(*row),
            BenchEvent::TestDone { test, result } => {
                run.current = Some((test, run.plan.runs - 1));
                if let Some(slot) = run.results.get_mut(test) {
                    *slot = Some(result);
                }
                self.bench.panel.stale = true;
            }
        }
    }

    pub(in crate::tui) fn finish_bench(&mut self, result: Result<bool, String>) {
        self.store_bench_results(result);
        let bench = &self.bench;
        let failed = bench
            .notice
            .as_ref()
            .is_some_and(|notice| notice.kind == NoticeKind::Error);
        let ok = !failed && !bench.has_unsaved();
        self.mark_finished(ActiveView::Bench, ok);
    }

    fn store_bench_results(&mut self, result: Result<bool, String>) {
        let Some(run) = self.bench.run.take() else {
            return;
        };
        self.bench.panel.stale = true;
        let mut rows = Vec::new();
        let mut failed = Vec::new();
        let mut tally = Tally::default();
        for (prompt, result) in run.plan.prompts.iter().zip(run.results) {
            match result {
                Some(Ok(TestResult::Speed(row))) => rows.push(*row),
                Some(Ok(TestResult::Check(part))) => tally.add(part),
                Some(Err(message)) => failed.push(format!("{}: {message}", prompt.name)),
                None => {}
            }
        }
        let name = match run.plan.kind {
            BenchKind::Speed => "Benchmark",
            BenchKind::Check => "Richtigkeitsprüfung",
        };
        let reason = match result {
            Ok(true) => {
                if let Some(row) = run.checked {
                    self.save_bench(FinishedRows::Check(Box::new(row)));
                }
                if !rows.is_empty() {
                    self.save_bench(FinishedRows::Speed(rows));
                }
                if !failed.is_empty() {
                    self.bench
                        .fail(format!("Fehlgeschlagen: {}", failed.join("  ")));
                }
                return;
            }
            Ok(false) => format!("{name} abgebrochen."),
            Err(message) => format!("{name} gescheitert: {message}"),
        };
        if tally.total() > 0 {
            // Eine halbe Prüfung ist mit einer ganzen nicht vergleichbar.
            let so_far = tally.summary();
            self.bench
                .fail(format!("{reason} Bis dahin {so_far}. Nichts gespeichert."));
        } else if rows.is_empty() {
            self.bench.fail(format!("{reason} Nichts gespeichert."));
        } else {
            let rows = FinishedRows::Speed(rows);
            self.bench.unsaved = Some(UnsavedResults { rows, reason });
        }
    }

    pub(in crate::tui) fn save_bench(&mut self, rows: FinishedRows) {
        let saved = match (&self.bench.dir, &rows) {
            (None, _) => Err("Kein Ordner bekannt.".to_owned()),
            (Some(dir), FinishedRows::Speed(rows)) => save_results(dir, rows).map(|all| {
                self.bench.set_results(all);
                format!("{} Ergebnisse in {RESULT_FILE} gespeichert.", rows.len())
            }),
            (Some(dir), FinishedRows::Check(row)) => {
                save_results(dir, std::slice::from_ref(&**row)).map(|all| {
                    self.bench.set_checks(all);
                    format!("{}. In {CHECK_FILE} gespeichert.", row.tally.summary())
                })
            }
        };
        match saved {
            Ok(text) => {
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
