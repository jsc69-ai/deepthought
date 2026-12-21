//! Formatwahrendes Lesen und Bearbeiten der llama.cpp-`models.ini`.
//!
//! Die Grammatik orientiert sich an `common/preset.cpp` des geprüften
//! llama.cpp-Stands: Leerzeilen, Kommentarzeilen mit `;` oder `#`, Sektionen
//! `[name]` sowie `schlüssel = wert`-Zeilen. Beim Bearbeiten werden nur die
//! betroffenen Zeilen geändert; Kommentare, Leerzeilen, Einrückung und
//! Zeilenenden bleiben erhalten.

use crate::edit::{FileEditError, is_sensitive_key};

#[derive(Debug, Clone)]
struct Line {
    start: usize,
    end: usize,
    content_end: usize,
    kind: LineKind,
    section: Option<String>,
}

#[derive(Debug, Clone)]
enum LineKind {
    Blank,
    Comment,
    Header {
        name: String,
    },
    Key {
        key: String,
        value_start: usize,
        value_end: usize,
    },
}

struct Document {
    lines: Vec<Line>,
}

fn split_line_ranges(content: &str) -> Vec<(usize, usize, usize)> {
    let bytes = content.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        while index < bytes.len() && bytes[index] != b'\n' && bytes[index] != b'\r' {
            index += 1;
        }
        let content_end = index;
        if index < bytes.len() {
            if bytes[index] == b'\r' && index + 1 < bytes.len() && bytes[index + 1] == b'\n' {
                index += 2;
            } else {
                index += 1;
            }
        }
        ranges.push((start, content_end, index));
    }
    ranges
}

fn detect_newline(content: &str) -> &'static str {
    let bytes = content.as_bytes();
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\r' {
            return if bytes.get(index + 1) == Some(&b'\n') {
                "\r\n"
            } else {
                "\r"
            };
        }
        if *byte == b'\n' {
            return "\n";
        }
    }
    "\n"
}

fn trim_leading_ws(text: &str) -> &str {
    text.trim_start_matches([' ', '\t'])
}

fn trim_trailing_ws(text: &str) -> &str {
    text.trim_end_matches([' ', '\t'])
}

/// Sektionsname für Schlüssel vor der ersten `[...]`-Zeile.
///
/// llama.cpp führt solche Schlüssel in der Standardsektion `default`, zu der
/// auch `version = 1` gehört.
pub const DEFAULT_SECTION: &str = "default";

fn parse_document(content: &str, label: &str) -> Result<Document, FileEditError> {
    let mut lines = Vec::new();
    let mut current_section: Option<String> = Some(DEFAULT_SECTION.to_owned());

    for (line_index, (start, content_end, end)) in
        split_line_ranges(content).into_iter().enumerate()
    {
        let number = line_index + 1;
        let text = &content[start..content_end];
        let trimmed = trim_leading_ws(text);
        let lead = text.len() - trimmed.len();

        if trimmed.is_empty() {
            lines.push(Line {
                start,
                end,
                content_end,
                kind: LineKind::Blank,
                section: current_section.clone(),
            });
            continue;
        }
        if trimmed.starts_with(';') || trimmed.starts_with('#') {
            lines.push(Line {
                start,
                end,
                content_end,
                kind: LineKind::Comment,
                section: current_section.clone(),
            });
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('[') {
            let Some(close) = rest.find(']') else {
                return Err(invalid_syntax(label, number));
            };
            let name =
                rest[..close].trim_matches(|character| character == ' ' || character == '\t');
            let after = &rest[close + 1..];
            let after = trim_leading_ws(after);
            if name.is_empty() || (!after.is_empty() && !after.starts_with([';', '#'])) {
                return Err(invalid_syntax(label, number));
            }
            current_section = Some(name.to_owned());
            lines.push(Line {
                start,
                end,
                content_end,
                kind: LineKind::Header {
                    name: name.to_owned(),
                },
                section: None,
            });
            continue;
        }

        let mut chars = trimmed.char_indices();
        let Some((_, first)) = chars.next() else {
            return Err(invalid_syntax(label, number));
        };
        if !(first.is_ascii_alphabetic() || first == '_') {
            return Err(invalid_syntax(label, number));
        }
        let mut key_end = first.len_utf8();
        for (offset, character) in chars {
            if character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-') {
                key_end = offset + character.len_utf8();
            } else {
                break;
            }
        }
        let key = &trimmed[..key_end];
        let after_key = &trimmed[key_end..];
        let ws_after_key = after_key.len() - trim_leading_ws(after_key).len();
        let after_key = &after_key[ws_after_key..];
        let Some(after_equals) = after_key.strip_prefix('=') else {
            return Err(invalid_syntax(label, number));
        };
        let ws_after_equals = after_equals.len() - trim_leading_ws(after_equals).len();
        let value_offset = lead + key_end + ws_after_key + 1 + ws_after_equals;
        let value_start = start + value_offset;
        let rest = &content[value_start..content_end];
        let cut = rest.find([';', '#']).unwrap_or(rest.len());
        let value = trim_trailing_ws(&rest[..cut]);
        let value_end = value_start + value.len();

        lines.push(Line {
            start,
            end,
            content_end,
            kind: LineKind::Key {
                key: key.to_owned(),
                value_start,
                value_end,
            },
            section: current_section.clone(),
        });
    }

    Ok(Document { lines })
}

fn invalid_syntax(label: &str, line: usize) -> FileEditError {
    FileEditError::Invalid(format!("{label}: Zeile {line}: ungültige INI-Syntax."))
}

fn validate_section(section: &str, label: &str) -> Result<(), FileEditError> {
    if section.is_empty()
        || section.trim() != section
        || section.contains(']')
        || section.contains('[')
        || section.chars().any(char::is_control)
    {
        return Err(FileEditError::Invalid(format!(
            "{label}: ungültiger Sektionsname."
        )));
    }
    Ok(())
}

fn validate_key(key: &str, label: &str) -> Result<(), FileEditError> {
    let mut chars = key.chars();
    let Some(first) = chars.next() else {
        return Err(FileEditError::Invalid(format!(
            "{label}: Schlüssel darf nicht leer sein."
        )));
    };
    if !(first.is_ascii_alphabetic() || first == '_')
        || !chars.all(|character| {
            character.is_ascii_alphanumeric() || matches!(character, '_' | '.' | '-')
        })
    {
        return Err(FileEditError::Invalid(format!(
            "{label}: ungültiger Schlüsselname."
        )));
    }
    Ok(())
}

fn validate_value(value: &str, label: &str) -> Result<(), FileEditError> {
    if value.is_empty() {
        return Err(FileEditError::Invalid(format!(
            "{label}: Wert darf nicht leer sein (zum Entfernen 'unset' verwenden)."
        )));
    }
    if value.trim() != value
        || value.chars().any(char::is_control)
        || value.contains(';')
        || value.contains('#')
    {
        return Err(FileEditError::Invalid(format!(
            "{label}: Wert enthält unzulässige Zeichen oder Rand-Leerzeichen."
        )));
    }
    Ok(())
}

fn key_line_indices(document: &Document, section: &str, key: &str) -> Vec<usize> {
    document
        .lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| match &line.kind {
            LineKind::Key { key: line_key, .. }
                if line_key == key && line.section.as_deref() == Some(section) =>
            {
                Some(index)
            }
            _ => None,
        })
        .collect()
}

fn header_line_indices(document: &Document, section: &str) -> Vec<usize> {
    document
        .lines
        .iter()
        .enumerate()
        .filter_map(|(index, line)| match &line.kind {
            LineKind::Header { name } if name == section => Some(index),
            _ => None,
        })
        .collect()
}

/// Ein Eintrag für die Anzeige in der TUI; sensible Werte sind nicht enthalten.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub section: String,
    pub key: String,
    /// Wert nur bei nicht-sensiblen Schlüsseln; sonst `None`.
    pub value: Option<String>,
    pub sensitive: bool,
}

/// Listet alle Schlüssel in Dateireihenfolge, sensible Werte maskiert.
pub fn list_entries(content: &str, label: &str) -> Result<Vec<Entry>, FileEditError> {
    let document = parse_document(content, label)?;
    let mut entries = Vec::new();
    for line in &document.lines {
        if let LineKind::Key {
            key,
            value_start,
            value_end,
        } = &line.kind
        {
            let sensitive = is_sensitive_key(key);
            let value = if sensitive {
                None
            } else {
                Some(content[*value_start..*value_end].to_owned())
            };
            entries.push(Entry {
                section: line
                    .section
                    .clone()
                    .unwrap_or_else(|| DEFAULT_SECTION.to_owned()),
                key: key.clone(),
                value,
                sensitive,
            });
        }
    }
    Ok(entries)
}

/// Prüft, ob eine Sektion mit diesem Namen bereits existiert.
pub fn section_exists(content: &str, label: &str, section: &str) -> Result<bool, FileEditError> {
    validate_section(section, label)?;
    let document = parse_document(content, label)?;
    let headers = header_line_indices(&document, section);
    if headers.len() > 1 {
        return Err(FileEditError::Invalid(format!(
            "{label}: Sektion '{section}' ist mehrdeutig."
        )));
    }
    Ok(!headers.is_empty())
}

/// Gibt den Inhalt mit maskierten Werten sensibler Schlüssel zurück.
pub fn show(content: &str, label: &str) -> Result<String, FileEditError> {
    let document = parse_document(content, label)?;
    let mut output = String::with_capacity(content.len());
    for line in &document.lines {
        match &line.kind {
            LineKind::Key {
                key,
                value_start,
                value_end,
            } if is_sensitive_key(key) => {
                output.push_str(&content[line.start..*value_start]);
                output.push_str("<redacted>");
                output.push_str(&content[*value_end..line.end]);
            }
            _ => output.push_str(&content[line.start..line.end]),
        }
    }
    Ok(output)
}

/// Liest einen Wert; sensible Werte werden maskiert zurückgegeben.
pub fn get(content: &str, label: &str, section: &str, key: &str) -> Result<String, FileEditError> {
    validate_section(section, label)?;
    validate_key(key, label)?;
    let document = parse_document(content, label)?;
    let matches = key_line_indices(&document, section, key);
    match matches.as_slice() {
        [] => Err(FileEditError::NotFound(format!(
            "{label}: Eintrag '{section}.{key}' nicht gefunden."
        ))),
        [index] => {
            if is_sensitive_key(key) {
                return Ok("<redacted>".to_owned());
            }
            match &document.lines[*index].kind {
                LineKind::Key {
                    value_start,
                    value_end,
                    ..
                } => Ok(content[*value_start..*value_end].to_owned()),
                _ => unreachable!("key_line_indices liefert nur Schlüsselzeilen"),
            }
        }
        _ => Err(FileEditError::Invalid(format!(
            "{label}: Eintrag '{section}.{key}' ist mehrdeutig."
        ))),
    }
}

/// Setzt einen Wert oder legt Schlüssel beziehungsweise Sektion an.
pub fn set(
    content: &str,
    label: &str,
    section: &str,
    key: &str,
    value: &str,
) -> Result<String, FileEditError> {
    validate_section(section, label)?;
    validate_key(key, label)?;
    validate_value(value, label)?;
    let document = parse_document(content, label)?;
    let matches = key_line_indices(&document, section, key);

    if matches.len() > 1 {
        return Err(FileEditError::Invalid(format!(
            "{label}: Eintrag '{section}.{key}' ist mehrdeutig."
        )));
    }
    if let Some(index) = matches.first() {
        let line = &document.lines[*index];
        let LineKind::Key {
            value_start,
            value_end,
            ..
        } = &line.kind
        else {
            unreachable!("key_line_indices liefert nur Schlüsselzeilen");
        };
        let mut updated = String::with_capacity(content.len() + value.len());
        updated.push_str(&content[..*value_start]);
        updated.push_str(value);
        updated.push_str(&content[*value_end..]);
        return Ok(updated);
    }

    let headers = header_line_indices(&document, section);
    if headers.len() > 1 {
        return Err(FileEditError::Invalid(format!(
            "{label}: Sektion '{section}' ist mehrdeutig."
        )));
    }
    if let Some(header_index) = headers.first().copied() {
        let next_header = document
            .lines
            .iter()
            .enumerate()
            .skip(header_index + 1)
            .find(|(_, line)| matches!(line.kind, LineKind::Header { .. }))
            .map(|(index, _)| index)
            .unwrap_or(document.lines.len());
        let insert_after = document.lines[header_index + 1..next_header]
            .iter()
            .rposition(|line| !matches!(line.kind, LineKind::Blank))
            .map(|relative| header_index + 1 + relative)
            .unwrap_or(header_index);
        let line = &document.lines[insert_after];
        let newline = detect_newline(content);
        let has_line_ending = line.end > line.content_end;
        let mut updated = String::with_capacity(content.len() + key.len() + value.len() + 8);
        if has_line_ending {
            updated.push_str(&content[..line.end]);
            updated.push_str(&format!("{key} = {value}{newline}"));
            updated.push_str(&content[line.end..]);
        } else {
            updated.push_str(content);
            updated.push_str(newline);
            updated.push_str(&format!("{key} = {value}"));
        }
        return Ok(updated);
    }

    let newline = detect_newline(content);
    if section == DEFAULT_SECTION {
        let first_header = document
            .lines
            .iter()
            .position(|line| matches!(line.kind, LineKind::Header { .. }));
        let last_top_level_key = first_header
            .unwrap_or(document.lines.len())
            .checked_sub(1)
            .and_then(|end| {
                document.lines[..=end]
                    .iter()
                    .rposition(|line| matches!(line.kind, LineKind::Key { .. }))
            });
        if let Some(index) = last_top_level_key {
            let line = &document.lines[index];
            let mut updated = String::with_capacity(content.len() + key.len() + value.len() + 8);
            if line.end > line.content_end {
                updated.push_str(&content[..line.end]);
                updated.push_str(&format!("{key} = {value}{newline}"));
                updated.push_str(&content[line.end..]);
            } else {
                updated.push_str(content);
                updated.push_str(&format!("{newline}{key} = {value}"));
            }
            return Ok(updated);
        }
        if let Some(header_index) = first_header {
            let start = document.lines[header_index].start;
            let mut updated = String::with_capacity(content.len() + key.len() + value.len() + 8);
            updated.push_str(&content[..start]);
            updated.push_str(&format!("{key} = {value}{newline}"));
            updated.push_str(&content[start..]);
            return Ok(updated);
        }
        let mut updated = content.to_owned();
        if !updated.is_empty() && !updated.ends_with('\n') && !updated.ends_with('\r') {
            updated.push_str(newline);
        }
        updated.push_str(&format!("{key} = {value}{newline}"));
        return Ok(updated);
    }

    let mut updated = content.to_owned();
    if !updated.is_empty() {
        if !updated.ends_with('\n') && !updated.ends_with('\r') {
            updated.push_str(newline);
        }
        let ends_with_blank_line = document
            .lines
            .last()
            .is_some_and(|line| matches!(line.kind, LineKind::Blank));
        if !ends_with_blank_line {
            updated.push_str(newline);
        }
    }
    updated.push_str(&format!("[{section}]{newline}{key} = {value}{newline}"));
    Ok(updated)
}

/// Entfernt einen Schlüssel samt seiner Zeile.
pub fn unset(
    content: &str,
    label: &str,
    section: &str,
    key: &str,
) -> Result<String, FileEditError> {
    validate_section(section, label)?;
    validate_key(key, label)?;
    let document = parse_document(content, label)?;
    let matches = key_line_indices(&document, section, key);
    match matches.as_slice() {
        [] => Err(FileEditError::NotFound(format!(
            "{label}: Eintrag '{section}.{key}' nicht gefunden."
        ))),
        [index] => {
            let line = &document.lines[*index];
            let mut updated = String::with_capacity(content.len());
            updated.push_str(&content[..line.start]);
            updated.push_str(&content[line.end..]);
            Ok(updated)
        }
        _ => Err(FileEditError::Invalid(format!(
            "{label}: Eintrag '{section}.{key}' ist mehrdeutig."
        ))),
    }
}

/// Entfernt eine Sektion samt Kopfzeile, Schlüsseln und den folgenden Kommentar-
/// und Leerzeilen bis zur nächsten Sektion. `[*]` und die Standardsektion
/// bleiben geschützt.
pub fn remove_section(content: &str, label: &str, section: &str) -> Result<String, FileEditError> {
    validate_section(section, label)?;
    if section == "*" || section == DEFAULT_SECTION {
        return Err(FileEditError::Invalid(format!(
            "{label}: Sektion '{section}' darf nicht entfernt werden."
        )));
    }
    let document = parse_document(content, label)?;
    let headers = header_line_indices(&document, section);
    let [index] = headers.as_slice() else {
        return Err(if headers.is_empty() {
            FileEditError::NotFound(format!("{label}: Sektion '{section}' nicht gefunden."))
        } else {
            FileEditError::Invalid(format!("{label}: Sektion '{section}' ist mehrdeutig."))
        });
    };
    let start = document.lines[*index].start;
    let end = document.lines[*index + 1..]
        .iter()
        .find(|line| matches!(line.kind, LineKind::Header { .. }))
        .map_or(content.len(), |line| line.start);
    let mut updated = String::with_capacity(content.len());
    updated.push_str(&content[..start]);
    updated.push_str(&content[end..]);
    Ok(updated)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "version = 1\n\n; Kommentar\n[*]\nc = 4096\napi-key = secret-value ; inline\n\n[qwen3-8b]\nmodel = /models/qwen.gguf\nalias = qwen\n";

    #[test]
    fn list_entries_returns_section_keys_and_never_exposes_sensitive_values() {
        let entries = list_entries(SAMPLE, "test").unwrap();
        assert_eq!(entries.len(), 5);
        assert_eq!(entries[0].section, DEFAULT_SECTION);
        assert_eq!(entries[0].key, "version");
        assert_eq!(entries[0].value.as_deref(), Some("1"));

        let api_key = entries
            .iter()
            .find(|entry| entry.key == "api-key")
            .expect("api-key");
        assert!(api_key.sensitive);
        assert!(api_key.value.is_none());
        assert_eq!(api_key.section, "*");

        let alias = entries
            .iter()
            .find(|entry| entry.key == "alias")
            .expect("alias");
        assert!(!alias.sensitive);
        assert_eq!(alias.section, "qwen3-8b");
        assert_eq!(alias.value.as_deref(), Some("qwen"));
    }

    #[test]
    fn show_preserves_format_and_redacts_sensitive_values() {
        let shown = show(SAMPLE, "test").expect("show");
        assert!(shown.contains("api-key = <redacted> ; inline"));
        assert!(shown.contains("c = 4096"));
        assert!(shown.contains("; Kommentar"));
        assert!(!shown.contains("secret-value"));
        assert_eq!(
            shown.replace("api-key = <redacted>", "api-key = secret-value"),
            SAMPLE
        );
    }

    #[test]
    fn get_reads_values_and_redacts_sensitive_keys() {
        assert_eq!(get(SAMPLE, "test", "*", "c").unwrap(), "4096");
        assert_eq!(get(SAMPLE, "test", "*", "api-key").unwrap(), "<redacted>");
        assert!(matches!(
            get(SAMPLE, "test", "qwen3-8b", "fehlt"),
            Err(FileEditError::NotFound(_))
        ));
    }

    #[test]
    fn set_replaces_value_and_preserves_spacing_comment_and_crlf() {
        let original = "; kopf\r\n[sec]\r\n  key  =  alt ; kommentar\r\n";
        let updated = set(original, "test", "sec", "key", "neu").unwrap();
        assert_eq!(updated, "; kopf\r\n[sec]\r\n  key  =  neu ; kommentar\r\n");
    }

    #[test]
    fn set_adds_missing_key_to_existing_section() {
        let original = "[sec]\na = 1\n; ende\n\n[andere]\nb = 2\n";
        let updated = set(original, "test", "sec", "neu", "wert").unwrap();
        assert_eq!(
            updated,
            "[sec]\na = 1\n; ende\nneu = wert\n\n[andere]\nb = 2\n"
        );
    }

    #[test]
    fn set_creates_new_section_and_handles_missing_final_newline() {
        let updated = set("[sec]\na = 1", "test", "neu", "k", "v").unwrap();
        assert_eq!(updated, "[sec]\na = 1\n\n[neu]\nk = v\n");
    }

    #[test]
    fn default_section_addresses_top_level_keys_and_adds_them_above_sections() {
        let original = "; kopf\nversion = 1\n\n; modell\n[modell]\nmodel = /models/m.gguf\n";
        assert_eq!(get(original, "test", "default", "version").unwrap(), "1");
        let updated = set(original, "test", "default", "version", "2").unwrap();
        assert_eq!(
            updated,
            "; kopf\nversion = 2\n\n; modell\n[modell]\nmodel = /models/m.gguf\n"
        );
        let added = set(original, "test", "default", "threads", "8").unwrap();
        assert_eq!(
            added,
            "; kopf\nversion = 1\nthreads = 8\n\n; modell\n[modell]\nmodel = /models/m.gguf\n"
        );
        let empty = set("", "test", "default", "version", "1").unwrap();
        assert_eq!(empty, "version = 1\n");
    }

    #[test]
    fn unset_removes_only_matching_line_in_section() {
        let original = "[a]\nk = 1\n[b]\nk = 2\n";
        let updated = unset(original, "test", "a", "k").unwrap();
        assert_eq!(updated, "[a]\n[b]\nk = 2\n");
        assert!(matches!(
            unset(original, "test", "c", "k"),
            Err(FileEditError::NotFound(_))
        ));
    }

    #[test]
    fn rejects_invalid_values_section_names_and_syntax_without_leaking_content() {
        assert!(matches!(
            set(SAMPLE, "test", "*", "c", " rand "),
            Err(FileEditError::Invalid(_))
        ));
        assert!(matches!(
            set(SAMPLE, "test", "*", "c", "mit\nzeile"),
            Err(FileEditError::Invalid(_))
        ));
        assert!(matches!(
            set(SAMPLE, "test", "*", "c", "wert;kommentar"),
            Err(FileEditError::Invalid(_))
        ));
        assert!(matches!(
            set(SAMPLE, "test", "", "c", "1"),
            Err(FileEditError::Invalid(_))
        ));
        assert!(matches!(
            set(SAMPLE, "test", "*", "1falsch", "1"),
            Err(FileEditError::Invalid(_))
        ));
        let error = show("kaputte zeile secret-inhalt\n", "test").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("Zeile 1"));
        assert!(!message.contains("secret-inhalt"));
    }

    #[test]
    fn rejects_duplicate_entries_as_ambiguous() {
        let duplicate = "[s]\nk = 1\nk = 2\n";
        assert!(matches!(
            get(duplicate, "test", "s", "k"),
            Err(FileEditError::Invalid(_))
        ));
        assert!(matches!(
            set(duplicate, "test", "s", "k", "3"),
            Err(FileEditError::Invalid(_))
        ));
        assert!(matches!(
            unset(duplicate, "test", "s", "k"),
            Err(FileEditError::Invalid(_))
        ));
    }

    #[test]
    fn remove_section_keeps_neighbours_comments_and_line_endings() {
        let content =
            "; Kopf\r\n[*]\r\nc = 1\r\n\r\n[a]\r\nmodel = /x\r\n\r\n[b]\r\nmodel = /y\r\n";
        let updated = remove_section(content, "t", "a").unwrap();
        assert_eq!(
            updated,
            "; Kopf\r\n[*]\r\nc = 1\r\n\r\n[b]\r\nmodel = /y\r\n"
        );
        let last = remove_section(content, "t", "b").unwrap();
        assert_eq!(
            last,
            "; Kopf\r\n[*]\r\nc = 1\r\n\r\n[a]\r\nmodel = /x\r\n\r\n"
        );
        assert!(matches!(
            remove_section(content, "t", "fehlt"),
            Err(FileEditError::NotFound(_))
        ));
        assert!(remove_section(content, "t", "*").is_err());
        assert!(remove_section(content, "t", "default").is_err());
    }
}
