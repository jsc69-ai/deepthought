//! Telemetrie für den lokalen llama.cpp-Router und den ausführenden Host.
//!
//! Die Telemetrie ist ausschließlich lesend: Sie fragt `/models`, `/metrics`
//! und `/slots` ab und liest lokale Systemwerte über `/proc` sowie
//! `nvidia-smi`. Es werden keine Modellzustände geändert und keine Prompt-
//! oder Generierungstexte ausgewertet. Verlaufsdaten werden nicht gespeichert.

use std::collections::HashMap;
use std::fs;
use std::io::Read as _;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::app::{BackendError, ModelEntry, ModelState, RouterBackend};

const CPU_SAMPLE_WINDOW: Duration = Duration::from_millis(200);
const GPU_COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

mod collector;
mod format;
mod host;
mod log;
mod model;
mod parse;
mod report;

pub use self::collector::*;
pub(crate) use self::format::*;
pub use self::host::*;
pub use self::log::*;
pub use self::model::*;
pub use self::parse::*;
pub use self::report::*;

#[cfg(test)]
mod tests;
