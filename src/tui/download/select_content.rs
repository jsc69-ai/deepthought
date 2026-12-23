//! Inhalt während Quantisierungsauswahl und Bestätigung.

use super::*;

pub(super) fn select_quant_lines(
    download: &DownloadState,
    lines: &mut Vec<Line<'static>>,
    height: usize,
) {
    lines.push(labeled_line(
        "Repository: ",
        sanitize_cell(download.repo.as_deref().unwrap_or("?")),
        theme::bold(),
    ));
    lines.push(Line::from(""));
    if let Some(files) = &download.repo_files {
        let error_lines = usize::from(download.error.is_some());
        let capacity = height.saturating_sub(5 + error_lines).max(1);
        let (start, end) =
            visible_download_window(files.quantizations.len(), download.selected_quant, capacity);
        for (index, quant) in files
            .quantizations
            .iter()
            .enumerate()
            .skip(start)
            .take(end.saturating_sub(start))
        {
            let shards = if quant.shards > 1 {
                format!("{} Shards", quant.shards)
            } else {
                "1 Datei".to_owned()
            };
            let text = format!(
                "  {}  ·  {}  ·  {}",
                quant.name,
                format_bytes(quant.total_size),
                shards
            );
            if index == download.selected_quant {
                lines.push(selected_download_line(format!("> {text}")));
            } else {
                lines.push(Line::from(text));
            }
        }
        let mmproj_name = download
            .selected_mmproj_file()
            .map(|file| file.file_name.clone())
            .unwrap_or_else(|| "ohne".to_owned());
        let mut mmproj_line = format!("mmproj (m wechselt): {}", sanitize_cell(&mmproj_name));
        if !files.mmproj_files.is_empty() {
            let available = files
                .mmproj_files
                .iter()
                .map(|file| file.file_name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            mmproj_line.push_str(&format!("  ·  verfügbar: {}", sanitize_cell(&available)));
        } else {
            mmproj_line.push_str("  ·  keine mmproj-Dateien im Repository");
        }
        lines.push(Line::from(mmproj_line));
    } else {
        lines.push(Line::from("Keine Dateiliste geladen."));
    }
    push_error(lines, &download.error, theme::error_bold());
}

pub(super) fn preparing_lines(download: &DownloadState, lines: &mut Vec<Line<'static>>) {
    lines.push(styled_line(
        "GGUF-Metadaten werden gelesen ...",
        theme::warning_bold(),
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(format!(
        "Repository: {}",
        sanitize_cell(download.repo.as_deref().unwrap_or("?"))
    )));
    if let Some(quant) = download.selected_quantization() {
        lines.push(Line::from(format!(
            "Quantisierung: {} · {}",
            quant.name,
            format_bytes(quant.total_size)
        )));
    }
    lines.push(Line::from(
        "Kontextlimit wird aus GGUF-Kopf, HuggingFace-Metadaten oder Standard 4096 ermittelt.",
    ));
    push_error(lines, &download.error, theme::error());
}

pub(super) fn confirming_lines(download: &DownloadState, lines: &mut Vec<Line<'static>>) {
    lines.push(styled_line(
        "Bestätigung geöffnet: Parameter prüfen und Download starten.",
        theme::accent_bold(),
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(format!(
        "Repository: {}",
        sanitize_cell(download.repo.as_deref().unwrap_or("?"))
    )));
    if let Some(quant) = download.selected_quantization() {
        lines.push(Line::from(format!(
            "Quantisierung: {} · {} · {} Shards",
            quant.name,
            format_bytes(quant.total_size),
            quant.shards
        )));
    }
    lines.push(Line::from(
        "Felder im Dialog bearbeiten; Esc schließt den Dialog ohne Download.",
    ));
}
