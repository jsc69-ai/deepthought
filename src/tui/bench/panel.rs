//! Rechtes Feld: Prompt oder Ausgabe des Modells, blätterbar.

use super::*;
use crate::bench::{CutCause, Reply, Solution, Stat, Tally, Verdict};

/// Wovon der umgebrochene Text stammt.
#[derive(PartialEq, Eq)]
struct Source {
    kind: BenchKind,
    test: String,
    /// Durchlauf der gezeigten Ausgabe; `None` beim Prompt.
    run: Option<usize>,
}

#[derive(Default)]
pub(super) struct TextPanel {
    /// Ausgabe statt Prompt zeigen, sofern es eine gibt.
    pub(super) show_output: bool,
    run: usize,
    pub(super) offset: usize,
    /// Größe beim letzten Zeichnen; Grundlage für Tasten und Maus.
    visible: usize,
    width: usize,
    source: Option<Source>,
    /// Umgebrochen; eigene Prompts sind bis 1 MiB groß, daher nur bei Bedarf neu.
    lines: Vec<Line<'static>>,
    /// Der Inhalt hat sich geändert, ohne dass etwas anderes gewählt wurde.
    pub(super) stale: bool,
}

impl TextPanel {
    pub(super) fn total(&self) -> usize {
        self.lines.len()
    }

    pub(super) fn page(&self) -> usize {
        self.visible.max(1)
    }

    pub(super) fn max_offset(&self) -> usize {
        self.lines.len().saturating_sub(self.visible)
    }

    pub(super) fn scroll_to(&mut self, offset: usize) {
        self.offset = offset.min(self.max_offset());
    }
}

/// Fläche, mit der die Scrollbalken-Funktionen rechnen: Sie erwarten unter dem
/// Rahmen eine Kopfzeile, die es hier nicht gibt.
pub(super) fn panel_scroll_area(area: Rect) -> Rect {
    Rect::new(
        area.x,
        area.y.saturating_sub(1),
        area.width,
        area.height + 1,
    )
}

impl BenchState {
    /// Ausgaben der gewählten Aufgabe aus der letzten Prüfung.
    fn selected_replies(&self) -> &[Reply] {
        let name = match (self.kind, self.selected_test()) {
            (BenchKind::Check, Some(test)) => &test.prompt.name,
            _ => return &[],
        };
        let found = self.replies.iter().find(|(test, _)| test == name);
        found.map_or(&[], |(_, replies)| replies)
    }

    /// Bewertung einer Aufgabe in der letzten Prüfung.
    pub(super) fn reply_tally(&self, test: &str) -> Option<Tally> {
        let (_, replies) = self.replies.iter().find(|(name, _)| name == test)?;
        let mut tally = Tally::default();
        for reply in replies {
            tally.count(reply.verdict);
        }
        Some(tally)
    }

    /// Warum die einzige Antwort einer Aufgabe abgeschnitten wurde.
    pub(super) fn cut_cause(&self, test: &str) -> Option<CutCause> {
        match self.replies.iter().find(|(name, _)| name == test) {
            Some((_, replies)) if replies.len() == 1 => replies[0].cut_cause,
            _ => None,
        }
    }

    /// Mittlere Token/s beim Erzeugen in der letzten Prüfung.
    pub(super) fn reply_rate(&self, test: &str) -> Option<f64> {
        let (_, replies) = self.replies.iter().find(|(name, _)| name == test)?;
        let rates = replies
            .iter()
            .filter_map(|reply| reply.predicted_per_second);
        Stat::of(&rates.collect::<Vec<_>>()).map(|stat| stat.mean)
    }

    pub(super) fn output_shown(&self) -> bool {
        self.panel.show_output && !self.selected_replies().is_empty()
    }

    pub(super) fn add_reply(&mut self, test: String, reply: Reply) {
        match self.replies.iter_mut().find(|(name, _)| *name == test) {
            Some((_, replies)) => replies.push(reply),
            None => self.replies.push((test, vec![reply])),
        }
        self.panel.stale = true;
    }

    pub(super) fn toggle_output(&mut self) {
        if self.kind == BenchKind::Speed {
            let text = "Ausgaben gibt es nur bei der Richtigkeitsprüfung (m).";
            self.notice = Some(Notice::info(text));
        } else if self.selected_replies().is_empty() {
            let text = "Zu dieser Aufgabe gibt es noch keine Ausgabe.";
            self.notice = Some(Notice::info(text));
        } else {
            self.panel.show_output = !self.panel.show_output;
        }
    }

    /// Anderer Durchlauf derselben Aufgabe.
    pub(super) fn change_reply(&mut self, delta: isize) {
        let last = self.selected_replies().len().saturating_sub(1);
        self.panel.run = self
            .panel
            .run
            .min(last)
            .saturating_add_signed(delta)
            .min(last);
    }

    /// Umgebrochener Inhalt des Felds.
    fn panel_lines(
        &self,
        test: &BenchTest,
        reply: Option<&Reply>,
        width: usize,
    ) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let mut add = |text: &str, style: Style| {
            let wrapped = wrap_text(text, width).into_iter();
            lines.extend(wrapped.map(|line| styled_line(line, style)));
        };
        let expected = match (self.kind, &test.prompt.solution) {
            (BenchKind::Check, Some(solution)) => Some(solution),
            _ => None,
        };
        if let Some(reply) = reply {
            match reply.verdict {
                Verdict::Correct => add("✓ richtig", theme::success()),
                Verdict::Wrong => add("✗ falsch", theme::error_bold()),
                Verdict::Cut => {
                    let cause = match reply.cut_cause {
                        Some(CutCause::Loop) => {
                            "Schleife, am Ende steht immer wieder derselbe Text"
                        }
                        Some(CutCause::ServerLimit) => {
                            "vor der eingestellten Länge beendet, Kontext (ctx-size) voll oder n-predict zu klein"
                        }
                        Some(CutCause::Length) | None => "Höchstlänge erreicht",
                    };
                    add(&format!("~ gekürzt: {cause}"), theme::warning_bold());
                    if reply.solution_seen {
                        add("Die Lösung kommt im Text schon vor.", theme::warning());
                    }
                }
            }
            if let Some(expected) = expected {
                add(
                    &format!("Lösung:  {}", expected.describe()),
                    theme::success(),
                );
                let given = match (&reply.given, expected) {
                    (Some(given), _) => given,
                    (None, Solution::Entities) => "siehe JSON in der Ausgabe",
                    (None, Solution::Answers(_)) => "– (keine Zeile mit ANSWER)",
                };
                add(&format!("Antwort: {given}"), theme::bold());
            }
            add(
                &format!(
                    "Tempo:   {} Token/s · {} Token · Einlesen {} Token/s",
                    decimal(reply.predicted_per_second, 1),
                    reply.predicted_tokens,
                    decimal(reply.prompt_per_second, 0)
                ),
                Style::new(),
            );
            add("", Style::new());
            if !reply.thinking.is_empty() {
                add("Überlegungen:", theme::muted());
                add(&reply.thinking, theme::muted());
                add("", Style::new());
            }
            if reply.text.is_empty() {
                add("(keine Ausgabe außer den Überlegungen)", theme::muted());
            } else {
                add(&reply.text, Style::new());
            }
            return lines;
        }
        let failure = self.run.as_ref().and_then(|run| {
            let prompts = &run.plan.prompts;
            let index = prompts.iter().position(|p| p.name == test.prompt.name)?;
            run.results[index].as_ref()?.as_ref().err()
        });
        if let Some(message) = failure {
            add(message, theme::error_bold());
            add("", Style::new());
        }
        if let Some(expected) = expected {
            add(
                &format!("Lösung: {}", expected.describe()),
                theme::success(),
            );
            add("", Style::new());
        }
        add(&test.prompt.text, Style::new());
        lines
    }
}

pub(super) fn draw_panel(frame: &mut Frame, area: Rect, bench: &mut BenchState) {
    let Some(test) = bench.selected_test() else {
        return;
    };
    let replies = bench.selected_replies();
    let run = bench
        .output_shown()
        .then(|| bench.panel.run.min(replies.len() - 1));
    let title = match run {
        Some(run) => format!(
            " Ausgabe · {} · Lauf {} von {} ",
            sanitize_cell(&test.prompt.name),
            run + 1,
            replies.len()
        ),
        None => format!(" Prompt · {} ", sanitize_cell(&test.prompt.source)),
    };
    let source = Source {
        kind: bench.kind,
        test: test.prompt.name.clone(),
        run,
    };
    // Rahmen und die Spalte des Scrollbalkens.
    let width = usize::from(area.width.saturating_sub(3)).max(1);
    let changed = bench.panel.source.as_ref() != Some(&source);
    if changed || bench.panel.stale || bench.panel.width != width {
        let lines = bench.panel_lines(test, run.map(|run| &replies[run]), width);
        let panel = &mut bench.panel;
        panel.lines = lines;
        panel.width = width;
        panel.stale = false;
        if changed {
            panel.offset = 0;
            panel.source = Some(source);
        }
    }
    let focused = bench.focus == BenchFocus::Text;
    let panel = &mut bench.panel;
    panel.visible = usize::from(area.height.saturating_sub(2));
    panel.scroll_to(panel.offset);
    let shown = panel.lines.iter().skip(panel.offset).take(panel.visible);
    frame.render_widget(
        Paragraph::new(shown.cloned().collect::<Vec<_>>()).block(
            panel_block()
                .title(styled_line(title, theme::bold().fg(Color::Magenta)))
                .border_style(theme::border(focused)),
        ),
        area,
    );
    draw_table_scrollbar(frame, panel_scroll_area(area), panel.total(), panel.offset);
}
