//! Suche, Auswahl, Download und Verifikation von GGUF-Modellen bei HuggingFace.
//!
//! Dieser Baustein wird ausschließlich von der TUI verwendet. Netzwerkzugriffe
//! laufen über die injizierbare [`HfHttp`]-Schnittstelle, damit Tests lokale
//! synthetische Antworten verwenden können. Tokens werden nur an
//! `https://huggingface.co` gesendet (niemals an Weiterleitungsziele) und nie
//! in Fehlermeldungen oder Debug-Ausgaben aufgenommen.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use jsonc_parser::cst::CstInputValue;
use reqwest::Url;
use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::edit::{read_text, write_text_preserving_format};
use crate::{models_ini, opencode};

pub const HF_HOST: &str = "huggingface.co";
const HF_BASE: &str = "https://huggingface.co";
const SEARCH_LIMIT: usize = 25;
/// Angeforderte Felder je Treffer. Mit `expand[]` liefert HuggingFace nur noch
/// genau diese, also auch die sonst üblichen.
const SEARCH_FIELDS: [&str; 15] = [
    "author",
    "baseModels",
    "cardData",
    "createdAt",
    "downloads",
    "downloadsAllTime",
    "gated",
    "gguf",
    "lastModified",
    "library_name",
    "likes",
    "pipeline_tag",
    "private",
    "siblings",
    "tags",
];
const JSON_RESPONSE_LIMIT: u64 = 16 * 1024 * 1024;
const METADATA_CHUNK: u64 = 64 * 1024;
const METADATA_LIMIT: u64 = 4 * 1024 * 1024;
const DOWNLOAD_CHUNK: usize = 64 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const MAX_REDIRECTS: usize = 10;
/// Obergrenze für die Seiten einer Dateiliste (je bis zu 1000 Einträge).
const MAX_TREE_PAGES: usize = 50;
/// So lange darf HuggingFace schweigen, bevor eine Verbindung als tot gilt.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// Abstand, in dem ein wartender Download den Abbruchwunsch prüft.
const CANCEL_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Standard-Provider in `opencode.jsonc`, unter dem neue Modelle registriert werden.
pub const DEFAULT_OPENCODE_PROVIDER: &str = "DeepThought";

/// Standardwerte, solange GGUF- und HuggingFace-Metadaten keinen Wert liefern.
pub const DEFAULT_CONTEXT_LENGTH: u64 = 4096;
pub const DEFAULT_OUTPUT_LIMIT: u64 = 4096;

/// Meldung eines vom Benutzer abgebrochenen Downloads; `.part`-Dateien bleiben.
pub const DOWNLOAD_CANCELLED_MESSAGE: &str =
    "Download abgebrochen; .part-Dateien bleiben für Resume erhalten.";

mod client;
mod download;
mod fit;
mod gguf;
mod http;
mod local;
mod plan;
mod reader;
mod register;
mod repo;
mod types;

pub use self::client::*;
use self::download::*;
pub use self::fit::*;
pub use self::gguf::GgufHeader;
use self::gguf::{GgufParse, parse_gguf_header};
pub use self::http::*;
pub use self::local::*;
pub use self::plan::*;
use self::reader::*;
pub use self::register::*;
pub use self::repo::quantization_label;
use self::repo::*;
pub use self::types::*;

#[cfg(test)]
mod tests;
