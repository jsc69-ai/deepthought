//! Optionen aus der Ausgabe von `llama-server --help`.

use std::io::{ErrorKind, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use super::{COMMON_GROUP, ParamSpec, ValueFormat};
use crate::edit::is_sensitive_key;

/// Spalte, ab der llama.cpp die Beschreibung druckt.
const TEXT_COLUMN: usize = 40;
const HELP_TIMEOUT: Duration = Duration::from_secs(10);
const HELP_LIMIT: u64 = 4 * 1024 * 1024;

const COMMON: [&str; 18] = [
    "ctx-size",
    "n-gpu-layers",
    "n-cpu-moe",
    "cache-type-k",
    "cache-type-v",
    "flash-attn",
    "parallel",
    "batch-size",
    "ubatch-size",
    "threads",
    "temperature",
    "top-k",
    "top-p",
    "min-p",
    "repeat-penalty",
    "jinja",
    "reasoning-budget",
    "spec-type",
];

/// Wirken nicht je Modell: Der Router setzt oder entfernt sie (llama.cpp
/// `1579b0254`, `unset_reserved_args`), oder das Programm endet damit.
const NOT_PER_MODEL: [&str; 18] = [
    "help",
    "version",
    "cache-list",
    "completion-bash",
    "list-devices",
    "host",
    "port",
    "alias",
    "log-colors",
    "ssl-key-file",
    "ssl-cert-file",
    "api-key-file",
    "connect",
    "connect-code",
    "mcp-servers-config",
    "mcp-servers-json",
    "offline",
    "service-sock",
];

/// Führt `program --help` aus und liest die Optionen.
pub fn read_llama_options(program: &Path) -> Result<Vec<ParamSpec>, String> {
    let name = program.display();
    let mut child = Command::new(program)
        .arg("--help")
        .env_remove("LLAMA_API_KEY")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| match error.kind() {
            ErrorKind::NotFound => format!(
                "'{name}' nicht gefunden. Den Pfad zu llama-server als llama_server in der config.toml eintragen."
            ),
            _ => format!("'{name}' kann nicht gestartet werden: {error}"),
        })?;
    let stdout = child.stdout.take();
    let (sender, receiver) = mpsc::channel();
    // Eigener Thread, damit ein hängendes Programm nicht ewig aufhält.
    thread::spawn(move || {
        let mut help = Vec::new();
        if let Some(stdout) = stdout {
            let _ = stdout.take(HELP_LIMIT).read_to_end(&mut help);
        }
        let _ = sender.send(help);
    });
    let help = receiver.recv_timeout(HELP_TIMEOUT);
    let _ = child.kill();
    let _ = child.wait();
    let help = help.map_err(|_| format!("'{name} --help' antwortet nicht."))?;
    let options = parse_llama_help(&String::from_utf8_lossy(&help));
    if options.is_empty() {
        return Err(format!("'{name} --help' nennt keine Optionen."));
    }
    Ok(options)
}

pub fn parse_llama_help(help: &str) -> Vec<ParamSpec> {
    let mut group = String::new();
    let mut raw: Vec<(String, String, Vec<&str>)> = Vec::new();
    for line in help.lines() {
        if let Some(title) = line.strip_prefix("-----") {
            group = title.trim_matches(['-', ' ']).to_owned();
        } else if line.starts_with('-') {
            let (spec, text) = split_option_line(line);
            raw.push((group.clone(), spec.to_owned(), text.into_iter().collect()));
        } else if let Some((_, _, text)) = raw.last_mut()
            && !line.trim().is_empty()
        {
            text.push(line.trim());
        }
    }
    let specs = raw
        .into_iter()
        .filter_map(|(group, spec, text)| option_spec(group, &spec, &text));
    let (mut common, others): (Vec<_>, Vec<_>) =
        specs.partition(|spec| COMMON.iter().any(|name| spec.is_key(name)));
    common.sort_by_key(|spec| COMMON.iter().position(|name| spec.is_key(name)));
    for spec in &mut common {
        spec.group = COMMON_GROUP.to_owned();
    }
    common.extend(others);
    common
}

/// Trennt Schreibweisen und Beschreibung. Lange Schreibweisen belegen eine
/// eigene Zeile und reichen dann über die Textspalte hinaus.
fn split_option_line(line: &str) -> (&str, Option<&str>) {
    match (line.get(..TEXT_COLUMN), line.get(TEXT_COLUMN..)) {
        (Some(spec), Some(text)) if spec.ends_with(' ') && !text.starts_with(['-', ' ']) => {
            (spec.trim(), Some(text.trim()))
        }
        _ => (line.trim(), None),
    }
}

fn option_spec(group: String, spec: &str, lines: &[&str]) -> Option<ParamSpec> {
    let mut names = Vec::new();
    let mut hint = Vec::new();
    for word in spec.split_whitespace() {
        let word_name = word.trim_end_matches(',');
        if hint.is_empty() && word_name.starts_with('-') {
            names.push(word_name);
        } else {
            hint.push(word);
        }
    }
    let hint = hint.join(" ");
    let long = |name: &&&str| name.starts_with("--");
    // Wie llama.cpp selbst die letzte Schreibweise, bei Schaltern die bejahte.
    let name = names
        .iter()
        .filter(long)
        .rfind(|name| !name.starts_with("--no-"))
        .or_else(|| names.iter().rfind(long))?
        .trim_start_matches('-')
        .to_owned();

    let mut aliases: Vec<String> = names
        .iter()
        .map(|name| name.trim_start_matches('-').to_owned())
        .filter(|alias| *alias != name)
        .collect();
    if NOT_PER_MODEL.contains(&name.as_str())
        || name.starts_with("models-")
        || is_sensitive_key(&name)
        || aliases.iter().any(|alias| is_sensitive_key(alias))
    {
        return None;
    }

    let mut text: Vec<String> = Vec::new();
    for line in lines {
        if let Some(env) = line
            .strip_prefix("(env: ")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            aliases.push(env.to_owned());
            continue;
        }
        match text.last_mut() {
            Some(last) if !line.starts_with("- ") && !line.starts_with("allowed values:") => {
                last.push(' ');
                last.push_str(line);
            }
            _ => text.push((*line).to_owned()),
        }
    }
    let choices = if hint.is_empty() {
        vec!["true".to_owned(), "false".to_owned()]
    } else {
        choices(&hint, &text)
    };
    Some(ParamSpec {
        name,
        aliases,
        group,
        hint,
        choices,
        format: ValueFormat::Text,
        text,
    })
}

/// Erlaubte Werte aus `[on|off]`, „allowed values: …“ oder einer Aufzählung.
fn choices(hint: &str, text: &[String]) -> Vec<String> {
    let clean = |values: Vec<&str>| -> Vec<String> {
        let values: Vec<String> = values
            .into_iter()
            .map(|value| value.trim().trim_matches(['\'', '"']).to_owned())
            .collect();
        let plain = |value: &String| {
            !value.is_empty() && !value.contains("..") && !value.contains(char::is_whitespace)
        };
        if values.len() > 1 && values.iter().all(plain) {
            values
        } else {
            Vec::new()
        }
    };
    let bracketed = [('[', ']'), ('{', '}'), ('<', '>')]
        .iter()
        .find_map(|(open, close)| hint.strip_prefix(*open)?.strip_suffix(*close));
    if let Some(inner) = bracketed {
        return clean(inner.split(['|', ',']).collect());
    }
    let listed = text
        .iter()
        .find_map(|line| line.split_once("allowed values:"))
        .map(|(_, rest)| rest.split('(').next().unwrap_or(rest));
    if let Some(listed) = listed {
        return clean(listed.split(',').collect());
    }
    clean(
        text.iter()
            .filter_map(|line| line.strip_prefix("- ")?.split_once(':'))
            .map(|(value, _)| value)
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELP: &str = "\
----- common params -----

-h,    --help                           print usage
-w,    --window, --win-size N           synthetic window size (default: 5)
                                        (env: TEST_WINDOW)
--kind-of-cache TYPE                    synthetic cache kind
                                        allowed values: aa, bb,
                                        cc
                                        (default: aa)
-c,    --ctx-size N                     synthetic context
--api-key KEY                           synthetic key

----- other params -----

--shiny, --no-shiny                     synthetic switch
-vl,   --very-long-option-name, --even-longer-option-name N
                                        synthetic long name
--mode MODE                             synthetic mode, one of:
                                        - none: nothing
                                        - fast: quick
--level [low|high]                      synthetic level
--poll <0...100>                        synthetic range
";

    #[test]
    fn help_is_parsed_into_names_texts_and_choices() {
        let specs = parse_llama_help(HELP);
        let names: Vec<&str> = specs.iter().map(|spec| spec.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "ctx-size",
                "win-size",
                "kind-of-cache",
                "shiny",
                "even-longer-option-name",
                "mode",
                "level",
                "poll"
            ],
            "häufige zuerst, ohne --help und --api-key"
        );
        let find = |name: &str| specs.iter().find(|spec| spec.name == name).unwrap();
        assert_eq!(find("ctx-size").group, COMMON_GROUP);
        let window = find("win-size");
        assert_eq!(window.group, "common params");
        assert_eq!(window.hint, "N");
        assert_eq!(window.text, ["synthetic window size (default: 5)"]);
        assert!(
            ["w", "window", "TEST_WINDOW"]
                .iter()
                .all(|key| window.is_key(key))
        );
        assert_eq!(find("kind-of-cache").choices, ["aa", "bb", "cc"]);
        assert_eq!(find("shiny").choices, ["true", "false"]);
        assert!(find("shiny").is_key("no-shiny"));
        assert_eq!(
            find("even-longer-option-name").text,
            ["synthetic long name"]
        );
        assert_eq!(find("mode").choices, ["none", "fast"]);
        assert_eq!(find("mode").text.len(), 3);
        assert_eq!(find("level").choices, ["low", "high"]);
        assert!(find("poll").choices.is_empty());
    }

    #[test]
    fn search_ranks_names_before_texts() {
        let specs = parse_llama_help(HELP);
        let find = |name: &str| specs.iter().find(|spec| spec.name == name).unwrap();
        assert_eq!(find("ctx-size").search_rank("c"), Some(0), "Kurzform");
        assert_eq!(find("ctx-size").search_rank("ctx"), Some(1));
        assert_eq!(find("ctx-size").search_rank("Context"), Some(2));
        assert_eq!(find("ctx-size").search_rank("window"), None);
    }

    #[test]
    fn missing_and_unsuitable_programs_are_explained() {
        let missing = read_llama_options(Path::new("/nicht/da/llama-server")).unwrap_err();
        assert!(missing.contains("llama_server"), "{missing}");
        let silent = read_llama_options(Path::new("/bin/true")).unwrap_err();
        assert!(silent.contains("keine Optionen"), "{silent}");
    }
}
