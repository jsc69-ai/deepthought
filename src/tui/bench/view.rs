//! Benchmark-Ansicht zeichnen.

use super::*;

const HINTS: &str = "Leertaste: an/aus   a: alle   +/-: Durchläufe   ←/→: Länge   Enter: Start   m: Modus   Tab: Ergebnisse   r: neu lesen   Esc: zurück";
const RESULT_HINTS: &str = "↑/↓: Ergebnis   Tab: Tests   Enter: Start   m: Modus   r: neu lesen   Esc: zurück   q: Beenden";
const RUN_HINTS: &str = "Esc: Abbrechen   ↑/↓: Auswahl   Tab: Fokus";

pub(super) struct BenchLayout {
    header: Rect,
    status: Rect,
    pub(super) options: Rect,
    pub(super) tests: Rect,
    prompt: Rect,
    pub(super) results: Rect,
    detail: Rect,
    notice: Rect,
    footer: Rect,
}

impl BenchLayout {
    pub(super) fn compute(area: Rect) -> Self {
        // Der längste Hinweis bestimmt die Höhe, damit nichts springt.
        let footer_rows = wrap_hints(HINTS, usize::from(area.width)).len() as u16;
        let [
            header,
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
        let [tests, prompt] =
            Layout::horizontal([Constraint::Max(44), Constraint::Fill(1)]).areas(top);
        // Schmal: die Liste braucht mindestens die Hälfte.
        let (tests, prompt) = if prompt.width < 24 {
            let [tests, prompt] = Layout::horizontal([Constraint::Fill(1); 2]).areas(top);
            (tests, prompt)
        } else {
            (tests, prompt)
        };
        Self {
            header,
            status,
            options,
            tests,
            prompt,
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
        (BenchButton::Shorter, "[-]", 26),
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

pub(in crate::tui) fn draw_bench_view(
    frame: &mut Frame,
    area: Rect,
    state: &mut TuiState,
    router_url: &str,
) {
    let layout = BenchLayout::compute(area);
    let (status, color) = if state.bench.busy() {
        ("● LÄUFT", Color::Green)
    } else {
        ("○ BEREIT", Color::Gray)
    };
    draw_view_header(
        frame,
        layout.header,
        match state.bench.kind {
            BenchKind::Speed => " Benchmark · Geschwindigkeit ",
            BenchKind::Check => " Benchmark · Richtigkeit ",
        },
        router_url,
        status,
        color,
    );
    draw_status(frame, layout.status, state);
    draw_options(frame, layout.options, state);
    draw_tests(frame, layout.tests, &mut state.bench);
    draw_prompt(frame, layout.prompt, &state.bench);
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
    let hints = if state.bench.busy() {
        RUN_HINTS
    } else if state.bench.focus == BenchFocus::Results {
        RESULT_HINTS
    } else {
        HINTS
    };
    let footer = hint_lines(hints, usize::from(layout.footer.width));
    draw_footer(frame, layout.footer, footer);

    if let Some(unsaved) = &state.bench.unsaved {
        draw_unsaved(frame, area, unsaved, state.mode);
    } else if let Some(dialog) = &state.bench.start {
        draw_start(frame, area, dialog, &state.bench, state.mode);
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
            None => styled_line(
                " Kein Modell geladen. Zuerst im Hauptfenster eines laden.",
                theme::warning(),
            ),
        };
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
            " Läufe     {:>2}       Länge     {:>4}",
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
    let rows: Vec<Row> = tests
        .iter()
        .map(|test| {
            let mark = if test.enabled { "[x]" } else { "[ ]" };
            let style = if test.enabled {
                Style::new()
            } else {
                theme::muted()
            };
            Row::new([
                Cell::from(format!("{mark} {}", sanitize_cell(&test.prompt.name))),
                test_status(bench.run.as_ref(), &test.prompt.name),
            ])
            .style(style)
        })
        .collect();
    let table = result_table(
        rows,
        vec![Constraint::Fill(1), Constraint::Length(9)],
        Row::new(["    Test", value]),
        title,
        bench.focus == BenchFocus::Tests,
    );
    let state = &mut bench.list_mut().table;
    frame.render_stateful_widget(table, area, state);
    draw_table_scrollbar(frame, area, total, state.offset());
}

fn test_status(run: Option<&BenchRun>, name: &str) -> Cell<'static> {
    let Some(run) = run else {
        return Cell::default();
    };
    let Some(index) = run.plan.prompts.iter().position(|test| test.name == name) else {
        return Cell::default();
    };
    match (&run.results[index], run.current) {
        (Some(Ok(TestResult::Check(tally))), _) => {
            let (sign, word, style) = if tally.wrong > 0 {
                ("✗", "falsch", theme::error())
            } else if tally.cut > 0 {
                ("~", "gekürzt", theme::warning())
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

fn draw_prompt(frame: &mut Frame, area: Rect, bench: &BenchState) {
    let Some(test) = bench.selected_test() else {
        return;
    };
    let title = format!(" Prompt · {} ", sanitize_cell(&test.prompt.source));
    let mut lines = Vec::new();
    let failure = bench.run.as_ref().and_then(|run| {
        let prompts = &run.plan.prompts;
        let index = prompts.iter().position(|p| p.name == test.prompt.name)?;
        run.results[index].as_ref()?.as_ref().err()
    });
    if let Some(message) = failure {
        lines.push(styled_line(sanitize_cell(message), theme::error_bold()));
        lines.push(Line::default());
    }
    if let (BenchKind::Check, Some(solution)) = (bench.kind, &test.prompt.solution) {
        let text = sanitize_cell(&solution.describe());
        lines.push(labeled_line("Lösung: ", text, theme::success()));
        lines.push(Line::default());
    }
    // Mehr Zeilen als die Fläche hoch ist, sind nie zu sehen.
    let visible = test.prompt.text.lines().take(usize::from(area.height));
    lines.extend(visible.map(|line| Line::from(sanitize_cell(line))));
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(
            panel_block()
                .title(styled_line(title, theme::bold().fg(Color::Magenta)))
                .border_style(theme::border(false)),
        ),
        area,
    );
}

/// Spalte mit der Fensterbreite, ab der sie Platz hat.
type Column<T> = (u16, &'static str, Constraint, fn(&T) -> String);

fn draw_results(frame: &mut Frame, area: Rect, state: &mut TuiState) {
    let bench = &mut state.bench;
    let name = match bench.kind {
        BenchKind::Speed => "Letzte Ergebnisse",
        BenchKind::Check => "Letzte Prüfungen",
    };
    let title = format!(" {} ({}) ", state.mode.title(name), bench.results_len());
    let focused = bench.focus == BenchFocus::Results;
    if bench.results_len() == 0 {
        let text = if bench.waiting {
            "Ergebnisse werden gelesen …"
        } else {
            "Noch keine Ergebnisse."
        };
        frame.render_widget(
            Paragraph::new(text).style(theme::muted()).block(
                panel_block()
                    .title(styled_line(title, theme::accent_bold()))
                    .border_style(theme::border(focused)),
            ),
            area,
        );
        return;
    }
    if bench.kind == BenchKind::Check {
        let columns: [Column<CheckRow>; 7] = [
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
            (0, "Gekürzt", Constraint::Length(7), |row| {
                row.tally.cut.to_string()
            }),
            (118, "Falsche Aufgaben", Constraint::Fill(3), |row| {
                row.wrong_tasks.clone()
            }),
        ];
        let table = &mut bench.checks_table;
        draw_rows(frame, area, title, &columns, &bench.checks, table, focused);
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
            let busy = if row.disturbed == Disturbed::Yes {
                " !"
            } else {
                ""
            };
            row.generation.map_or_else(
                || "–".to_owned(),
                |stat| {
                    let (mean, deviation) = (Some(stat.mean), Some(stat.deviation));
                    format!("{} ±{}{busy}", decimal(mean, 1), decimal(deviation, 1))
                },
            )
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
    let table = &mut bench.results_table;
    draw_rows(frame, area, title, &columns, &bench.results, table, focused);
}

fn draw_rows<T>(
    frame: &mut Frame,
    area: Rect,
    title: String,
    columns: &[Column<T>],
    results: &[T],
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
    let mut first = Line::from(format!(" {}", sanitize_cell(&parts.join(" · "))));
    if row.disturbed == Disturbed::Yes {
        let warning = " ! andere Anfragen liefen mit ·";
        first
            .spans
            .insert(0, Span::styled(warning, theme::warning_bold()));
    }
    let settings = format!(" {}", sanitize_cell(&row.settings));
    let lines = vec![first, styled_line(settings, theme::muted())];
    frame.render_widget(Paragraph::new(lines), area);
}

fn draw_check_detail(frame: &mut Frame, area: Rect, bench: &BenchState) {
    let selected = bench.checks_table.selected();
    let Some(row) = selected.and_then(|index| bench.checks.get(index)) else {
        return;
    };
    // Die Fehler zuerst: rechts wird auf schmalen Fenstern abgeschnitten.
    let mut parts = Vec::new();
    for (label, names) in [("Falsch", &row.wrong_tasks), ("Gekürzt", &row.cut_tasks)] {
        if !names.is_empty() {
            parts.push(format!("{label}: {names}"));
        }
    }
    parts.push(format!("{} Aufgaben", row.tasks));
    parts.push(format!("Läufe: {}", row.runs));
    parts.push(format!("bis {} Token", row.max_tokens));
    parts.push(row.date.clone());
    parts.push(format!("llama.cpp {}", row.build));
    let lines = vec![
        Line::from(format!(" {}", sanitize_cell(&parts.join(" · ")))),
        styled_line(format!(" {}", sanitize_cell(&row.settings)), theme::muted()),
    ];
    frame.render_widget(Paragraph::new(lines), area);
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

fn decimal(value: Option<f64>, places: usize) -> String {
    value.map_or_else(
        || "–".to_owned(),
        |value| format!("{value:.places$}").replace('.', ","),
    )
}
