//! Darstellung der Download-Ansicht.

use super::*;

pub(super) fn download_confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, area.height.saturating_sub(2).clamp(18, 32))
}

pub(super) fn format_download_bytes(bytes: u64) -> String {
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

pub(super) fn download_progress_bar(done: u64, total: u64, width: usize) -> String {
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

pub(super) fn visible_download_window(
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

pub(super) fn selected_download_line(text: String) -> Line<'static> {
    Line::from(Span::styled(
        text,
        Style::new()
            .fg(Color::Black)
            .bg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    ))
}

/// Kürzt eine bereits bereinigte Zeile auf die sichtbare Breite und markiert
/// abgeschnittene Inhalte mit einem Ellipsenzeichen. So bleibt jede
/// Trefferzeile tatsächlich einzeilig, statt unstrukturiert umzubrechen.
pub(super) fn clip_download_text(value: &str, width: usize) -> String {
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

pub(super) fn compact_download_count(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.2}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

pub(super) fn search_result_meta_compact(summary: &RepoSummary) -> String {
    let mut parts = Vec::new();
    if let Some(pipeline) = &summary.pipeline_tag {
        parts.push(pipeline.clone());
    } else if let Some(library) = &summary.library_name {
        parts.push(library.clone());
    }
    if let Some(downloads) = summary.downloads {
        parts.push(format!("{} DL", compact_download_count(downloads)));
    }
    if let Some(likes) = summary.likes {
        parts.push(format!("{} ♥", compact_download_count(likes)));
    }
    if summary.gated {
        parts.push("gated".to_owned());
    }
    if summary.private {
        parts.push("privat".to_owned());
    }
    parts.join(" · ")
}

pub(super) fn search_result_line(
    summary: &RepoSummary,
    selected: bool,
    width: usize,
) -> Line<'static> {
    let prefix = if selected { "> " } else { "  " };
    let usable = width.saturating_sub(2);
    let id_clean = sanitize_cell(&summary.id);
    let meta_clean = sanitize_cell(&search_result_meta_compact(summary));
    let meta_len = meta_clean.chars().count();

    let (id_text, meta_text, gap_len) = if meta_clean.is_empty()
        || usable <= meta_len + 6
        || (id_clean.chars().count() + meta_len + 2) > usable
    {
        (
            clip_download_text(&id_clean, usable.max(1)),
            String::new(),
            0,
        )
    } else {
        let max_id = usable.saturating_sub(meta_len + 2);
        let id_clipped = clip_download_text(&id_clean, max_id);
        let gap = usable
            .saturating_sub(id_clipped.chars().count() + meta_len)
            .max(2);
        (id_clipped, meta_clean, gap)
    };

    let (id_style, meta_style) = if selected {
        (
            Style::new()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
            Style::new().fg(Color::Black).bg(Color::Cyan),
        )
    } else {
        (Style::new().fg(Color::White), Style::new().fg(Color::Gray))
    };

    let mut spans = vec![Span::raw(prefix.to_owned())];
    if selected {
        // Hintergrund auch für den Auswahlpfeil und die Lücke durchgehend füllen.
        spans = vec![Span::styled(
            format!("{prefix}{id_text}{}{meta_text}", " ".repeat(gap_len)),
            Style::new()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )];
        return Line::from(spans);
    }
    spans.push(Span::styled(id_text, id_style));
    if !meta_text.is_empty() {
        spans.push(Span::raw(" ".repeat(gap_len)));
        spans.push(Span::styled(meta_text, meta_style));
    }
    Line::from(spans)
}

pub(super) fn search_result_detail_lines(summary: &RepoSummary, width: usize) -> [String; 3] {
    let mut key_facts = Vec::new();
    if let Some(library) = &summary.library_name {
        key_facts.push(format!("Bibliothek: {}", sanitize_cell(library)));
    }
    if let Some(pipeline) = &summary.pipeline_tag {
        key_facts.push(format!("Pipeline: {}", sanitize_cell(pipeline)));
    }
    if summary.gated {
        key_facts.push("gated".to_owned());
    }
    if summary.private {
        key_facts.push("privat".to_owned());
    }
    if key_facts.is_empty() {
        key_facts.push("keine Angaben".to_owned());
    }

    let mut counts = Vec::new();
    if let Some(downloads) = summary.downloads {
        counts.push(format!("{downloads} Downloads"));
    }
    if let Some(likes) = summary.likes {
        counts.push(format!("{likes} Likes"));
    }
    if counts.is_empty() {
        counts.push("Downloads/Likes: keine Angaben".to_owned());
    }

    let tags = if summary.tags.is_empty() {
        "Tags: –".to_owned()
    } else {
        format!(
            "Tags: {}",
            summary
                .tags
                .iter()
                .map(|tag| sanitize_cell(tag))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };

    [
        clip_download_text(&format!("  {}", key_facts.join(" · ")), width),
        clip_download_text(&format!("  {}", counts.join(" · ")), width),
        clip_download_text(&format!("  {tags}"), width),
    ]
}

pub(super) fn download_content_lines(
    state: &TuiState,
    height: usize,
    width: usize,
) -> Vec<Line<'static>> {
    let download = &state.download;
    let mut lines: Vec<Line<'static>> = Vec::new();
    if state.dummy {
        lines.push(Line::from(Span::styled(
            "Dummy-Modus: HuggingFace-Suche und Repository-Abfragen sind echt; der Download ist eine SIMULATION (keine Datei, keine Registrierung).",
            Style::new().fg(Color::Yellow),
        )));
        lines.push(Line::from(""));
    }
    match download.phase {
        DownloadUiPhase::SearchInput => {
            lines.push(Line::from(Span::styled(
                "GGUF-Modelle bei HuggingFace suchen",
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::raw("Suche (z. B. qwen4): "),
                Span::styled(
                    format!("{}▏", sanitize_cell(&download.search_input)),
                    Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                ),
            ]));
            lines.push(Line::from(""));
            lines.push(Line::from(
                "Die Suche fragt die HuggingFace-Models-API mit GGUF-Filter ab.",
            ));
            if let Some(error) = &download.error {
                lines.push(Line::from(Span::styled(
                    sanitize_cell(error),
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                )));
            }
        }
        DownloadUiPhase::Searching => {
            lines.push(Line::from(Span::styled(
                format!(
                    "Suche nach '{}' läuft ...",
                    sanitize_cell(download.search_input.trim())
                ),
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from("Bitte warten; Esc bricht die Suche ab."));
            if let Some(error) = &download.error {
                lines.push(Line::from(Span::styled(
                    sanitize_cell(error),
                    Style::new().fg(Color::Red),
                )));
            }
        }
        DownloadUiPhase::RepoResults => {
            lines.push(Line::from(Span::styled(
                format!(
                    "GGUF-Treffer für '{}' ({})",
                    sanitize_cell(download.search_input.trim()),
                    download.search_results.len()
                ),
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            )));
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
                lines.push(Line::from(vec![
                    Span::raw("Auswahl: "),
                    Span::styled(
                        clip_download_text(&summary.id, width.saturating_sub(9)),
                        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                    ),
                ]));
                for detail in search_result_detail_lines(summary, width) {
                    lines.push(Line::from(Span::styled(
                        detail,
                        Style::new().fg(Color::Gray),
                    )));
                }
            }
            if let Some(error) = &download.error {
                lines.push(Line::from(Span::styled(
                    sanitize_cell(error),
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                )));
            }
        }
        DownloadUiPhase::LoadingRepo => {
            lines.push(Line::from(Span::styled(
                format!(
                    "Dateiliste für {} wird geladen ...",
                    sanitize_cell(download.repo.as_deref().unwrap_or("?"))
                ),
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(
                "HuggingFace-Repository-Metadaten und GGUF-Dateien werden abgefragt.",
            ));
            if let Some(error) = &download.error {
                lines.push(Line::from(Span::styled(
                    sanitize_cell(error),
                    Style::new().fg(Color::Red),
                )));
            }
        }
        DownloadUiPhase::SelectQuant => {
            lines.push(Line::from(vec![
                Span::raw("Repository: "),
                Span::styled(
                    sanitize_cell(download.repo.as_deref().unwrap_or("?")),
                    Style::new().add_modifier(Modifier::BOLD),
                ),
            ]));
            lines.push(Line::from(""));
            if let Some(files) = &download.repo_files {
                let error_lines = usize::from(download.error.is_some());
                let capacity = height.saturating_sub(5 + error_lines).max(1);
                let (start, end) = visible_download_window(
                    files.quantizations.len(),
                    download.selected_quant,
                    capacity,
                );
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
                        format_download_bytes(quant.total_size),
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
                let mut mmproj_line =
                    format!("mmproj (m wechselt): {}", sanitize_cell(&mmproj_name));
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
            if let Some(error) = &download.error {
                lines.push(Line::from(Span::styled(
                    sanitize_cell(error),
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                )));
            }
        }
        DownloadUiPhase::Preparing => {
            lines.push(Line::from(Span::styled(
                "GGUF-Metadaten werden gelesen ...",
                Style::new().fg(Color::Yellow).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(format!(
                "Repository: {}",
                sanitize_cell(download.repo.as_deref().unwrap_or("?"))
            )));
            if let Some(quant) = download.selected_quantization() {
                lines.push(Line::from(format!(
                    "Quantisierung: {} · {}",
                    quant.name,
                    format_download_bytes(quant.total_size)
                )));
            }
            lines.push(Line::from(
                "Kontextlimit wird aus GGUF-Kopf, HuggingFace-Metadaten oder Standard 4096 ermittelt.",
            ));
            if let Some(error) = &download.error {
                lines.push(Line::from(Span::styled(
                    sanitize_cell(error),
                    Style::new().fg(Color::Red),
                )));
            }
        }
        DownloadUiPhase::Confirming => {
            lines.push(Line::from(Span::styled(
                "Bestätigung geöffnet: Parameter prüfen und Download starten.",
                Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
            )));
            lines.push(Line::from(""));
            lines.push(Line::from(format!(
                "Repository: {}",
                sanitize_cell(download.repo.as_deref().unwrap_or("?"))
            )));
            if let Some(quant) = download.selected_quantization() {
                lines.push(Line::from(format!(
                    "Quantisierung: {} · {} · {} Shards",
                    quant.name,
                    format_download_bytes(quant.total_size),
                    quant.shards
                )));
            }
            lines.push(Line::from(
                "Felder im Dialog bearbeiten; Esc schließt den Dialog ohne Download.",
            ));
        }
        DownloadUiPhase::Downloading => {
            let plan = download.plan.as_ref();
            if let Some(plan) = plan {
                lines.push(Line::from(vec![
                    Span::raw("Modell: "),
                    Span::styled(
                        plan.model_id.clone(),
                        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                    ),
                    Span::raw(format!("  ·  Repository: {}", plan.repo)),
                ]));
            }
            if let Some(progress) = &download.progress {
                lines.push(Line::from(format!("Phase: {}", progress.phase.label())));
                lines.push(Line::from(format!(
                    "Gesamt: {} / {}  {}",
                    format_download_bytes(progress.overall_done),
                    format_download_bytes(progress.overall_total),
                    download_progress_bar(progress.overall_done, progress.overall_total, 24)
                )));
                lines.push(Line::from(format!(
                    "Datei {}/{}: {}",
                    progress.file_index + 1,
                    progress.file_count,
                    sanitize_cell(&progress.file_name)
                )));
                lines.push(Line::from(format!(
                    "Datei-Fortschritt: {} / {}  {}",
                    format_download_bytes(progress.file_done),
                    format_download_bytes(progress.file_total),
                    download_progress_bar(progress.file_done, progress.file_total, 24)
                )));
            } else {
                lines.push(Line::from("Download wird vorbereitet ..."));
            }
            if download.cancel_requested
                && download
                    .progress
                    .as_ref()
                    .map(|progress| progress.phase)
                    .is_none_or(|phase| phase != HfPhase::Registering)
            {
                lines.push(Line::from(Span::styled(
                    "Abbruch angefordert; bereits geladene .part-Dateien bleiben für Resume erhalten.",
                    Style::new().fg(Color::Yellow),
                )));
            }
            if let Some(error) = &download.error {
                lines.push(Line::from(Span::styled(
                    sanitize_cell(error),
                    Style::new().fg(Color::Red),
                )));
            }
            if let Some(plan) = plan {
                lines.push(Line::from(""));
                lines.push(Line::from("Dateien:"));
                let current_index = download
                    .progress
                    .as_ref()
                    .map(|progress| progress.file_index);
                for (index, file) in plan.all_files().iter().enumerate() {
                    let marker = match current_index {
                        Some(current) if index < current => "✓",
                        Some(current) if index == current => "→",
                        _ => " ",
                    };
                    lines.push(Line::from(format!(
                        " {marker} {} ({})",
                        sanitize_cell(&file.file_name),
                        format_download_bytes(file.size)
                    )));
                }
            }
        }
        DownloadUiPhase::Finished => match &download.outcome {
            Some(Ok(outcome)) => {
                let success_text = if state.dummy {
                    "SIMULATION: Download erfolgreich simuliert (keine Datei, keine SHA256-Prüfung)."
                } else {
                    "Download erfolgreich und SHA256-verifiziert."
                };
                lines.push(Line::from(Span::styled(
                    success_text,
                    Style::new().fg(Color::Green).add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(format!(
                    "Modell-ID: {}  ·  Anzeigename: {}",
                    sanitize_cell(&outcome.model_id),
                    sanitize_cell(&outcome.display_name)
                )));
                lines.push(Line::from(format!(
                    "Modellpfad: {}",
                    sanitize_cell(&outcome.model_path.display().to_string())
                )));
                match &outcome.mmproj_path {
                    Some(path) => lines.push(Line::from(format!(
                        "mmproj: {}",
                        sanitize_cell(&path.display().to_string())
                    ))),
                    None => lines.push(Line::from("mmproj: keines")),
                }
                if state.dummy {
                    lines.push(Line::from(
                        "SIMULATION: Registrierung nur angezeigt; models.ini und opencode.jsonc wurden nicht geändert.",
                    ));
                } else {
                    lines.push(Line::from(
                        "Registrierung: models.ini und opencode.jsonc wurden formatwahrend aktualisiert.",
                    ));
                }
                lines.push(Line::from(Span::styled(
                    sanitize_cell(&outcome.router_hint),
                    Style::new().fg(Color::Yellow),
                )));
                lines.push(Line::from(""));
                lines.push(Line::from("Geprüfte Dateien:"));
                for path in &outcome.verified_files {
                    lines.push(Line::from(format!(
                        " ✓ {}",
                        sanitize_cell(&path.display().to_string())
                    )));
                }
            }
            Some(Err(error)) => {
                lines.push(Line::from(Span::styled(
                    "Download nicht erfolgreich abgeschlossen.",
                    Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
                )));
                lines.push(Line::from(Span::styled(
                    format!("Fehler in Phase {}: {}", error.phase.label(), error.message),
                    Style::new().fg(Color::Red),
                )));
                lines.push(Line::from(""));
                lines.push(Line::from(
                    "Es wird kein Erfolg gemeldet. Bereits geprüfte Dateien und .part-Dateien bleiben auf der Platte; ein erneuter Versuch kann fortsetzen.",
                ));
            }
            None => lines.push(Line::from("Kein Ergebnis vorhanden.")),
        },
    }
    lines
}

pub(super) fn download_field_line(label: &str, value: &str, selected: bool) -> Line<'static> {
    let value_text = format!("{value}▏");
    if selected {
        Line::from(vec![
            Span::styled(
                format!("> {label}: "),
                Style::new()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("[{value_text}]"),
                Style::new()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        Line::from(format!("  {label}: [{value_text}]"))
    }
}

pub(super) fn draw_download_confirm_popup(frame: &mut Frame, area: Rect, state: &TuiState) {
    let download = &state.download;
    let popup = download_confirm_popup_area(area);
    let mut content = Vec::new();
    content.push(Line::from(vec![
        Span::raw("Repository: "),
        Span::styled(
            sanitize_cell(download.repo.as_deref().unwrap_or("?")),
            Style::new().add_modifier(Modifier::BOLD),
        ),
    ]));
    if let Some(quant) = download.selected_quantization() {
        content.push(Line::from(format!(
            "Quantisierung: {} · {} · {} Shard(s)",
            quant.name,
            format_download_bytes(quant.total_size),
            quant.shards
        )));
    }
    content.push(Line::from(""));
    let labels = [
        "Model-ID",
        "Anzeigename",
        "Kontextlimit",
        "Ausgabelimit",
        "mmproj",
    ];
    for (index, label) in labels.iter().enumerate() {
        let value = if index == MMPROJ_FIELD {
            let chosen = download.form.field(index);
            if chosen.is_empty() {
                "‹ ohne mmproj ›".to_owned()
            } else {
                format!("‹ {} ›", sanitize_cell(chosen))
            }
        } else {
            sanitize_cell(download.form.field(index))
        };
        content.push(download_field_line(
            label,
            &value,
            index == download.form_field,
        ));
    }
    if let Some(files) = &download.repo_files {
        if files.mmproj_files.is_empty() {
            content.push(Line::from("  mmproj: im Repository nicht vorhanden"));
        } else {
            content.push(Line::from(format!(
                "  mmproj: ←/→ oder Leertaste wählt ({} verfügbar, Rücktaste: ohne)",
                files.mmproj_files.len()
            )));
        }
    }
    content.push(Line::from(""));
    content.push(Line::from(Span::styled(
        "Geplante Einträge (Vorschau):",
        Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
    )));
    let model_id = download.form.model_id.trim();
    let shown_id = if model_id.is_empty() {
        "<Model-ID>"
    } else {
        model_id
    };
    let models_dir = state
        .models_dir
        .as_ref()
        .map(|path| hf::absolute_path(path));
    let model_path = match (
        &models_dir,
        download
            .selected_quantization()
            .and_then(Quantization::first_file),
    ) {
        (Some(dir), Some(file)) => dir
            .join(shown_id)
            .join(&file.file_name)
            .display()
            .to_string(),
        (_, Some(file)) => format!("<models_dir>/{shown_id}/{}", file.file_name),
        _ => format!("<models_dir>/{shown_id}/<datei>.gguf"),
    };
    content.push(Line::from(format!(
        "models.ini: [{}] model = {}",
        sanitize_cell(shown_id),
        sanitize_cell(&model_path)
    )));
    let mmproj = download.form.mmproj.trim();
    if !mmproj.is_empty() {
        let mmproj_path = match &models_dir {
            Some(dir) => dir.join(shown_id).join(mmproj).display().to_string(),
            None => format!("<models_dir>/{shown_id}/{mmproj}"),
        };
        content.push(Line::from(format!(
            "  mmproj = {}",
            sanitize_cell(&mmproj_path)
        )));
    } else {
        content.push(Line::from("  (kein mmproj)"));
    }
    let provider_pointer = state
        .config
        .opencode
        .content
        .as_deref()
        .and_then(|text| hf::resolve_provider_pointer(text, &state.opencode_provider).ok())
        .unwrap_or_else(|| format!("/providers/{}", state.opencode_provider));
    let pointer = hf::registration_pointer(&provider_pointer, shown_id);
    content.push(Line::from(format!(
        "opencode.jsonc: {}",
        sanitize_cell(&pointer)
    )));
    content.push(Line::from(format!(
        "  name = \"{}\" · limit = {{ context: {}, output: {} }}",
        sanitize_cell(&download.form.display_name),
        sanitize_cell(&download.form.context_limit),
        sanitize_cell(&download.form.output_limit)
    )));
    if let Some(error) = &download.form_error {
        content.push(Line::from(""));
        content.push(Line::from(Span::styled(
            sanitize_cell(error),
            Style::new().fg(Color::Red).add_modifier(Modifier::BOLD),
        )));
    }
    draw_dialog_popup(
        frame,
        popup,
        if state.dummy {
            "Download bestätigen (SIMULATION)"
        } else {
            "Download bestätigen"
        },
        content,
        DOWNLOAD_CONFIRM_LABEL,
        DOWNLOAD_CANCEL_LABEL,
    );
}

pub(super) fn draw_download_view(
    frame: &mut Frame,
    area: Rect,
    state: &TuiState,
    router_url: &str,
) {
    let download = &state.download;
    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .areas(area);
    let (status_text, status_color) = match download.phase {
        DownloadUiPhase::SearchInput
        | DownloadUiPhase::RepoResults
        | DownloadUiPhase::SelectQuant => ("● BEREIT", Color::Green),
        DownloadUiPhase::Searching | DownloadUiPhase::LoadingRepo | DownloadUiPhase::Preparing => {
            ("… LÄDT", Color::Yellow)
        }
        DownloadUiPhase::Confirming => ("● BESTÄTIGUNG", Color::Yellow),
        DownloadUiPhase::Downloading if state.dummy => ("↓ SIMULATION", Color::Cyan),
        DownloadUiPhase::Downloading => ("↓ DOWNLOAD", Color::Cyan),
        DownloadUiPhase::Finished => match &download.outcome {
            Some(Ok(_)) => ("● FERTIG", Color::Green),
            _ => ("● FEHLER", Color::Red),
        },
    };
    let mut header_spans = vec![
        Span::styled(
            " DeepThought ",
            Style::new()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            " Download ",
            Style::new().fg(Color::Cyan).add_modifier(Modifier::BOLD),
        ),
    ];
    if !router_url.is_empty() && area.width >= 80 {
        header_spans.push(Span::styled(
            format!("· {router_url} "),
            Style::new().fg(Color::Gray),
        ));
    }
    header_spans.push(Span::styled(
        status_text,
        Style::new().fg(status_color).add_modifier(Modifier::BOLD),
    ));
    frame.render_widget(Paragraph::new(Line::from(header_spans)), header_area);

    let footer_text = match download.phase {
        DownloadUiPhase::SearchInput => "Text eingeben  ·  Enter: Suchen  ·  Esc: schließen",
        DownloadUiPhase::Searching => {
            "Suche läuft ...  ·  Esc: Suche abbrechen  ·  Ctrl+C: schließen"
        }
        DownloadUiPhase::RepoResults => {
            "↑/↓ bzw. Mausrad: Treffer  ·  Enter: Repository wählen  ·  Esc: Suche"
        }
        DownloadUiPhase::LoadingRepo => {
            "Dateiliste wird geladen ...  ·  Esc: zurück  ·  Ctrl+C: schließen"
        }
        DownloadUiPhase::SelectQuant => {
            "↑/↓ bzw. Mausrad: Quantisierung  ·  m: mmproj  ·  Enter: Weiter  ·  Esc: zurück"
        }
        DownloadUiPhase::Preparing => {
            "GGUF-Metadaten werden gelesen ...  ·  Esc: zurück  ·  Ctrl+C: schließen"
        }
        DownloadUiPhase::Confirming => {
            "↑/↓/Tab: Feld  ·  tippen/Backspace  ·  Ctrl+U: leeren  ·  Enter: Start  ·  Esc: zurück"
        }
        DownloadUiPhase::Downloading => {
            "Esc/q/Ctrl+C: Download abbrechen (.part bleibt für Resume)  ·  Terminal nicht schließen"
        }
        DownloadUiPhase::Finished => "Esc/Enter: Download-Ansicht schließen",
    };
    let phase_tag = match download.phase {
        DownloadUiPhase::Downloading if state.dummy => " Simulation läuft ",
        DownloadUiPhase::Downloading => " Download läuft ",
        DownloadUiPhase::Finished => " Ergebnis ",
        DownloadUiPhase::Confirming => " Bestätigung ",
        _ => " HuggingFace ",
    };
    let footer = Line::from(vec![
        Span::styled(phase_tag, Style::new().fg(Color::Black).bg(Color::Cyan)),
        Span::raw(format!("  {footer_text}")),
    ]);
    frame.render_widget(
        Paragraph::new(footer).style(Style::new().fg(Color::White)),
        footer_area,
    );

    let inner_height = body_area.height.saturating_sub(2) as usize;
    let inner_width = body_area.width.saturating_sub(2) as usize;
    let lines = download_content_lines(state, inner_height, inner_width);
    let border_color = match download.phase {
        DownloadUiPhase::Finished => match &download.outcome {
            Some(Ok(_)) => Color::Green,
            _ => Color::Red,
        },
        DownloadUiPhase::Confirming => Color::Yellow,
        _ => Color::Cyan,
    };
    let block = Block::bordered()
        .title(Span::styled(
            if state.dummy {
                " HuggingFace Modell-Download (SIMULATION) "
            } else {
                " HuggingFace Modell-Download "
            },
            Style::new().fg(border_color).add_modifier(Modifier::BOLD),
        ))
        .border_style(Style::new().fg(border_color));
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: false })
            .block(block),
        body_area,
    );
    if download.phase == DownloadUiPhase::Confirming {
        draw_download_confirm_popup(frame, area, state);
    }
}
