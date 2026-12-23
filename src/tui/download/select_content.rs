//! Inhalt während Quantisierungsauswahl und Bestätigung.

use super::*;

/// So viele Plätze werden nummeriert.
const NUMBERED_RANKS: usize = 5;

pub(super) fn select_quant_lines(
    download: &DownloadState,
    lines: &mut Vec<Line<'static>>,
    height: usize,
    width: usize,
) {
    lines.push(labeled_line(
        "Repository: ",
        sanitize_cell(download.repo.as_deref().unwrap_or("?")),
        theme::bold(),
    ));
    let Some(files) = &download.repo_files else {
        lines.push(Line::from("Keine Dateiliste geladen."));
        push_error(lines, &download.error, theme::error_bold());
        return;
    };
    lines.push(styled_line(
        clip_download_text(&host_summary(download, files), width),
        theme::muted(),
    ));
    lines.push(Line::from(""));

    // Repository, Rechner, Leerzeile oben; Leerzeile, Auswahl, Bedarf, mmproj, MTP unten.
    let error_lines = usize::from(download.error.is_some());
    let capacity = height.saturating_sub(8 + error_lines).max(1);
    let (start, end) =
        visible_download_window(files.quantizations.len(), download.selected_quant, capacity);
    let names = short_names(&files.quantizations);
    let name_width = names
        .iter()
        .map(|name| name.chars().count())
        .max()
        .unwrap_or(0)
        .min((width / 3).max(12));
    let is_moe = files
        .header
        .as_ref()
        .is_some_and(|(_, header)| header.is_moe());
    for index in start..end {
        let quant = &files.quantizations[index];
        let fit = download.fits.get(index).and_then(Option::as_ref);
        let (rating, style) = rating(fit, is_moe);
        let rank = match fit {
            Some(fit) if fit.placement != hf::Placement::TooBig => {
                if index < NUMBERED_RANKS {
                    (index + 1).to_string()
                } else {
                    String::new()
                }
            }
            _ => "–".to_owned(),
        };
        let selected = index == download.selected_quant;
        let text = clip_download_text(
            &format!(
                "{} {rank:<1}  {:<name_width$}  {:>9}  {rating}",
                if selected { ">" } else { " " },
                clip_start(&names[index], name_width),
                size_text(quant.total_size),
            ),
            width,
        );
        lines.push(if selected {
            selected_download_line(text)
        } else {
            styled_line(text, style)
        });
    }

    lines.push(Line::from(""));
    if let Some(quant) = download.selected_quantization() {
        let shards = if quant.shards > 1 {
            format!("{} Shards", quant.shards)
        } else {
            "1 Datei".to_owned()
        };
        lines.push(labeled_line(
            "Auswahl: ",
            clip_download_text(
                &format!("{}  ·  {shards}", quant.name),
                width.saturating_sub(9),
            ),
            theme::accent_bold(),
        ));
        let fit = download
            .fits
            .get(download.selected_quant)
            .and_then(Option::as_ref);
        let mmproj = download.selected_mmproj_file().map_or(0, |file| file.size);
        lines.push(Line::from(clip_download_text(
            &requirement(quant, fit, mmproj),
            width,
        )));
    }
    let mmproj_name = download
        .selected_mmproj_file()
        .map_or("ohne", |file| file.file_name.as_str());
    let available = if files.mmproj_files.is_empty() {
        "keine mmproj-Dateien im Repository".to_owned()
    } else {
        let names: Vec<&str> = files
            .mmproj_files
            .iter()
            .map(|file| file.file_name.as_str())
            .collect();
        format!("verfügbar: {}", names.join(", "))
    };
    lines.push(Line::from(clip_download_text(
        &format!("mmproj (m wechselt): {mmproj_name}  ·  {available}"),
        width,
    )));
    lines.push(Line::from(clip_download_text(
        &mtp_line(download, files),
        width,
    )));
    push_error(lines, &download.error, theme::error_bold());
}

fn mtp_line(download: &DownloadState, files: &RepoFiles) -> String {
    let options = download
        .selected_quantization()
        .map(|quant| files.mtp_options(quant))
        .unwrap_or_default();
    let others: Vec<String> = options
        .iter()
        .filter(|option| **option != hf::MtpChoice::Off)
        .map(mtp_text)
        .collect();
    if others.is_empty() {
        return "MTP: bietet dieses Modell nicht".to_owned();
    }
    format!(
        "MTP (t wechselt): {}  ·  verfügbar: {}",
        mtp_text(&download.mtp_choice()),
        others.join(", ")
    )
}

pub(in crate::tui) fn mtp_text(choice: &hf::MtpChoice) -> String {
    match choice {
        hf::MtpChoice::Off => "ohne".to_owned(),
        hf::MtpChoice::BuiltIn => "eingebaut".to_owned(),
        hf::MtpChoice::File(file) => file.file_name.clone(),
    }
}

/// Speicher dieses Rechners und Aufbau des Modells.
fn host_summary(download: &DownloadState, files: &RepoFiles) -> String {
    let memory = download.memory;
    let mut parts = vec![
        match memory.vram_total {
            Some(bytes) => format!("{} VRAM", size_text(bytes)),
            None => "VRAM unbekannt".to_owned(),
        },
        match memory.ram_available {
            Some(bytes) => format!("{} RAM frei", size_text(bytes)),
            None => "RAM unbekannt".to_owned(),
        },
    ];
    match &files.header {
        Some((_, header)) => {
            parts.extend(header.architecture.clone());
            if header.is_moe() {
                parts.push("MoE".to_owned());
            }
            if let Some(context) = header.context_length {
                parts.push(format!("Kontext bis {}", token_count(context)));
            }
        }
        None => parts.push("Dateikopf nicht lesbar".to_owned()),
    }
    format!("Dieser Rechner: {}", parts.join(" · "))
}

/// Text und Stil der Einschätzung in einer Zeile.
fn rating(fit: Option<&hf::Fit>, is_moe: bool) -> (String, Style) {
    let Some(fit) = fit else {
        return ("keine Einschätzung".to_owned(), theme::muted());
    };
    let (placement, style) = match fit.placement {
        hf::Placement::Gpu => ("GPU", theme::success()),
        hf::Placement::Split if is_moe => ("GPU+RAM", theme::warning()),
        hf::Placement::Split => ("GPU+RAM, langsam", theme::warning()),
        hf::Placement::TooBig => return ("zu groß".to_owned(), theme::muted()),
    };
    let mut text = format!(
        "{placement} · Kontext {} · Qualität {}",
        token_count(fit.context),
        fit.quality_label()
    );
    if fit.mtp {
        text.push_str(" · MTP");
    }
    (text, style)
}

fn requirement(quant: &Quantization, fit: Option<&hf::Fit>, mmproj: u64) -> String {
    let Some(fit) = fit else {
        return "Bedarf: keine Einschätzung möglich".to_owned();
    };
    let gib = |bytes: u64| format!("{:.1}", bytes as f64 / 1024f64.powi(3)).replace('.', ",");
    let mut parts = vec![format!("Datei {}", gib(quant.total_size))];
    if mmproj > 0 {
        parts.push(format!("mmproj {}", gib(mmproj)));
    }
    if fit.mtp_bytes > 0 {
        parts.push(format!("MTP {}", gib(fit.mtp_bytes)));
    }
    parts.push(format!("Kontext {}", gib(fit.context_bytes)));
    parts.push(format!("Reserve {}", gib(hf::VRAM_RESERVE)));
    format!(
        "Bedarf (geschätzt): {} = {} GiB",
        parts.join(" + "),
        gib(fit.required_bytes)
    )
}

/// Bezeichnungen wie `Q4_K_M`, sofern sie eindeutig sind, sonst volle Namen.
fn short_names(quantizations: &[Quantization]) -> Vec<String> {
    let labels: Option<Vec<String>> = quantizations
        .iter()
        .map(|quant| hf::quantization_label(&quant.name))
        .collect();
    labels
        .filter(|labels| {
            let mut unique = labels.clone();
            unique.sort();
            unique.dedup();
            unique.len() == labels.len()
        })
        .unwrap_or_else(|| {
            quantizations
                .iter()
                .map(|quant| sanitize_cell(&quant.name))
                .collect()
        })
}

/// Kürzt vorn, weil sich die Namen am Ende unterscheiden.
fn clip_start(value: &str, width: usize) -> String {
    let length = value.chars().count();
    if length <= width {
        return value.to_owned();
    }
    let tail: String = value.chars().skip(length + 1 - width).collect();
    format!("…{tail}")
}

pub(in crate::tui) fn size_text(bytes: u64) -> String {
    let gib = bytes as f64 / 1024f64.powi(3);
    if gib >= 0.95 {
        format!("{gib:.1} GiB").replace('.', ",")
    } else {
        format!("{:.0} MiB", gib * 1024.0)
    }
}

fn token_count(tokens: u64) -> String {
    format!("{}k", tokens / 1024)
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
