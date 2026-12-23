//! Textbausteine der Download-Ansicht.

use super::*;

pub(in crate::tui) fn download_progress_bar(done: u64, total: u64, width: usize) -> String {
    let ratio = if total > 0 {
        (done as f64 / total as f64).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = (ratio * width as f64).round() as usize;
    let filled = filled.min(width);
    format!(
        "[{}{}] {:>3}%",
        "#".repeat(filled),
        "-".repeat(width.saturating_sub(filled)),
        (ratio * 100.0).round() as u64
    )
}

pub(in crate::tui) fn visible_download_window(
    total: usize,
    selected: usize,
    capacity: usize,
) -> (usize, usize) {
    if total <= capacity || capacity == 0 {
        return (0, total.min(capacity));
    }
    let start = selected.saturating_sub(capacity.saturating_sub(1));
    (start, (start + capacity).min(total))
}

pub(in crate::tui) fn selected_download_line(text: String) -> Line<'static> {
    styled_line(text, theme::highlight())
}

/// Kürzt eine bereits bereinigte Zeile auf die sichtbare Breite und markiert
/// abgeschnittene Inhalte mit einem Ellipsenzeichen. So bleibt jede
/// Trefferzeile tatsächlich einzeilig, statt unstrukturiert umzubrechen.
pub(in crate::tui) fn clip_download_text(value: &str, width: usize) -> String {
    let clean = sanitize_cell(value);
    if width == 0 {
        return String::new();
    }
    if clean.chars().count() <= width {
        return clean;
    }
    if width == 1 {
        return "…".to_owned();
    }
    let mut clipped: String = clean.chars().take(width - 1).collect();
    clipped.push('…');
    clipped
}

pub(in crate::tui) fn download_field_line(
    label: &str,
    value: &str,
    selected: bool,
) -> Line<'static> {
    let value_text = format!("{value}▏");
    if selected {
        Line::from(vec![
            Span::styled(format!("> {label}: "), theme::button()),
            Span::styled(format!("[{value_text}]"), theme::highlight()),
        ])
    } else {
        Line::from(format!("  {label}: [{value_text}]"))
    }
}
