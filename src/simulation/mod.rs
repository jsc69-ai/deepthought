//! Simulationsmodus (`--simulation`): Ausprobieren ohne Konfiguration, API-Key und Router.
//!
//! - [`RunMode`] unterscheidet echten Betrieb und Simulation.
//! - [`SimulatedRouter`] simuliert Modelle, Ladezustände und Telemetrie im Speicher.
//! - [`SimulationSandbox`] legt Beispieldateien in einem Wegwerf-Verzeichnis an.
//!
//! Abweichungen der Oberfläche liegen in `tui/simulation`, der CLI-Einstieg in
//! `cli/simulation.rs`.

use std::fs;
use std::io;
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::app::{BackendError, ModelEntry, ModelState, RouterBackend, Snapshot};
use crate::bench::{
    BenchBackend, GenerateRequest, OnProgress, RunningModel, Sample, check_prompts,
};
use crate::lock::{LockError, SwitchLock};
use crate::telemetry::{InventoryModel, RouterMetrics, SlotTelemetry, TelemetryBackend};

mod mode;
mod models;
mod router;
mod sandbox;

#[cfg(test)]
mod tests;

use self::models::*;

pub use self::mode::*;
pub(crate) use self::models::simulated_model_bytes;
pub use self::router::*;
pub use self::sandbox::*;
