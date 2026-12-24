//! Bekannte Parameter für `models.ini` und `opencode.jsonc` samt Erklärung.
//!
//! Die llama.cpp-Optionen liefert das installierte `llama-server --help`; so
//! passen Namen und Texte zur Version. Für OpenCode gibt es nur ein Schema ohne
//! brauchbare Beschreibungen, deshalb liegt dafür eine eigene Liste vor.

mod llama;
mod opencode;

pub use self::llama::{parse_llama_help, read_llama_options};
pub use self::opencode::opencode_params;

/// Gruppe, die in der Auswahl zuerst steht.
pub const COMMON_GROUP: &str = "Häufig";

/// Wie eine Eingabe zu verstehen ist.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueFormat {
    Text,
    Number,
    Boolean,
    /// JSON-Objekt oder -Array.
    Json,
    /// Unbekannter Parameter: JSON, sonst Text.
    Any,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamSpec {
    /// Schlüssel in `models.ini` oder Pfad unterhalb des Modells (`limit/context`).
    pub name: String,
    /// Weitere Schreibweisen desselben Schlüssels.
    pub aliases: Vec<String>,
    pub group: String,
    /// Platzhalter des Werts, etwa `N` oder `FILE`.
    pub hint: String,
    pub choices: Vec<String>,
    pub format: ValueFormat,
    /// Absätze der Erklärung.
    pub text: Vec<String>,
}

impl ParamSpec {
    pub fn is_key(&self, key: &str) -> bool {
        self.name == key || self.aliases.iter().any(|alias| alias == key)
    }

    /// Trefferrang der Suche: Name vor Erklärung; `None` ohne Treffer.
    pub fn search_rank(&self, query: &str) -> Option<u8> {
        let query = query.to_lowercase();
        let words: Vec<&str> = query.split_whitespace().collect();
        let in_names = |word: &&str| {
            self.name.to_lowercase().contains(*word)
                || self
                    .aliases
                    .iter()
                    .any(|alias| alias.to_lowercase().contains(*word))
        };
        if self.is_key(&query) {
            return Some(0);
        }
        if words.iter().all(in_names) {
            return Some(1);
        }
        let text = self.text.join(" ").to_lowercase();
        words
            .iter()
            .all(|word| in_names(word) || text.contains(word))
            .then_some(2)
    }
}
