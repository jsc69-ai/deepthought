//! Antwortstrom (Server-Sent Events) von `/v1/chat/completions` auswerten.

use std::io::{BufRead, BufReader, Read};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::{OnProgress, Sample};
use crate::app::BackendError;

/// So oft wird auch ohne neue Daten nach einem Abbruch gefragt.
const TICK: Duration = Duration::from_millis(100);
/// Das Einlesen langer Prompts kann dauern; so lange darf nichts kommen.
const SILENCE_LIMIT: Duration = Duration::from_secs(600);

/// Liest bis zum Ende des Stroms; `Ok(None)` nach einem Abbruch.
///
/// `open` stellt die Anfrage. Das und das Lesen laufen in einem eigenen Thread,
/// damit ein Abbruch auch wirkt, solange der Server noch nicht antwortet. Danach endet der Thread mit dem nächsten Stück der Antwort,
/// spätestens mit der Verbindung.
pub(crate) fn read_stream<R: Read>(
    open: impl FnOnce() -> Result<R, BackendError> + Send + 'static,
    started: Instant,
    progress: &mut OnProgress<'_>,
) -> Result<Option<Sample>, BackendError> {
    let protocol = |message: &str| BackendError::Protocol(message.to_owned());
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let body = match open() {
            Ok(body) => body,
            Err(error) => {
                let _ = sender.send(Err(error));
                return;
            }
        };
        for line in BufReader::new(body).lines() {
            let line = line.map_err(|_| {
                BackendError::Transport("Verbindung während der Antwort abgebrochen".to_owned())
            });
            let failed = line.is_err();
            if sender.send(line).is_err() || failed {
                break;
            }
        }
    });

    let mut chunks = 0;
    let mut answer = String::new();
    let mut thinking = String::new();
    let mut first_token = None;
    let mut last_data = Instant::now();
    loop {
        if !progress(chunks) {
            return Ok(None);
        }
        let line = match receiver.recv_timeout(TICK) {
            Ok(Ok(line)) => line,
            Ok(Err(error)) => return Err(error),
            Err(RecvTimeoutError::Timeout) if last_data.elapsed() < SILENCE_LIMIT => continue,
            Err(RecvTimeoutError::Timeout) => {
                return Err(BackendError::Timeout("keine Antwort vom Modell".to_owned()));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(protocol("Antwort endete ohne Messwerte"));
            }
        };
        last_data = Instant::now();
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        let data = data.trim();
        if data == "[DONE]" {
            return Err(protocol("Antwort enthält keine Messwerte"));
        }
        let event: Value =
            serde_json::from_str(data).map_err(|_| protocol("ungültiges JSON in der Antwort"))?;
        if let Some(error) = event.get("error") {
            let message = error["message"].as_str().unwrap_or("Fehler beim Erzeugen");
            return Err(protocol(&message.chars().take(240).collect::<String>()));
        }
        let delta = &event["choices"][0]["delta"];
        let has_text = ["content", "reasoning_content"]
            .iter()
            .any(|field| delta[field].as_str().is_some_and(|text| !text.is_empty()));
        answer.push_str(delta["content"].as_str().unwrap_or(""));
        thinking.push_str(delta["reasoning_content"].as_str().unwrap_or(""));
        if has_text {
            chunks += 1;
            first_token.get_or_insert_with(|| started.elapsed().as_secs_f64());
        }
        if event["choices"][0]["finish_reason"].is_string() && event["timings"].is_object() {
            return Ok(Some(Sample {
                answer,
                thinking,
                cut: event["choices"][0]["finish_reason"] == "length",
                ..sample(&event, first_token, started)
            }));
        }
    }
}

fn sample(event: &Value, first_token: Option<f64>, started: Instant) -> Sample {
    let timings = &event["timings"];
    let rate = |name: &str| {
        timings[name]
            .as_f64()
            .filter(|rate| rate.is_finite() && *rate > 0.0)
    };
    let count = |name: &str| timings[name].as_u64();
    Sample {
        prompt_tokens: count("prompt_n").unwrap_or(0),
        prompt_per_second: rate("prompt_per_second"),
        predicted_tokens: count("predicted_n").unwrap_or(0),
        predicted_per_second: rate("predicted_per_second"),
        first_token_seconds: first_token,
        total_seconds: started.elapsed().as_secs_f64(),
        drafted: count("draft_n")
            .filter(|drafted| *drafted > 0)
            .map(|drafted| (drafted, count("draft_n_accepted").unwrap_or(0))),
        build: event["system_fingerprint"]
            .as_str()
            .unwrap_or("")
            .chars()
            .filter(|character| !character.is_control())
            .take(60)
            .collect(),
        ..Sample::default()
    }
}
