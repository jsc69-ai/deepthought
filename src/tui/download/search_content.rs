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
    let has_selection = !download.search_results.is_empty();
    // Ein Leerabstand plus Auswahlzeile und drei Detailzeilen unter der Liste.
    let detail_height = if has_selection { 5 } else { 0 };
    let capacity = height
        .saturating_sub(2 + error_lines + detail_height)
        .max(1);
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
    if let Some(summary) = download.search_results.get(download.selected_result) {
        lines.push(Line::from(""));
        lines.push(labeled_line(
            "Auswahl: ",
            clip_download_text(&summary.id, width.saturating_sub(9)),
            theme::accent_bold(),
        ));
        for detail in search_result_detail_lines(summary, width) {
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
