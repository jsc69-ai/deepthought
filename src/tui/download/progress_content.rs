//! Inhalt während des Downloads und in der Ergebnisansicht.

use super::*;
use crate::tui::simulation::DownloadTexts;

pub(super) fn downloading_lines(download: &DownloadState, lines: &mut Vec<Line<'static>>) {
    let plan = download.plan.as_ref();
    if let Some(plan) = plan {
        lines.push(Line::from(vec![
            Span::raw("Modell: "),
            Span::styled(plan.model_id.clone(), theme::accent_bold()),
            Span::raw(format!("  ·  Repository: {}", plan.repo)),
        ]));
    }
    if let Some(progress) = &download.progress {
        lines.push(Line::from(format!("Phase: {}", progress.phase.label())));
        lines.push(Line::from(format!(
            "Gesamt: {} / {}  {}",
            format_bytes(progress.overall_done),
            format_bytes(progress.overall_total),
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
            format_bytes(progress.file_done),
            format_bytes(progress.file_total),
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
        lines.push(styled_line(
            "Abbruch angefordert; bereits geladene .part-Dateien bleiben für Resume erhalten.",
            theme::warning(),
        ));
    }
    push_error(lines, &download.error, theme::error());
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
                format_bytes(file.size)
            )));
        }
    }
}

pub(super) fn finished_lines(
    download: &DownloadState,
    lines: &mut Vec<Line<'static>>,
    texts: &DownloadTexts,
) {
    match &download.outcome {
        Some(Ok(outcome)) => {
            lines.push(styled_line(texts.success, theme::success_bold()));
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
            if let Some(plan) = &download.plan {
                lines.push(Line::from(format!(
                    "MTP: {}",
                    sanitize_cell(&mtp_text(&plan.mtp))
                )));
            }
            lines.push(Line::from(texts.registration));
            lines.push(styled_line(
                sanitize_cell(&outcome.router_hint),
                theme::warning(),
            ));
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
            lines.push(styled_line(
                "Download nicht erfolgreich abgeschlossen.",
                theme::error_bold(),
            ));
            lines.push(styled_line(
                format!("Fehler in Phase {}: {}", error.phase.label(), error.message),
                theme::error(),
            ));
            lines.push(Line::from(""));
            lines.push(Line::from(
                    "Es wird kein Erfolg gemeldet. Bereits geprüfte Dateien und .part-Dateien bleiben auf der Platte; ein erneuter Versuch kann fortsetzen.",
                ));
        }
        None => lines.push(Line::from("Kein Ergebnis vorhanden.")),
    }
}
