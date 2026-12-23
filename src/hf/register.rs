//! Formatwahrende Registrierung in `models.ini` und `opencode.jsonc`.

use super::*;

pub(super) fn escape_pointer_segment(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

/// Mögliche Container-Schlüssel für Provider in `opencode.jsonc`
/// (`providers` wie in dieser Installation, `provider` laut OpenCode-Schema).
const PROVIDER_CONTAINERS: [&str; 2] = ["providers", "provider"];

/// Findet den Pointer des konfigurierten Providers (`/providers/<Name>` oder
/// `/provider/<Name>`). Legt nie einen neuen Provider an.
pub fn resolve_provider_pointer(content: &str, provider: &str) -> Result<String, String> {
    let name = escape_pointer_segment(provider);
    for container in PROVIDER_CONTAINERS {
        let pointer = format!("/{container}/{name}");
        if opencode::exists(content, "opencode.jsonc", &pointer)
            .map_err(|error| error.to_string())?
        {
            return Ok(pointer);
        }
    }
    Err(format!(
        "Provider '{provider}' ist in opencode.jsonc nicht vorhanden (unter /providers oder /provider; opencode_provider in der Tool-Konfiguration prüfen)."
    ))
}

/// Pointer des Modelleintrags unterhalb eines aufgelösten Provider-Pointers.
pub fn registration_pointer(provider_pointer: &str, model_id: &str) -> String {
    format!(
        "{provider_pointer}/models/{}",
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

    // Ohne `spec-type` nutzt llama.cpp auch eingebautes MTP nicht.
    if plan.mtp != MtpChoice::Off {
        let mut set = |key: &str, value: &str| -> Result<(), String> {
            updated_models =
                models_ini::set(&updated_models, "models.ini", &plan.model_id, key, value)
                    .map_err(|error| error.to_string())?;
            Ok(())
        };
        set("spec-type", "draft-mtp")?;
        if let Some(path) = mtp_entry_path(plan) {
            set("model-draft", &path_text(&path, "MTP-Pfad")?)?;
        }
    }

    let provider = resolve_provider_pointer(opencode_content, &plan.opencode_provider)?;
    let pointer = registration_pointer(&provider, &plan.model_id);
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
