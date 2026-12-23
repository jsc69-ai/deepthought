//! Vorschau der Einträge, die nach dem Download registriert würden.

use super::*;

pub(super) fn registration_preview_lines(state: &TuiState) -> Vec<Line<'static>> {
    let download = &state.download;
    let mut content = Vec::new();
    content.push(styled_line(
        "Geplante Einträge (Vorschau):",
        theme::accent_bold(),
    ));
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
    let mtp = download.mtp_choice();
    if mtp != hf::MtpChoice::Off {
        let draft = mtp.file().map_or(String::new(), |file| {
            format!(" · model-draft = …/{}", sanitize_cell(&file.file_name))
        });
        content.push(Line::from(format!("  spec-type = draft-mtp{draft}")));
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
    content
}
