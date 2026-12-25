//! Standardtests und eigene Prompts aus `testprompts/*.txt`.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use super::Solution;

pub const PROMPT_DIR: &str = "testprompts";
/// Endung der Lösung zu `<Name>.txt`.
const ANSWER_SUFFIX: &str = ".antwort.txt";
const PROMPT_LIMIT: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BenchPrompt {
    /// Name des Tests; bei eigenen Prompts der Dateiname mit `.txt`.
    pub name: String,
    pub source: String,
    pub text: String,
    pub custom: bool,
    /// Nur damit eignet sich der Prompt für die Richtigkeitsprüfung.
    pub solution: Option<Solution>,
}

/// Verzeichnis für Prompts und Ergebnisse, wenn keines konfiguriert ist.
pub fn default_benchmark_dir() -> Option<PathBuf> {
    let program = std::env::current_exe().ok()?;
    Some(program.parent()?.to_owned())
}

pub fn standard_prompts() -> Vec<BenchPrompt> {
    let mt_bench = [
        ("Code schreiben", 121, include_str!("mt_bench/121.txt")),
        ("Code prüfen", 124, include_str!("mt_bench/124.txt")),
        ("Mathe", 119, include_str!("mt_bench/119.txt")),
        ("Logik", 105, include_str!("mt_bench/105.txt")),
        ("Schreiben", 81, include_str!("mt_bench/81.txt")),
        ("Daten auslesen", 137, include_str!("mt_bench/137.txt")),
        ("Wissen", 143, include_str!("mt_bench/143.txt")),
    ];
    let mut prompts: Vec<BenchPrompt> = mt_bench
        .into_iter()
        .map(|(name, number, text)| BenchPrompt {
            name: name.to_owned(),
            source: format!("MT-Bench, Frage {number}"),
            text: text.trim_end().to_owned(),
            custom: false,
            solution: None,
        })
        .collect();
    prompts.push(BenchPrompt {
        name: "Lange Eingabe".to_owned(),
        source: "DeepThought, etwa 2000 Token".to_owned(),
        text: long_prompt(),
        custom: false,
        solution: None,
    });
    prompts
}

/// Immer derselbe lange Text: misst vor allem das Einlesen des Prompts.
fn long_prompt() -> String {
    const PLACES: [&str; 7] = [
        "harbour", "library", "workshop", "station", "garden", "archive", "bakery",
    ];
    const EVENTS: [&str; 5] = [
        "received a delivery of spare parts",
        "closed earlier than planned",
        "reported a broken window",
        "welcomed a group of visitors",
        "finished the monthly inventory",
    ];
    let mut text = String::from("Read the following log and summarize it in three sentences.\n\n");
    for entry in 1..=105usize {
        let _ = writeln!(
            text,
            "Entry {entry}: The {} {} and noted {} open tasks.",
            PLACES[entry % PLACES.len()],
            EVENTS[entry % EVENTS.len()],
            entry * 37 % 90 + 3,
        );
    }
    text
}

/// Liest eigene Prompts nach Namen sortiert und legt den Ordner bei Bedarf an.
/// Unlesbare Dateien stehen als Meldung im zweiten Teil.
pub fn load_custom_prompts(dir: &Path) -> (Vec<BenchPrompt>, Vec<String>) {
    let folder = dir.join(PROMPT_DIR);
    let mut prompts = Vec::new();
    let mut problems = Vec::new();
    let entries = fs::create_dir_all(&folder).and_then(|()| fs::read_dir(&folder));
    let mut paths: Vec<PathBuf> = match entries {
        Ok(entries) => entries.flatten().map(|entry| entry.path()).collect(),
        Err(error) => {
            problems.push(format!("{}: {error}", folder.display()));
            Vec::new()
        }
    };
    paths.retain(|path| {
        path.extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case("txt"))
    });
    paths.sort();
    let (answers, paths): (Vec<_>, Vec<_>) = paths
        .into_iter()
        .partition(|path| answer_stem(path).is_some());
    let mut solutions = Vec::new();
    for path in answers {
        let stem = answer_stem(&path).unwrap_or_default();
        let belongs = |prompt: &PathBuf| {
            prompt
                .file_stem()
                .is_some_and(|name| name.to_string_lossy() == stem)
        };
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        if !paths.iter().any(belongs) {
            problems.push(format!("{name}: {stem}.txt fehlt"));
            continue;
        }
        match read_prompt(&path) {
            Ok(text) => {
                let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
                let answers = lines.map(str::to_owned).collect();
                solutions.push((stem, Solution::Answers(answers)));
            }
            Err(error) => problems.push(format!("{name}: {error}")),
        }
    }
    for path in paths {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        let solution = solutions
            .iter()
            .find(|(name, _)| *name == stem)
            .map(|(_, solution)| solution.clone());
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        match read_prompt(&path) {
            Ok(text) => prompts.push(BenchPrompt {
                name: name.into_owned(),
                source: format!("{PROMPT_DIR}/"),
                text,
                custom: true,
                solution,
            }),
            Err(error) => problems.push(format!("{name}: {error}")),
        }
    }
    (prompts, problems)
}

/// `aufgabe` bei `aufgabe.antwort.txt`.
fn answer_stem(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let split = name.len().checked_sub(ANSWER_SUFFIX.len())?;
    let suffix = name.get(split..)?;
    suffix
        .eq_ignore_ascii_case(ANSWER_SUFFIX)
        .then(|| name[..split].to_owned())
}

fn read_prompt(path: &Path) -> Result<String, String> {
    let metadata = fs::metadata(path).map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("ist keine Datei".to_owned());
    }
    if metadata.len() > PROMPT_LIMIT {
        return Err("ist größer als 1 MiB".to_owned());
    }
    let text = fs::read_to_string(path).map_err(|_| "ist kein lesbarer UTF-8-Text".to_owned())?;
    let text = text.trim_start_matches('\u{feff}').trim().to_owned();
    if text.is_empty() {
        return Err("ist leer".to_owned());
    }
    Ok(text)
}
