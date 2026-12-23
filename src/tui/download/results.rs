//! Darstellung der Suchtreffer.

use super::*;

pub(in crate::tui) fn compact_download_count(value: u64) -> String {
    if value >= 1_000_000 {
        format!("{:.2}M", value as f64 / 1_000_000.0)
    } else if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1_000.0)
    } else {
        value.to_string()
    }
}

pub(in crate::tui) fn search_result_meta_compact(summary: &RepoSummary) -> String {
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
    if summary.gated.is_some() {
        parts.push("gated".to_owned());
    }
    if summary.private {
        parts.push("privat".to_owned());
    }
    parts.join(" · ")
}

pub(in crate::tui) fn search_result_line(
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
        (theme::highlight(), theme::highlight_plain())
    } else {
        (theme::text(), theme::muted())
    };

    let mut spans = vec![Span::raw(prefix.to_owned())];
    if selected {
        // Hintergrund auch für den Auswahlpfeil und die Lücke durchgehend füllen.
        spans = vec![Span::styled(
            format!("{prefix}{id_text}{}{meta_text}", " ".repeat(gap_len)),
            theme::highlight(),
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

/// Alle Angaben zum ausgewählten Treffer, das Wichtigste zuerst. Zeilen ohne
/// Angaben entfallen.
pub(in crate::tui) fn search_result_detail_lines(
    summary: &RepoSummary,
    memory: HostMemory,
    width: usize,
) -> Vec<String> {
    let labeled = |label: &str, value: &Option<String>| {
        value.as_ref().map(|value| format!("{label}: {value}"))
    };
    let listed = |label: &str, values: &[String]| {
        (!values.is_empty()).then(|| format!("{label}: {}", values.join(", ")))
    };
    let counted = |label: &str, value: Option<u64>| value.map(|value| format!("{label}: {value}"));

    let rows = [
        vec![
            labeled("Architektur", &summary.architecture),
            summary
                .parameters
                .map(|count| format!("Parameter: {}", parameter_count(count))),
            counted("Kontext", summary.context_length),
            summary
                .supports_tools
                .map(|tools| format!("Tools: {}", if tools { "ja" } else { "nein" })),
        ],
        vec![
            // Vorn, weil lange Quantisierungslisten abgeschnitten werden.
            summary.has_mmproj.then(|| "mmproj vorhanden".to_owned()),
            summary.has_mtp.then(|| "MTP vorhanden".to_owned()),
            listed("Quantisierungen", &summary.quantizations),
        ],
        vec![hf::rough_fit(summary, memory).map(|rough| rough_fit_text(&rough))],
        vec![
            summary.gated.map(|gate| {
                match gate {
                    Gate::Auto => "Zugang: nach Zustimmung auf huggingface.co",
                    Gate::Manual => "Zugang: nur nach Freigabe durch den Anbieter",
                    Gate::Unspecified => "Zugang: beschränkt",
                }
                .to_owned()
            }),
            summary.private.then(|| "privat".to_owned()),
            labeled("Lizenz", &summary.license),
            listed("Sprachen", &summary.languages),
        ],
        vec![
            listed("Basismodell", &summary.base_models),
            labeled("Autor", &summary.author),
        ],
        vec![
            counted("Downloads (30 Tage)", summary.downloads),
            counted("gesamt", summary.downloads_all_time),
            counted("Likes", summary.likes),
        ],
        vec![
            labeled("Geändert", &summary.modified.as_deref().map(german_date)),
            labeled("Erstellt", &summary.created.as_deref().map(german_date)),
            labeled("Pipeline", &summary.pipeline_tag),
            labeled("Bibliothek", &summary.library_name),
        ],
        vec![listed("Tags", &remaining_tags(summary))],
    ];
    let mut lines: Vec<String> = rows
        .into_iter()
        .map(|row| row.into_iter().flatten().collect::<Vec<_>>().join(" · "))
        .filter(|row| !row.is_empty())
        .map(|row| clip_download_text(&format!("  {row}"), width))
        .collect();
    if lines.is_empty() {
        lines.push(clip_download_text("  Keine Angaben.", width));
    }
    lines
}

fn rough_fit_text(rough: &hf::RoughFit) -> String {
    let sized = |(label, bytes): &(String, u64)| format!("{label} (~{})", size_text(*bytes));
    let mut parts = Vec::new();
    if let Some(found) = &rough.gpu {
        parts.push(format!("GPU bis {}", sized(found)));
    }
    if let Some(found) = &rough.split {
        parts.push(format!("GPU+RAM bis {}", sized(found)));
    }
    if parts.is_empty() {
        parts.push(format!("zu groß, kleinste {}", sized(&rough.smallest)));
    }
    format!("Dieser Rechner (geschätzt): {}", parts.join(" · "))
}

fn parameter_count(count: u64) -> String {
    let (value, unit) = if count >= 999_950_000 {
        (count as f64 / 1e9, "Mrd.")
    } else if count >= 1_000_000 {
        (count as f64 / 1e6, "Mio.")
    } else {
        return count.to_string();
    };
    format!("{} {unit}", format!("{value:.1}").replace('.', ","))
}

/// `JJJJ-MM-TT` als `TT.MM.JJJJ`.
fn german_date(date: &str) -> String {
    date.rsplit('-').collect::<Vec<_>>().join(".")
}

/// Tags ohne die Angaben, die schon in anderen Zeilen stehen.
fn remaining_tags(summary: &RepoSummary) -> Vec<String> {
    const SHOWN_OR_TECHNICAL: [&str; 5] = ["license:", "base_model:", "region:", "arxiv:", "doi:"];
    summary
        .tags
        .iter()
        .filter(|tag| {
            !SHOWN_OR_TECHNICAL
                .iter()
                .any(|prefix| tag.starts_with(prefix))
                && !matches!(tag.as_str(), "gguf" | "endpoints_compatible")
                && !summary.languages.contains(tag)
                && Some(*tag) != summary.pipeline_tag.as_ref()
                && Some(*tag) != summary.library_name.as_ref()
        })
        .cloned()
        .collect()
}
