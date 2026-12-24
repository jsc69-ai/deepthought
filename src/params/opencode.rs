//! Modellfelder von OpenCode nach dem Schema `https://opencode.ai/config.json`
//! (Stand 24.12.2026). `provider` und `providers` kennen verschiedene Felder.

use super::{COMMON_GROUP, ParamSpec, ValueFormat};

type Field = (
    &'static str,
    ValueFormat,
    &'static [&'static str],
    &'static str,
);

use ValueFormat::{Boolean, Json, Number, Text};

const COMMON: [Field; 3] = [
    ("name", Text, &[], "Anzeigename des Modells in OpenCode."),
    (
        "limit/context",
        Number,
        &[],
        "Größe des Kontexts in Token. Sollte zu ctx-size in der models.ini passen; OpenCode richtet sich danach, wie viel Verlauf es mitschickt.",
    ),
    (
        "limit/output",
        Number,
        &[],
        "Höchstzahl an Token, die eine Antwort lang sein darf.",
    ),
];

const LIMIT_INPUT: Field = (
    "limit/input",
    Number,
    &[],
    "Höchstzahl an Token für die Eingabe, falls sie kleiner als der Kontext ist.",
);

const PRICES: [Field; 2] = [
    (
        "cost/input",
        Number,
        &[],
        "Preis für Eingabe-Token, üblich je Million. Nur für die Kostenanzeige; lokal 0.",
    ),
    (
        "cost/output",
        Number,
        &[],
        "Preis für erzeugte Token, üblich je Million. Nur für die Kostenanzeige; lokal 0.",
    ),
];

/// Felder unter `provider`.
const PROVIDER: [(&str, &[Field]); 3] = [
    (
        "Fähigkeiten",
        &[
            (
                "tool_call",
                Boolean,
                &["true", "false"],
                "Modell kann Werkzeuge aufrufen. Ohne das kann OpenCode keine Dateien lesen oder ändern.",
            ),
            (
                "reasoning",
                Boolean,
                &["true", "false"],
                "Modell gibt vor der Antwort einen Denkteil aus.",
            ),
            (
                "attachment",
                Boolean,
                &["true", "false"],
                "Modell nimmt Dateianhänge wie Bilder an.",
            ),
            (
                "temperature",
                Boolean,
                &["true", "false"],
                "Modell versteht die Einstellung der Temperatur. Der Wert selbst gehört in die models.ini oder in options.",
            ),
            (
                "modalities/input",
                Json,
                &[],
                "Arten der Eingabe als JSON-Liste, zum Beispiel [\"text\", \"image\"].",
            ),
            (
                "modalities/output",
                Json,
                &[],
                "Arten der Ausgabe als JSON-Liste, zum Beispiel [\"text\"].",
            ),
            (
                "interleaved",
                Boolean,
                &["true", "false"],
                "Denkteile dürfen zwischen Werkzeugaufrufen stehen.",
            ),
        ],
    ),
    (
        "Anfrage",
        &[
            (
                "options",
                Json,
                &[],
                "Zusätzliche Einstellungen für das Modell als JSON-Objekt, zum Beispiel {\"temperature\": 0.6}.",
            ),
            (
                "variants",
                Json,
                &[],
                "Benannte Varianten des Modells mit eigenen Einstellungen als JSON-Objekt.",
            ),
            (
                "id",
                Text,
                &[],
                "Modellname, der an den Server geht, falls er vom Schlüssel in dieser Datei abweicht.",
            ),
        ],
    ),
    (
        "Angaben",
        &[
            ("family", Text, &[], "Modellfamilie, nur als Angabe."),
            (
                "release_date",
                Text,
                &[],
                "Erscheinungsdatum, nur als Angabe.",
            ),
            (
                "status",
                Text,
                &["active", "beta", "alpha", "deprecated"],
                "Reifegrad des Modells.",
            ),
            (
                "experimental",
                Boolean,
                &["true", "false"],
                "Kennzeichnet das Modell als experimentell.",
            ),
        ],
    ),
];

/// Felder unter `providers`.
const PROVIDERS: [(&str, &[Field]); 3] = [
    (
        "Fähigkeiten",
        &[
            (
                "capabilities/tools",
                Boolean,
                &["true", "false"],
                "Modell kann Werkzeuge aufrufen. Ohne das kann OpenCode keine Dateien lesen oder ändern.",
            ),
            (
                "capabilities/input",
                Json,
                &[],
                "Arten der Eingabe als JSON-Liste, zum Beispiel [\"text\", \"image\"].",
            ),
            (
                "capabilities/output",
                Json,
                &[],
                "Arten der Ausgabe als JSON-Liste, zum Beispiel [\"text\"].",
            ),
            (
                "capabilities/temperature",
                Boolean,
                &["true", "false"],
                "Modell versteht die Einstellung der Temperatur.",
            ),
            (
                "capabilities/reasoning",
                Json,
                &[],
                "Denkfähigkeit als JSON-Objekt, zum Beispiel {\"supported\": true}.",
            ),
        ],
    ),
    (
        "Anfrage",
        &[
            (
                "modelID",
                Text,
                &[],
                "Modellname, der an den Server geht, falls er vom Schlüssel in dieser Datei abweicht.",
            ),
            (
                "body",
                Json,
                &[],
                "Zusätzliche Felder für jede Anfrage als JSON-Objekt, zum Beispiel {\"temperature\": 0.6}.",
            ),
            (
                "settings",
                Json,
                &[],
                "Einstellungen des verwendeten Anbieterpakets als JSON-Objekt.",
            ),
            (
                "variants",
                Json,
                &[],
                "Varianten des Modells mit eigenen Einstellungen als JSON-Liste.",
            ),
            (
                "compatibility/maxTokensField",
                Text,
                &["max_tokens", "max_completion_tokens"],
                "Name des Felds, mit dem OpenCode die Antwortlänge begrenzt.",
            ),
            (
                "compatibility/reasoningField",
                Text,
                &["reasoning", "reasoning_content", "reasoning_text"],
                "Name des Felds, in dem der Server den Denkteil liefert.",
            ),
            (
                "compatibility/streamUsage",
                Boolean,
                &["true", "false"],
                "Server meldet den Tokenverbrauch auch bei fortlaufender Ausgabe.",
            ),
            (
                "compatibility/requireFinishReason",
                Boolean,
                &["true", "false"],
                "Verlangt vom Server eine Angabe, warum eine Antwort endete.",
            ),
        ],
    ),
    (
        "Angaben",
        &[
            (
                "disabled",
                Boolean,
                &["true", "false"],
                "Blendet das Modell in OpenCode aus, ohne den Eintrag zu löschen.",
            ),
            (
                "type",
                Text,
                &["chat", "embedding", "image", "transcription", "speech"],
                "Art des Modells.",
            ),
            ("family", Text, &[], "Modellfamilie, nur als Angabe."),
            (
                "releaseDate",
                Text,
                &[],
                "Erscheinungsdatum als JJJJ-MM-TT oder JJJJ-MM, nur als Angabe.",
            ),
        ],
    ),
];

/// Bekannte Modellfelder; `container` ist `provider` oder `providers`.
pub fn opencode_params(container: &str) -> Vec<ParamSpec> {
    let groups = if container == "providers" {
        &PROVIDERS
    } else {
        &PROVIDER
    };
    let limits = [("Grenzen und Preise", LIMIT_INPUT)]
        .into_iter()
        .chain(PRICES.map(|field| ("Grenzen und Preise", field)));
    COMMON
        .map(|field| (COMMON_GROUP, field))
        .into_iter()
        .chain(
            groups
                .iter()
                .flat_map(|(group, fields)| fields.iter().map(|field| (*group, *field))),
        )
        .chain(limits)
        .map(|(group, (name, format, choices, text))| ParamSpec {
            name: name.to_owned(),
            aliases: Vec::new(),
            group: group.to_owned(),
            hint: match format {
                Number => "Zahl",
                Json => "JSON",
                Boolean => "true/false",
                _ => "Text",
            }
            .to_owned(),
            choices: choices.iter().map(|choice| (*choice).to_owned()).collect(),
            format,
            text: vec![text.to_owned()],
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_forms_have_unique_explained_fields() {
        for (container, tools) in [
            ("provider", "tool_call"),
            ("providers", "capabilities/tools"),
        ] {
            let params = opencode_params(container);
            assert!(params.iter().any(|param| param.name == tools));
            for (index, param) in params.iter().enumerate() {
                assert!(!param.text[0].is_empty(), "{}", param.name);
                assert!(
                    params[..index].iter().all(|other| other.name != param.name),
                    "{} doppelt",
                    param.name
                );
            }
        }
    }
}
