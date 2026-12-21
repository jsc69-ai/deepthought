//! Model-ID-/Namensvalidierung, Pfade und Vorprüfung eines Downloadplans.

use super::*;

// ---------------------------------------------------------------------------
// Plan, Validierung und formatwahrende Registrierung
// ---------------------------------------------------------------------------

pub fn is_valid_model_id(model_id: &str) -> bool {
    let mut chars = model_id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    model_id.len() <= 128
        && first.is_ascii_alphanumeric()
        && !model_id.contains("..")
        && chars.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '-' | '_' | '.')
        })
}

pub fn default_model_id(file_name: &str) -> String {
    let raw = match parse_shard(file_name) {
        Some((base, _, _)) => base,
        None => {
            let stem = stem_without_gguf(file_name);
            return sanitize_model_id(&stem);
        }
    };
    sanitize_model_id(raw)
}

pub(super) fn sanitize_model_id(raw: &str) -> String {
    let mut cleaned = String::new();
    for character in raw.chars() {
        if character.is_ascii_alphanumeric() || matches!(character, '-' | '_') {
            cleaned.push(character);
        } else if character == '.' {
            if !cleaned.is_empty() && !cleaned.ends_with('.') {
                cleaned.push('.');
            }
        } else if !cleaned.is_empty() && !cleaned.ends_with('-') {
            cleaned.push('-');
        }
    }
    let mut trimmed = cleaned
        .trim_matches(|character| character == '-' || character == '.')
        .to_owned();
    if trimmed.len() > 128 {
        trimmed.truncate(128);
        while trimmed.ends_with('-') || trimmed.ends_with('.') {
            trimmed.pop();
        }
    }
    if trimmed.is_empty() || !is_valid_model_id(&trimmed) {
        "modell".to_owned()
    } else {
        trimmed
    }
}

pub fn validate_display_name(name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("Anzeigename darf nicht leer sein.".to_owned());
    }
    if name.trim() != name {
        return Err("Anzeigename darf nicht mit Leerzeichen beginnen oder enden.".to_owned());
    }
    if name.chars().count() > 200 {
        return Err("Anzeigename ist zu lang (maximal 200 Zeichen).".to_owned());
    }
    if name.chars().any(char::is_control) {
        return Err("Anzeigename enthält Steuerzeichen.".to_owned());
    }
    Ok(())
}

pub fn validate_limits(context_limit: u64, output_limit: u64) -> Result<(), String> {
    if context_limit == 0 {
        return Err("Kontextlimit muss größer als 0 sein.".to_owned());
    }
    if output_limit == 0 {
        return Err("Ausgabelimit muss größer als 0 sein.".to_owned());
    }
    Ok(())
}

/// Absoluter Pfad ohne Auflösung von Symlinks.
pub fn absolute_path(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            PathBuf::from(".").join(path)
        }
    })
}

pub fn absolute_model_dir(plan: &DownloadPlan) -> PathBuf {
    absolute_path(&plan.models_dir).join(&plan.model_id)
}

pub fn model_entry_path(plan: &DownloadPlan) -> PathBuf {
    let first = plan
        .files
        .first()
        .map(|file| file.file_name.as_str())
        .unwrap_or("");
    absolute_model_dir(plan).join(first)
}

pub fn mmproj_entry_path(plan: &DownloadPlan) -> Option<PathBuf> {
    plan.mmproj
        .as_ref()
        .map(|file| absolute_model_dir(plan).join(&file.file_name))
}

pub(super) fn validate_plan_static(plan: &DownloadPlan) -> Result<(), String> {
    split_repo_id(&plan.repo)?;
    if !is_valid_model_id(&plan.model_id) {
        return Err(
            "Model-ID ist ungültig: erlaubt sind ASCII-Buchstaben/Ziffern sowie '-', '_' und '.' (Beginn alphanumerisch, kein '..', maximal 128 Zeichen)."
                .to_owned(),
        );
    }
    validate_display_name(&plan.display_name)?;
    validate_limits(plan.context_limit, plan.output_limit)?;
    if plan.files.is_empty() {
        return Err("Der Downloadplan enthält keine Modelldatei.".to_owned());
    }
    let mut names = BTreeSet::new();
    for file in plan.files.iter().chain(plan.mmproj.iter()) {
        let source_name = validated_repo_segments(&file.path)?
            .last()
            .copied()
            .unwrap_or_default();
        validate_remote_file_name(&file.file_name)?;
        if source_name != file.file_name {
            return Err(format!(
                "Datei '{}' hat einen abweichenden Ziel-Dateinamen '{}'.",
                file.path, file.file_name
            ));
        }
        if file.size == 0 {
            return Err(format!(
                "Datei '{}' hat keine gültige Größe.",
                file.file_name
            ));
        }
        let Some(sha256) = &file.sha256 else {
            return Err(format!(
                "Für '{}' meldet HuggingFace keine SHA256-Prüfsumme; Download ohne Verifikation wird abgelehnt.",
                file.file_name
            ));
        };
        if normalize_sha256(sha256).as_deref() != Some(sha256.as_str()) {
            return Err(format!(
                "Für '{}' ist die SHA256-Prüfsumme ungültig.",
                file.file_name
            ));
        }
        if !names.insert(file.file_name.clone()) {
            return Err(format!(
                "Dateiname '{}' kommt im Downloadplan mehrfach vor.",
                file.file_name
            ));
        }
    }
    Ok(())
}

/// Prüft Duplikate und die Möglichkeit der späteren Registrierung.
pub fn validate_config_contents(
    plan: &DownloadPlan,
    models_content: &str,
    opencode_content: &str,
) -> Result<(), String> {
    if models_ini::section_exists(models_content, "models.ini", &plan.model_id)
        .map_err(|error| error.to_string())?
    {
        return Err(format!(
            "Model-ID '{}' ist in models.ini bereits als Sektion vorhanden.",
            plan.model_id
        ));
    }
    let provider = provider_pointer(&plan.opencode_provider);
    if !opencode::exists(opencode_content, "opencode.jsonc", &provider)
        .map_err(|error| error.to_string())?
    {
        return Err(format!(
            "Provider '{}' ist in opencode.jsonc nicht vorhanden (opencode_provider in der Tool-Konfiguration prüfen).",
            plan.opencode_provider
        ));
    }
    let pointer = registration_pointer(&plan.opencode_provider, &plan.model_id);
    if opencode::exists(opencode_content, "opencode.jsonc", &pointer)
        .map_err(|error| error.to_string())?
    {
        return Err(format!(
            "Eintrag '{pointer}' ist in opencode.jsonc bereits vorhanden (die Datei hat damit nichts zu tun): andere Model-ID wählen oder den Eintrag zuerst entfernen."
        ));
    }
    build_registration_updates(plan, models_content, opencode_content)?;
    Ok(())
}

pub(super) fn validate_target_directory(plan: &DownloadPlan) -> Result<(), String> {
    let target_dir = absolute_model_dir(plan);
    let mut final_names = BTreeSet::new();
    let mut expected = BTreeSet::new();
    for file in plan.files.iter().chain(plan.mmproj.iter()) {
        final_names.insert(file.file_name.clone());
        expected.insert(file.file_name.clone());
        expected.insert(format!("{}.part", file.file_name));
    }
    let metadata = match fs::symlink_metadata(&target_dir) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "Zielordner '{}' kann nicht geprüft werden: {error}",
                target_dir.display()
            ));
        }
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "Zielordner '{}' ist kein sicheres reguläres Verzeichnis.",
            target_dir.display()
        ));
    }
    let entries = fs::read_dir(&target_dir).map_err(|error| {
        format!(
            "Zielordner '{}' kann nicht gelesen werden: {error}",
            target_dir.display()
        )
    })?;
    let mut present_final = BTreeSet::new();
    for entry in entries {
        let entry = entry.map_err(|error| {
            format!(
                "Zielordner '{}' kann nicht gelesen werden: {error}",
                target_dir.display()
            )
        })?;
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            return Err("Zielordner enthält einen ungültigen Dateinamen.".to_owned());
        };
        if !expected.contains(&name) {
            return Err(format!(
                "Zielordner '{}' enthält die unerwartete Datei '{name}'; nichts überschrieben.",
                target_dir.display()
            ));
        }
        let metadata = fs::symlink_metadata(entry.path()).map_err(|error| {
            format!("Eintrag '{name}' im Zielordner kann nicht geprüft werden: {error}")
        })?;
        if metadata.file_type().is_symlink() || !metadata.is_file() {
            return Err(format!(
                "Eintrag '{name}' im Zielordner ist keine reguläre Datei."
            ));
        }
        if final_names.contains(&name) {
            present_final.insert(name);
        }
    }
    if present_final.len() == final_names.len() {
        return Err(format!(
            "Zielordner '{}' enthält bereits vollständige Dateien; Model-ID '{}' bitte ändern.",
            target_dir.display(),
            plan.model_id
        ));
    }
    Ok(())
}

/// Vollständige Vorprüfung eines Plans gegen Dateiinhalte und Zielordner.
pub fn validate_download_plan(
    plan: &DownloadPlan,
    models_content: &str,
    opencode_content: &str,
) -> Result<(), String> {
    validate_plan_static(plan)?;
    validate_config_contents(plan, models_content, opencode_content)?;
    validate_target_directory(plan)
}
