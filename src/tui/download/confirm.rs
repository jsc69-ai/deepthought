//! Bestätigungsdialog des Downloads.

use super::*;

pub(in crate::tui) fn download_confirm_popup_area(area: Rect) -> Rect {
    popup_area(area, area.height.saturating_sub(2).clamp(18, 32))
}

pub(in crate::tui) fn draw_download_confirm_popup(frame: &mut Frame, area: Rect, state: &TuiState) {
    let download = &state.download;
    let popup = download_confirm_popup_area(area);
    let mut content = Vec::new();
    content.push(labeled_line(
        "Repository: ",
        sanitize_cell(download.repo.as_deref().unwrap_or("?")),
        theme::bold(),
    ));
    if let Some(quant) = download.selected_quantization() {
        content.push(Line::from(format!(
            "Quantisierung: {} · {} · {} Shard(s)",
            quant.name,
            format_bytes(quant.total_size),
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
        "MTP",
    ];
    for (index, label) in labels.iter().enumerate() {
        let value = if index == MTP_FIELD {
            format!("‹ {} ›", sanitize_cell(&mtp_text(&download.mtp_choice())))
        } else if index == MMPROJ_FIELD {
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
    content.extend(registration_preview_lines(state));
    if let Some(error) = &download.form_error {
        content.push(Line::from(""));
        content.push(styled_line(sanitize_cell(error), theme::error_bold()));
    }
    draw_dialog_popup(
        frame,
        popup,
        &state.mode.title("Download bestätigen"),
        content,
        DOWNLOAD_CONFIRM_LABEL,
        DOWNLOAD_CANCEL_LABEL,
    );
}
