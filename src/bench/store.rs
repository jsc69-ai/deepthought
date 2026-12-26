//! Ergebnisse als CSV-Datei: Semikolon, Dezimalkomma, UTF-8 mit Kennung, damit
//! deutsch eingestellte Tabellenprogramme sie direkt öffnen.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write as _};
use std::path::Path;

use super::Disturbed;
use crate::edit::{read_text, write_text_preserving_format};

pub const RESULT_FILE: &str = "benchmarks.csv";
const BOM: &str = "\u{feff}";

/// Zeile einer Ergebnisdatei.
pub trait StoredRow: Clone {
    const FILE: &'static str;
    const HEADER: &'static [&'static str];
    /// So viele Spalten am Ende fehlen in älteren Dateien; dort gelten sie als leer.
    const ADDED: usize = 0;

    /// Ob diese Zeile beim Speichern an die Stelle von `old` tritt.
    fn replaces(&self, old: &Self) -> bool;
    fn fields(&self) -> Vec<String>;
    /// `fields` hat so viele Einträge wie `HEADER`.
    fn from_fields(fields: &[String]) -> Option<Self>;
}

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
}

impl StoredRow for ResultRow {
    const FILE: &'static str = RESULT_FILE;
    const HEADER: &'static [&'static str] = &HEADER;

    fn replaces(&self, old: &Self) -> bool {
        old.test == self.test && old.has_key(&self.model, &self.settings, &self.comment)
    }

    fn fields(&self) -> Vec<String> {
        let [generation, generation_deviation] = stat_fields(self.generation);
        let [prompt, prompt_deviation] = stat_fields(self.prompt);
        vec![
            self.model.clone(),
            self.settings.clone(),
            self.comment.clone(),
            self.test.clone(),
            self.date.clone(),
            self.build.clone(),
            self.runs.to_string(),
            self.max_tokens.to_string(),
            generation,
            generation_deviation,
            prompt,
            prompt_deviation,
            number_field(self.first_token),
            number_field(self.total),
            number_field(self.accepted_percent),
            self.vram_mib.map(|mib| mib.to_string()).unwrap_or_default(),
            self.prompt_tokens.to_string(),
            self.predicted_tokens.to_string(),
            self.disturbed.field(),
        ]
    }

    fn from_fields(fields: &[String]) -> Option<Self> {
        let number = |index: usize| parse_number(&fields[index]);
        let count = |index: usize| fields[index].trim().parse::<u64>().ok();
        Some(Self {
            model: fields[0].clone(),
            settings: fields[1].clone(),
            comment: fields[2].clone(),
            test: fields[3].clone(),
            date: fields[4].clone(),
            build: fields[5].clone(),
            runs: count(6)?,
            max_tokens: count(7)?,
            generation: parse_stat(&fields[8], &fields[9])?,
            prompt: parse_stat(&fields[10], &fields[11])?,
            first_token: number(12)?,
            total: number(13)?,
            accepted_percent: number(14)?,
            vram_mib: number(15)?.map(|mib| mib as u64),
            prompt_tokens: count(16)?,
            predicted_tokens: count(17)?,
            disturbed: Disturbed::parse(&fields[18]),
        })
    }
}

impl Disturbed {
    pub(super) fn field(self) -> String {
        match self {
            Self::No => "nein",
            Self::Unknown => "nicht geprüft",
            Self::Yes => "ja",
        }
        .to_owned()
    }

    pub(super) fn parse(field: &str) -> Self {
        match field.trim() {
            "nein" => Self::No,
            "ja" => Self::Yes,
            _ => Self::Unknown,
        }
    }
}

fn number_field(value: Option<f64>) -> String {
    value.map_or_else(String::new, |value| format!("{value:.3}").replace('.', ","))
}

/// Mittelwert und Streuung.
pub(super) fn stat_fields(stat: Option<Stat>) -> [String; 2] {
    [
        number_field(stat.map(|stat| stat.mean)),
        number_field(stat.map(|stat| stat.deviation)),
    ]
}

/// `Some(None)` bei einem leeren Feld, `None` bei einem unlesbaren.
fn parse_number(field: &str) -> Option<Option<f64>> {
    let text = field.trim();
    if text.is_empty() {
        return Some(None);
    }
    text.replace(',', ".").parse().ok().map(Some)
}

pub(super) fn parse_stat(mean: &str, deviation: &str) -> Option<Option<Stat>> {
    Some(parse_number(mean)?.map(|mean| Stat {
        mean,
        deviation: parse_number(deviation).flatten().unwrap_or(0.0),
    }))
}

/// Alle gespeicherten Ergebnisse in Dateireihenfolge; ohne Datei keine.
pub fn load_results<T: StoredRow>(dir: &Path) -> Result<Vec<T>, String> {
    let path = dir.join(T::FILE);
    match fs::symlink_metadata(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        _ => {}
    }
    let content = read_text(&path, T::FILE).map_err(|error| error.to_string())?;
    parse(&content)
}

/// Speichert `rows` und ersetzt dabei Zeilen mit gleichem Key.
/// Lässt sich die vorhandene Datei nicht ganz lesen, bleibt sie unverändert.
pub fn save_results<T: StoredRow>(dir: &Path, rows: &[T]) -> Result<Vec<T>, String> {
    let path = dir.join(T::FILE);
    let mut all = load_results::<T>(dir)?;
    all.retain(|old| !rows.iter().any(|new| new.replaces(old)));
    all.extend(rows.iter().cloned());
    write_results(&path, &all)?;
    Ok(all)
}

/// Löscht genau diese Zeilen; liefert den Rest und die Zahl der gelöschten.
/// Lässt sich die Datei nicht ganz lesen, bleibt sie unverändert.
pub fn delete_results<T: StoredRow>(dir: &Path, rows: &[T]) -> Result<(Vec<T>, usize), String> {
    let mut all = load_results::<T>(dir)?;
    let before = all.len();
    // Frisch gemessene Werte sind genauer als die Datei; dort zählt der Text.
    let unwanted: HashSet<Vec<String>> = rows.iter().map(T::fields).collect();
    all.retain(|row| !unwanted.contains(&row.fields()));
    let deleted = before - all.len();
    if deleted == 0 {
        return Err(format!(
            "{} wurde inzwischen geändert; bitte mit r neu lesen.",
            T::FILE
        ));
    }
    write_results(&dir.join(T::FILE), &all)?;
    Ok((all, deleted))
}

fn write_results<T: StoredRow>(path: &Path, all: &[T]) -> Result<(), String> {
    let text = |error: crate::edit::FileEditError| error.to_string();
    let mut content = String::from(BOM);
    push_line(&mut content, T::HEADER);
    for row in all {
        push_line(&mut content, &row.fields());
    }
    let created = OpenOptions::new().write(true).create_new(true).open(path);
    match created {
        Ok(mut file) => file
            .write_all(content.as_bytes())
            .map_err(|error| format!("{}: {error}", path.display()))?,
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let stored = read_text(path, T::FILE).map_err(text)?;
            write_text_preserving_format(path, T::FILE, &stored, &content).map_err(text)?;
        }
        Err(error) => return Err(format!("{}: {error}", path.display())),
    }
    Ok(())
}

fn push_line<S: AsRef<str>>(content: &mut String, fields: &[S]) {
    for (index, field) in fields.iter().map(AsRef::as_ref).enumerate() {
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

fn parse<T: StoredRow>(content: &str) -> Result<Vec<T>, String> {
    let file = T::FILE;
    let mut lines = split_fields(content.strip_prefix(BOM).unwrap_or(content)).into_iter();
    let columns = match lines.next() {
        None => return Ok(Vec::new()),
        Some(header)
            if header == T::HEADER || header == T::HEADER[..T::HEADER.len() - T::ADDED] =>
        {
            header.len()
        }
        Some(_) => {
            return Err(format!(
                "{file} hat andere Spalten als erwartet; bitte umbenennen, es wird nichts überschrieben."
            ));
        }
    };
    lines
        .enumerate()
        .map(|(index, mut fields)| {
            let row = (fields.len() == columns).then(|| {
                fields.resize(T::HEADER.len(), String::new());
                T::from_fields(&fields)
            });
            row.flatten().ok_or_else(|| {
                format!(
                    "{file}: Eintrag {} ist nicht lesbar; es wird nichts überschrieben.",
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
