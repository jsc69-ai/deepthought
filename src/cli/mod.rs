//! Dünnes CLI: Argumente, API-Key-Quelle, Formatierung und Exitcodes.

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};

use crate::app::{
    FailureKind, Manager, ModelState, RouterBackend, Snapshot, SwitchFailure, SwitchOptions,
    SwitchOutcome, SystemClock, UnloadOutcome,
};
use crate::bench::BenchBackend;
use crate::config::Config;
use crate::edit::{
    FileEditError, is_sensitive_key, read_stdin_value, read_text, write_text_preserving_format,
};
use crate::lock::{LockError, SwitchLock};
use crate::models_ini;
use crate::opencode;
use crate::router::HttpRouter;
use crate::simulation::{RunMode, SimulatedRouter, SimulationSandbox};
use crate::telemetry::{
    SystemHostProbe, TelemetryBackend, TelemetryCollector, format_telemetry,
    format_telemetry_colored,
};
use crate::tui::{self, TuiOptions};

pub const EXIT_OK: u8 = 0;
pub const EXIT_CONFIG: u8 = 2;
pub const EXIT_STATUS_UNKNOWN: u8 = 3;
pub const EXIT_UNKNOWN_TARGET: u8 = 4;
pub const EXIT_SWITCH_UNCONFIRMED: u8 = 5;
pub const EXIT_SWITCH_IN_PROGRESS: u8 = 6;
pub const EXIT_ENTRY_NOT_FOUND: u8 = 7;

const DEFAULT_URL: &str = "http://192.168.178.42:8080";

mod apikey;
mod args;
mod commands;
mod files;
mod report;
mod runner;
mod simulation;

use self::apikey::*;
use self::args::*;
use self::commands::*;
use self::files::*;
pub(crate) use self::report::*;
pub use self::runner::*;
use self::simulation::*;

#[cfg(test)]
mod tests;
