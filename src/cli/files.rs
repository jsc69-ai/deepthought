//! Befehle `models` und `opencode`: formatwahrende Dateibearbeitung.

use super::*;

pub(super) fn configured_file<'a>(path: Option<&'a PathBuf>, field: &str) -> Result<&'a Path, u8> {
    match path {
        Some(path) => Ok(path.as_path()),
        None => {
            eprintln!(
                "Konfigurationsfehler: {field} ist in der Tool-Konfiguration nicht konfiguriert."
            );
            Err(EXIT_CONFIG)
        }
    }
}

pub(super) fn report_file_error(error: FileEditError) -> u8 {
    match error {
        FileEditError::Invalid(message) => {
            eprintln!("Konfigurationsfehler: {message}");
            EXIT_CONFIG
        }
        FileEditError::NotFound(message) => {
            eprintln!("Nicht gefunden: {message}");
            EXIT_ENTRY_NOT_FOUND
        }
    }
}

pub(super) fn commit_file(
    path: &Path,
    label: &str,
    original: &str,
    updated: &str,
    success_message: &str,
) -> u8 {
    match write_text_preserving_format(path, label, original, updated) {
        Ok(true) => {
            println!("{success_message}");
            EXIT_OK
        }
        Ok(false) => {
            println!("{success_message} (unverändert)");
            EXIT_OK
        }
        Err(error) => report_file_error(error),
    }
}

pub(super) fn value_for_set(
    raw: Option<&str>,
    use_stdin: bool,
    sensitive: bool,
    field_label: &str,
) -> Result<(String, bool), FileEditError> {
    if sensitive && !use_stdin {
        return Err(FileEditError::Invalid(format!(
            "Sensible Werte für '{field_label}' werden nur über --stdin gelesen, nicht als Argument."
        )));
    }
    if use_stdin {
        Ok((read_stdin_value()?, true))
    } else {
        Ok((raw.unwrap_or_default().to_owned(), false))
    }
}

pub(super) fn execute_models(config: &Config, command: &ModelsCommand) -> u8 {
    const LABEL: &str = "models.ini";
    let ini_path = match config.models_ini_path() {
        Some(path) => path,
        None => {
            eprintln!(
                "Konfigurationsfehler: models_dir ist in der Tool-Konfiguration nicht konfiguriert."
            );
            return EXIT_CONFIG;
        }
    };
    let content = match read_text(&ini_path, LABEL) {
        Ok(content) => content,
        Err(error) => return report_file_error(error),
    };

    match command {
        ModelsCommand::Show => match models_ini::show(&content, LABEL) {
            Ok(shown) => {
                print!("{shown}");
                EXIT_OK
            }
            Err(error) => report_file_error(error),
        },
        ModelsCommand::Get { section, key } => {
            match models_ini::get(&content, LABEL, section, key) {
                Ok(value) => {
                    println!("{value}");
                    EXIT_OK
                }
                Err(error) => report_file_error(error),
            }
        }
        ModelsCommand::Set {
            section,
            key,
            value,
            stdin,
        } => {
            let sensitive = is_sensitive_key(key);
            let field_label = format!("{section}.{key}");
            let (value, _from_stdin) =
                match value_for_set(value.as_deref(), *stdin, sensitive, &field_label) {
                    Ok(value) => value,
                    Err(error) => return report_file_error(error),
                };
            let updated = match models_ini::set(&content, LABEL, section, key, &value) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                &ini_path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {section}.{key} gesetzt (Wert nicht angezeigt)."),
            )
        }
        ModelsCommand::Unset { section, key } => {
            let updated = match models_ini::unset(&content, LABEL, section, key) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                &ini_path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {section}.{key} entfernt."),
            )
        }
    }
}

pub(super) fn execute_opencode(config: &Config, command: &OpencodeCommand) -> u8 {
    const LABEL: &str = "opencode.jsonc";
    let path = match configured_file(config.opencode_jsonc.as_ref(), "opencode_jsonc") {
        Ok(path) => path,
        Err(code) => return code,
    };
    let content = match read_text(path, LABEL) {
        Ok(content) => content,
        Err(error) => return report_file_error(error),
    };

    match command {
        OpencodeCommand::Show => match opencode::show(&content, LABEL) {
            Ok(shown) => {
                print!("{shown}");
                EXIT_OK
            }
            Err(error) => report_file_error(error),
        },
        OpencodeCommand::Get { pointer } => match opencode::get(&content, LABEL, pointer) {
            Ok(value) => {
                println!("{value}");
                EXIT_OK
            }
            Err(error) => report_file_error(error),
        },
        OpencodeCommand::Set {
            pointer,
            value,
            stdin,
        } => {
            let sensitive = match opencode::pointer_targets_sensitive(pointer, LABEL) {
                Ok(sensitive) => sensitive,
                Err(error) => return report_file_error(error),
            };
            let (raw_value, from_stdin) =
                match value_for_set(value.as_deref(), *stdin, sensitive, pointer) {
                    Ok(value) => value,
                    Err(error) => return report_file_error(error),
                };
            let parsed = match opencode::parse_value(&raw_value, from_stdin) {
                Ok(value) => value,
                Err(error) => return report_file_error(error),
            };
            let updated = match opencode::set(&content, LABEL, pointer, parsed) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {pointer} gesetzt (Wert nicht angezeigt)."),
            )
        }
        OpencodeCommand::Unset { pointer } => {
            let updated = match opencode::unset(&content, LABEL, pointer) {
                Ok(updated) => updated,
                Err(error) => return report_file_error(error),
            };
            commit_file(
                path,
                LABEL,
                &content,
                &updated,
                &format!("{LABEL}: {pointer} entfernt."),
            )
        }
    }
}
