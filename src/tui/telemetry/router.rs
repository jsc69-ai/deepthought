//! Bereiche Modell/Router und Slots.

use super::*;
use crate::telemetry::SlotTelemetry;

const PAUSED_TEXT: &str = "Pausiert während der Messung.";

pub(in crate::tui) fn router_text_lines(snapshot: &TelemetrySnapshot) -> usize {
    match &snapshot.model {
        ModelTelemetry::Paused | ModelTelemetry::NoModel => 1,
        ModelTelemetry::MultipleModels(_) => 2,
        ModelTelemetry::Model { metrics, .. } => match metrics {
            Ok(_) => 5,
            Err(_) => 2,
        },
    }
}

pub(in crate::tui) fn router_full_height(snapshot: &TelemetrySnapshot) -> u16 {
    let sparklines = match &snapshot.model {
        ModelTelemetry::Model { metrics: Ok(_), .. } => 2,
        _ => 0,
    };
    (router_text_lines(snapshot) + sparklines + 2) as u16
}

pub(in crate::tui) fn telemetry_slot_line_count(snapshot: &TelemetrySnapshot) -> usize {
    match &snapshot.model {
        ModelTelemetry::Model {
            slots: Ok(slots), ..
        } => slots.len().max(1),
        _ => 1,
    }
}

pub(in crate::tui) fn draw_router_panel(
    frame: &mut Frame,
    area: Rect,
    snapshot: &TelemetrySnapshot,
    state: &TuiState,
) {
    let block = telemetry_panel(" Modell / Router ".to_owned(), Color::Cyan);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    match &snapshot.model {
        ModelTelemetry::Paused => {
            lines.push(styled_line(PAUSED_TEXT, theme::warning()));
        }
        ModelTelemetry::NoModel => {
            lines.push(styled_line("Kein Modell geladen.", theme::warning_bold()));
        }
        ModelTelemetry::MultipleModels(ids) => {
            lines.push(Line::from(vec![
                Span::styled("Mehrere Modelle aktiv: ", theme::warning_bold()),
                Span::styled(ids.join(", "), theme::warning()),
            ]));
            lines.push(styled_line(
                "Router-Metriken werden nicht abgefragt.",
                theme::muted(),
            ));
        }
        ModelTelemetry::Model {
            id,
            state,
            runtime_seconds,
            metrics,
            slots: _,
        } => {
            let state_color = match state {
                ModelState::Loaded => Color::Green,
                ModelState::Loading => Color::Yellow,
                ModelState::Sleeping => Color::Blue,
                _ => Color::Gray,
            };
            let runtime = runtime_seconds
                .map(format_duration)
                .unwrap_or_else(|| "unbekannt".to_owned());
            lines.push(Line::from(vec![
                Span::styled(id.clone(), theme::accent_bold()),
                Span::raw(" "),
                Span::styled(
                    format!("[{}]", state.as_str()),
                    Style::new().fg(state_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("  ·  Laufzeit: {runtime}"), theme::muted()),
            ]));

            match metrics {
                Ok(metrics) => {
                    lines.push(Line::from(vec![
                        Span::styled("Anfragen  ", theme::muted()),
                        Span::styled(
                            format!("{} aktiv", format_opt_u64(metrics.requests_processing)),
                            theme::warning(),
                        ),
                        Span::raw(" · "),
                        Span::styled(
                            format!("{} wartend", format_opt_u64(metrics.requests_deferred)),
                            theme::warning(),
                        ),
                        Span::raw(" · Busy/Decode "),
                        Span::styled(
                            format_opt_f64(metrics.busy_slots_per_decode, 2, ""),
                            theme::accent(),
                        ),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("Ø-Durchsatz ", theme::muted()),
                        Span::raw("Prompt "),
                        Span::styled(
                            format_opt_f64(
                                metrics.cumulative_prompt_tokens_per_second(),
                                1,
                                "tok/s",
                            ),
                            theme::accent(),
                        ),
                        Span::raw(" · Generierung "),
                        Span::styled(
                            format_opt_f64(
                                metrics.cumulative_predicted_tokens_per_second(),
                                1,
                                "tok/s",
                            ),
                            theme::success(),
                        ),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("Tokens    ", theme::muted()),
                        Span::raw(format!(
                            "Prompt {} · Cache {} · Generiert {}",
                            format_opt_u64(metrics.prompt_tokens_total),
                            format_opt_u64(metrics.prompt_tokens_cached_total),
                            format_opt_u64(metrics.predicted_tokens_total),
                        )),
                    ]));
                    lines.push(Line::from(vec![
                        Span::styled("          ", theme::muted()),
                        Span::raw(format!(
                            "Decode {} · Max. Sequenz {}",
                            format_opt_u64(metrics.decode_total),
                            format_opt_u64(metrics.max_sequence_tokens),
                        )),
                    ]));
                }
                Err(error) => {
                    lines.push(
                        Line::from(format!("Router-Metriken: nicht verfügbar: {error}"))
                            .style(theme::error()),
                    );
                }
            }
        }
    }

    let mut rows = RowStack::new(inner);
    let text_height = (lines.len() as u16).min(inner.height);
    if let Some(text_area) = rows.take(text_height) {
        frame.render_widget(Paragraph::new(lines), text_area);
    }

    // Bei nur einer freien Zeile hat die Generierung Vorrang.
    if inner.height - text_height >= 2
        && let Some(row) = rows.take(1)
    {
        draw_inline_sparkline(
            frame,
            row,
            "Prompt tok/s      ",
            &state.telemetry_prompt_history,
            Color::Cyan,
            10,
            state.colors,
        );
    }
    if let Some(row) = rows.take(1) {
        draw_inline_sparkline(
            frame,
            row,
            "Generierung tok/s ",
            &state.telemetry_gen_history,
            Color::Green,
            10,
            state.colors,
        );
    }
}

pub(in crate::tui) fn draw_slots_panel(
    frame: &mut Frame,
    area: Rect,
    snapshot: &TelemetrySnapshot,
) {
    let title = match &snapshot.model {
        ModelTelemetry::Model {
            slots: Ok(slots), ..
        } => {
            let active = slots.iter().filter(|slot| slot.is_processing).count();
            format!(" Slots · {active}/{} aktiv ", slots.len())
        }
        _ => " Slots ".to_owned(),
    };
    let block = telemetry_panel(title, Color::Green);
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width == 0 || inner.height == 0 {
        return;
    }

    let mut lines: Vec<Line<'static>> = Vec::new();
    match &snapshot.model {
        ModelTelemetry::Paused => {
            lines.push(styled_line(PAUSED_TEXT, theme::muted()));
        }
        ModelTelemetry::NoModel => {
            lines.push(styled_line("Kein Modell geladen.", theme::muted()));
        }
        ModelTelemetry::MultipleModels(_) => {
            lines.push(styled_line(
                "Mehrere Modelle aktiv; Slots werden nicht abgefragt.",
                theme::warning(),
            ));
        }
        ModelTelemetry::Model { slots, .. } => match slots {
            Ok(slots) => {
                if slots.is_empty() {
                    lines.push(styled_line("Keine Slots gemeldet.", theme::muted()));
                }
                let compact = inner.width < 72;
                let decoded_label = if compact { "Gen." } else { "Generiert" };
                let context = |slot: &SlotTelemetry| {
                    format!(
                        "{}/{}",
                        format_opt_u64(slot.n_prompt_tokens),
                        format_opt_u64(slot.n_ctx)
                    )
                };
                let decoded = |slot: &SlotTelemetry| format_opt_u64(slot.n_decoded);
                // Gleich breite Zahlen, damit alle Balken gleich lang sind.
                let widest = |text: &dyn Fn(&SlotTelemetry) -> String| {
                    let widths = slots.iter().map(|slot| text(slot).chars().count());
                    widths.max().unwrap_or(0)
                };
                let context_width = widest(&context);
                let decoded_width = widest(&decoded);
                for slot in slots {
                    let status_color = if slot.is_processing {
                        Color::Green
                    } else {
                        Color::Gray
                    };
                    let status_text = if slot.is_processing { "aktiv" } else { "frei" };
                    let dot = if slot.is_processing { "●" } else { "○" };
                    let context = format!("{:>context_width$}", context(slot));
                    let decoded = format!("{:>decoded_width$}", decoded(slot));
                    let slot_label = format!("Slot {} ", slot.id);
                    let fixed_width = 2
                        + slot_label.chars().count()
                        + 5
                        + " Kontext ".chars().count()
                        + 2
                        + 1
                        + context.chars().count()
                        + 1
                        + decoded_label.chars().count()
                        + 1
                        + decoded.chars().count();
                    let bar_width = usize::from(inner.width).saturating_sub(fixed_width);
                    let filled = match (slot.n_prompt_tokens, slot.n_ctx) {
                        (Some(used), Some(total)) if total > 0 => {
                            let ratio = used.min(total) as f64 / total as f64;
                            (ratio * bar_width as f64).round() as usize
                        }
                        _ => 0,
                    }
                    .min(bar_width);
                    let bar = format!("[{}{}]", "█".repeat(filled), "░".repeat(bar_width - filled));
                    lines.push(Line::from(vec![
                        Span::styled(dot, Style::new().fg(status_color)),
                        Span::raw(" "),
                        Span::styled(slot_label, theme::text_bold()),
                        Span::styled(format!("{status_text:<5}"), Style::new().fg(status_color)),
                        Span::raw(" Kontext "),
                        Span::styled(bar, Style::new().fg(status_color)),
                        Span::raw(format!(" {context} {decoded_label} {decoded}")),
                    ]));
                }
            }
            Err(error) => {
                lines.push(
                    Line::from(format!("Slots: nicht verfügbar: {error}")).style(theme::error()),
                );
            }
        },
    }

    frame.render_widget(Paragraph::new(lines), inner);
}
