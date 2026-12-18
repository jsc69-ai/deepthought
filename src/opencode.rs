//! Formatwahrendes Lesen und Bearbeiten der konfigurierten `opencode.jsonc`.
//!
//! Die Datei wird als JSONC mit Kommentaren und abschließenden Kommas gelesen.
//! Änderungen erfolgen über den Concrete Syntax Tree der Datei, sodass
//! Kommentare, Einrückung und Reihenfolge der übrigen Felder erhalten bleiben.
//! Sensible Felder werden bei der Ausgabe maskiert.

use jsonc_parser::ParseOptions;
use jsonc_parser::cst::{CstContainerNode, CstInputValue, CstLeafNode, CstNode, CstRootNode};
use serde_json::Value;

use crate::edit::{FileEditError, is_sensitive_key};

fn jsonc_options() -> ParseOptions {
    ParseOptions {
        allow_comments: true,
        allow_loose_object_property_names: false,
        allow_trailing_commas: true,
        allow_missing_commas: false,
        allow_single_quoted_strings: false,
        allow_hexadecimal_numbers: false,
        allow_unary_plus_numbers: false,
        allow_bare_decimal_point_numbers: false,
        allow_non_finite_numbers: false,
        allow_extended_string_escapes: false,
    }
}

fn parse_root(content: &str, label: &str) -> Result<CstRootNode, FileEditError> {
    let root = CstRootNode::parse(content, &jsonc_options()).map_err(|error| {
        FileEditError::Invalid(format!(
            "{label}: kein gültiges JSONC (Zeile {}, Spalte {}): {}.",
            error.line_display(),
            error.column_display(),
            error.kind()
        ))
    })?;
    if root.value().is_none() {
        return Err(FileEditError::Invalid(format!(
            "{label}: Datei enthält keinen JSON-Wert."
        )));
    }
    Ok(root)
}

fn parse_pointer(pointer: &str, label: &str) -> Result<Vec<String>, FileEditError> {
    let Some(rest) = pointer.strip_prefix('/') else {
        return Err(FileEditError::Invalid(format!(
            "{label}: JSON-Pointer muss mit '/' beginnen."
        )));
    };
    if rest.is_empty() {
        return Ok(vec![String::new()]);
    }
    let mut segments = Vec::new();
    for raw in rest.split('/') {
        let mut segment = String::new();
        let mut chars = raw.chars();
        while let Some(character) = chars.next() {
            if character == '~' {
                match chars.next() {
                    Some('0') => segment.push('~'),
                    Some('1') => segment.push('/'),
                    _ => {
                        return Err(FileEditError::Invalid(format!(
                            "{label}: ungültige Escape-Sequenz im JSON-Pointer."
                        )));
                    }
                }
            } else {
                segment.push(character);
            }
        }
        segments.push(segment);
    }
    Ok(segments)
}

/// Prüft einen JSON-Pointer und meldet, ob das Ziel ein sensibles Feld ist.
pub fn pointer_targets_sensitive(pointer: &str, label: &str) -> Result<bool, FileEditError> {
    let segments = parse_pointer(pointer, label)?;
    Ok(segments.iter().any(|segment| is_sensitive_key(segment)))
}

fn parse_index(segment: &str) -> Option<usize> {
    if segment.is_empty() || !segment.chars().all(|character| character.is_ascii_digit()) {
        return None;
    }
    if segment.len() > 1 && segment.starts_with('0') {
        return None;
    }
    segment.parse().ok()
}

fn child_of(node: &CstNode, segment: &str) -> Option<CstNode> {
    if let Some(object) = node.as_object() {
        object.get(segment).and_then(|property| property.value())
    } else if let Some(array) = node.as_array() {
        let index = parse_index(segment)?;
        array.elements().get(index).cloned()
    } else {
        None
    }
}

fn lookup(root: &CstRootNode, segments: &[String]) -> Option<CstNode> {
    let mut current = root.value()?;
    for segment in segments {
        current = child_of(&current, segment)?;
    }
    Some(current)
}

fn redact_tree(node: &CstNode) {
    if let Some(object) = node.as_object() {
        for property in object.properties() {
            if let Some(name) = property.decoded_name()
                && is_sensitive_key(&name)
            {
                property.set_value(CstInputValue::String("<redacted>".to_owned()));
                continue;
            }
            if let Some(value) = property.value() {
                redact_tree(&value);
            }
        }
    } else if let Some(array) = node.as_array() {
        for element in array.elements() {
            redact_tree(&element);
        }
    }
}

fn replace_node(node: &CstNode, value: CstInputValue) -> bool {
    match node {
        CstNode::Leaf(CstLeafNode::BooleanLit(literal)) => {
            literal.clone().replace_with(value).is_some()
        }
        CstNode::Leaf(CstLeafNode::NullKeyword(keyword)) => {
            keyword.clone().replace_with(value).is_some()
        }
        CstNode::Leaf(CstLeafNode::NumberLit(literal)) => {
            literal.clone().replace_with(value).is_some()
        }
        CstNode::Leaf(CstLeafNode::StringLit(literal)) => {
            literal.clone().replace_with(value).is_some()
        }
        CstNode::Leaf(CstLeafNode::WordLit(literal)) => {
            literal.clone().replace_with(value).is_some()
        }
        CstNode::Container(CstContainerNode::Object(object)) => {
            object.clone().replace_with(value).is_some()
        }
        CstNode::Container(CstContainerNode::Array(array)) => {
            array.clone().replace_with(value).is_some()
        }
        _ => false,
    }
}

/// Gibt die Datei mit maskierten sensiblen Werten zurück.
pub fn show(content: &str, label: &str) -> Result<String, FileEditError> {
    let root = parse_root(content, label)?;
    if let Some(value) = root.value() {
        redact_tree(&value);
    }
    Ok(root.to_string())
}

/// Liest einen Wert am JSON-Pointer; sensible Werte werden maskiert.
pub fn get(content: &str, label: &str, pointer: &str) -> Result<String, FileEditError> {
    let root = parse_root(content, label)?;
    let segments = parse_pointer(pointer, label)?;
    let Some(node) = lookup(&root, &segments) else {
        return Err(FileEditError::NotFound(format!(
            "{label}: Eintrag '{pointer}' nicht gefunden."
        )));
    };
    if segments.iter().any(|segment| is_sensitive_key(segment)) {
        return Ok("<redacted>".to_owned());
    }
    if node.as_object().is_some() || node.as_array().is_some() {
        redact_tree(&node);
        return Ok(node.to_string());
    }
    if let Some(literal) = node.as_string_lit() {
        return literal.decoded_value().map_err(|error| {
            FileEditError::Invalid(format!(
                "{label}: ungültiger String am JSON-Pointer: {error}."
            ))
        });
    }
    Ok(node.to_string())
}

/// Wandelt einen Befehlszeilen- oder stdin-Wert in einen JSONC-Wert um.
///
/// Argumente werden als JSON interpretiert, wenn sie gültiges JSON sind
/// (`true`, `16384`, `"123"`, `{...}`); sonst gelten sie als Zeichenkette.
/// Werte von `stdin` sind immer Zeichenketten.
pub fn parse_value(raw: &str, from_stdin: bool) -> Result<CstInputValue, FileEditError> {
    if from_stdin {
        return Ok(CstInputValue::String(raw.to_owned()));
    }
    match serde_json::from_str::<Value>(raw) {
        Ok(value) => Ok(serde_to_input(value)),
        Err(_) => Ok(CstInputValue::String(raw.to_owned())),
    }
}

fn serde_to_input(value: Value) -> CstInputValue {
    match value {
        Value::Null => CstInputValue::Null,
        Value::Bool(value) => CstInputValue::Bool(value),
        Value::Number(value) => CstInputValue::Number(value.to_string()),
        Value::String(value) => CstInputValue::String(value),
        Value::Array(values) => {
            CstInputValue::Array(values.into_iter().map(serde_to_input).collect())
        }
        Value::Object(values) => CstInputValue::Object(
            values
                .into_iter()
                .map(|(key, value)| (key, serde_to_input(value)))
                .collect(),
        ),
    }
}

fn validate_updated(root: &CstRootNode, label: &str) -> Result<String, FileEditError> {
    let updated = root.to_string();
    parse_root(&updated, label)?;
    Ok(updated)
}

fn parent_value(
    root: &CstRootNode,
    segments: &[String],
    pointer: &str,
    label: &str,
) -> Result<CstNode, FileEditError> {
    lookup(root, segments).ok_or_else(|| {
        FileEditError::NotFound(format!(
            "{label}: übergeordneter Pfad für '{pointer}' nicht gefunden."
        ))
    })
}

/// Setzt einen Wert oder legt ein fehlendes Objektfeld an.
pub fn set(
    content: &str,
    label: &str,
    pointer: &str,
    value: CstInputValue,
) -> Result<String, FileEditError> {
    let root = parse_root(content, label)?;
    let segments = parse_pointer(pointer, label)?;
    let Some((last, parent_segments)) = segments.split_last() else {
        return Err(FileEditError::Invalid(format!(
            "{label}: leerer JSON-Pointer."
        )));
    };
    let parent = parent_value(&root, parent_segments, pointer, label)?;

    if let Some(object) = parent.as_object() {
        if let Some(property) = object.get(last) {
            property.set_value(value);
        } else {
            object.append(last, value);
        }
        return validate_updated(&root, label);
    }
    if let Some(array) = parent.as_array() {
        let Some(index) = parse_index(last) else {
            return Err(FileEditError::Invalid(format!(
                "{label}: Array-Index in '{pointer}' ist ungültig."
            )));
        };
        let elements = array.elements();
        if index < elements.len() {
            if !replace_node(&elements[index], value) {
                return Err(FileEditError::Invalid(format!(
                    "{label}: Wert an '{pointer}' kann nicht ersetzt werden."
                )));
            }
        } else if index == elements.len() {
            array.append(value);
        } else {
            return Err(FileEditError::Invalid(format!(
                "{label}: Array-Index in '{pointer}' liegt außerhalb des Bereichs."
            )));
        }
        return validate_updated(&root, label);
    }
    Err(FileEditError::Invalid(format!(
        "{label}: übergeordneter Pfad für '{pointer}' ist kein Objekt oder Array."
    )))
}

/// Entfernt den Wert am JSON-Pointer (Objektfeld oder Array-Element).
pub fn unset(content: &str, label: &str, pointer: &str) -> Result<String, FileEditError> {
    let root = parse_root(content, label)?;
    let segments = parse_pointer(pointer, label)?;
    let Some((last, parent_segments)) = segments.split_last() else {
        return Err(FileEditError::Invalid(format!(
            "{label}: leerer JSON-Pointer."
        )));
    };
    let parent = parent_value(&root, parent_segments, pointer, label)?;

    if let Some(object) = parent.as_object() {
        let Some(property) = object.get(last) else {
            return Err(FileEditError::NotFound(format!(
                "{label}: Eintrag '{pointer}' nicht gefunden."
            )));
        };
        property.remove();
        return validate_updated(&root, label);
    }
    if let Some(array) = parent.as_array() {
        let Some(index) = parse_index(last) else {
            return Err(FileEditError::Invalid(format!(
                "{label}: Array-Index in '{pointer}' ist ungültig."
            )));
        };
        let Some(element) = array.elements().get(index).cloned() else {
            return Err(FileEditError::NotFound(format!(
                "{label}: Eintrag '{pointer}' nicht gefunden."
            )));
        };
        element.remove();
        return validate_updated(&root, label);
    }
    Err(FileEditError::Invalid(format!(
        "{label}: übergeordneter Pfad für '{pointer}' ist kein Objekt oder Array."
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r#"{
  // Provider-Konfiguration
  "provider": {
    "llama": {
      "npm": "@ai-sdk/openai-compatible",
      "options": {
        "baseURL": "http://192.168.178.72:8080/v1",
        "apiKey": "synthetic-jsonc-secret",
        "timeout": 30000,
      },
      "models": {
        "qwen3-8b": {
          "name": "Qwen3 8B",
          "limit": { "output": 16384 },
          "enabled": true,
        },
      },
    },
  },
}
"#;

    #[test]
    fn show_redacts_nested_api_key_and_preserves_comments() {
        let shown = show(SAMPLE, "test").unwrap();
        assert!(shown.contains("// Provider-Konfiguration"));
        assert!(shown.contains("\"apiKey\": \"<redacted>\""));
        assert!(shown.contains("\"timeout\": 30000,"));
        assert!(!shown.contains("synthetic-jsonc-secret"));
    }

    #[test]
    fn get_reads_typed_values_and_redacts_sensitive_or_container_values() {
        assert_eq!(
            get(SAMPLE, "test", "/provider/llama/options/baseURL").unwrap(),
            "http://192.168.178.72:8080/v1"
        );
        assert_eq!(
            get(
                SAMPLE,
                "test",
                "/provider/llama/models/qwen3-8b/limit/output"
            )
            .unwrap(),
            "16384"
        );
        assert_eq!(
            get(SAMPLE, "test", "/provider/llama/models/qwen3-8b/enabled").unwrap(),
            "true"
        );
        assert_eq!(
            get(SAMPLE, "test", "/provider/llama/options/apiKey").unwrap(),
            "<redacted>"
        );
        let options = get(SAMPLE, "test", "/provider/llama/options").unwrap();
        assert!(options.contains("\"<redacted>\""));
        assert!(!options.contains("synthetic-jsonc-secret"));
        assert!(matches!(
            get(SAMPLE, "test", "/provider/fehlt"),
            Err(FileEditError::NotFound(_))
        ));
        assert!(matches!(
            get(SAMPLE, "test", "provider/llama"),
            Err(FileEditError::Invalid(_))
        ));
    }

    #[test]
    fn set_and_unset_preserve_comments_indentation_and_other_fields() {
        let updated = set(
            SAMPLE,
            "test",
            "/provider/llama/models/qwen3-8b/name",
            parse_value("Qwen3 8B neu", false).unwrap(),
        )
        .unwrap();
        assert!(updated.contains("// Provider-Konfiguration"));
        assert!(updated.contains("\"name\": \"Qwen3 8B neu\","));
        assert!(updated.contains("\"apiKey\": \"synthetic-jsonc-secret\""));
        assert!(updated.contains("\"timeout\": 30000,"));

        let added = set(
            &updated,
            "test",
            "/provider/llama/models/qwen3-8b/limit/input",
            parse_value("65536", false).unwrap(),
        )
        .unwrap();
        assert!(added.contains("\"output\": 16384"));
        assert!(added.contains("\"input\": 65536"));
        assert!(added.contains("\"limit\": {"));

        let appended = set(
            &added,
            "test",
            "/provider/llama/options/extra",
            parse_value("true", false).unwrap(),
        )
        .unwrap();
        assert!(appended.contains("\"extra\": true"));
        assert!(appended.contains("// Provider-Konfiguration"));

        let removed = unset(&appended, "test", "/provider/llama/options/timeout").unwrap();
        assert!(!removed.contains("\"timeout\""));
        assert!(removed.contains("\"apiKey\": \"synthetic-jsonc-secret\""));
        assert!(removed.contains("// Provider-Konfiguration"));
    }

    #[test]
    fn set_supports_arrays_and_parses_json_or_plain_strings() {
        let original = r#"{
  "list": [1, 2],
}
"#;
        let updated = set(
            original,
            "test",
            "/list/1",
            parse_value("true", false).unwrap(),
        )
        .unwrap();
        assert_eq!(updated, "{\n  \"list\": [1, true],\n}\n");

        let appended = set(
            &updated,
            "test",
            "/list/2",
            parse_value("text", false).unwrap(),
        )
        .unwrap();
        assert!(appended.contains("\"list\": [1, true, \"text\"]"));

        let from_stdin = parse_value("16384", true).unwrap();
        let as_string = set(original, "test", "/list/0", from_stdin).unwrap();
        assert!(as_string.contains("\"list\": [\"16384\", 2]"));

        assert!(matches!(
            set(
                original,
                "test",
                "/list/9",
                parse_value("1", false).unwrap()
            ),
            Err(FileEditError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_invalid_jsonc_syntax_without_echoing_content() {
        let error = show("{ \"key\": 'secret-content' }", "test").unwrap_err();
        let message = error.to_string();
        assert!(message.contains("kein gültiges JSONC"));
        assert!(message.contains("Zeile"));
        assert!(!message.contains("secret-content"));
    }

    #[test]
    fn sensitive_pointer_detection_and_pointer_escapes() {
        assert!(pointer_targets_sensitive("/a/b/apiKey", "test").unwrap());
        assert!(pointer_targets_sensitive("/access_token/0", "test").unwrap());
        assert!(!pointer_targets_sensitive("/a/b/name", "test").unwrap());
        assert_eq!(
            get(
                r#"{ "access_token": ["synthetic-token"] }"#,
                "test",
                "/access_token/0"
            )
            .unwrap(),
            "<redacted>"
        );
        assert_eq!(
            get(r#"{ "a/b": { "m~n": "wert" } }"#, "test", "/a~1b/m~0n").unwrap(),
            "wert"
        );
        assert!(matches!(
            pointer_targets_sensitive("/a~2b", "test"),
            Err(FileEditError::Invalid(_))
        ));
    }
}
