//! Gemeinsame Zeichenbausteine: Dialoge, Tabellenstil, Scrollbalken, Textaufbereitung.

use super::*;

/// Rahmen aller Bereiche und Dialoge.
pub(in crate::tui) fn panel_block<'a>() -> Block<'a> {
    Block::bordered().border_type(BorderType::Rounded)
}

pub(in crate::tui) fn draw_popup_buttons(
    frame: &mut Frame,
    popup: Rect,
    confirm_label: &str,
    cancel_label: &str,
) {
    let (confirm_rect, cancel_rect) = popup_button_rects(popup, confirm_label, cancel_label);
    let style = theme::button();
    frame.render_widget(
        Paragraph::new(format!("[ {confirm_label} ]")).style(style),
        confirm_rect,
    );
    frame.render_widget(
        Paragraph::new(format!("[ {cancel_label} ]")).style(style),
        cancel_rect,
    );
}

pub(in crate::tui) fn draw_dialog_popup<'a>(
    frame: &mut Frame,
    popup: Rect,
    title: &str,
    content: Vec<Line<'a>>,
    confirm_label: &str,
    cancel_label: &str,
) {
    frame.render_widget(Clear, popup);
    let block = panel_block()
        .title(format!(" {title} "))
        .border_style(theme::warning());
    frame.render_widget(block, popup);
    let inner = popup_inner(popup);
    let content_area = Rect::new(
        inner.x,
        inner.y,
        inner.width,
        inner.height.saturating_sub(1),
    );
    frame.render_widget(
        Paragraph::new(content).wrap(Wrap { trim: true }),
        content_area,
    );
    draw_popup_buttons(frame, popup, confirm_label, cancel_label);
}

pub(in crate::tui) fn sanitize_cell(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            character if character.is_control() => output.push('?'),
            character => output.push(character),
        }
    }
    output
}

pub(in crate::tui) fn focused_table_style(focused: bool) -> Style {
    if focused {
        theme::highlight()
    } else {
        Style::new()
    }
}

pub(in crate::tui) fn table_visible_rows(area: Rect) -> usize {
    usize::from(area.height.saturating_sub(3))
}

pub(in crate::tui) fn scrollbar_area_for_list(area: Rect, total: usize) -> Option<Rect> {
    let viewport = table_visible_rows(area);
    if viewport == 0 || total <= viewport || area.width < 3 {
        return None;
    }
    Some(Rect::new(
        area.x + area.width - 2,
        area.y + 2,
        1,
        area.height.saturating_sub(3),
    ))
}

/// Listenanfang, wenn der Scrollbalken in Zeile `row` angefasst wird.
pub(in crate::tui) fn scrollbar_jump(list: Rect, total: usize, row: u16) -> Option<usize> {
    let track = scrollbar_area_for_list(list, total)?;
    let last = usize::from(track.height.saturating_sub(1)).max(1);
    let position = usize::from(row.saturating_sub(track.y)).min(last);
    let hidden = total.saturating_sub(table_visible_rows(list));
    Some((hidden * position + last / 2) / last)
}

pub(in crate::tui) fn scrollbar_thumb_bounds(
    track_len: usize,
    viewport: usize,
    total: usize,
    offset: usize,
) -> (usize, usize) {
    if track_len == 0 {
        return (0, 0);
    }
    let max_position = total.saturating_sub(1);
    let start_position = offset.min(max_position);
    let max_viewport_position = max_position.saturating_add(viewport);
    if max_viewport_position == 0 {
        return (0, track_len);
    }
    let thumb_len = ((viewport.saturating_mul(track_len) + max_viewport_position / 2)
        / max_viewport_position)
        .clamp(1, track_len);
    let thumb_start = ((start_position.saturating_mul(track_len) + max_viewport_position / 2)
        / max_viewport_position)
        .min(track_len - thumb_len);
    (thumb_start, thumb_len)
}

pub(in crate::tui) fn scrollbar_offset_for_thumb_start(
    track_len: usize,
    thumb_len: usize,
    max_offset: usize,
    thumb_start: usize,
) -> usize {
    let max_thumb_start = track_len.saturating_sub(thumb_len);
    if max_thumb_start == 0 {
        return 0;
    }
    let thumb_start = thumb_start.min(max_thumb_start);
    (thumb_start
        .saturating_mul(max_offset)
        .saturating_add(max_thumb_start / 2)
        / max_thumb_start)
        .min(max_offset)
}

pub(in crate::tui) fn draw_table_scrollbar(
    frame: &mut Frame,
    area: Rect,
    total: usize,
    offset: usize,
) {
    let Some(scrollbar_area) = scrollbar_area_for_list(area, total) else {
        return;
    };
    let viewport = table_visible_rows(area);
    let mut scrollbar_state = ScrollbarState::new(total)
        .position(offset)
        .viewport_content_length(viewport);
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
        .begin_symbol(None)
        .end_symbol(None)
        .thumb_symbol("█")
        .track_symbol(Some("│"))
        .thumb_style(theme::text_bold())
        .track_style(theme::muted());
    frame.render_stateful_widget(scrollbar, scrollbar_area, &mut scrollbar_state);
}

/// Bricht `text` an Wortgrenzen um, Einrückungen bleiben. Zum Blättern: Anders
/// als bei `Wrap` steht danach fest, wie viele Zeilen es sind.
pub(in crate::tui) fn wrap_text(text: &str, width: usize) -> Vec<String> {
    let cells = |character: char| Span::raw(&*character.encode_utf8(&mut [0; 4])).width();
    let mut lines = Vec::new();
    // `lines` liefert für einen leeren Text nichts, hier ist es eine Leerzeile.
    for line in text.lines().chain(text.is_empty().then_some("")) {
        let line = sanitize_cell(&line.replace('\t', "    "));
        let mut current = String::new();
        let mut used = 0;
        let mut word_start = None;
        for character in line.chars() {
            let size = cells(character);
            if used + size > width && !current.is_empty() {
                if character == ' ' {
                    lines.push(std::mem::take(&mut current));
                    used = 0;
                    word_start = None;
                    continue;
                }
                let rest = word_start.map_or_else(String::new, |start| current.split_off(start));
                lines.push(std::mem::replace(&mut current, rest));
                used = current.chars().map(cells).sum();
                word_start = None;
            }
            current.push(character);
            used += size;
            if character == ' ' && !current.trim_start().is_empty() {
                word_start = Some(current.len());
            }
        }
        lines.push(current);
    }
    lines
}

/// Zeilen, die `text` mit Umbruch an Wortgrenzen braucht. Wörter, die länger als
/// eine Zeile sind (etwa Pfade), beginnen neu und werden hart getrennt.
pub(in crate::tui) fn estimate_wrapped_lines(text: &str, width: usize) -> usize {
    let width = width.max(1);
    text.lines()
        .map(|line| {
            let (mut lines, mut used, mut gap) = (1, 0, 0);
            for word in line.split(' ') {
                let length = word.chars().count();
                if length > 0 {
                    if used > 0 && used + gap + length > width {
                        lines += 1;
                        used = 0;
                    }
                    let end = if used > 0 {
                        used + gap + length
                    } else {
                        length
                    };
                    lines += (end - 1) / width;
                    used = (end - 1) % width + 1;
                    gap = 0;
                }
                gap += 1;
            }
            lines
        })
        .sum::<usize>()
        .max(1)
}

/// Verteilt Tastenhinweise (durch drei Leerzeichen getrennt) auf so viele Zeilen
/// wie nötig; umgebrochen wird nur zwischen zwei Hinweisen.
pub(in crate::tui) fn wrap_hints(hints: &str, width: usize) -> Vec<String> {
    const GAP: &str = "   ";
    let mut lines: Vec<String> = Vec::new();
    for hint in hints.split(GAP) {
        match lines.last_mut() {
            Some(line) if line.chars().count() + GAP.len() + hint.chars().count() <= width => {
                line.push_str(GAP);
                line.push_str(hint);
            }
            _ => lines.push(hint.to_owned()),
        }
    }
    lines
}

/// Tastenhinweise („Taste: Wirkung“) umbrochen und mit betonten Tasten.
pub(in crate::tui) fn hint_lines(hints: &str, width: usize) -> Vec<Line<'static>> {
    let hint_spans = |hint: &str| match hint.split_once(": ") {
        Some((keys, effect)) => vec![
            Span::styled(format!("{keys}:"), theme::accent_bold()),
            Span::raw(format!(" {effect}")),
        ],
        None => vec![Span::raw(hint.to_owned())],
    };
    wrap_hints(hints, width)
        .iter()
        .map(|line| {
            let mut spans = Vec::new();
            for hint in line.split("   ") {
                if !spans.is_empty() {
                    spans.push(Span::raw("   "));
                }
                spans.extend(hint_spans(hint));
            }
            Line::from(spans)
        })
        .collect()
}

pub(in crate::tui) fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let value = bytes as f64;
    if value >= GIB {
        format!("{:.2} GiB", value / GIB)
    } else if value >= MIB {
        format!("{:.1} MiB", value / MIB)
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Eine Zeile in einem Stil.
pub(in crate::tui) fn styled_line<'a>(text: impl Into<Cow<'a, str>>, style: Style) -> Line<'a> {
    Line::from(Span::styled(text, style))
}

/// „Beschriftung: Wert“ mit hervorgehobenem Wert.
pub(in crate::tui) fn labeled_line<'a>(
    label: &'a str,
    value: impl Into<Cow<'a, str>>,
    style: Style,
) -> Line<'a> {
    Line::from(vec![Span::raw(label), Span::styled(value, style)])
}

/// Hängt die Fehlermeldung an, falls es eine gibt.
pub(in crate::tui) fn push_error(lines: &mut Vec<Line<'_>>, error: &Option<String>, style: Style) {
    if let Some(error) = error {
        lines.push(styled_line(sanitize_cell(error), style));
    }
}

/// Kopfzeile der Vollbild-Ansichten: Programm, Ansicht, Router (nur breit), Status.
pub(in crate::tui) fn draw_view_header(
    frame: &mut Frame,
    area: Rect,
    view: &'static str,
    router_url: &str,
    status: &'static str,
    status_color: Color,
) {
    let mut spans = vec![
        Span::styled(" DeepThought ", theme::highlight()),
        Span::styled(view, theme::accent_bold()),
    ];
    if !router_url.is_empty() && area.width >= 80 {
        spans.push(Span::styled(format!("· {router_url} "), theme::muted()));
    }
    spans.push(Span::styled(status, theme::bold().fg(status_color)));
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

/// Fußzeile mit Tastenhinweisen.
pub(in crate::tui) fn draw_footer<'a>(frame: &mut Frame, area: Rect, content: impl Into<Text<'a>>) {
    frame.render_widget(Paragraph::new(content).style(theme::text()), area);
}

/// Hinweis anstelle der Ansicht, wenn das Terminal zu klein ist.
pub(in crate::tui) fn draw_too_small(frame: &mut Frame, area: Rect, message: String) {
    frame.render_widget(
        Paragraph::new(message)
            .wrap(Wrap { trim: true })
            .alignment(Alignment::Center)
            .style(theme::bold()),
        area,
    );
}
