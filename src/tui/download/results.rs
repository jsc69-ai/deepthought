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
    if summary.gated {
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

pub(in crate::tui) fn search_result_detail_lines(
    summary: &RepoSummary,
    width: usize,
) -> [String; 3] {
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
