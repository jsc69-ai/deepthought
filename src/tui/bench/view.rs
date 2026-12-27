//! Benchmark-Ansicht zeichnen.

use super::*;
use crate::bench::{CutCause, Stat, Tally};

const HINTS: &str = "Leertaste: an/aus   a: alle   +/-: Durchläufe   ←/→: Länge   Enter: Start   m: Modus   Tab: Bereich   r: neu lesen   Esc: zurück";
/// Der längste Hinweis; er bestimmt die Höhe der Fußzeile.
const CHECK_HINTS: &str = "Leertaste: an/aus   a: alle   +/-: Durchläufe   ←/→: Länge   Enter: Start   m: Modus   p: Prompt/Ausgabe   Tab: Bereich   r: neu lesen   Esc: zurück";
const TEXT_HINTS: &str =
    "↑/↓: Blättern   Tab: Bereich   Enter: Start   m: Modus   r: neu lesen   Esc: zurück";
const OUTPUT_HINTS: &str = "↑/↓: Blättern   ←/→: Lauf   p: Prompt/Ausgabe   Tab: Bereich   Enter: Start   m: Modus   Esc: zurück";
const RESULT_HINTS: &str = "↑/↓: Ergebnis   f: Modell   /: Suche   x/Entf: Löschen   X: alle löschen   Tab: Bereich   Enter: Start   Esc: zurück";
const SEARCH_HINTS: &str = "Tippen: Suchen   Enter: Fertig   Esc: Suche leeren";
const RUN_HINTS: &str =
    "Esc: Abbrechen   ↑/↓: Auswahl   Tab: Bereich   1-4: Ansicht, Lauf geht weiter";
const RUN_CHECK_HINTS: &str = "Esc: Abbrechen   ↑/↓: Auswahl   p: Prompt/Ausgabe   Tab: Bereich   1-4: Ansicht, Lauf geht weiter";

pub(super) struct BenchLayout {
    status: Rect,
    pub(super) options: Rect,
    pub(super) tests: Rect,
    pub(super) panel: Rect,
    pub(super) results: Rect,
    detail: Rect,
    notice: Rect,
    footer: Rect,
}

impl BenchLayout {
    pub(super) fn compute(area: Rect) -> Self {
        // Immer gleich hoch, damit nichts springt.
        let footer_rows = wrap_hints(CHECK_HINTS, usize::from(area.width)).len() as u16;
        let [
            _tab_bar,
            status,
            options,
            top,
            results,
            detail,
            notice,
            footer,
        ] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Fill(1),
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Length(footer_rows),
        ])
        .areas(area);
        let [tests, panel] =
            Layout::horizontal([Constraint::Max(44), Constraint::Fill(1)]).areas(top);
        // Schmal: die Liste braucht mindestens die Hälfte.
        let (tests, panel) = if panel.width < 24 {
            let [tests, panel] = Layout::horizontal([Constraint::Fill(1); 2]).areas(top);
            (tests, panel)
        } else {
            (tests, panel)
        };
        Self {
            status,
            options,
            tests,
            panel,
            results,
            detail,
            notice,
            footer,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BenchButton {
    FewerRuns,
    MoreRuns,
    Shorter,
    Longer,
    Kind,
    Start,
    Cancel,
}

pub(super) struct PlacedButton {
    pub(super) kind: BenchButton,
    label: &'static str,
    pub(super) rect: Rect,
}

/// Schaltflächen der Optionszeile, auch für Klicks.
pub(super) fn option_buttons(area: Rect, running: bool) -> Vec<PlacedButton> {
    let place = |(kind, label, x): (BenchButton, &'static str, u16)| PlacedButton {
        kind,
        label,
        rect: Rect::new(area.x + x, area.y, label.chars().count() as u16, 1).intersection(area),
    };
    if running {
        return vec![place((BenchButton::Cancel, "[ Abbrechen ]", 1))];
    }
    // Dazwischen stehen die Beschriftungen und Werte aus `draw_options`.
    [
        (BenchButton::FewerRuns, "[-]", 7),
        (BenchButton::MoreRuns, "[+]", 14),
        (BenchButton::Shorter, "[-]", 25),
        (BenchButton::Longer, "[+]", 35),
        (BenchButton::Start, "[ Start ]", 40),
        (BenchButton::Kind, "[ Modus ]", 50),
    ]
    .map(place)
    .into()
}

pub(super) fn bench_popup_area(area: Rect) -> Rect {
    popup_area(area, 13)
}

pub(in crate::tui) fn draw_bench_view(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    state.sync_result_filter();
    let layout = BenchLayout::compute(area);
    draw_status(frame, layout.status, state);
    draw_options(frame, layout.options, state);
    draw_tests(frame, layout.tests, &mut state.bench);
    draw_panel(frame, layout.panel, &mut state.bench);
    draw_results(frame, layout.results, state);
    draw_detail(frame, layout.detail, &state.bench);
    if let Some(notice) = &state.bench.notice {
        let (sign, style) = match notice.kind {
            NoticeKind::Error => ("✗", theme::error_bold()),
            NoticeKind::Success => ("✓", theme::success()),
            NoticeKind::Info => ("·", Style::new()),
        };
        let text = format!("{sign} {}", sanitize_cell(&notice.text));
        frame.render_widget(styled_line(text, style), layout.notice);
    }
    let bench = &state.bench;
    let hints = match (bench.focus, bench.kind) {
        _ if bench.filter.typing => SEARCH_HINTS,
        (_, BenchKind::Speed) if bench.busy() => RUN_HINTS,
        (_, BenchKind::Check) if bench.busy() => RUN_CHECK_HINTS,
        (BenchFocus::Results, _) => RESULT_HINTS,
        (BenchFocus::Text, _) if bench.output_shown() => OUTPUT_HINTS,
        (BenchFocus::Text, _) => TEXT_HINTS,
        (BenchFocus::Tests, BenchKind::Speed) => HINTS,
        (BenchFocus::Tests, BenchKind::Check) => CHECK_HINTS,
    };
    let footer = hint_lines(hints, usize::from(layout.footer.width));
    draw_footer(frame, layout.footer, footer);

    if let Some(unsaved) = &state.bench.unsaved {
        draw_unsaved(frame, area, unsaved, state.mode);
    } else if let Some(dialog) = &state.bench.start {
        draw_start(frame, area, dialog, &state.bench, state.mode);
    } else if let Some(dialog) = &state.bench.delete {
        draw_delete(frame, area, dialog, state.mode);
    }
}

/// Modell oder Fortschritt.
fn draw_status(frame: &mut Frame, area: Rect, state: &TuiState) {
    let Some(run) = &state.bench.run else {
        let snapshot = state.snapshot.as_ref();
        let loaded = snapshot.and_then(|snapshot| {
            let mut models = snapshot.models.iter();
            models.find(|model| model.state.is_loaded())
        });
        let line = match loaded {
            Some(model) => labeled_line(" Modell: ", sanitize_cell(&model.id), theme::bold()),
            None => styled_line(" Kein Modell geladen", theme::warning()),
        };
        let kind = match state.bench.kind {
            BenchKind::Speed => "Geschwindigkeit",
            BenchKind::Check => "Richtigkeit",
        };
        let mut spans = vec![Span::styled(format!(" {kind} ·"), theme::accent_bold())];
        spans.extend(line.spans);
        let line = Line::from(spans);
        frame.render_widget(line, area);
        return;
    };
    let mut text = match run.current {
        _ if run.cancel.load(Ordering::Relaxed) => "wird abgebrochen …".to_owned(),
        None if run.plan.kind == BenchKind::Check => "beginnt …".to_owned(),
        None => "Warmlauf (zählt nicht mit)".to_owned(),
        Some((test, number)) => {
            let total = run.plan.prompts.len();
            let mut text = format!(
                "Test {} von {total} · Lauf {} von {}",
                test + 1,
                number + 1,
                run.plan.runs
            );
            if let Some(left) = run.remaining() {
                let seconds = left.as_secs();
                text.push_str(&if seconds >= 90 {
                    format!(" · noch etwa {} min", (seconds + 30) / 60)
                } else {
                    format!(" · noch etwa {seconds} s")
                });
            }
            text
        }
    };
    text.insert_str(0, &format!(" {} · ", sanitize_cell(&run.plan.model.id)));
    frame.render_widget(styled_line(text, theme::accent_bold()), area);
}

fn draw_options(frame: &mut Frame, area: Rect, state: &TuiState) {
    let buttons = option_buttons(area, state.bench.busy());
    if let Some(run) = &state.bench.run {
        let start = buttons[0].rect.right() + 2;
        let bar = Rect::new(start, area.y, area.right().saturating_sub(start + 7), 1);
        let colors = (Color::Cyan, Color::Green);
        draw_meter(frame, bar, run.ratio(), colors, state.colors);
        let percent = format!(" {:>3.0} %", run.ratio() * 100.0);
        frame.render_widget(percent, Rect::new(bar.right(), area.y, 7, 1));
    } else {
        let text = format!(
            " Läufe     {:>2}      Länge     {:>5}",
            state.bench.list().runs,
            state.bench.list().max_tokens
        );
        frame.render_widget(Line::from(text), area);
    }
    for button in buttons {
        frame.render_widget(styled_line(button.label, theme::chip()), button.rect);
    }
}

fn draw_tests(frame: &mut Frame, area: Rect, bench: &mut BenchState) {
    let tests = &bench.list().tests;
    let enabled = tests.iter().filter(|test| test.enabled).count();
    let total = tests.len();
    let (name, value) = match bench.kind {
        BenchKind::Speed => ("Tests", "Token/s"),
        BenchKind::Check => ("Aufgaben", "Ergebnis"),
    };
    let title = format!(" {name} ({enabled} von {total}) ");
    // Auf schmalen Fenstern steht das Tempo nur bei der Ausgabe.
    let with_rate = bench.kind == BenchKind::Check && area.width >= 40;
    let rows: Vec<Row> = tests
        .iter()
        .map(|test| {
            let mark = if test.enabled { "[x]" } else { "[ ]" };
            let style = if test.enabled {
                Style::new()
            } else {
                theme::muted()
            };
            let name = &test.prompt.name;
            let mut cells = vec![Cell::from(format!("{mark} {}", sanitize_cell(name)))];
            if with_rate {
                let rate = bench.reply_rate(name);
                cells.push(Cell::from(
                    rate.map_or_else(String::new, |rate| decimal(Some(rate), 1)),
                ));
            }
            cells.push(test_status(bench, name));
            Row::new(cells).style(style)
        })
        .collect();
    let mut widths = vec![Constraint::Fill(1), Constraint::Length(9)];
    let mut header = vec!["    Test", value];
    if with_rate {
        widths.insert(1, Constraint::Length(7));
        header.insert(1, "Token/s");
    }
    let table = result_table(
        rows,
        widths,
        Row::new(header),
        title,
        bench.focus == BenchFocus::Tests,
    );
    let state = &mut bench.list_mut().table;
    frame.render_stateful_widget(table, area, state);
    draw_table_scrollbar(frame, area, total, state.offset());
}

fn tally_cell(tally: Tally, cause: Option<CutCause>) -> Cell<'static> {
    let (sign, word, style) = if tally.wrong > 0 {
        ("✗", "falsch", theme::error())
    } else if tally.cut > 0 {
        let word = match cause {
            Some(CutCause::Loop) => "Loop",
            Some(CutCause::ServerLimit) => "Limit",
            Some(CutCause::Length) | None => "gekürzt",
        };
        ("~", word, theme::warning())
    } else {
        ("✓", "richtig", theme::success())
    };
    Cell::from(if tally.total() == 1 {
        format!("{sign} {word}")
    } else {
        format!("{sign} {}/{}", tally.correct, tally.total())
    })
    .style(style)
}

fn test_status(bench: &BenchState, name: &str) -> Cell<'static> {
    let Some(run) = &bench.run else {
        // Zum Nachlesen der Ausgaben bleiben die Bewertungen stehen.
        return match bench.kind {
            BenchKind::Speed => Cell::default(),
            BenchKind::Check => bench.reply_tally(name).map_or_else(Cell::default, |tally| {
                tally_cell(tally, bench.cut_cause(name))
            }),
        };
    };
    let Some(index) = run.plan.prompts.iter().position(|test| test.name == name) else {
        return Cell::default();
    };
    match (&run.results[index], run.current) {
        (Some(Ok(TestResult::Check(tally))), _) => tally_cell(*tally, bench.cut_cause(name)),
        (Some(Ok(TestResult::Speed(row))), _) => {
            let rate = row.generation.map(|stat| stat.mean);
            Cell::from(format!("✓ {}", decimal(rate, 1))).style(theme::success())
        }
        (Some(Err(_)), _) => Cell::from("✗ Fehler").style(theme::error()),
        (None, Some((test, number))) if test == index => {
            Cell::from(format!("▸ Lauf {}", number + 1)).style(theme::accent_bold())
        }
        _ => Cell::from("·").style(theme::muted()),
    }
}

fn result_table<'a>(
    rows: Vec<Row<'a>>,
    widths: Vec<Constraint>,
    header: Row<'a>,
    title: String,
    focused: bool,
) -> Table<'a> {
    Table::new(rows, widths)
        .header(header.style(theme::muted()))
        .block(
            panel_block()
                .title(styled_line(title, theme::accent_bold()))
                .border_style(theme::border(focused))
                .padding(Padding::right(1)),
        )
        .highlight_symbol(">")
        .highlight_spacing(HighlightSpacing::Always)
        .row_highlight_style(if focused {
            theme::highlight()
        } else {
            Style::new()
        })
}

/// Spalte mit der Fensterbreite, ab der sie Platz hat.
type Column<T> = (u16, &'static str, Constraint, fn(&T) -> String);

fn draw_results(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let bench = &mut state.bench;
    let name = match bench.kind {
        BenchKind::Speed => "Ergebnisse",
        BenchKind::Check => "Prüfungen",
    };
    let (shown, total) = (bench.filter.shown_count(), bench.total_len());
    let filter = sanitize_cell(&bench.filter.describe());
    let title = format!(" {name} ({shown} von {total}) · {filter} ");
    let focused = bench.focus == BenchFocus::Results;
    if shown == 0 {
        let text = if bench.waiting {
            "Ergebnisse werden gelesen …"
        } else if total == 0 {
            "Noch keine Ergebnisse."
        } else {
            "Nichts passt zum Filter. f wechselt das Modell, / ändert die Suche."
        };
        frame.render_widget(
            Paragraph::new(text)
                .wrap(Wrap { trim: true })
                .style(theme::muted())
                .block(
                    panel_block()
                        .title(styled_line(title, theme::accent_bold()))
                        .border_style(theme::border(focused)),
                ),
            area,
        );
        draw_result_buttons(frame, area);
        return;
    }
    if bench.kind == BenchKind::Check {
        let columns: [Column<CheckRow>; 9] = [
            (92, "Datum", Constraint::Length(16), |row| row.date.clone()),
            (0, "Modell", Constraint::Fill(2), |row| row.model.clone()),
            (0, "Kommentar", Constraint::Fill(2), |row| {
                row.comment.clone()
            }),
            (0, "Richtig", Constraint::Length(11), |row| {
                format!("{} von {}", row.tally.correct, row.tally.total())
            }),
            (0, "Falsch", Constraint::Length(6), |row| {
                row.tally.wrong.to_string()
            }),
            // Schmal genügt „Richtig x von y“; die Namen stehen darunter.
            (76, "Gekürzt", Constraint::Length(7), |row| {
                row.tally.cut.to_string()
            }),
            (0, "Token/s", Constraint::Length(12), |row| {
                rate_text(row.generation, row.disturbed)
            }),
            (104, "Einlesen", Constraint::Length(8), |row| {
                decimal(row.prompt.map(|stat| stat.mean), 0)
            }),
            (118, "Falsche Aufgaben", Constraint::Fill(3), |row| {
                row.wrong_tasks.clone()
            }),
        ];
        let mut table = std::mem::take(&mut bench.checks_table);
        let rows = bench.shown_checks();
        draw_rows(frame, area, title, &columns, &rows, &mut table, focused);
        bench.checks_table = table;
        return;
    }
    let columns: [Column<ResultRow>; 9] = [
        (92, "Datum", Constraint::Length(16), |row| row.date.clone()),
        (0, "Modell", Constraint::Fill(2), |row| row.model.clone()),
        (0, "Kommentar", Constraint::Fill(2), |row| {
            row.comment.clone()
        }),
        (0, "Test", Constraint::Fill(2), |row| row.test.clone()),
        (0, "Token/s", Constraint::Length(12), |row| {
            rate_text(row.generation, row.disturbed)
        }),
        (76, "Einlesen", Constraint::Length(8), |row| {
            decimal(row.prompt.map(|stat| stat.mean), 0)
        }),
        (104, "Wartezeit", Constraint::Length(9), |row| {
            format!("{} s", decimal(row.first_token, 2))
        }),
        (118, "Gesamt", Constraint::Length(8), |row| {
            format!("{} s", decimal(row.total, 1))
        }),
        (118, "MTP", Constraint::Length(5), |row| {
            match row.accepted_percent {
                Some(_) => format!("{} %", decimal(row.accepted_percent, 0)),
                None => "–".to_owned(),
            }
        }),
    ];
    let mut table = std::mem::take(&mut bench.results_table);
    let rows = bench.shown_results();
    draw_rows(frame, area, title, &columns, &rows, &mut table, focused);
    bench.results_table = table;
}

fn draw_rows<T>(
    frame: &mut Frame,
    area: Rect,
    title: String,
    columns: &[Column<T>],
    results: &[&T],
    state: &mut TableState,
    focused: bool,
) {
    let columns: Vec<_> = columns
        .iter()
        .filter(|(width, ..)| area.width >= *width)
        .collect();
    let rows: Vec<Row> = results
        .iter()
        .map(|row| {
            let cells = columns.iter();
            Row::new(cells.map(|(_, _, _, value)| Cell::from(sanitize_cell(&value(row)))))
        })
        .collect();
    let table = result_table(
        rows,
        columns.iter().map(|(_, _, width, _)| *width).collect(),
        Row::new(columns.iter().map(|(_, name, ..)| *name)),
        title,
        focused,
    );
    frame.render_stateful_widget(table, area, state);
    draw_table_scrollbar(frame, area, results.len(), state.offset());
    draw_result_buttons(frame, area);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ResultButton {
    Model,
    Search,
    Delete,
    DeleteAll,
}

/// Schaltflächen rechts im unteren Rahmen, auch für Klicks.
pub(super) fn result_buttons(area: Rect) -> [(ResultButton, &'static str, Rect); 4] {
    let buttons = [
        (ResultButton::Model, "[ f: Modell ]"),
        (ResultButton::Search, "[ /: Suche ]"),
        (ResultButton::Delete, "[ x: Löschen ]"),
        (ResultButton::DeleteAll, "[ X: Alle ]"),
    ];
    let width = |label: &str| label.chars().count() as u16;
    let total: u16 = buttons.iter().map(|(_, label)| width(label) + 1).sum();
    let mut x = area.right().saturating_sub(total + 1).max(area.x + 1);
    let y = area.bottom().saturating_sub(1);
    buttons.map(|(button, label)| {
        let rect = Rect::new(x, y, width(label), 1).intersection(area);
        x += width(label) + 1;
        (button, label, rect)
    })
}

fn draw_result_buttons(frame: &mut Frame, area: Rect) {
    for (_, label, rect) in result_buttons(area) {
        frame.render_widget(styled_line(label, theme::chip()), rect);
    }
}

/// Alles zum gewählten Ergebnis, was nicht in die Tabelle passt.
fn draw_detail(frame: &mut Frame, area: Rect, bench: &BenchState) {
    if bench.kind == BenchKind::Check {
        draw_check_detail(frame, area, bench);
        return;
    }
    let Some(row) = bench.selected_result() else {
        return;
    };
    let mut parts = vec![
        row.date.clone(),
        format!("{} Läufe", row.runs),
        format!(
            "Einlesen {} · Warten {} s · Gesamt {} s",
            decimal(row.prompt.map(|stat| stat.mean), 0),
            decimal(row.first_token, 2),
            decimal(row.total, 1)
        ),
        format!("{} + {} Token", row.prompt_tokens, row.predicted_tokens),
    ];
    if let Some(mib) = row.vram_mib {
        parts.push(format!("VRAM {mib} MiB"));
    }
    parts.push(format!("llama.cpp {}", row.build));
    draw_detail_lines(frame, area, &parts, &row.settings, row.disturbed);
}

fn draw_detail_lines(
    frame: &mut Frame,
    area: Rect,
    parts: &[String],
    settings: &str,
    disturbed: Disturbed,
) {
    let mut first = Line::from(format!(" {}", sanitize_cell(&parts.join(" · "))));
    if disturbed == Disturbed::Yes {
        let warning = " ! andere Anfragen liefen mit ·";
        first
            .spans
            .insert(0, Span::styled(warning, theme::warning_bold()));
    }
    let settings = format!(" {}", sanitize_cell(settings));
    let lines = vec![first, styled_line(settings, theme::muted())];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_check_detail(frame: &mut Frame, area: Rect, bench: &BenchState) {
    let selected = bench.checks_table.selected();
    let shown = bench.shown_checks();
    let Some(row) = selected.and_then(|index| shown.get(index)) else {
        return;
    };
    // Die Fehler zuerst: rechts wird auf schmalen Fenstern abgeschnitten.
    let mut parts = Vec::new();
    for (label, names) in [("Falsch", &row.wrong_tasks), ("Gekürzt", &row.cut_tasks)] {
        if !names.is_empty() {
            parts.push(format!("{label}: {names}"));
        }
    }
    if let Some(prompt) = row.prompt {
        parts.push(format!("Einlesen {}", decimal(Some(prompt.mean), 0)));
    }
    parts.push(format!("{} Aufgaben", row.tasks));
    parts.push(format!("Läufe: {}", row.runs));
    parts.push(format!("bis {} Token", row.max_tokens));
    parts.push(row.date.clone());
    parts.push(format!("llama.cpp {}", row.build));
    draw_detail_lines(frame, area, &parts, &row.settings, row.disturbed);
}

fn draw_start(
    frame: &mut Frame,
    area: Rect,
    dialog: &StartDialog,
    bench: &BenchState,
    mode: RunMode,
) {
    let list = bench.list();
    let tests = list.tests.iter().filter(|test| test.enabled).count();
    let mut content = vec![
        labeled_line("Modell: ", sanitize_cell(&dialog.model.id), theme::bold()),
        styled_line(sanitize_cell(&dialog.model.settings), theme::muted()),
        Line::from(match bench.kind {
            BenchKind::Speed => format!(
                "{tests} Tests, je {} Läufe mit bis zu {} Token, vorher ein Warmlauf",
                list.runs, list.max_tokens
            ),
            BenchKind::Check => format!(
                "{tests} Aufgaben, Läufe: {}, höchstens {} Token je Antwort",
                list.runs, list.max_tokens
            ),
        }),
        Line::default(),
        labeled_line(
            "Kommentar: ",
            format!("{}▏", sanitize_cell(&bench.comment)),
            theme::accent_bold(),
        ),
    ];
    if dialog.replaces > 0 {
        content.push(styled_line(
            format!(
                "Gleiches Modell, gleiche Einstellungen und gleicher Kommentar: überschreibt {} Ergebnisse.",
                dialog.replaces
            ),
            theme::warning(),
        ));
    }
    draw_dialog_popup(
        frame,
        bench_popup_area(area),
        &mode.title(match bench.kind {
            BenchKind::Speed => "Benchmark starten",
            BenchKind::Check => "Richtigkeitsprüfung starten",
        }),
        content,
        START_LABEL,
        START_CANCEL_LABEL,
    );
}

fn draw_delete(frame: &mut Frame, area: Rect, dialog: &DeleteDialog, mode: RunMode) {
    let mut content: Vec<Line> = dialog
        .lines
        .iter()
        .map(|line| Line::from(sanitize_cell(line)))
        .collect();
    content[0] = content[0].clone().style(theme::warning_bold());
    content.push(Line::default());
    content.push(styled_line(
        "Das lässt sich nicht rückgängig machen.",
        theme::muted(),
    ));
    draw_dialog_popup(
        frame,
        bench_popup_area(area),
        &mode.title("Ergebnisse löschen"),
        content,
        DELETE_LABEL,
        KEEP_LABEL,
    );
}

fn draw_unsaved(frame: &mut Frame, area: Rect, unsaved: &UnsavedResults, mode: RunMode) {
    let open = match &unsaved.rows {
        FinishedRows::Speed(rows) => {
            format!("Fertige Tests, noch nicht gespeichert: {}.", rows.len())
        }
        FinishedRows::Check(row) => format!("Noch nicht gespeichert: {}.", row.tally.summary()),
    };
    let content = vec![
        styled_line(sanitize_cell(&unsaved.reason), theme::error_bold()),
        Line::default(),
        Line::from(format!("{open} Speichern?")),
    ];
    draw_dialog_popup(
        frame,
        bench_popup_area(area),
        &mode.title("Ergebnisse speichern"),
        content,
        SAVE_LABEL,
        DISCARD_LABEL,
    );
}

/// Mittelwert und Streuung; `!` heißt, dass andere Anfragen mitliefen.
fn rate_text(rate: Option<Stat>, disturbed: Disturbed) -> String {
    let Some(stat) = rate else {
        return "–".to_owned();
    };
    let busy = if disturbed == Disturbed::Yes {
        " !"
    } else {
        ""
    };
    let (mean, deviation) = (Some(stat.mean), Some(stat.deviation));
    format!("{} ±{}{busy}", decimal(mean, 1), decimal(deviation, 1))
}

pub(super) fn decimal(value: Option<f64>, places: usize) -> String {
    value.map_or_else(
        || "–".to_owned(),
        |value| format!("{value:.places$}").replace('.', ","),
    )
}
