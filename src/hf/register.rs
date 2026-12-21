//! Formatwahrende Registrierung in `models.ini` und `opencode.jsonc`.

use super::*;

pub(super) fn escape_pointer_segment(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

pub fn provider_pointer(provider: &str) -> String {
    format!("/provider/{}", escape_pointer_segment(provider))
}

pub fn registration_pointer(provider: &str, model_id: &str) -> String {
    format!(
        "{}/models/{}",
        provider_pointer(provider),
        escape_pointer_segment(model_id)
    )
}

pub(super) fn path_text(path: &Path, description: &str) -> Result<String, String> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("{description} enthält ungültige Zeichen."))
}

/// Erzeugt die aktualisierten Inhalte für models.ini und opencode.jsonc.
///
/// Die Funktion prüft keine Duplikate, sondern validiert nur die
/// formatwahrende Einfügung; Duplikate prüft [`validate_config_contents`].
pub fn build_registration_updates(
    plan: &DownloadPlan,
    models_content: &str,
    opencode_content: &str,
) -> Result<(String, String), String> {
    let model_path = path_text(&model_entry_path(plan), "Modellpfad")?;
    let mut updated_models = models_ini::set(
        models_content,
        "models.ini",
        &plan.model_id,
        "model",
        &model_path,
    )
    .map_err(|error| error.to_string())?;
    if let Some(mmproj) = mmproj_entry_path(plan) {
        let mmproj = path_text(&mmproj, "mmproj-Pfad")?;
        updated_models = models_ini::set(
            &updated_models,
            "models.ini",
            &plan.model_id,
            "mmproj",
            &mmproj,
        )
        .map_err(|error| error.to_string())?;
    }

    let pointer = registration_pointer(&plan.opencode_provider, &plan.model_id);
    let mut updated_opencode =
        opencode::ensure_object(opencode_content, "opencode.jsonc", &pointer)
            .map_err(|error| error.to_string())?;
    updated_opencode = opencode::set(
        &updated_opencode,
        "opencode.jsonc",
        &format!("{pointer}/name"),
        CstInputValue::String(plan.display_name.clone()),
    )
    .map_err(|error| error.to_string())?;
    let limit = CstInputValue::Object(vec![
        (
            "context".to_owned(),
            CstInputValue::Number(plan.context_limit.to_string()),
        ),
        (
            "output".to_owned(),
            CstInputValue::Number(plan.output_limit.to_string()),
        ),
    ]);
    updated_opencode = opencode::set(
        &updated_opencode,
        "opencode.jsonc",
        &format!("{pointer}/limit"),
        limit,
    )
    .map_err(|error| error.to_string())?;
    Ok((updated_models, updated_opencode))
}
