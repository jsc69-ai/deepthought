//! Inhalt während Suche und Repository-Auswahl.

use super::*;

pub(super) fn search_input_lines(download: &DownloadState, lines: &mut Vec<Line<'static>>) {
    lines.push(styled_line(
        "GGUF-Modelle bei HuggingFace suchen",
        theme::accent_bold(),
    ));
    lines.push(Line::from(""));
    lines.push(labeled_line(
        "Suche (z. B. qwen4): ",
        format!("{}▏", sanitize_cell(&download.search_input)),
        theme::accent_bold(),
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(
        "Die Suche fragt die HuggingFace-Models-API mit GGUF-Filter ab.",
    ));
    push_error(lines, &download.error, theme::error_bold());
}

pub(super) fn searching_lines(download: &DownloadState, lines: &mut Vec<Line<'static>>) {
    lines.push(styled_line(
        format!(
            "Suche nach '{}' läuft ...",
            sanitize_cell(download.search_input.trim())
        ),
        theme::warning_bold(),
    ));
    lines.push(Line::from(""));
    lines.push(Line::from("Bitte warten; Esc bricht die Suche ab."));
    push_error(lines, &download.error, theme::error());
}

/// So viele Treffer bleiben auch bei wenig Höhe sichtbar.
const MIN_RESULT_ROWS: usize = 4;

pub(super) fn repo_results_lines(
    download: &DownloadState,
    lines: &mut Vec<Line<'static>>,
    height: usize,
    width: usize,
) {
    lines.push(styled_line(
        format!(
            "GGUF-Treffer für '{}' ({})",
            sanitize_cell(download.search_input.trim()),
            download.search_results.len()
        ),
        theme::accent_bold(),
    ));
    lines.push(Line::from(""));
    let error_lines = download
        .error
        .as_deref()
        .map(|error| estimate_wrapped_lines(&sanitize_cell(error), width.max(1)))
        .unwrap_or(0);
    let available = height.saturating_sub(2 + error_lines);
    // Leerzeile und Auswahlzeile, dann die Details. Wird es eng, behält die
    // Liste ein paar Zeilen und die unteren Details entfallen.
    let mut details = download
        .search_results
        .get(download.selected_result)
        .map(|summary| search_result_detail_lines(summary, download.memory, width))
        .unwrap_or_default();
    let list_minimum = download.search_results.len().min(MIN_RESULT_ROWS);
    details.truncate(available.saturating_sub(2 + list_minimum));
    let detail_height = if details.is_empty() {
        0
    } else {
        2 + details.len()
    };
    let capacity = available.saturating_sub(detail_height).max(1);
    let (start, end) = visible_download_window(
        download.search_results.len(),
        download.selected_result,
        capacity,
    );
    for (index, summary) in download
        .search_results
        .iter()
        .enumerate()
        .skip(start)
        .take(end.saturating_sub(start))
    {
        lines.push(search_result_line(
            summary,
            index == download.selected_result,
            width,
        ));
    }
    if let Some(summary) = download.search_results.get(download.selected_result)
        && !details.is_empty()
    {
        lines.push(Line::from(""));
        lines.push(labeled_line(
            "Auswahl: ",
            clip_download_text(&summary.id, width.saturating_sub(9)),
            theme::accent_bold(),
        ));
        for detail in details {
            lines.push(styled_line(detail, theme::muted()));
        }
    }
    push_error(lines, &download.error, theme::error_bold());
}

pub(super) fn loading_repo_lines(download: &DownloadState, lines: &mut Vec<Line<'static>>) {
    lines.push(styled_line(
        format!(
            "Dateiliste für {} wird geladen ...",
            sanitize_cell(download.repo.as_deref().unwrap_or("?"))
        ),
        theme::warning_bold(),
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(
        "HuggingFace-Repository-Metadaten und GGUF-Dateien werden abgefragt.",
    ));
    push_error(lines, &download.error, theme::error());
}
