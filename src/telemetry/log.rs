//! Meldungen zu Modellstarts aus dem systemd-Journal des Routers.
//!
//! Über HTTP nennt der Router nach einem Fehlschlag nur den Exitcode; der Grund
//! steht allein in seinem Protokoll. Die Formate stammen aus llama.cpp
//! `1579b0254` (`server-models.cpp`, `common/log.cpp`): Zeilen eines Modells
//! beginnen dort mit `[Port]`, danach folgen Zeitstempel und Stufe.

use super::*;
use std::path::Path;
use std::sync::mpsc;

const JOURNAL_LINES: &str = "20000";
const JOURNAL_TIMEOUT: Duration = Duration::from_secs(5);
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
    let option = if user { "--user-unit" } else { "--unit" };
    let denied = || format!("Protokoll nicht lesbar; als root: journalctl -u {unit} -n 300");
    let mut child = Command::new("journalctl")
        .args([option, &unit, "-n", JOURNAL_LINES])
        .args(["-o", "cat", "--no-pager", "--quiet"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| denied())?;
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
    let content = receiver.recv_timeout(JOURNAL_TIMEOUT);
    let _ = child.kill();
    let _ = child.wait();
    let content = content.map_err(|_| "journalctl antwortet nicht".to_owned())?;
    if content.is_empty() {
        return Err(denied());
    }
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
