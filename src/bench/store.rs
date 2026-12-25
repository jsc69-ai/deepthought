//! Ergebnisse als CSV-Datei: Semikolon, Dezimalkomma, UTF-8 mit Kennung, damit
//! deutsch eingestellte Tabellenprogramme sie direkt öffnen.

use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::Path;

use super::Disturbed;
use crate::edit::{read_text, write_text_preserving_format};

pub const RESULT_FILE: &str = "benchmarks.csv";
const BOM: &str = "\u{feff}";

const HEADER: [&str; 19] = [
    "Modell",
    "Einstellungen",
    "Kommentar",
    "Test",
    "Datum",
    "llama.cpp",
    "Durchläufe",
    "Antwortlänge max.",
    "Erzeugen Token/s",
    "Erzeugen Streuung",
    "Einlesen Token/s",
    "Einlesen Streuung",
    "Wartezeit s",
    "Gesamtdauer s",
    "MTP-Treffer %",
    "VRAM MiB",
    "Prompt-Token",
    "Antwort-Token",
    "Gestört",
];

/// Mittelwert und Standardabweichung.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stat {
    pub mean: f64,
    pub deviation: f64,
}

impl Stat {
    pub fn of(values: &[f64]) -> Option<Self> {
        if values.is_empty() {
            return None;
        }
        let count = values.len() as f64;
        let mean = values.iter().sum::<f64>() / count;
        let squares: f64 = values.iter().map(|value| (value - mean).powi(2)).sum();
        Some(Self {
            mean,
            deviation: (squares / (count - 1.0).max(1.0)).sqrt(),
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ResultRow {
    pub model: String,
    pub settings: String,
    pub comment: String,
    pub test: String,
    pub date: String,
    pub build: String,
    pub runs: u64,
    pub max_tokens: u64,
    pub generation: Option<Stat>,
    pub prompt: Option<Stat>,
    pub first_token: Option<f64>,
    pub total: Option<f64>,
    pub accepted_percent: Option<f64>,
    pub vram_mib: Option<u64>,
    pub prompt_tokens: u64,
    pub predicted_tokens: u64,
    pub disturbed: Disturbed,
}

impl ResultRow {
    /// Modell, Einstellungen und Kommentar; je Key und Test gibt es eine Zeile.
    pub fn has_key(&self, model: &str, settings: &str, comment: &str) -> bool {
        self.model == model && self.settings == settings && self.comment == comment
    }

    fn fields(&self) -> [String; HEADER.len()] {
        let number = |value: Option<f64>| {
            value.map_or_else(String::new, |value| format!("{value:.3}").replace('.', ","))
        };
        let mean = |stat: Option<Stat>| number(stat.map(|stat| stat.mean));
        let deviation = |stat: Option<Stat>| number(stat.map(|stat| stat.deviation));
        [
            self.model.clone(),
            self.settings.clone(),
            self.comment.clone(),
            self.test.clone(),
            self.date.clone(),
            self.build.clone(),
            self.runs.to_string(),
            self.max_tokens.to_string(),
            mean(self.generation),
            deviation(self.generation),
            mean(self.prompt),
            deviation(self.prompt),
            number(self.first_token),
            number(self.total),
            number(self.accepted_percent),
            self.vram_mib.map(|mib| mib.to_string()).unwrap_or_default(),
            self.prompt_tokens.to_string(),
            self.predicted_tokens.to_string(),
            match self.disturbed {
                Disturbed::No => "nein",
                Disturbed::Unknown => "nicht geprüft",
                Disturbed::Yes => "ja",
            }
            .to_owned(),
        ]
    }

    fn from_fields(fields: &[String]) -> Option<Self> {
        if fields.len() != HEADER.len() {
            return None;
        }
        let number = |index: usize| -> Option<Option<f64>> {
            let text = fields[index].trim();
            if text.is_empty() {
                return Some(None);
            }
            text.replace(',', ".").parse().ok().map(Some)
        };
        let count = |index: usize| fields[index].trim().parse::<u64>().ok();
        let stat = |index: usize| -> Option<Option<Stat>> {
            Some(number(index)?.map(|mean| Stat {
                mean,
                deviation: number(index + 1).flatten().unwrap_or(0.0),
            }))
        };
        Some(Self {
            model: fields[0].clone(),
            settings: fields[1].clone(),
            comment: fields[2].clone(),
            test: fields[3].clone(),
            date: fields[4].clone(),
            build: fields[5].clone(),
            runs: count(6)?,
            max_tokens: count(7)?,
            generation: stat(8)?,
            prompt: stat(10)?,
            first_token: number(12)?,
            total: number(13)?,
            accepted_percent: number(14)?,
            vram_mib: number(15)?.map(|mib| mib as u64),
            prompt_tokens: count(16)?,
            predicted_tokens: count(17)?,
            disturbed: match fields[18].trim() {
                "nein" => Disturbed::No,
                "ja" => Disturbed::Yes,
                _ => Disturbed::Unknown,
            },
        })
    }
}

/// Alle gespeicherten Ergebnisse in Dateireihenfolge; ohne Datei keine.
pub fn load_results(dir: &Path) -> Result<Vec<ResultRow>, String> {
    let path = dir.join(RESULT_FILE);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        _ => {}
    }
    let content = read_text(&path, RESULT_FILE).map_err(|error| error.to_string())?;
    parse(&content)
}

/// Speichert `rows` und ersetzt dabei Zeilen mit gleichem Key und Test.
/// Lässt sich die vorhandene Datei nicht ganz lesen, bleibt sie unverändert.
pub fn save_results(dir: &Path, rows: &[ResultRow]) -> Result<Vec<ResultRow>, String> {
    let path = dir.join(RESULT_FILE);
    let text = |error: crate::edit::FileEditError| error.to_string();
    let mut all = load_results(dir)?;
    all.retain(|old| {
        !rows
            .iter()
            .any(|new| old.test == new.test && old.has_key(&new.model, &new.settings, &new.comment))
    });
    all.extend(rows.iter().cloned());

    let mut content = String::from(BOM);
    push_line(&mut content, &HEADER.map(str::to_owned));
    for row in &all {
        push_line(&mut content, &row.fields());
    }
    let created = OpenOptions::new().write(true).create_new(true).open(&path);
    match created {
        Ok(mut file) => file
            .write_all(content.as_bytes())
            .map_err(|error| format!("{}: {error}", path.display()))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let stored = read_text(&path, RESULT_FILE).map_err(text)?;
            write_text_preserving_format(&path, RESULT_FILE, &stored, &content).map_err(text)?;
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    }
    Ok(all)
}

fn push_line(content: &mut String, fields: &[String]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            content.push(';');
        }
        if field.contains([';', '"', '\n', '\r']) {
            content.push('"');
            content.push_str(&field.replace('"', "\"\""));
            content.push('"');
        } else {
            content.push_str(field);
        }
    }
    content.push_str("\r\n");
}

fn parse(content: &str) -> Result<Vec<ResultRow>, String> {
    let mut lines = split_fields(content.strip_prefix(BOM).unwrap_or(content)).into_iter();
    match lines.next() {
        None => return Ok(Vec::new()),
        Some(header) if header == HEADER => {}
        Some(_) => {
            return Err(format!(
                "{RESULT_FILE} hat andere Spalten als erwartet; bitte umbenennen, es wird nichts überschrieben."
            ));
        }
    }
    lines
        .enumerate()
        .map(|(index, fields)| {
            ResultRow::from_fields(&fields).ok_or_else(|| {
                format!(
                    "{RESULT_FILE}: Eintrag {} ist nicht lesbar; es wird nichts überschrieben.",
                    index + 1
                )
            })
        })
        .collect()
}

/// Zerlegt CSV-Text in Zeilen und Felder; leere Zeilen entfallen.
fn split_fields(content: &str) -> Vec<Vec<String>> {
    let mut lines = Vec::new();
    let mut fields = vec![String::new()];
    let mut quoted = false;
    let mut characters = content.chars().peekable();
    while let Some(character) = characters.next() {
        let field = fields.last_mut().expect("immer mindestens ein Feld");
        match character {
            '"' if quoted && characters.peek() == Some(&'"') => {
                characters.next();
                field.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if field.is_empty() => quoted = true,
            ';' if !quoted => fields.push(String::new()),
            '\n' if !quoted => lines.push(std::mem::replace(&mut fields, vec![String::new()])),
            '\r' if !quoted => {}
            _ => field.push(character),
        }
    }
    lines.push(fields);
    lines.retain(|fields| fields.iter().any(|field| !field.is_empty()));
    lines
}
