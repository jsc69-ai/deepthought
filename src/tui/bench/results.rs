//! Gespeicherte Ergebnisse filtern und löschen, für beide Arten gleich.

use super::*;
use crate::bench::{StoredRow, delete_results};

pub(super) const DELETE_LABEL: &str = "y: Löschen";
pub(super) const KEEP_LABEL: &str = "n/Esc: Abbrechen";

#[derive(Debug, Clone, PartialEq, Eq)]
enum ModelFilter {
    /// Das geladene Modell; ohne geladenes Modell alle.
    Loaded,
    All,
    Only(String),
}

/// Filter der Ergebnistabelle. Er gilt für beide Arten.
pub(super) struct ResultFilter {
    model: ModelFilter,
    /// Geladenes Modell; beim Start eines Laufs frisch vom Router.
    loaded: Option<String>,
    /// Geladenes Modell laut letztem Status, um Änderungen zu bemerken.
    reported: Option<String>,
    pub(super) search: String,
    /// Tasten gehören gerade der Suche.
    pub(super) typing: bool,
    /// Sichtbare Zeilen der gewählten Art.
    shown: Vec<usize>,
}

impl ResultFilter {
    pub(super) fn new() -> Self {
        Self {
            model: ModelFilter::Loaded,
            loaded: None,
            reported: None,
            search: String::new(),
            typing: false,
            shown: Vec::new(),
        }
    }

    pub(super) fn shown_count(&self) -> usize {
        self.shown.len()
    }

    /// Modell, auf das die Tabelle beschränkt ist.
    fn wanted(&self) -> Option<&str> {
        match &self.model {
            ModelFilter::Loaded => self.loaded.as_deref(),
            ModelFilter::All => None,
            ModelFilter::Only(model) => Some(model),
        }
    }

    fn matches<T: ListedRow>(&self, row: &T) -> bool {
        if self.wanted().is_some_and(|model| model != row.model()) {
            return false;
        }
        let text = row.search_text().to_lowercase();
        let search = self.search.to_lowercase();
        search.split_whitespace().all(|word| text.contains(word))
    }

    /// Beschreibung für Titel und Löschdialog.
    pub(super) fn describe(&self) -> String {
        let model = match (&self.model, &self.loaded) {
            (ModelFilter::Loaded, Some(model)) => format!("{model} (geladen)"),
            (ModelFilter::Loaded, None) => "alle Modelle (keines geladen)".to_owned(),
            (ModelFilter::All, _) => "alle Modelle".to_owned(),
            (ModelFilter::Only(model), _) => model.clone(),
        };
        // Die Suche zuerst: rechts wird auf schmalen Fenstern abgeschnitten.
        match (self.typing, self.search.as_str()) {
            (true, search) => format!("Suche: {search}▏ · {model}"),
            (false, "") => model,
            (false, search) => format!("Suche: {search} · {model}"),
        }
    }
}

/// Was Filter und Löschdialog von einer Zeile brauchen.
trait ListedRow: StoredRow {
    fn model(&self) -> &str;
    fn search_text(&self) -> String;
    fn describe(&self) -> String;
}

impl ListedRow for ResultRow {
    fn model(&self) -> &str {
        &self.model
    }

    fn search_text(&self) -> String {
        [
            &*self.model,
            &self.comment,
            &self.test,
            &self.settings,
            &self.date,
        ]
        .join("\n")
    }

    fn describe(&self) -> String {
        describe_row(&[&self.test, &self.comment, &self.date])
    }
}

impl ListedRow for CheckRow {
    fn model(&self) -> &str {
        &self.model
    }

    fn search_text(&self) -> String {
        [
            &*self.model,
            &self.comment,
            &self.wrong_tasks,
            &self.cut_tasks,
            &self.settings,
            &self.date,
        ]
        .join("\n")
    }

    fn describe(&self) -> String {
        describe_row(&[&self.tally.summary(), &self.comment, &self.date])
    }
}

fn describe_row(parts: &[&str]) -> String {
    let parts: Vec<&str> = parts.iter().copied().filter(|p| !p.is_empty()).collect();
    parts.join(" · ")
}

#[derive(Debug, Clone, PartialEq)]
pub(in crate::tui) enum ResultRows {
    Speed(Vec<ResultRow>),
    Check(Vec<CheckRow>),
}

/// Rückfrage; die Zeilen stehen fest, auch wenn sich der Filter noch ändert.
pub(super) struct DeleteDialog {
    pub(super) rows: ResultRows,
    pub(super) lines: Vec<String>,
}

fn pick<T: Clone>(rows: &[T], shown: &[usize]) -> Vec<T> {
    shown.iter().map(|&index| rows[index].clone()).collect()
}

impl BenchState {
    pub(super) fn shown_results(&self) -> Vec<&ResultRow> {
        let shown = self.filter.shown.iter();
        shown.filter_map(|&index| self.results.get(index)).collect()
    }

    pub(super) fn shown_checks(&self) -> Vec<&CheckRow> {
        let shown = self.filter.shown.iter();
        shown.filter_map(|&index| self.checks.get(index)).collect()
    }

    pub(super) fn total_len(&self) -> usize {
        match self.kind {
            BenchKind::Speed => self.results.len(),
            BenchKind::Check => self.checks.len(),
        }
    }

    /// Wendet den Filter neu an; die Auswahl bleibt auf ihrer Zeilennummer.
    pub(super) fn refilter(&mut self) {
        fn matching<T: ListedRow>(filter: &ResultFilter, rows: &[T]) -> Vec<usize> {
            let numbered = rows.iter().enumerate();
            numbered
                .filter(|(_, row)| filter.matches(*row))
                .map(|(index, _)| index)
                .collect()
        }
        self.filter.shown = match self.kind {
            BenchKind::Speed => matching(&self.filter, &self.results),
            BenchKind::Check => matching(&self.filter, &self.checks),
        };
        let (table, len) = self.table_of(BenchFocus::Results);
        let last = len.checked_sub(1);
        table.select(last.map(|last| table.selected().unwrap_or(0).min(last)));
    }

    pub(super) fn set_loaded_model(&mut self, model: Option<String>) {
        if self.filter.loaded != model {
            self.filter.loaded = model;
            if self.filter.model == ModelFilter::Loaded {
                self.filter_changed();
            }
        }
    }

    /// Nach einer Änderung am Filter beginnt die Tabelle wieder oben.
    fn filter_changed(&mut self) {
        *self.table_of(BenchFocus::Results).0 = TableState::new();
        self.refilter();
    }

    /// Geladenes Modell → alle → jedes andere Modell mit Ergebnissen.
    pub(super) fn next_model_filter(&mut self) {
        let mut models: Vec<String> = match self.kind {
            BenchKind::Speed => self.results.iter().map(|row| row.model.clone()).collect(),
            BenchKind::Check => self.checks.iter().map(|row| row.model.clone()).collect(),
        };
        models.sort();
        models.dedup();
        models.retain(|model| Some(model) != self.filter.loaded.as_ref());
        let next = match &self.filter.model {
            ModelFilter::Loaded if self.filter.loaded.is_some() => Some(ModelFilter::All),
            // Ohne geladenes Modell sind ohnehin alle zu sehen.
            ModelFilter::Loaded | ModelFilter::All => {
                models.first().cloned().map(ModelFilter::Only)
            }
            ModelFilter::Only(current) => {
                let mut later = models.into_iter().filter(|model| model > current);
                later.next().map(ModelFilter::Only)
            }
        };
        self.filter.model = next.unwrap_or(ModelFilter::Loaded);
        self.filter_changed();
    }

    pub(super) fn start_search(&mut self) {
        self.focus = BenchFocus::Results;
        self.filter.typing = true;
    }

    pub(super) fn handle_search_key(&mut self, key: &KeyEvent, ctrl_c: bool) {
        match key.code {
            KeyCode::Enter => self.filter.typing = false,
            _ if ctrl_c || key.code == KeyCode::Esc => {
                self.filter.typing = false;
                self.filter.search.clear();
                self.filter_changed();
            }
            KeyCode::Backspace => {
                self.filter.search.pop();
                self.filter_changed();
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.filter.search.push(character);
                self.filter_changed();
            }
            _ => {}
        }
    }

    /// Fragt nach, ob die ausgewählte Zeile oder alle sichtbaren wegsollen.
    pub(super) fn request_delete_results(&mut self, all: bool) {
        self.filter.typing = false;
        if self.busy() {
            self.fail("Ergebnisse lassen sich erst nach dem Lauf löschen.".to_owned());
            return;
        }
        let selected = self.table_of(BenchFocus::Results).0.selected();
        let shown = if all {
            self.filter.shown.clone()
        } else {
            let row = selected.and_then(|index| self.filter.shown.get(index));
            row.copied().into_iter().collect()
        };
        let Some(&first) = shown.first() else {
            self.fail("Kein Ergebnis zum Löschen da.".to_owned());
            return;
        };
        self.focus = BenchFocus::Results;
        self.notice = None;
        let (rows, model, details) = match self.kind {
            BenchKind::Speed => {
                let row = &self.results[first];
                let rows = ResultRows::Speed(pick(&self.results, &shown));
                (rows, row.model.clone(), row.describe())
            }
            BenchKind::Check => {
                let row = &self.checks[first];
                let rows = ResultRows::Check(pick(&self.checks, &shown));
                (rows, row.model.clone(), row.describe())
            }
        };
        let lines = if all {
            let kept = self.total_len() - shown.len();
            vec![
                format!("Alle angezeigten Ergebnisse löschen: {}", shown.len()),
                format!("Filter: {}", self.filter.describe()),
                match kept {
                    0 => "Danach ist die Tabelle leer.".to_owned(),
                    kept => format!("Nicht angezeigte bleiben erhalten: {kept}"),
                },
            ]
        } else {
            vec!["Dieses Ergebnis löschen:".to_owned(), model, details]
        };
        self.delete = Some(DeleteDialog { rows, lines });
    }
}

impl TuiState {
    /// Übernimmt das geladene Modell in den Filter.
    pub(super) fn sync_result_filter(&mut self) {
        // Ohne Status bleibt der letzte Stand; sonst spränge die Tabelle.
        let Some(snapshot) = &self.snapshot else {
            return;
        };
        // Auch ein schlafendes Modell ist noch das aktuelle.
        let active = snapshot.active_models();
        let active = active.first().map(|model| model.id.clone());
        if active != self.bench.filter.reported {
            self.bench.filter.reported.clone_from(&active);
            self.bench.set_loaded_model(active);
        }
    }

    pub(super) fn confirm_delete_results(&mut self) -> UiAction {
        match self.bench.delete.take() {
            Some(dialog) => UiAction::DeleteBench(dialog.rows),
            None => UiAction::None,
        }
    }

    pub(in crate::tui) fn delete_bench(&mut self, rows: ResultRows) {
        let Some(dir) = self.bench.dir.clone() else {
            self.bench.fail("Kein Ordner bekannt.".to_owned());
            return;
        };
        let selected = self.bench.table_of(BenchFocus::Results).0.selected();
        let deleted = match &rows {
            ResultRows::Speed(rows) => delete_results(&dir, rows).map(|(left, count)| {
                self.bench.set_results(left);
                (count, ResultRow::FILE)
            }),
            ResultRows::Check(rows) => delete_results(&dir, rows).map(|(left, count)| {
                self.bench.set_checks(left);
                (count, CheckRow::FILE)
            }),
        };
        match deleted {
            Ok((count, file)) => {
                self.bench.table_of(BenchFocus::Results).0.select(selected);
                self.bench.refilter();
                let text = format!("Aus {file} gelöscht: {count}");
                self.bench.notice = Some(Notice::success(self.mode.file_change_notice(text)));
            }
            Err(message) => self
                .bench
                .fail(format!("Löschen fehlgeschlagen: {message}")),
        }
    }
}
