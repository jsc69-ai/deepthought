//! Vergleicht eine Antwort mit der Lösung.

use serde_json::Value;

use super::cut::mentions_solution;
use super::{CutCause, Sample, Solution};

const MARKER: &str = "ANSWER:";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Correct,
    Wrong,
    /// Vor dem Ende abgeschnitten; sagt nichts über die Richtigkeit.
    Cut,
}

/// Eine bewertete Antwort. Nur für die Anzeige im Speicher, nie speichern.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub verdict: Verdict,
    /// Nur bei [`Verdict::Cut`].
    pub cut_cause: Option<CutCause>,
    /// Abgeschnitten, obwohl die Lösung schon dastand.
    pub solution_seen: bool,
    /// Was aus der Schlusszeile gelesen wurde.
    pub given: Option<String>,
    pub thinking: String,
    pub text: String,
    pub predicted_tokens: u64,
    /// Token/s beim Erzeugen und beim Einlesen.
    pub predicted_per_second: Option<f64>,
    pub prompt_per_second: Option<f64>,
}

impl Reply {
    pub(super) fn judge(
        solution: &Solution,
        question: &str,
        sample: &Sample,
        max_tokens: u32,
    ) -> Self {
        // Manche Vorlagen lassen die Überlegungen im Antworttext stehen.
        let (inner, text) = match sample.answer.rsplit_once("</think>") {
            Some((inner, text)) => (inner.trim_start().trim_start_matches("<think>"), text),
            None => ("", sample.answer.as_str()),
        };
        let verdict = if sample.cut {
            Verdict::Cut
        } else if solution.accepts(text) {
            Verdict::Correct
        } else {
            Verdict::Wrong
        };
        let given = match solution {
            Solution::Answers(_) => final_answer(text).map(|given| bare(given).to_owned()),
            Solution::Entities => None,
        };
        Self {
            verdict,
            cut_cause: sample.cut.then(|| CutCause::of(sample, max_tokens)),
            solution_seen: sample.cut && mentions_solution(solution, question, sample),
            given,
            thinking: format!("{}{inner}", sample.thinking).trim().to_owned(),
            text: text.trim().to_owned(),
            predicted_tokens: sample.predicted_tokens,
            predicted_per_second: sample.predicted_per_second,
            prompt_per_second: sample.prompt_per_second,
        }
    }
}

impl Solution {
    pub(super) fn accepts(&self, reply: &str) -> bool {
        match self {
            Self::Answers(answers) => final_answer(reply)
                .is_some_and(|given| answers.iter().any(|answer| same_answer(answer, given))),
            Self::Entities => entities_match(reply),
        }
    }
}

/// Text hinter dem letzten `ANSWER:`, notfalls die Zeile danach.
fn final_answer(reply: &str) -> Option<&str> {
    // ASCII-Großschreibung ändert keine Bytepositionen.
    let start = reply.to_ascii_uppercase().rfind(MARKER)? + MARKER.len();
    reply[start..].lines().find(|line| !bare(line).is_empty())
}

fn same_answer(expected: &str, given: &str) -> bool {
    let (expected, given) = (bare(expected).to_lowercase(), bare(given).to_lowercase());
    // In Listen sind Leerzeichen um die Kommas beliebig: „14,20“ wie „14, 20“.
    let parts = |text: &str| text.split(',').map(str::trim).collect::<Vec<_>>().join(",");
    if parts(&expected) == parts(&given) {
        return true;
    }
    let is_number = expected
        .chars()
        .all(|character| character.is_ascii_digit() || "+-−.,".contains(character));
    // Trotz der Bitte steht dort oft der Rechenweg: „5*20 + 180 = 280“.
    let given = given.rsplit('=').next().unwrap_or(&given);
    // „280 dollars“ und „280.00“ sind dieselbe Lösung wie „280“.
    is_number
        && matches!((only_number(&expected), only_number(given)),
            (Some(a), Some(b)) if (a - b).abs() < 1e-9)
}

/// Ohne Auszeichnung, Anführungszeichen und Schlusspunkt.
fn bare(text: &str) -> &str {
    let mut text = text;
    loop {
        let mut next = text
            .trim()
            .trim_matches(['*', '`', '"', '$', '„', '“', '”'])
            .trim_end_matches('.');
        for (open, close) in [("<", ">"), ("\\boxed{", "}"), ("\\(", "\\)")] {
            if let Some(inner) = next
                .strip_prefix(open)
                .and_then(|rest| rest.strip_suffix(close))
            {
                next = inner;
            }
        }
        if next == text {
            return text;
        }
        text = next;
    }
}

/// Die Zahl im Text, wenn es genau eine ist.
fn only_number(text: &str) -> Option<f64> {
    let mut found = None;
    let mut before = None;
    let mut rest = text;
    while let Some(start) = rest.find(|character: char| character.is_ascii_digit()) {
        let sign_at = rest[..start].chars().next_back();
        let in_front = rest[..start].chars().rev().nth(1).or(before);
        let negative = matches!(sign_at, Some('-' | '−'))
            && !in_front.is_some_and(|character| character.is_alphanumeric());
        let number = &rest[start..];
        let end = number
            .find(|character: char| !character.is_ascii_digit() && !".,".contains(character))
            .unwrap_or(number.len());
        if found.is_some() {
            return None;
        }
        let value = parse_number(number[..end].trim_end_matches(['.', ',']))?;
        found = Some(if negative { -value } else { value });
        before = number[..end].chars().next_back();
        rest = &number[end..];
    }
    found
}

/// Versteht `1,234.5`, `1.234,5` und `3,5`.
fn parse_number(text: &str) -> Option<f64> {
    let plain = match (text.rfind(','), text.rfind('.')) {
        (Some(comma), Some(dot)) if comma > dot => text.replace('.', "").replace(',', "."),
        (Some(_), dot) => {
            let whole = &text[..dot.unwrap_or(text.len())];
            let mut groups = whole.split(',');
            let first = groups.next().unwrap_or("");
            let thousands = first != "0" && first.len() <= 3 && groups.all(|part| part.len() == 3);
            if thousands {
                text.replace(',', "")
            } else {
                text.replace(',', ".")
            }
        }
        _ => text.to_owned(),
    };
    plain.parse().ok()
}

/// Je Gruppe: Anfänge des Schlüssels, Pflichteinträge, weitere erlaubte.
/// Die Schlüsselnamen gibt die Frage nicht genau vor.
type EntityGroup = (
    &'static [&'static str],
    &'static [&'static str],
    &'static [&'static str],
);
const ENTITIES: [EntityGroup; 3] = [
    (
        &["people", "person"],
        &["adamson emerson", "dieter zetsche", "herbert diess"],
        &[],
    ),
    (
        &["organi", "compan"],
        &["faraday", "daimler", "volkswagen"],
        &["gigafactory"],
    ),
    (
        &["location", "place"],
        &["berlin"],
        &["europe", "gigafactory"],
    ),
];

fn entities_match(reply: &str) -> bool {
    let (Some(start), Some(end)) = (reply.find('{'), reply.rfind('}')) else {
        return false;
    };
    let Some(Ok(root)) = reply.get(start..=end).map(serde_json::from_str::<Value>) else {
        return false;
    };
    let Some(mut groups) = root.as_object() else {
        return false;
    };
    // Manche Modelle legen noch ein `named_entities` darum.
    if let (1, Some(Value::Object(inner))) = (groups.len(), groups.values().next()) {
        groups = inner;
    }
    groups.len() == ENTITIES.len()
        && ENTITIES.iter().all(|(keys, required, optional)| {
            let list = groups.iter().find_map(|(key, value)| {
                let key = key.to_lowercase();
                keys.iter()
                    .any(|start| key.starts_with(start))
                    .then_some(value)
            });
            let Some(names) = list.and_then(Value::as_array).and_then(|list| {
                let names = list.iter().map(|name| Some(entity_name(name.as_str()?)));
                names.collect::<Option<Vec<_>>>()
            }) else {
                return false;
            };
            required.iter().all(|name| names.iter().any(|n| n == name))
                && names
                    .iter()
                    .all(|name| required.contains(&&**name) || optional.contains(&&**name))
        })
}

fn entity_name(name: &str) -> String {
    let name = name.trim().to_lowercase();
    name.strip_suffix(" ag").unwrap_or(&name).to_owned()
}
