//! Inhalt der Download-Ansicht: Verteiler auf die Funktion der jeweiligen Phase.

use super::*;

pub(in crate::tui) fn download_content_lines(
    state: &TuiState,
    mut height: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let download = &state.download;
    let mut lines: Vec<Line<'static>> = Vec::new();
    let texts = state.mode.download_texts();
    if let Some(banner) = texts.banner {
        lines.push(styled_line(banner, theme::warning()));
        lines.push(Line::from(""));
        height = height.saturating_sub(estimate_wrapped_lines(banner, width) + 1);
    }
    match download.phase {
        DownloadUiPhase::SearchInput => search_input_lines(download, &mut lines),
        DownloadUiPhase::Searching => searching_lines(download, &mut lines),
        DownloadUiPhase::RepoResults => repo_results_lines(download, &mut lines, height, width),
        DownloadUiPhase::LoadingRepo => loading_repo_lines(download, &mut lines),
        DownloadUiPhase::SelectQuant => select_quant_lines(download, &mut lines, height, width),
        DownloadUiPhase::Preparing => preparing_lines(download, &mut lines),
        DownloadUiPhase::Confirming => confirming_lines(download, &mut lines),
        DownloadUiPhase::Downloading => downloading_lines(download, &mut lines),
        DownloadUiPhase::Finished => finished_lines(download, &mut lines, texts),
    }
    lines
}
