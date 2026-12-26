//! Meldungen zu Modellstarts aus dem Protokoll des Routers: aus der Datei, in die
//! der systemd-Dienst schreibt, sonst aus dem Journal.
//!
//! Über HTTP nennt der Router nach einem Fehlschlag nur den Exitcode; der Grund
//! steht allein in seinem Protokoll. Die Formate stammen aus llama.cpp
//! `1579b0254` (`server-models.cpp`, `common/log.cpp`): Zeilen eines Modells
//! beginnen dort mit `[Port]`, danach folgen Zeitstempel und Stufe.

use super::*;
use std::io::{Seek as _, SeekFrom};
use std::path::Path;
use std::sync::mpsc;

const JOURNAL_LINES: &str = "20000";
/// So viel vom Ende einer Protokolldatei wird gelesen.
const LOG_FILE_BYTES: u64 = 8 * 1024 * 1024;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_LINES: usize = 15;
/// So viele der ersten Meldungen bleiben beim Kürzen stehen; dort steht meist die Ursache.
const KEPT_FIRST: usize = 7;
const MAX_LINE_CHARS: usize = 240;

/// Der letzte Startversuch eines Modells laut Protokoll.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartAttempt {
    pub model: String,
    port: String,
    /// `None`, solange der Prozess läuft.
    pub exit_status: Option<i64>,
    pub lines: Vec<String>,
}

/// Liest das Protokoll des Dienstes, unter dem `llama-server` läuft.
pub fn read_router_log() -> Result<String, String> {
    let (unit, user) = find_router_unit()
        .ok_or("kein laufender systemd-Dienst mit llama-server auf diesem Rechner gefunden")?;
    let scope = if user { "--user" } else { "--system" };
    // Ohne lesbare Dienstdatei bleibt das Journal, der Standard von systemd.
    let definition = command_output("systemctl", &[scope, "cat", &unit, "--no-pager"]);
    if let Some(path) = log_file(&definition.unwrap_or_default())? {
        return read_log_end(Path::new(&path), LOG_FILE_BYTES)
            .map_err(|_| format!("Protokoll nicht lesbar; als root: tail -n 300 {path}"));
    }
    let option = if user { "--user-unit" } else { "--unit" };
    let journal = [option, &unit, "-n", JOURNAL_LINES];
    let journal = [&journal[..], &["-o", "cat", "--no-pager", "--quiet"]].concat();
    match command_output("journalctl", &journal)? {
        content if content.is_empty() => Err(format!(
            "Protokoll nicht lesbar; als root: journalctl -u {unit} -n 300"
        )),
        content => Ok(content),
    }
}

/// Ausgabe eines lesenden Befehls; leer, wenn er nichts ausgeben darf.
fn command_output(program: &str, args: &[&str]) -> Result<String, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| format!("{program} lässt sich nicht starten"))?;
    let stdout = child.stdout.take();
    let (sender, receiver) = mpsc::channel();
    // Eigener Thread: Die Ausgabe ist größer als der Puffer der Pipe.
    thread::spawn(move || {
        let mut content = Vec::new();
        if let Some(mut stdout) = stdout {
            let _ = stdout.read_to_end(&mut content);
        }
        let _ = sender.send(content);
    });
    let content = receiver.recv_timeout(COMMAND_TIMEOUT);
    let _ = child.kill();
    let _ = child.wait();
    let content = content.map_err(|_| format!("{program} antwortet nicht"))?;
    Ok(String::from_utf8_lossy(&content).into_owned())
}

/// Datei, in die der Dienst laut `systemctl cat` schreibt; `None` heißt Journal.
/// `systemctl show` nennt nur die Art (`append`), nicht den Pfad.
pub(super) fn log_file(definition: &str) -> Result<Option<String>, String> {
    // Spätere Angaben, etwa aus Drop-ins, gelten vor früheren.
    let target = |name: &str| {
        definition
            .lines()
            .filter_map(|line| line.split_once('='))
            .filter(|(key, _)| key.trim() == name)
            .map(|(_, value)| value.trim())
            .next_back()
            .filter(|value| !value.is_empty() && *value != "inherit")
    };
    let file = |value: &str| {
        let (kind, path) = value.split_once(':')?;
        ["append", "file", "truncate"]
            .contains(&kind)
            .then(|| path.to_owned())
    };
    let stdout = target("StandardOutput");
    let output = stdout.and_then(file);
    let errors = target("StandardError").or(stdout).and_then(file);
    // Meldungen der Modelle gehen nach stdout, die des Routers nach stderr;
    // zuordnen lassen sie sich nur in gemeinsamer Reihenfolge.
    if output != errors {
        return Err(
            "Der Dienst schreibt StandardOutput und StandardError an verschiedene Orte; \
             Startmeldungen lassen sich so keinem Modell zuordnen"
                .to_owned(),
        );
    }
    Ok(output)
}

/// Die letzten `limit` Bytes; Pipes und Geräte könnten das Lesen blockieren.
pub(super) fn read_log_end(path: &Path, limit: u64) -> std::io::Result<String> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(metadata.len().saturating_sub(limit)))?;
    let mut content = Vec::new();
    file.take(limit).read_to_end(&mut content)?;
    Ok(String::from_utf8_lossy(&content).into_owned())
}

/// Name des Dienstes und ob er zu einer Benutzersitzung gehört.
fn find_router_unit() -> Option<(String, bool)> {
    fs::read_dir("/proc").ok()?.flatten().find_map(|process| {
        let path = process.path();
        let name = fs::read_to_string(path.join("comm")).ok()?;
        if !name.starts_with("llama") {
            return None;
        }
        unit_from_cgroup(&fs::read_to_string(path.join("cgroup")).ok()?)
    })
}

pub(super) fn unit_from_cgroup(content: &str) -> Option<(String, bool)> {
    content.lines().find_map(|line| {
        let path = Path::new(line.splitn(3, ':').nth(2)?);
        let unit = path.file_name()?.to_str()?;
        unit.ends_with(".service")
            .then(|| (unit.to_owned(), line.contains("/user@")))
    })
}

/// Je Modell der letzte Start mit seinen Warnungen und Fehlern sowie den
/// Angaben zur Verteilung auf GPU und RAM (nur bei `--verbosity 4` vorhanden).
pub fn start_attempts(log: &str) -> Vec<StartAttempt> {
    let mut attempts: Vec<StartAttempt> = Vec::new();
    for line in log.lines() {
        let line = strip_ansi(line);
        if let Some((port, text)) = split_port(&line) {
            if let Some(attempt) = attempts
                .iter_mut()
                .find(|attempt| attempt.port == port && attempt.exit_status.is_none())
                && let Some(text) = relevant(text)
                && !attempt.lines.contains(&text)
            {
                attempt.lines.push(text);
            }
        } else if let Some((_, rest)) = line.split_once("spawning server instance with name=")
            && let Some((model, port)) = rest.rsplit_once(" on port ")
        {
            attempts.retain(|attempt| attempt.model != model);
            attempts.push(StartAttempt {
                model: model.to_owned(),
                port: port.trim().to_owned(),
                exit_status: None,
                lines: Vec::new(),
            });
        } else if let Some((_, rest)) = line.split_once("instance name=")
            && let Some((model, status)) = rest.rsplit_once(" exited with status ")
            && let Some(attempt) = attempts.iter_mut().find(|attempt| attempt.model == model)
        {
            attempt.exit_status = status.trim().parse().ok();
        }
    }
    for attempt in &mut attempts {
        let count = attempt.lines.len();
        if count > MAX_LINES {
            let last = count - (MAX_LINES - KEPT_FIRST);
            let gap = format!("… {} weitere Meldungen", last - KEPT_FIRST);
            attempt.lines.splice(KEPT_FIRST..last, [gap]);
        }
    }
    attempts
}

/// `[54321] Text` in Port und Text; Ports sind auf fünf Stellen aufgefüllt.
fn split_port(line: &str) -> Option<(&str, &str)> {
    let (port, text) = line.strip_prefix('[')?.split_once("] ")?;
    let port = port.trim_start();
    (!port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit())).then_some((port, text))
}

/// Meldung ohne Zeitstempel, sofern sie bei der Fehlersuche hilft. Meldungen zu
/// einzelnen Anfragen entfallen, weil sie Teile der Eingabe zitieren können.
fn relevant(text: &str) -> Option<String> {
    const PLACEMENT: [&str; 3] = ["layers to GPU", "buffer size", "context size reduced"];
    // Abbrüche und falsche Argumente schreibt llama-server ohne Stufe.
    const PLAIN: [&str; 9] = [
        "error",
        "fail",
        "abort",
        "assert",
        "terminate",
        "what()",
        "invalid",
        "unknown",
        "out of memory",
    ];
    let text = text.trim();
    let text = match text.split_once(' ') {
        Some((time, rest))
            if time.contains('.')
                && time
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || byte == b'.') =>
        {
            rest.trim_start()
        }
        _ => text,
    };
    if text.contains("got exception") || text.contains("parse error") {
        return None;
    }
    let keep = match text.split_once(' ') {
        Some(("E" | "W", _)) => true,
        Some(("I" | "D", message)) => PLACEMENT.iter().any(|word| message.contains(word)),
        _ => {
            let lower = text.to_lowercase();
            PLAIN.iter().any(|word| lower.contains(word))
        }
    };
    keep.then(|| text.chars().take(MAX_LINE_CHARS).collect())
}

fn strip_ansi(line: &str) -> String {
    let mut parts = line.split("\x1b[");
    let mut out = parts.next().unwrap_or_default().to_owned();
    for part in parts {
        out.push_str(part.split_once('m').map_or(part, |(_, rest)| rest));
    }
    out
}
